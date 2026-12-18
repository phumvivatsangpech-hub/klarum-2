//! Audio output (cpal) and the state shared between the screen, MIDI and the audio thread.
use crate::dsp::engine::{Engine, Ev, NSRC};
use crate::dsp::wavetable::Bank;
use crate::patch::{Patch, NUM_LFOS};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, SizedSample};
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use crate::transport::{run_transport, TState, Transport};
use std::sync::{Arc, Mutex};
use std::time::Instant;

pub const SCOPE_LEN: usize = 512;

#[derive(Clone)]
pub struct Status {
    pub voices: usize,
    pub src: [f32; NSRC],
    pub lfo_phase: [f32; NUM_LFOS],
    pub scope: Vec<f32>,
}
impl Default for Status {
    fn default() -> Self { Status { voices: 0, src: [0.0; NSRC], lfo_phase: [0.0; NUM_LFOS], scope: vec![0.0; SCOPE_LEN] } }
}

pub struct Shared {
    pub patch: Mutex<Patch>,
    pub version: AtomicU64,
    pub events: Mutex<Vec<Ev>>,
    pub bank: Arc<Bank>,
    pub status: Mutex<Status>,
    /// Audio load in 1/1000.
    pub cpu: AtomicU32,
    pub sample_rate: AtomicU32,
    /// Notes currently held from any input, for the on-screen keyboard.
    pub keys: Mutex<[bool; 128]>,
    pub midi_activity: AtomicU64,
    /// Recording and playback of takes, run by the audio thread.
    pub transport: Mutex<Transport>,
    /// Copies of the transport's state for the screen: state code, position, count-in left.
    pub tr_state: AtomicU32,
    pub tr_pos: AtomicU64,
    pub tr_count: AtomicU64,
}

impl Shared {
    pub fn new(bank: Arc<Bank>) -> Arc<Shared> {
        Arc::new(Shared {
            patch: Mutex::new(Patch::default()),
            version: AtomicU64::new(1),
            events: Mutex::new(vec![]),
            bank,
            status: Mutex::new(Status::default()),
            cpu: AtomicU32::new(0),
            sample_rate: AtomicU32::new(0),
            keys: Mutex::new([false; 128]),
            midi_activity: AtomicU64::new(0),
            transport: Mutex::new(Transport::default()),
            tr_state: AtomicU32::new(0),
            tr_pos: AtomicU64::new(0),
            tr_count: AtomicU64::new(0),
        })
    }
    pub fn push(&self, ev: Ev) {
        match ev {
            Ev::NoteOn(n, v) if v > 0.0 => self.keys.lock().unwrap_or_else(|e| e.into_inner())[n as usize & 127] = true,
            Ev::NoteOn(n, _) | Ev::NoteOff(n) => self.keys.lock().unwrap_or_else(|e| e.into_inner())[n as usize & 127] = false,
            Ev::AllOff => *self.keys.lock().unwrap_or_else(|e| e.into_inner()) = [false; 128],
            _ => {}
        }
        self.events.lock().unwrap_or_else(|e| e.into_inner()).push(ev);
    }
    pub fn transport_state(&self) -> TState {
        TState::from_code(self.tr_state.load(Ordering::Relaxed))
    }
    pub fn set_patch(&self, p: &Patch) {
        for o in &p.osc {
            self.bank.load(&o.table);
        }
        *self.patch.lock().unwrap_or_else(|e| e.into_inner()) = p.clone();
        self.version.fetch_add(1, Ordering::SeqCst);
    }
    /// Parse a raw MIDI message (from any device).
    pub fn midi_bytes(&self, msg: &[u8]) {
        if msg.is_empty() {
            return;
        }
        self.midi_activity.fetch_add(1, Ordering::Relaxed);
        let st = msg[0] & 0xF0;
        let d1 = *msg.get(1).unwrap_or(&0);
        let d2 = *msg.get(2).unwrap_or(&0);
        match st {
            0x90 => {
                if d2 == 0 { self.push(Ev::NoteOff(d1)) } else { self.push(Ev::NoteOn(d1, d2 as f32 / 127.0)) }
            }
            0x80 => self.push(Ev::NoteOff(d1)),
            0xB0 => self.push(Ev::Cc(d1, d2 as f32 / 127.0)),
            0xE0 => {
                let v = ((d2 as i32) << 7 | d1 as i32) - 8192;
                self.push(Ev::Bend(v as f32 / 8192.0))
            }
            0xD0 => self.push(Ev::Aftertouch(d1 as f32 / 127.0)),
            0xA0 => self.push(Ev::Aftertouch(d2 as f32 / 127.0)),
            _ => {}
        }
    }
    /// A stream of bytes that may hold several messages (Bluetooth MIDI packets do).
    pub fn midi_stream(&self, data: &[u8]) {
        let mut i = 0;
        let mut running: u8 = 0;
        while i < data.len() {
            let b = data[i];
            if b >= 0xF8 {
                i += 1;
                continue; // realtime
            }
            let (status, start) = if b & 0x80 != 0 { (b, i + 1) } else { (running, i) };
            if status == 0 || status >= 0xF0 {
                i += 1;
                continue;
            }
            running = status;
            let len = match status & 0xF0 {
                0xC0 | 0xD0 => 1,
                _ => 2,
            };
            if start + len > data.len() {
                break;
            }
            let mut msg = vec![status];
            msg.extend_from_slice(&data[start..start + len]);
            self.midi_bytes(&msg);
            i = start + len;
        }
    }
}

pub struct AudioOut {
    pub stream: cpal::Stream,
    pub sample_rate: u32,
    pub device: String,
}

pub fn start(shared: Arc<Shared>) -> Result<AudioOut, String> {
    let host = cpal::default_host();
    let device = host.default_output_device().ok_or("no audio output device")?;
    let name = device.name().unwrap_or_else(|_| "audio".into());
    let supported = device.default_output_config().map_err(|e| e.to_string())?;
    let fmt = supported.sample_format();
    let mut config: cpal::StreamConfig = supported.config();
    let sr = config.sample_rate.0;
    shared.sample_rate.store(sr, Ordering::Relaxed);
    // ask for a small buffer for low latency; fall back to the default
    config.buffer_size = cpal::BufferSize::Fixed(256);
    let try_build = |cfg: &cpal::StreamConfig| -> Result<cpal::Stream, String> {
        match fmt {
            cpal::SampleFormat::F32 => build::<f32>(&device, cfg, shared.clone()),
            cpal::SampleFormat::I16 => build::<i16>(&device, cfg, shared.clone()),
            cpal::SampleFormat::U16 => build::<u16>(&device, cfg, shared.clone()),
            cpal::SampleFormat::I32 => build::<i32>(&device, cfg, shared.clone()),
            other => Err(format!("unsupported sample format {other:?}")),
        }
    };
    let stream = match try_build(&config) {
        Ok(s) => s,
        Err(_) => {
            config.buffer_size = cpal::BufferSize::Default;
            try_build(&config)?
        }
    };
    stream.play().map_err(|e| e.to_string())?;
    Ok(AudioOut { stream, sample_rate: sr, device: name })
}

fn build<T>(device: &cpal::Device, config: &cpal::StreamConfig, shared: Arc<Shared>) -> Result<cpal::Stream, String>
where
    T: SizedSample + FromSample<f32>,
{
    let channels = config.channels as usize;
    let sr = config.sample_rate.0 as f32;
    let mut engine = Engine::new(sr, shared.bank.clone());
    let mut last_v = 0u64;
    let mut l = vec![0.0f32; 4096];
    let mut r = vec![0.0f32; 4096];
    let mut scope_pos = 0usize;
    let mut scope = vec![0.0f32; SCOPE_LEN];
    let err = |e| eprintln!("audio error: {e}");
    device
        .build_output_stream(
            config,
            move |data: &mut [T], _: &cpal::OutputCallbackInfo| {
                let t0 = Instant::now();
                let v = shared.version.load(Ordering::SeqCst);
                if v != last_v {
                    if let Ok(p) = shared.patch.try_lock() {
                        let p = p.clone();
                        engine.set_patch(p);
                        last_v = v;
                    }
                }
                let frames = data.len() / channels.max(1);
                if l.len() < frames {
                    l.resize(frames, 0.0);
                    r.resize(frames, 0.0);
                }
                // The transport is only locked briefly by the screen. If it is busy, leave the
                // input events queued for the next block so none are lost from a recording.
                let mut tr = shared.transport.try_lock().ok();
                let evs = match (&tr, shared.events.try_lock()) {
                    (Some(_), Ok(mut q)) => std::mem::take(&mut *q),
                    _ => vec![],
                };
                // A bug in the sound engine must never close the app: on a failure play
                // silence for this block and start a fresh engine with the same patch.
                let ok = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| match tr.as_deref_mut() {
                    Some(t) => run_transport(t, &mut engine, evs, &mut l[..frames], &mut r[..frames], sr),
                    None => engine.render(&mut l[..frames], &mut r[..frames]),
                }))
                .is_ok();
                if !ok {
                    l[..frames].fill(0.0);
                    r[..frames].fill(0.0);
                    engine = Engine::new(sr, shared.bank.clone());
                    last_v = u64::MAX;
                    if let Some(t) = tr.as_deref_mut() {
                        t.state = TState::Stopped;
                    }
                }
                if let Some(t) = tr.as_deref() {
                    shared.tr_state.store(t.state.code(), Ordering::Relaxed);
                    shared.tr_pos.store(t.pos, Ordering::Relaxed);
                    shared.tr_count.store(t.count_left, Ordering::Relaxed);
                }
                drop(tr);
                for (i, f) in data.chunks_mut(channels).enumerate() {
                    for (c, s) in f.iter_mut().enumerate() {
                        let x = match (channels, c) {
                            (1, _) => (l[i] + r[i]) * 0.5,
                            (_, 0) => l[i],
                            (_, 1) => r[i],
                            _ => 0.0,
                        };
                        *s = T::from_sample(x.clamp(-1.0, 1.0));
                    }
                }
                for i in 0..frames {
                    scope[scope_pos] = (l[i] + r[i]) * 0.5;
                    scope_pos = (scope_pos + 1) % SCOPE_LEN;
                }
                if let Ok(mut st) = shared.status.try_lock() {
                    st.voices = engine.active_voices();
                    st.src = engine.newest_src;
                    st.lfo_phase = engine.newest_lfo_phase;
                    for i in 0..SCOPE_LEN {
                        st.scope[i] = scope[(scope_pos + i) % SCOPE_LEN];
                    }
                }
                let used = t0.elapsed().as_secs_f32();
                let avail = frames as f32 / sr;
                let load = (used / avail.max(1e-6) * 1000.0) as u32;
                let prev = shared.cpu.load(Ordering::Relaxed);
                shared.cpu.store((prev * 7 + load) / 8, Ordering::Relaxed);
            },
            err,
            None,
        )
        .map_err(|e| e.to_string())
}
