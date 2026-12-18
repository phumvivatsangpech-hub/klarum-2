//! Auto-Tune: live pitch correction to a key (BlobTune's method made to run block by block).
//!
//! * Pitch: YIN on the signal at half the sample rate, every 128 of those samples
//!   (threshold 0.15, 80..1000 Hz), as in BlobTune's `analysis::track`.
//! * Target: the nearest note of the key; `amount` scales the correction, `humanize` lets
//!   vibrato through (the correction follows a smoothed pitch), `speed` glides into the note.
//! * Shifting: pitch-synchronous overlap-add (two-period Hann grains, like BlobTune's
//!   `render.rs`), with an optional formant shift by resampling the grains.
//!   Unvoiced sound passes unchanged. The output is delayed by `latency()` samples.
use super::mixfx::ScaleMask;
use std::collections::VecDeque;

const RING: usize = 1 << 14;
const RM: usize = RING - 1;
const DRING: usize = 1 << 12;
const DM: usize = DRING - 1;
const HOP: usize = 128;
const F_MIN: f32 = 80.0;
const F_MAX: f32 = 1000.0;
const UNVOICED_STEP: f64 = 128.0;

pub struct AutoTune {
    sr: f32,
    lat: usize,
    inb: Vec<f32>,
    dryl: Vec<f32>,
    dryr: Vec<f32>,
    outb: Vec<f32>,
    /// Input samples written so far.
    wpos: i64,
    // pitch detection at sr/2
    dec: Vec<f32>,
    dpos: usize,
    half: Option<f32>,
    hop: usize,
    win: usize,
    tmin: usize,
    tmax: usize,
    diff: Vec<f32>,
    /// Detections: (input time at the window's middle, period in samples (0 = unvoiced), shift in cents).
    track: VecDeque<(i64, f32, f32)>,
    smooth_c: f32,
    shift: f32,
    voiced: bool,
    // overlap-add
    ana: f64,
    syn: f64,
}

impl AutoTune {
    pub fn new(sr: f32) -> AutoTune {
        let srd = sr * 0.5;
        let tmax = (srd / F_MIN).ceil() as usize;
        let tmin = (srd / F_MAX).floor().max(2.0) as usize;
        let t0max = sr / F_MIN;
        AutoTune {
            sr,
            lat: (2.0 * t0max) as usize + 64,
            inb: vec![0.0; RING],
            dryl: vec![0.0; RING],
            dryr: vec![0.0; RING],
            outb: vec![0.0; RING],
            wpos: 0,
            dec: vec![0.0; DRING],
            dpos: 0,
            half: None,
            hop: 0,
            win: tmax,
            tmin,
            tmax,
            diff: vec![0.0; tmax + 2],
            track: VecDeque::with_capacity(64),
            smooth_c: 0.0,
            shift: 0.0,
            voiced: false,
            ana: 0.0,
            syn: 0.0,
        }
    }

    pub fn latency(&self) -> usize {
        self.lat
    }

    #[allow(clippy::too_many_arguments)]
    pub fn process(&mut self, l: &mut [f32], r: &mut [f32], mask: ScaleMask, speed_ms: f32, amount: f32, humanize: f32, formant: f32, mix: f32) {
        let mask = if mask & 0xfff == 0 { 0xfff } else { mask };
        let fmt = 2f32.powf(formant / 12.0) as f64;
        let hop_secs = (HOP * 2) as f32 / self.sr;
        let glide = if speed_ms <= 0.5 { 1.0 } else { 1.0 - (-hop_secs / (speed_ms * 0.001)).exp() };
        let human = if humanize <= 0.001 { 1.0 } else { 1.0 - (-hop_secs / (humanize * 0.25)).exp() };
        for i in 0..l.len() {
            let x = (l[i] + r[i]) * 0.5;
            let w = self.wpos as usize & RM;
            self.inb[w] = x;
            self.dryl[w] = l[i];
            self.dryr[w] = r[i];
            self.wpos += 1;
            // half-rate copy for the detector
            match self.half.take() {
                None => self.half = Some(x),
                Some(a) => {
                    self.dec[self.dpos & DM] = (a + x) * 0.5;
                    self.dpos += 1;
                    self.hop += 1;
                    if self.hop >= HOP {
                        self.hop = 0;
                        self.detect(mask, amount, glide, human);
                    }
                }
            }
            // output for the time `lat` samples back
            let t = self.wpos - 1 - self.lat as i64;
            if t < 0 {
                l[i] = 0.0;
                r[i] = 0.0;
                continue;
            }
            loop {
                let (period, ratio) = self.at(self.syn as i64);
                let p = if period > 0.0 { period as f64 } else { UNVOICED_STEP };
                if self.syn - p >= (t + 2) as f64 {
                    break;
                }
                self.grain(p, ratio as f64, if period > 0.0 { fmt } else { 1.0 }, t);
            }
            let k = t as usize & RM;
            let wet = self.outb[k];
            self.outb[k] = 0.0;
            l[i] = self.dryl[k] * (1.0 - mix) + wet * mix;
            r[i] = self.dryr[k] * (1.0 - mix) + wet * mix;
        }
    }

    /// Period and pitch ratio in force at input time `t`.
    fn at(&mut self, t: i64) -> (f32, f32) {
        while self.track.len() > 1 && self.track[1].0 <= t {
            self.track.pop_front();
        }
        match self.track.front() {
            Some(&(_, p, c)) if p > 0.0 => (p, 2f32.powf(c / 1200.0)),
            _ => (0.0, 1.0),
        }
    }

    /// Add one grain around synthesis mark `syn` and move both marks on.
    fn grain(&mut self, p: f64, ratio: f64, fmt: f64, t_now: i64) {
        if ratio == 1.0 && fmt == 1.0 && (self.ana - self.syn).abs() > 0.5 {
            // back in step with the input (no shift wanted)
            self.ana = self.syn;
        }
        // analysis mark nearest the synthesis mark, keeping steps of one period
        while self.ana + p * 0.5 < self.syn {
            self.ana += p;
        }
        while self.ana - p * 0.5 > self.syn {
            self.ana -= p;
        }
        let g = (1.0 / ratio) as f32;
        let half = p.round() as i64;
        let centre = self.syn.round() as i64;
        let lo = self.wpos - RING as i64 + 1;
        let hi = self.wpos - 1;
        for u in -half..=half {
            let to = centre + u;
            if to <= t_now {
                continue;
            }
            let ph = (u + half) as f32 / (2 * half) as f32;
            let win = 0.5 - 0.5 * (std::f32::consts::TAU * ph).cos();
            let q = (self.ana + u as f64 * fmt).clamp(lo as f64, hi as f64);
            let qi = q.floor() as i64;
            let f = (q - qi as f64) as f32;
            let a = self.inb[qi as usize & RM];
            let b = self.inb[(qi + 1).min(hi) as usize & RM];
            self.outb[to as usize & RM] += (a + (b - a) * f) * win * g;
        }
        self.syn += p / ratio;
    }

    fn detect(&mut self, mask: ScaleMask, amount: f32, glide: f32, human: f32) {
        let n = self.win;
        let span = n + self.tmax;
        if self.dpos < span {
            return;
        }
        let start = self.dpos - span;
        let x = |j: usize| self.dec[(start + j) & DM];
        let centre = self.wpos - (span as i64);
        let mut energy = 0.0f32;
        for j in 0..n {
            energy += x(j) * x(j);
        }
        let rms = (energy / n as f32).sqrt();
        let mut period = 0.0f32;
        if rms > 0.003 {
            // YIN: difference function and its cumulative-mean normalised form
            self.diff[0] = 1.0;
            let mut run = 0.0f32;
            let mut found = None;
            for tau in 1..=self.tmax {
                let mut d = 0.0f32;
                for j in 0..n {
                    let e = x(j) - x(j + tau);
                    d += e * e;
                }
                run += d;
                self.diff[tau] = if run > 0.0 { d * tau as f32 / run } else { 1.0 };
            }
            let mut tau = self.tmin;
            while tau < self.tmax {
                if self.diff[tau] < 0.15 {
                    while tau + 1 < self.tmax && self.diff[tau + 1] < self.diff[tau] {
                        tau += 1;
                    }
                    found = Some(tau);
                    break;
                }
                tau += 1;
            }
            if let Some(tau) = found {
                let (a, b, c) = (self.diff[tau - 1], self.diff[tau], self.diff[(tau + 1).min(self.tmax)]);
                let den = a - 2.0 * b + c;
                let off = if den.abs() > 1e-9 { (0.5 * (a - c) / den).clamp(-0.5, 0.5) } else { 0.0 };
                let tf = tau as f32 + off;
                // back to full-rate samples
                period = tf * 2.0;
            }
        }
        let shift = if period > 0.0 {
            let f0 = self.sr / period;
            let c = 1200.0 * (f0 / 440.0).log2() + 6900.0;
            if !self.voiced {
                self.smooth_c = c;
            } else {
                self.smooth_c += (c - self.smooth_c) * human;
            }
            self.voiced = true;
            let target = nearest(self.smooth_c, mask);
            let want = (target - self.smooth_c) * amount;
            self.shift += (want - self.shift) * glide;
            self.shift
        } else {
            self.voiced = false;
            0.0
        };
        if self.track.len() >= 60 {
            self.track.pop_front();
        }
        self.track.push_back((centre, period, shift));
    }
}

/// Nearest pitch (cents, C4 = 6000) whose pitch class is in `mask`.
fn nearest(c: f32, mask: ScaleMask) -> f32 {
    let base = (c / 100.0).round() as i32;
    let mut best = base as f32 * 100.0;
    let mut dist = f32::MAX;
    for k in base - 6..=base + 6 {
        if mask & (1 << k.rem_euclid(12)) != 0 {
            let d = (k as f32 * 100.0 - c).abs();
            if d < dist {
                dist = d;
                best = k as f32 * 100.0;
            }
        }
    }
    best
}
