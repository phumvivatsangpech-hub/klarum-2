//! Mixer effects: the inserts on Studio tracks, return buses and the master.
//!
//! A slot holds one effect: one of the synth's FX modules (`fx.rs`), a mixing tool made here
//! (4-band EQ, limiter, gate, de-esser) or BlobTune's Auto-Tune (`autotune.rs`). The same
//! `FxChain` runs while playing (transport) and when a project is exported, so both sound alike.
use super::autotune::AutoTune;
use super::fx::{Biquad, FxUnit};
use crate::patch::{Curve, FxKind, Info, Unit, FX_KINDS};
use serde::{Deserialize, Serialize};

/// Most effects on one track, return or the master.
pub const MAX_FX: usize = 8;

/// Pitch classes allowed by a key: bit 0 = C .. bit 11 = B.
pub type ScaleMask = u16;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize, Hash)]
pub enum MixFx {
    Synth(FxKind),
    ParamEq,
    Limiter,
    Gate,
    DeEsser,
    AutoTune,
}

pub const MIXING: [MixFx; 4] = [MixFx::ParamEq, MixFx::Limiter, MixFx::Gate, MixFx::DeEsser];

pub const TUNE_KEYS: [&str; 13] = ["Project key", "C", "C#", "D", "Eb", "E", "F", "F#", "G", "Ab", "A", "Bb", "B"];
pub const TUNE_SCALES: [&str; 9] = ["Chromatic", "Major", "Minor", "Harm. Minor", "Dorian", "Mixolydian", "Pent. Major", "Pent. Minor", "Blues"];
const SCALE_STEPS: [&[u8]; 9] = [
    &[0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11],
    &[0, 2, 4, 5, 7, 9, 11],
    &[0, 2, 3, 5, 7, 8, 10],
    &[0, 2, 3, 5, 7, 8, 11],
    &[0, 2, 3, 5, 7, 9, 10],
    &[0, 2, 4, 5, 7, 9, 10],
    &[0, 2, 4, 7, 9],
    &[0, 3, 5, 7, 10],
    &[0, 3, 5, 6, 7, 10],
];

/// Mask of a scale (index into TUNE_SCALES) on a root pitch class.
pub fn scale_mask(root: usize, scale: usize) -> ScaleMask {
    let mut m = 0u16;
    for s in SCALE_STEPS.get(scale).copied().unwrap_or(SCALE_STEPS[0]) {
        m |= 1 << ((root + *s as usize) % 12);
    }
    m
}

impl MixFx {
    pub fn name(self) -> &'static str {
        match self {
            MixFx::Synth(k) => k.name(),
            MixFx::ParamEq => "Param EQ",
            MixFx::Limiter => "Limiter",
            MixFx::Gate => "Noise Gate",
            MixFx::DeEsser => "De-esser",
            MixFx::AutoTune => "Auto-Tune",
        }
    }

    /// Short name for the mixer slot buttons.
    pub fn short(self) -> &'static str {
        match self {
            MixFx::Synth(FxKind::Hyper) => "Hyper",
            MixFx::Synth(FxKind::Bode) => "Bode",
            MixFx::Synth(FxKind::Compressor) => "Comp",
            MixFx::Synth(FxKind::Distortion) => "Dist",
            MixFx::Synth(k) => k.name(),
            MixFx::ParamEq => "P-EQ",
            MixFx::Limiter => "Limiter",
            MixFx::Gate => "Gate",
            MixFx::DeEsser => "De-ess",
            MixFx::AutoTune => "AutoTune",
        }
    }

    /// Every effect, in menu order with its group name.
    pub fn all() -> Vec<(&'static str, MixFx)> {
        let mut v: Vec<(&str, MixFx)> = FX_KINDS.iter().map(|k| ("Klarum FX", MixFx::Synth(*k))).collect();
        v.extend(MIXING.iter().map(|m| ("Mixing", *m)));
        v.push(("BlobTune", MixFx::AutoTune));
        v
    }

    pub fn params(self) -> Vec<Info> {
        use Curve::*;
        use Unit::*;
        let i = |n: &str, min: f32, max: f32, d: f32, c: Curve, u: Unit| Info::new(n, min, max, d, c, u);
        match self {
            MixFx::Synth(k) => k.params(),
            MixFx::ParamEq => {
                let mut v = vec![];
                for (b, (f, q)) in [(100.0, 0.7), (400.0, 1.0), (2500.0, 1.0), (8000.0, 0.7)].iter().enumerate() {
                    let n = ["Low", "Mid 1", "Mid 2", "High"][b];
                    v.push(i(&format!("{n} Freq"), 20.0, 20000.0, *f, Exp, Hz));
                    v.push(i(&format!("{n} Gain"), -18.0, 18.0, 0.0, Lin, Db));
                    v.push(i(&format!("{n} Q"), 0.1, 10.0, *q, Exp, None));
                }
                v.push(i("Low Cut", 10.0, 1000.0, 10.0, Exp, Hz));
                v.push(i("Output", -18.0, 18.0, 0.0, Lin, Db));
                v
            }
            MixFx::Limiter => vec![
                i("Input", 0.0, 24.0, 0.0, Lin, Db),
                i("Ceiling", -12.0, 0.0, -0.3, Lin, Db),
                i("Release", 10.0, 1000.0, 120.0, Exp, Ms),
            ],
            MixFx::Gate => vec![
                i("Threshold", -80.0, 0.0, -50.0, Lin, Db),
                i("Attack", 0.1, 50.0, 1.0, Exp, Ms),
                i("Hold", 0.0, 500.0, 50.0, Pow(2.0), Ms),
                i("Release", 5.0, 2000.0, 150.0, Exp, Ms),
                i("Range", -80.0, 0.0, -80.0, Lin, Db),
            ],
            MixFx::DeEsser => vec![
                i("Freq", 2000.0, 12000.0, 6000.0, Exp, Hz),
                i("Threshold", -60.0, 0.0, -30.0, Lin, Db),
                i("Amount", 0.0, 24.0, 10.0, Lin, Db),
                i("Listen", 0.0, 1.0, 0.0, Lin, Bool),
            ],
            MixFx::AutoTune => vec![
                i("Key", 0.0, 12.0, 0.0, Lin, Choice(&TUNE_KEYS)),
                i("Scale", 0.0, (TUNE_SCALES.len() - 1) as f32, 1.0, Lin, Choice(&TUNE_SCALES)),
                i("Speed", 0.0, 400.0, 25.0, Pow(2.0), Ms),
                i("Amount", 0.0, 1.0, 1.0, Lin, Pct),
                i("Humanize", 0.0, 1.0, 0.0, Lin, Pct),
                i("Formant", -7.0, 7.0, 0.0, Lin, Semi),
                i("Mix", 0.0, 1.0, 1.0, Lin, Pct),
            ],
        }
    }

    pub fn defaults(self) -> Vec<f32> {
        self.params().iter().map(|p| p.default).collect()
    }
}

#[inline]
fn db(x: f32) -> f32 {
    10f32.powf(x / 20.0)
}
#[inline]
fn coef(ms: f32, sr: f32) -> f32 {
    if ms <= 0.0 {
        0.0
    } else {
        (-1.0 / (ms * 0.001 * sr)).exp()
    }
}

// ------------------------------------------------------------ 4-band EQ

struct ParamEq {
    bands: [Biquad; 5],
    last: Vec<f32>,
}
impl ParamEq {
    fn process(&mut self, p: &[f32], l: &mut [f32], r: &mut [f32], sr: f32) {
        if self.last.as_slice() != p {
            for b in 0..4 {
                let kind = match b {
                    0 => 0,
                    3 => 2,
                    _ => 1,
                };
                self.bands[b].set(kind, p[b * 3], p[b * 3 + 2], p[b * 3 + 1], sr);
            }
            self.bands[4].set(3, p[12], 0.707, 0.0, sr);
            self.last.clear();
            self.last.extend_from_slice(p);
        }
        let flat: [bool; 4] = std::array::from_fn(|b| p[b * 3 + 1].abs() < 0.01);
        let cut = p[12] > 10.5;
        let out = db(p[13]);
        for i in 0..l.len() {
            let (mut a, mut b) = (l[i], r[i]);
            if cut {
                a = self.bands[4].run(0, a);
                b = self.bands[4].run(1, b);
            }
            for k in 0..4 {
                if !flat[k] {
                    a = self.bands[k].run(0, a);
                    b = self.bands[k].run(1, b);
                }
            }
            l[i] = a * out;
            r[i] = b * out;
        }
    }
}

// ------------------------------------------------------------ limiter

struct Limiter {
    look: usize,
    dl: Vec<f32>,
    dr: Vec<f32>,
    w: usize,
    gain: f32,
}
impl Limiter {
    fn new(sr: f32) -> Limiter {
        let look = (0.003 * sr) as usize + 1;
        Limiter { look, dl: vec![0.0; look], dr: vec![0.0; look], w: 0, gain: 1.0 }
    }
    fn process(&mut self, p: &[f32], l: &mut [f32], r: &mut [f32], sr: f32) {
        let input = db(p[0]);
        let ceil = db(p[1]);
        let rel = coef(p[2], sr);
        // the gain may fall to its target within the look-ahead time
        let att = coef(self.look as f32 * 1000.0 / sr / 3.0, sr);
        for i in 0..l.len() {
            let (a, b) = (l[i] * input, r[i] * input);
            let peak = a.abs().max(b.abs());
            let want = if peak > ceil { ceil / peak } else { 1.0 };
            self.gain = if want < self.gain { want + (self.gain - want) * att } else { want + (self.gain - want) * rel };
            let (da, dbb) = (self.dl[self.w], self.dr[self.w]);
            self.dl[self.w] = a;
            self.dr[self.w] = b;
            self.w = (self.w + 1) % self.look;
            l[i] = (da * self.gain).clamp(-ceil, ceil);
            r[i] = (dbb * self.gain).clamp(-ceil, ceil);
        }
    }
}

// ------------------------------------------------------------ gate

struct Gate {
    env: f32,
    gain: f32,
    hold: f32,
}
impl Gate {
    fn process(&mut self, p: &[f32], l: &mut [f32], r: &mut [f32], sr: f32) {
        let thr = db(p[0]);
        let att = coef(p[1], sr);
        let hold = p[2] * 0.001 * sr;
        let rel = coef(p[3], sr);
        let floor = db(p[4]);
        let det = coef(5.0, sr);
        for i in 0..l.len() {
            let x = l[i].abs().max(r[i].abs());
            self.env = if x > self.env { x } else { x + (self.env - x) * det };
            if self.env >= thr {
                self.hold = hold;
            } else if self.hold > 0.0 {
                self.hold -= 1.0;
            }
            let want = if self.env >= thr || self.hold > 0.0 { 1.0 } else { floor };
            self.gain = if want > self.gain { want + (self.gain - want) * att } else { want + (self.gain - want) * rel };
            l[i] *= self.gain;
            r[i] *= self.gain;
        }
    }
}

// ------------------------------------------------------------ de-esser

struct DeEsser {
    hp: Biquad,
    side: Biquad,
    env: f32,
    gain: f32,
    last_f: f32,
}
impl DeEsser {
    fn process(&mut self, p: &[f32], l: &mut [f32], r: &mut [f32], sr: f32) {
        if p[0] != self.last_f {
            self.hp.set(3, p[0], 0.707, 0.0, sr);
            self.side.set(3, p[0], 0.707, 0.0, sr);
            self.last_f = p[0];
        }
        let thr = db(p[1]);
        let most = db(-p[2]);
        let listen = p[3] > 0.5;
        let det = coef(10.0, sr);
        let att = coef(0.5, sr);
        let rel = coef(60.0, sr);
        for i in 0..l.len() {
            let s = self.side.run(0, (l[i] + r[i]) * 0.5).abs();
            self.env = if s > self.env { s } else { s + (self.env - s) * det };
            let want = if self.env > thr { (thr / self.env).max(most) } else { 1.0 };
            self.gain = if want < self.gain { want + (self.gain - want) * att } else { want + (self.gain - want) * rel };
            // split into the hiss band and the rest, turn the band down, put back together
            let hl = self.hp.run(0, l[i]);
            let hr = self.hp.run(1, r[i]);
            if listen {
                l[i] = hl * (1.0 - self.gain) * 2.0;
                r[i] = hr * (1.0 - self.gain) * 2.0;
            } else {
                l[i] -= hl * (1.0 - self.gain);
                r[i] -= hr * (1.0 - self.gain);
            }
        }
    }
}

// ------------------------------------------------------------ one unit

enum Imp {
    Synth(Box<FxUnit>),
    Peq(Box<ParamEq>),
    Lim(Limiter),
    Gate(Gate),
    Dees(Box<DeEsser>),
    Tune(Box<AutoTune>),
}

pub struct MixUnit {
    pub kind: MixFx,
    sr: f32,
    /// Number of values the effect reads.
    n: usize,
    imp: Imp,
}

impl MixUnit {
    pub fn new(kind: MixFx, sr: f32) -> MixUnit {
        let imp = match kind {
            MixFx::Synth(k) => Imp::Synth(Box::new(FxUnit::new(k, sr))),
            MixFx::ParamEq => Imp::Peq(Box::new(ParamEq { bands: [Biquad::new(), Biquad::new(), Biquad::new(), Biquad::new(), Biquad::new()], last: vec![] })),
            MixFx::Limiter => Imp::Lim(Limiter::new(sr)),
            MixFx::Gate => Imp::Gate(Gate { env: 0.0, gain: 0.0, hold: 0.0 }),
            MixFx::DeEsser => Imp::Dees(Box::new(DeEsser { hp: Biquad::new(), side: Biquad::new(), env: 0.0, gain: 1.0, last_f: -1.0 })),
            MixFx::AutoTune => Imp::Tune(Box::new(AutoTune::new(sr))),
        };
        MixUnit { kind, sr, n: kind.params().len(), imp }
    }

    /// Samples this unit delays its output by.
    pub fn latency(&self) -> usize {
        match &self.imp {
            Imp::Lim(l) => l.look,
            Imp::Tune(t) => t.latency(),
            _ => 0,
        }
    }

    /// `p` holds the values (as `kind.params()` describes them); `key` is the project's key
    /// for Auto-Tune's "Project key".
    pub fn process(&mut self, p: &[f32], l: &mut [f32], r: &mut [f32], bpm: f32, key: Option<ScaleMask>) {
        let sr = self.sr;
        if p.len() < self.n {
            return;
        }
        match &mut self.imp {
            Imp::Synth(u) => u.process(p, l, r, bpm),
            Imp::Peq(u) => u.process(p, l, r, sr),
            Imp::Lim(u) => u.process(p, l, r, sr),
            Imp::Gate(u) => u.process(p, l, r, sr),
            Imp::Dees(u) => u.process(p, l, r, sr),
            Imp::Tune(u) => {
                let k = p[0].round() as usize;
                let scale = p[1].round() as usize;
                let mask = if k == 0 { key.unwrap_or(scale_mask(0, 0)) } else { scale_mask(k - 1, scale) };
                u.process(l, r, mask, p[2], p[3], p[4], p[5], p[6]);
            }
        }
    }
}

// ------------------------------------------------------------ a chain of slots

/// What the project stores for one slot.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FxSlot {
    pub kind: MixFx,
    pub on: bool,
    pub params: Vec<f32>,
}

impl FxSlot {
    pub fn new(kind: MixFx) -> FxSlot {
        FxSlot { kind, on: true, params: kind.defaults() }
    }
    /// Values, padded with defaults if the stored list is short.
    pub fn values(&self) -> Vec<f32> {
        let d = self.kind.defaults();
        (0..d.len()).map(|i| self.params.get(i).copied().unwrap_or(d[i])).collect()
    }
}

struct ChainSlot {
    unit: MixUnit,
    on: bool,
    params: Vec<f32>,
}

/// Effects run one after another on a stereo block.
#[derive(Default)]
pub struct FxChain {
    slots: Vec<ChainSlot>,
    sr: f32,
    pub key: Option<ScaleMask>,
}

impl FxChain {
    pub fn new(slots: &[FxSlot], sr: f32, key: Option<ScaleMask>) -> FxChain {
        let mut c = FxChain { slots: vec![], sr, key };
        c.sync(slots, key);
        c
    }

    pub fn is_empty(&self) -> bool {
        !self.slots.iter().any(|s| s.on)
    }

    pub fn latency(&self) -> usize {
        self.slots.iter().filter(|s| s.on).map(|s| s.unit.latency()).sum()
    }

    /// Match the stored slots: values and on/off are copied; units of the same kind are kept
    /// (so reverb tails and delays go on), new kinds are made.
    pub fn sync(&mut self, slots: &[FxSlot], key: Option<ScaleMask>) {
        self.key = key;
        let same = self.slots.len() == slots.len() && self.slots.iter().zip(slots).all(|(a, b)| a.unit.kind == b.kind);
        if same {
            for (a, b) in self.slots.iter_mut().zip(slots) {
                a.on = b.on;
                let v = b.values();
                if a.params != v {
                    a.params = v;
                }
            }
            return;
        }
        let mut old: Vec<Option<ChainSlot>> = std::mem::take(&mut self.slots).into_iter().map(Some).collect();
        for s in slots.iter().take(MAX_FX) {
            let reuse = old.iter_mut().find(|o| o.as_ref().map(|o| o.unit.kind == s.kind).unwrap_or(false)).and_then(|o| o.take());
            let unit = match reuse {
                Some(c) => c.unit,
                None => MixUnit::new(s.kind, self.sr),
            };
            self.slots.push(ChainSlot { unit, on: s.on, params: s.values() });
        }
    }

    pub fn process(&mut self, l: &mut [f32], r: &mut [f32], bpm: f32) {
        let key = self.key;
        for s in self.slots.iter_mut() {
            if s.on {
                s.unit.process(&s.params, l, r, bpm, key);
            }
        }
    }
}
