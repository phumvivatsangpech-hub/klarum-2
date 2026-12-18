//! One channel of the synth filter. Every type in FILTER_TYPES is handled here.
use std::f32::consts::PI;

#[inline]
fn tanh_fast(x: f32) -> f32 {
    // Pade approximation, accurate enough for saturation, clamped
    let x = x.clamp(-3.0, 3.0);
    let x2 = x * x;
    x * (27.0 + x2) / (27.0 + 9.0 * x2)
}

#[inline]
fn svf(x: f32, g: f32, k: f32, st: &mut [f32]) -> (f32, f32, f32) {
    let (s1, s2) = st.split_at_mut(1);
    let (s1, s2) = (&mut s1[0], &mut s2[0]);
    let a1 = 1.0 / (1.0 + g * (g + k));
    let a2 = g * a1;
    let a3 = g * a2;
    let v3 = x - *s2;
    let v1 = a1 * *s1 + a2 * v3;
    let v2 = *s2 + a2 * *s1 + a3 * v3;
    *s1 = 2.0 * v1 - *s1;
    *s2 = 2.0 * v2 - *s2;
    (v2, v1, x - k * v1 - v2) // low, band, high
}

#[inline]
fn onepole(x: f32, a: f32, s: &mut f32) -> f32 {
    let v = (x - *s) * a;
    let lp = v + *s;
    *s = lp + v;
    lp
}

pub struct Filter {
    sr: f32,
    kind: usize,
    g: f32,
    k: f32,
    a1p: f32,
    var: f32,
    reso: f32,
    drive_gain: f32,
    fc: f32,
    s: [f32; 8],
    lad: [f32; 4],
    buf: Vec<f32>,
    w: usize,
    delay: f32,
    fb: f32,
    damp_s: f32,
    ap: [f32; 8],
    ap_coef: [f32; 8],
    ap_last: f32,
    phase: f32,
    sh_val: f32,
    sh_cnt: f32,
    fs: [f32; 6],
    fg: [f32; 3],
    fgain: [f32; 3],
}

const VOWELS: [[f32; 3]; 5] = [
    [800.0, 1150.0, 2900.0],
    [400.0, 1600.0, 2700.0],
    [350.0, 2300.0, 3000.0],
    [450.0, 800.0, 2830.0],
    [325.0, 700.0, 2530.0],
];

impl Filter {
    pub fn new(sr: f32) -> Filter {
        let n = ((sr / 10.0) as usize).next_power_of_two();
        Filter {
            sr,
            kind: 5,
            g: 0.1,
            k: 1.4,
            a1p: 0.1,
            var: 0.0,
            reso: 0.0,
            drive_gain: 1.0,
            fc: 1000.0,
            s: [0.0; 8],
            lad: [0.0; 4],
            buf: vec![0.0; n],
            w: 0,
            delay: 100.0,
            fb: 0.0,
            damp_s: 0.0,
            ap: [0.0; 8],
            ap_coef: [0.0; 8],
            ap_last: 0.0,
            phase: 0.0,
            sh_val: 0.0,
            sh_cnt: 0.0,
            fs: [0.0; 6],
            fg: [0.1; 3],
            fgain: [1.0; 3],
        }
    }

    pub fn reset(&mut self) {
        self.s = [0.0; 8];
        self.lad = [0.0; 4];
        self.ap = [0.0; 8];
        self.fs = [0.0; 6];
        self.damp_s = 0.0;
        self.ap_last = 0.0;
        self.sh_val = 0.0;
        for b in self.buf.iter_mut() {
            *b = 0.0;
        }
    }

    /// Set coefficients (call once per control block).
    pub fn set(&mut self, kind: usize, cutoff: f32, reso: f32, var: f32, drive: f32) {
        if kind != self.kind {
            self.kind = kind;
            self.reset();
        }
        let fc = cutoff.clamp(8.0, self.sr * 0.49);
        self.fc = fc;
        self.reso = reso.clamp(0.0, 1.0);
        self.var = var.clamp(0.0, 1.0);
        self.g = (PI * fc / self.sr).tan();
        self.k = 2.0 - 1.97 * self.reso;
        self.a1p = self.g / (1.0 + self.g);
        self.drive_gain = 1.0 + drive.clamp(0.0, 1.0) * 9.0;
        match kind {
            28..=33 => {
                self.delay = (self.sr / fc).clamp(1.0, (self.buf.len() - 2) as f32);
                self.fb = self.reso * if kind >= 32 { 0.9 } else { 0.97 };
            }
            34..=36 => {
                let n = [2, 4, 8][kind - 34];
                for i in 0..n {
                    let spread = (i as f32 - (n as f32 - 1.0) * 0.5) * self.var * 0.6;
                    let f = (fc * 2f32.powf(spread)).clamp(10.0, self.sr * 0.45);
                    let t = (PI * f / self.sr).tan();
                    self.ap_coef[i] = (t - 1.0) / (t + 1.0);
                }
            }
            39 => {
                let v = self.var * 4.0;
                let i = (v as usize).min(3);
                let t = v - i as f32;
                let shift = fc / 1000.0;
                for j in 0..3 {
                    let f = (VOWELS[i][j] + (VOWELS[i + 1][j] - VOWELS[i][j]) * t) * shift;
                    self.fg[j] = (PI * f.clamp(20.0, self.sr * 0.45) / self.sr).tan();
                }
                self.fgain = [1.0, 0.6, 0.35];
            }
            41..=44 => {
                self.g = (1.0 - (-2.0 * PI * fc / self.sr).exp()).min(0.96);
            }
            0..=3 => {
                self.g = (1.0 - (-2.0 * PI * fc / self.sr).exp()).min(0.96);
            }
            _ => {}
        }
    }

    #[inline]
    fn ladder(&mut self, x: f32, fbk: f32, asym: f32) -> [f32; 4] {
        let g = self.g;
        let fb = self.reso * fbk;
        let inp = tanh_fast(x * self.drive_gain - fb * self.lad[3]) + asym * 0.1 * self.lad[3] * self.lad[3];
        self.lad[0] += g * (inp - tanh_fast(self.lad[0]));
        self.lad[1] += g * (tanh_fast(self.lad[0]) - tanh_fast(self.lad[1]));
        self.lad[2] += g * (tanh_fast(self.lad[1]) - tanh_fast(self.lad[2]));
        self.lad[3] += g * (tanh_fast(self.lad[2]) - tanh_fast(self.lad[3]));
        let comp = 1.0 + fb * 0.35;
        [self.lad[0] * comp, self.lad[1] * comp, self.lad[2] * comp, self.lad[3] * comp]
    }

    #[inline]
    fn read_delay(&self, d: f32) -> f32 {
        let n = self.buf.len();
        let rp = self.w as f32 + n as f32 - d;
        let i = rp as usize;
        let f = rp - i as f32;
        let a = self.buf[i % n];
        let b = self.buf[(i + 1) % n];
        a + (b - a) * f
    }

    #[inline]
    pub fn process(&mut self, x: f32) -> f32 {
        let kind = self.kind;
        let xd = if self.drive_gain > 1.001 && !(0..=3).contains(&kind) && !(41..=44).contains(&kind) {
            tanh_fast(x * self.drive_gain) / (1.0 + (self.drive_gain - 1.0) * 0.08)
        } else {
            x
        };
        let (g, k, v) = (self.g, self.k, self.var);
        let y = match kind {
            0..=3 => {
                let o = self.ladder(x, 4.2, 0.0);
                o[kind]
            }
            4 => onepole(xd, self.a1p, &mut self.s[0]),
            5 => svf(xd, g, k, &mut self.s[0..2]).0,
            6 => {
                let l = svf(xd, g, k, &mut self.s[0..2]).0;
                onepole(l, self.a1p, &mut self.s[2])
            }
            7 => {
                let k2 = 2.0 - 1.6 * self.reso;
                let l = svf(xd, g, 1.414, &mut self.s[0..2]).0;
                svf(l, g, k2, &mut self.s[2..4]).0
            }
            8 => xd - onepole(xd, self.a1p, &mut self.s[0]),
            9 => svf(xd, g, k, &mut self.s[0..2]).2,
            10 => {
                let h = svf(xd, g, k, &mut self.s[0..2]).2;
                h - onepole(h, self.a1p, &mut self.s[2])
            }
            11 => {
                let k2 = 2.0 - 1.6 * self.reso;
                let h = svf(xd, g, 1.414, &mut self.s[0..2]).2;
                svf(h, g, k2, &mut self.s[2..4]).2
            }
            12 => svf(xd, g, k, &mut self.s[0..2]).1 * k.sqrt(),
            13 => {
                let b = svf(xd, g, k, &mut self.s[0..2]).1 * k.sqrt();
                svf(b, g, k, &mut self.s[2..4]).1 * k.sqrt()
            }
            14 | 15 => {
                let boost = self.reso * 5.0;
                let (_, b, _) = svf(xd, g, 0.8, &mut self.s[0..2]);
                let y1 = xd + boost * b * 0.8;
                if kind == 15 {
                    let (_, b2, _) = svf(y1, g, 0.8, &mut self.s[2..4]);
                    y1 + boost * b2 * 0.8
                } else {
                    y1
                }
            }
            16 | 17 => {
                let kn = 2.0 - 1.9 * self.reso;
                let (l, _, h) = svf(xd, g, kn, &mut self.s[0..2]);
                let y1 = l + h;
                if kind == 17 {
                    let (l2, _, h2) = svf(y1, g, kn, &mut self.s[2..4]);
                    l2 + h2
                } else {
                    y1
                }
            }
            18 => {
                let l = onepole(xd, self.a1p, &mut self.s[0]);
                l * (1.0 - v) + (xd - l) * v
            }
            19..=27 => {
                let (l, b, h) = svf(xd, g, k, &mut self.s[0..2]);
                let bn = b * k.sqrt();
                let peak = xd + self.reso * 4.0 * b * 0.8;
                let notch = l + h;
                let (a, c) = match kind {
                    19 => (l, h),
                    20 => (l, bn),
                    21 => (l, peak),
                    22 => (l, notch),
                    23 => (h, bn),
                    24 => (h, peak),
                    25 => (h, notch),
                    26 => (bn, peak),
                    _ => (bn, notch),
                };
                a * (1.0 - v) + c * v
            }
            28..=31 => {
                let d = self.read_delay(self.delay);
                let damp = match kind {
                    30 => 0.6 + v * 0.35,
                    _ => v * 0.9,
                };
                self.damp_s += (1.0 - damp) * (d - self.damp_s);
                let fbsig = if kind == 31 { d - self.damp_s } else { self.damp_s };
                let sign = if kind == 29 { -1.0 } else { 1.0 };
                let wv = xd + sign * self.fb * fbsig;
                let n = self.buf.len();
                self.buf[self.w] = tanh_fast(wv);
                self.w = (self.w + 1) % n;
                wv * (1.0 - self.fb * 0.5)
            }
            32 | 33 => {
                let d = self.read_delay(self.delay);
                let sign = if kind == 33 { -1.0 } else { 1.0 };
                let wv = xd + sign * self.fb * d;
                let n = self.buf.len();
                self.buf[self.w] = tanh_fast(wv);
                self.w = (self.w + 1) % n;
                0.5 * (xd + sign * d)
            }
            34..=36 => {
                let n = [2, 4, 8][kind - 34];
                let mut s = xd + self.ap_last * self.reso * 0.9;
                for i in 0..n {
                    let a = self.ap_coef[i];
                    let y = a * s + self.ap[i];
                    self.ap[i] = s - a * y;
                    s = y;
                }
                self.ap_last = s;
                0.5 * (xd + s)
            }
            37 => {
                self.phase += self.fc / self.sr;
                if self.phase >= 1.0 {
                    self.phase -= 1.0;
                }
                let m = (2.0 * PI * self.phase).sin();
                xd * (m * (1.0 - v) + v)
            }
            38 => {
                self.sh_cnt += self.fc / self.sr * 2.0;
                if self.sh_cnt >= 1.0 {
                    self.sh_cnt -= self.sh_cnt.floor();
                    self.sh_val = xd;
                }
                let a = 1.0 - v * 0.97;
                self.s[0] += a * (self.sh_val - self.s[0]);
                self.s[0]
            }
            39 => {
                let kq = 0.5 - 0.45 * self.reso;
                let mut y = 0.0;
                for j in 0..3 {
                    let (_, b, _) = svf(xd, self.fg[j], kq, &mut self.fs[j * 2..j * 2 + 2]);
                    y += b * self.fgain[j] * kq.sqrt() * 1.5;
                }
                y
            }
            40 => {
                let fbv = tanh_fast(self.s[2] * (1.0 + self.reso * 6.0));
                let (_, b, _) = svf(xd + fbv * 0.5, g, 0.6 - 0.5 * self.reso, &mut self.s[0..2]);
                self.s[2] = b;
                tanh_fast(b * (1.0 + v * 4.0)) * 0.8
            }
            41 => self.ladder(x, 4.2, 0.0)[3],
            42 => {
                let o = self.ladder(x, 3.7, 1.0);
                o[2] * 0.6 + o[3] * 0.4
            }
            43 => {
                let o = self.ladder(x, 5.0, 0.0);
                o[3] - o[1] * v * 0.5
            }
            44 => {
                let o = self.ladder(x, 4.6, 2.0);
                o[3]
            }
            _ => {
                // band reject: wide notch, Var widens it
                let kn = 2.0 + v * 4.0 - 1.5 * self.reso;
                let (l, _, h) = svf(xd, g, kn.max(0.1), &mut self.s[0..2]);
                l + h
            }
        };
        if y.is_finite() {
            y
        } else {
            self.reset();
            0.0
        }
    }
}

/// Magnitude response (dB) at log-spaced points, for drawing the filter curve.
pub fn response(kind: usize, cutoff: f32, reso: f32, var: f32, drive: f32, points: usize) -> Vec<f32> {
    let sr = 44100.0;
    let mut f = Filter::new(sr);
    f.set(kind, cutoff, reso, var, drive.min(0.0));
    let n = 4096;
    let ir: Vec<f32> = (0..n).map(|i| f.process(if i == 0 { 1.0 } else { 0.0 })).collect();
    (0..points)
        .map(|p| {
            let hz = 20.0 * (20000.0f32 / 20.0).powf(p as f32 / (points - 1) as f32);
            let w = 2.0 * PI * hz / sr;
            let (mut re, mut im) = (0.0f32, 0.0f32);
            for (i, x) in ir.iter().enumerate().step_by(1) {
                let a = w * i as f32;
                re += x * a.cos();
                im -= x * a.sin();
            }
            20.0 * (re * re + im * im).sqrt().max(1e-5).log10()
        })
        .collect()
}
