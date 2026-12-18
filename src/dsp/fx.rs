//! The FX rack. Each unit processes a stereo block in place.
use super::filter::Filter;
use crate::patch::{FxKind, SYNC_DIVS};
use std::f32::consts::PI;

struct Line {
    buf: Vec<f32>,
    w: usize,
}
impl Line {
    fn new(n: usize) -> Line { Line { buf: vec![0.0; n.next_power_of_two().max(4)], w: 0 } }
    #[inline]
    fn push(&mut self, x: f32) {
        let m = self.buf.len() - 1;
        self.buf[self.w] = x;
        self.w = (self.w + 1) & m;
    }
    /// Read `d` samples back (d >= 1).
    #[inline]
    fn read(&self, d: f32) -> f32 {
        let m = self.buf.len() - 1;
        let d = d.clamp(1.0, (self.buf.len() - 2) as f32);
        let rp = self.w as f32 + self.buf.len() as f32 - d;
        let i = rp as usize;
        let f = rp - i as f32;
        let a = self.buf[i & m];
        let b = self.buf[(i + 1) & m];
        a + (b - a) * f
    }
}

#[inline]
fn tanh_f(x: f32) -> f32 {
    let x = x.clamp(-3.0, 3.0);
    let x2 = x * x;
    x * (27.0 + x2) / (27.0 + 9.0 * x2)
}
#[inline]
fn db(x: f32) -> f32 { 10f32.powf(x / 20.0) }

/// Distortion curves, shared with the oscillator warp menu.
pub fn distort(kind: usize, x: f32, drive: f32, state: &mut f32) -> f32 {
    let g = 1.0 + drive * drive * 40.0;
    let v = x * g;
    match kind {
        0 => tanh_f(v + 0.25 * drive) - tanh_f(0.25 * drive),                 // Tube
        1 => tanh_f(v),                                                        // Soft clip
        2 => v.clamp(-1.0, 1.0),                                               // Hard clip
        3 => if v > 0.0 { tanh_f(v) } else { tanh_f(v * 0.25) * 0.5 },          // Diode 1
        4 => if v > 0.0 { v.min(1.0) } else { (v * 0.1).max(-0.2) },           // Diode 2
        5 => {                                                                 // Lin fold
            let t = (v + 1.0) * 0.25;
            let t = t - t.floor();
            (4.0 * (t - 0.5).abs() - 1.0) * -1.0
        }
        6 => (v * PI * 0.5).sin(),                                             // Sin fold
        7 => v.signum() * (v.abs()).min(1.0).powf(1.0 / (1.0 + drive * 6.0)) * if v.abs() > 1.0 { 1.0 } else { 1.0 }, // Zero-square
        8 => {                                                                 // Downsample
            let steps = 1.0 + drive * 40.0;
            *state += 1.0;
            if *state >= steps { *state = 0.0; }
            if *state == 0.0 { x } else { f32::NAN }
        }
        9 => tanh_f(v + drive) - tanh_f(drive),                                // Asym
        10 => (v.abs() * 2.0 - 0.6).clamp(-1.0, 1.0),                         // Rectify
        11 => { let y = v.clamp(-2.0, 2.0); y - y * y * y / 6.75 }              // X-Shaper
        12 => { let y = (v + 0.3 * drive).clamp(-2.0, 2.0); y - y * y * y / 6.75 } // X-Shaper asym
        13 => (x * PI * (1.0 + drive * 6.0)).sin(),                            // Sine shaper
        14 => tanh_f(v * 1.5) * 0.8 + (v * 0.5).clamp(-0.2, 0.2),              // Stomp box
        15 => { let y = tanh_f(v * 0.8); y - 0.1 * y * y * y }                  // Tape sat
        16 => if v.abs() < 1.0 / 3.0 { 2.0 * v } else { v.signum() * (3.0 - (2.0 - 3.0 * v.abs()).max(0.0).powi(2)) / 3.0 }, // Overdrive
        _ => v / (1.0 + v.abs()),                                              // Soft sat
    }
}

pub(crate) struct Biquad {
    b: [f32; 3],
    a: [f32; 2],
    z: [[f32; 2]; 2],
}
impl Biquad {
    pub(crate) fn new() -> Self { Biquad { b: [1.0, 0.0, 0.0], a: [0.0, 0.0], z: [[0.0; 2]; 2] } }
    /// kind: 0 low shelf, 1 peak, 2 high shelf, 3 low cut (HP), 4 high cut (LP)
    pub(crate) fn set(&mut self, kind: usize, f: f32, q: f32, gain_db: f32, sr: f32) {
        let a = 10f32.powf(gain_db / 40.0);
        let w0 = 2.0 * PI * f.clamp(10.0, sr * 0.45) / sr;
        let (s, c) = w0.sin_cos();
        let alpha = s / (2.0 * q.max(0.1));
        let (b0, b1, b2, a0, a1, a2) = match kind {
            0 => {
                let sq = 2.0 * a.sqrt() * alpha;
                (a * ((a + 1.0) - (a - 1.0) * c + sq), 2.0 * a * ((a - 1.0) - (a + 1.0) * c), a * ((a + 1.0) - (a - 1.0) * c - sq),
                 (a + 1.0) + (a - 1.0) * c + sq, -2.0 * ((a - 1.0) + (a + 1.0) * c), (a + 1.0) + (a - 1.0) * c - sq)
            }
            2 => {
                let sq = 2.0 * a.sqrt() * alpha;
                (a * ((a + 1.0) + (a - 1.0) * c + sq), -2.0 * a * ((a - 1.0) + (a + 1.0) * c), a * ((a + 1.0) + (a - 1.0) * c - sq),
                 (a + 1.0) - (a - 1.0) * c + sq, 2.0 * ((a - 1.0) - (a + 1.0) * c), (a + 1.0) - (a - 1.0) * c - sq)
            }
            3 => ((1.0 + c) / 2.0, -(1.0 + c), (1.0 + c) / 2.0, 1.0 + alpha, -2.0 * c, 1.0 - alpha),
            4 => ((1.0 - c) / 2.0, 1.0 - c, (1.0 - c) / 2.0, 1.0 + alpha, -2.0 * c, 1.0 - alpha),
            _ => (1.0 + alpha * a, -2.0 * c, 1.0 - alpha * a, 1.0 + alpha / a, -2.0 * c, 1.0 - alpha / a),
        };
        self.b = [b0 / a0, b1 / a0, b2 / a0];
        self.a = [a1 / a0, a2 / a0];
    }
    #[inline]
    pub(crate) fn run(&mut self, ch: usize, x: f32) -> f32 {
        let z = &mut self.z[ch];
        let y = self.b[0] * x + z[0];
        z[0] = self.b[1] * x - self.a[0] * y + z[1];
        z[1] = self.b[2] * x - self.a[1] * y;
        y
    }
}

#[inline]
fn svf_band(x: f32, g: f32, k: f32, s: &mut [f32; 2]) -> (f32, f32) {
    let a1 = 1.0 / (1.0 + g * (g + k));
    let a2 = g * a1;
    let a3 = g * a2;
    let v3 = x - s[1];
    let v1 = a1 * s[0] + a2 * v3;
    let v2 = s[1] + a2 * s[0] + a3 * v3;
    s[0] = 2.0 * v1 - s[0];
    s[1] = 2.0 * v2 - s[1];
    (v1, v2)
}

pub struct FxUnit {
    pub kind: FxKind,
    sr: f32,
    lines: Vec<Line>,
    phase: f32,
    st: Vec<f32>,
    filt: Vec<Filter>,
    bq: Vec<Biquad>,
    env: f32,
    envs: [f32; 3],
}

const REV_LENS: [f32; 8] = [1557.0, 1617.0, 1491.0, 1422.0, 1277.0, 1356.0, 1188.0, 1116.0];
const AP_LENS: [f32; 4] = [225.0, 341.0, 441.0, 556.0];
const HILBERT_A: [f32; 4] = [0.6923878, 0.9360654322959, 0.9882295226860, 0.9987488452737];
const HILBERT_B: [f32; 4] = [0.4021921162426, 0.8561710882420, 0.9722909545651, 0.9952884791278];

impl FxUnit {
    pub fn new(kind: FxKind, sr: f32) -> FxUnit {
        let ms = |m: f32| (m * 0.001 * sr) as usize + 8;
        let (lines, st, filt, bq): (Vec<Line>, usize, usize, usize) = match kind {
            FxKind::Hyper => ((0..4).map(|_| Line::new(ms(60.0))).collect(), 8, 0, 0),
            FxKind::Distortion => (vec![], 8, 0, 0),
            FxKind::Flanger => ((0..2).map(|_| Line::new(ms(20.0))).collect(), 2, 0, 0),
            FxKind::Phaser => (vec![], 32, 0, 0),
            FxKind::Chorus => ((0..2).map(|_| Line::new(ms(80.0))).collect(), 4, 0, 0),
            FxKind::Delay => ((0..2).map(|_| Line::new(ms(4100.0))).collect(), 8, 0, 0),
            FxKind::Compressor => (vec![], 8, 0, 0),
            FxKind::Reverb => {
                let mut v: Vec<Line> = (0..8).map(|_| Line::new(ms(400.0))).collect();
                v.extend((0..8).map(|_| Line::new(ms(40.0))));
                v.push(Line::new(ms(260.0)));
                v.push(Line::new(ms(260.0)));
                (v, 16, 0, 0)
            }
            FxKind::Eq => (vec![], 0, 0, 2),
            FxKind::Filter => (vec![], 0, 2, 0),
            FxKind::Bode => (vec![], 80, 0, 0),
            FxKind::Utility => (vec![], 4, 0, 0),
        };
        FxUnit {
            kind,
            sr,
            lines,
            phase: 0.0,
            st: vec![0.0; st],
            filt: (0..filt).map(|_| Filter::new(sr)).collect(),
            bq: (0..bq).map(|_| Biquad::new()).collect(),
            env: 0.0,
            envs: [0.0; 3],
        }
    }

    pub fn reset_phase(&mut self) { self.phase = 0.0; }

    /// Process a block. `p` holds the module's current (modulated) values.
    pub fn process(&mut self, p: &[f32], l: &mut [f32], r: &mut [f32], bpm: f32) {
        let sr = self.sr;
        let n = l.len();
        let g = |i: usize| p.get(i).copied().unwrap_or(0.0);
        match self.kind {
            FxKind::Hyper => {
                let (mix, rate, detune, uni) = (g(0), g(1), g(2), g(3).round().clamp(1.0, 7.0) as usize);
                let (dsize, dmix) = (g(5), g(6));
                let hz = 0.05 + rate * rate * 6.0;
                for i in 0..n {
                    let (xl, xr) = (l[i], r[i]);
                    self.lines[0].push(xl);
                    self.lines[1].push(xr);
                    self.phase = (self.phase + hz / sr).fract();
                    let (mut wl, mut wr) = (0.0, 0.0);
                    for v in 0..uni {
                        let ph = self.phase + v as f32 / uni as f32;
                        let m = (2.0 * PI * ph).sin();
                        let base = 6.0 + v as f32 * 3.1;
                        let d = (base + m * detune * 4.0) * 0.001 * sr;
                        let d2 = (base + 1.3 + (2.0 * PI * (ph + 0.25)).sin() * detune * 4.0) * 0.001 * sr;
                        wl += self.lines[0].read(d);
                        wr += self.lines[1].read(d2);
                    }
                    let norm = 1.0 / (uni as f32).sqrt();
                    let (hl, hr) = (xl + (wl * norm - xl) * mix, xr + (wr * norm - xr) * mix);
                    // dimension: widen with cross-delayed side
                    let mid = (hl + hr) * 0.5;
                    let side = (hl - hr) * 0.5;
                    self.lines[2].push(mid);
                    let dd = (5.0 + dsize * 25.0) * 0.001 * sr;
                    let extra = self.lines[2].read(dd) * 0.7;
                    self.lines[3].push(side);
                    let s2 = side + dmix * (extra - self.lines[3].read(dd * 0.7) * 0.3);
                    l[i] = mid + s2;
                    r[i] = mid - s2;
                }
            }
            FxKind::Distortion => {
                let (mix, drive, kind, fmode, freq, q, out) = (g(0), g(1), g(2).round() as usize, g(3).round() as usize, g(4), g(5), db(g(6)));
                let gf = (PI * freq.min(sr * 0.45) / sr).tan();
                let k = 2.0 - q * 1.9;
                for (ch, buf) in [&mut *l, &mut *r].into_iter().enumerate() {
                    for x in buf.iter_mut() {
                        let dry = *x;
                        let mut v = *x;
                        let mut s2 = [self.st[ch * 4], self.st[ch * 4 + 1]];
                        if fmode == 1 {
                            v = svf_band(v, gf, k, &mut s2).0 * k.sqrt() * 1.5;
                        }
                        let mut hold = self.st[ch * 4 + 2];
                        let mut y = distort(kind, v, drive, &mut hold);
                        if y.is_nan() {
                            y = self.st[ch * 4 + 3];
                        } else if kind == 8 {
                            self.st[ch * 4 + 3] = y;
                        }
                        self.st[ch * 4 + 2] = hold;
                        if fmode == 2 {
                            y = svf_band(y, gf, k, &mut s2).0 * k.sqrt() * 1.5;
                        }
                        self.st[ch * 4] = s2[0];
                        self.st[ch * 4 + 1] = s2[1];
                        *x = (dry + (y - dry) * mix) * out;
                    }
                }
            }
            FxKind::Flanger => {
                let (mix, rate, depth, fb, stereo) = (g(0), g(1), g(2), g(3), g(4));
                for i in 0..n {
                    self.phase = (self.phase + rate / sr).fract();
                    for ch in 0..2 {
                        let ph = self.phase + ch as f32 * stereo * 0.5;
                        let m = 0.5 + 0.5 * (2.0 * PI * ph).sin();
                        let d = (0.3 + depth * 6.0 * m) * 0.001 * sr;
                        let x = if ch == 0 { l[i] } else { r[i] };
                        let y = self.lines[ch].read(d);
                        self.lines[ch].push(tanh_f(x + y * fb));
                        let o = x + (0.5 * (x + y) - x) * mix * 2.0f32.min(1.0 + mix);
                        if ch == 0 { l[i] = o } else { r[i] = o }
                    }
                }
            }
            FxKind::Phaser => {
                let (mix, rate, depth, freq, fb, stereo) = (g(0), g(1), g(2), g(3), g(4), g(5));
                for i in 0..n {
                    self.phase = (self.phase + rate / sr).fract();
                    for ch in 0..2 {
                        let ph = self.phase + ch as f32 * stereo * 0.5;
                        let f = (freq * 2f32.powf(depth * 3.0 * (2.0 * PI * ph).sin())).clamp(20.0, sr * 0.45);
                        let t = (PI * f / sr).tan();
                        let a = (t - 1.0) / (t + 1.0);
                        let x = if ch == 0 { l[i] } else { r[i] };
                        let base = ch * 16;
                        let mut s = x + self.st[base + 15] * fb;
                        for k in 0..6 {
                            let y = a * s + self.st[base + k];
                            self.st[base + k] = s - a * y;
                            s = y;
                        }
                        self.st[base + 15] = tanh_f(s);
                        let o = x + (0.5 * (x + s) - x) * mix;
                        if ch == 0 { l[i] = o } else { r[i] = o }
                    }
                }
            }
            FxKind::Chorus => {
                let (mix, rate, d1, d2, depth, fb, lpf) = (g(0), g(1), g(2), g(3), g(4), g(5), g(6));
                let c = 1.0 - (-2.0 * PI * lpf / sr).exp();
                for i in 0..n {
                    self.phase = (self.phase + rate / sr).fract();
                    for ch in 0..2 {
                        let ph = self.phase + ch as f32 * 0.25;
                        let m1 = 0.5 + 0.5 * (2.0 * PI * ph).sin();
                        let m2 = 0.5 + 0.5 * (2.0 * PI * (ph + 0.5)).sin();
                        let x = if ch == 0 { l[i] } else { r[i] };
                        let y1 = self.lines[ch].read((d1 + 0.5 + depth * m1) * 0.001 * sr);
                        let y2 = self.lines[ch].read((d2 + 0.5 + depth * m2) * 0.001 * sr);
                        let wet = (y1 + y2) * 0.5;
                        self.st[ch] += c * (wet - self.st[ch]);
                        self.lines[ch].push(x + self.st[ch] * fb);
                        let o = x + (self.st[ch] - x) * mix;
                        if ch == 0 { l[i] = o } else { r[i] = o }
                    }
                }
            }
            FxKind::Delay => {
                let (mix, fb, tl, tr, mode, freq, q, sync) = (g(0), g(1), g(2), g(3), g(4).round() as usize, g(5), g(6), g(7) > 0.5);
                let time = |v: f32| -> f32 {
                    if sync {
                        // pick from 1/64 .. 1 bar
                        let divs = &SYNC_DIVS[3..];
                        let idx = ((1.0 - v) * (divs.len() - 1) as f32).round() as usize;
                        divs[idx.min(divs.len() - 1)].1 * 60.0 / bpm.max(20.0)
                    } else {
                        0.001 + v * v * 1.999
                    }
                };
                let (dl, dr) = ((time(tl) * sr).max(1.0), (time(tr) * sr).max(1.0));
                let gf = (PI * freq.min(sr * 0.45) / sr).tan();
                let k = 2.0 - q * 1.8;
                for i in 0..n {
                    let (xl, xr) = (l[i], r[i]);
                    let yl = self.lines[0].read(dl);
                    let yr = self.lines[1].read(dr);
                    let mut s0 = [self.st[0], self.st[1]];
                    let mut s1 = [self.st[2], self.st[3]];
                    let (bl, lpl) = svf_band(yl, gf, k, &mut s0);
                    let (br, lpr) = svf_band(yr, gf, k, &mut s1);
                    self.st[0] = s0[0]; self.st[1] = s0[1]; self.st[2] = s1[0]; self.st[3] = s1[1];
                    let fl = (bl * k + lpl * 0.3) * fb;
                    let fr = (br * k + lpr * 0.3) * fb;
                    match mode {
                        1 => {
                            self.lines[0].push((xl + xr) * 0.5 + fr);
                            self.lines[1].push(fl);
                        }
                        2 => {
                            self.lines[0].push(xl + fl);
                            self.lines[1].push(yl + fr);
                        }
                        _ => {
                            self.lines[0].push(xl + fl);
                            self.lines[1].push(xr + fr);
                        }
                    }
                    l[i] = xl + yl * mix;
                    r[i] = xr + yr * mix;
                    l[i] = xl * (1.0 - mix * 0.5) + yl * mix;
                    r[i] = xr * (1.0 - mix * 0.5) + yr * mix;
                }
            }
            FxKind::Compressor => {
                let (mix, thr, ratio, att, rel, gain, multi) = (g(0), g(1), g(2), g(3), g(4), db(g(5)), g(6) > 0.5);
                let ca = (-1.0 / (att.max(0.05) * 0.001 * sr)).exp();
                let cr = (-1.0 / (rel.max(1.0) * 0.001 * sr)).exp();
                let comp = |env: &mut f32, x: f32| -> f32 {
                    let a = x.abs();
                    *env = if a > *env { ca * *env + (1.0 - ca) * a } else { cr * *env + (1.0 - cr) * a };
                    let lvl = 20.0 * env.max(1e-6).log10();
                    if lvl > thr { db((thr - lvl) * (1.0 - 1.0 / ratio)) } else { 1.0 }
                };
                let c1 = 1.0 - (-2.0 * PI * 120.0 / sr).exp();
                let c2 = 1.0 - (-2.0 * PI * 2500.0 / sr).exp();
                for i in 0..n {
                    let (xl, xr) = (l[i], r[i]);
                    let (ol, or) = if multi {
                        let m = (xl + xr) * 0.5;
                        self.st[0] += c1 * (m - self.st[0]);
                        self.st[1] += c2 * (m - self.st[1]);
                        let low = self.st[0];
                        let high = m - self.st[1];
                        let gl = comp(&mut self.envs[0], low);
                        let gm = comp(&mut self.envs[1], m - low - high);
                        let gh = comp(&mut self.envs[2], high);
                        let side = (xl - xr) * 0.5;
                        let mo = low * gl + (m - low - high) * gm + high * gh;
                        let gs = (gl + gm + gh) / 3.0;
                        ((mo + side * gs) * gain, (mo - side * gs) * gain)
                    } else {
                        let mut e = self.env;
                        let gr = comp(&mut e, xl.abs().max(xr.abs()));
                        self.env = e;
                        (xl * gr * gain, xr * gr * gain)
                    };
                    l[i] = xl + (ol - xl) * mix;
                    r[i] = xr + (or - xr) * mix;
                }
            }
            FxKind::Reverb => self.reverb(p, l, r),
            FxKind::Eq => {
                let t1 = [0usize, 1, 3][g(3).round().clamp(0.0, 2.0) as usize];
                let t2 = [2usize, 1, 4][g(7).round().clamp(0.0, 2.0) as usize];
                let q1 = 0.3 + g(2) * 6.0;
                let q2 = 0.3 + g(6) * 6.0;
                self.bq[0].set(t1, g(0), q1, g(1), sr);
                self.bq[1].set(t2, g(4), q2, g(5), sr);
                for i in 0..n {
                    let t = self.bq[0].run(0, l[i]);
                    l[i] = self.bq[1].run(0, t);
                    let t = self.bq[0].run(1, r[i]);
                    r[i] = self.bq[1].run(1, t);
                }
            }
            FxKind::Filter => {
                let (mix, kind, cut, reso, drive, var, stereo) = (g(0), g(1).round() as usize, g(2), g(3), g(4), g(5), g(6));
                self.filt[0].set(kind, cut * 2f32.powf(-stereo), reso, var, drive);
                self.filt[1].set(kind, cut * 2f32.powf(stereo), reso, var, drive);
                for i in 0..n {
                    let yl = self.filt[0].process(l[i]);
                    let yr = self.filt[1].process(r[i]);
                    l[i] += (yl - l[i]) * mix;
                    r[i] += (yr - r[i]) * mix;
                }
            }
            FxKind::Bode => {
                let (mix, shift, fb, stereo) = (g(0), g(1), g(2), g(3));
                let hz = shift.signum() * shift.abs().powi(3) * 2000.0;
                for i in 0..n {
                    self.phase = (self.phase + hz / sr).rem_euclid(1.0);
                    for ch in 0..2 {
                        let x = if ch == 0 { l[i] } else { r[i] };
                        let base = ch * 40;
                        let inp = x + self.st[base + 38] * fb;
                        // two allpass chains about 90 degrees apart:
                        // y[n] = c^2 (x[n] + y[n-2]) - x[n-2]; state per section: x1 x2 y1 y2
                        let mut a = inp;
                        for (k, c) in HILBERT_A.iter().enumerate() {
                            let s = base + k * 4;
                            let y = c * c * (a + self.st[s + 3]) - self.st[s + 1];
                            self.st[s + 1] = self.st[s];
                            self.st[s] = a;
                            self.st[s + 3] = self.st[s + 2];
                            self.st[s + 2] = y;
                            a = y;
                        }
                        let mut b = self.st[base + 37];
                        self.st[base + 37] = inp;
                        for (k, c) in HILBERT_B.iter().enumerate() {
                            let s = base + 16 + k * 4;
                            let y = c * c * (b + self.st[s + 3]) - self.st[s + 1];
                            self.st[s + 1] = self.st[s];
                            self.st[s] = b;
                            self.st[s + 3] = self.st[s + 2];
                            self.st[s + 2] = y;
                            b = y;
                        }
                        let ph = 2.0 * PI * (self.phase + ch as f32 * stereo * 0.25);
                        let y = a * ph.cos() - b * ph.sin();
                        self.st[base + 38] = y;
                        let o = x + (y - x) * mix;
                        if ch == 0 { l[i] = o } else { r[i] = o }
                    }
                }
            }
            FxKind::Utility => {
                let (gain, pan, width, mono_hz) = (db(g(0)), g(1), g(2), g(3));
                let c = 1.0 - (-2.0 * PI * mono_hz.max(1.0) / sr).exp();
                let (pl, pr) = (((1.0 - pan) * 0.5).sqrt() * 1.4142, ((1.0 + pan) * 0.5).sqrt() * 1.4142);
                for i in 0..n {
                    let m = (l[i] + r[i]) * 0.5;
                    let mut s = (l[i] - r[i]) * 0.5 * width;
                    if mono_hz > 1.0 {
                        self.st[0] += c * (s - self.st[0]);
                        s -= self.st[0];
                    }
                    l[i] = (m + s) * gain * pl.min(1.0);
                    r[i] = (m - s) * gain * pr.min(1.0);
                }
            }
        }
    }

    fn reverb(&mut self, p: &[f32], l: &mut [f32], r: &mut [f32]) {
        let sr = self.sr;
        let g = |i: usize| p.get(i).copied().unwrap_or(0.0);
        let (mix, ty, size, decay, pre, damp, lowcut, width) = (g(0), g(1).round() as usize, g(2), g(3), g(4), g(5), g(6), g(7));
        // per-type character: (size scale, damping scale, modulation, diffusion)
        let (sscale, dscale, modd, diff) = match ty {
            0 => (0.55, 1.4, 0.0, 0.75),  // plate: dense, bright
            1 => (1.0, 1.0, 0.3, 0.65),   // hall
            2 => (0.8, 0.5, 0.6, 0.6),    // vintage: darker, wobbly
            3 => (1.8, 0.8, 1.0, 0.7),    // abyss: huge
            _ => (1.4, 1.2, 0.8, 0.5),    // space
        };
        let scale = (0.25 + size * 1.1) * sscale * sr / 44100.0;
        let damp_c = 1.0 - (-2.0 * PI * (damp * dscale).min(sr * 0.45) / sr).exp();
        let lc = 1.0 - (-2.0 * PI * lowcut / sr).exp();
        let pre_s = (pre * 0.001 * sr).max(1.0);
        let n = l.len();
        for i in 0..n {
            let x = (l[i] + r[i]) * 0.5;
            self.lines[16].push(x);
            let mut inp = self.lines[16].read(pre_s);
            self.st[8] += lc * (inp - self.st[8]);
            inp -= self.st[8];
            // input diffusion
            for k in 0..4 {
                let d = AP_LENS[k] * scale.min(1.5);
                let line = &mut self.lines[8 + k];
                let delayed = line.read(d);
                let v = inp + diff * delayed;
                line.push(v);
                inp = delayed - diff * v;
            }
            self.phase = (self.phase + 0.3 / sr).fract();
            let mut outs = [0.0f32; 8];
            for k in 0..8 {
                let wob = (2.0 * PI * (self.phase + k as f32 * 0.125)).sin() * modd * 12.0;
                let d = REV_LENS[k] * scale + wob;
                outs[k] = self.lines[k].read(d);
            }
            // householder mix
            let sum: f32 = outs.iter().sum::<f32>() * 0.25;
            for k in 0..8 {
                let len_s = REV_LENS[k] * scale / sr;
                let fbg = 10f32.powf(-3.0 * len_s / decay.max(0.1));
                let mut v = (outs[k] - sum) * fbg;
                self.st[k] += damp_c * (v - self.st[k]);
                v = self.st[k];
                let ins = if k % 2 == 0 { inp } else { -inp };
                self.lines[k].push(v + ins * 0.35);
            }
            let wl = outs[0] + outs[2] + outs[4] + outs[6];
            let wr = outs[1] + outs[3] + outs[5] + outs[7];
            let m = (wl + wr) * 0.5;
            let s = (wl - wr) * 0.5 * width;
            let (wl, wr) = ((m + s) * 0.5, (m - s) * 0.5);
            l[i] = l[i] * (1.0 - mix) + wl * mix + l[i] * mix * 0.0;
            r[i] = r[i] * (1.0 - mix) + wr * mix;
            let _ = &mut self.lines[17];
        }
    }
}
