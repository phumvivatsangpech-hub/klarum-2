//! Reading audio files (WAV, MP3, FLAC, OGG Vorbis, M4A/AAC), changing their sample rate,
//! writing the WAV files a project keeps, and waveform overviews.
use std::path::Path;

/// Stereo audio: interleaved left/right samples.
#[derive(Clone)]
pub struct Audio {
    pub sr: u32,
    pub data: Vec<f32>,
}

impl Audio {
    pub fn frames(&self) -> usize {
        self.data.len() / 2
    }
    pub fn seconds(&self) -> f32 {
        self.frames() as f32 / self.sr.max(1) as f32
    }
}

/// Longest audio accepted (memory on phones).
pub const MAX_SECONDS: u32 = 20 * 60;

pub const EXTENSIONS: [&str; 9] = ["wav", "mp3", "flac", "ogg", "oga", "m4a", "aac", "mp4", "aif"];

pub fn is_audio_file(p: &Path) -> bool {
    p.extension().map(|e| EXTENSIONS.iter().any(|x| e.eq_ignore_ascii_case(x))).unwrap_or(false)
}

/// Decode a whole file to stereo f32 at its own sample rate.
pub fn decode(path: &Path) -> Result<Audio, String> {
    use symphonia::core::audio::SampleBuffer;
    use symphonia::core::codecs::{DecoderOptions, CODEC_TYPE_NULL};
    use symphonia::core::errors::Error;
    use symphonia::core::formats::FormatOptions;
    use symphonia::core::io::MediaSourceStream;
    use symphonia::core::meta::MetadataOptions;
    use symphonia::core::probe::Hint;

    let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
    let mss = MediaSourceStream::new(Box::new(file), Default::default());
    let mut hint = Hint::new();
    if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
        hint.with_extension(ext);
    }
    let probed = symphonia::default::get_probe()
        .format(&hint, mss, &FormatOptions::default(), &MetadataOptions::default())
        .map_err(|e| format!("this file type can't be read ({e})"))?;
    let mut format = probed.format;
    let track = format.tracks().iter().find(|t| t.codec_params.codec != CODEC_TYPE_NULL).ok_or("no audio in this file")?;
    let track_id = track.id;
    let sr = track.codec_params.sample_rate.unwrap_or(44100);
    let mut decoder = symphonia::default::get_codecs()
        .make(&track.codec_params, &DecoderOptions::default())
        .map_err(|e| format!("this audio format can't be read ({e})"))?;
    let max = MAX_SECONDS as usize * sr as usize * 2;
    let mut out: Vec<f32> = Vec::new();
    let mut sb: Option<SampleBuffer<f32>> = None;
    loop {
        let packet = match format.next_packet() {
            Ok(p) => p,
            Err(Error::IoError(e)) if e.kind() == std::io::ErrorKind::UnexpectedEof => break,
            Err(Error::ResetRequired) => break,
            Err(e) => {
                if out.is_empty() {
                    return Err(e.to_string());
                }
                break;
            }
        };
        if packet.track_id() != track_id {
            continue;
        }
        match decoder.decode(&packet) {
            Ok(buf) => {
                let spec = *buf.spec();
                let ch = spec.channels.count().max(1);
                let need = buf.capacity() as u64;
                if sb.as_ref().map(|b| b.capacity() < need as usize * ch).unwrap_or(true) {
                    sb = Some(SampleBuffer::<f32>::new(need, spec));
                }
                let b = sb.as_mut().unwrap();
                b.copy_interleaved_ref(buf);
                for f in b.samples().chunks(ch) {
                    let l = f[0];
                    let r = if ch > 1 { f[1] } else { l };
                    out.push(l);
                    out.push(r);
                }
                if out.len() > max {
                    out.truncate(max);
                    break;
                }
            }
            Err(Error::DecodeError(_)) => continue,
            Err(e) => {
                if out.is_empty() {
                    return Err(e.to_string());
                }
                break;
            }
        }
    }
    if out.is_empty() {
        return Err("the file has no sound in it".into());
    }
    Ok(Audio { sr, data: out })
}

/// Change the sample rate (linear interpolation; fine for placing clips on a timeline).
pub fn resample(a: &Audio, to: u32) -> Vec<f32> {
    if a.sr == to || to == 0 {
        return a.data.clone();
    }
    let n_in = a.frames();
    let ratio = a.sr as f64 / to as f64;
    let n_out = ((n_in as f64) / ratio).floor() as usize;
    let mut out = Vec::with_capacity(n_out * 2);
    for i in 0..n_out {
        let x = i as f64 * ratio;
        let k = x.floor() as usize;
        let f = (x - k as f64) as f32;
        let k1 = (k + 1).min(n_in - 1);
        for c in 0..2 {
            let a0 = a.data[2 * k + c];
            let a1 = a.data[2 * k1 + c];
            out.push(a0 + (a1 - a0) * f);
        }
    }
    out
}

/// Save audio as a 32-bit float WAV file (lossless; read back with `decode`).
pub fn write_wav(path: &Path, a: &Audio) -> Result<(), String> {
    let n = a.frames();
    let mut l = Vec::with_capacity(n);
    let mut r = Vec::with_capacity(n);
    for f in a.data.chunks(2) {
        l.push(f[0]);
        r.push(*f.get(1).unwrap_or(&f[0]));
    }
    if let Some(d) = path.parent() {
        std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
    }
    std::fs::write(path, crate::export::wav(&l, &r, a.sr, crate::export::WavBits::F32)).map_err(|e| e.to_string())
}

/// Loudest sample of each block of `step` frames (for drawing waveforms).
pub fn peaks(data: &[f32], step: usize) -> Vec<f32> {
    let step = step.max(1);
    data.chunks(step * 2).map(|c| c.iter().fold(0.0f32, |m, x| m.max(x.abs()))).collect()
}
