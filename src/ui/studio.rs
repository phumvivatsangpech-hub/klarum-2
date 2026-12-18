//! STUDIO page: a multitrack workspace. Instrument tracks (each with its own synth sound and
//! MIDI clips) and audio tracks (microphone recordings and imported files), a timeline with a
//! loop region, a mixer (volume, pan, mute, solo, meters, plug-in slots for later), recording
//! on top of what is there, and export of the mix.
use super::pianoroll::PianoRoll;
use super::*;
use crate::audiofile;
use crate::capture::Capture;
use crate::dsp::engine::Engine;
use crate::export::{self, Format, Job, WavBits};
use crate::project::{self, AudioClip, MidiClip, Project, TrackKind};
use crate::record::{self, Grid, TimedEv, PPQ};
use crate::transport::{AudioRt, LayerPlay, Range, ReturnPlay, TState};
use crate::dsp::mixfx::{FxChain, FxSlot, MixFx, ScaleMask, MAX_FX};
use std::sync::atomic::AtomicU32;
use std::sync::Mutex;

/// Track colours: muted, so the amber accent and the record red still stand out.
pub const TRACK_COLORS: [Color32; 8] = [
    Color32::from_rgb(0x4f, 0x9c, 0xc4),
    Color32::from_rgb(0xc9, 0x7a, 0xa0),
    Color32::from_rgb(0x9a, 0xa4, 0x52),
    Color32::from_rgb(0x8c, 0x7c, 0xc8),
    Color32::from_rgb(0x4f, 0xb0, 0x9c),
    Color32::from_rgb(0xc8, 0x84, 0x5a),
    Color32::from_rgb(0x7a, 0x9c, 0xd8),
    Color32::from_rgb(0xb8, 0x6a, 0x6a),
];
const REC: Color32 = Color32::from_rgb(0xd8, 0x43, 0x2e);
const ROW_H: f32 = 84.0;
const HEAD_W: f32 = 236.0;
const RULER_H: f32 = 28.0;

pub fn track_color(c: u8) -> Color32 {
    TRACK_COLORS[c as usize % TRACK_COLORS.len()]
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ClipRef {
    Midi(usize),
    Audio(usize),
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum View {
    Arrange,
    Mixer,
    PianoRoll,
}

#[derive(Clone, Copy)]
enum ADrag {
    #[allow(dead_code)]
    Move { ti: usize, clip: ClipRef, grab: i64, moved: bool },
    Resize { ti: usize, clip: ClipRef },
    Playhead,
    Loop { from: u32 },
    Pan { scroll: f32, x: f32, sy: f32, y: f32 },
    /// Two fingers: zoom and scroll; the pointer is ignored until they're lifted.
    Pinch,
}

/// Decoded audio of a project file, at the output sample rate, with a waveform overview.
pub struct CachedAudio {
    pub data: Arc<Vec<f32>>,
    #[allow(dead_code)]
    pub sr: u32,
    /// Loudest sample per 1/100 s.
    pub peaks: Vec<f32>,
    pub seconds: f32,
}

type ImportResult = Vec<Result<(String, String, f32), String>>;

pub struct StudioUi {
    pub proj: Option<Project>,
    list: Vec<(PathBuf, String, u64)>,
    list_loaded: bool,
    pub view: View,
    pub sel_track: Option<usize>,
    pub sel_clip: Option<(usize, ClipRef)>,
    pub armed: Option<usize>,
    /// The synth's sound is the selected instrument track's sound (edits go to the track).
    pub linked: Option<usize>,
    /// Pixels per beat.
    pub zoom: f32,
    /// Left edge of the timeline, ticks.
    pub scroll_x: f32,
    scroll_y: f32,
    pub snap: Option<Grid>,
    /// Where playing and recording start (ticks).
    pub playhead: u32,
    undo: Vec<Project>,
    redo: Vec<Project>,
    /// Unsaved changes, and the frame they were made in (saved shortly after).
    changed_at: Option<u64>,
    mix_changed: bool,
    meters: Vec<Arc<AtomicU32>>,
    meter_disp: Vec<f32>,
    master_meter: Arc<AtomicU32>,
    master_disp: f32,
    capture: Option<Capture>,
    capture_note: String,
    /// Recording was started from here (not the takes recorder): (bpm, sr, armed track, audio?).
    pub recording: Option<(f32, f32, usize, bool)>,
    /// Audio input delay to make up for, in milliseconds.
    pub latency_ms: f32,
    pub cache: HashMap<String, CachedAudio>,
    drag: Option<ADrag>,
    renaming: Option<String>,
    renaming_track: Option<(usize, String)>,
    confirm_delete_track: Option<usize>,
    confirm_delete_project: bool,
    show_export: bool,
    opts: export::Options,
    job: Option<Job>,
    importing: Option<Arc<Mutex<Option<ImportResult>>>>,
    import_track: Option<usize>,
    #[allow(dead_code)]
    audio_seen: u64,
    pub pr: PianoRoll,
    pub pending_take: Option<(usize, Vec<usize>)>,
    /// The effect whose panel is open in the mixer.
    fx_open: Option<(FxOwner, usize)>,
    pub bt: super::blobtune::BlobTuneLink,
}

impl Default for StudioUi {
    fn default() -> Self {
        StudioUi {
            proj: None,
            list: vec![],
            list_loaded: false,
            view: View::Arrange,
            sel_track: None,
            sel_clip: None,
            armed: None,
            linked: None,
            zoom: 48.0,
            scroll_x: 0.0,
            scroll_y: 0.0,
            snap: Some(Grid::Quarter),
            playhead: 0,
            undo: vec![],
            redo: vec![],
            changed_at: None,
            mix_changed: false,
            meters: vec![],
            meter_disp: vec![],
            master_meter: Arc::new(AtomicU32::new(0)),
            master_disp: 0.0,
            capture: None,
            capture_note: String::new(),
            recording: None,
            latency_ms: 0.0,
            cache: HashMap::new(),
            drag: None,
            renaming: None,
            renaming_track: None,
            confirm_delete_track: None,
            confirm_delete_project: false,
            show_export: false,
            opts: export::Options::default(),
            job: None,
            importing: None,
            import_track: None,
            audio_seen: 0,
            pr: PianoRoll::default(),
            pending_take: None,
            fx_open: None,
            bt: Default::default(),
        }
    }
}

impl StudioUi {
    pub(super) fn undo_empty(&self) -> bool {
        self.undo.is_empty()
    }
    pub(super) fn redo_empty(&self) -> bool {
        self.redo.is_empty()
    }
    pub fn px_per_tick(&self) -> f32 {
        self.zoom / PPQ as f32
    }

    pub fn snap_tick(&self, t: f32) -> u32 {
        let t = t.max(0.0);
        match self.snap {
            Some(g) => {
                let g = g.ticks() as f32;
                ((t / g).round() * g) as u32
            }
            None => t as u32,
        }
    }

    pub fn snap_floor(&self, t: f32) -> u32 {
        let t = t.max(0.0);
        match self.snap {
            Some(g) => {
                let g = g.ticks() as f32;
                ((t / g).floor() * g) as u32
            }
            None => t as u32,
        }
    }

    /// Remember the project before a change (for undo) and mark it to be saved.
    pub fn checkpoint(&mut self, p: &Project) {
        self.undo.push(p.clone());
        if self.undo.len() > 80 {
            self.undo.remove(0);
        }
        self.redo.clear();
    }

    pub fn touched(&mut self, frame: u64) {
        self.changed_at = Some(frame);
        self.mix_changed = true;
    }
}

fn now_secs() -> f64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0)
}

impl SynthApp {
    // ------------------------------------------------------------ project handling

    fn studio_root(&self) -> Option<PathBuf> {
        self.user_root.clone()
    }

    pub(super) fn refresh_project_list(&mut self) {
        self.studio.list = self.studio_root().map(|r| project::list(&r)).unwrap_or_default();
        self.studio.list_loaded = true;
    }

    pub(super) fn save_project_now(&mut self) {
        let Some(root) = self.studio_root() else { return };
        if let Some(p) = self.studio.proj.as_mut() {
            if let Err(e) = project::save(&root, p) {
                self.message = format!("Could not save the project: {e}");
            }
        }
        self.studio.changed_at = None;
    }

    pub(super) fn new_project(&mut self) {
        self.save_project_now();
        self.stop_if_studio();
        let n = {
            if !self.studio.list_loaded {
                self.refresh_project_list();
            }
            let mut k = 1;
            while self.studio.list.iter().any(|(_, name, _)| *name == format!("Project {k}")) {
                k += 1;
            }
            k
        };
        let mut p = Project { name: format!("Project {n}"), bpm: self.patch.global.bpm, ..Default::default() };
        let i = p.add_instrument(&self.patch.name, self.patch.clone());
        let _ = i;
        self.studio.proj = Some(p);
        self.reset_studio_state();
        self.save_project_now();
        self.refresh_project_list();
        self.select_track(0);
    }

    fn open_project(&mut self, dir: &std::path::Path) {
        self.save_project_now();
        self.stop_if_studio();
        match project::load(dir) {
            Ok(p) => {
                self.studio.proj = Some(p);
                self.reset_studio_state();
                self.load_project_audio();
                if let Some(bpm) = self.studio.proj.as_ref().map(|p| p.bpm) {
                    self.patch.global.bpm = bpm;
                    self.dirty = true;
                }
            }
            Err(e) => self.message = format!("Could not open the project: {e}"),
        }
    }

    fn reset_studio_state(&mut self) {
        let s = &mut self.studio;
        s.sel_track = None;
        s.sel_clip = None;
        s.armed = None;
        s.linked = None;
        s.undo.clear();
        s.redo.clear();
        s.scroll_x = 0.0;
        s.scroll_y = 0.0;
        s.playhead = 0;
        s.view = View::Arrange;
        s.cache.clear();
        s.confirm_delete_project = false;
        s.confirm_delete_track = None;
    }

    fn stop_if_studio(&mut self) {
        if self.shared.transport_state() != TState::Stopped {
            self.stop_transport();
        }
    }

    /// Decode every audio file the project uses (for playing and drawing).
    pub(super) fn load_project_audio(&mut self) {
        let sr = self.sample_rate_out();
        let Some(p) = &self.studio.proj else { return };
        let Some(dir) = p.audio_dir() else { return };
        let files: Vec<String> = p.tracks.iter().flat_map(|t| t.audio.iter().map(|c| c.file.clone())).collect();
        for f in files {
            if self.studio.cache.contains_key(&f) {
                continue;
            }
            if let Ok(a) = audiofile::decode(&dir.join(&f)) {
                self.studio.cache.insert(f, cache_entry(&a, sr));
            }
        }
    }

    pub(super) fn sample_rate_out(&self) -> u32 {
        let sr = self.shared.sample_rate.load(Ordering::Relaxed);
        if sr == 0 { 48000 } else { sr }
    }

    /// Select a track. An instrument track's sound goes onto the synth, and synth edits go
    /// back to the track while it stays selected.
    /// Index of the preset a sound came from (usize::MAX if none).
    pub(super) fn sound_index(&self, patch: &crate::patch::Patch) -> usize {
        self.presets.iter().position(|q| q.name == patch.name && q.category == patch.category).unwrap_or(usize::MAX)
    }

    /// Give instrument track `i` preset `k` as its sound (the synth follows the track).
    pub(super) fn set_track_sound(&mut self, i: usize, k: usize) {
        if let Some(p) = &self.studio.proj {
            self.studio.checkpoint(&p.clone());
        }
        self.select_track(i);
        self.load_preset(k);
        self.studio_sync_sound();
        if let Some(t) = self.studio.proj.as_ref().and_then(|p| p.tracks.get(i)) {
            self.message = format!("\"{}\" now plays {}.", t.name, t.patch.name);
        }
    }

    pub(super) fn select_track(&mut self, i: usize) {
        self.studio.sel_track = Some(i);
        let Some(p) = &self.studio.proj else { return };
        let Some(t) = p.tracks.get(i) else { return };
        if t.kind == TrackKind::Instrument {
            let mut patch = t.patch.clone();
            patch.global.bpm = p.bpm;
            self.patch = patch;
            self.dirty = true;
            self.studio.linked = Some(i);
        } else {
            self.studio.linked = None;
        }
    }

    /// Called each frame before the synth gets a changed sound: keep the linked track in step.
    pub(super) fn studio_sync_sound(&mut self) {
        if !self.dirty {
            return;
        }
        let (Some(i), Some(p)) = (self.studio.linked, self.studio.proj.as_mut()) else { return };
        let ntracks = p.tracks.len();
        let bpm = p.bpm;
        if let Some(t) = p.tracks.get_mut(i) {
            if t.kind == TrackKind::Instrument {
                let mut patch = self.patch.clone();
                patch.global.bpm = t.patch.global.bpm;
                if t.patch != patch {
                    t.patch = patch;
                    // heard at once if the project is playing
                    if self.shared.transport_state() != TState::Stopped {
                        let mut live = t.patch.clone();
                        live.global.bpm = bpm;
                        for o in &live.osc {
                            self.shared.bank.load(&o.table);
                        }
                        let mut tr = self.shared.transport.lock().unwrap_or_else(|e| e.into_inner());
                        if tr.layers.len() == ntracks {
                            tr.set_layer_patch(i, live);
                        }
                    }
                    if t.name.is_empty() {
                        t.name = self.patch.name.clone();
                    }
                    self.studio.changed_at = Some(self.frame);
                }
            }
        }
    }

    /// Save a little after the last change, so many quick edits make one write.
    pub(super) fn studio_autosave(&mut self) {
        if let Some(f) = self.studio.changed_at {
            if self.frame > f + 45 && self.studio.drag.is_none() && self.studio.pr.dragging() == false {
                self.save_project_now();
            }
        }
    }

    // ------------------------------------------------------------ playing and recording

    fn layer_for_track(&self, p: &Project, i: usize, sr: f32) -> LayerPlay {
        let t = &p.tracks[i];
        let gain = if p.audible(i) { t.volume } else { 0.0 };
        let meter = self.studio.meters.get(i).cloned();
        let lp = match t.kind {
            TrackKind::Instrument => {
                let bank = &self.shared.bank;
                for o in &t.patch.osc {
                    bank.load(&o.table);
                }
                let mut e = Engine::new(sr, bank.clone());
                let mut patch = t.patch.clone();
                patch.global.bpm = p.bpm;
                e.set_patch(patch);
                let ev = t.events().iter().map(|e| (record::ticks_to_samples(e.tick, p.bpm, sr), e.ev)).collect();
                LayerPlay::new(e, ev, gain)
            }
            TrackKind::Audio => {
                let clips = t
                    .audio
                    .iter()
                    .filter_map(|c| {
                        let a = self.studio.cache.get(&c.file)?;
                        let from = (c.offset.max(0.0) * sr) as u64;
                        let len = (c.length.max(0.0) * sr) as u64;
                        Some(AudioRt { start: record::ticks_to_samples(c.start, p.bpm, sr), data: a.data.clone(), from, len, gain: c.gain })
                    })
                    .collect();
                LayerPlay::audio(clips, gain)
            }
        };
        let lp = lp.with_pan(t.pan).with_fx(FxChain::new(&t.fx, sr, self.project_key()), t.sends.clone());
        match meter {
            Some(m) => lp.with_meter(m),
            None => lp,
        }
    }

    /// The key of the progression open on the CHORDS page, for Auto-Tune's "Project key".
    pub(super) fn project_key(&self) -> Option<ScaleMask> {
        let prog = self.chords.list.get(self.chords.cur)?;
        let (root, id) = prog.key_note()?;
        let mut m = 0u16;
        for pc in crate::progression::scale_pcs(root, id) {
            m |= 1 << pc.rem_euclid(12);
        }
        if m == 0 { None } else { Some(m) }
    }

    /// Return buses and master effects for playing `p`.
    fn studio_buses(&self, p: &Project, sr: f32) -> (Vec<ReturnPlay>, FxChain) {
        let key = self.project_key();
        let rets = p.returns.iter().map(|b| ReturnPlay::new(FxChain::new(&b.fx, sr, key), if b.mute { 0.0 } else { b.volume })).collect();
        (rets, FxChain::new(&p.master_fx, sr, key))
    }

    fn studio_range(&self, p: &Project, sr: f32, recording_audio: bool) -> Range {
        let start = record::ticks_to_samples(self.studio.playhead, p.bpm, sr);
        let looped = if p.loop_on && p.loop_end > p.loop_start && !recording_audio {
            Some((record::ticks_to_samples(p.loop_start, p.bpm, sr), record::ticks_to_samples(p.loop_end, p.bpm, sr)))
        } else {
            None
        };
        let end = record::ticks_to_samples(p.end(), p.bpm, sr) + (sr * 0.05) as u64;
        Range { start, looped, end }
    }

    pub(super) fn studio_play_toggle(&mut self) {
        match self.shared.transport_state() {
            TState::Stopped => self.studio_play(),
            _ => self.stop_transport(),
        }
    }

    fn studio_play(&mut self) {
        let sr = self.sample_rate();
        if sr <= 0.0 || self._audio.is_none() {
            self.message = "Playing needs a working sound output.".into();
            return;
        }
        let Some(p) = self.studio.proj.clone() else { return };
        self.ensure_meters(p.tracks.len());
        let layers: Vec<LayerPlay> = (0..p.tracks.len()).map(|i| self.layer_for_track(&p, i, sr)).collect();
        let range = self.studio_range(&p, sr, false);
        self.patch.global.bpm = p.bpm;
        self.patch.sanitize();
        self.shared.set_patch(&self.patch);
        self.dirty = false;
        let mut t = self.shared.transport.lock().unwrap_or_else(|e| e.into_inner());
        t.start_play(sr, p.bpm, layers, range, self.rec.metronome);
        let (rets, master) = self.studio_buses(&p, sr);
        t.set_bus(rets, master);
        t.master = p.master;
        t.master_meter = Some(self.studio.master_meter.clone());
    }

    pub(super) fn studio_rec_toggle(&mut self) {
        match self.shared.transport_state() {
            TState::Recording | TState::CountIn => self.stop_transport(),
            _ => self.studio_record(),
        }
    }

    fn studio_record(&mut self) {
        self.stop_if_studio();
        let sr = self.sample_rate();
        if sr <= 0.0 || self._audio.is_none() {
            self.message = "Recording needs a working sound output.".into();
            return;
        }
        if self.studio.proj.is_none() {
            self.new_project();
        }
        // the armed track, or the selected one, or a new instrument track
        let armed = {
            let p = self.studio.proj.as_mut().unwrap();
            match self.studio.armed.or(self.studio.sel_track).filter(|i| *i < p.tracks.len()) {
                Some(i) => i,
                None => p.add_instrument(&self.patch.name, self.patch.clone()),
            }
        };
        self.studio.armed = Some(armed);
        let p = self.studio.proj.clone().unwrap();
        let audio = p.tracks[armed].kind == TrackKind::Audio;
        if audio {
            if self.studio.capture.is_none() {
                self.start_capture();
            }
            match &self.studio.capture {
                Some(c) => c.arm(),
                None => {
                    self.message = format!("Can't record audio: {}", self.studio.capture_note);
                    return;
                }
            }
        } else if self.studio.linked != Some(armed) {
            self.select_track(armed);
        }
        self.ensure_meters(p.tracks.len());
        let layers: Vec<LayerPlay> = (0..p.tracks.len()).map(|i| self.layer_for_track(&p, i, sr)).collect();
        let range = self.studio_range(&p, sr, audio);
        let count = if self.rec.count_in { record::ticks_to_samples(record::ticks_per_bar(), p.bpm, sr) } else { 0 };
        self.patch.global.bpm = p.bpm;
        self.patch.sanitize();
        self.shared.set_patch(&self.patch);
        self.dirty = false;
        self.studio.recording = Some((p.bpm, sr, armed, audio));
        let mut t = self.shared.transport.lock().unwrap_or_else(|e| e.into_inner());
        t.start_record(sr, p.bpm, layers, range, count, self.rec.metronome);
        let (rets, master) = self.studio_buses(&p, sr);
        t.set_bus(rets, master);
        t.master = p.master;
        t.master_meter = Some(self.studio.master_meter.clone());
        drop(t);
        self.message = format!("Recording on \"{}\"...", p.tracks[armed].name);
    }

    /// What the transport recorded, for the Studio: a new clip on the armed track.
    pub(super) fn studio_finish(&mut self, rec: crate::transport::Recorded) {
        let Some((bpm, sr, ti, audio)) = self.studio.recording.take() else { return };
        let Some(mut p) = self.studio.proj.take() else { return };
        if ti >= p.tracks.len() {
            self.studio.proj = Some(p);
            return;
        }
        let start_tick = record::samples_to_ticks(rec.start_pos, bpm, sr);
        if audio {
            let samples = self.studio.capture.as_ref().map(|c| c.take()).unwrap_or_default();
            let csr = self.studio.capture.as_ref().map(|c| c.sr).unwrap_or(48000);
            // the input arrives late by the device's delay: drop that much from the start
            let skip = ((self.studio.latency_ms.max(0.0) / 1000.0) * csr as f32) as usize * 2;
            let data: Vec<f32> = samples.into_iter().skip(skip).collect();
            if data.len() < 2 * (csr as usize / 20) {
                self.message = "Nothing was recorded from the microphone.".into();
                self.studio.proj = Some(p);
                return;
            }
            let a = audiofile::Audio { sr: csr, data };
            self.studio.checkpoint(&p);
            match project::store_audio(&p, &format!("{} rec", p.tracks[ti].name), &a) {
                Ok(file) => {
                    let out_sr = self.sample_rate_out();
                    self.studio.cache.insert(file.clone(), cache_entry(&a, out_sr));
                    let clip = AudioClip { name: "Recording".into(), start: start_tick, file, offset: 0.0, length: a.seconds(), gain: 1.0, ..Default::default() };
                    p.tracks[ti].audio.push(clip);
                    let ci = p.tracks[ti].audio.len() - 1;
                    self.studio.sel_clip = Some((ti, ClipRef::Audio(ci)));
                    self.message = format!("Recorded {:.1} s of audio.", a.seconds());
                }
                Err(e) => self.message = format!("Could not keep the recording: {e}"),
            }
        } else {
            let has_notes = rec.events.iter().any(|(_, e)| matches!(e, Ev::NoteOn(_, v) if *v > 0.0));
            if !has_notes {
                self.message = "Nothing was played, so nothing was added.".into();
                self.studio.proj = Some(p);
                return;
            }
            let (clip_start, len) = if p.loop_on && p.loop_end > p.loop_start {
                (p.loop_start, p.loop_end - p.loop_start)
            } else {
                let stop = record::samples_to_ticks(rec.stop_pos, bpm, sr);
                let len = stop.saturating_sub(start_tick).max(1);
                // round the clip up to whole beats
                (start_tick, len.div_ceil(PPQ) * PPQ)
            };
            let evs: Vec<TimedEv> = rec
                .events
                .iter()
                .map(|(s, e)| TimedEv { tick: record::samples_to_ticks(*s, bpm, sr).saturating_sub(clip_start), ev: *e })
                .collect();
            let mut clip = MidiClip::from_events(clip_start, len, &evs);
            clip.name = format!("{} rec", p.tracks[ti].name);
            self.studio.checkpoint(&p);
            p.tracks[ti].midi.push(clip);
            let ci = p.tracks[ti].midi.len() - 1;
            self.studio.sel_clip = Some((ti, ClipRef::Midi(ci)));
            self.message = format!("Added a clip with {} notes to \"{}\".", p.tracks[ti].midi[ci].notes.len(), p.tracks[ti].name);
        }
        self.studio.proj = Some(p);
        self.studio.touched(self.frame);
        self.save_project_now();
    }

    fn start_capture(&mut self) {
        #[cfg(target_os = "android")]
        {
            match crate::android::call_string("askMic").as_deref() {
                Some("granted") => {}
                _ => {
                    self.studio.capture_note = "allow the microphone when Android asks, then press REC again.".into();
                    return;
                }
            }
        }
        match Capture::start(self.shared.clone()) {
            Ok(c) => {
                self.studio.capture_note = format!("{} ({} Hz)", c.device, c.sr);
                self.studio.capture = Some(c);
            }
            Err(e) => self.studio.capture_note = e,
        }
    }

    fn ensure_meters(&mut self, n: usize) {
        while self.studio.meters.len() < n {
            self.studio.meters.push(Arc::new(AtomicU32::new(0)));
            self.studio.meter_disp.push(0.0);
        }
    }

    /// Push mixer changes (volume, pan, mute, solo, master) to what is playing.
    fn apply_mix(&mut self) {
        if !self.studio.mix_changed {
            return;
        }
        self.studio.mix_changed = false;
        let Some(p) = &self.studio.proj else { return };
        if self.shared.transport_state() == TState::Stopped {
            return;
        }
        let mut t = self.shared.transport.lock().unwrap_or_else(|e| e.into_inner());
        if t.layers.len() != p.tracks.len() {
            return;
        }
        let key = self.project_key();
        for i in 0..p.tracks.len() {
            let g = if p.audible(i) { p.tracks[i].volume } else { 0.0 };
            t.set_mix(i, g, p.tracks[i].pan);
            t.sync_track_fx(i, &p.tracks[i].fx, &p.tracks[i].sends, key);
        }
        for (k, b) in p.returns.iter().enumerate() {
            t.sync_return(k, &b.fx, if b.mute { 0.0 } else { b.volume }, key);
        }
        t.sync_master_fx(&p.master_fx, key);
        t.master = p.master;
    }

    // ------------------------------------------------------------ importing audio

    fn pick_audio(&mut self) {
        if self.studio.proj.is_none() {
            self.new_project();
        }
        #[cfg(not(target_os = "android"))]
        if let Some(files) = rfd::FileDialog::new().add_filter("Audio", &audiofile::EXTENSIONS).pick_files() {
            self.import_audio(files, false);
        }
        #[cfg(target_os = "android")]
        match crate::android::call_checked("pickAudioFiles") {
            Ok(_) => self.message = "Opening the file picker...".into(),
            Err(e) => self.message = format!("Could not open the file picker: {e}"),
        }
    }

    /// Decode and store the files on another thread; they're placed when done.
    /// `copies`: the files are the app's own copies (Android), removed once read.
    fn import_audio(&mut self, files: Vec<PathBuf>, copies: bool) {
        let Some(p) = &self.studio.proj else { return };
        if self.studio.importing.is_some() {
            self.message = "Still importing the last files...".into();
            return;
        }
        let proj = p.clone();
        let res = Arc::new(Mutex::new(None));
        let r2 = res.clone();
        std::thread::spawn(move || {
            let out: ImportResult = files
                .iter()
                .map(|f| {
                    let name = f.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| "Audio".into());
                    let a = audiofile::decode(f);
                    if copies {
                        let _ = std::fs::remove_file(f);
                    }
                    let a = a.map_err(|e| format!("{name}: {e}"))?;
                    let file = project::store_audio(&proj, &name, &a)?;
                    Ok((name, file, a.seconds()))
                })
                .collect();
            *r2.lock().unwrap_or_else(|e| e.into_inner()) = Some(out);
        });
        self.studio.importing = Some(res);
        self.studio.import_track = self.studio.sel_track.filter(|i| {
            self.studio.proj.as_ref().and_then(|p| p.tracks.get(*i)).map(|t| t.kind == TrackKind::Audio).unwrap_or(false)
        });
        self.message = "Importing audio...".into();
    }

    fn poll_import_audio(&mut self) {
        #[cfg(target_os = "android")]
        if self.frame % 20 == 0 {
            if let Some(s) = crate::android::call_string("getAudioState") {
                let mut it = s.splitn(2, '|');
                let n: u64 = it.next().and_then(|x| x.parse().ok()).unwrap_or(0);
                let note = it.next().unwrap_or("").to_string();
                if n == self.studio.audio_seen && !note.is_empty() && self.studio.importing.is_none() && note.starts_with("Opening") == false && self.message.starts_with("Opening the file picker") {
                    self.message = note;
                }
                if n != self.studio.audio_seen {
                    self.studio.audio_seen = n;
                    if let Some(r) = &self.user_root {
                        let d = r.join("Import").join("AudioFiles");
                        let files: Vec<PathBuf> =
                            std::fs::read_dir(&d).map(|rd| rd.filter_map(|e| e.ok()).map(|e| e.path()).filter(|p| p.is_file()).collect()).unwrap_or_default();
                        if !files.is_empty() {
                            if self.studio.proj.is_none() {
                                self.new_project();
                            }
                            self.import_audio(files, true);
                        }
                    }
                }
            }
        }
        let Some(res) = self.studio.importing.as_ref().and_then(|r| r.lock().unwrap_or_else(|e| e.into_inner()).take()) else { return };
        self.studio.importing = None;
        let Some(mut p) = self.studio.proj.take() else { return };
        self.studio.checkpoint(&p);
        let sr = self.sample_rate_out();
        let mut ok = 0;
        let mut errs = vec![];
        let ti = match self.studio.import_track.filter(|i| *i < p.tracks.len()) {
            Some(i) => i,
            None => p.add_audio("Audio"),
        };
        let mut at = self.studio.playhead;
        for r in res {
            match r {
                Ok((name, file, secs)) => {
                    if let Some(d) = p.audio_dir() {
                        if let Ok(a) = audiofile::decode(&d.join(&file)) {
                            self.studio.cache.insert(file.clone(), cache_entry(&a, sr));
                        }
                    }
                    if p.tracks[ti].name == "Audio" && ok == 0 {
                        p.tracks[ti].name = name.clone();
                    }
                    p.tracks[ti].audio.push(AudioClip { name, start: at, file, offset: 0.0, length: secs, gain: 1.0, ..Default::default() });
                    at += project::secs_to_ticks(secs, p.bpm);
                    ok += 1;
                }
                Err(e) => errs.push(e),
            }
        }
        self.studio.sel_track = Some(ti);
        self.studio.proj = Some(p);
        self.studio.touched(self.frame);
        self.message = if errs.is_empty() { format!("Imported {ok} file(s).") } else { format!("Imported {ok} file(s). Not imported: {}", errs.join("; ")) };
    }

    /// Takes from the FILES page: their layers become instrument tracks.
    pub(super) fn send_take_to_studio(&mut self, take: usize, layers: Vec<usize>) {
        let Some(t) = self.rec.takes.get(take).cloned() else { return };
        if self.studio.proj.is_none() {
            self.new_project();
            if let Some(p) = self.studio.proj.as_mut() {
                // a fresh project: start from the take instead of an empty track
                p.tracks.clear();
                p.name = t.name.clone();
                p.bpm = t.bpm;
            }
        }
        let Some(mut p) = self.studio.proj.take() else { return };
        self.studio.checkpoint(&p);
        let at = self.studio.playhead;
        let n = p.add_take(&t, &layers, at);
        self.studio.proj = Some(p);
        self.studio.touched(self.frame);
        self.save_project_now();
        self.refresh_project_list();
        self.tab = Tab::Studio;
        self.message = format!("Added {n} track(s) from \"{}\" to the studio.", t.name);
    }

    // ------------------------------------------------------------ the page

    pub(super) fn studio_tab(&mut self, ui: &mut Ui) {
        if !self.studio.list_loaded {
            self.refresh_project_list();
            // WAVECRAFT_STUDIO=arrange|mixer|piano: open the first project there (for pictures)
            if let (Ok(v), Some(d)) = (std::env::var("WAVECRAFT_STUDIO"), self.studio.list.first().map(|x| x.0.clone())) {
                self.open_project(&d);
                self.select_track(0);
                self.studio.sel_clip = Some((0, ClipRef::Midi(0)));
                match v.as_str() {
                    "mixer" => self.studio.view = View::Mixer,
                    "mixfx" => {
                        self.studio.view = View::Mixer;
                        self.studio.fx_open = Some((FxOwner::Track(1), 0));
                    }
                    "piano" => self.open_piano_roll_selected(),
                    "blobtune" => {
                        self.studio.bt.open = true;
                        self.studio.bt.refresh();
                    }
                    "blobback" => {
                        self.studio.bt.returned = Some((PathBuf::from("Demo FX - voice (BlobTune).wav"), Some((1, 0))));
                        self.studio.sel_clip = Some((1, ClipRef::Audio(0)));
                    }
                    _ => {}
                }
            }
        }
        if let Some((take, layers)) = self.studio.pending_take.take() {
            self.send_take_to_studio(take, layers);
        }
        self.poll_import_audio();
        self.poll_studio_export();
        if self.studio.proj.is_none() {
            self.project_picker(ui);
            return;
        }
        let n = self.studio.proj.as_ref().map(|p| p.tracks.len()).unwrap_or(0);
        self.ensure_meters(n);
        self.apply_mix();
        if self.studio.view != View::PianoRoll {
            self.studio_toolbar(ui);
        }
        if self.studio.show_export {
            self.studio_export_panel(ui);
        }
        if self.studio.view == View::Arrange {
            self.blobtune_panel(ui);
        }
        match self.studio.view {
            View::Arrange => self.arrange(ui),
            View::Mixer => self.mixer(ui),
            View::PianoRoll => self.piano_roll(ui),
        }
        // keys: Delete removes the selected clip, Space plays/stops
        let (del, space, undo, redo) = ui.input(|i| {
            (
                i.key_pressed(Key::Delete),
                i.key_pressed(Key::Space),
                i.modifiers.command && !i.modifiers.shift && i.key_pressed(Key::Z),
                i.modifiers.command && (i.key_pressed(Key::Y) || (i.modifiers.shift && i.key_pressed(Key::Z))),
            )
        });
        // Undo / Redo buttons in the piano-roll toolbar ask through egui memory (1 = undo, 2 = redo)
        let hist: u8 = ui.ctx().data_mut(|d| d.remove_temp(Id::new("pr_hist")).unwrap_or(0));
        let (undo, redo) = (undo || hist == 1, redo || hist == 2);
        if (hist != 0 || !ui.ctx().wants_keyboard_input()) && self.shared.transport_state() == TState::Stopped {
            if undo {
                self.studio_undo();
            } else if redo {
                self.studio_redo();
            }
        }
        if space && !ui.ctx().wants_keyboard_input() {
            self.studio_play_toggle();
        }
        if del && !ui.ctx().wants_keyboard_input() && self.studio.view == View::Arrange {
            self.delete_selected_clip();
        }
    }

    fn project_picker(&mut self, ui: &mut Ui) {
        ui.add_space(20.0);
        ui.vertical_centered(|ui| {
            ui.label(RichText::new("STUDIO").size(26.0).strong().color(ACCENT));
            ui.label(RichText::new("Tracks, recording, audio import and a mixer.").color(DIM));
            ui.add_space(12.0);
            let b = egui::Button::new(RichText::new("+ NEW PROJECT").size(16.0).strong().color(BG)).fill(ACCENT).min_size(vec2(260.0, 44.0));
            if ui.add(b).clicked() {
                self.new_project();
            }
            ui.add_space(16.0);
            if !self.studio.list.is_empty() {
                ui.label(RichText::new("OPEN A PROJECT").size(11.0).strong().color(DIM));
            }
        });
        let mut open = None;
        ScrollArea::vertical().id_salt("projlist").max_height(ui.available_height()).show(ui, |ui| {
            ui.vertical_centered(|ui| {
                for (d, name, created) in &self.studio.list {
                    let t = record::Take { created: *created, ..Default::default() };
                    let b = egui::Button::new(RichText::new(format!("{name}      {}", t.created_text())).size(14.0)).min_size(vec2(420.0, 36.0));
                    if ui.add(b).clicked() {
                        open = Some(d.clone());
                    }
                }
            });
        });
        if let Some(d) = open {
            self.open_project(&d);
        }
    }

    /// ARRANGE / MIXER / PIANO ROLL, on the right of the transport row.
    pub(super) fn studio_view_switch(&mut self, ui: &mut Ui) {
        let views = [View::Arrange, View::Mixer, View::PianoRoll];
        let cur = views.iter().position(|v| *v == self.studio.view).unwrap_or(0);
        // right-to-left layout: lay the switch out left-to-right inside its own box
        ui.allocate_ui_with_layout(vec2(250.0, 30.0), Layout::left_to_right(Align::Center), |ui| {
            if let Some(i) = segmented(ui, &["ARRANGE", "MIXER", "PIANO ROLL"], cur, 83.0, 30.0) {
                if views[i] == View::PianoRoll {
                    self.open_piano_roll_selected();
                } else {
                    self.studio.view = views[i];
                }
            }
        });
        ui.label(RichText::new("VIEW").size(8.5).strong().color(DIM));
    }

    fn studio_toolbar(&mut self, ui: &mut Ui) {
        let state = self.shared.transport_state();
        let h = 28.0;
        ui.spacing_mut().item_spacing.x = 4.0;
        ui.horizontal(|ui| {
            ui.set_min_height(h + 4.0);
            // project menu
            let name = self.studio.proj.as_ref().map(|p| p.name.clone()).unwrap_or_default();
            if let Some(n) = &mut self.studio.renaming {
                let r = ui.add(egui::TextEdit::singleline(n).desired_width(160.0));
                let enter = r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                if ui.button("OK").clicked() || enter {
                    let n = n.trim().to_string();
                    if let (false, Some(p)) = (n.is_empty(), self.studio.proj.as_mut()) {
                        p.name = n;
                        self.studio.changed_at = Some(self.frame);
                    }
                    self.studio.renaming = None;
                }
            } else {
                let mut action: Option<u8> = None;
                let mut open = None;
                let short: String = name.chars().take(18).collect();
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 0.0;
                    ui.label(RichText::new("PROJECT").size(8.0).strong().color(DIM));
                    ui.label(RichText::new(short).size(13.0).strong().color(TEXT));
                });
                egui::menu::menu_custom_button(
                    ui,
                    btn("...", Kind::Plain, 28.0, h),
                    |ui| {
                        ui.set_min_width(220.0);
                        if ui.button("New project").clicked() {
                            action = Some(0);
                            ui.close_menu();
                        }
                        ui.menu_button("Open", |ui| {
                            ScrollArea::vertical().max_height(400.0).show(ui, |ui| {
                                for (d, n, _) in &self.studio.list {
                                    if ui.button(n).clicked() {
                                        open = Some(d.clone());
                                        ui.close_menu();
                                    }
                                }
                            });
                        });
                        if ui.button("Rename").clicked() {
                            action = Some(1);
                            ui.close_menu();
                        }
                        if ui.button("Save now").clicked() {
                            action = Some(2);
                            ui.close_menu();
                        }
                        if ui.button("Close project").clicked() {
                            action = Some(3);
                            ui.close_menu();
                        }
                        ui.separator();
                        if ui.button(RichText::new("Delete project...").color(REC)).clicked() {
                            action = Some(4);
                            ui.close_menu();
                        }
                    },
                );
                match action {
                    Some(0) => self.new_project(),
                    Some(1) => self.studio.renaming = Some(name.clone()),
                    Some(2) => {
                        self.save_project_now();
                        self.message = "Saved.".into();
                    }
                    Some(3) => {
                        self.save_project_now();
                        self.stop_if_studio();
                        self.studio.proj = None;
                        self.refresh_project_list();
                        return;
                    }
                    Some(4) => self.studio.confirm_delete_project = true,
                    _ => {}
                }
                if let Some(d) = open {
                    self.open_project(&d);
                }
            }
            if self.studio.confirm_delete_project {
                ui.label(RichText::new("Delete the whole project?").color(REC));
                if ui.button(RichText::new("Yes, delete").color(REC)).clicked() {
                    self.stop_if_studio();
                    if let Some(p) = self.studio.proj.take() {
                        match project::delete(&p) {
                            Ok(()) => self.message = format!("Deleted \"{}\".", p.name),
                            Err(e) => self.message = format!("Could not delete: {e}"),
                        }
                    }
                    self.studio.confirm_delete_project = false;
                    self.studio.changed_at = None;
                    self.refresh_project_list();
                    return;
                }
                if ui.button("No").clicked() {
                    self.studio.confirm_delete_project = false;
                }
            }
            ui.add_space(6.0);
            if ui.add(btn("+ Instrument", Kind::Plain, 0.0, h)).on_hover_text("A track with its own synth sound (the sound on the synth now)").clicked() {
                if let Some(mut p) = self.studio.proj.take() {
                    self.studio.checkpoint(&p);
                    let i = p.add_instrument(&self.patch.name, self.patch.clone());
                    self.studio.proj = Some(p);
                    self.studio.touched(self.frame);
                    self.select_track(i);
                }
            }
            if ui.add(btn("+ Audio", Kind::Plain, 0.0, h)).on_hover_text("A track for microphone recordings and audio files").clicked() {
                if let Some(mut p) = self.studio.proj.take() {
                    self.studio.checkpoint(&p);
                    let n = p.tracks.iter().filter(|t| t.kind == TrackKind::Audio).count() + 1;
                    let i = p.add_audio(&format!("Audio {n}"));
                    self.studio.proj = Some(p);
                    self.studio.touched(self.frame);
                    self.studio.sel_track = Some(i);
                    self.studio.linked = None;
                }
            }
            ui.add_space(4.0);
            if ui.add(btn("Import audio", Kind::Plain, 0.0, h)).on_hover_text("WAV, MP3, FLAC, OGG, M4A").clicked() {
                self.pick_audio();
            }
            if ui.add(btn("Import MIDI", Kind::Plain, 0.0, h)).on_hover_text("A .mid file: one instrument track per MIDI track").clicked() {
                self.pick_docs(super::chords::DocTarget::StudioMidi);
            }
            // takes
            let mut send = None;
            egui::menu::menu_custom_button(ui, btn("From take", Kind::Plain, 0.0, h), |ui| {
                ui.set_min_width(220.0);
                if self.rec.takes.is_empty() {
                    ui.label(RichText::new("No takes yet (FILES page).").color(DIM));
                }
                for (i, t) in self.rec.takes.iter().enumerate() {
                    ui.menu_button(&t.name, |ui| {
                        if ui.button("All layers").clicked() {
                            send = Some((i, vec![]));
                            ui.close_menu();
                        }
                        for (li, l) in t.layers.iter().enumerate() {
                            if ui.button(format!("Layer {}: {}", li + 1, l.patch.name)).clicked() {
                                send = Some((i, vec![li]));
                                ui.close_menu();
                            }
                        }
                    });
                }
            });
            if let Some((i, l)) = send {
                self.send_take_to_studio(i, l);
            }
            ui.add_space(8.0);
            // snap, zoom, loop, mic delay
            let Some(p) = self.studio.proj.as_mut() else { return };
            ui.label(RichText::new("SNAP").size(8.5).strong().color(DIM));
            let cur = self.studio.snap.map(|g| g.label()).unwrap_or("Off");
            ComboBox::from_id_salt("snap").width(52.0).height(400.0).selected_text(RichText::new(cur).monospace()).show_ui(ui, |ui| {
                ui.selectable_value(&mut self.studio.snap, None, "Off");
                ui.selectable_value(&mut self.studio.snap, Some(Grid::Quarter), "1 beat");
                for g in Grid::ALL {
                    ui.selectable_value(&mut self.studio.snap, Some(g), g.label());
                }
            });
            ui.label(RichText::new("ZOOM").size(8.5).strong().color(DIM));
            if button(ui, "-", Kind::Plain, 24.0, h) {
                self.studio.zoom = (self.studio.zoom / 1.4).max(6.0);
            }
            if button(ui, "+", Kind::Plain, 24.0, h) {
                self.studio.zoom = (self.studio.zoom * 1.4).min(400.0);
            }
            let mut lo = p.loop_on;
            if led_toggle(ui, &mut lo, "LOOP", 0.0, h) {
                p.loop_on = lo;
                self.studio.changed_at = Some(self.frame);
            }
            let bar = record::ticks_per_bar() as f32;
            ui.label(
                RichText::new(format!("{:.2}-{:.2}", p.loop_start as f32 / bar + 1.0, p.loop_end as f32 / bar + 1.0))
                    .monospace()
                    .size(10.0)
                    .color(if p.loop_on { TEXT } else { DIM }),
            )
            .on_hover_text("Drag in the lower half of the bar ruler to set the loop region");
            ui.add_space(4.0);
            ui.label(RichText::new("MIC DELAY").size(8.5).strong().color(DIM)).on_hover_text("Moves microphone recordings earlier to make up for the input's delay");
            ui.add(egui::DragValue::new(&mut self.studio.latency_ms).range(0.0..=500.0).suffix(" ms").speed(1.0));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let on = self.studio.show_export;
                if ui.add(btn("EXPORT WAV", if on { Kind::Primary } else { Kind::Light }, 80.0, h)).clicked() {
                    self.studio.show_export = !on;
                }
                ui.add_space(4.0);
                let idle = state == TState::Stopped;
                if ui.add_enabled(!self.studio.redo.is_empty() && idle, btn("Redo", Kind::Plain, 44.0, h)).clicked() {
                    self.studio_redo();
                }
                if ui.add_enabled(!self.studio.undo.is_empty() && idle, btn("Undo", Kind::Plain, 44.0, h)).clicked() {
                    self.studio_undo();
                }
            });
        });
        ui.add_space(2.0);
    }

    pub(super) fn studio_undo(&mut self) {
        if let (Some(prev), Some(cur)) = (self.studio.undo.pop(), self.studio.proj.take()) {
            self.studio.redo.push(cur);
            self.studio.proj = Some(prev);
            self.studio.sel_clip = None;
            self.studio.touched(self.frame);
        }
    }

    fn studio_redo(&mut self) {
        if let (Some(next), Some(cur)) = (self.studio.redo.pop(), self.studio.proj.take()) {
            self.studio.undo.push(cur);
            self.studio.proj = Some(next);
            self.studio.sel_clip = None;
            self.studio.touched(self.frame);
        }
    }

    fn delete_selected_clip(&mut self) {
        let Some((ti, c)) = self.studio.sel_clip else { return };
        let Some(mut p) = self.studio.proj.take() else { return };
        if ti < p.tracks.len() {
            self.studio.checkpoint(&p);
            match c {
                ClipRef::Midi(i) if i < p.tracks[ti].midi.len() => {
                    p.tracks[ti].midi.remove(i);
                }
                ClipRef::Audio(i) if i < p.tracks[ti].audio.len() => {
                    p.tracks[ti].audio.remove(i);
                }
                _ => {}
            }
        }
        self.studio.proj = Some(p);
        self.studio.sel_clip = None;
        self.studio.touched(self.frame);
    }

    fn duplicate_selected_clip(&mut self) {
        let Some((ti, c)) = self.studio.sel_clip else { return };
        let Some(mut p) = self.studio.proj.take() else { return };
        if ti < p.tracks.len() {
            self.studio.checkpoint(&p);
            let bpm = p.bpm;
            let t = &mut p.tracks[ti];
            match c {
                ClipRef::Midi(i) if i < t.midi.len() => {
                    let mut d = t.midi[i].clone();
                    d.start = t.midi[i].end();
                    t.midi.push(d);
                    self.studio.sel_clip = Some((ti, ClipRef::Midi(t.midi.len() - 1)));
                }
                ClipRef::Audio(i) if i < t.audio.len() => {
                    let mut d = t.audio[i].clone();
                    d.start = t.audio[i].end(bpm);
                    t.audio.push(d);
                    self.studio.sel_clip = Some((ti, ClipRef::Audio(t.audio.len() - 1)));
                }
                _ => {}
            }
        }
        self.studio.proj = Some(p);
        self.studio.touched(self.frame);
    }

    /// Cut the selected clip in two at the playhead.
    fn split_selected_clip(&mut self) {
        let Some((ti, c)) = self.studio.sel_clip else { return };
        let at = self.studio.playhead;
        let Some(mut p) = self.studio.proj.take() else { return };
        if ti < p.tracks.len() {
            let bpm = p.bpm;
            let snapshot = p.clone();
            let t = &mut p.tracks[ti];
            let mut did = false;
            match c {
                ClipRef::Midi(i) if i < t.midi.len() => {
                    let a = t.midi[i].clone();
                    if at > a.start && at < a.end() {
                        let cut = at - a.start;
                        let mut left = a.clone();
                        left.len = cut;
                        let mut right = a.clone();
                        right.start = at;
                        right.len = a.len - cut;
                        right.notes = a.notes.iter().filter(|n| n.start >= cut).map(|n| project::Note { start: n.start - cut, ..*n }).collect();
                        right.bend = a.bend.iter().filter(|q| q.tick >= cut).map(|q| project::Point { tick: q.tick - cut, v: q.v }).collect();
                        right.modw = a.modw.iter().filter(|q| q.tick >= cut).map(|q| project::Point { tick: q.tick - cut, v: q.v }).collect();
                        right.other = a.other.iter().filter(|q| q.tick >= cut).map(|q| TimedEv { tick: q.tick - cut, ev: q.ev }).collect();
                        left.notes.retain(|n| n.start < cut);
                        t.midi[i] = left;
                        t.midi.push(right);
                        did = true;
                    }
                }
                ClipRef::Audio(i) if i < t.audio.len() => {
                    let a = t.audio[i].clone();
                    if at > a.start && at < a.end(bpm) {
                        let cut = project::ticks_to_secs(at - a.start, bpm);
                        let mut left = a.clone();
                        left.length = cut;
                        let mut right = a.clone();
                        right.start = at;
                        right.offset = a.offset + cut;
                        right.length = a.length - cut;
                        t.audio[i] = left;
                        t.audio.push(right);
                        did = true;
                    }
                }
                _ => {}
            }
            if did {
                self.studio.undo.push(snapshot);
                self.studio.redo.clear();
                self.studio.touched(self.frame);
            } else {
                self.message = "Put the playhead inside the selected clip to split it.".into();
            }
        }
        self.studio.proj = Some(p);
    }

    fn open_piano_roll_selected(&mut self) {
        let sel = match self.studio.sel_clip {
            Some((ti, ClipRef::Midi(ci))) => Some((ti, ci)),
            _ => {
                // the selected instrument track's first clip, or a new one
                let ti = self.studio.sel_track;
                let start = self.studio.snap_floor(self.studio.playhead as f32);
                let p = self.studio.proj.as_mut();
                match (ti, p) {
                    (Some(ti), Some(p)) if ti < p.tracks.len() && p.tracks[ti].kind == TrackKind::Instrument => {
                        if p.tracks[ti].midi.is_empty() {
                            p.tracks[ti].midi.push(MidiClip { name: "Clip".into(), start, len: 4 * record::ticks_per_bar(), ..Default::default() });
                        }
                        Some((ti, 0))
                    }
                    _ => None,
                }
            }
        };
        match sel {
            Some((ti, ci)) => {
                self.studio.pr.open(ti, ci);
                self.studio.view = View::PianoRoll;
                if self.studio.linked != Some(ti) {
                    self.select_track(ti);
                }
                self.studio.sel_clip = Some((ti, ClipRef::Midi(ci)));
            }
            None => self.message = "Pick a MIDI clip (or an instrument track) first.".into(),
        }
    }

    // ------------------------------------------------------------ arrange view

    fn arrange(&mut self, ui: &mut Ui) {
        let state = self.shared.transport_state();
        let sr = self.sample_rate().max(1.0);
        let Some(mut p) = self.studio.proj.take() else { return };
        // playhead while playing
        let play_tick = if state == TState::Playing || state == TState::Recording {
            Some(record::samples_to_ticks(self.shared.tr_pos.load(Ordering::Relaxed), p.bpm, sr))
        } else {
            None
        };
        let avail = ui.available_rect_before_wrap();
        let h = (avail.height() - 44.0).max(200.0);
        let (rect, _) = ui.allocate_exact_size(vec2(avail.width(), h), Sense::hover());
        let head = Rect::from_min_size(rect.min + vec2(0.0, RULER_H), vec2(HEAD_W, rect.height() - RULER_H - 16.0));
        let lane_x0 = rect.min.x + HEAD_W;
        let tl = Rect::from_min_max(pos2(lane_x0, rect.min.y + RULER_H), pos2(rect.max.x, rect.max.y - 16.0));
        let ruler = Rect::from_min_max(pos2(lane_x0, rect.min.y), pos2(rect.max.x, rect.min.y + RULER_H));
        let scroll_bar = Rect::from_min_max(pos2(lane_x0, rect.max.y - 14.0), pos2(rect.max.x, rect.max.y));
        let ppt = self.studio.px_per_tick();
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, 0.0, BG);
        painter.rect_filled(Rect::from_min_max(rect.min, pos2(rect.max.x, rect.min.y + RULER_H)), 0.0, PANEL);
        painter.rect_filled(Rect::from_min_max(rect.min, pos2(lane_x0, rect.max.y)), 0.0, PANEL);
        painter.text(pos2(rect.min.x + 8.0, rect.min.y + RULER_H / 2.0), Align2::LEFT_CENTER, format!("{} TRACKS", p.tracks.len()), FontId::proportional(8.5), DIM);
        // vertical scroll
        let rows_h = p.tracks.len() as f32 * ROW_H;
        let max_sy = (rows_h - tl.height() + 40.0).max(0.0);
        if ui.rect_contains_pointer(rect) {
            let (dx, dy, zoom) = ui.input(|i| (i.smooth_scroll_delta.x, i.smooth_scroll_delta.y, i.modifiers.ctrl));
            if zoom && dy != 0.0 {
                self.studio.zoom = (self.studio.zoom * if dy > 0.0 { 1.1 } else { 1.0 / 1.1 }).clamp(6.0, 400.0);
            } else {
                self.studio.scroll_y = (self.studio.scroll_y - dy).clamp(0.0, max_sy);
                self.studio.scroll_x = (self.studio.scroll_x - dx / ppt).max(0.0);
            }
        }
        // two fingers: pinch to zoom the timeline, move to scroll
        let mut pinched = false;
        if let Some(mt) = ui.ctx().multi_touch() {
            if rect.contains(mt.center_pos) {
                let prev = mt.center_pos - mt.translation_delta;
                let t_c = self.studio.scroll_x + (prev.x - lane_x0) / ppt;
                self.studio.zoom = (self.studio.zoom * mt.zoom_delta_2d.x).clamp(6.0, 400.0);
                let new_ppt = self.studio.px_per_tick();
                self.studio.scroll_x = (t_c - (mt.center_pos.x - lane_x0) / new_ppt).max(0.0);
                self.studio.scroll_y -= mt.translation_delta.y;
                pinched = true;
            }
        }
        if pinched {
            if matches!(self.studio.drag, Some(ADrag::Move { .. }) | Some(ADrag::Resize { .. })) {
                // a clip drag the first finger started is taken back
                if let Some(prev) = self.studio.undo.pop() {
                    p = prev;
                    self.studio.sel_clip = None;
                }
            }
            self.studio.drag = Some(ADrag::Pinch);
        } else if matches!(self.studio.drag, Some(ADrag::Pinch)) && !ui.input(|i| i.pointer.any_down() || i.any_touches()) {
            self.studio.drag = None;
        }
        let ppt = self.studio.px_per_tick();
        let x_of = |t: f32, sx: f32| lane_x0 + (t - sx) * ppt;
        self.studio.scroll_y = self.studio.scroll_y.clamp(0.0, max_sy);
        let sx = self.studio.scroll_x;
        let sy = self.studio.scroll_y;
        // grid + ruler
        let beat_px = self.studio.zoom;
        let bar_ticks = record::ticks_per_bar() as f32;
        let first_bar = (sx / bar_ticks).floor() as i64;
        let last_bar = ((sx + tl.width() / ppt) / bar_ticks).ceil() as i64;
        let label_every = if beat_px * 4.0 < 40.0 { ((40.0 / (beat_px * 4.0)).ceil() as i64).max(1) } else { 1 };
        for b in first_bar..=last_bar {
            let x = x_of(b as f32 * bar_ticks, sx);
            painter.line_segment([pos2(x, ruler.min.y + 2.0), pos2(x, tl.max.y)], stk(1.0, Color32::from_rgb(0x2c, 0x2e, 0x32)));
            if b % label_every == 0 {
                painter.text(pos2(x + 4.0, ruler.min.y + 2.0), Align2::LEFT_TOP, format!("{}", b + 1), FontId::monospace(10.5), TEXT);
            }
            if beat_px >= 14.0 {
                for k in 1..record::BEATS_PER_BAR {
                    let xb = x_of(b as f32 * bar_ticks + (k * PPQ) as f32, sx);
                    painter.line_segment([pos2(xb, tl.min.y), pos2(xb, tl.max.y)], stk(1.0, Color32::from_rgb(0x1e, 0x1f, 0x22)));
                    painter.line_segment([pos2(xb, ruler.max.y - 4.0), pos2(xb, ruler.max.y)], stk(1.0, EDGE));
                }
            }
        }
        // loop region on the ruler
        if p.loop_end > p.loop_start {
            let a = x_of(p.loop_start as f32, sx).max(ruler.min.x);
            let b = x_of(p.loop_end as f32, sx).min(ruler.max.x);
            if b > a {
                let col = if p.loop_on { Color32::from_rgb(0x8a, 0x64, 0x24) } else { Color32::from_rgb(0x33, 0x34, 0x37) };
                let band = Rect::from_min_max(pos2(a, ruler.max.y - 9.0), pos2(b, ruler.max.y - 2.0));
                painter.rect_filled(band, 0.0, col);
                if p.loop_on {
                    painter.rect_filled(Rect::from_min_size(band.min, vec2(2.0, band.height())), 0.0, ACCENT);
                    painter.rect_filled(Rect::from_min_size(pos2(band.max.x - 2.0, band.min.y), vec2(2.0, band.height())), 0.0, ACCENT);
                    painter.rect_filled(Rect::from_min_max(pos2(a, tl.min.y), pos2(b, tl.max.y)), 0.0, Color32::from_rgba_premultiplied(5, 3, 1, 0));
                }
            }
        }
        // ruler interaction
        let rr = ui.interact(ruler, Id::new("ruler"), Sense::click_and_drag());
        if let Some(pp) = rr.interact_pointer_pos() {
            let t = (sx + (pp.x - lane_x0) / ppt).max(0.0);
            if rr.drag_started() || rr.clicked() {
                if pp.y > ruler.center().y {
                    let f = self.studio.snap_floor(t);
                    self.studio.drag = Some(ADrag::Loop { from: f });
                } else {
                    self.studio.drag = Some(ADrag::Playhead);
                }
            }
            match self.studio.drag {
                Some(ADrag::Playhead) => {
                    if state == TState::Stopped {
                        self.studio.playhead = self.studio.snap_tick(t);
                    }
                }
                Some(ADrag::Loop { from }) => {
                    let to = self.studio.snap_tick(t);
                    let (a, b) = if to >= from { (from, to) } else { (to, from) };
                    if b > a {
                        p.loop_start = a;
                        p.loop_end = b;
                        p.loop_on = true;
                        self.studio.changed_at = Some(self.frame);
                    }
                }
                _ => {}
            }
        }
        if rr.drag_stopped() || rr.clicked() {
            self.studio.drag = None;
        }
        // track rows
        let mut header_action: Option<(usize, u8)> = None;
        let mut sound_pick: Option<(usize, usize)> = None;
        let mut vol_set: Option<(usize, f32)> = None;
        let mut pan_set: Option<(usize, f32)> = None;
        for (i, t) in p.tracks.iter().enumerate() {
            let y = tl.min.y + i as f32 * ROW_H - sy;
            if y + ROW_H < tl.min.y || y > tl.max.y {
                continue;
            }
            let row = Rect::from_min_max(pos2(tl.min.x, y), pos2(tl.max.x, y + ROW_H));
            let sel = self.studio.sel_track == Some(i);
            if sel {
                painter.rect_filled(row.intersect(tl), 0.0, Color32::from_rgba_premultiplied(6, 6, 7, 0));
            }
            painter.line_segment([pos2(rect.min.x, y + ROW_H), pos2(rect.max.x, y + ROW_H)], stk(1.0, Color32::from_rgb(0x22, 0x23, 0x26)));
            let col = track_color(t.color);
            let audible = p.audible(i);
            // clips
            let clip_col = |c: Color32| if audible { c } else { c.gamma_multiply(0.35) };
            for (ci, c) in t.midi.iter().enumerate() {
                let r = Rect::from_min_max(pos2(x_of(c.start as f32, sx), y + 3.0), pos2(x_of(c.end() as f32, sx), y + ROW_H - 3.0));
                if r.max.x < tl.min.x || r.min.x > tl.max.x {
                    continue;
                }
                let is_sel = self.studio.sel_clip == Some((i, ClipRef::Midi(ci)));
                let pr = r.intersect(tl);
                clip_box(&painter, r, pr, clip_col(col), is_sel, &c.name, !audible);
                let note_col = clip_col(lighten(col));
                // mini notes
                if !c.notes.is_empty() {
                    let (lo, hi) = c.notes.iter().fold((127u8, 0u8), |(a, b), n| (a.min(n.key), b.max(n.key)));
                    let span = (hi.saturating_sub(lo) as f32 + 1.0).max(8.0);
                    let nh = ((ROW_H - 26.0) / span).clamp(1.5, 4.0);
                    for n in &c.notes {
                        let nx0 = x_of((c.start + n.start) as f32, sx);
                        let nx1 = x_of((c.start + (n.start + n.len).min(c.len)) as f32, sx).max(nx0 + 1.5);
                        let ny = y + ROW_H - 7.0 - (n.key - lo) as f32 / span * (ROW_H - 26.0);
                        let nr = Rect::from_min_max(pos2(nx0, ny - nh), pos2(nx1, ny)).intersect(pr);
                        if nr.width() > 0.0 {
                            painter.rect_filled(nr, 0.0, note_col);
                        }
                    }
                }
            }
            for (ci, c) in t.audio.iter().enumerate() {
                let r = Rect::from_min_max(pos2(x_of(c.start as f32, sx), y + 3.0), pos2(x_of(c.end(p.bpm) as f32, sx), y + ROW_H - 3.0));
                if r.max.x < tl.min.x || r.min.x > tl.max.x {
                    continue;
                }
                let is_sel = self.studio.sel_clip == Some((i, ClipRef::Audio(ci)));
                let pr = r.intersect(tl);
                clip_box(&painter, r, pr, clip_col(col), is_sel, &c.name, !audible);
                let wave_col = clip_col(lighten(col));
                if let Some(a) = self.studio.cache.get(&c.file) {
                    let mid = r.center().y + 7.0;
                    let half = (ROW_H - 26.0) / 2.0;
                    let x0 = pr.min.x.max(r.min.x) as i32;
                    let x1 = pr.max.x as i32;
                    for x in x0..x1 {
                        let secs = c.offset + (x as f32 - r.min.x) / ppt * 60.0 / (p.bpm * PPQ as f32);
                        let k = (secs * 100.0) as usize;
                        let v = a.peaks.get(k).copied().unwrap_or(0.0).min(1.0) * c.gain;
                        if v > 0.003 {
                            painter.line_segment([pos2(x as f32, mid - v * half), pos2(x as f32, mid + v * half)], stk(1.0, wave_col));
                        } else {
                            painter.line_segment([pos2(x as f32, mid - 0.5), pos2(x as f32, mid + 0.5)], stk(1.0, wave_col.gamma_multiply(0.6)));
                        }
                    }
                } else {
                    painter.text(r.center(), Align2::CENTER_CENTER, "file missing", FontId::proportional(10.0), DIM);
                }
            }
            // header: name + M/S/R, volume + pan, sound
            let hr = Rect::from_min_max(pos2(head.min.x, y.max(head.min.y)), pos2(head.max.x, (y + ROW_H).min(head.max.y)));
            if hr.height() <= 4.0 {
                continue;
            }
            let full = Rect::from_min_size(pos2(head.min.x, y), vec2(HEAD_W - 1.0, ROW_H - 1.0));
            painter.rect_filled(full.intersect(head), 0.0, if sel { Color32::from_rgb(0x1e, 0x1f, 0x22) } else { PANEL });
            painter.rect_filled(Rect::from_min_size(full.min, vec2(4.0, full.height())).intersect(head), 0.0, col);
            // meter down the right edge
            let m = self.studio.meter_disp.get(i).copied().unwrap_or(0.0);
            let mr = Rect::from_min_max(pos2(full.max.x - 9.0, y + 6.0), pos2(full.max.x - 4.0, y + ROW_H - 6.0));
            meter(&painter.with_clip_rect(head), mr, m / 1.1);
            let row_ui = |ui: &mut Ui, y0: f32, hh: f32| {
                let mut c = ui.new_child(UiBuilder::new().max_rect(Rect::from_min_size(pos2(head.min.x + 10.0, y0), vec2(HEAD_W - 26.0, hh))).layout(Layout::left_to_right(Align::Center)));
                c.set_clip_rect(head);
                c.spacing_mut().item_spacing.x = 3.0;
                c
            };
            // row 1
            let mut r1 = row_ui(ui, y + 5.0, 24.0);
            r1.label(RichText::new(format!("{}", i + 1)).size(9.0).color(DIM));
            let name: String = t.name.chars().take(12).collect();
            if r1.add(egui::Label::new(RichText::new(name).size(13.0).strong().color(TEXT)).sense(Sense::click())).on_hover_text("Select (the synth pages then edit this track's sound)").clicked() {
                header_action = Some((i, 0));
            }
            tag(&mut r1, if t.kind == TrackKind::Instrument { "SYNTH" } else { "AUDIO" }, DIM);
            if self.studio.linked == Some(i) {
                tag(&mut r1, "KEYS", ACCENT).on_hover_text("The keyboard and the synth pages play and edit this track's sound");
            }
            r1.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let armed = self.studio.armed == Some(i);
                if ui.add(msr("R", armed, REC, Color32::WHITE)).on_hover_text("Record onto this track").clicked() {
                    header_action = Some((i, 3));
                }
                if ui.add(msr("S", t.solo, LIGHT, INK)).on_hover_text("Solo").clicked() {
                    header_action = Some((i, 2));
                }
                if ui.add(msr("M", t.mute, Color32::from_rgb(0xc9, 0x90, 0x2f), INK)).on_hover_text("Mute").clicked() {
                    header_action = Some((i, 1));
                }
            });
            // row 2: volume, pan
            let mut r2 = row_ui(ui, y + 32.0, 20.0);
            let db = if t.volume > 0.0001 { format!("{:+.1}", 20.0 * t.volume.log10()) } else { "-inf".into() };
            if let Some(v) = flat_bar(&mut r2, ("vol", i), 74.0, t.volume, 0.0, 1.5, 1.0, false) {
                vol_set = Some((i, v));
            }
            r2.add_sized(vec2(34.0, 16.0), egui::Label::new(RichText::new(db).monospace().size(9.5).color(DIM)));
            if let Some(v) = flat_bar(&mut r2, ("pan", i), 56.0, t.pan, -1.0, 1.0, 0.0, true) {
                pan_set = Some((i, v));
            }
            let pan = if t.pan.abs() < 0.01 { "C".to_string() } else if t.pan < 0.0 { format!("L{:.0}", -t.pan * 50.0) } else { format!("R{:.0}", t.pan * 50.0) };
            r2.label(RichText::new(pan).monospace().size(9.5).color(DIM));
            // row 3: sound (instrument) or what the track holds (audio)
            let mut r3 = row_ui(ui, y + 56.0, 24.0);
            if t.kind == TrackKind::Instrument {
                r3.label(RichText::new("SOUND").size(8.0).strong().color(DIM));
                if r3.add(btn("<", Kind::Plain, 22.0, 22.0)).on_hover_text("Previous sound").clicked() {
                    header_action = Some((i, 5));
                }
                let cur = self.sound_index(&t.patch);
                let label: String = t.patch.name.chars().take(14).collect();
                let b = egui::Button::new(RichText::new(label).monospace().size(10.0).color(TEXT))
                    .fill(FIELD)
                    .stroke(stk(1.0, Color32::from_rgb(0x33, 0x35, 0x3a)))
                    .corner_radius(2.0)
                    .min_size(vec2(104.0, 22.0));
                egui::menu::menu_custom_button(&mut r3, b, |ui| {
                    if let Some(k) = self.preset_menu(ui, cur) {
                        sound_pick = Some((i, k));
                    }
                })
                .response
                .on_hover_text("Change this track's sound (its notes stay)");
                if r3.add(btn(">", Kind::Plain, 22.0, 22.0)).on_hover_text("Next sound").clicked() {
                    header_action = Some((i, 6));
                }
            } else {
                r3.label(RichText::new("CLIPS").size(8.0).strong().color(DIM));
                let n = t.audio.len();
                r3.label(RichText::new(format!("{n} audio clip{}", if n == 1 { "" } else { "s" })).monospace().size(10.0).color(DIM));
            }
            r3.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.add(btn("...", Kind::Plain, 26.0, 22.0)).on_hover_text("Rename, colour, delete").clicked() {
                    header_action = Some((i, 4));
                }
            });
        }
        if let Some((i, v)) = vol_set {
            p.tracks[i].volume = v;
            self.studio.touched(self.frame);
        }
        if let Some((i, v)) = pan_set {
            p.tracks[i].pan = v;
            self.studio.touched(self.frame);
        }
        // header actions
        if let Some((i, a)) = header_action {
            match a {
                0 => {
                    self.studio.proj = Some(p.clone());
                    self.select_track(i);
                    p = self.studio.proj.take().unwrap();
                }
                1 => {
                    p.tracks[i].mute = !p.tracks[i].mute;
                    self.studio.touched(self.frame);
                }
                2 => {
                    p.tracks[i].solo = !p.tracks[i].solo;
                    self.studio.touched(self.frame);
                }
                3 => {
                    self.studio.armed = if self.studio.armed == Some(i) { None } else { Some(i) };
                    if self.studio.armed == Some(i) {
                        if p.tracks[i].kind == TrackKind::Audio {
                            if self.studio.capture.is_none() {
                                self.start_capture();
                            }
                            if self.studio.capture.is_none() {
                                self.message = format!("Microphone: {}", self.studio.capture_note);
                            }
                        } else {
                            self.studio.proj = Some(p.clone());
                            self.select_track(i);
                            p = self.studio.proj.take().unwrap();
                        }
                    }
                }
                4 => {
                    self.studio.renaming_track = Some((i, p.tracks[i].name.clone()));
                }
                5 | 6 => {
                    let n = self.presets.len().max(1);
                    let cur = self.sound_index(&p.tracks[i].patch);
                    let k = if cur >= n { 0 } else if a == 5 { (cur + n - 1) % n } else { (cur + 1) % n };
                    sound_pick = Some((i, k));
                }
                v if v >= 100 => {
                    p.tracks[i].volume = (v - 100) as f32 / 100.0;
                    self.studio.touched(self.frame);
                }
                _ => {}
            }
        }
        if let Some((i, k)) = sound_pick {
            self.studio.proj = Some(p.clone());
            self.set_track_sound(i, k);
            p = self.studio.proj.take().unwrap();
        }
        // timeline interaction: select, move, resize, add clip, pan
        let resp = ui.interact(tl, Id::new("timeline"), Sense::click_and_drag());
        let hit = |p: &Project, pos: Pos2| -> Option<(usize, ClipRef, bool)> {
            let row = ((pos.y - tl.min.y + sy) / ROW_H).floor();
            if row < 0.0 {
                return None;
            }
            let ti = row as usize;
            let t = p.tracks.get(ti)?;
            let tick = sx + (pos.x - lane_x0) / ppt;
            let edge = 8.0 / ppt;
            for (ci, c) in t.midi.iter().enumerate().rev() {
                if tick >= c.start as f32 && tick <= c.end() as f32 {
                    return Some((ti, ClipRef::Midi(ci), tick > c.end() as f32 - edge));
                }
            }
            for (ci, c) in t.audio.iter().enumerate().rev() {
                if tick >= c.start as f32 && tick <= c.end(p.bpm) as f32 {
                    return Some((ti, ClipRef::Audio(ci), tick > c.end(p.bpm) as f32 - edge));
                }
            }
            None
        };
        let pinching = matches!(self.studio.drag, Some(ADrag::Pinch));
        if let (false, Some(pos)) = (pinching, resp.interact_pointer_pos()) {
            let tick = sx + (pos.x - lane_x0) / ppt;
            if resp.drag_started() {
                match hit(&p, pos) {
                    Some((ti, c, edge)) => {
                        self.studio.sel_clip = Some((ti, c));
                        self.studio.sel_track = Some(ti);
                        self.studio.checkpoint(&p);
                        let start = match c {
                            ClipRef::Midi(ci) => p.tracks[ti].midi[ci].start,
                            ClipRef::Audio(ci) => p.tracks[ti].audio[ci].start,
                        };
                        self.studio.drag = Some(if edge { ADrag::Resize { ti, clip: c } } else { ADrag::Move { ti, clip: c, grab: tick as i64 - start as i64, moved: false } });
                    }
                    None => self.studio.drag = Some(ADrag::Pan { scroll: sx, x: pos.x, sy, y: pos.y }),
                }
            }
            match self.studio.drag {
                Some(ADrag::Move { ti, clip, grab, .. }) => {
                    let ns = self.studio.snap_tick((tick as i64 - grab).max(0) as f32);
                    // moving up or down to another track of the same kind
                    let row = (((pos.y - tl.min.y + sy) / ROW_H).floor().max(0.0) as usize).min(p.tracks.len().saturating_sub(1));
                    let mut ti2 = ti;
                    if row != ti && p.tracks[row].kind == p.tracks[ti].kind {
                        ti2 = row;
                    }
                    let new_clip = match clip {
                        ClipRef::Midi(ci) => {
                            let mut c = p.tracks[ti].midi[ci].clone();
                            c.start = ns;
                            if ti2 != ti {
                                p.tracks[ti].midi.remove(ci);
                                p.tracks[ti2].midi.push(c);
                                ClipRef::Midi(p.tracks[ti2].midi.len() - 1)
                            } else {
                                p.tracks[ti].midi[ci] = c;
                                clip
                            }
                        }
                        ClipRef::Audio(ci) => {
                            let mut c = p.tracks[ti].audio[ci].clone();
                            c.start = ns;
                            if ti2 != ti {
                                p.tracks[ti].audio.remove(ci);
                                p.tracks[ti2].audio.push(c);
                                ClipRef::Audio(p.tracks[ti2].audio.len() - 1)
                            } else {
                                p.tracks[ti].audio[ci] = c;
                                clip
                            }
                        }
                    };
                    self.studio.drag = Some(ADrag::Move { ti: ti2, clip: new_clip, grab, moved: true });
                    self.studio.sel_clip = Some((ti2, new_clip));
                    self.studio.sel_track = Some(ti2);
                    self.studio.touched(self.frame);
                }
                Some(ADrag::Resize { ti, clip }) => {
                    let end = self.studio.snap_tick(tick);
                    match clip {
                        ClipRef::Midi(ci) => {
                            let c = &mut p.tracks[ti].midi[ci];
                            c.len = end.saturating_sub(c.start).max(PPQ / 4);
                        }
                        ClipRef::Audio(ci) => {
                            let bpm = p.bpm;
                            let full = self.studio.cache.get(&p.tracks[ti].audio[ci].file).map(|a| a.seconds).unwrap_or(f32::MAX);
                            let c = &mut p.tracks[ti].audio[ci];
                            let secs = project::ticks_to_secs(end.saturating_sub(c.start), bpm);
                            c.length = secs.clamp(0.05, (full - c.offset).max(0.05));
                        }
                    }
                    self.studio.touched(self.frame);
                }
                Some(ADrag::Pan { scroll, x, sy, y }) => {
                    self.studio.scroll_x = (scroll - (pos.x - x) / ppt).max(0.0);
                    self.studio.scroll_y = (sy - (pos.y - y)).clamp(0.0, max_sy);
                }
                _ => {}
            }
        }
        if resp.drag_stopped() && !pinching {
            self.studio.drag = None;
        }
        if resp.clicked() && !pinching {
            if let Some(pos) = resp.interact_pointer_pos() {
                match hit(&p, pos) {
                    Some((ti, c, _)) => {
                        self.studio.sel_clip = Some((ti, c));
                        if self.studio.sel_track != Some(ti) {
                            self.studio.proj = Some(p.clone());
                            self.select_track(ti);
                            p = self.studio.proj.take().unwrap();
                        }
                    }
                    None => {
                        self.studio.sel_clip = None;
                        let row = ((pos.y - tl.min.y + sy) / ROW_H).floor();
                        if row >= 0.0 && (row as usize) < p.tracks.len() && self.studio.sel_track != Some(row as usize) {
                            self.studio.proj = Some(p.clone());
                            self.select_track(row as usize);
                            p = self.studio.proj.take().unwrap();
                        }
                        if state == TState::Stopped {
                            self.studio.playhead = self.studio.snap_floor(sx + (pos.x - lane_x0) / ppt);
                        }
                    }
                }
            }
        }
        if resp.double_clicked() {
            if let Some(pos) = resp.interact_pointer_pos() {
                match hit(&p, pos) {
                    Some((ti, ClipRef::Midi(ci), _)) => {
                        self.studio.proj = Some(p.clone());
                        self.studio.sel_clip = Some((ti, ClipRef::Midi(ci)));
                        self.open_piano_roll_selected();
                        p = self.studio.proj.take().unwrap();
                    }
                    Some(_) => {}
                    None => {
                        let row = ((pos.y - tl.min.y + sy) / ROW_H).floor();
                        if row >= 0.0 && (row as usize) < p.tracks.len() && p.tracks[row as usize].kind == TrackKind::Instrument {
                            let ti = row as usize;
                            self.studio.checkpoint(&p);
                            let start = (((sx + (pos.x - lane_x0) / ppt) / bar_ticks).floor().max(0.0) * bar_ticks) as u32;
                            p.tracks[ti].midi.push(MidiClip { name: "Clip".into(), start, len: record::ticks_per_bar(), ..Default::default() });
                            self.studio.sel_clip = Some((ti, ClipRef::Midi(p.tracks[ti].midi.len() - 1)));
                            self.studio.touched(self.frame);
                        }
                    }
                }
            }
        }
        // playhead
        let ph = play_tick.unwrap_or(self.studio.playhead) as f32;
        let x = x_of(ph, sx);
        if x >= lane_x0 && x <= rect.max.x {
            painter.line_segment([pos2(x, ruler.min.y), pos2(x, tl.max.y)], stk(1.5, LIGHT));
            painter.add(Shape::convex_polygon(vec![pos2(x - 6.0, ruler.min.y), pos2(x + 6.0, ruler.min.y), pos2(x, ruler.min.y + 9.0)], LIGHT, Stroke::NONE));
        }
        // follow the playhead while playing
        if let Some(pt) = play_tick {
            let view_ticks = tl.width() / ppt;
            if (pt as f32) > sx + view_ticks * 0.9 || (pt as f32) < sx {
                self.studio.scroll_x = (pt as f32 - view_ticks * 0.1).max(0.0);
            }
        }
        // horizontal scroll bar
        let total = (p.end().max(16 * record::ticks_per_bar()) as f32 + 8.0 * bar_ticks).max(sx + tl.width() / ppt);
        let sb = ui.interact(scroll_bar, Id::new("hscroll"), Sense::click_and_drag());
        painter.rect_filled(scroll_bar, 0.0, PANEL);
        let frac_w = (tl.width() / ppt / total).clamp(0.03, 1.0);
        let frac_x = (sx / total).clamp(0.0, 1.0 - frac_w);
        let thumb = Rect::from_min_size(pos2(scroll_bar.min.x + frac_x * scroll_bar.width(), scroll_bar.min.y), vec2(frac_w * scroll_bar.width(), scroll_bar.height()));
        painter.rect_filled(thumb.shrink2(vec2(0.0, 4.0)), 1.0, Color32::from_rgb(0x45, 0x47, 0x4c));
        if let Some(pp) = sb.interact_pointer_pos() {
            if sb.dragged() || sb.clicked() {
                let f = ((pp.x - scroll_bar.min.x) / scroll_bar.width() - frac_w / 2.0).clamp(0.0, 1.0);
                self.studio.scroll_x = f * total;
            }
        }
        // header column background below the rows; add-track hint
        if p.tracks.is_empty() {
            painter.text(tl.center(), Align2::CENTER_CENTER, "Add a track with + Instrument or + Audio", FontId::proportional(14.0), DIM);
        } else {
            let hint_y = tl.min.y + p.tracks.len() as f32 * ROW_H - sy + 18.0;
            if hint_y < tl.max.y - 10.0 {
                painter.text(pos2(lane_x0 + 12.0, hint_y), Align2::LEFT_TOP, "Double-tap an instrument lane to add a clip. Drag a clip to move it, its right edge to resize.", FontId::proportional(10.0), Color32::from_rgb(0x5d, 0x5d, 0x5a));
            }
        }
        // selected clip bar
        let bar_rect = Rect::from_min_max(pos2(avail.min.x, rect.max.y + 4.0), pos2(avail.max.x, rect.max.y + 42.0));
        ui.painter().rect_filled(bar_rect, 0.0, PANEL);
        let mut bar = ui.new_child(UiBuilder::new().max_rect(bar_rect.shrink2(vec2(8.0, 0.0))).layout(Layout::left_to_right(Align::Center)));
        bar.spacing_mut().item_spacing.x = 4.0;
        {
            let ui = &mut bar;
            let has = self.studio.sel_clip.is_some();
            let info = self.studio.sel_clip.and_then(|(ti, c)| {
                let t = p.tracks.get(ti)?;
                let (name, a, b, kind) = match c {
                    ClipRef::Midi(ci) => t.midi.get(ci).map(|c| (c.name.clone(), c.start, c.end(), "midi"))?,
                    ClipRef::Audio(ci) => t.audio.get(ci).map(|c| (c.name.clone(), c.start, c.end(p.bpm), "audio"))?,
                };
                Some((name, t.name.clone(), a, b, kind))
            });
            ui.allocate_ui_with_layout(vec2(300.0, 36.0), Layout::top_down(Align::Min), |ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                ui.label(RichText::new("SELECTED CLIP").size(8.0).strong().color(DIM));
                match &info {
                    Some((name, track, a, b, kind)) => {
                        ui.horizontal(|ui| {
                            let n: String = name.chars().take(16).collect();
                            ui.label(RichText::new(n).size(13.0).strong().color(TEXT));
                            ui.label(
                                RichText::new(format!(" {track}  {} - {}  {:.1} bars  {kind}", tick_pos(*a), tick_pos(*b), (*b - *a) as f32 / bar_ticks))
                                    .monospace()
                                    .size(9.5)
                                    .color(DIM),
                            );
                        });
                    }
                    None => {
                        ui.label(RichText::new("none (tap a clip)").size(12.0).color(DIM));
                    }
                }
            });
            let bh = 30.0;
            let is_midi = matches!(self.studio.sel_clip, Some((_, ClipRef::Midi(_))));
            if ui.add_enabled(is_midi, btn("Edit notes", Kind::Plain, 74.0, bh)).clicked() {
                self.studio.proj = Some(p.clone());
                self.open_piano_roll_selected();
                p = self.studio.proj.take().unwrap();
            }
            let is_audio = matches!(self.studio.sel_clip, Some((_, ClipRef::Audio(_))));
            if ui
                .add_enabled(is_audio, btn("To BlobTune", if is_audio { Kind::Accent } else { Kind::Plain }, 80.0, bh))
                .on_hover_text("Open this clip in the BlobTune app to fix its pitch and timing note by note")
                .clicked()
            {
                self.studio.proj = Some(p.clone());
                self.send_to_blobtune();
                p = self.studio.proj.take().unwrap();
            }
            let on = self.studio.bt.open;
            if ui.add(btn("From BlobTune", if on { Kind::Light } else { Kind::Plain }, 88.0, bh)).on_hover_text("Bring back what you saved in BlobTune").clicked() {
                self.studio.bt.open = !on;
                self.studio.bt.refresh();
            }
            ui.add_space(6.0);
            if ui.add_enabled(has, btn("Duplicate", Kind::Plain, 70.0, bh)).clicked() {
                self.studio.proj = Some(p.clone());
                self.duplicate_selected_clip();
                p = self.studio.proj.take().unwrap();
            }
            if ui.add_enabled(has, btn("Split at playhead", Kind::Plain, 100.0, bh)).clicked() {
                self.studio.proj = Some(p.clone());
                self.split_selected_clip();
                p = self.studio.proj.take().unwrap();
            }
            ui.add_space(6.0);
            if ui.add_enabled(has, btn("Delete clip", Kind::Danger, 74.0, bh)).clicked() {
                self.studio.proj = Some(p.clone());
                self.delete_selected_clip();
                p = self.studio.proj.take().unwrap();
            }
        }
        ui.allocate_rect(bar_rect, Sense::hover());
        self.studio.proj = Some(p);
        self.track_rename_dialog(ui.ctx());
        self.decay_meters();
    }

    fn decay_meters(&mut self) {
        for (i, m) in self.studio.meters.iter().enumerate() {
            let v = f32::from_bits(m.swap(0, Ordering::Relaxed));
            if let Some(d) = self.studio.meter_disp.get_mut(i) {
                *d = (*d * 0.88).max(v);
            }
        }
        let v = f32::from_bits(self.studio.master_meter.swap(0, Ordering::Relaxed));
        self.studio.master_disp = (self.studio.master_disp * 0.88).max(v);
    }

    fn track_rename_dialog(&mut self, ctx: &egui::Context) {
        let Some((i, mut name)) = self.studio.renaming_track.take() else { return };
        let mut keep = true;
        let mut act: Option<u8> = None;
        egui::Window::new("Track").collapsible(false).resizable(false).anchor(Align2::CENTER_CENTER, vec2(0.0, 0.0)).show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.label("Name");
                ui.add(egui::TextEdit::singleline(&mut name).desired_width(200.0));
            });
            ui.horizontal(|ui| {
                ui.label("Colour");
                for (k, c) in TRACK_COLORS.iter().enumerate() {
                    let (r, resp) = ui.allocate_exact_size(vec2(20.0, 20.0), Sense::click());
                    ui.painter().rect_filled(r, 3.0, *c);
                    if resp.clicked() {
                        act = Some(10 + k as u8);
                    }
                }
            });
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                if ui.button("OK").clicked() {
                    act = Some(0);
                }
                if ui.button("Cancel").clicked() {
                    keep = false;
                }
                ui.add_space(30.0);
                if self.studio.confirm_delete_track == Some(i) {
                    if ui.button(RichText::new("Really delete the track?").color(REC)).clicked() {
                        act = Some(2);
                    }
                } else if ui.button(RichText::new("Delete track").color(REC)).clicked() {
                    self.studio.confirm_delete_track = Some(i);
                }
            });
        });
        match act {
            Some(0) => {
                if let Some(p) = self.studio.proj.as_mut() {
                    if let Some(t) = p.tracks.get_mut(i) {
                        if !name.trim().is_empty() {
                            t.name = name.trim().to_string();
                        }
                    }
                }
                self.studio.touched(self.frame);
                keep = false;
            }
            Some(2) => {
                if let Some(mut p) = self.studio.proj.take() {
                    if i < p.tracks.len() {
                        self.studio.checkpoint(&p);
                        p.tracks.remove(i);
                    }
                    self.studio.proj = Some(p);
                }
                self.studio.sel_track = None;
                self.studio.sel_clip = None;
                self.studio.armed = None;
                self.studio.linked = None;
                self.studio.confirm_delete_track = None;
                self.studio.touched(self.frame);
                keep = false;
            }
            Some(k) if k >= 10 => {
                if let Some(p) = self.studio.proj.as_mut() {
                    if let Some(t) = p.tracks.get_mut(i) {
                        t.color = k - 10;
                    }
                }
                self.studio.touched(self.frame);
            }
            _ => {}
        }
        if keep {
            self.studio.renaming_track = Some((i, name));
        } else {
            self.studio.confirm_delete_track = None;
        }
    }

    // ------------------------------------------------------------ mixer

    fn mixer(&mut self, ui: &mut Ui) {
        let Some(mut p) = self.studio.proj.take() else { return };
        let mut changed = false;
        let mut undo_point = false;
        // the effect panel open below the strips, if its slot still exists
        if let Some((o, k)) = self.studio.fx_open {
            if fx_list(&mut p, o).map(|v| k >= v.len()).unwrap_or(true) {
                self.studio.fx_open = None;
            }
        }
        let panel = self.studio.fx_open.is_some();
        let full = ui.available_rect_before_wrap();
        let h = full.height().max(420.0);
        let panel_w = if panel { 540.0_f32.min(full.width() * 0.5) } else { 0.0 };
        let ret_names: Vec<String> = p.returns.iter().map(|b| b.name.chars().take(3).collect()).collect();
        let mut clicks: Vec<(FxOwner, FxClick)> = vec![];
        let kinds: Vec<String> = p.tracks.iter().enumerate().map(|(i, t)| format!("{} {}", if t.kind == TrackKind::Instrument { "SYNTH" } else { "AUDIO" }, i + 1)).collect();
        let fed: Vec<String> = (0..p.returns.len())
            .map(|k| {
                let v: Vec<&str> = p.tracks.iter().filter(|t| t.sends.get(k).copied().unwrap_or(0.0) > 0.0001).map(|t| t.name.as_str()).collect();
                if v.is_empty() { "nothing yet".to_string() } else { v.join(", ") }
            })
            .collect();
        let strips_rect = Rect::from_min_max(full.min, pos2(full.max.x - panel_w - if panel { 6.0 } else { 0.0 }, full.min.y + h));
        let mut strips_ui = ui.new_child(UiBuilder::new().max_rect(strips_rect).layout(Layout::left_to_right(Align::Min)));
        ScrollArea::horizontal().id_salt("mixer").auto_shrink([false, false]).show(&mut strips_ui, |ui| {
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                let any_solo = p.tracks.iter().any(|t| t.solo);
                for i in 0..p.tracks.len() {
                    let meter = self.studio.meter_disp.get(i).copied().unwrap_or(0.0);
                    let sel = self.studio.sel_track == Some(i);
                    let open = self.studio.fx_open.filter(|o| o.0 == FxOwner::Track(i)).map(|o| o.1);
                    let t = &mut p.tracks[i];
                    let heard = !t.mute && (!any_solo || t.solo);
                    let r = strip(
                        ui,
                        h,
                        StripIn {
                            kind: StripKind::Track,
                            sub: &kinds[i],
                            fed_by: "",
                            name: &t.name,
                            col: track_color(t.color),
                            sel,
                            vol: &mut t.volume,
                            pan: Some(&mut t.pan),
                            mute: &mut t.mute,
                            solo: Some(&mut t.solo),
                            meter,
                            heard,
                            fx: &mut t.fx,
                            open,
                            sends: Some((&mut t.sends, &ret_names)),
                        },
                    );
                    changed |= r.changed;
                    if r.clicked {
                        self.studio.sel_track = Some(i);
                    }
                    if let Some(c) = r.fx {
                        clicks.push((FxOwner::Track(i), c));
                    }
                }
                ui.add_space(8.0);
                for k in 0..p.returns.len() {
                    let open = self.studio.fx_open.filter(|o| o.0 == FxOwner::Return(k)).map(|o| o.1);
                    let b = &mut p.returns[k];
                    let heard = !b.mute;
                    let name = format!("RET {}", b.name.to_uppercase());
                    let sub = format!("RETURN {}", (b'A' + k as u8) as char);
                    let r = strip(
                        ui,
                        h,
                        StripIn { kind: StripKind::Return, sub: &sub, fed_by: &fed[k], name: &name, col: Color32::from_rgb(0x8e, 0x8d, 0x88), sel: false, vol: &mut b.volume, pan: None, mute: &mut b.mute, solo: None, meter: 0.0, heard, fx: &mut b.fx, open, sends: None },
                    );
                    changed |= r.changed;
                    if let Some(c) = r.fx {
                        clicks.push((FxOwner::Return(k), c));
                    }
                }
                ui.add_space(8.0);
                let m = self.studio.master_disp;
                let open = self.studio.fx_open.filter(|o| o.0 == FxOwner::Master).map(|o| o.1);
                let mut no_mute = false;
                let r = strip(ui, h, StripIn { kind: StripKind::Master, sub: "STEREO OUT", fed_by: "", name: "MASTER", col: LIGHT, sel: false, vol: &mut p.master, pan: None, mute: &mut no_mute, solo: None, meter: m, heard: true, fx: &mut p.master_fx, open, sends: None });
                changed |= r.changed;
                if let Some(c) = r.fx {
                    clicks.push((FxOwner::Master, c));
                }
            });
        });
        for (o, c) in clicks {
            match c {
                FxClick::Open(k) => {
                    self.studio.fx_open = if self.studio.fx_open == Some((o, k)) { None } else { Some((o, k)) };
                }
                FxClick::Toggle(k) => {
                    if let Some(v) = fx_list(&mut p, o) {
                        if let Some(sl) = v.get_mut(k) {
                            sl.on = !sl.on;
                            changed = true;
                        }
                    }
                }
                FxClick::Add(kind) => {
                    let before = p.clone();
                    if let Some(v) = fx_list(&mut p, o) {
                        if v.len() < MAX_FX {
                            v.push(FxSlot::new(kind));
                            let k = v.len() - 1;
                            self.studio.checkpoint(&before);
                            self.studio.fx_open = Some((o, k));
                            changed = true;
                        }
                    }
                }
            }
        }
        if let Some((o, k)) = self.studio.fx_open {
            let pr = Rect::from_min_max(pos2(full.max.x - panel_w, full.min.y), pos2(full.max.x, full.min.y + h));
            let mut ui_p = ui.new_child(UiBuilder::new().max_rect(pr).layout(Layout::top_down(Align::Min)));
            let ui = &mut ui_p;
            let title = match o {
                FxOwner::Track(i) => p.tracks.get(i).map(|t| t.name.clone()).unwrap_or_default(),
                FxOwner::Return(i) => p.returns.get(i).map(|b| format!("Return {}", b.name)).unwrap_or_default(),
                FxOwner::Master => "Master".into(),
            };
            let before = p.clone();
            let act = match fx_list(&mut p, o) {
                Some(v) => fx_panel(ui, &title, v, k),
                None => PanelAct::None,
            };
            match act {
                PanelAct::None => {}
                PanelAct::Changed => changed = true,
                PanelAct::Close => self.studio.fx_open = None,
                PanelAct::Select(nk) => self.studio.fx_open = Some((o, nk)),
                PanelAct::Structure(nk) => {
                    self.studio.checkpoint(&before);
                    undo_point = true;
                    self.studio.fx_open = nk.map(|nk| (o, nk));
                    changed = true;
                }
            }
        }
        let _ = undo_point;
        ui.allocate_rect(Rect::from_min_size(full.min, vec2(full.width(), h)), Sense::hover());
        if changed {
            self.studio.touched(self.frame);
        }
        self.studio.proj = Some(p);
        self.decay_meters();
    }

    // ------------------------------------------------------------ export

    fn studio_export_panel(&mut self, ui: &mut Ui) {
        Frame::new().fill(PANEL).stroke(stk(1.0, EDGE)).corner_radius(4.0).inner_margin(Margin::same(8)).show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new("EXPORT THE MIX").size(11.0).strong().color(DIM));
                let o = &mut self.studio.opts;
                for f in Format::ALL {
                    let on = o.format == f;
                    let b = egui::Button::new(RichText::new(f.label()).strong().color(if on { BG } else { TEXT })).fill(if on { ACCENT } else { PANEL2 });
                    if ui.add(b).clicked() {
                        o.format = f;
                    }
                }
                if o.format != Format::Midi {
                    combo(ui, "sexp_sr", 90.0, &mut o.sample_rate, &[(44100, "44.1 kHz"), (48000, "48 kHz")]);
                }
                match o.format {
                    Format::Wav => {
                        combo(ui, "sexp_wb", 100.0, &mut o.wav_bits, &WavBits::ALL.map(|b| (b, b.label())));
                    }
                    Format::Flac => {
                        combo(ui, "sexp_fb", 80.0, &mut o.flac_bits, &[(16, "16-bit"), (24, "24-bit")]);
                    }
                    Format::Mp3 => {
                        combo(ui, "sexp_mb", 90.0, &mut o.mp3_kbps, &[(128, "128 kbps"), (192, "192 kbps"), (320, "320 kbps")]);
                    }
                    Format::Midi => {
                        ui.label(RichText::new("one track per instrument track").size(10.5).color(DIM));
                    }
                }
                if o.format != Format::Midi {
                    ui.checkbox(&mut o.normalize, "Normalize");
                }
                if let Some(job) = &self.studio.job {
                    let pr = job.progress.load(Ordering::Relaxed) as f32 / 1000.0;
                    ui.add(egui::ProgressBar::new(pr).desired_width(160.0).text(format!("{:.0}%", pr * 100.0)));
                    if ui.button("Cancel").clicked() {
                        job.cancel.store(true, Ordering::Relaxed);
                    }
                } else if ui.add(egui::Button::new(RichText::new("EXPORT").strong().color(BG)).fill(ACCENT)).clicked() {
                    self.start_studio_export();
                }
            });
            ui.label(RichText::new("Muted tracks are left out. Exported files appear on the FILES page (and in Download/Klarum 2 on a phone).").size(10.0).color(DIM));
        });
    }

    fn start_studio_export(&mut self) {
        let (Some(root), Some(mut p)) = (self.user_root.clone(), self.studio.proj.clone()) else { return };
        p.key_mask = self.project_key();
        if p.end() == 0 {
            self.message = "The project is empty.".into();
            return;
        }
        let opt = self.studio.opts.clone();
        let bank = self.shared.bank.clone();
        let label = format!("{} ({})", p.name, opt.format.label());
        let name = p.name.clone();
        self.studio.job = Some(Job::spawn(label, root, name, opt.format.ext(), move |pr, c| export::encode_project(&p, &bank, &opt, pr, c)));
    }

    fn poll_studio_export(&mut self) {
        let Some(res) = self.studio.job.as_ref().and_then(|j| j.take_result()) else { return };
        self.studio.job = None;
        self.rec_exports_dirty();
        match res {
            Ok(path) => {
                #[cfg(target_os = "android")]
                {
                    let name = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                    let ext = path.extension().map(|e| e.to_string_lossy().to_string()).unwrap_or_default();
                    let ps = path.to_string_lossy().to_string();
                    self.message = match crate::android::call_strings("saveToDownloads", &[&ps, &name, export::mime_for(&ext)]) {
                        Some(w) if !w.starts_with("error:") => format!("Exported {name}. Saved to {w}."),
                        _ => format!("Exported {name} (FILES page)."),
                    };
                }
                #[cfg(not(target_os = "android"))]
                {
                    self.message = format!("Exported {}", path.display());
                }
            }
            Err(e) => self.message = format!("Export failed: {e}"),
        }
    }
}

pub fn cache_entry(a: &audiofile::Audio, out_sr: u32) -> CachedAudio {
    CachedAudio {
        data: Arc::new(audiofile::resample(a, out_sr)),
        sr: out_sr,
        peaks: audiofile::peaks(&a.data, (a.sr / 100).max(1) as usize),
        seconds: a.seconds(),
    }
}

/// One mixer channel strip. Returns (changed, clicked the name).
#[allow(clippy::too_many_arguments)]
/// Who owns an effect list in the mixer.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum FxOwner {
    Track(usize),
    Return(usize),
    Master,
}

fn fx_list(p: &mut Project, o: FxOwner) -> Option<&mut Vec<FxSlot>> {
    match o {
        FxOwner::Track(i) => p.tracks.get_mut(i).map(|t| &mut t.fx),
        FxOwner::Return(i) => p.returns.get_mut(i).map(|b| &mut b.fx),
        FxOwner::Master => Some(&mut p.master_fx),
    }
}

#[derive(Clone, Copy)]
enum FxClick {
    Open(usize),
    Toggle(usize),
    Add(MixFx),
}

#[derive(Clone, Copy, PartialEq)]
enum StripKind {
    Track,
    Return,
    Master,
}

struct StripIn<'a> {
    kind: StripKind,
    /// The line under the name: "SYNTH 1", "RETURN A", "STEREO OUT".
    sub: &'a str,
    /// Return strips: the tracks that send to it.
    fed_by: &'a str,
    name: &'a str,
    col: Color32,
    sel: bool,
    vol: &'a mut f32,
    pan: Option<&'a mut f32>,
    mute: &'a mut bool,
    solo: Option<&'a mut bool>,
    meter: f32,
    heard: bool,
    fx: &'a mut Vec<FxSlot>,
    /// The slot whose panel is open.
    open: Option<usize>,
    /// Send levels and the return names.
    sends: Option<(&'a mut Vec<f32>, &'a [String])>,
}

struct StripOut {
    changed: bool,
    clicked: bool,
    fx: Option<FxClick>,
}

/// The menu of effects to add.
fn fx_menu(ui: &mut Ui) -> Option<MixFx> {
    let mut pick = None;
    let mut group = "";
    for (g, k) in MixFx::all() {
        if g != group {
            if !group.is_empty() {
                ui.separator();
            }
            ui.label(RichText::new(g).size(10.0).strong().color(DIM));
            group = g;
        }
        if ui.button(RichText::new(k.name()).size(11.5)).clicked() {
            pick = Some(k);
            ui.close_menu();
        }
    }
    pick
}

/// Fader position (0..1, bottom to top) of a volume (0..1.5, 1 = 0 dB).
fn fader_pos(v: f32) -> f32 {
    (v / 1.5).clamp(0.0, 1.0).powf(0.5)
}

fn strip(ui: &mut Ui, h: f32, s: StripIn) -> StripOut {
    let mut out = StripOut { changed: false, clicked: false, fx: None };
    let w = if s.kind == StripKind::Master { 118.0 } else { 106.0 };
    let (rect, _) = ui.allocate_exact_size(vec2(w, h), Sense::hover());
    let pt = ui.painter().clone();
    pt.rect_filled(rect, 0.0, if s.sel { Color32::from_rgb(0x1e, 0x1f, 0x22) } else { PANEL });
    pt.rect_filled(Rect::from_min_size(rect.min, vec2(rect.width(), 3.0)), 0.0, s.col);
    let inner = rect.shrink2(vec2(6.0, 0.0));
    let mut c = ui.new_child(UiBuilder::new().max_rect(Rect::from_min_max(pos2(inner.left(), rect.top() + 8.0), pos2(inner.right(), rect.bottom() - 4.0))).layout(Layout::top_down(Align::Min)));
    c.spacing_mut().item_spacing = vec2(3.0, 2.0);
    // name and what the strip is
    let short: String = s.name.chars().take(13).collect();
    if c.add(egui::Label::new(RichText::new(short).size(12.5).strong().color(if s.heard { TEXT } else { DIM })).sense(Sense::click())).clicked() {
        out.clicked = true;
    }
    c.label(RichText::new(s.sub).size(8.0).strong().color(DIM));
    c.add_space(4.0);
    c.horizontal(|ui| {
        ui.label(RichText::new("INSERTS").size(8.0).strong().color(DIM));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.label(RichText::new(format!("{}/{MAX_FX}", s.fx.len())).monospace().size(8.5).color(DIM));
        });
    });
    // insert slots: all 8 rows, so they line up across strips
    let slot_h = 19.0;
    for k in 0..MAX_FX {
        let (row, _) = c.allocate_exact_size(vec2(inner.width(), slot_h), Sense::hover());
        if let Some(sl) = s.fx.get(k) {
            let led = Rect::from_min_size(row.min, vec2(18.0, slot_h));
            let name = Rect::from_min_max(pos2(row.left() + 20.0, row.top()), row.max);
            let lr = c.interact(led, c.id().with(("led", k)), Sense::click()).on_hover_text("On / off (bypass)");
            pt.rect_filled(led, 2.0, BTN);
            pt.rect_filled(Rect::from_center_size(led.center(), vec2(7.0, 7.0)), 0.0, if sl.on { LED } else { LED_OFF });
            if lr.clicked() {
                out.fx = Some(FxClick::Toggle(k));
            }
            let open = s.open == Some(k);
            let nr = c.interact(name, c.id().with(("slot", k)), Sense::click()).on_hover_text(sl.kind.name());
            pt.rect_filled(name, 2.0, if open { ACCENT_BG } else if sl.on { Color32::from_rgb(0x2b, 0x2c, 0x30) } else { Color32::from_rgb(0x1f, 0x20, 0x23) });
            if open {
                pt.rect_stroke(name, 2.0, stk(1.5, ACCENT), StrokeKind::Inside);
            }
            let tc = if open { Color32::from_rgb(0xf3, 0xe2, 0xc2) } else if sl.on { TEXT } else { Color32::from_rgb(0x6a, 0x6b, 0x6e) };
            let g = pt.layout_no_wrap(sl.kind.short().to_string(), FontId::proportional(10.0), tc);
            let gp = pos2(name.left() + 6.0, name.center().y - g.size().y / 2.0);
            let gw = g.size().x;
            pt.with_clip_rect(name).galley(gp, g, tc);
            if !sl.on {
                pt.line_segment([pos2(gp.x, name.center().y), pos2(gp.x + gw, name.center().y)], stk(1.0, tc));
            }
            if nr.clicked() {
                out.fx = Some(FxClick::Open(k));
            }
        } else if k == s.fx.len() {
            let b = egui::Button::new(RichText::new("+ FX").size(10.0).color(DIM)).fill(Color32::TRANSPARENT).stroke(stk(1.0, Color32::from_rgb(0x44, 0x46, 0x4b))).corner_radius(2.0);
            let mut cu = c.new_child(UiBuilder::new().max_rect(row));
            egui::menu::menu_custom_button(&mut cu, b.min_size(row.size()), |ui| {
                if let Some(k) = fx_menu(ui) {
                    out.fx = Some(FxClick::Add(k));
                }
            });
        } else {
            pt.rect_stroke(row, 2.0, stk(1.0, Color32::from_rgb(0x24, 0x25, 0x28)), StrokeKind::Inside);
            pt.text(pos2(row.left() + 5.0, row.center().y), Align2::LEFT_CENTER, format!("{}", k + 1), FontId::monospace(8.0), Color32::from_rgb(0x45, 0x47, 0x4c));
        }
    }
    c.add_space(6.0);
    // sends, or where a return is fed from, or the master's routing
    let cap_row = |ui: &mut Ui, t: &str| {
        ui.label(RichText::new(t).size(8.0).strong().color(DIM));
    };
    match (s.kind, s.sends) {
        (_, Some((sends, names))) => {
            cap_row(&mut c, "SENDS");
            for (k, n) in names.iter().enumerate() {
                if sends.len() <= k {
                    sends.resize(k + 1, 0.0);
                }
                c.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 2.0;
                    ui.add_sized(vec2(20.0, 18.0), egui::Label::new(RichText::new(n).size(9.0).color(DIM)));
                    if let Some(v) = flat_bar(ui, ("send", s.name, k), 50.0, sends[k], 0.0, 1.0, 0.0, false) {
                        sends[k] = v;
                        out.changed = true;
                    }
                    let db = if sends[k] <= 0.0001 { "-inf".to_string() } else { format!("{:.0}", 20.0 * sends[k].log10()) };
                    ui.label(RichText::new(db).monospace().size(8.5).color(DIM));
                });
            }
        }
        (StripKind::Return, None) => {
            cap_row(&mut c, "SOURCE");
            c.label(RichText::new("FED BY sends").size(8.0).color(DIM));
            c.add_sized(vec2(inner.width(), 18.0), egui::Label::new(RichText::new(s.fed_by).size(9.0).color(TEXT)).truncate());
        }
        _ => {
            cap_row(&mut c, "ROUTING");
            c.label(RichText::new("OUT  speakers").size(9.0).color(TEXT));
            c.label(RichText::new("EXPORT  WAV").size(9.0).color(DIM));
        }
    }
    // pan
    c.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 2.0;
        ui.add_sized(vec2(20.0, 18.0), egui::Label::new(RichText::new("Pan").size(9.0).color(DIM)));
        match s.pan {
            Some(p) => {
                if let Some(v) = flat_bar(ui, ("pan", s.name), 50.0, *p, -1.0, 1.0, 0.0, true) {
                    *p = v;
                    out.changed = true;
                }
                let t = if p.abs() < 0.01 { "C".to_string() } else if *p < 0.0 { format!("L{:.0}", -*p * 50.0) } else { format!("R{:.0}", *p * 50.0) };
                ui.label(RichText::new(t).monospace().size(8.5).color(DIM));
            }
            None => {
                ui.label(RichText::new("-").size(9.0).color(DIM));
            }
        }
    });
    c.add_space(2.0);
    // mute / solo
    c.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 3.0;
        let bw = (inner.width() - 3.0) / 2.0;
        if s.kind != StripKind::Master {
            let m = s.mute;
            let mb = egui::Button::new(RichText::new("M").size(11.0).strong().color(if *m { INK } else { TEXT }))
                .fill(if *m { Color32::from_rgb(0xc9, 0x90, 0x2f) } else { BTN })
                .stroke(stk(1.0, BTN_EDGE))
                .corner_radius(2.0)
                .min_size(vec2(bw, 22.0));
            if ui.add(mb).on_hover_text("Mute").clicked() {
                *m = !*m;
                out.changed = true;
            }
            if let Some(so) = s.solo {
                let sb = egui::Button::new(RichText::new("S").size(11.0).strong().color(if *so { INK } else { TEXT }))
                    .fill(if *so { LIGHT } else { BTN })
                    .stroke(stk(1.0, BTN_EDGE))
                    .corner_radius(2.0)
                    .min_size(vec2(bw, 22.0));
                if ui.add(sb).on_hover_text("Solo").clicked() {
                    *so = !*so;
                    out.changed = true;
                }
            }
        } else {
            ui.add_space(22.0);
        }
    });
    c.add_space(4.0);
    // fader with a dB scale, and the meter
    let vol = s.vol;
    let fr = c.available_rect_before_wrap();
    let fh = (fr.height() - 22.0).max(40.0);
    let area = Rect::from_min_size(fr.min, vec2(inner.width(), fh));
    let scale_x = area.left() + 16.0;
    let track = Rect::from_min_max(pos2(area.left() + 30.0, area.top() + 8.0), pos2(area.left() + 34.0, area.bottom() - 8.0));
    let y_of = |v: f32| track.bottom() - fader_pos(v) * track.height();
    for (v, l) in [(1.413, "+3"), (1.0, "0"), (0.5, "-6"), (0.25, "-12"), (0.063, "-24"), (0.004, "-48"), (0.0, "-inf")] {
        let y = y_of(v);
        pt.text(pos2(scale_x + 6.0, y), Align2::RIGHT_CENTER, l, FontId::monospace(7.5), Color32::from_rgb(0x6a, 0x6c, 0x71));
        pt.line_segment([pos2(scale_x + 9.0, y), pos2(scale_x + 12.0, y)], stk(1.0, Color32::from_rgb(0x45, 0x47, 0x4c)));
    }
    pt.rect_filled(track, 1.0, Color32::from_rgb(0x0b, 0x0c, 0x0c));
    let cap = Rect::from_center_size(pos2(track.center().x, y_of(*vol)), vec2(28.0, 15.0));
    let fresp = c.interact(Rect::from_min_max(pos2(area.left() + 14.0, area.top()), pos2(area.left() + 52.0, area.bottom())), c.id().with("fader"), Sense::click_and_drag());
    if fresp.dragged() {
        let fine = c.input(|i| i.modifiers.shift);
        let f = (fader_pos(*vol) - fresp.drag_delta().y / track.height() * if fine { 0.2 } else { 1.0 }).clamp(0.0, 1.0);
        *vol = f * f * 1.5;
        out.changed = true;
    }
    if fresp.double_clicked() {
        *vol = 1.0;
        out.changed = true;
    }
    pt.rect_filled(cap, 2.0, if fresp.dragged() { Color32::WHITE } else { LIGHT });
    pt.line_segment([pos2(cap.left() + 3.0, cap.center().y), pos2(cap.right() - 3.0, cap.center().y)], stk(1.0, Color32::from_rgb(0x55, 0x55, 0x52)));
    // meter: two columns
    let mx = area.right() - 18.0;
    for k in 0..2 {
        let mr = Rect::from_min_max(pos2(mx + k as f32 * 8.0, track.top()), pos2(mx + k as f32 * 8.0 + 6.0, track.bottom()));
        meter(&pt, mr, fader_pos(s.meter.min(1.5)));
    }
    c.allocate_rect(area, Sense::hover());
    // values: fader dB, meter level
    let db = if *vol <= 0.0001 { "-inf dB".to_string() } else { format!("{:+.1} dB", 20.0 * vol.log10()) };
    let lv = if s.meter <= 0.0001 { "-inf".to_string() } else { format!("{:.1}", 20.0 * s.meter.log10()) };
    let vr = Rect::from_min_size(pos2(area.left(), area.bottom() + 2.0), vec2(inner.width(), 18.0));
    pt.rect_filled(vr, 2.0, FIELD);
    pt.text(pos2(vr.left() + 5.0, vr.center().y), Align2::LEFT_CENTER, db, FontId::monospace(10.0), TEXT);
    pt.text(pos2(vr.right() - 5.0, vr.center().y), Align2::RIGHT_CENTER, lv, FontId::monospace(8.5), DIM);
    out
}

enum PanelAct {
    None,
    Changed,
    Close,
    /// Show another slot of the same chain.
    Select(usize),
    /// Slots were added, moved or removed; the panel now shows this slot (None = closed).
    Structure(Option<usize>),
}

/// The open effect's controls, docked on the right of the mixer.
fn fx_panel(ui: &mut Ui, owner: &str, v: &mut Vec<FxSlot>, k: usize) -> PanelAct {
    let mut act = PanelAct::None;
    let r = ui.max_rect();
    ui.painter().rect_filled(r, 0.0, PANEL);
    ui.painter().rect_filled(Rect::from_min_size(r.min, vec2(r.width(), 3.0)), 0.0, ACCENT);
    let mut c = ui.new_child(UiBuilder::new().max_rect(r.shrink2(vec2(10.0, 8.0)).translate(vec2(0.0, 3.0))).layout(Layout::top_down(Align::Min)));
    let ui = &mut c;
    let n = v.len();
    let h = 28.0;
    ui.horizontal(|ui| {
        let sl = &mut v[k];
        if led_toggle(ui, &mut sl.on, "ON", 44.0, h) {
            act = PanelAct::Changed;
        }
        ui.add_space(6.0);
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            ui.label(RichText::new(sl.kind.name().to_uppercase()).size(17.0).strong().color(if sl.on { TEXT } else { DIM }));
            ui.label(RichText::new(format!("on {owner} - insert {} of {n}", k + 1)).size(9.5).color(DIM));
        });
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if button(ui, "Close", Kind::Plain, 56.0, h) {
                act = PanelAct::Close;
            }
        });
    });
    ui.add_space(6.0);
    // the chain: tap a slot to show it, move this one earlier / later
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 3.0;
        ui.add_sized(vec2(40.0, 24.0), egui::Label::new(RichText::new("CHAIN").size(8.0).strong().color(DIM)));
        for (j, sl) in v.iter().enumerate() {
            let on = j == k;
            let t = RichText::new(format!("{} {}", j + 1, sl.kind.short())).size(10.0).strong().color(if on { ACCENT } else if sl.on { TEXT } else { DIM });
            let t = if sl.on { t } else { t.strikethrough() };
            let b = egui::Button::new(t).fill(if on { ACCENT_BG } else { BTN }).stroke(stk(1.0, if on { ACCENT } else { BTN_EDGE })).corner_radius(2.0).min_size(vec2(64.0, 24.0));
            if ui.add(b).clicked() && !on {
                act = PanelAct::Select(j);
            }
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if ui.add_enabled(k + 1 < n, btn("Later >", Kind::Plain, 56.0, 24.0)).on_hover_text("Run this effect later in the chain").clicked() {
                act = PanelAct::Structure(Some(k + 1));
            }
            if ui.add_enabled(k > 0, btn("< Earlier", Kind::Plain, 60.0, 24.0)).on_hover_text("Run this effect earlier in the chain").clicked() {
                act = PanelAct::Structure(Some(k - 1));
            }
        });
    });
    ui.add_space(4.0);
    ui.painter().line_segment([pos2(ui.max_rect().left(), ui.cursor().top()), pos2(ui.max_rect().right(), ui.cursor().top())], stk(1.0, Color32::from_rgb(0x26, 0x28, 0x2b)));
    ui.add_space(8.0);
    if let PanelAct::Structure(Some(nk)) = act {
        v.swap(k, nk);
        return act;
    }
    let sl = &mut v[k];
    let defs = sl.kind.params();
    if sl.params.len() < defs.len() {
        sl.params = sl.values();
    }
    // choices and switches first, then the knobs
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(14.0, 8.0);
        for (pi, info) in defs.iter().enumerate() {
            if matches!(info.unit, crate::patch::Unit::Choice(_) | crate::patch::Unit::Bool) && fx_param(ui, ("mixfx", owner, k, pi), info, &mut sl.params[pi]) {
                act = PanelAct::Changed;
            }
        }
    });
    ui.add_space(6.0);
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(10.0, 8.0);
        for (pi, info) in defs.iter().enumerate() {
            if !matches!(info.unit, crate::patch::Unit::Choice(_) | crate::patch::Unit::Bool) && fx_param(ui, ("mixfx", owner, k, pi), info, &mut sl.params[pi]) {
                act = PanelAct::Changed;
            }
        }
    });
    if sl.kind == MixFx::AutoTune {
        ui.add_space(8.0);
        ui.label(
            RichText::new("Speed 0 ms is the hard robot effect; slower is more natural. Humanize lets vibrato through. Project key comes from the progression on the CHORDS page. About 25 ms of delay while playing (made up for when exporting).")
                .size(10.0)
                .color(DIM),
        );
    }
    // bottom: reset, remove
    let bottom = ui.max_rect().bottom();
    let mut b = ui.new_child(UiBuilder::new().max_rect(Rect::from_min_max(pos2(ui.max_rect().left(), bottom - 30.0), pos2(ui.max_rect().right(), bottom))).layout(Layout::left_to_right(Align::Center)));
    if b.add(btn("Reset", Kind::Plain, 64.0, h)).on_hover_text("Back to the default values").clicked() {
        v[k].params = v[k].kind.defaults();
        act = PanelAct::Changed;
    }
    if button(&mut b, "Remove", Kind::Danger, 64.0, h) {
        v.remove(k);
        act = PanelAct::Structure(None);
    }
    b.label(RichText::new("Tap a slot's LED to bypass it.").size(9.5).color(DIM));
    act
}

/// One value of an effect: a list for choices, a switch for on/off, otherwise a knob.
fn fx_param(ui: &mut Ui, salt: impl std::hash::Hash + Copy, info: &crate::patch::Info, v: &mut f32) -> bool {
    use crate::patch::Unit;
    match info.unit {
        Unit::Choice(c) => {
            let mut ch = false;
            ui.vertical(|ui| {
                ui.add_space(6.0);
                ui.label(RichText::new(info.name.to_uppercase()).size(10.0).color(DIM));
                let mut idx = v.round().max(0.0) as usize;
                if combo_idx(ui, salt, 96.0, &mut idx, c) {
                    *v = idx as f32;
                    ch = true;
                }
            });
            ch
        }
        Unit::Bool => {
            let mut ch = false;
            ui.vertical(|ui| {
                ui.add_space(6.0);
                ui.label(RichText::new(info.name.to_uppercase()).size(10.0).color(DIM));
                let mut b = *v > 0.5;
                let label = if b { "ON" } else { "OFF" };
                if tog(ui, &mut b, label) {
                    *v = if b { 1.0 } else { 0.0 };
                    ch = true;
                }
            });
            ch
        }
        _ => {
            let n = info.to_norm(*v);
            let zero = if info.min < 0.0 && info.max > 0.0 { info.to_norm(0.0) } else { 0.0 };
            let (_, target, _, reset) = knob_core(ui, Id::new(salt), n, zero, &info.name.to_uppercase(), &info.fmt(*v), &[], None);
            let nv = if reset { info.default } else if let Some(t) = target { info.from_norm(t) } else { *v };
            if nv != *v {
                *v = nv;
                true
            } else {
                false
            }
        }
    }
}

#[allow(dead_code)]
fn unused() -> f64 {
    now_secs()
}

/// "bar.beat.tick" of a project tick (ticks shown as thousandths of a beat).
fn tick_pos(t: u32) -> String {
    let beats = t / PPQ;
    let bpb = record::BEATS_PER_BAR;
    format!("{}.{}.{:03}", beats / bpb + 1, beats % bpb + 1, (t % PPQ) * 1000 / PPQ)
}

/// A lighter version of a track colour (notes and waveforms inside clips).
fn lighten(c: Color32) -> Color32 {
    let f = |v: u8| v as u16 + (255 - v as u16) * 45 / 100;
    Color32::from_rgb(f(c.r()) as u8, f(c.g()) as u8, f(c.b()) as u8)
}

/// A clip: tinted body, a header strip in the track colour with the name, amber outline when selected.
fn clip_box(painter: &egui::Painter, r: Rect, pr: Rect, col: Color32, sel: bool, name: &str, muted: bool) {
    let body = Color32::from_rgb((col.r() as u16 * 22 / 100 + 0x12 * 78 / 100) as u8, (col.g() as u16 * 22 / 100 + 0x13 * 78 / 100) as u8, (col.b() as u16 * 22 / 100 + 0x14 * 78 / 100) as u8);
    painter.rect_filled(pr, 1.0, body);
    let head = Rect::from_min_max(r.min, pos2(r.max.x, r.min.y + 14.0)).intersect(pr);
    painter.rect_filled(head, 1.0, col);
    let label = if muted { format!("{name}   (track muted)") } else { name.to_string() };
    painter.with_clip_rect(head).text(pos2(r.min.x.max(pr.min.x) + 5.0, head.center().y), Align2::LEFT_CENTER, label, FontId::proportional(9.5), INK);
    if sel {
        painter.rect_stroke(pr, 1.0, stk(2.0, ACCENT), StrokeKind::Inside);
    }
}

/// A small type tag (SYNTH, AUDIO, KEYS): text in a thin box.
fn tag(ui: &mut Ui, text: &str, col: Color32) -> Response {
    let font = FontId::proportional(8.0);
    let g = ui.painter().layout_no_wrap(text.to_string(), font.clone(), col);
    let (r, resp) = ui.allocate_exact_size(vec2(g.size().x + 8.0, 13.0), Sense::hover());
    ui.painter().rect_stroke(r, 0.0, stk(1.0, if col == DIM { Color32::from_rgb(0x44, 0x46, 0x4b) } else { col }), StrokeKind::Inside);
    ui.painter().text(r.center(), Align2::CENTER_CENTER, text, font, col);
    resp
}

/// Mute / solo / record buttons: filled with `on_col` when on.
fn msr(text: &str, on: bool, on_col: Color32, on_text: Color32) -> egui::Button<'static> {
    egui::Button::new(RichText::new(text).size(11.0).strong().color(if on { on_text } else { TEXT }))
        .fill(if on { on_col } else { BTN })
        .stroke(stk(1.0, if on { on_col } else { BTN_EDGE }))
        .corner_radius(2.0)
        .min_size(vec2(25.0, 22.0))
}

/// A flat bar slider: a thin track, a fill (from the left, or from the middle when `centre`)
/// and a light thumb. Drag sideways; double-click = `default`. Returns the new value.
#[allow(clippy::too_many_arguments)]
pub(super) fn flat_bar(ui: &mut Ui, salt: impl std::hash::Hash, w: f32, v: f32, lo: f32, hi: f32, default: f32, centre: bool) -> Option<f32> {
    let (r, _) = ui.allocate_exact_size(vec2(w, 20.0), Sense::hover());
    let resp = ui.interact(r, ui.id().with(salt), Sense::click_and_drag());
    let f = |x: f32| ((x - lo) / (hi - lo)).clamp(0.0, 1.0);
    let mut out = None;
    if resp.dragged() {
        let fine = ui.input(|i| i.modifiers.shift);
        let d = resp.drag_delta().x / (w - 6.0) * (hi - lo) * if fine { 0.2 } else { 1.0 };
        out = Some((v + d).clamp(lo, hi));
    }
    if resp.double_clicked() {
        out = Some(default);
    }
    let v = out.unwrap_or(v);
    let p = ui.painter();
    let track = Rect::from_min_max(pos2(r.left() + 3.0, r.center().y - 1.5), pos2(r.right() - 3.0, r.center().y + 1.5));
    p.rect_filled(track, 0.0, Color32::from_rgb(0x2a, 0x2c, 0x30));
    let x = track.left() + track.width() * f(v);
    let x0 = if centre { track.left() + track.width() * f(0.0) } else { track.left() };
    p.rect_filled(Rect::from_min_max(pos2(x0.min(x), track.top()), pos2(x0.max(x), track.bottom())), 0.0, Color32::from_rgb(0x8a, 0x88, 0x82));
    if centre {
        p.line_segment([pos2(x0, r.top() + 4.0), pos2(x0, r.bottom() - 4.0)], stk(1.0, EDGE));
    }
    let thumb = Rect::from_center_size(pos2(x, r.center().y), vec2(6.0, 14.0));
    p.rect_filled(thumb, 1.0, if resp.dragged() || resp.hovered() { Color32::WHITE } else { LIGHT });
    out
}
