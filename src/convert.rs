//! Turns preset files from the original synth (which the person owns) into WaveCraft patches.
//! Value mappings were worked out from how the person's own preset library uses them; the
//! ones that are guesses say "estimated".
use crate::import::read_raw;
use crate::patch::*;
use serde_json::{Map, Value};
use std::path::{Path, PathBuf};

/// One preset file found in the person's library (converted only when picked).
#[derive(Clone, Debug)]
pub struct Entry {
    pub path: PathBuf,
    pub name: String,
    pub category: String,
}

/// Category prefix of imported presets in the preset menu.
pub const IMPORTED: &str = "Imported";

/// Find every preset file under a library folder. Folder names become menu groups (without
/// "Presets" and "Factory"). Only file names are read here, so even large libraries list quickly.
pub fn scan(folder: &Path) -> Vec<Entry> {
    let mut out = vec![];
    walk(folder, folder, 0, &mut out);
    out.sort_by(|a, b| (a.category.to_lowercase(), a.name.to_lowercase()).cmp(&(b.category.to_lowercase(), b.name.to_lowercase())));
    out
}

fn walk(base: &Path, dir: &Path, depth: usize, out: &mut Vec<Entry>) {
    if depth > 8 || out.len() > 20000 {
        return;
    }
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    let mut items: Vec<PathBuf> = rd.filter_map(|e| e.ok()).map(|e| e.path()).collect();
    items.sort();
    for p in items {
        if p.is_dir() {
            walk(base, &p, depth + 1, out);
        } else if p.extension().map(|x| x.eq_ignore_ascii_case("SerumPreset")).unwrap_or(false) {
            let rel = p.parent().and_then(|d| d.strip_prefix(base).ok()).map(|r| r.to_path_buf()).unwrap_or_default();
            let parts: Vec<String> = rel
                .components()
                .map(|c| c.as_os_str().to_string_lossy().to_string())
                .filter(|c| !c.eq_ignore_ascii_case("Factory") && !c.eq_ignore_ascii_case("Presets"))
                .collect();
            let category = if parts.is_empty() { IMPORTED.to_string() } else { format!("{IMPORTED}/{}", parts.join("/")) };
            let name = p.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
            out.push(Entry { path: p, name, category });
        }
    }
}

/// The library's "Tables" folder: next to the presets folder, a few levels up.
fn find_tables(preset: &Path) -> Option<PathBuf> {
    let mut d = preset.parent();
    for _ in 0..6 {
        let dir = d?;
        if dir.join("Tables").is_dir() {
            return Some(dir.join("Tables"));
        }
        d = dir.parent();
    }
    None
}

/// A wavetable file named by a preset, inside the library's Tables folder. Paths may start
/// with slashes; when the folder differs, a file with the same name one or two folders down is used.
fn find_table_file(tables: &Path, rel: &str) -> Option<PathBuf> {
    let rel = rel.trim_start_matches(['/', '\\']);
    let direct = tables.join(rel);
    if direct.is_file() {
        return Some(direct);
    }
    let file = Path::new(rel).file_name()?;
    let mut dirs = vec![tables.to_path_buf()];
    for _ in 0..2 {
        let mut next = vec![];
        for d in &dirs {
            let f = d.join(file);
            if f.is_file() {
                return Some(f);
            }
            if let Ok(rd) = std::fs::read_dir(d) {
                next.extend(rd.filter_map(|e| e.ok()).map(|e| e.path()).filter(|p| p.is_dir()));
            }
        }
        dirs = next;
    }
    None
}

type Obj = Map<String, Value>;

fn obj(v: Option<&Value>) -> Option<&Obj> {
    v?.get("plainParams")?.as_object()
}
fn num(m: Option<&Obj>, k: &str) -> Option<f32> {
    m?.get(k)?.as_f64().map(|x| x as f32).filter(|x| x.is_finite())
}
fn txt<'a>(m: Option<&'a Obj>, k: &str) -> Option<&'a str> {
    m?.get(k)?.as_str()
}
fn on(m: Option<&Obj>, k: &str) -> bool {
    num(m, k).unwrap_or(0.0) > 0.5
}

fn warp_mode(s: &str) -> WarpMode {
    use WarpMode::*;
    match s {
        "kSync" => Sync,
        "kBendPos" => BendPos,
        "kBendNeg" => BendNeg,
        "kBendPosNeg" => BendPosNeg,
        "kPWM" => Pwm,
        "kASYMPos" => AsymPos,
        "kASYMNeg" => AsymNeg,
        "kASYMPosNeg" => AsymPosNeg,
        "kFlip" => Flip,
        "kQuantize" => Quantize,
        "kMirror" => Mirror,
        "kFilterLPF" => Lpf,
        "kFilterHPF" => Hpf,
        "kDistTube" | "kDistTapeSat" => DistTube,
        "kDistSoftClip" | "kDistSoftSat" => DistSoftClip,
        "kDistHardClip" | "kDistStompBox" => DistHardClip,
        "kDistDiode1" | "kDistDiode2" => DistDiode,
        "kDistLinFold" => DistLinFold,
        "kDistSinFold" => DistSinFold,
        "kDistZeroSquare" => DistZeroSquare,
        "kDistAsym" => DistAsym,
        "kDistRectify" => DistRectify,
        "kDistSineShaper" => DistSineShaper,
        s if s.starts_with("kFM") && s.contains("SUB") => FmSub,
        s if s.starts_with("kFM") && s.contains("NOISE") => FmNoise,
        s if s.starts_with("kFM") => FmOsc,
        s if s.starts_with("kPD") || s == "kSelfPD" => PdSelf,
        s if s.starts_with("kAM") && s.contains("SUB") => AmSub,
        s if s.starts_with("kAM") => AmOsc,
        s if s.starts_with("kRM") && s.contains("SUB") => RmSub,
        s if s.starts_with("kRM") => RmOsc,
        _ => Off,
    }
}

/// The original's filter type names -> WaveCraft's filter list.
pub fn filter_index(s: &str) -> usize {
    match s {
        "MgL6" => 0,
        "MgL12" | "DJMixer" => 1,
        "MgL18" => 2,
        "MgL24" => 3,
        "L6" => 4,
        "L12" | "PZ_SVF" => 5,
        "L18" => 6,
        "L24" | "Exp" => 7,
        "H6" => 8,
        "H12" => 9,
        "H18" => 10,
        "H24" => 11,
        "B12" | "ExpBPF" => 12,
        "B24" => 13,
        "P12" | "PP12" => 14,
        "P24" => 15,
        "N12" => 16,
        "N24" => 17,
        "LH6" => 18,
        "LH12" => 19,
        "LB12" | "LBH24" => 20,
        "LP12" | "LPH12" => 21,
        "LN12" | "LNH24" => 22,
        "HB12" => 23,
        "HP12" => 24,
        "HN12" => 25,
        "BP12" | "BPN12" => 26,
        "BN12" | "NN12" => 27,
        "RM" => 37,
        "Scream" => 40,
        "LadderMg" | "DirtyMg" => 41,
        "LadderAcid" => 42,
        "LadderEMS" => 43,
        "LadderDiode" => 44,
        "BandReject" => 45,
        s if s.starts_with("CombH") => 31,
        s if s.starts_with("CombL") => 30,
        s if s.starts_with("CombN") => 29,
        s if s.starts_with("Comb") => 28,
        s if s.starts_with("FlangeN") => 33,
        s if s.starts_with("Flange") => 32,
        s if s.starts_with("Phase12") => 34,
        s if s.starts_with("Phase48") => 36,
        s if s.starts_with("Phase") || s == "Diffuser" || s == "Allpasses" || s == "Reverb1" => 35,
        s if s.starts_with("SNH") => 38,
        s if s.starts_with("Formant") || s == "Wsp" => 39,
        _ => 1,
    }
}

/// Modulation source numbers, worked out from how the library presets use them (estimated):
/// 1 mod wheel, 2-5 envelopes, 6-15 LFOs, 16 velocity, 17 note, 18 aftertouch,
/// 21/23 per-note random, 25-32 macros.
fn mod_source(id: i64) -> Option<ModSource> {
    Some(match id {
        1 => ModSource::ModWheel,
        2..=5 => ModSource::Env((id - 2) as u8),
        6..=15 => ModSource::Lfo((id - 6) as u8),
        16 => ModSource::Velocity,
        17 => ModSource::Note,
        18 => ModSource::Aftertouch,
        19 => ModSource::PitchBend,
        21 | 23 => ModSource::Random,
        25..=32 => ModSource::Macro((id - 25) as u8),
        _ => return None,
    })
}

const DIST_MODES: [&str; 18] = [
    "kTube", "kSoftClip", "kHardClip", "kDiode1", "kDiode2", "kLinFold", "kSinFold", "kZeroSquare", "kDownsample", "kAsym",
    "kRectify", "kXShaper", "kXShaperAsym", "kSineShaper", "kStompBox", "kTapeSat", "kOverdrive", "kSoftSat",
];

fn fx_kind(name: &str) -> Option<FxKind> {
    Some(match name {
        "FXHyperD" => FxKind::Hyper,
        "FXDistortion" => FxKind::Distortion,
        "FXFlanger" => FxKind::Flanger,
        "FXPhaser" => FxKind::Phaser,
        "FXChorus" => FxKind::Chorus,
        "FXDelay" => FxKind::Delay,
        "FXComp" => FxKind::Compressor,
        "FXReverb" | "FXConv" => FxKind::Reverb,
        "FXEQ" => FxKind::Eq,
        "FXFilter" => FxKind::Filter,
        "FXBode" => FxKind::Bode,
        "FXUtils" => FxKind::Utility,
        _ => return None,
    })
}

fn db(v: f32) -> f32 {
    20.0 * v.max(1e-6).log10()
}

/// Index of the sync division whose length (in beats) is closest to `beats`.
fn nearest_div(divs: &[(&str, f32)], beats: f32) -> usize {
    let mut best = 0;
    let mut bd = f32::MAX;
    for (i, (_, b)) in divs.iter().enumerate() {
        let d = (b.ln() - beats.max(1e-4).ln()).abs();
        if d < bd {
            bd = d;
            best = i;
        }
    }
    best
}

/// One plain value of an original effect parameter -> (WaveCraft parameter index, value).
fn fx_param(src: &str, kind: FxKind, name: &str, v: f32, pp: Option<&Obj>) -> Option<(usize, f32)> {
    let defs = kind.params();
    let from_norm = |i: usize, n: f32| defs.get(i).map(|d| d.from_norm(n)).unwrap_or(n);
    let pct = v / 100.0;
    let conv = src == "FXConv";
    let r = match (kind, name) {
        (FxKind::Utility, "kParamWet") => return None,
        (_, "kParamWet") => (0, pct),
        (FxKind::Hyper, "kParamRate") => (1, pct),
        (FxKind::Hyper, "kParamDetune") => (2, pct),
        (FxKind::Hyper, "kParamUnison") => (3, v.max(1.0)),
        (FxKind::Hyper, "kParamRetrig") => (4, v),
        (FxKind::Hyper, "kParamDimESize") => (5, pct),
        (FxKind::Hyper, "kParamDimEWet") => (6, pct),
        (FxKind::Distortion, "kParamDrive") => (1, pct),
        (FxKind::Distortion, "kParamPrePost") => (3, v),
        (FxKind::Distortion, "kParamFreq") => (4, from_norm(4, v)),
        (FxKind::Distortion, "kParamBW") => (5, v / 7.575),
        (FxKind::Flanger, "kParamRate") | (FxKind::Phaser, "kParamRate") | (FxKind::Chorus, "kParamRate") => (1, v),
        (FxKind::Flanger, "kParamDepth") | (FxKind::Phaser, "kParamDepth") => (2, pct),
        (FxKind::Flanger, "kParamFeedback") => (3, pct * 0.95),
        (FxKind::Flanger, "kParamWidth") => (4, v / 360.0),
        (FxKind::Phaser, "kParamFreq") => (3, v),
        (FxKind::Phaser, "kParamFeedback") => (4, pct * 0.95),
        (FxKind::Phaser, "kParamWidth") => (5, v / 360.0),
        (FxKind::Chorus, "kParamDelay") => (2, v),
        (FxKind::Chorus, "kParamDelay2") => (3, v),
        (FxKind::Chorus, "kParamDepth") => (4, v),
        (FxKind::Chorus, "kParamFeedback") => (5, pct),
        (FxKind::Chorus, "kParamFilt") => (6, v),
        (FxKind::Delay, "kParamFeedback") => (1, pct),
        (FxKind::Delay, "kParamTimeL") | (FxKind::Delay, "kParamTimeR") => {
            let i = if name == "kParamTimeL" { 2 } else { 3 };
            let synced = num(pp, "kParamBeatSync").map(|b| b > 0.5).unwrap_or(true);
            if synced {
                // read as a fraction of a bar (estimated)
                let divs = &SYNC_DIVS[3..];
                let idx = nearest_div(divs, v * 4.0);
                (i, 1.0 - idx as f32 / (divs.len() - 1) as f32)
            } else {
                (i, ((v - 0.001) / 1.999).max(0.0).sqrt())
            }
        }
        (FxKind::Delay, "kParamMode") => (4, v.round()),
        (FxKind::Delay, "kParamFreq") => (5, v),
        (FxKind::Delay, "kParamBW") => (6, v / 8.25),
        (FxKind::Delay, "kParamBeatSync") => (7, v),
        (FxKind::Compressor, "kParamThresh") => (1, db(v)),
        (FxKind::Compressor, "kParamRatio") => (2, v),
        (FxKind::Compressor, "kParamAttack") => (3, v),
        (FxKind::Compressor, "kParamRelease") => (4, v),
        (FxKind::Compressor, "kParamMakeup") => (5, db(v)),
        (FxKind::Compressor, "kParamMultiband") => (6, v),
        (FxKind::Reverb, "kParamSize") if conv => (2, (v - 10.0) / 990.0),
        (FxKind::Reverb, "kParamSize") => (2, pct),
        (FxKind::Reverb, "kParamDecay") if conv => (3, v),
        (FxKind::Reverb, "kParamFeedback") => (3, from_norm(3, pct)),
        (FxKind::Reverb, "kParamPreDelay") | (FxKind::Reverb, "kParamPredelay") => (4, v * 1000.0),
        (FxKind::Reverb, "kParamDelay") => (4, v),
        (FxKind::Reverb, "kParamFreq") => (5, from_norm(5, pct)),
        (FxKind::Reverb, "kParamFreqB") => (6, from_norm(6, 1.0 - pct)),
        (FxKind::Reverb, "kParamWidth") => (7, pct),
        (FxKind::Eq, "kParamFreq1") => (0, v),
        (FxKind::Eq, "kParamGain1") => (1, v),
        (FxKind::Eq, "kParamReso1") => (2, pct),
        (FxKind::Eq, "kParamType1") => (3, v.round()),
        (FxKind::Eq, "kParamFreq2") => (4, v),
        (FxKind::Eq, "kParamGain2") => (5, v),
        (FxKind::Eq, "kParamReso2") => (6, pct),
        (FxKind::Eq, "kParamType2") => (7, v.round()),
        (FxKind::Filter, "kParamFreq") => (2, from_norm(2, v)),
        (FxKind::Filter, "kParamReso") => (3, pct),
        (FxKind::Filter, "kParamDrive") => (4, pct),
        (FxKind::Filter, "kParamVar") => (5, pct),
        (FxKind::Filter, "kParamStereo") => (6, (v - 50.0) / 50.0),
        (FxKind::Bode, "kParamShift") => (1, pct),
        (FxKind::Bode, "kParamFeedback") => (2, pct * 0.9),
        (FxKind::Bode, "kParamOutputWidth") => (3, pct),
        (FxKind::Utility, "kParamBalance") => (1, pct),
        (FxKind::Utility, "kParamWidth") => (2, pct),
        (FxKind::Utility, "kParamLFXover") => (3, if on(pp, "kParamLFMono") { v } else { 0.0 }),
        _ => return None,
    };
    let d = defs.get(r.0)?;
    Some((r.0, r.1.clamp(d.min.min(d.max), d.max.max(d.min))))
}

fn fx_module(src: &str, body: &Value) -> Option<FxModule> {
    let kind = fx_kind(src)?;
    let mut m = FxModule::new(kind);
    let pp = obj(Some(body));
    if let Some(map) = pp {
        for (k, v) in map {
            if let Some(x) = v.as_f64() {
                if let Some((i, val)) = fx_param(src, kind, k, x as f32, pp) {
                    m.p[i] = val;
                }
            }
        }
    }
    match kind {
        FxKind::Distortion => {
            if let Some(s) = txt(pp, "kParamMode") {
                m.p[2] = DIST_MODES.iter().position(|d| *d == s).unwrap_or(0) as f32;
            }
        }
        FxKind::Reverb => {
            m.p[1] = if src == "FXConv" {
                1.0
            } else {
                match txt(pp, "kParamType") {
                    Some("kHall") => 1.0,
                    Some("kVintage") => 2.0,
                    Some("kAbyss") => 3.0,
                    Some("kSpace") => 4.0,
                    _ => 0.0,
                }
            };
        }
        FxKind::Filter => {
            if let Some(s) = txt(pp, "kParamType") {
                m.p[1] = filter_index(s) as f32;
            }
        }
        _ => {}
    }
    m.on = num(pp, "kParamEnable").map(|e| e > 0.5).unwrap_or(true);
    Some(m)
}

fn write_wav_f32(path: &Path, samples: &[f32]) -> std::io::Result<()> {
    let data_len = (samples.len() * 4) as u32;
    let mut b = Vec::with_capacity(44 + data_len as usize);
    b.extend_from_slice(b"RIFF");
    b.extend_from_slice(&(36 + data_len).to_le_bytes());
    b.extend_from_slice(b"WAVEfmt ");
    b.extend_from_slice(&16u32.to_le_bytes());
    b.extend_from_slice(&3u16.to_le_bytes());
    b.extend_from_slice(&1u16.to_le_bytes());
    b.extend_from_slice(&44100u32.to_le_bytes());
    b.extend_from_slice(&(44100u32 * 4).to_le_bytes());
    b.extend_from_slice(&4u16.to_le_bytes());
    b.extend_from_slice(&32u16.to_le_bytes());
    b.extend_from_slice(b"data");
    b.extend_from_slice(&data_len.to_le_bytes());
    for s in samples {
        b.extend_from_slice(&s.to_le_bytes());
    }
    std::fs::write(path, b)
}

fn safe_name(s: &str) -> String {
    s.chars().map(|c| if c.is_alphanumeric() || c == ' ' || c == '-' || c == '_' { c } else { '_' }).collect::<String>().trim().to_string()
}

/// Wavetable name WaveCraft uses for a WAV file anywhere on disk.
pub fn file_table(path: &Path) -> String {
    format!("File:{}", path.display())
}

/// Convert one preset file into a WaveCraft patch. `table_dir` is where wavetables stored
/// inside preset files are written as WAV files. Returns the patch and notes on what could
/// only be approximated.
pub fn convert(path: &Path, table_dir: Option<&Path>) -> Result<(Patch, Vec<String>), String> {
    let raw = read_raw(path)?;
    let d = &raw.data;
    let mut p = Patch::default();
    let mut notes: Vec<String> = vec![];
    p.name = path.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| "Imported".into());
    p.author = raw.header.get("presetAuthor").and_then(|v| v.as_str()).unwrap_or("").to_string();
    p.category = IMPORTED.into();
    let tables = find_tables(path);
    let oscn = ["A", "B", "C"];

    // ---- wavetable oscillators
    for i in 0..NUM_OSC {
        let o = d.get(format!("Oscillator{i}"));
        let op = obj(o);
        {
            let osc = &mut p.osc[i];
            osc.wt_pos = 0.0;
            osc.on = num(op, "kParamEnable").map(|v| v > 0.5).unwrap_or(i == 0);
            if let Some(v) = num(op, "kParamVolume") { osc.level = v.clamp(0.0, 1.0); }
            if let Some(v) = num(op, "kParamPan") { osc.pan = (v / 50.0).clamp(-1.0, 1.0); }
            if let Some(v) = num(op, "kParamOctave") { osc.octave = v.round() as i32; }
            if let Some(v) = num(op, "kParamPitch") { osc.semi = v.round() as i32; }
            if let Some(v) = num(op, "kParamFine") { osc.fine = v.clamp(-100.0, 100.0); }
            if let Some(v) = num(op, "kParamCoarsePit") { osc.coarse = v.clamp(-64.0, 64.0); }
            if let Some(v) = num(op, "kParamUnison") { osc.unison = v.round().clamp(1.0, MAX_UNISON as f32) as u32; }
            if let Some(v) = num(op, "kParamDetune") { osc.detune = v.clamp(0.0, 1.0); }
            if let Some(v) = num(op, "kParamDetuneWid") { osc.blend = (v / 100.0).clamp(0.0, 1.0); }
            if let Some(v) = num(op, "kParamUnisonStereo") { osc.width = (v.abs() / 100.0).clamp(0.0, 1.0); }
            if let Some(s) = txt(op, "kParamDetuneMode") {
                osc.detune_mode = match s {
                    "kDetuneSuper" => DetuneMode::Super,
                    "kDetuneExp" => DetuneMode::Exp,
                    "kDetuneInv" => DetuneMode::Inv,
                    "kDetuneRandom" => DetuneMode::Random,
                    _ => DetuneMode::Linear,
                };
            }
            if let Some(s) = txt(op, "kParamUnisonStack") {
                osc.stack = match s {
                    "kOctave1" => UnisonStack::Octave1,
                    "kOctave2" => UnisonStack::Octave2,
                    "kOctave3" => UnisonStack::Octave3,
                    "kOctaveFifth1" => UnisonStack::OctFifth1,
                    "kOctaveFifth2" => UnisonStack::OctFifth2,
                    "kOctaveFifth3" => UnisonStack::OctFifth3,
                    "kCenter12" => UnisonStack::Center12,
                    "kCenter24" => UnisonStack::Center24,
                    _ => UnisonStack::None,
                };
            }
        }
        if i == 0 {
            if let Some(v) = num(op, "kParamUnisonRange") { p.global.unison_range = v.clamp(0.0, 48.0); }
        }
        let name = p.name.clone();
        let osc = &mut p.osc[i];
        if let Some(t) = txt(op, "kParamType") {
            if osc.on {
                let what = match t {
                    "kOsc_MultiSample" => "multi-sample",
                    "kOsc_Sample" => "sample",
                    "kOsc_Granular" => "granular",
                    "kOsc_Spectral" => "spectral",
                    _ => "special",
                };
                notes.push(format!("Oscillator {} is a {what} oscillator; a wavetable plays instead.", oscn[i]));
            }
        }
        let wt = o.and_then(|o| o.get(format!("WTOsc{i}")));
        let wp = obj(wt);
        if let Some(v) = num(wp, "kParamTablePos") { osc.wt_pos = ((v - 1.0) / 255.0).clamp(0.0, 1.0); }
        if let Some(s) = txt(wp, "kParamWarpMenu") { osc.warp[0].mode = warp_mode(s); }
        if let Some(v) = num(wp, "kParamWarp") { osc.warp[0].amount = v.clamp(0.0, 1.0); }
        if let Some(s) = txt(wp, "kParamWarpMenu2") { osc.warp[1].mode = warp_mode(s); }
        if let Some(v) = num(wp, "kParamWarp2") { osc.warp[1].amount = v.clamp(0.0, 1.0); }
        if let Some(v) = num(wp, "kParamInitialPhase") { osc.phase = (v / 360.0).rem_euclid(1.0); }
        if let Some(v) = num(wp, "kParamRandomPhase") { osc.rand_phase = (v / 100.0).clamp(0.0, 1.0); }
        if let Some(v) = num(wp, "kParamUnisonWTPos") { osc.uni_wt_spread = (v / 100.0).clamp(-1.0, 1.0); }
        // the wavetable itself: stored inside the preset, or a file in the library's Tables folder
        let mut table: Option<String> = None;
        if let Some(arr) = wt.and_then(|w| w.get("embeddedWTData")).and_then(|v| v.as_array()) {
            let mut s: Vec<f32> = arr.iter().filter_map(|x| x.as_f64()).map(|x| x as f32).collect();
            let peak = s.iter().fold(0.0f32, |m, x| m.max(x.abs()));
            if peak > 1.0 {
                s.iter_mut().for_each(|x| *x /= peak);
            }
            if let (Some(dir), false) = (table_dir, s.is_empty()) {
                let _ = std::fs::create_dir_all(dir);
                let f = dir.join(format!("{} - {}.wav", safe_name(&name), oscn[i]));
                if write_wav_f32(&f, &s).is_ok() {
                    table = Some(file_table(&f));
                }
            }
        }
        if table.is_none() {
            let rel = wt.and_then(|w| w.get("relativePathToWT")).and_then(|v| v.as_str()).unwrap_or("S2 Tables/Default Shapes.wav");
            match tables.as_ref().and_then(|t| find_table_file(t, rel)) {
                Some(f) => table = Some(file_table(&f)),
                None if osc.on => notes.push(format!("Wavetable \"{rel}\" was not found next to the presets; a built-in one plays.")),
                None => {}
            }
        }
        if let Some(t) = table {
            osc.table = t;
        }
    }

    // ---- noise (oscillator 3) and sub (oscillator 4)
    {
        let o = d.get("Oscillator3");
        let op = obj(o);
        p.noise.on = on(op, "kParamEnable");
        p.noise.level = num(op, "kParamVolume").unwrap_or(0.75).clamp(0.0, 1.0);
        if let Some(v) = num(op, "kParamPan") { p.noise.pan = (v / 50.0).clamp(-1.0, 1.0); }
        let np = obj(o.and_then(|o| o.get("NoiseOsc3")));
        p.noise.kind = match txt(np, "kParamNoiseType") {
            Some("Pink") => NoiseKind::Pink,
            Some("Brown") => NoiseKind::Brown,
            Some("Geiger") => NoiseKind::Crackle,
            _ => NoiseKind::White,
        };
        let o = d.get("Oscillator4");
        let op = obj(o);
        p.sub.on = on(op, "kParamEnable");
        p.sub.level = num(op, "kParamVolume").unwrap_or(0.75).clamp(0.0, 1.0);
        if let Some(v) = num(op, "kParamPan") { p.sub.pan = (v / 50.0).clamp(-1.0, 1.0); }
        p.sub.octave = num(op, "kParamOctave").unwrap_or(0.0).round().clamp(-4.0, 4.0) as i32;
        let sp = obj(o.and_then(|o| o.get("SubOsc4")));
        p.sub.shape = match txt(sp, "kParamShape") {
            Some("kTriangle") => SubShape::Triangle,
            Some("kRoundRect") => SubShape::RoundRect,
            Some("kSaw") => SubShape::Saw,
            Some("kSquare") => SubShape::Square,
            Some("kPulse") => SubShape::Pulse,
            _ => SubShape::Sine,
        };
    }

    // ---- routing: which sources go through the filters
    let route = |slot: usize| -> (bool, bool, bool) {
        let rp = obj(d.get(format!("RoutingSlot{slot}")));
        let def = if slot == 0 { "kRoutingDestFilter" } else { "kRoutingDestMaster" };
        let dest = txt(rp, "kParamRoutingDest").unwrap_or(def);
        if dest == "kRoutingDestFilter" {
            let bal = num(rp, "kParamFilterBalance").unwrap_or(-100.0);
            (bal < 50.0, bal > -50.0, false)
        } else {
            (false, false, dest == "kRoutingDestDirect")
        }
    };
    for i in 0..NUM_OSC {
        let (a, b, _) = route(i);
        p.osc[i].to_f1 = a;
        p.osc[i].to_f2 = b;
    }
    let (a, b, _) = route(3);
    p.noise.to_f1 = a;
    p.noise.to_f2 = b;
    let (a, b, direct) = route(4);
    p.sub.to_f1 = a;
    p.sub.to_f2 = b;
    p.sub.direct_out = direct;
    if txt(obj(d.get("RoutingSlot5")), "kParamRoutingDest") == Some("kRoutingDestFilter") {
        p.global.filter_routing = FilterRouting::Serial;
    }

    // ---- filters
    for j in 0..NUM_FILTERS {
        let fp = obj(d.get(format!("VoiceFilter{j}")));
        let f = &mut p.filters[j];
        f.on = on(fp, "kParamEnable");
        f.kind = filter_index(txt(fp, "kParamType").unwrap_or("MgL12"));
        if let Some(v) = num(fp, "kParamFreq") { f.cutoff = 8.0 * (22050.0f32 / 8.0).powf(v.clamp(0.0, 1.0)); }
        if let Some(v) = num(fp, "kParamReso") { f.reso = (v / 100.0).clamp(0.0, 1.0); }
        if let Some(v) = num(fp, "kParamDrive") { f.drive = (v / 100.0).clamp(0.0, 1.0); }
        if let Some(v) = num(fp, "kParamVar") { f.var = (v / 100.0).clamp(0.0, 1.0); }
        if let Some(v) = num(fp, "kParamWet") { f.mix = (v / 100.0).clamp(0.0, 1.0); }
        if on(fp, "kParamKeyTrack") { f.keytrack = 1.0; }
    }

    // ---- envelopes
    for k in 0..NUM_ENVS {
        let ep = obj(d.get(format!("Env{k}")));
        let e = &mut p.envs[k];
        if let Some(v) = num(ep, "kParamAttack") { e.attack = v.clamp(0.0, 32.0); }
        if let Some(v) = num(ep, "kParamHold") { e.hold = v.clamp(0.0, 32.0); }
        if let Some(v) = num(ep, "kParamDecay") { e.decay = v.clamp(0.0, 32.0); }
        if let Some(v) = num(ep, "kParamSustain") { e.sustain = v.clamp(0.0, 1.0); }
        if let Some(v) = num(ep, "kParamRelease") { e.release = v.clamp(0.0, 32.0); }
        // curve knobs read 0..100 with 50 = straight (estimated)
        if let Some(v) = num(ep, "kParamCurve1") { e.curve_a = ((v - 50.0) / 50.0).clamp(-1.0, 1.0); }
        if let Some(v) = num(ep, "kParamCurve2") { e.curve_d = (-(v - 50.0) / 50.0).clamp(-1.0, 1.0); }
        if let Some(v) = num(ep, "kParamCurve3") { e.curve_r = (-(v - 50.0) / 50.0).clamp(-1.0, 1.0); }
    }

    // ---- LFOs
    for l in 0..NUM_LFOS {
        let lv = d.get(format!("LFO{l}"));
        let lp = obj(lv);
        let lfo = &mut p.lfos[l];
        lfo.mode = match txt(lp, "kParamMode") {
            Some("Free") => LfoMode::Free,
            Some("Envelope") => LfoMode::Env,
            _ => LfoMode::Trig,
        };
        let synced = num(lp, "kParamBeatSync").map(|b| b > 0.5).unwrap_or(true);
        let mut rate = num(lp, "kParamRate");
        if on(lp, "kParamRate10x") {
            rate = rate.map(|r| r * 10.0);
        }
        if synced {
            lfo.sync = true;
            if let Some(r) = rate.filter(|r| *r > 0.0) {
                // read as cycles per second at 120 BPM (estimated)
                let mut beats = 2.0 / r;
                if on(lp, "kParamDotted") { beats *= 1.5; }
                if on(lp, "kParamTriplets") { beats *= 2.0 / 3.0; }
                lfo.sync_div = nearest_div(&SYNC_DIVS, beats);
            }
        } else {
            lfo.sync = false;
            lfo.rate_hz = rate.unwrap_or(1.0).clamp(0.0, 100.0);
        }
        if let Some(v) = num(lp, "kParamRise") { lfo.rise = v.max(0.0); }
        if let Some(v) = num(lp, "kParamDelay") { lfo.delay = v.max(0.0); }
        if let Some(v) = num(lp, "kParamSmooth") { lfo.smooth = (v / 100.0).clamp(0.0, 1.0); }
        if let Some(v) = num(lp, "kParamPhase") { lfo.phase = (v / 360.0).rem_euclid(1.0); }
        match txt(lp, "kParamType") {
            Some("Rossler") | Some("Lorenz") => lfo.shape = LfoShape::SmoothRandom,
            Some("RandomSH") => lfo.shape = LfoShape::SampleHold,
            _ => {
                let cd = lv.and_then(|v| v.get("curveData"));
                let xs = cd.and_then(|c| c.get("xVals")).and_then(|v| v.as_array());
                let ys = cd.and_then(|c| c.get("yVals")).and_then(|v| v.as_array());
                let cs = cd.and_then(|c| c.get("curveVals")).and_then(|v| v.as_array());
                if let (Some(xs), Some(ys)) = (xs, ys) {
                    let pts: Vec<LfoPoint> = xs
                        .iter()
                        .zip(ys.iter())
                        .enumerate()
                        .filter_map(|(k, (x, y))| {
                            let c = cs.and_then(|c| c.get(k)).and_then(|c| c.as_f64()).unwrap_or(0.5) as f32;
                            Some(LfoPoint { x: x.as_f64()? as f32, y: y.as_f64()? as f32, curve: ((c - 0.5) * 2.0).clamp(-1.0, 1.0) })
                        })
                        .collect();
                    if pts.len() >= 2 {
                        lfo.shape = LfoShape::Custom;
                        lfo.points = pts;
                    }
                }
            }
        }
    }

    // ---- macros
    for k in 0..NUM_MACROS {
        let mv = d.get(format!("Macro{k}"));
        if let Some(v) = num(obj(mv), "kParamValue") { p.macros[k] = (v / 100.0).clamp(0.0, 1.0); }
        if let Some(n) = mv.and_then(|m| m.get("name")).and_then(|n| n.as_str()).filter(|n| !n.is_empty()) {
            p.macro_names[k] = n.to_string();
        }
    }

    // ---- global
    {
        let g = obj(d.get("Global0"));
        if let Some(v) = num(g, "kParamMasterVolume") { p.global.master = v.clamp(0.0, 1.0); }
        if let Some(v) = num(g, "kParamPolyCount") { p.global.polyphony = v.round().clamp(1.0, 32.0) as u32; }
        p.global.mono = on(g, "kParamMonoToggle");
        p.global.legato = on(g, "kParamLegato");
        if let Some(v) = num(g, "kParamPortamentoTime") { p.global.porta = v.clamp(0.0, 8.0); }
        p.global.porta_always = on(g, "kParamPortaAlways");
        if let Some(v) = num(g, "kParamBendRangeUp") { p.global.bend_up = v.round().clamp(0.0, 24.0) as i32; }
        if let Some(v) = num(g, "kParamBendRangeDn") { p.global.bend_down = v.abs().round().clamp(0.0, 24.0) as i32; }
    }

    // ---- effects (main rack); module numbers are positions in the rack
    let mut fx_slot: Vec<Option<u8>> = vec![];
    if let Some(list) = d.get("FXRack0").and_then(|r| r.get("FX")).and_then(|v| v.as_array()) {
        for item in list {
            let mut slot = None;
            if let Some(m) = item.as_object() {
                for (k, body) in m {
                    if !k.starts_with("FX") {
                        continue;
                    }
                    if let Some(module) = fx_module(k, body) {
                        if p.fx.len() < MAX_FX_SLOTS {
                            slot = Some(p.fx.len() as u8);
                            p.fx.push(module);
                        }
                    } else if !k.starts_with("FXSplit") {
                        notes.push(format!("Effect {} has no match here and was left out.", k.trim_start_matches("FX")));
                    }
                }
            }
            fx_slot.push(slot);
        }
    }
    for r in 1..3 {
        let used = d.get(format!("FXRack{r}")).and_then(|r| r.get("FX")).and_then(|v| v.as_array()).map(|a| !a.is_empty()).unwrap_or(false);
        if used {
            notes.push("The send effect buses were left out (only the main effects chain is used).".into());
            break;
        }
    }

    // ---- modulation matrix
    let mut skipped = 0;
    for s in 0..64 {
        let Some(ms) = d.get(format!("ModSlot{s}")) else { continue };
        let Some(src) = ms.get("source").and_then(|v| v.as_array()) else { continue };
        let sid = src.first().and_then(|v| v.as_i64()).unwrap_or(0);
        let mp = obj(Some(ms));
        let amount = num(mp, "kParamAmount").unwrap_or(0.0) / 100.0;
        let ty = ms.get("destModuleTypeString").and_then(|v| v.as_str()).unwrap_or("");
        let id = ms.get("destModuleID").and_then(|v| v.as_i64()).unwrap_or(0);
        let pn = ms.get("destModuleParamName").and_then(|v| v.as_str()).unwrap_or("");
        let Some(source) = mod_source(sid) else {
            if sid != 0 {
                skipped += 1;
            }
            continue;
        };
        if amount.abs() < 1e-4 {
            continue;
        }
        let i = id.clamp(0, 15) as u8;
        let dst = match (ty, pn) {
            ("WTOsc", "kParamTablePos") if i < 3 => Some(Dst::OscWtPos(i)),
            ("WTOsc", "kParamWarp") if i < 3 => Some(Dst::OscWarp1(i)),
            ("WTOsc", "kParamWarp2") if i < 3 => Some(Dst::OscWarp2(i)),
            ("Oscillator", "kParamVolume") => match i {
                0..=2 => Some(Dst::OscLevel(i)),
                3 => Some(Dst::NoiseLevel),
                4 => Some(Dst::SubLevel),
                _ => None,
            },
            ("Oscillator", "kParamPan") => match i {
                0..=2 => Some(Dst::OscPan(i)),
                3 => Some(Dst::NoisePan),
                4 => Some(Dst::SubPan),
                _ => None,
            },
            ("Oscillator", "kParamFine") if i < 3 => Some(Dst::OscFine(i)),
            ("Oscillator", "kParamCoarsePit") | ("Oscillator", "kParamPitch") if i < 3 => Some(Dst::OscPitch(i)),
            ("Oscillator", "kParamDetune") if i < 3 => Some(Dst::OscDetune(i)),
            ("Oscillator", "kParamDetuneWid") if i < 3 => Some(Dst::OscBlend(i)),
            ("Oscillator", "kParamUnisonStereo") if i < 3 => Some(Dst::OscWidth(i)),
            ("VoiceFilter", "kParamFreq") if i < 2 => Some(Dst::FilCutoff(i)),
            ("VoiceFilter", "kParamReso") if i < 2 => Some(Dst::FilReso(i)),
            ("VoiceFilter", "kParamDrive") if i < 2 => Some(Dst::FilDrive(i)),
            ("VoiceFilter", "kParamVar") if i < 2 => Some(Dst::FilVar(i)),
            ("VoiceFilter", "kParamWet") if i < 2 => Some(Dst::FilMix(i)),
            ("Env", "kParamAttack") if i < 4 => Some(Dst::EnvAttack(i)),
            ("Env", "kParamDecay") if i < 4 => Some(Dst::EnvDecay(i)),
            ("Env", "kParamSustain") if i < 4 => Some(Dst::EnvSustain(i)),
            ("Env", "kParamRelease") if i < 4 => Some(Dst::EnvRelease(i)),
            ("LFO", "kParamRate") if i < 10 => Some(Dst::LfoRate(i)),
            ("Global", "kParamMasterVolume") => Some(Dst::Master),
            ("Global", "kParamPortamentoTime") => Some(Dst::Porta),
            (t, n) if t.starts_with("FX") => {
                let slot = fx_slot.get(id.max(0) as usize).copied().flatten();
                slot.and_then(|sl| {
                    let kind = p.fx.get(sl as usize)?.kind;
                    fx_param(t, kind, n, 0.0, None).map(|(pi, _)| Dst::Fx(sl, pi as u8))
                })
            }
            _ => None,
        };
        match dst {
            Some(dst) => p.routes.push(ModRoute { src: source, dst, amount: amount.clamp(-1.0, 1.0), bipolar: on(mp, "kParamBipolar") }),
            None => skipped += 1,
        }
    }
    if skipped > 0 {
        notes.push(format!("{skipped} modulation routing(s) have no match here and were left out."));
    }

    // ---- arpeggiator
    let arp = obj(d.get("Arp0"));
    if on(arp, "kParamEnabled") {
        p.arp.on = true;
        let clip = num(arp, "kParamActiveClipID").unwrap_or(0.0).round().max(0.0) as usize;
        let ap = obj(d.get(format!("ArpClip{clip}")));
        p.arp.mode = match txt(ap, "kParamShape") {
            Some("Down") => ArpMode::Down,
            Some("UpDown") | Some("DownUp") | Some("UpAndDown") | Some("DownAndUp") | Some("ThumbUD") => ArpMode::UpDown,
            Some(s) if s.starts_with("Rand") => ArpMode::Random,
            Some("Played") => ArpMode::Order,
            Some("Chord") => ArpMode::Chord,
            Some("Pattern") | None => {
                notes.push("The arpeggiator's note pattern is played as a simple upward pattern.".into());
                ArpMode::Up
            }
            _ => ArpMode::Up,
        };
        if let Some(g) = num(ap, "kParamGate") {
            p.arp.gate = (g / 100.0).clamp(0.05, 1.0);
        }
    }

    p.sanitize();
    notes.dedup();
    Ok((p, notes))
}
