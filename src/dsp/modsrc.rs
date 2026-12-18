//! Envelopes (attack-hold-decay-sustain-release with curves) and LFOs.
use crate::patch::{LfoMode, LfoParams, LfoPoint, LfoShape};

/// Curve shaping: c in -1..1, 0 = straight line.
#[inline]
pub fn shape(t: f32, c: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    if c.abs() < 1e-3 {
        t
    } else {
        t.powf(2f32.powf(c * 2.5))
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Stage {
    Idle,
    Attack,
    Hold,
    Decay,
    Sustain,
    Release,
}

#[derive(Clone, Copy, Debug)]
pub struct EnvTimes {
    pub a: f32,
    pub h: f32,
    pub d: f32,
    pub s: f32,
    pub r: f32,
    pub ca: f32,
    pub cd: f32,
    pub cr: f32,
}

#[derive(Clone, Debug)]
pub struct Env {
    pub stage: Stage,
    t: f32,
    pub level: f32,
    from: f32,
}

impl Default for Env {
    fn default() -> Self { Env { stage: Stage::Idle, t: 0.0, level: 0.0, from: 0.0 } }
}

impl Env {
    pub fn gate_on(&mut self, retrigger: bool) {
        if retrigger || self.stage == Stage::Idle || self.stage == Stage::Release {
            self.from = self.level;
            self.stage = Stage::Attack;
            self.t = 0.0;
        }
    }
    pub fn gate_off(&mut self) {
        if self.stage != Stage::Idle && self.stage != Stage::Release {
            self.from = self.level;
            self.stage = Stage::Release;
            self.t = 0.0;
        }
    }
    pub fn active(&self) -> bool { self.stage != Stage::Idle }

    /// Advance by `n` samples and return the level.
    #[inline]
    pub fn step(&mut self, p: &EnvTimes, n: f32, sr: f32) -> f32 {
        let rate = |secs: f32| if secs <= 1e-5 { 2.0 } else { n / (secs * sr) };
        loop {
            match self.stage {
                Stage::Idle => {
                    self.level = 0.0;
                    return 0.0;
                }
                Stage::Attack => {
                    self.t += rate(p.a);
                    if self.t >= 1.0 {
                        self.level = 1.0;
                        self.stage = Stage::Hold;
                        self.t = 0.0;
                        if p.h > 1e-5 { return 1.0; }
                        continue;
                    }
                    self.level = self.from + (1.0 - self.from) * shape(self.t, p.ca);
                    return self.level;
                }
                Stage::Hold => {
                    self.t += rate(p.h);
                    if self.t >= 1.0 {
                        self.stage = Stage::Decay;
                        self.t = 0.0;
                    }
                    self.level = 1.0;
                    return 1.0;
                }
                Stage::Decay => {
                    self.t += rate(p.d);
                    if self.t >= 1.0 {
                        self.stage = Stage::Sustain;
                        self.level = p.s;
                        return p.s;
                    }
                    self.level = p.s + (1.0 - p.s) * (1.0 - shape(self.t, p.cd));
                    return self.level;
                }
                Stage::Sustain => {
                    self.level = p.s;
                    return p.s;
                }
                Stage::Release => {
                    self.t += rate(p.r);
                    if self.t >= 1.0 {
                        self.stage = Stage::Idle;
                        self.level = 0.0;
                        return 0.0;
                    }
                    self.level = self.from * (1.0 - shape(self.t, p.cr));
                    return self.level;
                }
            }
        }
    }
}

// ------------------------------------------------------------------ LFO

/// Value of the drawn LFO curve at x (0..1).
pub fn eval_points(points: &[LfoPoint], x: f32) -> f32 {
    if points.is_empty() {
        return 0.0;
    }
    let x = x.clamp(0.0, 1.0);
    let mut prev = points[0];
    if x <= prev.x {
        return prev.y;
    }
    for p in &points[1..] {
        if x <= p.x {
            let w = (p.x - prev.x).max(1e-6);
            let t = (x - prev.x) / w;
            let rising = p.y >= prev.y;
            // curve bends the segment; flip so positive always bows the same way visually
            let c = if rising { p.curve } else { -p.curve };
            return prev.y + (p.y - prev.y) * shape(t, c);
        }
        prev = *p;
    }
    prev.y
}

#[inline]
fn hash(n: u32) -> f32 {
    let mut x = n.wrapping_mul(0x9E3779B1) ^ 0x85EBCA6B;
    x ^= x >> 15;
    x = x.wrapping_mul(0x2C1B3C6D);
    x ^= x >> 12;
    (x & 0xFFFFFF) as f32 / 16777215.0
}

#[derive(Clone, Debug, Default)]
pub struct Lfo {
    pub phase: f32,
    cycle: u32,
    seed: u32,
    time: f32,
    pub out: f32,
    smoothed: f32,
    done: bool,
}

impl Lfo {
    pub fn new(seed: u32) -> Self { Lfo { seed, ..Default::default() } }
    pub fn retrigger(&mut self, p: &LfoParams) {
        self.phase = p.phase;
        self.time = 0.0;
        self.done = false;
        self.cycle = self.cycle.wrapping_add(1);
    }
    pub fn shape_value(p: &LfoParams, phase: f32, cycle: u32, seed: u32) -> f32 {
        use std::f32::consts::PI;
        match p.shape {
            LfoShape::Custom => eval_points(&p.points, phase),
            LfoShape::Sine => 0.5 - 0.5 * (2.0 * PI * phase).cos(),
            LfoShape::Triangle => 1.0 - (2.0 * phase - 1.0).abs(),
            LfoShape::SawUp => phase,
            LfoShape::SawDown => 1.0 - phase,
            LfoShape::Square => if phase < 0.5 { 1.0 } else { 0.0 },
            LfoShape::SampleHold => hash(cycle.wrapping_mul(7919) ^ seed),
            LfoShape::SmoothRandom => {
                let a = hash(cycle.wrapping_mul(7919) ^ seed);
                let b = hash(cycle.wrapping_add(1).wrapping_mul(7919) ^ seed);
                let t = 0.5 - 0.5 * (PI * phase).cos();
                a + (b - a) * t
            }
        }
    }
    /// Advance by dt seconds at `hz` and return 0..1.
    pub fn step(&mut self, p: &LfoParams, hz: f32, dt: f32) -> f32 {
        self.time += dt;
        let delayed = self.time < p.delay;
        if !delayed && !self.done {
            self.phase += hz * dt;
            if self.phase >= 1.0 {
                if p.mode == LfoMode::Env {
                    self.phase = 1.0;
                    self.done = true;
                } else {
                    let w = self.phase.floor();
                    self.phase -= w;
                    self.cycle = self.cycle.wrapping_add(1);
                }
            }
        }
        let mut v = if delayed { Self::shape_value(p, p.phase, self.cycle, self.seed) * 0.0 } else { Self::shape_value(p, self.phase.min(0.99999), self.cycle, self.seed) };
        if p.rise > 0.0 && p.mode != LfoMode::Free {
            let r = ((self.time - p.delay) / p.rise).clamp(0.0, 1.0);
            v *= r;
        }
        if p.smooth > 0.0 {
            let tc = p.smooth * p.smooth * 0.25;
            let a = (dt / (tc + dt)).clamp(0.0, 1.0);
            self.smoothed += (v - self.smoothed) * a;
            v = self.smoothed;
        } else {
            self.smoothed = v;
        }
        self.out = v;
        v
    }
}
