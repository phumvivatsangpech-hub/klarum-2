//! Turning a take into files: offline rendering through the synth engine, and the
//! WAV, FLAC, MP3 and MIDI writers.
use crate::dsp::engine::{Engine, Ev};
use crate::dsp::wavetable::Bank;
use crate::record::{self, Take, PPQ};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Format {
    Wav,
    Mp3,
    Flac,
    Midi,
}

impl Format {
    pub const ALL: [Format; 4] = [Format::Wav, Format::Mp3, Format::Flac, Format::Midi];
    pub fn label(self) -> &'static str {
        match self {
            Format::Wav => "WAV",
            Format::Mp3 => "MP3",
            Format::Flac => "FLAC",
            Format::Midi => "MIDI",
        }
    }
    pub fn ext(self) -> &'static str {
        match self {
            Format::Wav => "wav",
            Format::Mp3 => "mp3",
            Format::Flac => "flac",
            Format::Midi => "mid",
        }
    }
    pub fn mime(self) -> &'static str {
        mime_for(self.ext())
    }
}

pub fn mime_for(ext: &str) -> &'static str {
    match ext.to_ascii_lowercase().as_str() {
        "wav" => "audio/wav",
        "mp3" => "audio/mpeg",
        "flac" => "audio/flac",
        "mid" | "midi" => "audio/midi",
        _ => "application/octet-stream",
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum WavBits {
    I16,
    I24,
    F32,
}

impl WavBits {
    pub const ALL: [WavBits; 3] = [WavBits::I16, WavBits::I24, WavBits::F32];
    pub fn label(self) -> &'static str {
        match self {
            WavBits::I16 => "16-bit",
            WavBits::I24 => "24-bit",
            WavBits::F32 => "32-bit float",
        }
    }
}

#[derive(Clone, Debug)]
pub struct Options {
    pub format: Format,
    pub sample_rate: u32,
    pub wav_bits: WavBits,
    /// 16 or 24.
    pub flac_bits: u32,
    /// 128, 192 or 320.
    pub mp3_kbps: u32,
    /// How many times a loop is played.
    pub repeats: u32,
    /// Raise the level so the loudest peak is at -0.3 dB.
    pub normalize: bool,
}

impl Default for Options {
    fn default() -> Self {
        Options {
            format: Format::Wav,
            sample_rate: 44100,
            wav_bits: WavBits::I24,
            flac_bits: 24,
            mp3_kbps: 320,
            repeats: 1,
            normalize: false,
        }
    }
}

/// Longest release/effect tail added after the last note.
pub const MAX_TAIL_SECONDS: f32 = 8.0;

/// Play every layer of the take through its own engine (with the layer's sound) and mix them.
/// `progress` goes 0..1000; `cancel` stops early.
pub fn render(
    take: &Take,
    bank: &Arc<Bank>,
    sr: u32,
    repeats: u32,
    progress: &AtomicU32,
    cancel: &AtomicBool,
) -> Result<(Vec<f32>, Vec<f32>), String> {
    let layers: Vec<&record::Layer> = take.layers.iter().filter(|l| !l.mute).collect();
    let (_, len_ticks) = take.repeated_events(&[], repeats);
    let body = record::ticks_to_samples(len_ticks, take.bpm, sr as f32) as usize;
    let mut l = vec![0.0f32; body];
    let mut r = vec![0.0f32; body];
    let n = layers.len().max(1) as u32;
    for (k, layer) in layers.iter().enumerate() {
        let (a, b) = render_layer(take, layer, bank, sr, repeats, progress, k as u32 * 1000 / n, 1000 / n, cancel)?;
        if a.len() > l.len() {
            l.resize(a.len(), 0.0);
            r.resize(a.len(), 0.0);
        }
        let g = layer.volume.clamp(0.0, 2.0);
        for i in 0..a.len() {
            l[i] += a[i] * g;
            r[i] += b[i] * g;
        }
    }
    progress.store(1000, Ordering::Relaxed);
    Ok((l, r))
}

/// One layer through a fresh engine; progress is written as `base + share * done`.
#[allow(clippy::too_many_arguments)]
fn render_layer(
    take: &Take,
    layer: &record::Layer,
    bank: &Arc<Bank>,
    sr: u32,
    repeats: u32,
    progress: &AtomicU32,
    base: u32,
    share: u32,
    cancel: &AtomicBool,
) -> Result<(Vec<f32>, Vec<f32>), String> {
    let (events, len_ticks) = take.repeated_events(&layer.events, repeats);
    render_engine(&layer.patch, take.bpm, &events, len_ticks, bank, sr, progress, base, share, cancel)
}

/// Play events (ticks) through a fresh engine with `patch` until `len_ticks`, plus the tail.
#[allow(clippy::too_many_arguments)]
pub fn render_engine(
    patch: &crate::patch::Patch,
    bpm: f32,
    events: &[record::TimedEv],
    len_ticks: u32,
    bank: &Arc<Bank>,
    sr: u32,
    progress: &AtomicU32,
    base: u32,
    share: u32,
    cancel: &AtomicBool,
) -> Result<(Vec<f32>, Vec<f32>), String> {
    let srf = sr as f32;
    for o in &patch.osc {
        bank.load(&o.table);
    }
    let mut engine = Engine::new(srf, bank.clone());
    let mut patch = patch.clone();
    patch.global.bpm = bpm;
    engine.set_patch(patch);
    let evs: Vec<(u64, Ev)> = events.iter().map(|e| (record::ticks_to_samples(e.tick, bpm, srf), e.ev)).collect();
    let body = record::ticks_to_samples(len_ticks, bpm, srf).max(evs.last().map(|e| e.0 + 1).unwrap_or(0));
    let max_tail = (MAX_TAIL_SECONDS * srf) as u64;
    let total_max = body + max_tail;
    let mut l: Vec<f32> = Vec::with_capacity(total_max as usize);
    let mut r: Vec<f32> = Vec::with_capacity(total_max as usize);
    const CHUNK: u64 = 64;
    let mut pos = 0u64;
    let mut idx = 0usize;
    let mut bl = [0.0f32; CHUNK as usize];
    let mut br = [0.0f32; CHUNK as usize];
    let quiet_len = (srf * 0.3) as u64;
    let mut quiet = 0u64;
    loop {
        if cancel.load(Ordering::Relaxed) {
            return Err("Cancelled.".into());
        }
        while idx < evs.len() && evs[idx].0 <= pos {
            engine.handle(evs[idx].1);
            idx += 1;
        }
        if pos >= body && idx >= evs.len() && (quiet >= quiet_len || pos >= total_max) {
            break;
        }
        let next = if idx < evs.len() { evs[idx].0 } else { u64::MAX };
        let n = CHUNK.min(next.saturating_sub(pos)).max(1) as usize;
        engine.render(&mut bl[..n], &mut br[..n]);
        let peak = bl[..n].iter().chain(br[..n].iter()).fold(0.0f32, |m, x| m.max(x.abs()));
        if pos >= body && peak < 1e-4 {
            quiet += n as u64;
        } else {
            quiet = 0;
        }
        l.extend_from_slice(&bl[..n]);
        r.extend_from_slice(&br[..n]);
        pos += n as u64;
        if pos % 4096 < n as u64 {
            let done = (pos as f64 / total_max.max(1) as f64).min(0.999);
            progress.store(base + (done * share as f64) as u32, Ordering::Relaxed);
        }
    }
    // cut the silent end, keep the musical length
    let keep = (body as usize).max(l.len().saturating_sub(quiet as usize)).min(l.len());
    l.truncate(keep);
    r.truncate(keep);
    Ok((l, r))
}

pub fn normalize(l: &mut [f32], r: &mut [f32]) {
    let peak = l.iter().chain(r.iter()).fold(0.0f32, |m, x| m.max(x.abs()));
    if peak > 1e-6 {
        let g = 10f32.powf(-0.3 / 20.0) / peak;
        l.iter_mut().chain(r.iter_mut()).for_each(|x| *x *= g);
    }
}

fn to_int(x: f32, bits: u32) -> i32 {
    let max = ((1i64 << (bits - 1)) - 1) as f32;
    (x.clamp(-1.0, 1.0) * max).round() as i32
}

// ------------------------------------------------------------ WAV

pub fn wav(l: &[f32], r: &[f32], sr: u32, bits: WavBits) -> Vec<u8> {
    let n = l.len().min(r.len());
    let (fmt_tag, bps): (u16, u16) = match bits {
        WavBits::I16 => (1, 16),
        WavBits::I24 => (1, 24),
        WavBits::F32 => (3, 32),
    };
    let block = 2 * bps / 8;
    let data_len = n as u32 * block as u32;
    let mut v = Vec::with_capacity(44 + data_len as usize);
    v.extend_from_slice(b"RIFF");
    v.extend_from_slice(&(36 + data_len).to_le_bytes());
    v.extend_from_slice(b"WAVEfmt ");
    v.extend_from_slice(&16u32.to_le_bytes());
    v.extend_from_slice(&fmt_tag.to_le_bytes());
    v.extend_from_slice(&2u16.to_le_bytes());
    v.extend_from_slice(&sr.to_le_bytes());
    v.extend_from_slice(&(sr * block as u32).to_le_bytes());
    v.extend_from_slice(&block.to_le_bytes());
    v.extend_from_slice(&bps.to_le_bytes());
    v.extend_from_slice(b"data");
    v.extend_from_slice(&data_len.to_le_bytes());
    for i in 0..n {
        for x in [l[i], r[i]] {
            match bits {
                WavBits::I16 => v.extend_from_slice(&(to_int(x, 16) as i16).to_le_bytes()),
                WavBits::I24 => v.extend_from_slice(&to_int(x, 24).to_le_bytes()[..3]),
                WavBits::F32 => v.extend_from_slice(&x.clamp(-1.0, 1.0).to_le_bytes()),
            }
        }
    }
    v
}

// ------------------------------------------------------------ FLAC

pub fn flac(l: &[f32], r: &[f32], sr: u32, bits: u32) -> Result<Vec<u8>, String> {
    use flacenc::component::BitRepr;
    use flacenc::error::Verify;
    let bits = if bits >= 24 { 24 } else { 16 };
    let n = l.len().min(r.len());
    let mut inter = Vec::with_capacity(n * 2);
    for i in 0..n {
        inter.push(to_int(l[i], bits));
        inter.push(to_int(r[i], bits));
    }
    let config = flacenc::config::Encoder::default().into_verified().map_err(|e| format!("FLAC settings: {e:?}"))?;
    let source = flacenc::source::MemSource::from_samples(&inter, 2, bits as usize, sr as usize);
    let stream = flacenc::encode_with_fixed_block_size(&config, source, config.block_size)
        .map_err(|e| format!("FLAC encoding failed: {e:?}"))?;
    let mut sink = flacenc::bitsink::ByteSink::new();
    stream.write(&mut sink).map_err(|e| format!("FLAC writing failed: {e:?}"))?;
    Ok(sink.as_slice().to_vec())
}

// ------------------------------------------------------------ MP3

pub fn mp3(l: &[f32], r: &[f32], sr: u32, kbps: u32) -> Result<Vec<u8>, String> {
    use mp3lame_encoder::{Bitrate, Builder, DualPcm, FlushNoGap, Quality};
    let mut b = Builder::new().ok_or("The MP3 encoder could not start.")?;
    b.set_num_channels(2).map_err(|e| format!("MP3: {e:?}"))?;
    b.set_sample_rate(sr).map_err(|e| format!("MP3: {e:?}"))?;
    let rate = match kbps {
        0..=160 => Bitrate::Kbps128,
        161..=256 => Bitrate::Kbps192,
        _ => Bitrate::Kbps320,
    };
    b.set_brate(rate).map_err(|e| format!("MP3: {e:?}"))?;
    b.set_quality(Quality::Best).map_err(|e| format!("MP3: {e:?}"))?;
    let mut enc = b.build().map_err(|e| format!("MP3: {e:?}"))?;
    let n = l.len().min(r.len());
    let mut out: Vec<u8> = Vec::with_capacity(n / 4 + 8192);
    const CH: usize = 8192;
    let mut lc = vec![0.0f32; CH];
    let mut rc = vec![0.0f32; CH];
    let mut i = 0;
    while i < n {
        let m = CH.min(n - i);
        for k in 0..m {
            lc[k] = l[i + k].clamp(-1.0, 1.0);
            rc[k] = r[i + k].clamp(-1.0, 1.0);
        }
        out.reserve(mp3lame_encoder::max_required_buffer_size(m));
        enc.encode_to_vec(DualPcm { left: &lc[..m], right: &rc[..m] }, &mut out).map_err(|e| format!("MP3: {e:?}"))?;
        i += m;
    }
    out.reserve(7200);
    enc.flush_to_vec::<FlushNoGap>(&mut out).map_err(|e| format!("MP3: {e:?}"))?;
    Ok(out)
}

// ------------------------------------------------------------ MIDI

fn vlq(mut x: u32, out: &mut Vec<u8>) {
    let mut buf = [0u8; 5];
    let mut i = 4;
    buf[i] = (x & 0x7F) as u8;
    x >>= 7;
    while x > 0 {
        i -= 1;
        buf[i] = (x & 0x7F) as u8 | 0x80;
        x >>= 7;
    }
    out.extend_from_slice(&buf[i..]);
}

fn track(body: Vec<u8>) -> Vec<u8> {
    let mut v = Vec::with_capacity(body.len() + 8);
    v.extend_from_slice(b"MTrk");
    v.extend_from_slice(&(body.len() as u32).to_be_bytes());
    v.extend_from_slice(&body);
    v
}

fn meta_name(trk: &mut Vec<u8>, name: &str) {
    let name = name.as_bytes();
    vlq(0, trk);
    trk.extend_from_slice(&[0xFF, 0x03]);
    vlq(name.len() as u32, trk);
    trk.extend_from_slice(name);
}

/// A standard MIDI file (type 1): a tempo track, then one track per layer on its own channel
/// (named after the layer's sound). Muted layers are left out.
pub fn midi(take: &Take, repeats: u32) -> Vec<u8> {
    let (_, len) = take.repeated_events(&[], repeats);
    let mut tracks: Vec<Vec<u8>> = vec![];
    // tempo track
    let mut t0: Vec<u8> = vec![];
    meta_name(&mut t0, &take.name);
    let us = (60_000_000.0 / take.bpm.max(1.0) as f64).round() as u32;
    vlq(0, &mut t0);
    t0.extend_from_slice(&[0xFF, 0x51, 0x03, (us >> 16) as u8, (us >> 8) as u8, us as u8]);
    vlq(0, &mut t0);
    t0.extend_from_slice(&[0xFF, 0x58, 0x04, 4, 2, 24, 8]);
    vlq(len, &mut t0);
    t0.extend_from_slice(&[0xFF, 0x2F, 0x00]);
    tracks.push(t0);
    for (k, layer) in take.layers.iter().filter(|l| !l.mute).enumerate() {
        // channel 10 (index 9) is drums on General MIDI players: skip it
        let ch = match k % 15 {
            c if c >= 9 => c + 1,
            c => c,
        } as u8;
        let (events, _) = take.repeated_events(&layer.events, repeats);
        let mut trk: Vec<u8> = vec![];
        meta_name(&mut trk, &layer.patch.name);
        let mut last = 0u32;
        for e in &events {
            let msg: Vec<u8> = match e.ev {
                Ev::NoteOn(n, v) if v > 0.0 => vec![0x90 | ch, n & 0x7F, ((v * 127.0).round() as u8).clamp(1, 127)],
                Ev::NoteOn(n, _) | Ev::NoteOff(n) => vec![0x80 | ch, n & 0x7F, 64],
                Ev::Cc(c, v) => vec![0xB0 | ch, c & 0x7F, ((v * 127.0).round() as u8).min(127)],
                Ev::Bend(b) => {
                    let x = ((b.clamp(-1.0, 1.0) * 8192.0).round() as i32 + 8192).clamp(0, 16383) as u16;
                    vec![0xE0 | ch, (x & 0x7F) as u8, (x >> 7) as u8]
                }
                Ev::Aftertouch(a) => vec![0xD0 | ch, ((a * 127.0).round() as u8).min(127)],
                Ev::AllOff => vec![0xB0 | ch, 123, 0],
            };
            vlq(e.tick.saturating_sub(last), &mut trk);
            last = e.tick.max(last);
            trk.extend_from_slice(&msg);
        }
        vlq(len.saturating_sub(last), &mut trk);
        trk.extend_from_slice(&[0xFF, 0x2F, 0x00]);
        tracks.push(trk);
    }
    let mut v = Vec::new();
    v.extend_from_slice(b"MThd");
    v.extend_from_slice(&6u32.to_be_bytes());
    v.extend_from_slice(&1u16.to_be_bytes());
    v.extend_from_slice(&(tracks.len() as u16).to_be_bytes());
    v.extend_from_slice(&(PPQ as u16).to_be_bytes());
    for t in tracks {
        v.extend_from_slice(&track(t));
    }
    v
}

// ------------------------------------------------------------ whole job

/// Make the file's bytes.
pub fn encode(take: &Take, bank: &Arc<Bank>, opt: &Options, progress: &AtomicU32, cancel: &AtomicBool) -> Result<Vec<u8>, String> {
    if opt.format == Format::Midi {
        progress.store(1000, Ordering::Relaxed);
        return Ok(midi(take, opt.repeats));
    }
    let (mut l, mut r) = render(take, bank, opt.sample_rate, opt.repeats, progress, cancel)?;
    if opt.normalize {
        normalize(&mut l, &mut r);
    }
    match opt.format {
        Format::Wav => Ok(wav(&l, &r, opt.sample_rate, opt.wav_bits)),
        Format::Flac => flac(&l, &r, opt.sample_rate, opt.flac_bits),
        Format::Mp3 => mp3(&l, &r, opt.sample_rate, opt.mp3_kbps),
        Format::Midi => unreachable!(),
    }
}

pub fn dir(root: &Path) -> PathBuf {
    root.join("Exports")
}

/// An export running on its own thread.
pub struct Job {
    pub progress: Arc<AtomicU32>,
    pub cancel: Arc<AtomicBool>,
    pub result: Arc<Mutex<Option<Result<PathBuf, String>>>>,
    pub label: String,
}

impl Job {
    pub fn start(take: Take, bank: Arc<Bank>, opt: Options, root: PathBuf) -> Job {
        let label = format!("{} → {}", take.name, opt.format.label());
        let stem = take.name.clone();
        let ext = opt.format.ext();
        Job::spawn(label, root, stem, ext, move |p, c| encode(&take, &bank, &opt, p, c))
    }

    /// Run `make` on its own thread and write what it returns to `Exports/<stem>.<ext>`.
    pub fn spawn(
        label: String,
        root: PathBuf,
        stem: String,
        ext: &'static str,
        make: impl FnOnce(&AtomicU32, &AtomicBool) -> Result<Vec<u8>, String> + Send + 'static,
    ) -> Job {
        let progress = Arc::new(AtomicU32::new(0));
        let cancel = Arc::new(AtomicBool::new(false));
        let result = Arc::new(Mutex::new(None));
        let (p, c, res) = (progress.clone(), cancel.clone(), result.clone());
        std::thread::spawn(move || {
            let out = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| -> Result<PathBuf, String> {
                let bytes = make(&p, &c)?;
                let d = dir(&root);
                std::fs::create_dir_all(&d).map_err(|e| e.to_string())?;
                let path = record::unique_path(&d, &record::safe_file_name(&stem), &format!(".{ext}"));
                std::fs::write(&path, bytes).map_err(|e| e.to_string())?;
                Ok(path)
            }))
            .unwrap_or_else(|_| Err("The export stopped because of an internal error.".into()));
            *res.lock().unwrap_or_else(|e| e.into_inner()) = Some(out);
        });
        Job { progress, cancel, result, label }
    }

    pub fn take_result(&self) -> Option<Result<PathBuf, String>> {
        self.result.lock().unwrap_or_else(|e| e.into_inner()).take()
    }
}

/// Exported files, newest first: (path, size in bytes, modified unix seconds).
pub fn list(root: &Path) -> Vec<(PathBuf, u64, u64)> {
    let mut v = vec![];
    if let Ok(rd) = std::fs::read_dir(dir(root)) {
        for e in rd.filter_map(|e| e.ok()) {
            let p = e.path();
            if !p.is_file() {
                continue;
            }
            let md = e.metadata().ok();
            let size = md.as_ref().map(|m| m.len()).unwrap_or(0);
            let t = md
                .and_then(|m| m.modified().ok())
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| d.as_secs())
                .unwrap_or(0);
            v.push((p, size, t));
        }
    }
    v.sort_by(|a, b| b.2.cmp(&a.2));
    v
}

// ------------------------------------------------------------ studio projects

/// Pan and volume as the mixer applies them (balance law, like the transport).
fn pan_gains(volume: f32, pan: f32) -> (f32, f32) {
    let p = pan.clamp(-1.0, 1.0);
    (volume * (1.0 - p).min(1.0), volume * (1.0 + p).min(1.0))
}

/// Run an effect chain over a whole buffer in blocks (as the transport does), give it room
/// for its tail, and take out its delay so it lines up with the dry tracks.
fn run_chain(chain: &mut crate::dsp::mixfx::FxChain, l: &mut Vec<f32>, r: &mut Vec<f32>, sr: u32, bpm: f32) {
    if chain.is_empty() {
        return;
    }
    let lat = chain.latency();
    let tail = (MAX_TAIL_SECONDS * sr as f32) as usize + lat;
    l.resize(l.len() + tail, 0.0);
    r.resize(r.len() + tail, 0.0);
    let n = l.len();
    let mut i = 0;
    while i < n {
        let e = (i + 256).min(n);
        chain.process(&mut l[i..e], &mut r[i..e], bpm);
        i = e;
    }
    if lat > 0 {
        l.drain(..lat.min(l.len()));
        r.drain(..lat.min(r.len()));
    }
}

/// Cut silence off the end (keeping at least `min` samples).
fn trim_end(l: &mut Vec<f32>, r: &mut Vec<f32>, min: usize) {
    let last = (0..l.len()).rev().find(|&i| l[i].abs() > 1e-5 || r[i].abs() > 1e-5).map(|i| i + 1).unwrap_or(0);
    let keep = last.max(min).min(l.len());
    l.truncate(keep);
    r.truncate(keep);
}

/// Mix a whole project: every heard track with its sound, effects, volume, pan and sends,
/// then the return buses, the master effects and the master volume.
pub fn render_project(
    p: &crate::project::Project,
    bank: &Arc<Bank>,
    sr: u32,
    progress: &AtomicU32,
    cancel: &AtomicBool,
) -> Result<(Vec<f32>, Vec<f32>), String> {
    use crate::dsp::mixfx::FxChain;
    use crate::project::TrackKind;
    let len_ticks = p.end().max(1);
    let body = record::ticks_to_samples(len_ticks, p.bpm, sr as f32) as usize;
    let mut l = vec![0.0f32; body];
    let mut r = vec![0.0f32; body];
    let mut ret: Vec<(Vec<f32>, Vec<f32>)> = p.returns.iter().map(|_| (vec![0.0f32; body], vec![0.0f32; body])).collect();
    let heard: Vec<usize> = (0..p.tracks.len()).filter(|i| p.audible(*i)).collect();
    let n = heard.len().max(1) as u32;
    let add = |l: &mut Vec<f32>, r: &mut Vec<f32>, a: &[f32], b: &[f32], at: usize, gl: f32, gr: f32| {
        if at + a.len() > l.len() {
            l.resize(at + a.len(), 0.0);
            r.resize(at + a.len(), 0.0);
        }
        for i in 0..a.len() {
            l[at + i] += a[i] * gl;
            r[at + i] += b[i] * gr;
        }
    };
    for (k, &ti) in heard.iter().enumerate() {
        let t = &p.tracks[ti];
        let (gl, gr) = pan_gains(t.volume, t.pan);
        let base = k as u32 * 1000 / n;
        // the track alone, before its effects and fader
        let (mut tl, mut tr) = match t.kind {
            TrackKind::Instrument => {
                let evs = t.events();
                if evs.is_empty() {
                    continue;
                }
                render_engine(&t.patch, p.bpm, &evs, t.end(p.bpm), bank, sr, progress, base, 1000 / n, cancel)?
            }
            TrackKind::Audio => {
                let Some(ad) = p.audio_dir() else { continue };
                let mut tl = vec![0.0f32; body];
                let mut tr = vec![0.0f32; body];
                for c in &t.audio {
                    if cancel.load(Ordering::Relaxed) {
                        return Err("Cancelled.".into());
                    }
                    let Ok(a) = crate::audiofile::decode(&ad.join(&c.file)) else { continue };
                    let data = crate::audiofile::resample(&a, sr);
                    let from = (c.offset.max(0.0) * sr as f32) as usize;
                    let len = (c.length.max(0.0) * sr as f32) as usize;
                    let frames = data.len() / 2;
                    let to = (from + len).min(frames);
                    if from >= to {
                        continue;
                    }
                    let a: Vec<f32> = (from..to).map(|f| data[2 * f] * c.gain).collect();
                    let b: Vec<f32> = (from..to).map(|f| data[2 * f + 1] * c.gain).collect();
                    let at = record::ticks_to_samples(c.start, p.bpm, sr as f32) as usize;
                    add(&mut tl, &mut tr, &a, &b, at, 1.0, 1.0);
                }
                progress.store(base + 1000 / n, Ordering::Relaxed);
                (tl, tr)
            }
        };
        let key = p.key_mask;
        let mut chain = FxChain::new(&t.fx, sr as f32, key);
        run_chain(&mut chain, &mut tl, &mut tr, sr, p.bpm);
        add(&mut l, &mut r, &tl, &tr, 0, gl, gr);
        for (bi, (bl, br)) in ret.iter_mut().enumerate() {
            let s = t.sends.get(bi).copied().unwrap_or(0.0) * t.volume;
            if s > 0.0 {
                add(bl, br, &tl, &tr, 0, s, s);
            }
        }
    }
    for (bi, (mut bl, mut br)) in ret.into_iter().enumerate() {
        let b = &p.returns[bi];
        if b.mute || b.volume <= 0.0 || !bl.iter().any(|x| *x != 0.0) {
            continue;
        }
        let mut chain = FxChain::new(&b.fx, sr as f32, p.key_mask);
        run_chain(&mut chain, &mut bl, &mut br, sr, p.bpm);
        add(&mut l, &mut r, &bl, &br, 0, b.volume, b.volume);
    }
    let mut master = FxChain::new(&p.master_fx, sr as f32, p.key_mask);
    run_chain(&mut master, &mut l, &mut r, sr, p.bpm);
    trim_end(&mut l, &mut r, body);
    let m = p.master.clamp(0.0, 2.0);
    if m != 1.0 {
        l.iter_mut().chain(r.iter_mut()).for_each(|x| *x *= m);
    }
    progress.store(1000, Ordering::Relaxed);
    Ok((l, r))
}

/// A MIDI file of a project: a tempo track, then one track (and channel) per instrument track.
pub fn midi_project(p: &crate::project::Project) -> Vec<u8> {
    use crate::project::TrackKind;
    let mut take = Take { name: p.name.clone(), bpm: p.bpm, length: p.end().max(1), ..Default::default() };
    for (i, t) in p.tracks.iter().enumerate() {
        if t.kind != TrackKind::Instrument || !p.audible(i) {
            continue;
        }
        let mut layer = record::Layer::new(t.patch.clone(), t.events());
        layer.name = t.name.clone();
        layer.patch.name = t.name.clone();
        take.layers.push(layer);
    }
    midi(&take, 1)
}

pub fn encode_project(p: &crate::project::Project, bank: &Arc<Bank>, opt: &Options, progress: &AtomicU32, cancel: &AtomicBool) -> Result<Vec<u8>, String> {
    if opt.format == Format::Midi {
        progress.store(1000, Ordering::Relaxed);
        return Ok(midi_project(p));
    }
    let (mut l, mut r) = render_project(p, bank, opt.sample_rate, progress, cancel)?;
    if opt.normalize {
        normalize(&mut l, &mut r);
    }
    match opt.format {
        Format::Wav => Ok(wav(&l, &r, opt.sample_rate, opt.wav_bits)),
        Format::Flac => flac(&l, &r, opt.sample_rate, opt.flac_bits),
        Format::Mp3 => mp3(&l, &r, opt.sample_rate, opt.mp3_kbps),
        Format::Midi => unreachable!(),
    }
}
