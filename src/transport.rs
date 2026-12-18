//! The recorder and player that run inside the audio thread: count-in, metronome,
//! sample-accurate playback of tracks (synth tracks through their own engines, audio clips),
//! a mixer (volume, pan, meters), recording of everything played, and loops with overdub.
use crate::dsp::engine::{Engine, Ev};
use crate::dsp::mixfx::{FxChain, FxSlot, ScaleMask};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Arc;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum TState {
    #[default]
    Stopped,
    CountIn,
    Recording,
    Playing,
}

impl TState {
    pub fn code(self) -> u32 {
        self as u32
    }
    pub fn from_code(c: u32) -> TState {
        match c {
            1 => TState::CountIn,
            2 => TState::Recording,
            3 => TState::Playing,
            _ => TState::Stopped,
        }
    }
}

/// A piece of recorded or imported audio placed on the timeline.
pub struct AudioRt {
    /// Where it starts on the timeline (samples).
    pub start: u64,
    /// Stereo, interleaved, at the output sample rate.
    pub data: Arc<Vec<f32>>,
    /// First frame of `data` that is played.
    pub from: u64,
    /// Frames played.
    pub len: u64,
    pub gain: f32,
}

pub enum Src {
    /// A synth with its own sound, playing `events`.
    Synth(Box<Engine>),
    /// Audio clips, sorted by start.
    Audio(Vec<AudioRt>),
}

/// One track (or recorded layer) being played, with its own sound, volume and pan.
pub struct LayerPlay {
    pub src: Src,
    pub events: Vec<(u64, Ev)>,
    pub gain: f32,
    /// -1 (left) .. 1 (right).
    pub pan: f32,
    /// Loudest sample since the screen last looked (f32 bits).
    pub meter: Option<Arc<AtomicU32>>,
    /// Insert effects (before the fader).
    pub chain: FxChain,
    /// Level sent to each return bus (after the fader).
    pub sends: Vec<f32>,
    idx: usize,
    sounding: Vec<u8>,
    bl: Vec<f32>,
    br: Vec<f32>,
}

impl LayerPlay {
    pub fn new(engine: Engine, events: Vec<(u64, Ev)>, gain: f32) -> LayerPlay {
        LayerPlay::with_src(Src::Synth(Box::new(engine)), events, gain)
    }

    pub fn audio(mut clips: Vec<AudioRt>, gain: f32) -> LayerPlay {
        clips.sort_by_key(|c| c.start);
        LayerPlay::with_src(Src::Audio(clips), vec![], gain)
    }

    fn with_src(src: Src, events: Vec<(u64, Ev)>, gain: f32) -> LayerPlay {
        LayerPlay { src, events, gain, pan: 0.0, meter: None, chain: FxChain::default(), sends: vec![], idx: 0, sounding: vec![], bl: vec![0.0; 4096], br: vec![0.0; 4096] }
    }

    pub fn with_pan(mut self, pan: f32) -> Self {
        self.pan = pan.clamp(-1.0, 1.0);
        self
    }

    pub fn with_meter(mut self, m: Arc<AtomicU32>) -> Self {
        self.meter = Some(m);
        self
    }

    pub fn with_fx(mut self, chain: FxChain, sends: Vec<f32>) -> Self {
        self.chain = chain;
        self.sends = sends;
        self
    }

    /// Start playing from `pos`: events before it are skipped, not played.
    fn seek(&mut self, pos: u64) {
        self.idx = self.events.partition_point(|e| e.0 < pos);
    }

    fn fire_due(&mut self, pos: u64) {
        let Src::Synth(engine) = &mut self.src else { return };
        while self.idx < self.events.len() && self.events[self.idx].0 <= pos {
            let ev = self.events[self.idx].1;
            match ev {
                Ev::NoteOn(n, v) if v > 0.0 => {
                    if !self.sounding.contains(&n) {
                        self.sounding.push(n);
                    }
                }
                Ev::NoteOn(n, _) | Ev::NoteOff(n) => self.sounding.retain(|x| *x != n),
                Ev::AllOff => self.sounding.clear(),
                _ => {}
            }
            engine.handle(ev);
            self.idx += 1;
        }
    }

    fn next_time(&self) -> u64 {
        self.events.get(self.idx).map(|e| e.0).unwrap_or(u64::MAX)
    }

    fn release(&mut self) {
        if let Src::Synth(engine) = &mut self.src {
            for n in std::mem::take(&mut self.sounding) {
                engine.handle(Ev::NoteOff(n));
            }
        }
    }

    /// Render `l.len()` samples starting at timeline position `pos` and add them to the output.
    /// `playing` is false after a stop (synths ring out, audio clips are silent).
    /// `buses` are the return buses (their buffers cover the whole audio block; this part
    /// starts at `off` in them); `bpm` is for tempo-synced effects.
    #[allow(clippy::too_many_arguments)]
    fn render_add(&mut self, l: &mut [f32], r: &mut [f32], pos: u64, playing: bool, buses: &mut [ReturnPlay], off: usize, bpm: f32) {
        let n = l.len();
        if self.bl.len() < n {
            self.bl.resize(n, 0.0);
            self.br.resize(n, 0.0);
        }
        match &mut self.src {
            Src::Synth(engine) => engine.render(&mut self.bl[..n], &mut self.br[..n]),
            Src::Audio(clips) => {
                self.bl[..n].fill(0.0);
                self.br[..n].fill(0.0);
                if playing {
                    let end = pos + n as u64;
                    for c in clips.iter() {
                        if c.start >= end {
                            break;
                        }
                        let c_end = c.start + c.len;
                        if c_end <= pos {
                            continue;
                        }
                        let a = c.start.max(pos);
                        let b = c_end.min(end);
                        for t in a..b {
                            let f = (c.from + t - c.start) as usize;
                            if 2 * f + 1 >= c.data.len() {
                                break;
                            }
                            let i = (t - pos) as usize;
                            self.bl[i] += c.data[2 * f] * c.gain;
                            self.br[i] += c.data[2 * f + 1] * c.gain;
                        }
                    }
                }
            }
        }
        let sending = self.sends.iter().any(|s| *s > 0.0);
        if self.gain > 0.0 || sending {
            self.chain.process(&mut self.bl[..n], &mut self.br[..n], bpm);
        }
        if sending {
            for (k, bus) in buses.iter_mut().enumerate() {
                let s = self.sends.get(k).copied().unwrap_or(0.0) * self.gain;
                if s <= 0.0 || bus.l.len() < off + n {
                    continue;
                }
                for i in 0..n {
                    bus.l[off + i] += self.bl[i] * s;
                    bus.r[off + i] += self.br[i] * s;
                }
            }
        }
        let gl = self.gain * (1.0 - self.pan).min(1.0);
        let gr = self.gain * (1.0 + self.pan).min(1.0);
        let mut peak = 0.0f32;
        for i in 0..n {
            let a = self.bl[i] * gl;
            let b = self.br[i] * gr;
            l[i] += a;
            r[i] += b;
            peak = peak.max(a.abs()).max(b.abs());
        }
        if let Some(m) = &self.meter {
            let prev = f32::from_bits(m.load(Ordering::Relaxed));
            if peak > prev {
                m.store(peak.to_bits(), Ordering::Relaxed);
            }
        }
    }
}

/// A return bus while playing: what the tracks sent in this block, and its effects.
pub struct ReturnPlay {
    pub chain: FxChain,
    pub gain: f32,
    pub l: Vec<f32>,
    pub r: Vec<f32>,
}

impl ReturnPlay {
    pub fn new(chain: FxChain, gain: f32) -> ReturnPlay {
        ReturnPlay { chain, gain, l: vec![0.0; 4096], r: vec![0.0; 4096] }
    }
}

/// Where playback starts, loops and ends (samples on the timeline).
#[derive(Clone, Copy, Default, Debug)]
pub struct Range {
    pub start: u64,
    /// Loop from .0 to .1 (end not included).
    pub looped: Option<(u64, u64)>,
    /// Playing (not recording) stops here when not looping; 0 = never.
    pub end: u64,
}

pub struct Transport {
    pub state: TState,
    /// Samples on the timeline.
    pub pos: u64,
    pub count_left: u64,
    pub count_total: u64,
    pub bpm: f32,
    pub sr: f32,
    pub metronome: bool,
    pub loop_start: u64,
    /// 0 = no loop.
    pub loop_end: u64,
    pub end: u64,
    /// Everything that comes out (tracks and the live synth) is scaled by this.
    pub master: f32,
    pub master_meter: Option<Arc<AtomicU32>>,
    /// Tracks or recorded layers being played, each with its own sound.
    pub layers: Vec<LayerPlay>,
    /// Studio return buses and the master's effects (empty outside the Studio).
    pub returns: Vec<ReturnPlay>,
    pub master_chain: FxChain,
    /// After a stop, synth layers keep sounding this many samples (release and effect tails).
    tail_left: u64,
    /// Events of the part being recorded, from earlier loop passes (played with the live sound).
    pub play: Vec<(u64, Ev)>,
    pub play_idx: usize,
    /// Events recorded in the current pass.
    pub rec: Vec<(u64, Ev)>,
    /// Events recorded in earlier loop passes (also copied into `play`).
    pub rec_done: Vec<(u64, Ev)>,
    rec_held: Vec<u8>,
    sounding: Vec<u8>,
    pub passes: u32,
    /// Where recording began (after the count-in).
    pub rec_start: u64,
}

impl Default for Transport {
    fn default() -> Self {
        Transport {
            state: TState::Stopped,
            pos: 0,
            count_left: 0,
            count_total: 0,
            bpm: 120.0,
            sr: 0.0,
            metronome: false,
            loop_start: 0,
            loop_end: 0,
            end: 0,
            master: 1.0,
            master_meter: None,
            layers: vec![],
            returns: vec![],
            master_chain: FxChain::default(),
            tail_left: 0,
            play: vec![],
            play_idx: 0,
            rec: vec![],
            rec_done: vec![],
            rec_held: vec![],
            sounding: vec![],
            passes: 0,
            rec_start: 0,
        }
    }
}

/// What a recording produced.
pub struct Recorded {
    /// Events with their timeline positions.
    pub events: Vec<(u64, Ev)>,
    /// Where recording began and where it was stopped (samples).
    pub start_pos: u64,
    pub stop_pos: u64,
    /// Loop passes completed.
    pub passes: u32,
}

impl Transport {
    pub fn beat_len(&self) -> f64 {
        60.0 * self.sr as f64 / self.bpm.max(1.0) as f64
    }

    pub fn start_play(&mut self, sr: f32, bpm: f32, layers: Vec<LayerPlay>, range: Range, metronome: bool) {
        self.reset(sr, bpm, metronome, range);
        self.layers = layers;
        for lp in &mut self.layers {
            lp.seek(range.start);
        }
        self.state = TState::Playing;
    }

    /// Start recording. `layers` are played along (overdub); `count_in` is in samples (0 = none).
    pub fn start_record(&mut self, sr: f32, bpm: f32, layers: Vec<LayerPlay>, range: Range, count_in: u64, metronome: bool) {
        self.reset(sr, bpm, metronome, range);
        self.layers = layers;
        for lp in &mut self.layers {
            lp.seek(range.start);
        }
        self.end = 0;
        self.count_total = count_in;
        self.count_left = count_in;
        self.rec_start = range.start;
        self.state = if count_in > 0 { TState::CountIn } else { TState::Recording };
    }

    /// The Studio's return buses and master effects (call after `start_play`/`start_record`).
    pub fn set_bus(&mut self, returns: Vec<ReturnPlay>, master: FxChain) {
        self.returns = returns;
        self.master_chain = master;
    }

    /// Bring a playing track's effects and sends in line with the project (values, on/off,
    /// added or removed effects).
    pub fn sync_track_fx(&mut self, i: usize, fx: &[FxSlot], sends: &[f32], key: Option<ScaleMask>) {
        if let Some(l) = self.layers.get_mut(i) {
            l.chain.sync(fx, key);
            l.sends.clear();
            l.sends.extend_from_slice(sends);
        }
    }

    pub fn sync_return(&mut self, k: usize, fx: &[FxSlot], gain: f32, key: Option<ScaleMask>) {
        if let Some(b) = self.returns.get_mut(k) {
            b.chain.sync(fx, key);
            b.gain = gain.max(0.0);
        }
    }

    pub fn sync_master_fx(&mut self, fx: &[FxSlot], key: Option<ScaleMask>) {
        self.master_chain.sync(fx, key);
    }

    fn reset(&mut self, sr: f32, bpm: f32, metronome: bool, range: Range) {
        self.returns.clear();
        self.master_chain = FxChain::default();
        self.sr = sr;
        self.bpm = bpm;
        self.metronome = metronome;
        self.pos = range.start;
        // old layer engines are dropped here, on the screen's thread, never in the audio thread
        self.layers.clear();
        self.tail_left = 0;
        self.play.clear();
        self.play_idx = 0;
        self.rec.clear();
        self.rec_done.clear();
        self.rec_held.clear();
        self.sounding.clear();
        self.passes = 0;
        let (ls, le) = range.looped.filter(|(a, b)| b > a).unwrap_or((0, 0));
        self.loop_start = ls;
        self.loop_end = le;
        if le > 0 && !(ls..le).contains(&self.pos) {
            self.pos = ls;
        }
        self.end = range.end;
        self.count_left = 0;
        self.count_total = 0;
    }

    /// Give a playing synth track a new sound (heard at once, without stopping).
    pub fn set_layer_patch(&mut self, i: usize, patch: crate::patch::Patch) {
        if let Some(LayerPlay { src: Src::Synth(engine), .. }) = self.layers.get_mut(i) {
            engine.set_patch(patch);
        }
    }

    /// Change a playing layer's volume and pan (mixer moves apply at once).
    pub fn set_mix(&mut self, i: usize, gain: f32, pan: f32) {
        if let Some(l) = self.layers.get_mut(i) {
            l.gain = gain.max(0.0);
            l.pan = pan.clamp(-1.0, 1.0);
        }
    }

    /// Stop. Returns the notes still sounding from playback (to be released) and, when it
    /// was recording, everything recorded.
    pub fn stop(&mut self) -> (Vec<u8>, Option<Recorded>) {
        let release = std::mem::take(&mut self.sounding);
        for lp in &mut self.layers {
            lp.release();
        }
        self.tail_left = (crate::export::MAX_TAIL_SECONDS * self.sr.max(1.0)) as u64;
        let rec = if self.state == TState::Recording {
            let pos = self.pos;
            for n in std::mem::take(&mut self.rec_held) {
                self.rec.push((pos, Ev::NoteOff(n)));
            }
            let mut events = std::mem::take(&mut self.rec_done);
            events.append(&mut self.rec);
            events.sort_by_key(|e| e.0);
            Some(Recorded { events, start_pos: self.rec_start, stop_pos: pos, passes: self.passes })
        } else {
            None
        };
        self.state = TState::Stopped;
        self.count_left = 0;
        (release, rec)
    }

    fn record(&mut self, ev: Ev) {
        match ev {
            Ev::NoteOn(n, v) if v > 0.0 => {
                if !self.rec_held.contains(&n) {
                    self.rec_held.push(n);
                }
            }
            Ev::NoteOn(n, _) | Ev::NoteOff(n) => self.rec_held.retain(|x| *x != n),
            Ev::AllOff => self.rec_held.clear(),
            _ => {}
        }
        self.rec.push((self.pos, ev));
    }

    fn fire(&mut self, engine: &mut Engine, ev: Ev) {
        match ev {
            Ev::NoteOn(n, v) if v > 0.0 => {
                if !self.sounding.contains(&n) {
                    self.sounding.push(n);
                }
            }
            Ev::NoteOn(n, _) | Ev::NoteOff(n) => self.sounding.retain(|x| *x != n),
            Ev::AllOff => self.sounding.clear(),
            _ => {}
        }
        engine.handle(ev);
    }

    fn release_all(&mut self, engine: &mut Engine) {
        for n in std::mem::take(&mut self.sounding) {
            engine.handle(Ev::NoteOff(n));
        }
    }

    /// End of a loop pass: close held notes, make this pass audible from now on, start over.
    fn wrap(&mut self, engine: &mut Engine) {
        self.release_all(engine);
        let (ls, le) = (self.loop_start, self.loop_end);
        for lp in &mut self.layers {
            lp.release();
            lp.seek(ls);
        }
        if self.state == TState::Recording {
            let end = le.saturating_sub(1);
            for n in std::mem::take(&mut self.rec_held) {
                self.rec.push((end, Ev::NoteOff(n)));
            }
            let pass = std::mem::take(&mut self.rec);
            self.play.extend_from_slice(&pass);
            self.play.sort_by_key(|e| e.0);
            self.rec_done.extend(pass);
        }
        self.pos = ls + (self.pos - le);
        self.play_idx = self.play.partition_point(|e| e.0 < self.pos);
        self.passes += 1;
    }
}

/// Metronome click: a short sine burst on every beat, higher on the first beat of the bar.
fn click(l: &mut [f32], r: &mut [f32], start_pos: u64, beat_len: f64, sr: f32) {
    let clen = (sr * 0.035) as f64;
    for i in 0..l.len() {
        let p = (start_pos + i as u64) as f64;
        let beat = (p / beat_len).floor();
        let ph = p - beat * beat_len;
        if ph < clen {
            let first = (beat as i64).rem_euclid(crate::record::BEATS_PER_BAR as i64) == 0;
            let (f, a) = if first { (1760.0, 0.32) } else { (1175.0, 0.22) };
            let env = (1.0 - ph / clen).powi(3);
            let s = ((2.0 * std::f64::consts::PI * f * ph / sr as f64).sin() * env * a) as f32;
            l[i] += s;
            r[i] += s;
        }
    }
}

/// Run one audio block: input events, playback, recording, metronome and rendering.
pub fn run_transport(t: &mut Transport, engine: &mut Engine, inputs: Vec<Ev>, l: &mut [f32], r: &mut [f32], sr: f32) {
    for e in inputs {
        engine.handle(e);
        if t.state == TState::Recording {
            t.record(e);
        }
    }
    if t.sr <= 0.0 {
        t.sr = sr;
    }
    let frames = l.len();
    // the Studio's buses run while playing and while effect tails ring out
    let bus_on = t.state != TState::Stopped || t.tail_left > 0;
    if bus_on {
        for b in &mut t.returns {
            if b.l.len() < frames {
                b.l.resize(frames, 0.0);
                b.r.resize(frames, 0.0);
            }
            b.l[..frames].fill(0.0);
            b.r[..frames].fill(0.0);
        }
    }
    let bpm = t.bpm;
    let mut done = 0usize;
    while done < frames {
        match t.state {
            TState::Stopped => {
                engine.render(&mut l[done..], &mut r[done..]);
                if t.tail_left > 0 {
                    let pos = t.pos;
                    for lp in t.layers.iter_mut() {
                        lp.render_add(&mut l[done..], &mut r[done..], pos, false, &mut t.returns, done, bpm);
                    }
                    t.tail_left = t.tail_left.saturating_sub((frames - done) as u64);
                }
                break;
            }
            TState::CountIn => {
                let n = ((frames - done) as u64).min(t.count_left).max(1) as usize;
                let n = n.min(frames - done);
                engine.render(&mut l[done..done + n], &mut r[done..done + n]);
                let cpos = t.count_total - t.count_left;
                click(&mut l[done..done + n], &mut r[done..done + n], cpos, t.beat_len(), t.sr);
                t.count_left = t.count_left.saturating_sub(n as u64);
                done += n;
                if t.count_left == 0 {
                    t.state = TState::Recording;
                    t.pos = t.rec_start;
                    t.play_idx = t.play.partition_point(|e| e.0 < t.pos);
                }
            }
            TState::Recording | TState::Playing => {
                while t.play_idx < t.play.len() && t.play[t.play_idx].0 <= t.pos {
                    let ev = t.play[t.play_idx].1;
                    t.fire(engine, ev);
                    t.play_idx += 1;
                }
                let pos = t.pos;
                for lp in &mut t.layers {
                    lp.fire_due(pos);
                }
                if t.state == TState::Playing && t.loop_end == 0 && t.end > 0 && t.pos >= t.end {
                    t.release_all(engine);
                    for lp in &mut t.layers {
                        lp.release();
                    }
                    t.tail_left = (crate::export::MAX_TAIL_SECONDS * t.sr.max(1.0)) as u64;
                    t.state = TState::Stopped;
                    continue;
                }
                let mut next = u64::MAX;
                if t.play_idx < t.play.len() {
                    next = t.play[t.play_idx].0;
                }
                for lp in &t.layers {
                    next = next.min(lp.next_time());
                }
                if t.loop_end > 0 {
                    next = next.min(t.loop_end);
                } else if t.state == TState::Playing && t.end > 0 {
                    next = next.min(t.end);
                }
                let n = ((frames - done) as u64).min(next.saturating_sub(t.pos)).max(1) as usize;
                let n = n.min(frames - done);
                engine.render(&mut l[done..done + n], &mut r[done..done + n]);
                for lp in t.layers.iter_mut() {
                    lp.render_add(&mut l[done..done + n], &mut r[done..done + n], pos, true, &mut t.returns, done, bpm);
                }
                if t.metronome {
                    click(&mut l[done..done + n], &mut r[done..done + n], t.pos, t.beat_len(), t.sr);
                }
                t.pos += n as u64;
                done += n;
                if t.loop_end > 0 && t.pos >= t.loop_end {
                    t.wrap(engine);
                }
            }
        }
    }
    if bus_on {
        for b in &mut t.returns {
            b.chain.process(&mut b.l[..frames], &mut b.r[..frames], bpm);
            if b.gain > 0.0 {
                for i in 0..frames {
                    l[i] += b.l[i] * b.gain;
                    r[i] += b.r[i] * b.gain;
                }
            }
        }
        t.master_chain.process(l, r, bpm);
    }
    if t.master != 1.0 || t.master_meter.is_some() {
        let g = t.master.max(0.0);
        let mut peak = 0.0f32;
        for i in 0..frames {
            l[i] *= g;
            r[i] *= g;
            peak = peak.max(l[i].abs()).max(r[i].abs());
        }
        if let Some(m) = &t.master_meter {
            let prev = f32::from_bits(m.load(Ordering::Relaxed));
            if peak > prev {
                m.store(peak.to_bits(), Ordering::Relaxed);
            }
        }
    }
}
