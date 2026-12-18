//! Studio projects: tracks (instrument tracks with their own sound and MIDI clips, audio
//! tracks with recorded or imported audio clips), mixer settings and the loop region.
//! A project is a folder: `project.json` and an `Audio` folder with its sound files.
use crate::dsp::engine::Ev;
use crate::dsp::mixfx::{FxSlot, MixFx};
use crate::patch::FxKind;
use crate::patch::Patch;
use crate::record::{self, Take, TimedEv, PPQ};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Note {
    pub key: u8,
    /// Ticks from the start of the clip.
    pub start: u32,
    pub len: u32,
    /// 0..1
    pub vel: f32,
}

/// A point of a controller line (pitch bend -1..1, mod wheel 0..1), ticks from the clip start.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Point {
    pub tick: u32,
    pub v: f32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MidiClip {
    pub name: String,
    /// Ticks on the timeline.
    pub start: u32,
    pub len: u32,
    pub notes: Vec<Note>,
    pub bend: Vec<Point>,
    pub modw: Vec<Point>,
    /// Anything else (sustain pedal, aftertouch...), ticks from the clip start.
    pub other: Vec<TimedEv>,
}

impl Default for MidiClip {
    fn default() -> Self {
        MidiClip { name: String::new(), start: 0, len: record::ticks_per_bar(), notes: vec![], bend: vec![], modw: vec![], other: vec![] }
    }
}

impl MidiClip {
    /// Build from recorded events (ticks from the clip start).
    pub fn from_events(start: u32, len: u32, events: &[TimedEv]) -> MidiClip {
        let mut c = MidiClip { start, len: len.max(1), ..Default::default() };
        let mut open: Vec<(u8, u32, f32)> = vec![];
        let mut evs = events.to_vec();
        evs.sort_by_key(|e| e.tick);
        for e in &evs {
            match e.ev {
                Ev::NoteOn(k, v) if v > 0.0 => {
                    // a key pressed again while held closes the earlier note
                    if let Some(i) = open.iter().position(|o| o.0 == k) {
                        let (k0, s, v0) = open.remove(i);
                        c.notes.push(Note { key: k0, start: s, len: (e.tick - s).max(1), vel: v0 });
                    }
                    open.push((k, e.tick, v));
                }
                Ev::NoteOn(k, _) | Ev::NoteOff(k) => {
                    if let Some(i) = open.iter().position(|o| o.0 == k) {
                        let (k0, s, v0) = open.remove(i);
                        c.notes.push(Note { key: k0, start: s, len: (e.tick - s).max(1), vel: v0 });
                    }
                }
                Ev::Bend(b) => c.bend.push(Point { tick: e.tick, v: b }),
                Ev::Cc(1, v) => c.modw.push(Point { tick: e.tick, v }),
                Ev::AllOff => {}
                other => c.other.push(TimedEv { tick: e.tick, ev: other }),
            }
        }
        for (k, s, v) in open {
            c.notes.push(Note { key: k, start: s, len: c.len.saturating_sub(s).max(1), vel: v });
        }
        c.notes.sort_by_key(|n| (n.start, n.key));
        c
    }

    /// Events on the timeline (absolute ticks), cut at the clip's end.
    pub fn events(&self) -> Vec<TimedEv> {
        let end = self.len;
        let mut v: Vec<(u32, u8, Ev)> = vec![];
        for n in &self.notes {
            if n.start >= end {
                continue;
            }
            let off = (n.start + n.len.max(1)).min(end);
            v.push((n.start, 2, Ev::NoteOn(n.key, n.vel.clamp(0.01, 1.0))));
            v.push((off, 0, Ev::NoteOff(n.key)));
        }
        for p in self.bend.iter().filter(|p| p.tick < end) {
            v.push((p.tick, 1, Ev::Bend(p.v.clamp(-1.0, 1.0))));
        }
        if !self.bend.is_empty() {
            v.push((end.saturating_sub(1), 1, Ev::Bend(0.0)));
        }
        for p in self.modw.iter().filter(|p| p.tick < end) {
            v.push((p.tick, 1, Ev::Cc(1, p.v.clamp(0.0, 1.0))));
        }
        for e in self.other.iter().filter(|e| e.tick < end) {
            v.push((e.tick, 1, e.ev));
        }
        // at one tick: note-offs first, then controllers, then note-ons
        v.sort_by_key(|e| (e.0, e.1));
        v.into_iter().map(|(t, _, ev)| TimedEv { tick: self.start + t, ev }).collect()
    }

    pub fn end(&self) -> u32 {
        self.start + self.len
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AudioClip {
    pub name: String,
    /// Ticks on the timeline.
    pub start: u32,
    /// File inside the project's Audio folder.
    pub file: String,
    /// Seconds into the file where the clip begins.
    pub offset: f32,
    /// Seconds played.
    pub length: f32,
    pub gain: f32,
}

impl Default for AudioClip {
    fn default() -> Self {
        AudioClip { name: String::new(), start: 0, file: String::new(), offset: 0.0, length: 0.0, gain: 1.0 }
    }
}


impl AudioClip {
    /// End on the timeline in ticks (audio isn't stretched, so this depends on the tempo).
    pub fn end(&self, bpm: f32) -> u32 {
        self.start + secs_to_ticks(self.length, bpm)
    }
}

pub fn secs_to_ticks(s: f32, bpm: f32) -> u32 {
    (s.max(0.0) as f64 * bpm as f64 / 60.0 * PPQ as f64).round() as u32
}
pub fn ticks_to_secs(t: u32, bpm: f32) -> f32 {
    (t as f64 * 60.0 / (bpm.max(1.0) as f64 * PPQ as f64)) as f32
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum TrackKind {
    #[default]
    Instrument,
    Audio,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Track {
    pub id: u64,
    pub name: String,
    pub kind: TrackKind,
    /// The sound of an instrument track.
    pub patch: Patch,
    pub midi: Vec<MidiClip>,
    pub audio: Vec<AudioClip>,
    /// 0..1.5
    pub volume: f32,
    /// -1..1
    pub pan: f32,
    pub mute: bool,
    pub solo: bool,
    pub color: u8,
    /// Insert effects, run in order (at most `mixfx::MAX_FX`).
    #[serde(deserialize_with = "lenient_fx")]
    pub fx: Vec<FxSlot>,
    /// How much goes to each return bus (after the fader), 0..1.
    pub sends: Vec<f32>,
}

/// Effect lists from older projects (plain names) are dropped instead of failing the load.
fn lenient_fx<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Vec<FxSlot>, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Any {
        Slot(FxSlot),
        Other(serde::de::IgnoredAny),
    }
    let v: Vec<Any> = Vec::deserialize(d)?;
    Ok(v.into_iter().filter_map(|a| if let Any::Slot(s) = a { Some(s) } else { None }).collect())
}

/// A return bus: tracks send to it, it runs its own effects and goes to the master.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ReturnBus {
    pub name: String,
    #[serde(deserialize_with = "lenient_fx")]
    pub fx: Vec<FxSlot>,
    pub volume: f32,
    pub mute: bool,
}

impl Default for ReturnBus {
    fn default() -> Self {
        ReturnBus { name: "Return".into(), fx: vec![], volume: 0.8, mute: false }
    }
}

/// The returns a new project starts with: a reverb and a tempo-synced delay, fully wet.
pub fn default_returns() -> Vec<ReturnBus> {
    let mut rev = FxSlot::new(MixFx::Synth(FxKind::Reverb));
    rev.params[0] = 1.0;
    rev.params[2] = 0.6;
    let mut dly = FxSlot::new(MixFx::Synth(FxKind::Delay));
    dly.params[0] = 1.0;
    dly.params[1] = 0.35;
    vec![
        ReturnBus { name: "Reverb".into(), fx: vec![rev], ..Default::default() },
        ReturnBus { name: "Delay".into(), fx: vec![dly], ..Default::default() },
    ]
}

impl Default for Track {
    fn default() -> Self {
        Track {
            id: 0,
            name: "Track".into(),
            kind: TrackKind::Instrument,
            patch: Patch::default(),
            midi: vec![],
            audio: vec![],
            volume: 0.8,
            pan: 0.0,
            mute: false,
            solo: false,
            color: 0,
            fx: vec![],
            sends: vec![],
        }
    }
}

impl Track {
    /// Every event of the track on the timeline, sorted.
    pub fn events(&self) -> Vec<TimedEv> {
        let mut v: Vec<TimedEv> = self.midi.iter().flat_map(|c| c.events()).collect();
        v.sort_by_key(|e| e.tick);
        v
    }

    pub fn end(&self, bpm: f32) -> u32 {
        let m = self.midi.iter().map(|c| c.end()).max().unwrap_or(0);
        let a = self.audio.iter().map(|c| c.end(bpm)).max().unwrap_or(0);
        m.max(a)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Project {
    pub name: String,
    pub created: u64,
    pub bpm: f32,
    /// 0..1.5
    pub master: f32,
    pub tracks: Vec<Track>,
    pub loop_on: bool,
    pub loop_start: u32,
    pub loop_end: u32,
    pub returns: Vec<ReturnBus>,
    #[serde(deserialize_with = "lenient_fx")]
    pub master_fx: Vec<FxSlot>,
    #[serde(skip)]
    pub dir: Option<PathBuf>,
    /// The key Auto-Tune uses for "Project key" (from the CHORDS page; filled in when exporting).
    #[serde(skip)]
    pub key_mask: Option<u16>,
}

impl Default for Project {
    fn default() -> Self {
        Project {
            name: "Project".into(),
            created: record::now(),
            bpm: 120.0,
            master: 1.0,
            tracks: vec![],
            loop_on: false,
            loop_start: 0,
            loop_end: 4 * record::ticks_per_bar(),
            returns: default_returns(),
            master_fx: vec![],
            dir: None,
            key_mask: None,
        }
    }
}

impl Project {
    pub fn next_id(&self) -> u64 {
        self.tracks.iter().map(|t| t.id).max().unwrap_or(0) + 1
    }

    /// Is the track heard (not muted, and soloed if any track is)?
    pub fn audible(&self, i: usize) -> bool {
        let any_solo = self.tracks.iter().any(|t| t.solo);
        self.tracks.get(i).map(|t| !t.mute && (!any_solo || t.solo)).unwrap_or(false)
    }

    pub fn end(&self) -> u32 {
        self.tracks.iter().map(|t| t.end(self.bpm)).max().unwrap_or(0)
    }

    pub fn audio_dir(&self) -> Option<PathBuf> {
        self.dir.as_ref().map(|d| d.join("Audio"))
    }

    pub fn add_instrument(&mut self, name: &str, patch: Patch) -> usize {
        let id = self.next_id();
        let color = (self.tracks.len() % 8) as u8;
        self.tracks.push(Track { id, name: name.to_string(), patch, color, ..Default::default() });
        self.tracks.len() - 1
    }

    pub fn add_audio(&mut self, name: &str) -> usize {
        let id = self.next_id();
        let color = (self.tracks.len() % 8) as u8;
        self.tracks.push(Track { id, name: name.to_string(), kind: TrackKind::Audio, color, ..Default::default() });
        self.tracks.len() - 1
    }

    /// Add layers of a take as instrument tracks (each with its own sound), starting at `at`.
    /// The take's quantize is applied. `layers` = which ones (indices); empty = all.
    pub fn add_take(&mut self, take: &Take, layers: &[usize], at: u32) -> usize {
        let mut added = 0;
        if self.tracks.is_empty() {
            self.bpm = take.bpm;
        }
        // events are in the take's ticks; the project may have another tempo, and ticks
        // follow the beat, so they stay musically in place
        for (li, l) in take.layers.iter().enumerate() {
            if !layers.is_empty() && !layers.contains(&li) {
                continue;
            }
            let evs = take.playable_events(&l.events);
            let mut clip = MidiClip::from_events(at, take.length.max(1), &evs);
            clip.name = format!("{} {}", take.name, li + 1);
            let i = self.add_instrument(&l.patch.name, l.patch.clone());
            self.tracks[i].volume = (0.8 * l.volume).clamp(0.0, 1.5);
            self.tracks[i].mute = l.mute;
            self.tracks[i].midi.push(clip);
            added += 1;
        }
        added
    }
}

// ------------------------------------------------------------ storage

pub fn dir(root: &Path) -> PathBuf {
    root.join("Projects")
}

const FILE: &str = "project.json";

pub fn save(root: &Path, p: &mut Project) -> Result<PathBuf, String> {
    let d = match &p.dir {
        Some(d) => d.clone(),
        None => {
            let base = dir(root);
            std::fs::create_dir_all(&base).map_err(|e| e.to_string())?;
            record::unique_path(&base, &record::safe_file_name(&p.name), "")
        }
    };
    std::fs::create_dir_all(d.join("Audio")).map_err(|e| e.to_string())?;
    let txt = serde_json::to_string(p).map_err(|e| e.to_string())?;
    // write next to it, then replace, so a crash never leaves half a project
    let tmp = d.join("project.json.tmp");
    std::fs::write(&tmp, txt).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, d.join(FILE)).map_err(|e| e.to_string())?;
    p.dir = Some(d.clone());
    Ok(d)
}

pub fn load(d: &Path) -> Result<Project, String> {
    let txt = std::fs::read_to_string(d.join(FILE)).map_err(|e| e.to_string())?;
    let mut p: Project = serde_json::from_str(&txt).map_err(|e| e.to_string())?;
    p.dir = Some(d.to_path_buf());
    for t in &mut p.tracks {
        t.patch.sanitize();
    }
    Ok(p)
}

/// (folder, name, created), newest first. Only reads the names.
pub fn list(root: &Path) -> Vec<(PathBuf, String, u64)> {
    let mut v = vec![];
    if let Ok(rd) = std::fs::read_dir(dir(root)) {
        for e in rd.filter_map(|e| e.ok()) {
            let d = e.path();
            if !d.join(FILE).is_file() {
                continue;
            }
            #[derive(Deserialize, Default)]
            #[serde(default)]
            struct Head {
                name: String,
                created: u64,
            }
            let h: Head = std::fs::read_to_string(d.join(FILE)).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
            v.push((d, h.name, h.created));
        }
    }
    v.sort_by(|a, b| b.2.cmp(&a.2));
    v
}

pub fn delete(p: &Project) -> Result<(), String> {
    match &p.dir {
        Some(d) => std::fs::remove_dir_all(d).map_err(|e| e.to_string()),
        None => Ok(()),
    }
}

/// Store audio in the project's Audio folder; returns the file name to put in a clip.
pub fn store_audio(p: &Project, stem: &str, a: &crate::audiofile::Audio) -> Result<String, String> {
    let d = p.audio_dir().ok_or("save the project first")?;
    std::fs::create_dir_all(&d).map_err(|e| e.to_string())?;
    let path = record::unique_path(&d, &record::safe_file_name(stem), ".wav");
    crate::audiofile::write_wav(&path, a)?;
    Ok(path.file_name().unwrap().to_string_lossy().to_string())
}
