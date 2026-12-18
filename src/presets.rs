//! Factory presets (original sounds made for this app) and the person's own presets on disk.
use crate::patch::*;
use std::path::{Path, PathBuf};

pub const CATEGORIES: [&str; 10] = ["Init", "Bass", "Lead", "Pad", "Pluck", "Keys", "Synth", "Arp", "FX", "User"];

/// Where presets and wavetables are kept. Desktop: the app data folder; Android: the
/// app's external files folder (reachable over USB).
pub fn data_dir() -> Option<PathBuf> {
    #[cfg(target_os = "android")]
    {
        crate::android::files_dir()
    }
    #[cfg(not(target_os = "android"))]
    {
        if let Ok(a) = std::env::var("APPDATA") {
            return Some(PathBuf::from(a).join("WaveCraft"));
        }
        std::env::var("HOME").ok().map(|h| PathBuf::from(h).join(".local/share/WaveCraft"))
    }
}

/// Small app settings kept in settings.json in the data folder.
#[derive(serde::Serialize, serde::Deserialize, Default, Clone, Debug)]
pub struct Settings {
    /// Folder of the person's own preset library to import from.
    #[serde(default)]
    pub import_folder: Option<String>,
    /// Single preset files the person loaded with LOAD (kept between runs).
    #[serde(default)]
    pub loaded_files: Vec<String>,
}

pub fn load_settings(root: &Path) -> Settings {
    std::fs::read_to_string(root.join("settings.json")).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
}

pub fn save_settings(root: &Path, s: &Settings) {
    let _ = std::fs::create_dir_all(root);
    if let Ok(t) = serde_json::to_string_pretty(s) {
        let _ = std::fs::write(root.join("settings.json"), t);
    }
}

/// The folder to import presets from when none was chosen yet: the "Import" folder in the
/// data folder (on a phone, copy the library there), or a folder named in
/// `import-folder.txt` next to the app's source (set up on the computer it was built on).
pub fn default_import_folder(root: Option<&Path>) -> Option<String> {
    #[cfg(not(target_os = "android"))]
    {
        let seed = Path::new(env!("CARGO_MANIFEST_DIR")).join("import-folder.txt");
        if let Ok(t) = std::fs::read_to_string(seed) {
            let t = t.trim();
            if !t.is_empty() && Path::new(t).is_dir() {
                return Some(t.to_string());
            }
        }
    }
    let imp = root?.join("Import");
    Some(imp.display().to_string())
}

pub fn ensure_dirs(root: &Path) {
    let _ = std::fs::create_dir_all(root.join("Presets"));
    let _ = std::fs::create_dir_all(root.join("Wavetables"));
    let _ = std::fs::create_dir_all(root.join("Import"));
    let _ = std::fs::create_dir_all(root.join("Recordings"));
    let _ = std::fs::create_dir_all(root.join("Exports"));
}

pub fn load_user(root: &Path) -> Vec<(PathBuf, Patch)> {
    let mut out = vec![];
    if let Ok(rd) = std::fs::read_dir(root.join("Presets")) {
        for e in rd.filter_map(|e| e.ok()) {
            let p = e.path();
            if p.extension().map(|x| x.eq_ignore_ascii_case("json")).unwrap_or(false) {
                if let Ok(txt) = std::fs::read_to_string(&p) {
                    if let Ok(mut patch) = serde_json::from_str::<Patch>(&txt) {
                        patch.sanitize();
                        if patch.category.is_empty() {
                            patch.category = "User".into();
                        }
                        out.push((p, patch));
                    }
                }
            }
        }
    }
    out.sort_by(|a, b| a.1.name.to_lowercase().cmp(&b.1.name.to_lowercase()));
    out
}

pub fn save_user(root: &Path, patch: &Patch) -> Result<PathBuf, String> {
    ensure_dirs(root);
    let safe: String = patch
        .name
        .chars()
        .map(|c| if c.is_alphanumeric() || c == ' ' || c == '-' || c == '_' { c } else { '_' })
        .collect();
    let safe = if safe.trim().is_empty() { "Untitled".to_string() } else { safe.trim().to_string() };
    let path = root.join("Presets").join(format!("{safe}.json"));
    let txt = serde_json::to_string_pretty(patch).map_err(|e| e.to_string())?;
    std::fs::write(&path, txt).map_err(|e| e.to_string())?;
    Ok(path)
}

// ------------------------------------------------------------------ helpers

fn base(name: &str, cat: &str) -> Patch {
    let mut p = Patch::default();
    p.name = name.into();
    p.category = cat.into();
    p.author = "WaveCraft".into();
    p
}
fn route(p: &mut Patch, src: ModSource, dst: Dst, amount: f32) {
    p.routes.push(ModRoute { src, dst, amount, bipolar: false });
}
fn route_bi(p: &mut Patch, src: ModSource, dst: Dst, amount: f32) {
    p.routes.push(ModRoute { src, dst, amount, bipolar: true });
}
fn fx(kind: FxKind, vals: &[(usize, f32)]) -> FxModule {
    let mut m = FxModule::new(kind);
    for &(i, v) in vals {
        if i < m.p.len() {
            m.p[i] = v;
        }
    }
    m
}
fn env(p: &mut Patch, k: usize, a: f32, d: f32, s: f32, r: f32) {
    let e = &mut p.envs[k];
    e.attack = a;
    e.decay = d;
    e.sustain = s;
    e.release = r;
}
fn osc<'a>(p: &'a mut Patch, i: usize, table: &str, pos: f32) -> &'a mut OscParams {
    let o = &mut p.osc[i];
    o.on = true;
    o.table = table.into();
    o.wt_pos = pos;
    o
}
fn filt(p: &mut Patch, j: usize, kind: usize, cutoff: f32, reso: f32) -> &mut FilterParams {
    let f = &mut p.filters[j];
    f.on = true;
    f.kind = kind;
    f.cutoff = cutoff;
    f.reso = reso;
    f
}
fn lfo(p: &mut Patch, l: usize, shape: LfoShape, sync_div: Option<usize>, hz: f32, mode: LfoMode) {
    let x = &mut p.lfos[l];
    x.shape = shape;
    x.mode = mode;
    match sync_div {
        Some(d) => {
            x.sync = true;
            x.sync_div = d;
        }
        None => {
            x.sync = false;
            x.rate_hz = hz;
        }
    }
}

// Delay "Time" knob values that land on tempo divisions with BPM sync on.
const DLY_1_4: f32 = 0.643;
const DLY_1_8D: f32 = 0.5;
const DLY_1_8: f32 = 0.43;
const DLY_1_16: f32 = 0.215;

// Filter type indexes (see FILTER_TYPES).
const MG12: usize = 1;
const MG24: usize = 3;
const LP12: usize = 5;
const LP24: usize = 7;
const HP12: usize = 9;
const BP12: usize = 12;
const COMB_P: usize = 28;
const PHASER24: usize = 35;
const RINGMOD: usize = 37;
const FORMANT: usize = 39;
const ACID: usize = 42;
const DIODE: usize = 44;

// Basic Shapes positions.
const SINE: f32 = 0.0;
const TRI: f32 = 1.0 / 3.0;
const SAW: f32 = 2.0 / 3.0;
const SQUARE: f32 = 1.0;

pub fn init() -> Patch {
    Patch::default()
}

/// Original factory presets, by category.
pub fn factory() -> Vec<Patch> {
    let mut v = vec![init()];

    // ------------------------------------------------------------ BASS
    {
        let mut p = base("Sub Foundation", "Bass");
        osc(&mut p, 0, "Basic Shapes", TRI).level = 0.55;
        p.sub.on = true;
        p.sub.level = 0.8;
        p.sub.octave = -1;
        filt(&mut p, 0, LP24, 380.0, 0.12);
        env(&mut p, 0, 0.001, 0.4, 0.85, 0.08);
        env(&mut p, 1, 0.001, 0.18, 0.0, 0.1);
        route(&mut p, ModSource::Env(1), Dst::FilCutoff(0), 0.22);
        p.global.mono = true;
        p.global.legato = true;
        p.global.porta = 0.03;
        p.fx = vec![fx(FxKind::Compressor, &[(1, -18.0), (2, 3.0), (5, 3.0)])];
        p.macro_names[0] = "Tone".into();
        route(&mut p, ModSource::Macro(0), Dst::FilCutoff(0), 0.35);
        v.push(p);
    }
    {
        let mut p = base("Reese Motion", "Bass");
        let o = osc(&mut p, 0, "Basic Shapes", SAW);
        o.unison = 4;
        o.detune = 0.14;
        o.octave = -1;
        let o = osc(&mut p, 1, "Basic Shapes", SAW);
        o.octave = -2;
        o.unison = 2;
        o.detune = 0.08;
        o.level = 0.55;
        filt(&mut p, 0, MG24, 520.0, 0.25);
        p.filters[0].drive = 0.3;
        env(&mut p, 0, 0.003, 1.0, 1.0, 0.12);
        lfo(&mut p, 0, LfoShape::Sine, Some(2), 0.0, LfoMode::Free);
        route_bi(&mut p, ModSource::Lfo(0), Dst::FilCutoff(0), 0.12);
        route(&mut p, ModSource::Macro(0), Dst::OscDetune(0), 0.4);
        p.macro_names[0] = "Width".into();
        p.global.mono = true;
        p.fx = vec![
            fx(FxKind::Distortion, &[(1, 0.22), (2, 0.0)]),
            fx(FxKind::Chorus, &[(0, 0.3)]),
            fx(FxKind::Compressor, &[(1, -20.0), (5, 4.0)]),
        ];
        v.push(p);
    }
    {
        let mut p = base("Growl Box", "Bass");
        let o = osc(&mut p, 0, "Growl Peak", 0.2);
        o.octave = -1;
        o.warp[0] = WarpSlot { mode: WarpMode::FmSub, amount: 0.25 };
        p.sub.on = true;
        p.sub.level = 0.6;
        filt(&mut p, 0, FORMANT, 900.0, 0.4);
        env(&mut p, 0, 0.002, 1.0, 1.0, 0.1);
        lfo(&mut p, 0, LfoShape::Custom, Some(11), 0.0, LfoMode::Trig);
        route(&mut p, ModSource::Lfo(0), Dst::OscWtPos(0), 0.6);
        route(&mut p, ModSource::Lfo(0), Dst::FilVar(0), 0.8);
        route(&mut p, ModSource::Macro(0), Dst::OscWarp1(0), 0.6);
        p.macro_names[0] = "Grit".into();
        p.global.mono = true;
        p.fx = vec![
            fx(FxKind::Distortion, &[(1, 0.4), (2, 16.0)]),
            fx(FxKind::Eq, &[(1, 3.0), (5, 2.0)]),
            fx(FxKind::Compressor, &[(1, -24.0), (2, 6.0), (5, 6.0), (6, 1.0)]),
        ];
        v.push(p);
    }
    {
        let mut p = base("Acid Squelch", "Bass");
        osc(&mut p, 0, "Basic Shapes", SAW).octave = -1;
        filt(&mut p, 0, ACID, 260.0, 0.78);
        p.filters[0].drive = 0.35;
        env(&mut p, 0, 0.001, 0.3, 0.7, 0.05);
        env(&mut p, 1, 0.001, 0.22, 0.0, 0.08);
        route(&mut p, ModSource::Env(1), Dst::FilCutoff(0), 0.4);
        route(&mut p, ModSource::Velocity, Dst::FilCutoff(0), 0.15);
        route(&mut p, ModSource::Macro(0), Dst::FilCutoff(0), 0.4);
        route(&mut p, ModSource::Macro(1), Dst::FilReso(0), 0.2);
        p.macro_names[0] = "Cutoff".into();
        p.macro_names[1] = "Squelch".into();
        p.global.mono = true;
        p.global.legato = true;
        p.global.porta = 0.06;
        p.fx = vec![
            fx(FxKind::Distortion, &[(1, 0.3), (2, 16.0)]),
            fx(FxKind::Delay, &[(0, 0.18), (2, DLY_1_8D), (3, DLY_1_8D), (4, 1.0)]),
        ];
        v.push(p);
    }
    {
        let mut p = base("Wobble Engine", "Bass");
        let o = osc(&mut p, 0, "FM Sweep", 0.35);
        o.octave = -1;
        o.unison = 2;
        o.detune = 0.05;
        p.sub.on = true;
        p.sub.level = 0.7;
        p.sub.direct_out = true;
        filt(&mut p, 0, MG24, 180.0, 0.35);
        lfo(&mut p, 0, LfoShape::Sine, Some(8), 0.0, LfoMode::Trig);
        route(&mut p, ModSource::Lfo(0), Dst::FilCutoff(0), 0.55);
        route(&mut p, ModSource::Lfo(0), Dst::OscWtPos(0), 0.3);
        p.global.mono = true;
        p.fx = vec![
            fx(FxKind::Distortion, &[(1, 0.35), (2, 1.0)]),
            fx(FxKind::Compressor, &[(1, -22.0), (5, 5.0), (6, 1.0)]),
        ];
        v.push(p);
    }
    {
        let mut p = base("Rubber Pluck Bass", "Bass");
        osc(&mut p, 0, "Basic Shapes", SQUARE).octave = -1;
        osc(&mut p, 1, "Basic Shapes", SINE).octave = -1;
        filt(&mut p, 0, LP24, 220.0, 0.3);
        env(&mut p, 0, 0.001, 0.35, 0.0, 0.12);
        env(&mut p, 1, 0.001, 0.12, 0.0, 0.1);
        route(&mut p, ModSource::Env(1), Dst::FilCutoff(0), 0.38);
        route(&mut p, ModSource::Env(1), Dst::OscPitch(0), 0.03);
        v.push(p);
    }

    // ------------------------------------------------------------ LEAD
    {
        let mut p = base("Supersaw Lead", "Lead");
        let o = osc(&mut p, 0, "Basic Shapes", SAW);
        o.unison = 7;
        o.detune = 0.3;
        o.detune_mode = DetuneMode::Super;
        let o = osc(&mut p, 1, "Basic Shapes", SAW);
        o.unison = 5;
        o.detune = 0.2;
        o.octave = 1;
        o.level = 0.45;
        filt(&mut p, 0, LP12, 5200.0, 0.1);
        env(&mut p, 0, 0.004, 1.0, 1.0, 0.35);
        route(&mut p, ModSource::Macro(0), Dst::FilCutoff(0), -0.3);
        p.macro_names[0] = "Darken".into();
        p.fx = vec![
            fx(FxKind::Hyper, &[(0, 0.3)]),
            fx(FxKind::Delay, &[(0, 0.22), (2, DLY_1_8D), (3, DLY_1_4), (4, 1.0)]),
            fx(FxKind::Reverb, &[(0, 0.22), (1, 1.0), (2, 0.55)]),
        ];
        v.push(p);
    }
    {
        let mut p = base("Sync Scream", "Lead");
        let o = osc(&mut p, 0, "Sync Sweep", 0.2);
        o.unison = 2;
        o.detune = 0.06;
        o.warp[0] = WarpSlot { mode: WarpMode::Sync, amount: 0.15 };
        env(&mut p, 0, 0.002, 1.0, 1.0, 0.2);
        env(&mut p, 1, 0.01, 0.6, 0.3, 0.3);
        route(&mut p, ModSource::Env(1), Dst::OscWarp1(0), 0.5);
        route(&mut p, ModSource::Env(1), Dst::OscWtPos(0), 0.5);
        route(&mut p, ModSource::ModWheel, Dst::OscWarp1(0), 0.4);
        p.global.mono = true;
        p.global.legato = true;
        p.global.porta = 0.05;
        p.fx = vec![
            fx(FxKind::Distortion, &[(1, 0.25), (2, 0.0)]),
            fx(FxKind::Delay, &[(0, 0.25), (2, DLY_1_4), (3, DLY_1_4), (4, 1.0)]),
            fx(FxKind::Reverb, &[(0, 0.18)]),
        ];
        v.push(p);
    }
    {
        let mut p = base("Square Glide", "Lead");
        osc(&mut p, 0, "Chip Pulses", 0.3);
        osc(&mut p, 1, "Basic Shapes", SQUARE).fine = 9.0;
        filt(&mut p, 0, MG12, 3200.0, 0.2);
        env(&mut p, 0, 0.003, 1.0, 1.0, 0.18);
        lfo(&mut p, 1, LfoShape::Sine, None, 5.5, LfoMode::Free);
        p.lfos[1].delay = 0.25;
        p.lfos[1].rise = 0.4;
        route_bi(&mut p, ModSource::Lfo(1), Dst::OscFine(0), 0.06);
        route_bi(&mut p, ModSource::Lfo(1), Dst::OscFine(1), 0.06);
        p.global.mono = true;
        p.global.legato = true;
        p.global.porta = 0.08;
        p.fx = vec![fx(FxKind::Delay, &[(0, 0.2), (2, DLY_1_8D), (3, DLY_1_8D)]), fx(FxKind::Reverb, &[(0, 0.15)])];
        v.push(p);
    }
    {
        let mut p = base("Brass Section Lead", "Lead");
        let o = osc(&mut p, 0, "Bright Brass", 0.5);
        o.unison = 3;
        o.detune = 0.1;
        filt(&mut p, 0, LP12, 900.0, 0.15);
        env(&mut p, 0, 0.03, 1.0, 0.9, 0.25);
        env(&mut p, 1, 0.06, 0.5, 0.35, 0.3);
        route(&mut p, ModSource::Env(1), Dst::FilCutoff(0), 0.32);
        route(&mut p, ModSource::Env(1), Dst::OscWtPos(0), 0.3);
        route(&mut p, ModSource::Velocity, Dst::FilCutoff(0), 0.12);
        p.fx = vec![fx(FxKind::Chorus, &[(0, 0.25)]), fx(FxKind::Reverb, &[(0, 0.2), (1, 0.0)])];
        v.push(p);
    }
    {
        let mut p = base("Talking Lead", "Lead");
        osc(&mut p, 0, "Vowel Formants", 0.0).unison = 2;
        env(&mut p, 0, 0.01, 1.0, 1.0, 0.25);
        lfo(&mut p, 0, LfoShape::Triangle, Some(5), 0.0, LfoMode::Trig);
        route(&mut p, ModSource::Lfo(0), Dst::OscWtPos(0), 1.0);
        route(&mut p, ModSource::ModWheel, Dst::LfoRate(0), 0.3);
        p.global.mono = true;
        p.global.porta = 0.04;
        p.fx = vec![fx(FxKind::Delay, &[(0, 0.2)]), fx(FxKind::Reverb, &[(0, 0.2)])];
        v.push(p);
    }

    // ------------------------------------------------------------ PAD
    {
        let mut p = base("Glass Horizon", "Pad");
        let o = osc(&mut p, 0, "Harmonic Build", 0.3);
        o.unison = 4;
        o.detune = 0.12;
        let o = osc(&mut p, 1, "Sine Fold", 0.1);
        o.octave = 1;
        o.level = 0.35;
        filt(&mut p, 0, LP12, 3800.0, 0.1);
        env(&mut p, 0, 0.9, 2.0, 0.8, 2.8);
        lfo(&mut p, 0, LfoShape::Sine, Some(1), 0.0, LfoMode::Free);
        route_bi(&mut p, ModSource::Lfo(0), Dst::OscWtPos(0), 0.25);
        route_bi(&mut p, ModSource::Lfo(0), Dst::OscWtPos(1), 0.2);
        p.fx = vec![
            fx(FxKind::Chorus, &[(0, 0.35)]),
            fx(FxKind::Reverb, &[(0, 0.45), (1, 1.0), (2, 0.8), (3, 6.0)]),
        ];
        v.push(p);
    }
    {
        let mut p = base("Warm Strings", "Pad");
        let o = osc(&mut p, 0, "Basic Shapes", SAW);
        o.unison = 6;
        o.detune = 0.16;
        let o = osc(&mut p, 1, "Analog PWM", 0.4);
        o.unison = 3;
        o.level = 0.4;
        filt(&mut p, 0, MG12, 2400.0, 0.05);
        env(&mut p, 0, 0.45, 1.5, 0.85, 1.4);
        lfo(&mut p, 0, LfoShape::Triangle, None, 0.3, LfoMode::Free);
        route_bi(&mut p, ModSource::Lfo(0), Dst::OscWtPos(1), 0.3);
        route(&mut p, ModSource::ModWheel, Dst::FilCutoff(0), 0.25);
        p.fx = vec![fx(FxKind::Chorus, &[(0, 0.4)]), fx(FxKind::Reverb, &[(0, 0.35), (2, 0.6)])];
        v.push(p);
    }
    {
        let mut p = base("Evolving Spectra", "Pad");
        let o = osc(&mut p, 0, "Spectral Comb", 0.0);
        o.unison = 3;
        o.detune = 0.1;
        osc(&mut p, 1, "Harmonic Build", 0.6).level = 0.4;
        env(&mut p, 0, 1.6, 2.0, 0.9, 3.5);
        lfo(&mut p, 0, LfoShape::Triangle, Some(0), 0.0, LfoMode::Free);
        lfo(&mut p, 1, LfoShape::SmoothRandom, Some(3), 0.0, LfoMode::Free);
        route(&mut p, ModSource::Lfo(0), Dst::OscWtPos(0), 1.0);
        route_bi(&mut p, ModSource::Lfo(1), Dst::OscPan(1), 0.5);
        p.fx = vec![
            fx(FxKind::Phaser, &[(0, 0.4)]),
            fx(FxKind::Reverb, &[(0, 0.55), (1, 3.0), (2, 0.9), (3, 12.0)]),
        ];
        v.push(p);
    }
    {
        let mut p = base("Dark Choir", "Pad");
        let o = osc(&mut p, 0, "Vowel Formants", 0.75);
        o.unison = 5;
        o.detune = 0.09;
        filt(&mut p, 0, FORMANT, 700.0, 0.35);
        env(&mut p, 0, 1.2, 2.0, 0.9, 2.2);
        lfo(&mut p, 0, LfoShape::SmoothRandom, Some(2), 0.0, LfoMode::Free);
        route(&mut p, ModSource::Lfo(0), Dst::FilVar(0), 0.7);
        route(&mut p, ModSource::Macro(0), Dst::OscWtPos(0), -0.6);
        p.macro_names[0] = "Vowel".into();
        p.fx = vec![fx(FxKind::Chorus, &[(0, 0.3)]), fx(FxKind::Reverb, &[(0, 0.5), (1, 1.0), (3, 8.0)])];
        v.push(p);
    }
    {
        let mut p = base("Airy Breath", "Pad");
        let o = osc(&mut p, 0, "Basic Shapes", TRI);
        o.unison = 3;
        o.detune = 0.1;
        p.noise.on = true;
        p.noise.kind = NoiseKind::Pink;
        p.noise.level = 0.3;
        filt(&mut p, 0, BP12, 1800.0, 0.35);
        env(&mut p, 0, 0.7, 2.0, 0.75, 1.8);
        lfo(&mut p, 0, LfoShape::Sine, None, 0.12, LfoMode::Free);
        route_bi(&mut p, ModSource::Lfo(0), Dst::FilCutoff(0), 0.2);
        p.fx = vec![fx(FxKind::Flanger, &[(0, 0.3)]), fx(FxKind::Reverb, &[(0, 0.45), (1, 4.0)])];
        v.push(p);
    }

    // ------------------------------------------------------------ PLUCK
    {
        let mut p = base("Crystal Pluck", "Pluck");
        let o = osc(&mut p, 0, "Harmonic Build", 0.9);
        o.unison = 3;
        o.detune = 0.08;
        filt(&mut p, 0, LP24, 600.0, 0.2);
        env(&mut p, 0, 0.001, 0.55, 0.0, 0.4);
        env(&mut p, 1, 0.001, 0.25, 0.0, 0.25);
        route(&mut p, ModSource::Env(1), Dst::FilCutoff(0), 0.45);
        route(&mut p, ModSource::Velocity, Dst::FilCutoff(0), 0.1);
        p.fx = vec![
            fx(FxKind::Delay, &[(0, 0.28), (2, DLY_1_8D), (3, DLY_1_4), (4, 1.0)]),
            fx(FxKind::Reverb, &[(0, 0.28), (2, 0.6)]),
        ];
        v.push(p);
    }
    {
        let mut p = base("Wood Mallet", "Pluck");
        let o = osc(&mut p, 0, "Sine Fold", 0.0);
        o.warp[0] = WarpSlot { mode: WarpMode::DistSinFold, amount: 0.0 };
        env(&mut p, 0, 0.001, 0.45, 0.0, 0.35);
        env(&mut p, 1, 0.001, 0.08, 0.0, 0.1);
        route(&mut p, ModSource::Env(1), Dst::OscWarp1(0), 0.7);
        route(&mut p, ModSource::Env(1), Dst::OscWtPos(0), 0.4);
        p.fx = vec![fx(FxKind::Reverb, &[(0, 0.25), (1, 0.0)])];
        v.push(p);
    }
    {
        let mut p = base("Tine Drops", "Pluck");
        osc(&mut p, 0, "Basic Shapes", SINE);
        let o = osc(&mut p, 1, "Basic Shapes", SINE);
        o.octave = 2;
        o.level = 0.0;
        p.osc[0].warp[0] = WarpSlot { mode: WarpMode::FmOsc, amount: 0.0 };
        env(&mut p, 0, 0.001, 0.9, 0.0, 0.6);
        env(&mut p, 1, 0.001, 0.2, 0.0, 0.2);
        route(&mut p, ModSource::Env(1), Dst::OscWarp1(0), 0.55);
        p.fx = vec![
            fx(FxKind::Delay, &[(0, 0.25), (2, DLY_1_8), (3, DLY_1_8D), (4, 1.0)]),
            fx(FxKind::Reverb, &[(0, 0.3)]),
        ];
        v.push(p);
    }
    {
        let mut p = base("Stab Pluck", "Pluck");
        let o = osc(&mut p, 0, "Basic Shapes", SAW);
        o.unison = 5;
        o.detune = 0.2;
        o.stack = UnisonStack::Octave1;
        filt(&mut p, 0, LP24, 450.0, 0.15);
        env(&mut p, 0, 0.001, 0.3, 0.0, 0.2);
        env(&mut p, 1, 0.001, 0.16, 0.0, 0.15);
        route(&mut p, ModSource::Env(1), Dst::FilCutoff(0), 0.5);
        p.fx = vec![fx(FxKind::Hyper, &[(0, 0.25)]), fx(FxKind::Reverb, &[(0, 0.22)])];
        v.push(p);
    }

    // ------------------------------------------------------------ KEYS
    {
        let mut p = base("Drawbar Organ", "Keys");
        osc(&mut p, 0, "Drawbar Organ", 0.5);
        env(&mut p, 0, 0.004, 1.0, 1.0, 0.05);
        lfo(&mut p, 0, LfoShape::Sine, None, 6.2, LfoMode::Free);
        route_bi(&mut p, ModSource::Lfo(0), Dst::OscPan(0), 0.25);
        route(&mut p, ModSource::ModWheel, Dst::OscWtPos(0), 0.5);
        p.fx = vec![
            fx(FxKind::Chorus, &[(0, 0.45), (1, 6.0)]),
            fx(FxKind::Distortion, &[(0, 0.4), (1, 0.15), (2, 0.0)]),
            fx(FxKind::Reverb, &[(0, 0.18), (1, 2.0)]),
        ];
        v.push(p);
    }
    {
        let mut p = base("Tine Piano", "Keys");
        osc(&mut p, 0, "Basic Shapes", SINE);
        let o = osc(&mut p, 1, "Basic Shapes", SINE);
        o.octave = 1;
        o.semi = 7;
        o.level = 0.0;
        p.osc[0].warp[0] = WarpSlot { mode: WarpMode::FmOsc, amount: 0.1 };
        env(&mut p, 0, 0.002, 2.4, 0.0, 0.5);
        env(&mut p, 1, 0.001, 0.6, 0.1, 0.4);
        route(&mut p, ModSource::Env(1), Dst::OscWarp1(0), 0.3);
        route(&mut p, ModSource::Velocity, Dst::OscWarp1(0), 0.25);
        p.global.amp_velocity = 0.6;
        p.fx = vec![fx(FxKind::Phaser, &[(0, 0.25)]), fx(FxKind::Reverb, &[(0, 0.2)])];
        v.push(p);
    }
    {
        let mut p = base("Soft Felt Keys", "Keys");
        osc(&mut p, 0, "Basic Shapes", TRI);
        let o = osc(&mut p, 1, "Basic Shapes", SINE);
        o.octave = -1;
        o.level = 0.5;
        filt(&mut p, 0, LP12, 1600.0, 0.05);
        env(&mut p, 0, 0.004, 1.6, 0.25, 0.45);
        route(&mut p, ModSource::Velocity, Dst::FilCutoff(0), 0.2);
        p.global.amp_velocity = 0.7;
        p.fx = vec![fx(FxKind::Chorus, &[(0, 0.2)]), fx(FxKind::Reverb, &[(0, 0.3), (1, 2.0)])];
        v.push(p);
    }

    // ------------------------------------------------------------ SYNTH
    {
        let mut p = base("Poly Brass Stab", "Synth");
        let o = osc(&mut p, 0, "Basic Shapes", SAW);
        o.unison = 3;
        o.detune = 0.12;
        osc(&mut p, 1, "Analog PWM", 0.5).level = 0.5;
        filt(&mut p, 0, MG24, 500.0, 0.12);
        env(&mut p, 0, 0.01, 0.5, 0.6, 0.25);
        env(&mut p, 1, 0.02, 0.35, 0.2, 0.25);
        route(&mut p, ModSource::Env(1), Dst::FilCutoff(0), 0.4);
        p.fx = vec![fx(FxKind::Chorus, &[(0, 0.3)]), fx(FxKind::Reverb, &[(0, 0.2)])];
        v.push(p);
    }
    {
        let mut p = base("Fifth Stack Chord", "Synth");
        let o = osc(&mut p, 0, "Basic Shapes", SAW);
        o.unison = 6;
        o.detune = 0.15;
        o.stack = UnisonStack::OctFifth1;
        filt(&mut p, 0, LP24, 900.0, 0.15);
        env(&mut p, 0, 0.002, 0.5, 0.4, 0.3);
        env(&mut p, 1, 0.002, 0.3, 0.1, 0.3);
        route(&mut p, ModSource::Env(1), Dst::FilCutoff(0), 0.35);
        p.fx = vec![
            fx(FxKind::Hyper, &[(0, 0.3)]),
            fx(FxKind::Delay, &[(0, 0.2), (2, DLY_1_8D), (3, DLY_1_4), (4, 1.0)]),
            fx(FxKind::Reverb, &[(0, 0.25)]),
        ];
        v.push(p);
    }
    {
        let mut p = base("Digital Bell", "Synth");
        osc(&mut p, 0, "Digital Steps", 0.6);
        let o = osc(&mut p, 1, "Basic Shapes", SINE);
        o.semi = 7;
        o.octave = 1;
        o.level = 0.3;
        p.osc[0].warp[0] = WarpSlot { mode: WarpMode::RmOsc, amount: 0.35 };
        env(&mut p, 0, 0.001, 1.8, 0.0, 1.2);
        p.fx = vec![fx(FxKind::Delay, &[(0, 0.2), (2, DLY_1_4), (3, DLY_1_4)]), fx(FxKind::Reverb, &[(0, 0.35)])];
        v.push(p);
    }
    {
        let mut p = base("Phase Shimmer", "Synth");
        let o = osc(&mut p, 0, "Phase Distort", 0.2);
        o.unison = 4;
        o.detune = 0.12;
        filt(&mut p, 0, PHASER24, 1200.0, 0.5);
        env(&mut p, 0, 0.05, 1.0, 0.8, 0.6);
        lfo(&mut p, 0, LfoShape::Sine, Some(3), 0.0, LfoMode::Free);
        route_bi(&mut p, ModSource::Lfo(0), Dst::FilCutoff(0), 0.25);
        route(&mut p, ModSource::Env(1), Dst::OscWtPos(0), 0.4);
        env(&mut p, 1, 0.3, 1.5, 0.2, 0.5);
        p.fx = vec![fx(FxKind::Reverb, &[(0, 0.3)])];
        v.push(p);
    }

    // ------------------------------------------------------------ ARP
    {
        let mut p = base("Arp Bubbles", "Arp");
        osc(&mut p, 0, "Basic Shapes", SQUARE);
        filt(&mut p, 0, LP24, 700.0, 0.45);
        env(&mut p, 0, 0.001, 0.2, 0.0, 0.1);
        env(&mut p, 1, 0.001, 0.12, 0.0, 0.1);
        route(&mut p, ModSource::Env(1), Dst::FilCutoff(0), 0.4);
        p.arp.on = true;
        p.arp.mode = ArpMode::Up;
        p.arp.rate_div = 14;
        p.arp.octaves = 2;
        p.arp.gate = 0.5;
        p.fx = vec![fx(FxKind::Delay, &[(0, 0.3), (2, DLY_1_8D), (3, DLY_1_8D), (4, 1.0)]), fx(FxKind::Reverb, &[(0, 0.2)])];
        v.push(p);
    }
    {
        let mut p = base("Gated Trance", "Arp");
        let o = osc(&mut p, 0, "Basic Shapes", SAW);
        o.unison = 7;
        o.detune = 0.25;
        o.detune_mode = DetuneMode::Super;
        filt(&mut p, 0, LP12, 4000.0, 0.1);
        env(&mut p, 0, 0.02, 1.0, 1.0, 0.6);
        lfo(&mut p, 0, LfoShape::Square, Some(14), 0.0, LfoMode::Trig);
        route(&mut p, ModSource::Lfo(0), Dst::OscLevel(0), -0.75);
        p.fx = vec![
            fx(FxKind::Delay, &[(0, 0.25), (2, DLY_1_8D), (3, DLY_1_8D), (4, 1.0)]),
            fx(FxKind::Reverb, &[(0, 0.35)]),
        ];
        v.push(p);
    }
    {
        let mut p = base("Random Sequencer", "Arp");
        osc(&mut p, 0, "Chip Pulses", 0.5);
        filt(&mut p, 0, DIODE, 900.0, 0.5);
        env(&mut p, 0, 0.001, 0.15, 0.0, 0.08);
        lfo(&mut p, 0, LfoShape::SampleHold, Some(14), 0.0, LfoMode::Free);
        route(&mut p, ModSource::Lfo(0), Dst::FilCutoff(0), 0.3);
        route(&mut p, ModSource::Lfo(0), Dst::OscWtPos(0), 0.5);
        p.arp.on = true;
        p.arp.mode = ArpMode::Random;
        p.arp.rate_div = 14;
        p.arp.octaves = 3;
        p.arp.gate = 0.4;
        p.fx = vec![fx(FxKind::Delay, &[(0, 0.25), (2, DLY_1_16), (3, DLY_1_8), (4, 1.0)])];
        v.push(p);
    }

    // ------------------------------------------------------------ FX
    {
        let mut p = base("Noise Riser", "FX");
        p.noise.on = true;
        p.noise.level = 0.7;
        osc(&mut p, 0, "Basic Shapes", SAW).unison = 5;
        p.osc[0].level = 0.4;
        filt(&mut p, 0, BP12, 300.0, 0.5);
        env(&mut p, 0, 0.01, 1.0, 1.0, 0.8);
        env(&mut p, 1, 6.0, 0.1, 1.0, 0.5);
        route(&mut p, ModSource::Env(1), Dst::FilCutoff(0), 0.55);
        route(&mut p, ModSource::Env(1), Dst::OscPitch(0), 0.19);
        p.fx = vec![fx(FxKind::Flanger, &[(0, 0.4)]), fx(FxKind::Reverb, &[(0, 0.45), (1, 4.0)])];
        v.push(p);
    }
    {
        let mut p = base("Laser Zap", "FX");
        osc(&mut p, 0, "Basic Shapes", SQUARE).octave = 2;
        env(&mut p, 0, 0.001, 0.35, 0.0, 0.2);
        env(&mut p, 1, 0.001, 0.3, 0.0, 0.2);
        route(&mut p, ModSource::Env(1), Dst::OscPitch(0), 0.45);
        p.fx = vec![fx(FxKind::Delay, &[(0, 0.35), (2, DLY_1_16), (3, DLY_1_8), (4, 1.0)])];
        v.push(p);
    }
    {
        let mut p = base("Metal Drone", "FX");
        p.noise.on = true;
        p.noise.kind = NoiseKind::Metallic;
        p.noise.level = 0.5;
        p.noise.keytrack = true;
        osc(&mut p, 0, "Spectral Comb", 0.4);
        filt(&mut p, 0, RINGMOD, 300.0, 0.3);
        filt(&mut p, 1, COMB_P, 220.0, 0.7);
        p.osc[0].to_f2 = true;
        env(&mut p, 0, 1.5, 2.0, 1.0, 3.0);
        lfo(&mut p, 0, LfoShape::SmoothRandom, None, 0.2, LfoMode::Free);
        route(&mut p, ModSource::Lfo(0), Dst::FilCutoff(0), 0.4);
        route(&mut p, ModSource::Lfo(0), Dst::OscWtPos(0), 0.5);
        p.fx = vec![fx(FxKind::Bode, &[(0, 0.4), (1, 0.05)]), fx(FxKind::Reverb, &[(0, 0.5), (1, 3.0)])];
        v.push(p);
    }
    {
        let mut p = base("Tape Wash", "FX");
        let o = osc(&mut p, 0, "Odd Sweep", 0.5);
        o.unison = 3;
        filt(&mut p, 0, HP12, 300.0, 0.1);
        env(&mut p, 0, 0.6, 2.0, 0.8, 2.0);
        p.fx = vec![
            fx(FxKind::Distortion, &[(1, 0.2), (2, 15.0)]),
            fx(FxKind::Delay, &[(0, 0.45), (1, 0.75), (2, DLY_1_4), (3, DLY_1_8D), (4, 1.0)]),
            fx(FxKind::Reverb, &[(0, 0.5), (1, 3.0)]),
        ];
        v.push(p);
    }

    for p in v.iter_mut() {
        p.sanitize();
    }
    v
}
