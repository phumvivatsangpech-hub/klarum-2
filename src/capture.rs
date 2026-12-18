//! Recording from a microphone or audio input. The input runs all the time while the Studio
//! has an armed audio track (so its level can be shown); samples are kept only while the
//! transport is recording, so the audio lines up with the timeline.
use crate::audio::Shared;
use crate::transport::TState;
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, SizedSample};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};

pub struct Capture {
    _stream: cpal::Stream,
    pub sr: u32,
    pub device: String,
    /// Stereo interleaved samples recorded so far.
    buf: Arc<Mutex<Vec<f32>>>,
    /// Keep samples while the transport records.
    armed: Arc<AtomicBool>,
    /// Loudest input sample since the screen last looked (f32 bits).
    pub level: Arc<AtomicU32>,
}

impl Capture {
    pub fn start(shared: Arc<Shared>) -> Result<Capture, String> {
        let host = cpal::default_host();
        let device = host.default_input_device().ok_or("no microphone or audio input found")?;
        let name = device.name().unwrap_or_else(|_| "input".into());
        let supported = device.default_input_config().map_err(|e| e.to_string())?;
        let fmt = supported.sample_format();
        let config: cpal::StreamConfig = supported.config();
        let sr = config.sample_rate.0;
        let buf = Arc::new(Mutex::new(Vec::<f32>::new()));
        let armed = Arc::new(AtomicBool::new(false));
        let level = Arc::new(AtomicU32::new(0));
        let ctx = Ctx { shared, buf: buf.clone(), armed: armed.clone(), level: level.clone(), channels: config.channels as usize };
        let stream = match fmt {
            cpal::SampleFormat::F32 => build::<f32>(&device, &config, ctx),
            cpal::SampleFormat::I16 => build::<i16>(&device, &config, ctx),
            cpal::SampleFormat::U16 => build::<u16>(&device, &config, ctx),
            cpal::SampleFormat::I32 => build::<i32>(&device, &config, ctx),
            other => Err(format!("unsupported input format {other:?}")),
        }?;
        stream.play().map_err(|e| e.to_string())?;
        Ok(Capture { _stream: stream, sr, device: name, buf, armed, level })
    }

    /// Start keeping samples (they're stored only while the transport records).
    pub fn arm(&self) {
        self.buf.lock().unwrap_or_else(|e| e.into_inner()).clear();
        self.armed.store(true, Ordering::Relaxed);
    }

    /// Stop keeping samples and hand over what was recorded.
    pub fn take(&self) -> Vec<f32> {
        self.armed.store(false, Ordering::Relaxed);
        std::mem::take(&mut *self.buf.lock().unwrap_or_else(|e| e.into_inner()))
    }

    /// Input level for a meter (resets it).
    pub fn read_level(&self) -> f32 {
        f32::from_bits(self.level.swap(0, Ordering::Relaxed))
    }
}

struct Ctx {
    shared: Arc<Shared>,
    buf: Arc<Mutex<Vec<f32>>>,
    armed: Arc<AtomicBool>,
    level: Arc<AtomicU32>,
    channels: usize,
}

fn build<T>(device: &cpal::Device, config: &cpal::StreamConfig, c: Ctx) -> Result<cpal::Stream, String>
where
    T: SizedSample,
    f32: FromSample<T>,
{
    let ch = c.channels.max(1);
    device
        .build_input_stream(
            config,
            move |data: &[T], _: &cpal::InputCallbackInfo| {
                let mut peak = 0.0f32;
                for x in data {
                    peak = peak.max(<f32 as FromSample<T>>::from_sample_(*x).abs());
                }
                let prev = f32::from_bits(c.level.load(Ordering::Relaxed));
                if peak > prev {
                    c.level.store(peak.to_bits(), Ordering::Relaxed);
                }
                if !c.armed.load(Ordering::Relaxed) || c.shared.transport_state() != TState::Recording {
                    return;
                }
                if let Ok(mut b) = c.buf.lock() {
                    for f in data.chunks(ch) {
                        let l: f32 = <f32 as FromSample<T>>::from_sample_(f[0]);
                        let r: f32 = if ch > 1 { <f32 as FromSample<T>>::from_sample_(f[1]) } else { l };
                        b.push(l);
                        b.push(r);
                    }
                }
            },
            |e| eprintln!("input error: {e}"),
            None,
        )
        .map_err(|e| e.to_string())
}
