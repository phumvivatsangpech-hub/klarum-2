//! Voices and the synth engine.
use super::filter::Filter;
use super::fx::{distort, FxUnit};
use super::modsrc::{Env, EnvTimes, Lfo};
use super::wavetable::{Bank, Wavetable};
use crate::patch::*;
use std::f32::consts::PI;
use std::sync::Arc;

pub const MAX_VOICES: usize = 32;
pub const BLOCK: usize = 32;
pub const NSRC: usize = 28;

pub fn src_index(s: ModSource) -> usize {
    match s {
        ModSource::Env(i) => (i as usize).min(NUM_ENVS - 1),
        ModSource::Lfo(i) => 4 + (i as usize).min(NUM_LFOS - 1),
        ModSource::Macro(i) => 14 + (i as usize).min(NUM_MACROS - 1),
        ModSource::Velocity => 22,
        ModSource::Note => 23,
        ModSource::ModWheel => 24,
        ModSource::Aftertouch => 25,
        ModSource::PitchBend => 26,
        ModSource::Random => 27,
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Rng {
    min: f32,
    max: f32,
    curve: Curve,
}
impl Rng {
    fn from(i: &Info) -> Rng { Rng { min: i.min, max: i.max, curve: i.curve } }
    #[inline]
    fn to_n(&self, v: f32) -> f32 {
        let n = match self.curve {
            Curve::Lin => (v - self.min) / (self.max - self.min),
            Curve::Exp => (v.max(self.min) / self.min).ln() / (self.max / self.min).ln(),
            Curve::Pow(k) => ((v - self.min) / (self.max - self.min)).max(0.0).powf(1.0 / k),
        };
        n.clamp(0.0, 1.0)
    }
    #[inline]
    fn from_n(&self, n: f32) -> f32 {
        let n = n.clamp(0.0, 1.0);
        match self.curve {
            Curve::Lin => self.min + (self.max - self.min) * n,
            Curve::Exp => self.min * (self.max / self.min).powf(n),
            Curve::Pow(k) => self.min + (self.max - self.min) * n.powf(k),
        }
    }
}

pub fn build_ranges(p: &Patch) -> Vec<Rng> {
    let mut v = vec![Rng { min: 0.0, max: 1.0, curve: Curve::Lin }; NUM_DST];
    for d in Dst::all_synth() {
        v[d.dense()] = Rng::from(&p.info(d));
    }
    for (s, m) in p.fx.iter().enumerate().take(MAX_FX_SLOTS) {
        for (pi, info) in m.kind.params().iter().enumerate().take(FX_PARAMS) {
            v[Dst::Fx(s as u8, pi as u8).dense()] = Rng::from(info);
        }
    }
    v
}

/// Modulated value of a destination.
#[inline]
fn md(p: &Patch, offs: &[f32], rng: &[Rng], d: Dst) -> f32 {
    let base = p.get(d);
    let i = d.dense();
    let o = offs[i];
    if o == 0.0 {
        base
    } else {
        let r = &rng[i];
        r.from_n(r.to_n(base) + o)
    }
}

fn compute_offsets(p: &Patch, src: &[f32; NSRC], offs: &mut [f32]) {
    for o in offs.iter_mut() {
        *o = 0.0;
    }
    for r in &p.routes {
        let mut v = src[src_index(r.src)];
        if r.bipolar && !r.src.is_bipolar() {
            v = v * 2.0 - 1.0;
        }
        offs[r.dst.dense()] += r.amount * v;
    }
}

#[inline]
fn hash01(n: u32) -> f32 {
    let mut x = n.wrapping_mul(0x9E3779B1) ^ 0x7F4A7C15;
    x ^= x >> 16;
    x = x.wrapping_mul(0x85EBCA6B);
    x ^= x >> 13;
    (x & 0xFFFFFF) as f32 / 16777215.0
}

/// Unison voice offset (-1..1) for detune modes.
fn unison_spread(mode: DetuneMode, k: usize, n: usize) -> f32 {
    if n <= 1 {
        return 0.0;
    }
    let s = k as f32 / (n - 1) as f32 * 2.0 - 1.0;
    match mode {
        DetuneMode::Linear => s,
        DetuneMode::Exp => s.signum() * s * s,
        DetuneMode::Inv => s.signum() * s.abs().sqrt(),
        DetuneMode::Super => {
            // uneven spacing like classic "super" saws: inner voices closer, slight asymmetry
            let base = s.signum() * s.abs().powf(1.4);
            base * if s > 0.0 { 0.94 } else { 1.0 }
        }
        DetuneMode::Random => hash01((k as u32).wrapping_mul(131).wrapping_add(n as u32)) * 2.0 - 1.0,
    }
}

#[inline]
fn wrap(p: f32) -> f32 {
    let w = p - p.floor();
    if w >= 1.0 { 0.0 } else { w }
}

#[inline]
pub fn warp_phase(m: WarpMode, a: f32, ph: f32, osc_mod: f32, sub: f32, noise: f32, last: f32) -> f32 {
    match m {
        WarpMode::Sync => wrap(ph * (1.0 + a * 7.0)),
        WarpMode::BendPos | WarpMode::BendNeg | WarpMode::BendPosNeg => {
            let e = match m {
                WarpMode::BendPos => 1.0 / (1.0 + a * 4.0),
                WarpMode::BendNeg => 1.0 + a * 4.0,
                _ => 5f32.powf((a - 0.5) * 2.0),
            };
            let u = ph * 2.0 - 1.0;
            0.5 + 0.5 * u.signum() * u.abs().powf(e)
        }
        WarpMode::Pwm => {
            let w = 1.0 - a * 0.98;
            if ph < w { ph / w } else { 0.0 }
        }
        WarpMode::AsymPos | WarpMode::AsymNeg | WarpMode::AsymPosNeg => {
            let c = match m {
                WarpMode::AsymPos => 0.5 + a * 0.48,
                WarpMode::AsymNeg => 0.5 - a * 0.48,
                _ => 0.5 + (a - 0.5) * 0.96,
            };
            if ph < c { ph * 0.5 / c } else { 0.5 + (ph - c) * 0.5 / (1.0 - c) }
        }
        WarpMode::Quantize => {
            if a < 0.001 {
                ph
            } else {
                let steps = 2.0 + (1.0 - a).powi(2) * 126.0;
                (ph * steps).floor() / steps
            }
        }
        WarpMode::Mirror => {
            let m2 = if ph < 0.5 { ph * 2.0 } else { (1.0 - ph) * 2.0 };
            wrap(ph + (m2 - ph) * a)
        }
        WarpMode::FmOsc => wrap(ph + a * a * 2.0 * osc_mod),
        WarpMode::FmSub => wrap(ph + a * a * 2.0 * sub),
        WarpMode::FmNoise => wrap(ph + a * a * 0.5 * noise),
        WarpMode::PdSelf => wrap(ph + a * 0.5 * last),
        _ => ph,
    }
}

#[inline]
pub fn warp_out(m: WarpMode, a: f32, x: f32, ph: f32, osc_mod: f32, sub: f32, st: &mut f32) -> f32 {
    match m {
        WarpMode::Flip => if ph > 1.0 - a { -x } else { x },
        WarpMode::Lpf => {
            let c = 1.0 - a * 0.985;
            *st += c * (x - *st);
            *st
        }
        WarpMode::Hpf => {
            let c = a * a * 0.6;
            *st += c * (x - *st);
            x - *st
        }
        WarpMode::DistTube => distort(0, x, a, st),
        WarpMode::DistSoftClip => distort(1, x, a, st),
        WarpMode::DistHardClip => distort(2, x, a, st),
        WarpMode::DistDiode => distort(3, x, a, st),
        WarpMode::DistLinFold => distort(5, x, a * 0.6, st),
        WarpMode::DistSinFold => distort(6, x, a * 0.6, st),
        WarpMode::DistZeroSquare => distort(7, x, a, st),
        WarpMode::DistAsym => distort(9, x, a, st),
        WarpMode::DistRectify => x + (distort(10, x, 0.0, st) - x) * a,
        WarpMode::DistSineShaper => x + (distort(13, x, a, st) - x) * a.min(1.0).max(0.0).sqrt(),
        WarpMode::AmOsc => x * (1.0 - a * 0.5 * (1.0 - osc_mod)),
        WarpMode::AmSub => x * (1.0 - a * 0.5 * (1.0 - sub)),
        WarpMode::RmOsc => x * (1.0 - a + a * osc_mod),
        WarpMode::RmSub => x * (1.0 - a + a * sub),
        _ => x,
    }
}

#[derive(Clone)]
struct NoiseGen {
    seed: u32,
    b: [f32; 7],
    brown: f32,
    sh: f32,
    cnt: f32,
    crackle: f32,
    ph: [f32; 6],
}
impl NoiseGen {
    fn new(seed: u32) -> Self { NoiseGen { seed: seed | 1, b: [0.0; 7], brown: 0.0, sh: 0.0, cnt: 0.0, crackle: 0.0, ph: [0.0; 6] } }
    #[inline]
    fn white(&mut self) -> f32 {
        let mut x = self.seed;
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        self.seed = x;
        (x as f32 / u32::MAX as f32) * 2.0 - 1.0
    }
    #[inline]
    fn next(&mut self, kind: NoiseKind, rate: f32, sr: f32) -> f32 {
        let w = self.white();
        match kind {
            NoiseKind::White => w,
            NoiseKind::Pink => {
                let b = &mut self.b;
                b[0] = 0.99886 * b[0] + w * 0.0555179;
                b[1] = 0.99332 * b[1] + w * 0.0750759;
                b[2] = 0.96900 * b[2] + w * 0.1538520;
                b[3] = 0.86650 * b[3] + w * 0.3104856;
                b[4] = 0.55000 * b[4] + w * 0.5329522;
                b[5] = -0.7616 * b[5] - w * 0.0168980;
                let p = b[0] + b[1] + b[2] + b[3] + b[4] + b[5] + b[6] + w * 0.5362;
                b[6] = w * 0.115926;
                p * 0.2
            }
            NoiseKind::Brown => {
                self.brown = (self.brown + w * 0.04) * 0.998;
                self.brown.clamp(-1.0, 1.0) * 2.5
            }
            NoiseKind::Crackle => {
                if (w * 0.5 + 0.5) < rate / sr * 0.02 {
                    self.crackle = if self.white() > 0.0 { 1.0 } else { -1.0 };
                }
                self.crackle *= 0.97;
                self.crackle
            }
            NoiseKind::Digital => {
                self.cnt += rate / sr;
                if self.cnt >= 1.0 {
                    self.cnt -= self.cnt.floor();
                    self.sh = w;
                }
                self.sh
            }
            NoiseKind::Metallic => {
                const R: [f32; 6] = [1.0, 1.342, 1.734, 2.183, 2.523, 3.17];
                let mut s = 0.0;
                for (i, r) in R.iter().enumerate() {
                    self.ph[i] = wrap(self.ph[i] + rate * 0.05 * r / sr);
                    s += if self.ph[i] < 0.5 { 1.0 } else { -1.0 };
                }
                s / 6.0 + w * 0.05
            }
        }
    }
}

#[inline]
fn poly_blep(t: f32, dt: f32) -> f32 {
    if t < dt {
        let t = t / dt;
        t + t - t * t - 1.0
    } else if t > 1.0 - dt {
        let t = (t - 1.0) / dt;
        t * t + t + t + 1.0
    } else {
        0.0
    }
}

fn sub_sample(shape: SubShape, ph: f32, dt: f32) -> f32 {
    match shape {
        SubShape::Sine => (2.0 * PI * ph).sin(),
        SubShape::RoundRect => (4.0 * (2.0 * PI * ph).sin()).tanh() / 4f32.tanh(),
        SubShape::Triangle => 1.0 - 4.0 * (ph - 0.5).abs(),
        SubShape::Saw => (1.0 - 2.0 * ph) + poly_blep(ph, dt),
        SubShape::Square | SubShape::Pulse => {
            let w = if shape == SubShape::Square { 0.5 } else { 0.25 };
            let mut v = if ph < w { 1.0 } else { -1.0 };
            v += poly_blep(ph, dt);
            v -= poly_blep(wrap(ph + 1.0 - w), dt);
            v
        }
    }
}

#[derive(Clone)]
struct OscState {
    ph: [f32; MAX_UNISON],
    last: [f32; MAX_UNISON],
    st1: [f32; MAX_UNISON],
    st2: [f32; MAX_UNISON],
}
impl Default for OscState {
    fn default() -> Self { OscState { ph: [0.0; MAX_UNISON], last: [0.0; MAX_UNISON], st1: [0.0; MAX_UNISON], st2: [0.0; MAX_UNISON] } }
}

pub struct Ctx<'a> {
    pub patch: &'a Patch,
    pub tables: &'a [Option<Arc<Wavetable>>; NUM_OSC],
    pub rng: &'a [Rng],
    pub sr: f32,
    pub glfo: &'a [f32; NUM_LFOS],
    pub mw: f32,
    pub at: f32,
    pub pb: f32,
    pub bpm: f32,
}

pub struct Voice {
    pub on: bool,
    pub gate: bool,
    pub note: u8,
    pub vel: f32,
    pub age: u64,
    pitch: f32,
    target: f32,
    envs: [Env; NUM_ENVS],
    lfos: Vec<Lfo>,
    rand: f32,
    osc: [OscState; NUM_OSC],
    osc_last: [f32; NUM_OSC],
    sub_ph: f32,
    noise: NoiseGen,
    filt: [[Filter; 2]; NUM_FILTERS],
    fade_in: f32,
    pub src: [f32; NSRC],
    offs: Vec<f32>,
    seed: u32,
}

impl Voice {
    fn new(sr: f32, idx: usize) -> Voice {
        Voice {
            on: false,
            gate: false,
            note: 60,
            vel: 1.0,
            age: 0,
            pitch: 60.0,
            target: 60.0,
            envs: Default::default(),
            lfos: (0..NUM_LFOS).map(|i| Lfo::new((idx * 31 + i * 7 + 1) as u32)).collect(),
            rand: 0.0,
            osc: Default::default(),
            osc_last: [0.0; NUM_OSC],
            sub_ph: 0.0,
            noise: NoiseGen::new(0x1234567 + idx as u32 * 7919),
            filt: [[Filter::new(sr), Filter::new(sr)], [Filter::new(sr), Filter::new(sr)]],
            fade_in: 1.0,
            src: [0.0; NSRC],
            offs: vec![0.0; NUM_DST],
            seed: idx as u32 * 1013 + 17,
        }
    }

    fn trigger(&mut self, p: &Patch, note: u8, vel: f32, start_pitch: f32, age: u64, retrig: bool) {
        let was_on = self.on;
        self.on = true;
        self.gate = true;
        self.note = note;
        self.vel = vel;
        self.age = age;
        self.target = note as f32;
        self.pitch = start_pitch;
        self.seed = self.seed.wrapping_mul(1664525).wrapping_add(1013904223);
        self.rand = hash01(self.seed);
        if retrig || !was_on {
            for (i, o) in p.osc.iter().enumerate() {
                for k in 0..MAX_UNISON {
                    let r = hash01(self.seed ^ ((i * 64 + k) as u32).wrapping_mul(2654435761));
                    self.osc[i].ph[k] = wrap(o.phase + r * o.rand_phase);
                    self.osc[i].last[k] = 0.0;
                }
            }
            self.sub_ph = 0.0;
            for (l, lp) in self.lfos.iter_mut().zip(p.lfos.iter()) {
                if lp.mode != LfoMode::Free {
                    l.retrigger(lp);
                }
            }
        }
        if !was_on {
            for f in self.filt.iter_mut() {
                f[0].reset();
                f[1].reset();
            }
            self.fade_in = 1.0;
        } else if retrig {
            self.fade_in = 0.0;
        }
        for e in self.envs.iter_mut() {
            if retrig || !was_on {
                e.gate_on(true);
            }
        }
    }

    fn release(&mut self) {
        self.gate = false;
        for e in self.envs.iter_mut() {
            e.gate_off();
        }
    }

    fn env_times(p: &Patch, offs: &[f32], rng: &[Rng], k: usize) -> EnvTimes {
        let e = &p.envs[k];
        let k8 = k as u8;
        EnvTimes {
            a: md(p, offs, rng, Dst::EnvAttack(k8)),
            h: e.hold,
            d: md(p, offs, rng, Dst::EnvDecay(k8)),
            s: md(p, offs, rng, Dst::EnvSustain(k8)),
            r: md(p, offs, rng, Dst::EnvRelease(k8)),
            ca: e.curve_a,
            cd: e.curve_d,
            cr: e.curve_r,
        }
    }

    pub fn lfo_hz(p: &Patch, offs: &[f32], rng: &[Rng], l: usize, bpm: f32) -> f32 {
        let lp = &p.lfos[l];
        let d = Dst::LfoRate(l as u8);
        let modded = md(p, offs, rng, d);
        if lp.sync {
            let beats = SYNC_DIVS[lp.sync_div.min(SYNC_DIVS.len() - 1)].1;
            let base = bpm / 60.0 / beats;
            let ratio = if lp.rate_hz > 1e-4 { modded / lp.rate_hz } else { 1.0 };
            base * ratio
        } else {
            modded
        }
    }

    fn render(&mut self, c: &Ctx, out_l: &mut [f32], out_r: &mut [f32]) {
        let p = c.patch;
        let sr = c.sr;
        let n = out_l.len();
        let nf = n as f32;
        let dt = nf / sr;
        let rng = c.rng;

        // ---- modulation sources
        for k in 1..NUM_ENVS {
            let t = Self::env_times(p, &self.offs, rng, k);
            self.envs[k].step(&t, nf, sr);
        }
        for k in 0..NUM_ENVS {
            self.src[k] = self.envs[k].level;
        }
        for l in 0..NUM_LFOS {
            let lp = &p.lfos[l];
            self.src[4 + l] = if lp.mode == LfoMode::Free {
                c.glfo[l]
            } else {
                let hz = Self::lfo_hz(p, &self.offs, rng, l, c.bpm);
                self.lfos[l].step(lp, hz, dt)
            };
        }
        for m in 0..NUM_MACROS {
            self.src[14 + m] = p.macros[m];
        }
        self.src[22] = self.vel;
        self.src[23] = ((self.note as f32 - 60.0) / 64.0).clamp(-1.0, 1.0);
        self.src[24] = c.mw;
        self.src[25] = c.at;
        self.src[26] = c.pb;
        self.src[27] = self.rand;
        let src = self.src;
        compute_offsets(p, &src, &mut self.offs);
        let offs = &self.offs;
        let m = |d: Dst| md(p, offs, rng, d);

        // ---- pitch
        let porta = m(Dst::Porta);
        if porta > 0.0005 && (self.pitch - self.target).abs() > 0.001 {
            let k = 1.0 - (-dt / (porta * 0.25)).exp();
            self.pitch += (self.target - self.pitch) * k;
        } else {
            self.pitch = self.target;
        }
        let bend = if c.pb >= 0.0 { c.pb * p.global.bend_up as f32 } else { c.pb * p.global.bend_down as f32 };
        let base_pitch = self.pitch + bend + p.global.tune / 100.0;

        // ---- oscillator setup
        let mut active = [false; NUM_OSC];
        let mut uni = [1usize; NUM_OSC];
        let mut inc = [[0.0f32; MAX_UNISON]; NUM_OSC];
        let mut mip = [[0usize; MAX_UNISON]; NUM_OSC];
        let mut pos = [[0.0f32; MAX_UNISON]; NUM_OSC];
        let mut gl = [[0.0f32; MAX_UNISON]; NUM_OSC];
        let mut gr = [[0.0f32; MAX_UNISON]; NUM_OSC];
        let mut warp = [[(WarpMode::Off, 0.0f32); 2]; NUM_OSC];
        for i in 0..NUM_OSC {
            let o = &p.osc[i];
            if !o.on || c.tables[i].is_none() {
                continue;
            }
            active[i] = true;
            let i8 = i as u8;
            let n_uni = (o.unison as usize).clamp(1, MAX_UNISON);
            uni[i] = n_uni;
            let level = m(Dst::OscLevel(i8));
            let gain = level * level;
            let pan = m(Dst::OscPan(i8));
            let det = m(Dst::OscDetune(i8));
            let blend = m(Dst::OscBlend(i8));
            let width = m(Dst::OscWidth(i8));
            let wt = m(Dst::OscWtPos(i8));
            let semis = base_pitch + (o.octave * 12 + o.semi) as f32 + m(Dst::OscPitch(i8)) + m(Dst::OscFine(i8)) / 100.0;
            let stack = o.stack.offsets();
            // blend weights: centre voice(s) 1, others = blend
            let mut w = [0.0f32; MAX_UNISON];
            let mut sumsq = 0.0;
            for k in 0..n_uni {
                let centre = if n_uni == 1 {
                    true
                } else if n_uni % 2 == 1 {
                    k == n_uni / 2
                } else {
                    k == n_uni / 2 || k + 1 == n_uni / 2
                };
                w[k] = if centre { 1.0 - blend * 0.5 } else { blend };
                sumsq += w[k] * w[k];
            }
            let norm = gain / sumsq.max(1e-6).sqrt();
            for k in 0..n_uni {
                let s = unison_spread(o.detune_mode, k, n_uni);
                let st = if n_uni > 1 { stack[k % stack.len()] } else { 0.0 };
                let pitch = semis + s * det * p.global.unison_range * 0.5 + st;
                let freq = 440.0 * 2f32.powf((pitch - 69.0) / 12.0);
                inc[i][k] = (freq / sr).min(0.49);
                mip[i][k] = Wavetable::mip_for(freq, sr);
                pos[i][k] = (wt + o.uni_wt_spread * s * 0.5).clamp(0.0, 1.0);
                let pk = (pan + s * width).clamp(-1.0, 1.0);
                gl[i][k] = w[k] * norm * (1.0 - pk).min(1.0);
                gr[i][k] = w[k] * norm * (1.0 + pk).min(1.0);
            }
            warp[i] = [(o.warp[0].mode, m(Dst::OscWarp1(i8))), (o.warp[1].mode, m(Dst::OscWarp2(i8)))];
        }

        // ---- noise / sub setup
        let noise_on = p.noise.on;
        let n_gain = {
            let l = m(Dst::NoiseLevel);
            l * l
        };
        let n_pan = m(Dst::NoisePan);
        let mut n_rate = 20.0 * 2f32.powf(m(Dst::NoisePitch) * 10.0);
        if p.noise.keytrack {
            n_rate *= 2f32.powf((self.pitch - 60.0) / 12.0);
        }
        let needs_sub = p.sub.on
            || p.osc.iter().any(|o| o.on && o.warp.iter().any(|w| matches!(w.mode, WarpMode::FmSub | WarpMode::AmSub | WarpMode::RmSub)));
        let sub_freq = 440.0 * 2f32.powf((base_pitch + p.sub.octave as f32 * 12.0 - 69.0) / 12.0);
        let sub_dt = (sub_freq / sr).min(0.49);
        let s_gain = {
            let l = m(Dst::SubLevel);
            l * l
        };
        let s_pan = m(Dst::SubPan);

        // ---- filters
        let note_off = self.pitch - 60.0;
        let mut f_on = [false; NUM_FILTERS];
        let mut f_mix = [1.0f32; NUM_FILTERS];
        let mut f_pan = [0.0f32; NUM_FILTERS];
        for j in 0..NUM_FILTERS {
            let fp = &p.filters[j];
            f_on[j] = fp.on;
            if !fp.on {
                continue;
            }
            let j8 = j as u8;
            let cut = m(Dst::FilCutoff(j8)) * 2f32.powf(note_off / 12.0 * fp.keytrack);
            let reso = m(Dst::FilReso(j8));
            let var = m(Dst::FilVar(j8));
            let drive = m(Dst::FilDrive(j8));
            f_mix[j] = m(Dst::FilMix(j8));
            f_pan[j] = m(Dst::FilPan(j8));
            for ch in 0..2 {
                self.filt[j][ch].set(fp.kind, cut, reso, var, drive);
            }
        }
        let serial = p.global.filter_routing == FilterRouting::Serial;
        let amp_t = Self::env_times(p, offs, rng, 0);
        let vel_gain = 1.0 - p.global.amp_velocity * (1.0 - self.vel);
        let fade_step = 1.0 / (0.002 * sr);
        let to = |o_f1: bool, o_f2: bool| -> usize {
            match (o_f1, o_f2) {
                (true, false) => 0,
                (false, true) => 1,
                (true, true) => 3,
                _ => 2,
            }
        };
        let osc_bus: [usize; NUM_OSC] = std::array::from_fn(|i| to(p.osc[i].to_f1, p.osc[i].to_f2));
        let noise_bus = to(p.noise.to_f1, p.noise.to_f2);
        let sub_bus = if p.sub.direct_out { 4 } else { to(p.sub.to_f1, p.sub.to_f2) };

        for t in 0..n {
            // bus: 0 f1, 1 f2, 2 dry, 4 direct
            let mut bus = [[0.0f32; 2]; 5];
            let ns = if noise_on { self.noise.next(p.noise.kind, n_rate, sr) } else { 0.0 };
            let sub = if needs_sub {
                let v = sub_sample(p.sub.shape, self.sub_ph, sub_dt);
                self.sub_ph = wrap(self.sub_ph + sub_dt);
                v
            } else {
                0.0
            };
            let mut new_last = [0.0f32; NUM_OSC];
            for i in 0..NUM_OSC {
                if !active[i] {
                    continue;
                }
                let table = c.tables[i].as_ref().unwrap();
                let other = match i {
                    0 => 1,
                    _ => 0,
                };
                let om = if active[other] { self.osc_last[other] } else { 0.0 };
                let st = &mut self.osc[i];
                let (mut sl, mut sr_, mut mono) = (0.0f32, 0.0f32, 0.0f32);
                let [(w1, a1), (w2, a2)] = warp[i];
                for k in 0..uni[i] {
                    let ph0 = st.ph[k];
                    st.ph[k] = wrap(ph0 + inc[i][k]);
                    let mut ph = ph0;
                    if w1 != WarpMode::Off {
                        ph = warp_phase(w1, a1, ph, om, sub, ns, st.last[k]);
                    }
                    if w2 != WarpMode::Off {
                        ph = warp_phase(w2, a2, ph, om, sub, ns, st.last[k]);
                    }
                    let mut x = table.sample(mip[i][k], pos[i][k], ph);
                    if w1 != WarpMode::Off {
                        x = warp_out(w1, a1, x, ph0, om, sub, &mut st.st1[k]);
                    }
                    if w2 != WarpMode::Off {
                        x = warp_out(w2, a2, x, ph0, om, sub, &mut st.st2[k]);
                    }
                    st.last[k] = x;
                    sl += x * gl[i][k];
                    sr_ += x * gr[i][k];
                    mono += x;
                }
                new_last[i] = mono / uni[i] as f32;
                let b = osc_bus[i];
                if b == 3 {
                    bus[0][0] += sl * 0.5;
                    bus[0][1] += sr_ * 0.5;
                    bus[1][0] += sl * 0.5;
                    bus[1][1] += sr_ * 0.5;
                } else {
                    bus[b][0] += sl;
                    bus[b][1] += sr_;
                }
            }
            self.osc_last = new_last;
            let add = |b: usize, v: f32, pan: f32, bus: &mut [[f32; 2]; 5]| {
                let (l, r) = (v * (1.0 - pan).min(1.0), v * (1.0 + pan).min(1.0));
                if b == 3 {
                    bus[0][0] += l * 0.5;
                    bus[0][1] += r * 0.5;
                    bus[1][0] += l * 0.5;
                    bus[1][1] += r * 0.5;
                } else {
                    bus[b][0] += l;
                    bus[b][1] += r;
                }
            };
            if noise_on {
                add(noise_bus, ns * n_gain, n_pan, &mut bus);
            }
            if p.sub.on {
                add(sub_bus, sub * s_gain, s_pan, &mut bus);
            }
            // filters
            let run = |j: usize, inp: [f32; 2], filt: &mut [[Filter; 2]; NUM_FILTERS]| -> [f32; 2] {
                if !f_on[j] {
                    return inp;
                }
                let mut o = [filt[j][0].process(inp[0]), filt[j][1].process(inp[1])];
                let mx = f_mix[j];
                o[0] = inp[0] + (o[0] - inp[0]) * mx;
                o[1] = inp[1] + (o[1] - inp[1]) * mx;
                let pn = f_pan[j];
                if pn < 0.0 {
                    o[1] *= 1.0 + pn;
                } else {
                    o[0] *= 1.0 - pn;
                }
                o
            };
            let (yl, yr) = if serial {
                let a = run(0, bus[0], &mut self.filt);
                let b = run(1, [a[0] + bus[1][0], a[1] + bus[1][1]], &mut self.filt);
                (b[0] + bus[2][0], b[1] + bus[2][1])
            } else {
                let a = run(0, bus[0], &mut self.filt);
                let b = run(1, bus[1], &mut self.filt);
                (a[0] + b[0] + bus[2][0], a[1] + b[1] + bus[2][1])
            };
            let amp = self.envs[0].step(&amp_t, 1.0, sr);
            if self.fade_in < 1.0 {
                self.fade_in = (self.fade_in + fade_step).min(1.0);
            }
            let g = amp * vel_gain * self.fade_in;
            out_l[t] += (yl + bus[4][0]) * g;
            out_r[t] += (yr + bus[4][1]) * g;
        }
        self.src[0] = self.envs[0].level;
        if !self.envs[0].active() {
            self.on = false;
            self.gate = false;
        }
    }
}

// ---------------------------------------------------------------- engine

#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum Ev {
    NoteOn(u8, f32),
    NoteOff(u8),
    Cc(u8, f32),
    Bend(f32),
    Aftertouch(f32),
    AllOff,
}

#[derive(Default)]
struct ArpState {
    held: Vec<u8>,
    playing: Vec<u8>,
    idx: usize,
    dir: i32,
    to_next: f64,
    gate_left: f64,
    step: u64,
}

pub struct Engine {
    pub sr: f32,
    pub patch: Patch,
    bank: Arc<Bank>,
    tables: [Option<Arc<Wavetable>>; NUM_OSC],
    rng: Vec<Rng>,
    voices: Vec<Voice>,
    glfos: Vec<Lfo>,
    pub glfo_vals: [f32; NUM_LFOS],
    mw: f32,
    at: f32,
    pb: f32,
    sustain: bool,
    sus_notes: [bool; 128],
    held: Vec<(u8, f32)>,
    last_pitch: f32,
    age: u64,
    arp: ArpState,
    fx: Vec<FxUnit>,
    fx_vals: Vec<f32>,
    global_offs: Vec<f32>,
    bl: Vec<f32>,
    br: Vec<f32>,
    pub newest_src: [f32; NSRC],
    pub newest_lfo_phase: [f32; NUM_LFOS],
}

impl Engine {
    pub fn new(sr: f32, bank: Arc<Bank>) -> Engine {
        let patch = Patch::default();
        let mut e = Engine {
            sr,
            patch: patch.clone(),
            bank,
            tables: [None, None, None],
            rng: build_ranges(&patch),
            voices: (0..MAX_VOICES).map(|i| Voice::new(sr, i)).collect(),
            glfos: (0..NUM_LFOS).map(|i| Lfo::new(9000 + i as u32)).collect(),
            glfo_vals: [0.0; NUM_LFOS],
            mw: 0.0,
            at: 0.0,
            pb: 0.0,
            sustain: false,
            sus_notes: [false; 128],
            held: vec![],
            last_pitch: 60.0,
            age: 0,
            arp: ArpState { dir: 1, ..Default::default() },
            fx: vec![],
            fx_vals: vec![0.0; FX_PARAMS],
            global_offs: vec![0.0; NUM_DST],
            bl: vec![0.0; BLOCK],
            br: vec![0.0; BLOCK],
            newest_src: [0.0; NSRC],
            newest_lfo_phase: [0.0; NUM_LFOS],
        };
        e.set_patch(patch);
        e
    }

    pub fn set_patch(&mut self, mut p: Patch) {
        p.sanitize();
        for i in 0..NUM_OSC {
            let name = &p.osc[i].table;
            let have = self.tables[i].as_ref().map(|t| &t.name == name).unwrap_or(false);
            if !have {
                if let Some(t) = self.bank.get_loaded(name) {
                    self.tables[i] = Some(t);
                }
            }
        }
        // rebuild FX units only where the kind changed
        let mut new_fx: Vec<FxUnit> = Vec::with_capacity(p.fx.len());
        let mut old: Vec<Option<FxUnit>> = std::mem::take(&mut self.fx).into_iter().map(Some).collect();
        for m in &p.fx {
            let found = old.iter_mut().position(|u| u.as_ref().map(|u| u.kind == m.kind).unwrap_or(false));
            match found {
                Some(i) => new_fx.push(old[i].take().unwrap()),
                None => new_fx.push(FxUnit::new(m.kind, self.sr)),
            }
        }
        self.fx = new_fx;
        if p.arp.on != self.patch.arp.on {
            self.all_notes_off_internal();
            self.arp.held.clear();
        }
        self.rng = build_ranges(&p);
        self.patch = p;
    }

    pub fn active_voices(&self) -> usize { self.voices.iter().filter(|v| v.on).count() }

    pub fn handle(&mut self, ev: Ev) {
        match ev {
            Ev::NoteOn(n, v) => {
                if v <= 0.0 {
                    return self.handle(Ev::NoteOff(n));
                }
                if self.patch.arp.on {
                    if !self.arp.held.contains(&n) {
                        if self.patch.arp.latch && self.held.is_empty() {
                            self.arp.held.clear();
                        }
                        self.arp.held.push(n);
                        if self.arp.held.len() == 1 {
                            self.arp.to_next = 0.0;
                            self.arp.idx = 0;
                            self.arp.dir = 1;
                        }
                    }
                    self.held.retain(|(x, _)| *x != n);
                    self.held.push((n, v));
                } else {
                    self.held.retain(|(x, _)| *x != n);
                    self.held.push((n, v));
                    self.start_note(n, v);
                }
            }
            Ev::NoteOff(n) => {
                self.held.retain(|(x, _)| *x != n);
                if self.patch.arp.on {
                    if !self.patch.arp.latch {
                        self.arp.held.retain(|x| *x != n);
                    }
                } else if self.sustain {
                    self.sus_notes[n as usize & 127] = true;
                } else {
                    self.stop_note(n);
                }
            }
            Ev::Cc(cc, v) => match cc {
                1 => self.mw = v,
                64 => {
                    self.sustain = v >= 0.5;
                    if !self.sustain {
                        for n in 0..128u8 {
                            if self.sus_notes[n as usize] {
                                self.sus_notes[n as usize] = false;
                                if !self.held.iter().any(|(x, _)| *x == n) {
                                    self.stop_note(n);
                                }
                            }
                        }
                    }
                }
                120 | 123 => self.all_notes_off_internal(),
                _ => {}
            },
            Ev::Bend(b) => self.pb = b.clamp(-1.0, 1.0),
            Ev::Aftertouch(a) => self.at = a.clamp(0.0, 1.0),
            Ev::AllOff => {
                self.held.clear();
                self.arp.held.clear();
                self.all_notes_off_internal();
                for v in self.voices.iter_mut() {
                    v.on = false;
                }
            }
        }
    }

    fn all_notes_off_internal(&mut self) {
        for v in self.voices.iter_mut() {
            if v.on {
                v.release();
            }
        }
        self.arp.playing.clear();
    }

    fn start_note(&mut self, n: u8, vel: f32) {
        self.age += 1;
        let g = &self.patch.global;
        let any_gate = self.voices.iter().any(|v| v.on && v.gate);
        let glide = g.porta > 0.0005 && (g.porta_always || any_gate);
        let start = if glide { self.last_pitch } else { n as f32 };
        self.last_pitch = n as f32;
        if g.mono {
            let legato = g.legato;
            for o in self.voices.iter_mut().skip(1) {
                if o.on {
                    o.release();
                }
            }
            let v0 = &mut self.voices[0];
            if v0.on && v0.gate && legato {
                v0.target = n as f32;
                v0.note = n;
                if !glide {
                    v0.pitch = n as f32;
                }
            } else {
                let cur = if v0.on { v0.pitch } else { start };
                v0.trigger(&self.patch, n, vel, if glide { cur } else { n as f32 }, self.age, true);
            }
            return;
        }
        let poly = (g.polyphony as usize).clamp(1, MAX_VOICES);
        // same note already sounding: retrigger it
        if let Some(i) = self.voices.iter().position(|v| v.on && v.note == n) {
            let a = self.age;
            self.voices[i].trigger(&self.patch, n, vel, start, a, true);
            return;
        }
        let active = self.voices.iter().filter(|v| v.on).count();
        let idx = if active < poly {
            self.voices.iter().position(|v| !v.on)
        } else {
            None
        };
        let idx = idx.unwrap_or_else(|| {
            // steal: oldest released voice first, else oldest
            let rel = self.voices.iter().enumerate().filter(|(_, v)| v.on && !v.gate).min_by_key(|(_, v)| v.age).map(|(i, _)| i);
            rel.unwrap_or_else(|| self.voices.iter().enumerate().filter(|(_, v)| v.on).min_by_key(|(_, v)| v.age).map(|(i, _)| i).unwrap_or(0))
        });
        let a = self.age;
        self.voices[idx].trigger(&self.patch, n, vel, start, a, true);
    }

    fn stop_note(&mut self, n: u8) {
        if self.patch.global.mono {
            // fall back to the last held note (legato)
            if let Some((last, vel)) = self.held.last().copied() {
                let v0 = &mut self.voices[0];
                if v0.on && v0.note == n {
                    if self.patch.global.legato {
                        v0.target = last as f32;
                        v0.note = last;
                        if self.patch.global.porta <= 0.0005 {
                            v0.pitch = last as f32;
                        }
                    } else {
                        self.age += 1;
                        let a = self.age;
                        let p = self.voices[0].pitch;
                        self.voices[0].trigger(&self.patch, last, vel, p, a, true);
                    }
                    self.last_pitch = last as f32;
                }
                return;
            }
        }
        for v in self.voices.iter_mut() {
            if v.on && v.gate && v.note == n {
                v.release();
            }
        }
    }

    fn run_arp(&mut self, n: usize) {
        if !self.patch.arp.on {
            return;
        }
        let a = self.patch.arp.clone();
        let step_len = SYNC_DIVS[a.rate_div].1 as f64 * 60.0 / self.patch.global.bpm.max(20.0) as f64 * self.sr as f64;
        let mut remaining = n as f64;
        while remaining > 0.0 {
            // gate off
            if !self.arp.playing.is_empty() && self.arp.gate_left <= remaining.min(self.arp.to_next) {
                let notes = std::mem::take(&mut self.arp.playing);
                for x in notes {
                    self.stop_note(x);
                }
            }
            if self.arp.to_next > remaining {
                self.arp.to_next -= remaining;
                self.arp.gate_left -= remaining;
                break;
            }
            remaining -= self.arp.to_next.max(0.0);
            self.arp.gate_left -= self.arp.to_next.max(0.0);
            // new step
            let notes = std::mem::take(&mut self.arp.playing);
            for x in notes {
                self.stop_note(x);
            }
            let swing = if self.arp.step % 2 == 0 { 1.0 + a.swing as f64 * 0.5 } else { 1.0 - a.swing as f64 * 0.5 };
            self.arp.to_next = step_len * swing;
            self.arp.gate_left = step_len * a.gate as f64;
            self.arp.step += 1;
            if self.arp.held.is_empty() {
                continue;
            }
            let mut seq: Vec<u8> = vec![];
            let mut base = self.arp.held.clone();
            if a.mode != ArpMode::Order {
                base.sort();
            }
            for o in 0..a.octaves {
                for x in &base {
                    let v = *x as u32 + o * 12;
                    if v < 128 {
                        seq.push(v as u8);
                    }
                }
            }
            let vel = self.held.last().map(|h| h.1).unwrap_or(0.8);
            let picks: Vec<u8> = match a.mode {
                ArpMode::Chord => base.clone(),
                ArpMode::Random => {
                    let r = hash01((self.arp.step as u32).wrapping_mul(7477));
                    vec![seq[(r * seq.len() as f32) as usize % seq.len()]]
                }
                ArpMode::Down => {
                    let i = self.arp.idx % seq.len();
                    vec![seq[seq.len() - 1 - i]]
                }
                ArpMode::UpDown => {
                    let len = seq.len();
                    let cyc = if len > 1 { 2 * len - 2 } else { 1 };
                    let i = self.arp.idx % cyc;
                    vec![seq[if i < len { i } else { cyc - i }]]
                }
                _ => vec![seq[self.arp.idx % seq.len()]],
            };
            self.arp.idx += 1;
            for x in picks {
                self.start_note(x, vel);
                self.arp.playing.push(x);
            }
        }
    }

    /// Render a stereo buffer.
    pub fn render(&mut self, out_l: &mut [f32], out_r: &mut [f32]) {
        let total = out_l.len();
        let mut done = 0;
        while done < total {
            let n = (total - done).min(BLOCK);
            self.render_block(n);
            out_l[done..done + n].copy_from_slice(&self.bl[..n]);
            out_r[done..done + n].copy_from_slice(&self.br[..n]);
            done += n;
        }
    }

    fn render_block(&mut self, n: usize) {
        self.run_arp(n);
        let sr = self.sr;
        let dt = n as f32 / sr;
        let bpm = self.patch.global.bpm;
        // global (free running) LFOs
        for l in 0..NUM_LFOS {
            let lp = &self.patch.lfos[l];
            let hz = Voice::lfo_hz(&self.patch, &self.global_offs, &self.rng, l, bpm);
            self.glfo_vals[l] = self.glfos[l].step(lp, hz, dt);
        }
        for x in self.bl[..n].iter_mut() {
            *x = 0.0;
        }
        for x in self.br[..n].iter_mut() {
            *x = 0.0;
        }
        {
            let ctx = Ctx {
                patch: &self.patch,
                tables: &self.tables,
                rng: &self.rng,
                sr,
                glfo: &self.glfo_vals,
                mw: self.mw,
                at: self.at,
                pb: self.pb,
                bpm,
            };
            let (bl, br) = (&mut self.bl[..n], &mut self.br[..n]);
            for v in self.voices.iter_mut() {
                if v.on {
                    v.render(&ctx, bl, br);
                }
            }
        }
        // global modulation (for FX and master) from the newest voice
        let newest = self.voices.iter().filter(|v| v.on).max_by_key(|v| v.age);
        let mut src = [0.0f32; NSRC];
        match newest {
            Some(v) => {
                src = v.src;
                for l in 0..NUM_LFOS {
                    self.newest_lfo_phase[l] = if self.patch.lfos[l].mode == LfoMode::Free { self.glfos[l].phase } else { v.lfos[l].phase };
                }
            }
            None => {
                for l in 0..NUM_LFOS {
                    src[4 + l] = self.glfo_vals[l];
                    self.newest_lfo_phase[l] = self.glfos[l].phase;
                }
                for m in 0..NUM_MACROS {
                    src[14 + m] = self.patch.macros[m];
                }
                src[24] = self.mw;
                src[25] = self.at;
                src[26] = self.pb;
            }
        }
        self.newest_src = src;
        compute_offsets(&self.patch, &src, &mut self.global_offs);
        // FX rack
        let bpm = self.patch.global.bpm;
        for (s, unit) in self.fx.iter_mut().enumerate() {
            let m = &self.patch.fx[s];
            if !m.on {
                continue;
            }
            let np = m.kind.params().len().min(FX_PARAMS);
            self.fx_vals.resize(np, 0.0);
            for pi in 0..np {
                self.fx_vals[pi] = md(&self.patch, &self.global_offs, &self.rng, Dst::Fx(s as u8, pi as u8));
            }
            unit.process(&self.fx_vals, &mut self.bl[..n], &mut self.br[..n], bpm);
        }
        // master: 0..0.854 with skew 3 (from the original's parameter table)
        let mv = md(&self.patch, &self.global_offs, &self.rng, Dst::Master);
        let gain = 0.854 * mv * mv * mv * 2.0;
        for i in 0..n {
            let (l, r) = (self.bl[i] * gain, self.br[i] * gain);
            self.bl[i] = if l.is_finite() { l.clamp(-1.5, 1.5) } else { 0.0 };
            self.br[i] = if r.is_finite() { r.clamp(-1.5, 1.5) } else { 0.0 };
        }
    }
}
