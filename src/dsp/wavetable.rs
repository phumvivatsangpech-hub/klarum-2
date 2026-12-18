//! Wavetables: frames of 2048 samples, band-limited copies ("mip levels")
//! so high notes don't alias, built-in original tables and WAV import.
use realfft::RealFftPlanner;
use std::collections::HashMap;
use std::f32::consts::PI;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

pub const FRAME: usize = 2048;
pub const STRIDE: usize = FRAME + 1;
pub const MIPS: usize = 11;
pub const MAX_FRAMES: usize = 256;

pub struct Wavetable {
    pub name: String,
    pub frames: usize,
    /// mip-major: [mip][frame][STRIDE]
    data: Vec<f32>,
    /// Level-0 frames at 256 points, for drawing.
    pub preview: Vec<Vec<f32>>,
}

impl Wavetable {
    pub fn from_frames(name: &str, mut frames: Vec<Vec<f32>>) -> Wavetable {
        if frames.is_empty() {
            frames.push((0..FRAME).map(|i| (i as f32 / FRAME as f32 * 2.0 * PI).sin()).collect());
        }
        frames.truncate(MAX_FRAMES);
        let nf = frames.len();
        // Normalise the whole table to peak 1 and remove DC per frame.
        let mut peak = 0.0f32;
        for f in frames.iter_mut() {
            f.resize(FRAME, 0.0);
            let dc = f.iter().sum::<f32>() / FRAME as f32;
            for s in f.iter_mut() {
                *s -= dc;
                peak = peak.max(s.abs());
            }
        }
        let g = if peak > 1e-6 { 1.0 / peak } else { 1.0 };
        let mut planner = RealFftPlanner::<f32>::new();
        let fwd = planner.plan_fft_forward(FRAME);
        let inv = planner.plan_fft_inverse(FRAME);
        let mut data = vec![0.0f32; MIPS * nf * STRIDE];
        let mut spec = fwd.make_output_vec();
        let mut tmp = vec![0.0f32; FRAME];
        let mut spec2 = spec.clone();
        for (fi, f) in frames.iter().enumerate() {
            tmp.copy_from_slice(f);
            let _ = fwd.process(&mut tmp, &mut spec);
            for mip in 0..MIPS {
                let max_h = (1024usize >> mip).max(1);
                for (h, c) in spec2.iter_mut().enumerate() {
                    *c = if h == 0 || h > max_h { realfft::num_complex::Complex::new(0.0, 0.0) } else { spec[h] };
                }
                let _ = inv.process(&mut spec2, &mut tmp);
                let base = (mip * nf + fi) * STRIDE;
                let norm = g / FRAME as f32;
                for i in 0..FRAME {
                    data[base + i] = tmp[i] * norm;
                }
                data[base + FRAME] = data[base];
            }
        }
        let preview = (0..nf)
            .map(|fi| {
                let base = fi * STRIDE;
                (0..256).map(|i| data[base + i * FRAME / 256]).collect()
            })
            .collect();
        Wavetable { name: name.to_string(), frames: nf, data, preview }
    }

    /// Mip level for a playback frequency.
    #[inline]
    pub fn mip_for(freq: f32, sr: f32) -> usize {
        let allowed = (sr * 0.47 / freq.max(1.0)).max(1.0);
        let mut m = 0;
        while m < MIPS - 1 && (1024usize >> m) as f32 > allowed {
            m += 1;
        }
        m
    }

    /// Read the table at a frame position (0..1) and phase (0..1).
    #[inline]
    pub fn sample(&self, mip: usize, pos: f32, phase: f32) -> f32 {
        let fpos = pos.clamp(0.0, 1.0) * (self.frames - 1) as f32;
        let f0 = fpos as usize;
        let ff = fpos - f0 as f32;
        let p = phase * FRAME as f32;
        let i0 = (p as usize) & (FRAME - 1);
        let pf = p - p.floor();
        let b0 = (mip * self.frames + f0) * STRIDE;
        let a = self.data[b0 + i0] + (self.data[b0 + i0 + 1] - self.data[b0 + i0]) * pf;
        if ff > 0.0001 && f0 + 1 < self.frames {
            let b1 = b0 + STRIDE;
            let b = self.data[b1 + i0] + (self.data[b1 + i0 + 1] - self.data[b1 + i0]) * pf;
            a + (b - a) * ff
        } else {
            a
        }
    }

    /// Level-0 frame at a position, 256 points, for drawing (interpolated).
    pub fn preview_at(&self, pos: f32) -> Vec<f32> {
        let fpos = pos.clamp(0.0, 1.0) * (self.frames - 1) as f32;
        let f0 = fpos as usize;
        let ff = fpos - f0 as f32;
        let a = &self.preview[f0];
        let b = &self.preview[(f0 + 1).min(self.frames - 1)];
        a.iter().zip(b.iter()).map(|(x, y)| x + (y - x) * ff).collect()
    }
}

// ------------------------------------------------------------- built-ins

fn frames_morph(keys: &[Vec<f32>], n: usize) -> Vec<Vec<f32>> {
    if keys.len() == 1 {
        return vec![keys[0].clone()];
    }
    (0..n)
        .map(|f| {
            let t = f as f32 / (n - 1) as f32 * (keys.len() - 1) as f32;
            let k = (t as usize).min(keys.len() - 2);
            let x = t - k as f32;
            keys[k].iter().zip(keys[k + 1].iter()).map(|(a, b)| a + (b - a) * x).collect()
        })
        .collect()
}

fn gen(n: usize, f: impl Fn(usize, f32) -> f32) -> Vec<Vec<f32>> {
    (0..n)
        .map(|fi| (0..FRAME).map(|i| f(fi, i as f32 / FRAME as f32)).collect())
        .collect()
}

fn additive(n: usize, amp: impl Fn(usize, usize) -> f32) -> Vec<Vec<f32>> {
    // amp(frame, harmonic) -> amplitude of sin(2 pi h p)
    let mut planner = RealFftPlanner::<f32>::new();
    let inv = planner.plan_fft_inverse(FRAME);
    (0..n)
        .map(|fi| {
            let mut spec = inv.make_input_vec();
            for h in 1..=1024usize {
                let a = amp(fi, h);
                if a != 0.0 {
                    // sin -> -i/2 in the spectrum
                    spec[h] = realfft::num_complex::Complex::new(0.0, -a * 0.5);
                }
            }
            spec[1024].im = 0.0;
            let mut out = vec![0.0; FRAME];
            let _ = inv.process(&mut spec, &mut out);
            out.iter().map(|x| x * 2.0).collect()
        })
        .collect()
}

fn sine(p: f32) -> f32 { (2.0 * PI * p).sin() }
fn tri(p: f32) -> f32 { 1.0 - 4.0 * (p - 0.25 - (p - 0.25).floor() - 0.5).abs() }
fn saw(p: f32) -> f32 { 1.0 - 2.0 * p }
fn square(p: f32) -> f32 { if p < 0.5 { 1.0 } else { -1.0 } }

pub const BUILTIN_TABLES: [&str; 16] = [
    "Basic Shapes",
    "Analog PWM",
    "Harmonic Build",
    "Vowel Formants",
    "FM Sweep",
    "Sync Sweep",
    "Digital Steps",
    "Drawbar Organ",
    "Growl Peak",
    "Odd Sweep",
    "Spectral Comb",
    "Phase Distort",
    "Sine Fold",
    "Bright Brass",
    "Chip Pulses",
    "Sine",
];

pub fn builtin_frames(name: &str) -> Option<Vec<Vec<f32>>> {
    let frames = match name {
        "Basic Shapes" => {
            let keys: Vec<Vec<f32>> = [sine as fn(f32) -> f32, tri, saw, square]
                .iter()
                .map(|f| (0..FRAME).map(|i| f(i as f32 / FRAME as f32)).collect())
                .collect();
            frames_morph(&keys, 64)
        }
        "Sine" => gen(1, |_, p| sine(p)),
        "Analog PWM" => gen(64, |f, p| {
            let w = 0.5 - 0.47 * f as f32 / 63.0;
            if p < w { 1.0 } else { -1.0 }
        }),
        "Harmonic Build" => additive(64, |f, h| {
            let max = 1 + (f * f) / 6;
            if h <= max.max(1) { 1.0 / h as f32 } else { 0.0 }
        }),
        "Vowel Formants" => {
            // formant centres in harmonics of a 110 Hz fundamental
            let vowels: [[(f32, f32); 3]; 5] = [
                [(800.0, 1.0), (1150.0, 0.5), (2900.0, 0.25)],   // a
                [(400.0, 1.0), (1600.0, 0.35), (2700.0, 0.25)],  // e
                [(350.0, 1.0), (2300.0, 0.3), (3000.0, 0.2)],    // i
                [(450.0, 1.0), (800.0, 0.45), (2830.0, 0.15)],   // o
                [(325.0, 1.0), (700.0, 0.3), (2530.0, 0.1)],     // u
            ];
            let keys: Vec<Vec<f32>> = vowels
                .iter()
                .map(|v| {
                    additive(1, |_, h| {
                        let fh = h as f32 * 110.0;
                        let mut a = 0.0;
                        for (fc, g) in v {
                            let bw = fc * 0.12;
                            a += g / (1.0 + ((fh - fc) / bw).powi(2));
                        }
                        a / (h as f32).sqrt()
                    })
                    .remove(0)
                })
                .collect();
            frames_morph(&keys, 64)
        }
        "FM Sweep" => gen(64, |f, p| {
            let idx = f as f32 / 63.0 * 6.0;
            (2.0 * PI * p + idx * (2.0 * PI * 2.0 * p).sin()).sin()
        }),
        "Sync Sweep" => gen(64, |f, p| {
            let ratio = 1.0 + f as f32 / 63.0 * 7.0;
            let x = (p * ratio).fract();
            (1.0 - 2.0 * x) * (1.0 - p).powf(0.3)
        }),
        "Digital Steps" => gen(64, |f, p| {
            let steps = (64.0 * (1.0 - f as f32 / 70.0)).max(2.0).round();
            let q = (p * steps).floor() / steps;
            saw(q)
        }),
        "Drawbar Organ" => {
            let bars: [[f32; 6]; 5] = [
                [1.0, 0.0, 0.0, 0.0, 0.0, 0.0],
                [1.0, 0.8, 0.0, 0.5, 0.0, 0.0],
                [1.0, 0.8, 0.6, 0.6, 0.3, 0.2],
                [0.6, 1.0, 0.8, 0.8, 0.6, 0.5],
                [1.0, 1.0, 1.0, 1.0, 1.0, 1.0],
            ];
            let hs = [1usize, 2, 3, 4, 6, 8];
            let keys: Vec<Vec<f32>> = bars
                .iter()
                .map(|b| {
                    additive(1, |_, h| hs.iter().position(|x| *x == h).map(|i| b[i]).unwrap_or(0.0)).remove(0)
                })
                .collect();
            frames_morph(&keys, 32)
        }
        "Growl Peak" => additive(64, |f, h| {
            let c = 2.0 + f as f32 * 0.9;
            let peak = 1.0 + 6.0 / (1.0 + ((h as f32 - c) / (1.0 + c * 0.08)).powi(2));
            peak / h as f32 * if h > 160 { 0.0 } else { 1.0 }
        }),
        "Odd Sweep" => additive(64, |f, h| {
            let tilt = 2.2 - 1.2 * f as f32 / 63.0;
            if h % 2 == 1 { 1.0 / (h as f32).powf(tilt) } else { 0.15 * f as f32 / 63.0 / h as f32 }
        }),
        "Spectral Comb" => additive(64, |f, h| {
            let shift = f as f32 / 63.0;
            let c = 0.5 + 0.5 * (2.0 * PI * (h as f32 / 8.0 + shift)).cos();
            c / h as f32
        }),
        "Phase Distort" => gen(64, |f, p| {
            let d = 0.5 - 0.49 * f as f32 / 63.0;
            let pp = if p < d { p / d * 0.5 } else { 0.5 + (p - d) / (1.0 - d) * 0.5 };
            -(2.0 * PI * pp).cos()
        }),
        "Sine Fold" => gen(64, |f, p| {
            let g = 1.0 + f as f32 / 63.0 * 7.0;
            (sine(p) * g * PI * 0.5).sin()
        }),
        "Bright Brass" => additive(64, |f, h| {
            let k = 1.5 + (f as f32 / 63.0).powi(2) * 60.0;
            (-(h as f32) / k).exp() / h as f32
        }),
        "Chip Pulses" => gen(4, |f, p| match f {
            0 => if p < 0.125 { 1.0 } else { -1.0 },
            1 => if p < 0.25 { 1.0 } else { -1.0 },
            2 => square(p),
            _ => ((tri(p) * 8.0).round()) / 8.0,
        }),
        _ => return None,
    };
    Some(frames)
}

// ------------------------------------------------------------- WAV import

/// Read a mono (or first channel of a) WAV file and cut it into 2048-sample frames.
pub fn load_wav_frames(path: &Path) -> Option<Vec<Vec<f32>>> {
    let bytes = std::fs::read(path).ok()?;
    if bytes.len() < 44 || &bytes[0..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
        return None;
    }
    let mut pos = 12;
    let (mut fmt, mut ch, mut bits) = (1u16, 1u16, 16u16);
    let mut samples: Vec<f32> = vec![];
    while pos + 8 <= bytes.len() {
        let id = &bytes[pos..pos + 4];
        let len = u32::from_le_bytes(bytes[pos + 4..pos + 8].try_into().ok()?) as usize;
        let body = &bytes[pos + 8..(pos + 8 + len).min(bytes.len())];
        if id == b"fmt " && body.len() >= 16 {
            fmt = u16::from_le_bytes([body[0], body[1]]);
            ch = u16::from_le_bytes([body[2], body[3]]).max(1);
            bits = u16::from_le_bytes([body[14], body[15]]);
            if fmt == 0xFFFE && body.len() >= 26 {
                fmt = u16::from_le_bytes([body[24], body[25]]);
            }
        } else if id == b"data" {
            let bps = (bits / 8) as usize;
            let frame_bytes = bps * ch as usize;
            if frame_bytes == 0 {
                return None;
            }
            for fr in body.chunks_exact(frame_bytes) {
                let s = &fr[0..bps];
                let v = match (fmt, bits) {
                    (3, 32) => f32::from_le_bytes([s[0], s[1], s[2], s[3]]),
                    (1, 16) => i16::from_le_bytes([s[0], s[1]]) as f32 / 32768.0,
                    (1, 24) => (((s[2] as i32) << 24 | (s[1] as i32) << 16 | (s[0] as i32) << 8) >> 8) as f32 / 8388608.0,
                    (1, 32) => i32::from_le_bytes([s[0], s[1], s[2], s[3]]) as f32 / 2147483648.0,
                    (1, 8) => (s[0] as f32 - 128.0) / 128.0,
                    _ => return None,
                };
                samples.push(v);
            }
        }
        pos += 8 + len + (len & 1);
    }
    if samples.is_empty() {
        return None;
    }
    if samples.len() < FRAME {
        // a single cycle shorter than a frame: resample it to 2048
        let n = samples.len();
        let f: Vec<f32> = (0..FRAME)
            .map(|i| {
                let x = i as f32 * n as f32 / FRAME as f32;
                let a = x as usize;
                let t = x - a as f32;
                samples[a % n] + (samples[(a + 1) % n] - samples[a % n]) * t
            })
            .collect();
        return Some(vec![f]);
    }
    Some(samples.chunks_exact(FRAME).take(MAX_FRAMES).map(|c| c.to_vec()).collect())
}

// ------------------------------------------------------------- bank

pub struct Bank {
    tables: Mutex<HashMap<String, Arc<Wavetable>>>,
    pub user_dir: Mutex<Option<PathBuf>>,
}

impl Bank {
    pub fn new(user_dir: Option<PathBuf>) -> Self {
        Bank { tables: Mutex::new(HashMap::new()), user_dir: Mutex::new(user_dir) }
    }
    /// All table names: built-ins, then WAV files in the user folder.
    pub fn names(&self) -> Vec<String> {
        let mut v: Vec<String> = BUILTIN_TABLES.iter().map(|s| s.to_string()).collect();
        if let Some(dir) = self.user_dir.lock().unwrap_or_else(|e| e.into_inner()).clone() {
            if let Ok(rd) = std::fs::read_dir(dir) {
                let mut user: Vec<String> = rd
                    .filter_map(|e| e.ok())
                    .filter(|e| e.path().extension().map(|x| x.eq_ignore_ascii_case("wav")).unwrap_or(false))
                    .filter_map(|e| e.path().file_stem().map(|s| format!("User/{}", s.to_string_lossy())))
                    .collect();
                user.sort();
                v.extend(user);
            }
        }
        v
    }
    /// Get (building or loading when needed). Call from the UI thread first.
    pub fn load(&self, name: &str) -> Arc<Wavetable> {
        if let Some(t) = self.tables.lock().unwrap_or_else(|e| e.into_inner()).get(name) {
            return t.clone();
        }
        let frames = if let Some(file) = name.strip_prefix("File:") {
            // a WAV anywhere on disk (wavetables of imported presets)
            load_wav_frames(Path::new(file)).or_else(|| builtin_frames("Basic Shapes"))
        } else if let Some(stem) = name.strip_prefix("User/") {
            let dir = self.user_dir.lock().unwrap_or_else(|e| e.into_inner()).clone();
            dir.and_then(|d| load_wav_frames(&d.join(format!("{stem}.wav"))))
                .or_else(|| builtin_frames("Basic Shapes"))
        } else {
            builtin_frames(name).or_else(|| builtin_frames("Basic Shapes"))
        };
        let t = Arc::new(Wavetable::from_frames(name, frames.unwrap_or_default()));
        self.tables.lock().unwrap_or_else(|e| e.into_inner()).insert(name.to_string(), t.clone());
        t
    }
    /// Only returns tables already built (safe for the audio thread).
    pub fn get_loaded(&self, name: &str) -> Option<Arc<Wavetable>> {
        self.tables.try_lock().ok().and_then(|m| m.get(name).cloned())
    }
}
