//! The patch: every setting of the synth, how each knob maps to a value,
//! and which settings can be modulated.
use serde::{Deserialize, Serialize};

pub const NUM_OSC: usize = 3;
pub const NUM_FILTERS: usize = 2;
pub const NUM_ENVS: usize = 4;
pub const NUM_LFOS: usize = 10;
pub const NUM_MACROS: usize = 8;
pub const MAX_UNISON: usize = 16;
pub const MAX_FX_SLOTS: usize = 12;
pub const FX_PARAMS: usize = 8;

// ---------------------------------------------------------------- enums

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize, Default)]
pub enum DetuneMode {
    #[default]
    Linear,
    Super,
    Exp,
    Inv,
    Random,
}
pub const DETUNE_MODES: [(DetuneMode, &str); 5] = [
    (DetuneMode::Linear, "Linear"),
    (DetuneMode::Super, "Super"),
    (DetuneMode::Exp, "Exp"),
    (DetuneMode::Inv, "Inv"),
    (DetuneMode::Random, "Random"),
];

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize, Default)]
pub enum UnisonStack {
    #[default]
    None,
    Octave1,
    Octave2,
    Octave3,
    OctFifth1,
    OctFifth2,
    OctFifth3,
    Center12,
    Center24,
}
pub const UNISON_STACKS: [(UnisonStack, &str); 9] = [
    (UnisonStack::None, "No Stack"),
    (UnisonStack::Octave1, "12"),
    (UnisonStack::Octave2, "12 + 24"),
    (UnisonStack::Octave3, "12 + 24 + 36"),
    (UnisonStack::OctFifth1, "7 + 12"),
    (UnisonStack::OctFifth2, "7 + 12 + 19"),
    (UnisonStack::OctFifth3, "7 + 12 + 19 + 24"),
    (UnisonStack::Center12, "Center -12"),
    (UnisonStack::Center24, "Center -24"),
];
impl UnisonStack {
    /// Semitone offsets the unison voices cycle through.
    pub fn offsets(self) -> &'static [f32] {
        match self {
            UnisonStack::None => &[0.0],
            UnisonStack::Octave1 => &[0.0, 12.0],
            UnisonStack::Octave2 => &[0.0, 12.0, 24.0],
            UnisonStack::Octave3 => &[0.0, 12.0, 24.0, 36.0],
            UnisonStack::OctFifth1 => &[0.0, 7.0, 12.0],
            UnisonStack::OctFifth2 => &[0.0, 7.0, 12.0, 19.0],
            UnisonStack::OctFifth3 => &[0.0, 7.0, 12.0, 19.0, 24.0],
            UnisonStack::Center12 => &[0.0, -12.0],
            UnisonStack::Center24 => &[0.0, -12.0, -24.0],
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize, Default)]
pub enum WarpMode {
    #[default]
    Off,
    Sync,
    BendPos,
    BendNeg,
    BendPosNeg,
    Pwm,
    AsymPos,
    AsymNeg,
    AsymPosNeg,
    Flip,
    Quantize,
    Mirror,
    Lpf,
    Hpf,
    DistTube,
    DistSoftClip,
    DistHardClip,
    DistDiode,
    DistLinFold,
    DistSinFold,
    DistZeroSquare,
    DistAsym,
    DistRectify,
    DistSineShaper,
    FmOsc,
    FmSub,
    FmNoise,
    PdSelf,
    AmOsc,
    AmSub,
    RmOsc,
    RmSub,
}
pub const WARP_MODES: [(WarpMode, &str); 32] = [
    (WarpMode::Off, "Off"),
    (WarpMode::Sync, "Sync"),
    (WarpMode::BendPos, "Bend +"),
    (WarpMode::BendNeg, "Bend -"),
    (WarpMode::BendPosNeg, "Bend +/-"),
    (WarpMode::Pwm, "PWM"),
    (WarpMode::AsymPos, "Asym +"),
    (WarpMode::AsymNeg, "Asym -"),
    (WarpMode::AsymPosNeg, "Asym +/-"),
    (WarpMode::Flip, "Flip"),
    (WarpMode::Quantize, "Quantize"),
    (WarpMode::Mirror, "Mirror"),
    (WarpMode::Lpf, "Filter LP"),
    (WarpMode::Hpf, "Filter HP"),
    (WarpMode::DistTube, "Tube"),
    (WarpMode::DistSoftClip, "Soft Clip"),
    (WarpMode::DistHardClip, "Hard Clip"),
    (WarpMode::DistDiode, "Diode"),
    (WarpMode::DistLinFold, "Lin Fold"),
    (WarpMode::DistSinFold, "Sin Fold"),
    (WarpMode::DistZeroSquare, "Zero-Square"),
    (WarpMode::DistAsym, "Asym Dist"),
    (WarpMode::DistRectify, "Rectify"),
    (WarpMode::DistSineShaper, "Sine Shaper"),
    (WarpMode::FmOsc, "FM (Osc)"),
    (WarpMode::FmSub, "FM (Sub)"),
    (WarpMode::FmNoise, "FM (Noise)"),
    (WarpMode::PdSelf, "PD (Self)"),
    (WarpMode::AmOsc, "AM (Osc)"),
    (WarpMode::AmSub, "AM (Sub)"),
    (WarpMode::RmOsc, "RM (Osc)"),
    (WarpMode::RmSub, "RM (Sub)"),
];
pub fn warp_name(m: WarpMode) -> &'static str {
    WARP_MODES.iter().find(|(w, _)| *w == m).map(|(_, n)| *n).unwrap_or("?")
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize, Default)]
pub enum NoiseKind {
    #[default]
    White,
    Pink,
    Brown,
    Crackle,
    Digital,
    Metallic,
}
pub const NOISE_KINDS: [(NoiseKind, &str); 6] = [
    (NoiseKind::White, "White"),
    (NoiseKind::Pink, "Pink"),
    (NoiseKind::Brown, "Brown"),
    (NoiseKind::Crackle, "Crackle"),
    (NoiseKind::Digital, "Digital S&H"),
    (NoiseKind::Metallic, "Metallic"),
];

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize, Default)]
pub enum SubShape {
    #[default]
    Sine,
    RoundRect,
    Triangle,
    Saw,
    Square,
    Pulse,
}
pub const SUB_SHAPES: [(SubShape, &str); 6] = [
    (SubShape::Sine, "Sine"),
    (SubShape::RoundRect, "Round Rect"),
    (SubShape::Triangle, "Triangle"),
    (SubShape::Saw, "Saw"),
    (SubShape::Square, "Square"),
    (SubShape::Pulse, "Pulse"),
];

/// Filter types (names follow the original's filter menu families).
pub const FILTER_TYPES: [&str; 46] = [
    "MG Low 6", "MG Low 12", "MG Low 18", "MG Low 24", // 0-3
    "Low 6", "Low 12", "Low 18", "Low 24", // 4-7
    "High 6", "High 12", "High 18", "High 24", // 8-11
    "Band 12", "Band 24", "Peak 12", "Peak 24", "Notch 12", "Notch 24", // 12-17
    "LH 6", "LH 12", "LB 12", "LP 12", "LN 12", "HB 12", "HP 12", "HN 12", "BP 12", "BN 12", // 18-27
    "Comb +", "Comb -", "Comb LP +", "Comb HP +", // 28-31
    "Flanger +", "Flanger -", // 32-33
    "Phaser 12", "Phaser 24", "Phaser 48", // 34-36
    "Ring Mod", "Sample & Hold", "Formant", "Scream", // 37-40
    "MG Ladder", "Acid Ladder", "EMS Ladder", "Diode Ladder", // 41-44
    "Bandreject", // 45
];
pub const FILTER_GROUPS: [(&str, std::ops::Range<usize>); 7] = [
    ("Low pass (MG)", 0..4),
    ("Normal", 4..18),
    ("Multi (morph with Var)", 18..28),
    ("Comb / Flange", 28..34),
    ("Phase", 34..37),
    ("Misc", 37..41),
    ("Ladders", 41..46),
];

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize, Default)]
pub enum FilterRouting {
    #[default]
    Parallel,
    Serial,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize, Default)]
pub enum LfoMode {
    /// Free running, shared by all notes (the original calls this "Off").
    #[default]
    Free,
    /// Restarts on every note.
    Trig,
    /// Runs once per note then holds (one-shot envelope).
    Env,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize, Default)]
pub enum LfoShape {
    Sine,
    Triangle,
    #[default]
    Custom,
    SawUp,
    SawDown,
    Square,
    SampleHold,
    SmoothRandom,
}
pub const LFO_SHAPES: [(LfoShape, &str); 8] = [
    (LfoShape::Custom, "Drawn"),
    (LfoShape::Sine, "Sine"),
    (LfoShape::Triangle, "Triangle"),
    (LfoShape::SawUp, "Saw Up"),
    (LfoShape::SawDown, "Saw Down"),
    (LfoShape::Square, "Square"),
    (LfoShape::SampleHold, "S&H Random"),
    (LfoShape::SmoothRandom, "Smooth Random"),
];

pub const SYNC_DIVS: [(&str, f32); 18] = [
    // name, length in beats
    ("8 bars", 32.0),
    ("4 bars", 16.0),
    ("2 bars", 8.0),
    ("1 bar", 4.0),
    ("1/2 D", 3.0),
    ("1/2", 2.0),
    ("1/2 T", 4.0 / 3.0),
    ("1/4 D", 1.5),
    ("1/4", 1.0),
    ("1/4 T", 2.0 / 3.0),
    ("1/8 D", 0.75),
    ("1/8", 0.5),
    ("1/8 T", 1.0 / 3.0),
    ("1/16 D", 0.375),
    ("1/16", 0.25),
    ("1/16 T", 1.0 / 6.0),
    ("1/32", 0.125),
    ("1/64", 0.0625),
];

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize, Default)]
pub enum ArpMode {
    #[default]
    Up,
    Down,
    UpDown,
    Random,
    Order,
    Chord,
}
pub const ARP_MODES: [(ArpMode, &str); 6] = [
    (ArpMode::Up, "Up"),
    (ArpMode::Down, "Down"),
    (ArpMode::UpDown, "Up/Down"),
    (ArpMode::Random, "Random"),
    (ArpMode::Order, "As Played"),
    (ArpMode::Chord, "Chord"),
];

// ---------------------------------------------------------------- FX

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize, Hash)]
pub enum FxKind {
    Hyper,
    Distortion,
    Flanger,
    Phaser,
    Chorus,
    Delay,
    Compressor,
    Reverb,
    Eq,
    Filter,
    Bode,
    Utility,
}
pub const FX_KINDS: [FxKind; 12] = [
    FxKind::Hyper,
    FxKind::Distortion,
    FxKind::Flanger,
    FxKind::Phaser,
    FxKind::Chorus,
    FxKind::Delay,
    FxKind::Compressor,
    FxKind::Reverb,
    FxKind::Eq,
    FxKind::Filter,
    FxKind::Bode,
    FxKind::Utility,
];
impl FxKind {
    pub fn name(self) -> &'static str {
        match self {
            FxKind::Hyper => "Hyper/Dimension",
            FxKind::Distortion => "Distortion",
            FxKind::Flanger => "Flanger",
            FxKind::Phaser => "Phaser",
            FxKind::Chorus => "Chorus",
            FxKind::Delay => "Delay",
            FxKind::Compressor => "Compressor",
            FxKind::Reverb => "Reverb",
            FxKind::Eq => "EQ",
            FxKind::Filter => "Filter",
            FxKind::Bode => "Bode (Freq Shift)",
            FxKind::Utility => "Utility",
        }
    }
    /// Parameter definitions of this module (max FX_PARAMS).
    pub fn params(self) -> Vec<Info> {
        use Curve::*;
        use Unit::*;
        let i = |n: &str, min: f32, max: f32, d: f32, c: Curve, u: Unit| Info::new(n, min, max, d, c, u);
        match self {
            FxKind::Hyper => vec![
                i("Mix", 0.0, 1.0, 0.5, Lin, Pct),
                i("Rate", 0.0, 1.0, 0.4, Lin, Pct),
                i("Detune", 0.0, 1.0, 0.25, Lin, Pct),
                i("Unison", 1.0, 7.0, 4.0, Lin, Int),
                i("Retrig", 0.0, 1.0, 0.0, Lin, Bool),
                i("Dim Size", 0.0, 1.0, 0.5, Lin, Pct),
                i("Dim Mix", 0.0, 1.0, 0.0, Lin, Pct),
            ],
            FxKind::Distortion => vec![
                i("Mix", 0.0, 1.0, 1.0, Lin, Pct),
                i("Drive", 0.0, 1.0, 0.25, Lin, Pct),
                i("Type", 0.0, (DIST_TYPES.len() - 1) as f32, 0.0, Lin, Choice(&DIST_TYPES)),
                i("Filter", 0.0, 2.0, 0.0, Lin, Choice(&["Off", "Pre", "Post"])),
                i("Freq", 20.0, 20000.0, 1000.0, Exp, Hz),
                i("Q", 0.0, 1.0, 0.2, Lin, Pct),
                i("Output", -24.0, 12.0, 0.0, Lin, Db),
            ],
            FxKind::Flanger => vec![
                i("Mix", 0.0, 1.0, 1.0, Lin, Pct),
                i("Rate", 0.0, 20.0, 0.078125, Pow(4.0), Hz),
                i("Depth", 0.0, 1.0, 1.0, Lin, Pct),
                i("Feedback", -0.95, 0.95, 0.5, Lin, Pct),
                i("Stereo", 0.0, 1.0, 0.5, Lin, Pct),
            ],
            FxKind::Phaser => vec![
                i("Mix", 0.0, 1.0, 1.0, Lin, Pct),
                i("Rate", 0.0, 20.0, 0.078125, Pow(4.0), Hz),
                i("Depth", 0.0, 1.0, 0.5, Lin, Pct),
                i("Freq", 20.0, 18000.0, 600.0, Exp, Hz),
                i("Feedback", 0.0, 0.95, 0.8, Lin, Pct),
                i("Stereo", 0.0, 1.0, 0.5, Lin, Pct),
            ],
            FxKind::Chorus => vec![
                i("Mix", 0.0, 1.0, 0.5, Lin, Pct),
                i("Rate", 0.0, 20.0, 0.078125, Pow(4.0), Hz),
                i("Delay 1", 0.0, 20.0, 5.0, Pow(2.0), Ms),
                i("Delay 2", 0.0, 20.0, 0.0, Pow(2.0), Ms),
                i("Depth", 0.0, 26.0, 26.0, Pow(2.0), Ms),
                i("Feedback", 0.0, 0.95, 0.095, Lin, Pct),
                i("Filter", 50.0, 20000.0, 1000.0, Exp, Hz),
            ],
            FxKind::Delay => vec![
                i("Mix", 0.0, 1.0, 0.3, Lin, Pct),
                i("Feedback", 0.0, 0.98, 0.5, Lin, Pct),
                i("Time L", 0.0, 1.0, 0.625, Lin, Pct),
                i("Time R", 0.0, 1.0, 0.625, Lin, Pct),
                i("Mode", 0.0, 2.0, 0.0, Lin, Choice(&["Normal", "Ping-Pong", "Tap->Delay"])),
                i("Freq", 40.0, 18000.0, 849.0, Exp, Hz),
                i("Q", 0.0, 1.0, 0.15, Lin, Pct),
                i("BPM Sync", 0.0, 1.0, 1.0, Lin, Bool),
            ],
            FxKind::Compressor => vec![
                i("Mix", 0.0, 1.0, 1.0, Lin, Pct),
                i("Threshold", -60.0, 0.0, -30.0, Lin, Db),
                i("Ratio", 1.0, 20.0, 4.0, Pow(2.0), Ratio),
                i("Attack", 0.1, 1000.0, 90.1, Pow(2.0), Ms),
                i("Release", 0.1, 1000.0, 90.1, Pow(2.0), Ms),
                i("Gain", 0.0, 30.0, 0.0, Pow(2.0), Db),
                i("Multiband", 0.0, 1.0, 0.0, Lin, Bool),
            ],
            FxKind::Reverb => vec![
                i("Mix", 0.0, 1.0, 0.2, Lin, Pct),
                i("Type", 0.0, 4.0, 1.0, Lin, Choice(&["Plate", "Hall", "Vintage", "Abyss", "Space"])),
                i("Size", 0.0, 1.0, 0.35, Lin, Pct),
                i("Decay", 0.2, 30.0, 2.5, Exp, Sec),
                i("Pre Delay", 0.0, 250.0, 30.6, Pow(2.0), Ms),
                i("Damping", 500.0, 20000.0, 6500.0, Exp, Hz),
                i("Low Cut", 20.0, 1000.0, 80.0, Exp, Hz),
                i("Width", 0.0, 1.0, 1.0, Lin, Pct),
            ],
            FxKind::Eq => vec![
                i("Freq 1", 21.53, 20000.0, 210.0, Exp, Hz),
                i("Gain 1", -24.0, 24.0, 0.0, Lin, Db),
                i("Q 1", 0.0, 1.0, 0.6, Lin, Pct),
                i("Type 1", 0.0, 2.0, 0.0, Lin, Choice(&["Low Shelf", "Peak", "Low Cut"])),
                i("Freq 2", 21.53, 20000.0, 2050.0, Exp, Hz),
                i("Gain 2", -24.0, 24.0, 0.0, Lin, Db),
                i("Q 2", 0.0, 1.0, 0.6, Lin, Pct),
                i("Type 2", 0.0, 2.0, 0.0, Lin, Choice(&["High Shelf", "Peak", "High Cut"])),
            ],
            FxKind::Filter => vec![
                i("Mix", 0.0, 1.0, 1.0, Lin, Pct),
                i("Type", 0.0, (FILTER_TYPES.len() - 1) as f32, 0.0, Lin, Choice(&FILTER_TYPES)),
                i("Cutoff", 8.0, 22000.0, 420.0, Exp, Hz),
                i("Reso", 0.0, 1.0, 0.0, Lin, Pct),
                i("Drive", 0.0, 1.0, 0.0, Lin, Pct),
                i("Var", 0.0, 1.0, 0.0, Lin, Pct),
                i("Stereo", -1.0, 1.0, 0.0, Lin, Pan),
            ],
            FxKind::Bode => vec![
                i("Mix", 0.0, 1.0, 0.5, Lin, Pct),
                i("Shift", -1.0, 1.0, 0.2, Lin, Pct),
                i("Feedback", 0.0, 0.9, 0.0, Lin, Pct),
                i("Stereo", 0.0, 1.0, 0.0, Lin, Pct),
            ],
            FxKind::Utility => vec![
                i("Gain", -24.0, 12.0, 0.0, Lin, Db),
                i("Pan", -1.0, 1.0, 0.0, Lin, Pan),
                i("Width", 0.0, 2.0, 1.0, Lin, Pct),
                i("Mono Bass", 0.0, 500.0, 0.0, Lin, Hz),
            ],
        }
    }
}

pub const DIST_TYPES: [&str; 18] = [
    "Tube", "Soft Clip", "Hard Clip", "Diode 1", "Diode 2", "Lin Fold", "Sin Fold", "Zero-Square",
    "Downsample", "Asym", "Rectify", "X-Shaper", "X-Shaper Asym", "Sine Shaper", "Stomp Box",
    "Tape Sat", "Overdrive", "Soft Sat",
];

// ---------------------------------------------------------------- param info

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Curve {
    Lin,
    Exp,
    Pow(f32),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Unit {
    None,
    Pct,
    Hz,
    Sec,
    Ms,
    Db,
    Semi,
    Cents,
    Pan,
    Int,
    Bool,
    Ratio,
    Choice(&'static [&'static str]),
}

#[derive(Clone, Debug)]
pub struct Info {
    pub name: String,
    pub min: f32,
    pub max: f32,
    pub default: f32,
    pub curve: Curve,
    pub unit: Unit,
}

impl Info {
    pub fn new(name: &str, min: f32, max: f32, default: f32, curve: Curve, unit: Unit) -> Self {
        Info { name: name.to_string(), min, max, default, curve, unit }
    }
    pub fn to_norm(&self, v: f32) -> f32 {
        let v = v.clamp(self.min.min(self.max), self.max.max(self.min));
        let n = match self.curve {
            Curve::Lin => (v - self.min) / (self.max - self.min),
            Curve::Exp => (v / self.min).ln() / (self.max / self.min).ln(),
            Curve::Pow(k) => ((v - self.min) / (self.max - self.min)).max(0.0).powf(1.0 / k),
        };
        if n.is_finite() { n.clamp(0.0, 1.0) } else { 0.0 }
    }
    pub fn from_norm(&self, n: f32) -> f32 {
        let n = n.clamp(0.0, 1.0);
        let v = match self.curve {
            Curve::Lin => self.min + (self.max - self.min) * n,
            Curve::Exp => self.min * (self.max / self.min).powf(n),
            Curve::Pow(k) => self.min + (self.max - self.min) * n.powf(k),
        };
        match self.unit {
            Unit::Int | Unit::Choice(_) | Unit::Bool => v.round(),
            _ => v,
        }
    }
    pub fn is_discrete(&self) -> bool {
        matches!(self.unit, Unit::Int | Unit::Choice(_) | Unit::Bool)
    }
    pub fn fmt(&self, v: f32) -> String {
        match self.unit {
            Unit::None => format!("{v:.2}"),
            Unit::Pct => format!("{:.0} %", v * 100.0),
            Unit::Hz => {
                if v >= 1000.0 { format!("{:.2} kHz", v / 1000.0) } else if v < 10.0 { format!("{v:.2} Hz") } else { format!("{v:.0} Hz") }
            }
            Unit::Sec => {
                if v < 1.0 { format!("{:.1} ms", v * 1000.0) } else { format!("{v:.2} s") }
            }
            Unit::Ms => format!("{v:.1} ms"),
            Unit::Db => format!("{v:.1} dB"),
            Unit::Semi => format!("{v:.2} st"),
            Unit::Cents => format!("{v:.0} ct"),
            Unit::Pan => {
                if v.abs() < 0.005 { "C".into() } else if v < 0.0 { format!("{:.0} L", -v * 100.0) } else { format!("{:.0} R", v * 100.0) }
            }
            Unit::Int => format!("{}", v.round() as i32),
            Unit::Bool => if v > 0.5 { "On".into() } else { "Off".into() },
            Unit::Ratio => format!("{v:.1} : 1"),
            Unit::Choice(c) => c.get(v.round().max(0.0) as usize).copied().unwrap_or("?").to_string(),
        }
    }
}

// ---------------------------------------------------------------- modulation

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize, Hash)]
pub enum ModSource {
    Env(u8),
    Lfo(u8),
    Macro(u8),
    Velocity,
    Note,
    ModWheel,
    Aftertouch,
    PitchBend,
    Random,
}
impl ModSource {
    pub fn name(self) -> String {
        match self {
            ModSource::Env(i) => format!("Env {}", i + 1),
            ModSource::Lfo(i) => format!("LFO {}", i + 1),
            ModSource::Macro(i) => format!("Macro {}", i + 1),
            ModSource::Velocity => "Velocity".into(),
            ModSource::Note => "Note #".into(),
            ModSource::ModWheel => "Mod Wheel".into(),
            ModSource::Aftertouch => "Aftertouch".into(),
            ModSource::PitchBend => "Pitch Bend".into(),
            ModSource::Random => "Note Random".into(),
        }
    }
    pub fn all() -> Vec<ModSource> {
        let mut v = vec![];
        for i in 0..NUM_ENVS as u8 { v.push(ModSource::Env(i)); }
        for i in 0..NUM_LFOS as u8 { v.push(ModSource::Lfo(i)); }
        for i in 0..NUM_MACROS as u8 { v.push(ModSource::Macro(i)); }
        v.extend([ModSource::Velocity, ModSource::Note, ModSource::ModWheel, ModSource::Aftertouch, ModSource::PitchBend, ModSource::Random]);
        v
    }
    /// Sources whose natural range is already -1..1.
    pub fn is_bipolar(self) -> bool {
        matches!(self, ModSource::PitchBend | ModSource::Note)
    }
}

/// Every modulatable destination.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize, Hash)]
pub enum Dst {
    OscLevel(u8),
    OscPan(u8),
    OscWtPos(u8),
    OscPitch(u8),
    OscFine(u8),
    OscDetune(u8),
    OscBlend(u8),
    OscWidth(u8),
    OscPhase(u8),
    OscWarp1(u8),
    OscWarp2(u8),
    NoiseLevel,
    NoisePan,
    NoisePitch,
    SubLevel,
    SubPan,
    FilCutoff(u8),
    FilReso(u8),
    FilDrive(u8),
    FilVar(u8),
    FilMix(u8),
    FilPan(u8),
    EnvAttack(u8),
    EnvDecay(u8),
    EnvSustain(u8),
    EnvRelease(u8),
    LfoRate(u8),
    Master,
    Porta,
    Fx(u8, u8),
}
pub const NUM_DST: usize = 81 + MAX_FX_SLOTS * FX_PARAMS;
impl Dst {
    pub fn dense(self) -> usize {
        match self {
            Dst::OscLevel(i) => i as usize * 12,
            Dst::OscPan(i) => i as usize * 12 + 1,
            Dst::OscWtPos(i) => i as usize * 12 + 2,
            Dst::OscPitch(i) => i as usize * 12 + 3,
            Dst::OscFine(i) => i as usize * 12 + 4,
            Dst::OscDetune(i) => i as usize * 12 + 5,
            Dst::OscBlend(i) => i as usize * 12 + 6,
            Dst::OscWidth(i) => i as usize * 12 + 7,
            Dst::OscPhase(i) => i as usize * 12 + 8,
            Dst::OscWarp1(i) => i as usize * 12 + 9,
            Dst::OscWarp2(i) => i as usize * 12 + 10,
            Dst::NoiseLevel => 36,
            Dst::NoisePan => 37,
            Dst::NoisePitch => 38,
            Dst::SubLevel => 39,
            Dst::SubPan => 40,
            Dst::FilCutoff(j) => 41 + j as usize * 6,
            Dst::FilReso(j) => 42 + j as usize * 6,
            Dst::FilDrive(j) => 43 + j as usize * 6,
            Dst::FilVar(j) => 44 + j as usize * 6,
            Dst::FilMix(j) => 45 + j as usize * 6,
            Dst::FilPan(j) => 46 + j as usize * 6,
            Dst::EnvAttack(k) => 53 + k as usize * 4,
            Dst::EnvDecay(k) => 54 + k as usize * 4,
            Dst::EnvSustain(k) => 55 + k as usize * 4,
            Dst::EnvRelease(k) => 56 + k as usize * 4,
            Dst::LfoRate(l) => 69 + l as usize,
            Dst::Master => 79,
            Dst::Porta => 80,
            Dst::Fx(s, p) => 81 + (s as usize).min(MAX_FX_SLOTS - 1) * FX_PARAMS + (p as usize).min(FX_PARAMS - 1),
        }
    }
    pub fn all_synth() -> Vec<Dst> {
        let mut v = vec![];
        for i in 0..NUM_OSC as u8 {
            v.extend([
                Dst::OscLevel(i), Dst::OscPan(i), Dst::OscWtPos(i), Dst::OscPitch(i), Dst::OscFine(i), Dst::OscDetune(i),
                Dst::OscBlend(i), Dst::OscWidth(i), Dst::OscPhase(i), Dst::OscWarp1(i), Dst::OscWarp2(i),
            ]);
        }
        v.extend([Dst::NoiseLevel, Dst::NoisePan, Dst::NoisePitch, Dst::SubLevel, Dst::SubPan]);
        for j in 0..NUM_FILTERS as u8 {
            v.extend([Dst::FilCutoff(j), Dst::FilReso(j), Dst::FilDrive(j), Dst::FilVar(j), Dst::FilMix(j), Dst::FilPan(j)]);
        }
        for k in 0..NUM_ENVS as u8 {
            v.extend([Dst::EnvAttack(k), Dst::EnvDecay(k), Dst::EnvSustain(k), Dst::EnvRelease(k)]);
        }
        for l in 0..NUM_LFOS as u8 { v.push(Dst::LfoRate(l)); }
        v.extend([Dst::Master, Dst::Porta]);
        v
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct ModRoute {
    pub src: ModSource,
    pub dst: Dst,
    /// Amount in normalised knob travel, -1..1.
    pub amount: f32,
    /// Map a 0..1 source to -1..1 before applying.
    #[serde(default)]
    pub bipolar: bool,
}

// ---------------------------------------------------------------- sections

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct WarpSlot {
    pub mode: WarpMode,
    pub amount: f32,
}
impl Default for WarpSlot {
    fn default() -> Self { WarpSlot { mode: WarpMode::Off, amount: 0.0 } }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct OscParams {
    pub on: bool,
    pub table: String,
    pub wt_pos: f32,
    pub octave: i32,
    pub semi: i32,
    pub fine: f32,
    pub coarse: f32,
    pub level: f32,
    pub pan: f32,
    pub unison: u32,
    pub detune: f32,
    pub detune_mode: DetuneMode,
    pub blend: f32,
    pub width: f32,
    pub stack: UnisonStack,
    pub uni_wt_spread: f32,
    pub phase: f32,
    pub rand_phase: f32,
    pub warp: [WarpSlot; 2],
    pub to_f1: bool,
    pub to_f2: bool,
}
impl Default for OscParams {
    fn default() -> Self {
        OscParams {
            on: false,
            table: "Basic Shapes".into(),
            wt_pos: 0.0,
            octave: 0,
            semi: 0,
            fine: 0.0,
            coarse: 0.0,
            level: 0.75,
            pan: 0.0,
            unison: 1,
            detune: 0.25,
            detune_mode: DetuneMode::Linear,
            blend: 0.75,
            width: 1.0,
            stack: UnisonStack::None,
            uni_wt_spread: 0.0,
            phase: 0.5,
            rand_phase: 1.0,
            warp: [WarpSlot::default(), WarpSlot::default()],
            to_f1: true,
            to_f2: false,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct NoiseParams {
    pub on: bool,
    pub kind: NoiseKind,
    pub level: f32,
    pub pan: f32,
    pub pitch: f32,
    pub keytrack: bool,
    pub to_f1: bool,
    pub to_f2: bool,
}
impl Default for NoiseParams {
    fn default() -> Self {
        NoiseParams { on: false, kind: NoiseKind::White, level: 0.25, pan: 0.0, pitch: 0.5, keytrack: false, to_f1: true, to_f2: false }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct SubParams {
    pub on: bool,
    pub shape: SubShape,
    pub octave: i32,
    pub level: f32,
    pub pan: f32,
    pub direct_out: bool,
    pub to_f1: bool,
    pub to_f2: bool,
}
impl Default for SubParams {
    fn default() -> Self {
        SubParams { on: false, shape: SubShape::Sine, octave: -1, level: 0.75, pan: 0.0, direct_out: false, to_f1: true, to_f2: false }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct FilterParams {
    pub on: bool,
    pub kind: usize,
    pub cutoff: f32,
    pub reso: f32,
    pub drive: f32,
    pub var: f32,
    pub mix: f32,
    pub pan: f32,
    pub keytrack: f32,
}
impl Default for FilterParams {
    fn default() -> Self {
        FilterParams { on: false, kind: 1, cutoff: 425.0, reso: 0.1, drive: 0.0, var: 0.0, mix: 1.0, pan: 0.0, keytrack: 0.0 }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct EnvParams {
    pub attack: f32,
    pub hold: f32,
    pub decay: f32,
    pub sustain: f32,
    pub release: f32,
    pub curve_a: f32,
    pub curve_d: f32,
    pub curve_r: f32,
}
impl Default for EnvParams {
    fn default() -> Self {
        EnvParams { attack: 0.0005, hold: 0.0, decay: 1.0, sustain: 1.0, release: 0.015, curve_a: 0.0, curve_d: -0.2, curve_r: -0.2 }
    }
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq)]
pub struct LfoPoint {
    pub x: f32,
    pub y: f32,
    /// Curve of the segment that ends at this point, -1..1.
    pub curve: f32,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct LfoParams {
    pub shape: LfoShape,
    pub points: Vec<LfoPoint>,
    pub mode: LfoMode,
    pub rate_hz: f32,
    pub sync: bool,
    pub sync_div: usize,
    pub rise: f32,
    pub delay: f32,
    pub smooth: f32,
    pub phase: f32,
}
impl Default for LfoParams {
    fn default() -> Self {
        LfoParams {
            shape: LfoShape::Custom,
            points: default_lfo_points(),
            mode: LfoMode::Trig,
            rate_hz: 6.25,
            sync: true,
            sync_div: 8,
            rise: 0.0,
            delay: 0.0,
            smooth: 0.0,
            phase: 0.0,
        }
    }
}
/// The original's default LFO is a triangle-like hump: 0 -> 1 -> 0.
pub fn default_lfo_points() -> Vec<LfoPoint> {
    vec![
        LfoPoint { x: 0.0, y: 0.0, curve: 0.0 },
        LfoPoint { x: 0.5, y: 1.0, curve: 0.0 },
        LfoPoint { x: 1.0, y: 0.0, curve: 0.0 },
    ]
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct FxModule {
    pub kind: FxKind,
    pub on: bool,
    pub p: Vec<f32>,
}
impl FxModule {
    pub fn new(kind: FxKind) -> Self {
        FxModule { kind, on: true, p: kind.params().iter().map(|i| i.default).collect() }
    }
    pub fn get(&self, idx: usize) -> f32 {
        let defs = self.kind.params();
        self.p.get(idx).copied().unwrap_or_else(|| defs.get(idx).map(|d| d.default).unwrap_or(0.0))
    }
}
impl Default for FxModule {
    fn default() -> Self { FxModule::new(FxKind::Reverb) }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct GlobalParams {
    pub master: f32,
    pub polyphony: u32,
    pub mono: bool,
    pub legato: bool,
    pub porta: f32,
    pub porta_always: bool,
    pub bend_up: i32,
    pub bend_down: i32,
    pub unison_range: f32,
    pub tune: f32,
    pub bpm: f32,
    pub amp_velocity: f32,
    pub filter_routing: FilterRouting,
}
impl Default for GlobalParams {
    fn default() -> Self {
        GlobalParams {
            master: 0.7,
            polyphony: 8,
            mono: false,
            legato: false,
            porta: 0.0,
            porta_always: false,
            bend_up: 2,
            bend_down: 2,
            unison_range: 2.0,
            tune: 0.0,
            bpm: 120.0,
            amp_velocity: 0.3,
            filter_routing: FilterRouting::Parallel,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct ArpParams {
    pub on: bool,
    pub mode: ArpMode,
    pub rate_div: usize,
    pub octaves: u32,
    pub gate: f32,
    pub swing: f32,
    pub latch: bool,
}
impl Default for ArpParams {
    fn default() -> Self {
        ArpParams { on: false, mode: ArpMode::Up, rate_div: 14, octaves: 1, gate: 0.6, swing: 0.0, latch: false }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Patch {
    pub name: String,
    pub category: String,
    pub author: String,
    pub osc: [OscParams; NUM_OSC],
    pub noise: NoiseParams,
    pub sub: SubParams,
    pub filters: [FilterParams; NUM_FILTERS],
    pub envs: [EnvParams; NUM_ENVS],
    pub lfos: Vec<LfoParams>,
    pub macros: [f32; NUM_MACROS],
    pub macro_names: [String; NUM_MACROS],
    pub routes: Vec<ModRoute>,
    pub fx: Vec<FxModule>,
    pub global: GlobalParams,
    pub arp: ArpParams,
}

impl Default for Patch {
    fn default() -> Self {
        let mut osc: [OscParams; NUM_OSC] = Default::default();
        osc[0].on = true;
        osc[0].wt_pos = 2.0 / 3.0; // the saw frame of "Basic Shapes"
        let mut envs: [EnvParams; NUM_ENVS] = Default::default();
        for e in envs.iter_mut().skip(1) {
            e.sustain = 0.0;
            e.decay = 1.0;
            e.release = 0.015;
        }
        Patch {
            name: "Init".into(),
            category: "Init".into(),
            author: "".into(),
            osc,
            noise: NoiseParams::default(),
            sub: SubParams::default(),
            filters: Default::default(),
            envs,
            lfos: (0..NUM_LFOS).map(|_| LfoParams::default()).collect(),
            macros: [0.0; NUM_MACROS],
            macro_names: std::array::from_fn(|i| format!("Macro {}", i + 1)),
            routes: vec![],
            fx: vec![],
            global: GlobalParams::default(),
            arp: ArpParams::default(),
        }
    }
}

impl Patch {
    /// Range, default, curve and unit of a modulatable value.
    pub fn info(&self, d: Dst) -> Info {
        use Curve::*;
        use Unit::*;
        let n = |s: &str| s.to_string();
        let mk = |name: String, min: f32, max: f32, def: f32, c: Curve, u: Unit| Info { name, min, max, default: def, curve: c, unit: u };
        let oscn = |i: u8| ["A", "B", "C"][i as usize % 3];
        match d {
            Dst::OscLevel(i) => mk(format!("{} Level", oscn(i)), 0.0, 1.0, 0.75, Lin, Pct),
            Dst::OscPan(i) => mk(format!("{} Pan", oscn(i)), -1.0, 1.0, 0.0, Lin, Pan),
            Dst::OscWtPos(i) => mk(format!("{} WT Pos", oscn(i)), 0.0, 1.0, 0.0, Lin, Pct),
            Dst::OscPitch(i) => mk(format!("{} Coarse", oscn(i)), -64.0, 64.0, 0.0, Lin, Semi),
            Dst::OscFine(i) => mk(format!("{} Fine", oscn(i)), -100.0, 100.0, 0.0, Lin, Cents),
            Dst::OscDetune(i) => mk(format!("{} Detune", oscn(i)), 0.0, 1.0, 0.25, Pow(2.0), Pct),
            Dst::OscBlend(i) => mk(format!("{} Blend", oscn(i)), 0.0, 1.0, 0.75, Lin, Pct),
            Dst::OscWidth(i) => mk(format!("{} Width", oscn(i)), 0.0, 1.0, 1.0, Lin, Pct),
            Dst::OscPhase(i) => mk(format!("{} Phase", oscn(i)), 0.0, 1.0, 0.5, Lin, Pct),
            Dst::OscWarp1(i) => mk(format!("{} Warp 1", oscn(i)), 0.0, 1.0, 0.0, Lin, Pct),
            Dst::OscWarp2(i) => mk(format!("{} Warp 2", oscn(i)), 0.0, 1.0, 0.0, Lin, Pct),
            Dst::NoiseLevel => mk(n("Noise Level"), 0.0, 1.0, 0.25, Lin, Pct),
            Dst::NoisePan => mk(n("Noise Pan"), -1.0, 1.0, 0.0, Lin, Pan),
            Dst::NoisePitch => mk(n("Noise Pitch"), 0.0, 1.0, 0.5, Lin, Pct),
            Dst::SubLevel => mk(n("Sub Level"), 0.0, 1.0, 0.75, Lin, Pct),
            Dst::SubPan => mk(n("Sub Pan"), -1.0, 1.0, 0.0, Lin, Pan),
            Dst::FilCutoff(j) => mk(format!("Filter {} Cutoff", j + 1), 8.0, 22000.0, 425.0, Exp, Hz),
            Dst::FilReso(j) => mk(format!("Filter {} Reso", j + 1), 0.0, 1.0, 0.1, Lin, Pct),
            Dst::FilDrive(j) => mk(format!("Filter {} Drive", j + 1), 0.0, 1.0, 0.0, Lin, Pct),
            Dst::FilVar(j) => mk(format!("Filter {} Var", j + 1), 0.0, 1.0, 0.0, Lin, Pct),
            Dst::FilMix(j) => mk(format!("Filter {} Mix", j + 1), 0.0, 1.0, 1.0, Lin, Pct),
            Dst::FilPan(j) => mk(format!("Filter {} Pan", j + 1), -1.0, 1.0, 0.0, Lin, Pan),
            Dst::EnvAttack(k) => mk(format!("Env {} Attack", k + 1), 0.0, 32.0, 0.0005, Pow(5.0), Sec),
            Dst::EnvDecay(k) => mk(format!("Env {} Decay", k + 1), 0.0, 32.0, 1.0, Pow(5.0), Sec),
            Dst::EnvSustain(k) => mk(format!("Env {} Sustain", k + 1), 0.0, 1.0, 1.0, Lin, Pct),
            Dst::EnvRelease(k) => mk(format!("Env {} Release", k + 1), 0.0, 32.0, 0.015, Pow(5.0), Sec),
            Dst::LfoRate(l) => mk(format!("LFO {} Rate", l + 1), 0.0, 100.0, 6.25, Pow(4.0), Hz),
            Dst::Master => mk(n("Master Volume"), 0.0, 1.0, 0.7, Lin, Pct),
            Dst::Porta => mk(n("Portamento"), 0.0, 8.0, 0.0, Pow(5.0), Sec),
            Dst::Fx(s, p) => {
                if let Some(m) = self.fx.get(s as usize) {
                    let defs = m.kind.params();
                    if let Some(i) = defs.get(p as usize) {
                        let mut i = i.clone();
                        i.name = format!("{} {}", m.kind.name(), i.name);
                        return i;
                    }
                }
                mk(n("(empty)"), 0.0, 1.0, 0.0, Lin, Pct)
            }
        }
    }

    pub fn get(&self, d: Dst) -> f32 {
        let o = |i: u8| &self.osc[i as usize % NUM_OSC];
        let f = |j: u8| &self.filters[j as usize % NUM_FILTERS];
        let e = |k: u8| &self.envs[k as usize % NUM_ENVS];
        match d {
            Dst::OscLevel(i) => o(i).level,
            Dst::OscPan(i) => o(i).pan,
            Dst::OscWtPos(i) => o(i).wt_pos,
            Dst::OscPitch(i) => o(i).coarse,
            Dst::OscFine(i) => o(i).fine,
            Dst::OscDetune(i) => o(i).detune,
            Dst::OscBlend(i) => o(i).blend,
            Dst::OscWidth(i) => o(i).width,
            Dst::OscPhase(i) => o(i).phase,
            Dst::OscWarp1(i) => o(i).warp[0].amount,
            Dst::OscWarp2(i) => o(i).warp[1].amount,
            Dst::NoiseLevel => self.noise.level,
            Dst::NoisePan => self.noise.pan,
            Dst::NoisePitch => self.noise.pitch,
            Dst::SubLevel => self.sub.level,
            Dst::SubPan => self.sub.pan,
            Dst::FilCutoff(j) => f(j).cutoff,
            Dst::FilReso(j) => f(j).reso,
            Dst::FilDrive(j) => f(j).drive,
            Dst::FilVar(j) => f(j).var,
            Dst::FilMix(j) => f(j).mix,
            Dst::FilPan(j) => f(j).pan,
            Dst::EnvAttack(k) => e(k).attack,
            Dst::EnvDecay(k) => e(k).decay,
            Dst::EnvSustain(k) => e(k).sustain,
            Dst::EnvRelease(k) => e(k).release,
            Dst::LfoRate(l) => self.lfos.get(l as usize).map(|l| l.rate_hz).unwrap_or(1.0),
            Dst::Master => self.global.master,
            Dst::Porta => self.global.porta,
            Dst::Fx(s, p) => self.fx.get(s as usize).map(|m| m.get(p as usize)).unwrap_or(0.0),
        }
    }

    pub fn set(&mut self, d: Dst, v: f32) {
        let nf = NUM_FILTERS;
        match d {
            Dst::OscLevel(i) => self.osc[i as usize % NUM_OSC].level = v,
            Dst::OscPan(i) => self.osc[i as usize % NUM_OSC].pan = v,
            Dst::OscWtPos(i) => self.osc[i as usize % NUM_OSC].wt_pos = v,
            Dst::OscPitch(i) => self.osc[i as usize % NUM_OSC].coarse = v,
            Dst::OscFine(i) => self.osc[i as usize % NUM_OSC].fine = v,
            Dst::OscDetune(i) => self.osc[i as usize % NUM_OSC].detune = v,
            Dst::OscBlend(i) => self.osc[i as usize % NUM_OSC].blend = v,
            Dst::OscWidth(i) => self.osc[i as usize % NUM_OSC].width = v,
            Dst::OscPhase(i) => self.osc[i as usize % NUM_OSC].phase = v,
            Dst::OscWarp1(i) => self.osc[i as usize % NUM_OSC].warp[0].amount = v,
            Dst::OscWarp2(i) => self.osc[i as usize % NUM_OSC].warp[1].amount = v,
            Dst::NoiseLevel => self.noise.level = v,
            Dst::NoisePan => self.noise.pan = v,
            Dst::NoisePitch => self.noise.pitch = v,
            Dst::SubLevel => self.sub.level = v,
            Dst::SubPan => self.sub.pan = v,
            Dst::FilCutoff(j) => self.filters[j as usize % nf].cutoff = v,
            Dst::FilReso(j) => self.filters[j as usize % nf].reso = v,
            Dst::FilDrive(j) => self.filters[j as usize % nf].drive = v,
            Dst::FilVar(j) => self.filters[j as usize % nf].var = v,
            Dst::FilMix(j) => self.filters[j as usize % nf].mix = v,
            Dst::FilPan(j) => self.filters[j as usize % nf].pan = v,
            Dst::EnvAttack(k) => self.envs[k as usize % NUM_ENVS].attack = v,
            Dst::EnvDecay(k) => self.envs[k as usize % NUM_ENVS].decay = v,
            Dst::EnvSustain(k) => self.envs[k as usize % NUM_ENVS].sustain = v,
            Dst::EnvRelease(k) => self.envs[k as usize % NUM_ENVS].release = v,
            Dst::LfoRate(l) => {
                if let Some(l) = self.lfos.get_mut(l as usize) {
                    l.rate_hz = v
                }
            }
            Dst::Master => self.global.master = v,
            Dst::Porta => self.global.porta = v,
            Dst::Fx(s, p) => {
                if let Some(m) = self.fx.get_mut(s as usize) {
                    let n = m.kind.params().len();
                    if m.p.len() < n {
                        let defs = m.kind.params();
                        while m.p.len() < n {
                            m.p.push(defs[m.p.len()].default);
                        }
                    }
                    if let Some(x) = m.p.get_mut(p as usize) {
                        *x = v;
                    }
                }
            }
        }
    }

    /// Keep lists the right size after loading an older or hand-written preset.
    pub fn sanitize(&mut self) {
        while self.lfos.len() < NUM_LFOS {
            self.lfos.push(LfoParams::default());
        }
        self.lfos.truncate(NUM_LFOS);
        for l in &mut self.lfos {
            if l.points.len() < 2 {
                l.points = default_lfo_points();
            }
            l.points.sort_by(|a, b| a.x.partial_cmp(&b.x).unwrap_or(std::cmp::Ordering::Equal));
            l.sync_div = l.sync_div.min(SYNC_DIVS.len() - 1);
        }
        for o in &mut self.osc {
            o.unison = o.unison.clamp(1, MAX_UNISON as u32);
            o.octave = o.octave.clamp(-4, 4);
            o.semi = o.semi.clamp(-12, 12);
        }
        for f in &mut self.filters {
            f.kind = f.kind.min(FILTER_TYPES.len() - 1);
        }
        self.fx.truncate(MAX_FX_SLOTS);
        for m in &mut self.fx {
            let defs = m.kind.params();
            m.p.resize(defs.len(), 0.0);
        }
        self.global.polyphony = self.global.polyphony.clamp(1, 32);
        self.arp.rate_div = self.arp.rate_div.min(SYNC_DIVS.len() - 1);
        self.arp.octaves = self.arp.octaves.clamp(1, 4);
    }

    /// Sum of modulation amounts routed to a destination (for drawing rings).
    pub fn routes_to(&self, d: Dst) -> impl Iterator<Item = (usize, &ModRoute)> {
        self.routes.iter().enumerate().filter(move |(_, r)| r.dst == d)
    }
}

/// Default FX rack order of the original (all modules present, off).
pub fn default_rack() -> Vec<FxModule> {
    FX_KINDS.iter().map(|k| {
        let mut m = FxModule::new(*k);
        m.on = false;
        m
    }).collect()
}
