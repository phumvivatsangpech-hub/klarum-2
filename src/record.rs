//! Recorded performances ("takes"): the notes played, their timing in musical ticks, the
//! tempo and the sound used. A take is replayed through the synth and rendered to audio
//! on export, so its sound can be changed after recording.
use crate::dsp::engine::Ev;
use crate::patch::Patch;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// Ticks per quarter note (also used in exported MIDI files).
pub const PPQ: u32 = 960;
pub const BEATS_PER_BAR: u32 = 4;
const EXT: &str = ".wctake.json";

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub enum Grid {
    Quarter,
    Eighth,
    EighthTriplet,
    Sixteenth,
    SixteenthTriplet,
    ThirtySecond,
}

impl Grid {
    pub const ALL: [Grid; 6] =
        [Grid::Quarter, Grid::Eighth, Grid::EighthTriplet, Grid::Sixteenth, Grid::SixteenthTriplet, Grid::ThirtySecond];
    pub fn ticks(self) -> u32 {
        match self {
            Grid::Quarter => PPQ,
            Grid::Eighth => PPQ / 2,
            Grid::EighthTriplet => PPQ / 3,
            Grid::Sixteenth => PPQ / 4,
            Grid::SixteenthTriplet => PPQ / 6,
            Grid::ThirtySecond => PPQ / 8,
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Grid::Quarter => "1/4",
            Grid::Eighth => "1/8",
            Grid::EighthTriplet => "1/8T",
            Grid::Sixteenth => "1/16",
            Grid::SixteenthTriplet => "1/16T",
            Grid::ThirtySecond => "1/32",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct TimedEv {
    pub tick: u32,
    pub ev: Ev,
}

/// One recorded part of a take, with the sound it was recorded with.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Layer {
    pub name: String,
    pub patch: Patch,
    pub events: Vec<TimedEv>,
    pub mute: bool,
    /// 0..1.5, applied when playing and exporting.
    pub volume: f32,
}

impl Default for Layer {
    fn default() -> Self {
        Layer { name: String::new(), patch: Patch::default(), events: vec![], mute: false, volume: 1.0 }
    }
}

impl Layer {
    pub fn new(patch: Patch, events: Vec<TimedEv>) -> Layer {
        Layer { name: patch.name.clone(), patch, events, ..Default::default() }
    }
    pub fn note_count(&self) -> usize {
        self.events.iter().filter(|e| matches!(e.ev, Ev::NoteOn(_, v) if v > 0.0)).count()
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Take {
    pub name: String,
    /// Unix time in seconds.
    pub created: u64,
    pub bpm: f32,
    pub ppq: u32,
    /// Length in ticks (a whole number of bars for loops).
    pub length: u32,
    /// Recorded as a loop of this many bars.
    pub loop_bars: Option<u32>,
    /// Non-destructive quantize, applied when playing and exporting.
    pub quantize: Option<Grid>,
    /// 0..1: how far notes move towards the grid.
    pub q_strength: f32,
    /// The recorded parts: the first recording, then one per overdub.
    pub layers: Vec<Layer>,
    /// Takes saved before layers existed had one sound and one list of events.
    #[serde(rename = "patch", skip_serializing)]
    #[doc(hidden)]
    pub legacy_patch: Option<Patch>,
    #[serde(rename = "events", skip_serializing)]
    #[doc(hidden)]
    pub legacy_events: Vec<TimedEv>,
    /// Where the take is stored (not saved in the file).
    #[serde(skip)]
    pub path: Option<PathBuf>,
}

impl Default for Take {
    fn default() -> Self {
        Take {
            name: "Take".into(),
            created: now(),
            bpm: 120.0,
            ppq: PPQ,
            length: 0,
            loop_bars: None,
            quantize: None,
            q_strength: 1.0,
            layers: vec![],
            legacy_patch: None,
            legacy_events: vec![],
            path: None,
        }
    }
}

pub fn now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

pub fn ticks_per_bar() -> u32 {
    PPQ * BEATS_PER_BAR
}

pub fn samples_per_tick(bpm: f32, sr: f32) -> f64 {
    60.0 * sr as f64 / (bpm.max(1.0) as f64 * PPQ as f64)
}

pub fn samples_to_ticks(s: u64, bpm: f32, sr: f32) -> u32 {
    (s as f64 / samples_per_tick(bpm, sr)).round().min(u32::MAX as f64) as u32
}

pub fn ticks_to_samples(t: u32, bpm: f32, sr: f32) -> u64 {
    (t as f64 * samples_per_tick(bpm, sr)).round() as u64
}

impl Take {
    pub fn seconds(&self) -> f32 {
        self.length as f32 * samples_per_tick(self.bpm, 1.0) as f32
    }

    pub fn note_count(&self) -> usize {
        self.layers.iter().map(|l| l.note_count()).sum()
    }

    /// Move a take saved before layers existed into a single layer.
    fn migrate(&mut self) {
        if self.layers.is_empty() && (!self.legacy_events.is_empty() || self.legacy_patch.is_some()) {
            let patch = self.legacy_patch.take().unwrap_or_default();
            self.layers.push(Layer::new(patch, std::mem::take(&mut self.legacy_events)));
        }
    }

    /// Names of the sounds used, for lists.
    pub fn sounds_text(&self) -> String {
        match self.layers.len() {
            0 => "empty".into(),
            1 => self.layers[0].patch.name.clone(),
            n => format!("{n} layers"),
        }
    }

    /// A layer's events as they should sound: quantize applied, sorted, every note closed by the end.
    pub fn playable_events(&self, events: &[TimedEv]) -> Vec<TimedEv> {
        let len = self.length.max(1);
        let mut shift: [i64; 128] = [0; 128];
        let mut out: Vec<TimedEv> = Vec::with_capacity(events.len() + 8);
        for e in events {
            let mut t = e.tick as i64;
            match e.ev {
                Ev::NoteOn(n, v) if v > 0.0 => {
                    let d = match self.quantize {
                        Some(g) => {
                            let g = g.ticks() as i64;
                            let target = ((t + g / 2) / g) * g;
                            ((target - t) as f32 * self.q_strength.clamp(0.0, 1.0)).round() as i64
                        }
                        None => 0,
                    };
                    shift[n as usize & 127] = d;
                    t += d;
                }
                Ev::NoteOn(n, _) | Ev::NoteOff(n) => {
                    t += shift[n as usize & 127];
                }
                _ => {}
            }
            let mut t = t.max(0) as u32;
            if self.loop_bars.is_some() {
                t %= len;
            }
            out.push(TimedEv { tick: t, ev: e.ev });
        }
        // stable sort keeps the recorded order for events at the same tick
        out.sort_by_key(|e| e.tick);
        // a note-off moved before its note-on (or wrapped in a loop) would leave it hanging:
        // close every open note at the end
        let mut on = [false; 128];
        for e in &out {
            match e.ev {
                Ev::NoteOn(n, v) if v > 0.0 => on[n as usize & 127] = true,
                Ev::NoteOn(n, _) | Ev::NoteOff(n) => on[n as usize & 127] = false,
                Ev::AllOff => on = [false; 128],
                _ => {}
            }
        }
        let end = len.saturating_sub(1);
        for (n, o) in on.iter().enumerate() {
            if *o {
                out.push(TimedEv { tick: end, ev: Ev::NoteOff(n as u8) });
            }
        }
        out
    }

    /// Playable events repeated `times` (for loops), with the total length in ticks.
    pub fn repeated_events(&self, events: &[TimedEv], times: u32) -> (Vec<TimedEv>, u32) {
        let base = self.playable_events(events);
        let times = if self.loop_bars.is_some() { times.max(1) } else { 1 };
        let mut out = Vec::with_capacity(base.len() * times as usize);
        for k in 0..times {
            let off = k * self.length;
            out.extend(base.iter().map(|e| TimedEv { tick: e.tick + off, ev: e.ev }));
        }
        (out, self.length * times)
    }

    pub fn created_text(&self) -> String {
        // days since 1970 → y-m-d, local offset is not known without a time crate; show UTC
        let secs = self.created;
        let days = (secs / 86400) as i64;
        let (y, m, d) = civil_from_days(days);
        let hm = secs % 86400;
        format!("{y:04}-{m:02}-{d:02} {:02}:{:02} UTC", hm / 3600, (hm % 3600) / 60)
    }
}

fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719468;
    let era = z.div_euclid(146097);
    let doe = z.rem_euclid(146097);
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

// ------------------------------------------------------------ storage

pub fn dir(root: &Path) -> PathBuf {
    root.join("Recordings")
}

/// A name that can be used as a file name on every platform.
pub fn safe_file_name(name: &str) -> String {
    let s: String = name
        .trim()
        .chars()
        .map(|c| if c.is_control() || "<>:\"/\\|?*".contains(c) { '_' } else { c })
        .collect();
    let s = s.trim_matches(|c| c == '.' || c == ' ').to_string();
    if s.is_empty() { "Untitled".into() } else { s }
}

/// `dir/stem.ext`, or `dir/stem (2).ext` and so on if that already exists.
pub fn unique_path(dir: &Path, stem: &str, ext: &str) -> PathBuf {
    let first = dir.join(format!("{stem}{ext}"));
    if !first.exists() {
        return first;
    }
    for i in 2.. {
        let p = dir.join(format!("{stem} ({i}){ext}"));
        if !p.exists() {
            return p;
        }
    }
    unreachable!()
}

/// Save a take. A new take gets a fresh file; a take loaded from disk is written in place.
pub fn save(root: &Path, take: &mut Take) -> Result<PathBuf, String> {
    let d = dir(root);
    std::fs::create_dir_all(&d).map_err(|e| e.to_string())?;
    let path = match &take.path {
        Some(p) => p.clone(),
        None => unique_path(&d, &safe_file_name(&take.name), EXT),
    };
    let txt = serde_json::to_string(take).map_err(|e| e.to_string())?;
    std::fs::write(&path, txt).map_err(|e| e.to_string())?;
    take.path = Some(path.clone());
    Ok(path)
}

pub fn load(path: &Path) -> Result<Take, String> {
    let txt = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
    let mut t: Take = serde_json::from_str(&txt).map_err(|e| e.to_string())?;
    t.migrate();
    t.path = Some(path.to_path_buf());
    Ok(t)
}

/// Every take in the folder, newest first.
pub fn list(root: &Path) -> Vec<Take> {
    let mut v = vec![];
    if let Ok(rd) = std::fs::read_dir(dir(root)) {
        for e in rd.filter_map(|e| e.ok()) {
            let p = e.path();
            if p.file_name().and_then(|n| n.to_str()).map(|n| n.ends_with(EXT)).unwrap_or(false) {
                if let Ok(t) = load(&p) {
                    v.push(t);
                }
            }
        }
    }
    v.sort_by(|a, b| b.created.cmp(&a.created).then_with(|| a.name.cmp(&b.name)));
    v
}

/// Rename a take and its file.
pub fn rename(root: &Path, take: &mut Take, new_name: &str) -> Result<(), String> {
    let new_name = new_name.trim();
    if new_name.is_empty() {
        return Err("The name is empty.".into());
    }
    let old = take.path.take();
    take.name = new_name.to_string();
    let d = dir(root);
    let target = unique_path(&d, &safe_file_name(new_name), EXT);
    take.path = Some(target);
    save(root, take)?;
    if let Some(o) = old {
        if Some(&o) != take.path.as_ref() {
            let _ = std::fs::remove_file(o);
        }
    }
    Ok(())
}

pub fn delete(take: &Take) -> Result<(), String> {
    match &take.path {
        Some(p) => std::fs::remove_file(p).map_err(|e| e.to_string()),
        None => Ok(()),
    }
}

/// "Take N" with the next free number.
pub fn next_name(existing: &[Take]) -> String {
    let mut n = 1;
    loop {
        let name = format!("Take {n}");
        if !existing.iter().any(|t| t.name == name) {
            return name;
        }
        n += 1;
    }
}
