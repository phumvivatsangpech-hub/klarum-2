//! Chord progressions: a list of chords (each one the MIDI keys it plays, so any chord can be
//! edited note by note), how long and how each is played, and a key. They are named with the
//! chord engine, matched against scales, turned into MIDI clips for the studio, and read from /
//! written to `.klprog.json` files that the Chord Companion app writes too.
use crate::chord;
use crate::dsp::engine::Ev;
use crate::project::MidiClip;
use crate::record::{self, Take, TimedEv, PPQ};
use crate::theory::{self, ChordRef, Note, Notation};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

pub const FORMAT: &str = "chord-progression";
pub const EXT: &str = "klprog.json";
/// Folder (inside Download) the two apps exchange progressions through.
pub const SHARED_FOLDER: &str = "Chord Companion";

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ProgChord {
    /// Name when it was saved (informational: it's worked out again from the notes).
    pub name: String,
    /// The MIDI keys played, lowest first.
    pub notes: Vec<u8>,
    /// Beats per strike.
    pub beats: f32,
    /// How many times the chord is struck.
    pub strikes: u32,
    /// Play the notes one after another in each strike.
    pub arpeggio: bool,
    /// An extra bass key below the chord (slash chords), if any.
    pub bass: Option<u8>,
}

impl Default for ProgChord {
    fn default() -> Self {
        ProgChord { name: String::new(), notes: vec![60, 64, 67], beats: 1.0, strikes: 4, arpeggio: false, bass: None }
    }
}

impl ProgChord {
    pub fn from_notes(mut notes: Vec<u8>) -> ProgChord {
        notes.sort_unstable();
        notes.dedup();
        let mut c = ProgChord { notes, ..Default::default() };
        c.name = c.detect_name();
        c
    }

    /// A chord of the dictionary at an octave (4 = middle C's octave).
    pub fn from_ref(cref: ChordRef, octave: i32) -> ProgChord {
        let th = chord::engine();
        let notes = th
            .instance(cref)
            .map(|i| i.values.iter().map(|v| ((octave + 1) * 12 + v).clamp(0, 127) as u8).collect())
            .unwrap_or_else(|| vec![60, 64, 67]);
        let mut c = ProgChord { notes, ..Default::default() };
        c.name = th.chord_name(&cref, Notation::English);
        c
    }

    pub fn detect_name(&self) -> String {
        let mut keys = self.notes.clone();
        if let Some(b) = self.bass {
            keys.push(b);
        }
        match chord::detect(&keys) {
            Some(c) => c.name,
            None => "—".into(),
        }
    }

    /// The best dictionary chord for the notes (root, type, inversion), if any.
    pub fn detect_ref(&self) -> Option<ChordRef> {
        if self.notes.len() < 2 {
            return None;
        }
        let input: Vec<i32> = self.notes.iter().map(|k| *k as i32).collect();
        chord::engine().reverse(&input, false, false, None, theory::TypeFilter::All).first().copied()
    }

    pub fn ticks(&self) -> u32 {
        ((self.beats.max(0.125) * self.strikes.max(1) as f32) * PPQ as f32).round() as u32
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Progression {
    pub format: String,
    pub version: u32,
    pub name: String,
    pub bpm: f32,
    /// Key: root (letter 0..6 from C, accidental) and scale id of the scale dictionary.
    pub key: Option<(i32, i32, u32)>,
    pub chords: Vec<ProgChord>,
    #[serde(skip)]
    pub path: Option<PathBuf>,
}

impl Default for Progression {
    fn default() -> Self {
        Progression { format: FORMAT.into(), version: 1, name: "Progression".into(), bpm: 120.0, key: None, chords: vec![], path: None }
    }
}

/// How the chords are played when they become a clip.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Style {
    /// Strikes and arpeggio as set on each chord.
    AsWritten,
    /// One long chord for the chord's whole length.
    Sustain,
    /// Eighth-note pulses.
    Pulse,
    ArpUp,
    ArpDown,
    ArpUpDown,
}

impl Style {
    pub const ALL: [Style; 6] = [Style::AsWritten, Style::Sustain, Style::Pulse, Style::ArpUp, Style::ArpDown, Style::ArpUpDown];
    pub fn label(&self) -> &'static str {
        match self {
            Style::AsWritten => "As written",
            Style::Sustain => "Sustained",
            Style::Pulse => "8th pulses",
            Style::ArpUp => "Arp up",
            Style::ArpDown => "Arp down",
            Style::ArpUpDown => "Arp up-down",
        }
    }
}

impl Progression {
    pub fn length(&self) -> u32 {
        self.chords.iter().map(|c| c.ticks()).sum()
    }

    /// Where each chord starts (ticks), plus the end.
    pub fn starts(&self) -> Vec<u32> {
        let mut v = vec![0];
        let mut t = 0;
        for c in &self.chords {
            t += c.ticks();
            v.push(t);
        }
        v
    }

    pub fn key_note(&self) -> Option<(Note, u32)> {
        self.key.map(|(l, a, id)| (Note::new(l, a), id))
    }

    /// The chords as a clip (and a bass clip when asked), repeated `times`.
    pub fn to_clips(&self, style: Style, times: u32, with_bass: bool) -> (MidiClip, Option<MidiClip>) {
        let mut chords = MidiClip { name: self.name.clone(), start: 0, len: 1, ..Default::default() };
        let mut bass = MidiClip { name: format!("{} bass", self.name), start: 0, len: 1, ..Default::default() };
        let mut t = 0u32;
        for _ in 0..times.max(1) {
            for c in &self.chords {
                let len = c.ticks();
                let keys = &c.notes;
                if !keys.is_empty() {
                    let vel = 0.75;
                    let mut push = |key: u8, start: u32, l: u32| {
                        chords.notes.push(crate::project::Note { key, start, len: l.max(1), vel });
                    };
                    match style {
                        Style::Sustain => keys.iter().for_each(|k| push(*k, t, len)),
                        Style::Pulse => {
                            let step = PPQ / 2;
                            let mut s = 0;
                            while s < len {
                                let l = (step * 9 / 10).min(len - s);
                                keys.iter().for_each(|k| push(*k, t + s, l));
                                s += step;
                            }
                        }
                        Style::ArpUp | Style::ArpDown | Style::ArpUpDown => {
                            let mut order: Vec<u8> = keys.clone();
                            if style == Style::ArpDown {
                                order.reverse();
                            }
                            if style == Style::ArpUpDown && keys.len() > 2 {
                                order.extend(keys.iter().rev().skip(1).take(keys.len() - 2));
                            }
                            let step = PPQ / 4;
                            let mut s = 0;
                            let mut i = 0;
                            while s < len {
                                push(order[i % order.len()], t + s, step.min(len - s));
                                s += step;
                                i += 1;
                            }
                        }
                        Style::AsWritten => {
                            let hit = ((c.beats.max(0.125)) * PPQ as f32).round() as u32;
                            for r in 0..c.strikes.max(1) {
                                let at = t + r * hit;
                                if c.arpeggio {
                                    let d = (hit / keys.len() as u32).max(1);
                                    for (j, k) in keys.iter().enumerate() {
                                        push(*k, at + j as u32 * d, d);
                                    }
                                } else {
                                    keys.iter().for_each(|k| push(*k, at, hit));
                                }
                            }
                        }
                    }
                }
                if with_bass || c.bass.is_some() {
                    let b = c.bass.or_else(|| {
                        // the root an octave below the chord
                        let root = c.detect_ref().map(|r| r.root.pc() as u8).unwrap_or(c.notes.first().copied().unwrap_or(48) % 12);
                        let low = c.notes.first().copied().unwrap_or(60);
                        let mut k = (low / 12) * 12 + root;
                        while k >= low {
                            k = k.saturating_sub(12);
                        }
                        if k < 24 {
                            k += 12;
                        }
                        Some(k)
                    });
                    if let Some(b) = b {
                        let target = if c.bass.is_some() && !with_bass { &mut chords } else { &mut bass };
                        target.notes.push(crate::project::Note { key: b, start: t, len: len.max(1), vel: 0.8 });
                    }
                }
                t += len;
            }
        }
        chords.len = t.max(1);
        bass.len = t.max(1);
        chords.notes.sort_by_key(|n| (n.start, n.key));
        (chords, if with_bass { Some(bass) } else { None })
    }

    /// Group the notes of a clip into chords: notes starting together form one chord; it lasts
    /// until the next chord starts. The same chord struck again in a row becomes more strikes.
    pub fn from_clip(c: &MidiClip, name: &str, bpm: f32) -> Progression {
        let mut notes = c.notes.clone();
        notes.sort_by_key(|n| (n.start, n.key));
        let tol = PPQ / 8;
        let mut groups: Vec<(u32, Vec<u8>)> = vec![];
        for n in &notes {
            match groups.last_mut() {
                Some((s, keys)) if n.start <= *s + tol => {
                    if !keys.contains(&n.key) {
                        keys.push(n.key);
                    }
                }
                _ => groups.push((n.start, vec![n.key])),
            }
        }
        let mut p = Progression { name: name.to_string(), bpm, ..Default::default() };
        for (i, (s, keys)) in groups.iter().enumerate() {
            let end = groups.get(i + 1).map(|g| g.0).unwrap_or(c.len.max(*s + PPQ));
            let beats = ((end - s) as f32 / PPQ as f32 * 4.0).round().max(1.0) / 4.0;
            let mut ch = ProgChord::from_notes(keys.clone());
            ch.beats = beats;
            ch.strikes = 1;
            match p.chords.last_mut() {
                Some(prev) if prev.notes == ch.notes && (prev.beats - ch.beats).abs() < 0.01 => prev.strikes += 1,
                _ => p.chords.push(ch),
            }
        }
        p
    }

    /// Standard MIDI file (tempo track + one chord track, + bass when asked).
    pub fn to_midi(&self, style: Style, with_bass: bool) -> Vec<u8> {
        let (c, b) = self.to_clips(style, 1, with_bass);
        let mut take = Take { name: self.name.clone(), bpm: self.bpm, length: c.len, ..Default::default() };
        let mut chords = record::Layer::new(crate::patch::Patch::default(), c.events());
        chords.patch.name = format!("{} chords", self.name);
        take.layers.push(chords);
        if let Some(b) = b {
            let mut l = record::Layer::new(crate::patch::Patch::default(), b.events());
            l.patch.name = format!("{} bass", self.name);
            take.layers.push(l);
        }
        crate::export::midi(&take, 1)
    }
}

// ------------------------------------------------------------ scale suggestions

#[derive(Clone, Debug)]
pub struct ScaleFit {
    pub root: Note,
    pub id: u32,
    pub name: String,
    /// Share of the progression's notes (weighted by how many chords use them) in the scale.
    pub fit: f32,
}

impl ScaleFit {
    pub fn label(&self) -> String {
        format!("{} {}", theory::note_name(self.root, Notation::English), clean_name(&self.name))
    }
}

/// Scales and modes that suit the progression: first those holding every note (ranked as the
/// piano app ranks its scale lookup, with the first chord's root as the likely tonic), then
/// common scales that miss a note or two.
pub fn suggest_scales(p: &Progression) -> Vec<ScaleFit> {
    let th = chord::engine();
    let mut weight = [0f32; 12];
    for c in &p.chords {
        let mut seen = [false; 12];
        for k in c.notes.iter().chain(c.bass.iter()) {
            seen[(*k % 12) as usize] = true;
        }
        for (pc, s) in seen.iter().enumerate() {
            if *s {
                weight[pc] += 1.0;
            }
        }
    }
    let total: f32 = weight.iter().sum();
    if total == 0.0 {
        return vec![];
    }
    let used: Vec<i32> = (0..12).filter(|pc| weight[*pc as usize] > 0.0).collect();
    let tonic = p.chords.first().and_then(|c| c.detect_ref()).map(|r| r.root.value()).unwrap_or_else(|| used[0]);
    let mut full: Vec<(i32, ScaleFit)> = vec![];
    let mut part: Vec<(i32, ScaleFit)> = vec![];
    for s in th.scales.iter() {
        let popular = theory::POPULAR_SCALES.contains(&s.id);
        for root in theory::ROOTS17 {
            let pcs = th.scale_pcs(s, root);
            let fit: f32 = used.iter().filter(|pc| pcs.contains(pc)).map(|pc| weight[*pc as usize]).sum::<f32>() / total;
            let rank = th.scale_rank(tonic, used.len(), s, root);
            let sf = ScaleFit { root, id: s.id, name: s.name.clone(), fit };
            if fit > 0.999 {
                full.push((rank, sf));
            } else if popular && fit >= 0.7 {
                part.push((rank, sf));
            }
        }
    }
    full.sort_by_key(|x| x.0);
    full.truncate(24);
    part.sort_by(|a, b| b.1.fit.partial_cmp(&a.1.fit).unwrap_or(std::cmp::Ordering::Equal).then(a.0.cmp(&b.0)));
    part.truncate(8);
    full.into_iter().chain(part).map(|x| x.1).collect()
}

/// Modes that fit one chord, on the chord's own root (chord-scale choices for soloing).
pub fn modes_for_chord(c: &ProgChord) -> Vec<ScaleFit> {
    let th = chord::engine();
    let Some(r) = c.detect_ref() else { return vec![] };
    let input: Vec<i32> = c.notes.iter().map(|k| *k as i32).collect();
    th.find_scales(&input, Some(r.root.base()))
        .into_iter()
        .filter(|(_, id)| theory::POPULAR_SCALES.contains(id))
        .take(8)
        .filter_map(|(root, id)| th.scale(id).map(|s| ScaleFit { root, id, name: s.name.clone(), fit: 1.0 }))
        .collect()
}

/// Scale names use ▲ / ▼ for the ascending / descending forms; the app font has no such
/// glyphs, so they're written as words.
pub fn clean_name(n: &str) -> String {
    n.replace('▲', "(up)").replace('▼', "(down)")
}

/// The scale's notes spelled (e.g. "A B C D E F G"), without the closing octave.
pub fn scale_note_names(root: Note, id: u32) -> String {
    let th = chord::engine();
    let Some(s) = th.scale(id) else { return String::new() };
    let mut v = th.scale_notes(s, root);
    v.pop();
    v.iter().map(|n| theory::note_name(*n, Notation::English)).collect::<Vec<_>>().join(" ")
}

/// Keys to play the scale once up (with the octave) and back down, from `octave`.
pub fn scale_run(root: Note, id: u32, octave: i32) -> Vec<u8> {
    let th = chord::engine();
    let Some(s) = th.scale(id) else { return vec![] };
    let up: Vec<u8> = th.scale_values(s, root).iter().map(|v| ((octave + 1) * 12 + v).clamp(0, 127) as u8).collect();
    let mut run = up.clone();
    run.extend(up.iter().rev().skip(1));
    run
}

/// Pitch classes of a scale.
pub fn scale_pcs(root: Note, id: u32) -> Vec<i32> {
    let th = chord::engine();
    th.scale(id).map(|s| th.scale_pcs(s, root)).unwrap_or_default()
}

/// Chords of a key (triads and sevenths on each degree) with their roman numerals.
pub fn key_chords(root: Note, id: u32, sevenths: bool) -> Vec<(String, ChordRef)> {
    let th = chord::engine();
    let Some(s) = th.scale(id) else { return vec![] };
    let h = th.harmonize(s, root);
    let list = if sevenths { h.sevenths } else { h.triads };
    list.into_iter().map(|x| (x.label, x.cref)).collect()
}

pub fn roman(p: &Progression, c: &ProgChord) -> String {
    let (Some((root, _)), Some(r)) = (p.key_note(), c.detect_ref()) else { return String::new() };
    chord::engine().roman(root, &r)
}

// ------------------------------------------------------------ MIDI files

/// Read a standard MIDI file: its tempo and its tracks with notes, as clips at the studio's
/// resolution (named after the track names).
pub fn read_midi(bytes: &[u8]) -> Result<(f32, Vec<MidiClip>), String> {
    use midly::{MetaMessage, MidiMessage, Smf, Timing, TrackEventKind};
    let smf = Smf::parse(bytes).map_err(|e| format!("not a MIDI file ({e})"))?;
    let ppq = match smf.header.timing {
        Timing::Metrical(t) => t.as_int() as u64,
        Timing::Timecode(..) => return Err("MIDI files timed in SMPTE frames aren't supported".into()),
    };
    let scale = |t: u64| (t * PPQ as u64 / ppq.max(1)) as u32;
    let mut bpm = 120.0f32;
    let mut clips = vec![];
    for (ti, track) in smf.tracks.iter().enumerate() {
        let mut t = 0u64;
        let mut name = format!("Track {}", ti + 1);
        let mut evs: Vec<TimedEv> = vec![];
        for e in track {
            t += e.delta.as_int() as u64;
            let tick = scale(t);
            match e.kind {
                TrackEventKind::Meta(MetaMessage::Tempo(us)) => {
                    if t == 0 || bpm == 120.0 {
                        bpm = (60_000_000.0 / us.as_int().max(1) as f64) as f32;
                    }
                }
                TrackEventKind::Meta(MetaMessage::TrackName(n)) => {
                    let s = String::from_utf8_lossy(n).trim().to_string();
                    if !s.is_empty() {
                        name = s;
                    }
                }
                TrackEventKind::Midi { message, .. } => match message {
                    MidiMessage::NoteOn { key, vel } if vel.as_int() > 0 => evs.push(TimedEv { tick, ev: Ev::NoteOn(key.as_int(), vel.as_int() as f32 / 127.0) }),
                    MidiMessage::NoteOn { key, .. } | MidiMessage::NoteOff { key, .. } => evs.push(TimedEv { tick, ev: Ev::NoteOff(key.as_int()) }),
                    MidiMessage::PitchBend { bend } => evs.push(TimedEv { tick, ev: Ev::Bend(bend.as_f32()) }),
                    MidiMessage::Controller { controller, value } => evs.push(TimedEv { tick, ev: Ev::Cc(controller.as_int(), value.as_int() as f32 / 127.0) }),
                    MidiMessage::ChannelAftertouch { vel } => evs.push(TimedEv { tick, ev: Ev::Aftertouch(vel.as_int() as f32 / 127.0) }),
                    _ => {}
                },
                _ => {}
            }
        }
        if !evs.iter().any(|e| matches!(e.ev, Ev::NoteOn(..))) {
            continue;
        }
        let end = evs.iter().map(|e| e.tick).max().unwrap_or(0);
        let len = end.div_ceil(record::ticks_per_bar()).max(1) * record::ticks_per_bar();
        let mut clip = MidiClip::from_events(0, len, &evs);
        clip.name = name;
        clips.push(clip);
    }
    if clips.is_empty() {
        return Err("the MIDI file has no notes".into());
    }
    Ok((bpm.clamp(20.0, 300.0), clips))
}

// ------------------------------------------------------------ files

pub fn dir(root: &Path) -> PathBuf {
    root.join("Progressions")
}

/// Download/Chord Companion: where the Chord Companion app puts the progressions it exports.
pub fn shared_dir() -> Option<PathBuf> {
    #[cfg(target_os = "android")]
    {
        let root = crate::android::call_checked("storageRoot").unwrap_or_else(|_| "/storage/emulated/0".into());
        Some(PathBuf::from(root).join("Download").join(SHARED_FOLDER))
    }
    #[cfg(not(target_os = "android"))]
    {
        let home = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME"))?;
        Some(PathBuf::from(home).join("Downloads").join(SHARED_FOLDER))
    }
}

pub fn parse(text: &str) -> Result<Progression, String> {
    let p: Progression = serde_json::from_str(text).map_err(|e| format!("not a chord progression file ({e})"))?;
    if p.format != FORMAT && !p.format.is_empty() {
        return Err(format!("unknown format \"{}\"", p.format));
    }
    Ok(p)
}

pub fn load(path: &Path) -> Result<Progression, String> {
    let text = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
    let mut p = parse(&text)?;
    p.path = Some(path.to_path_buf());
    Ok(p)
}

/// Read a progression file, or make one from a MIDI file (its first track with notes).
pub fn import_file(path: &Path) -> Result<Progression, String> {
    let lower = path.to_string_lossy().to_lowercase();
    let stem = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    let stem = stem.trim_end_matches(".klprog.json").trim_end_matches(".json").trim_end_matches(".mid").trim_end_matches(".midi").to_string();
    if lower.ends_with(".mid") || lower.ends_with(".midi") {
        let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
        let (bpm, clips) = read_midi(&bytes)?;
        return Ok(Progression::from_clip(&clips[0], &stem, bpm));
    }
    let mut p = load(path)?;
    p.path = None;
    if p.name.trim().is_empty() {
        p.name = stem;
    }
    Ok(p)
}

pub fn save(root: &Path, p: &mut Progression) -> Result<PathBuf, String> {
    let d = dir(root);
    std::fs::create_dir_all(&d).map_err(|e| e.to_string())?;
    let path = match &p.path {
        Some(x) => x.clone(),
        None => record::unique_path(&d, &record::safe_file_name(&p.name), &format!(".{EXT}")),
    };
    p.format = FORMAT.into();
    p.version = 1;
    for c in p.chords.iter_mut() {
        c.name = c.detect_name();
    }
    let text = serde_json::to_string_pretty(p).map_err(|e| e.to_string())?;
    std::fs::write(&path, text).map_err(|e| e.to_string())?;
    p.path = Some(path.clone());
    Ok(path)
}

pub fn list(root: &Path) -> Vec<Progression> {
    let mut v: Vec<Progression> = std::fs::read_dir(dir(root))
        .map(|rd| rd.filter_map(|e| e.ok()).map(|e| e.path()).filter(|p| p.to_string_lossy().ends_with(EXT)).filter_map(|p| load(&p).ok()).collect())
        .unwrap_or_default();
    v.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    v
}

pub fn delete(p: &Progression) -> Result<(), String> {
    match &p.path {
        Some(x) => std::fs::remove_file(x).map_err(|e| e.to_string()),
        None => Ok(()),
    }
}

/// Files in the shared folder (progressions and MIDI files), newest first.
pub fn shared_files() -> Vec<PathBuf> {
    let Some(d) = shared_dir() else { return vec![] };
    let mut v: Vec<(std::time::SystemTime, PathBuf)> = std::fs::read_dir(&d)
        .map(|rd| {
            rd.filter_map(|e| e.ok())
                .map(|e| e.path())
                .filter(|p| {
                    let l = p.to_string_lossy().to_lowercase();
                    l.ends_with(".json") || l.ends_with(".mid") || l.ends_with(".midi")
                })
                .map(|p| (std::fs::metadata(&p).and_then(|m| m.modified()).unwrap_or(std::time::UNIX_EPOCH), p))
                .collect()
        })
        .unwrap_or_default();
    v.sort_by(|a, b| b.0.cmp(&a.0));
    v.into_iter().map(|x| x.1).collect()
}

/// A few progressions to start from.
pub fn examples() -> Vec<Progression> {
    let mk = |name: &str, chords: &[(i32, i32, u32)], key: (i32, i32, u32)| {
        let mut p = Progression { name: name.into(), key: Some(key), ..Default::default() };
        for (l, a, id) in chords {
            p.chords.push(ProgChord::from_ref(ChordRef { root: Note::new(*l, *a), id: *id, inv: 0 }, 4));
        }
        p
    };
    let major = (0, 0, theory::MAJOR_SCALE_ID);
    vec![
        mk("Pop I-V-vi-IV", &[(0, 0, 10), (4, 0, 10), (5, 0, 11), (3, 0, 10)], major),
        mk("Jazz ii-V-I", &[(1, 0, 20), (4, 0, 19), (0, 0, 22), (0, 0, 22)], major),
        mk("Minor i-VI-III-VII", &[(5, 0, 11), (3, 0, 10), (0, 0, 10), (4, 0, 10)], (5, 0, 3)),
    ]
}
