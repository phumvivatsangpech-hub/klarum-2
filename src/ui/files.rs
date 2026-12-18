//! Recording: the transport bar (record, play, stop, BPM, metronome, loop) and the FILES
//! page (recorded takes, quantize, export, exported files).
use super::*;
use crate::export::{self, Format, Job, WavBits};
use crate::record::{self, Grid, Layer, Take, TimedEv};
use crate::dsp::engine::Engine;
use crate::transport::{LayerPlay, TState};

const REC: Color32 = Color32::from_rgb(0xd8, 0x43, 0x2e);

pub struct RecUi {
    pub takes: Vec<Take>,
    loaded: bool,
    pub sel: Option<usize>,
    pub count_in: bool,
    pub metronome: bool,
    pub loop_on: bool,
    pub loop_bars: u32,
    pub overdub: bool,
    taps: Vec<f64>,
    renaming: Option<String>,
    confirm_delete: bool,
    /// Before the last overdub: (take file, number of layers, length, loop bars).
    undo: Option<(Option<PathBuf>, usize, u32, Option<u32>)>,
    /// A layer waiting for "delete?" to be confirmed.
    confirm_layer_delete: Option<usize>,
    /// The take being overdubbed while recording.
    overdub_target: Option<usize>,
    rec_bpm: f32,
    rec_sr: f32,
    rec_loop_bars: Option<u32>,
    opts: export::Options,
    job: Option<Job>,
    exports: Vec<(PathBuf, u64, u64)>,
    exports_loaded: bool,
    confirm_export_delete: Option<PathBuf>,
    filter: String,
}

impl Default for RecUi {
    fn default() -> Self {
        RecUi {
            takes: vec![],
            loaded: false,
            sel: None,
            count_in: true,
            metronome: true,
            loop_on: false,
            loop_bars: 4,
            overdub: false,
            taps: vec![],
            renaming: None,
            confirm_delete: false,
            undo: None,
            confirm_layer_delete: None,
            overdub_target: None,
            rec_bpm: 120.0,
            rec_sr: 48000.0,
            rec_loop_bars: None,
            opts: export::Options::default(),
            job: None,
            exports: vec![],
            exports_loaded: false,
            confirm_export_delete: None,
            filter: String::new(),
        }
    }
}

fn now_secs() -> f64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0)
}

fn size_text(b: u64) -> String {
    if b >= 1 << 20 {
        format!("{:.1} MB", b as f64 / (1 << 20) as f64)
    } else {
        format!("{} KB", (b + 1023) / 1024)
    }
}

fn time_text(secs: f32) -> String {
    let s = secs.max(0.0);
    format!("{}:{:04.1}", (s / 60.0) as u32, s % 60.0)
}

impl SynthApp {
    fn ensure_takes(&mut self) {
        if !self.rec.loaded {
            self.rec.loaded = true;
            if let Some(r) = &self.user_root {
                self.rec.takes = record::list(r);
            }
            // WAVECRAFT_TAB=files: show the first take's page too (for pictures of it)
            if std::env::var("WAVECRAFT_TAB").is_ok() && !self.rec.takes.is_empty() {
                self.rec.sel = Some(0);
            }
        }
        if !self.rec.exports_loaded {
            self.rec.exports_loaded = true;
            if let Some(r) = &self.user_root {
                self.rec.exports = export::list(r);
            }
        }
    }

    fn save_take(&mut self, i: usize) {
        let Some(root) = self.user_root.clone() else {
            self.message = "No folder to save recordings in.".into();
            return;
        };
        if let Some(t) = self.rec.takes.get_mut(i) {
            if let Err(e) = record::save(&root, t) {
                self.message = format!("Could not save the take: {e}");
            }
        }
    }

    /// The tempo used by the synth, the metronome and new recordings.
    fn bpm(&self) -> f32 {
        self.patch.global.bpm
    }

    fn set_bpm(&mut self, bpm: f32) {
        let bpm = bpm.clamp(20.0, 300.0);
        if (self.patch.global.bpm - bpm).abs() > 1e-4 {
            self.patch.global.bpm = bpm;
            self.dirty = true;
        }
    }

    pub(super) fn sample_rate(&self) -> f32 {
        self.shared.sample_rate.load(Ordering::Relaxed) as f32
    }

    /// Select a take and use its tempo. Its layers keep their own sounds, so the synth's
    /// current sound is left alone (ready for an overdub with a different sound).
    fn select_take(&mut self, i: usize) {
        if self.shared.transport_state() != TState::Stopped {
            self.stop_transport();
        }
        self.rec.sel = Some(i);
        self.rec.renaming = None;
        self.rec.confirm_delete = false;
        self.rec.confirm_layer_delete = None;
        if let Some(bpm) = self.rec.takes.get(i).map(|t| t.bpm) {
            self.set_bpm(bpm);
        }
    }

    /// An engine for each layer that isn't muted, set to the layer's own sound.
    fn layer_plays(&self, t: &Take, sr: f32) -> Vec<LayerPlay> {
        let bank = &self.shared.bank;
        t.layers
            .iter()
            .filter(|l| !l.mute)
            .map(|l| {
                for o in &l.patch.osc {
                    bank.load(&o.table);
                }
                let mut e = Engine::new(sr, bank.clone());
                let mut p = l.patch.clone();
                p.global.bpm = t.bpm;
                e.set_patch(p);
                let ev = t.playable_events(&l.events).iter().map(|e| (record::ticks_to_samples(e.tick, t.bpm, sr), e.ev)).collect();
                LayerPlay::new(e, ev, l.volume.clamp(0.0, 2.0))
            })
            .collect()
    }

    pub(super) fn rec_toggle(&mut self) {
        match self.shared.transport_state() {
            TState::Recording | TState::CountIn => self.stop_transport(),
            _ => self.start_recording(),
        }
    }

    fn start_recording(&mut self) {
        self.ensure_takes();
        if self.shared.transport_state() != TState::Stopped {
            self.stop_transport();
        }
        let sr = self.sample_rate();
        if sr <= 0.0 || self._audio.is_none() {
            self.message = "Recording needs a working sound output.".into();
            return;
        }
        // overdub: play the selected take and add to it
        let target = if self.rec.overdub { self.rec.sel.filter(|i| *i < self.rec.takes.len()) } else { None };
        let (bpm, base, loop_bars) = match target {
            Some(i) => {
                let t = &self.rec.takes[i];
                let base = self.layer_plays(t, sr);
                let lb = t.loop_bars.or(if self.rec.loop_on { Some(self.rec.loop_bars) } else { None });
                (t.bpm, base, lb)
            }
            None => (self.bpm(), vec![], if self.rec.loop_on { Some(self.rec.loop_bars) } else { None }),
        };
        self.set_bpm(bpm);
        let loop_len = loop_bars.map(|b| record::ticks_to_samples(b * record::ticks_per_bar(), bpm, sr)).unwrap_or(0);
        let count = if self.rec.count_in { record::ticks_to_samples(record::ticks_per_bar(), bpm, sr) } else { 0 };
        self.rec.overdub_target = target;
        self.rec.rec_bpm = bpm;
        self.rec.rec_sr = sr;
        self.rec.rec_loop_bars = loop_bars;
        // the patch with the new tempo must reach the engine before playing
        self.patch.sanitize();
        self.shared.set_patch(&self.patch);
        self.dirty = false;
        let range = crate::transport::Range { start: 0, looped: if loop_len > 0 { Some((0, loop_len)) } else { None }, end: 0 };
        self.shared.transport.lock().unwrap_or_else(|e| e.into_inner()).start_record(sr, bpm, base, range, count, self.rec.metronome);
        self.message = match target {
            Some(i) => format!("Overdubbing \"{}\"...", self.rec.takes[i].name),
            None => "Recording...".into(),
        };
    }

    pub(super) fn play_toggle(&mut self) {
        match self.shared.transport_state() {
            TState::Playing => self.stop_transport(),
            TState::Recording | TState::CountIn => {
                self.stop_transport();
            }
            TState::Stopped => self.start_playing(),
        }
    }

    fn start_playing(&mut self) {
        self.ensure_takes();
        let sr = self.sample_rate();
        if sr <= 0.0 || self._audio.is_none() {
            self.message = "Playing needs a working sound output.".into();
            return;
        }
        let Some(i) = self.rec.sel.filter(|i| *i < self.rec.takes.len()) else {
            self.message = "Record something first, or pick a take on the FILES page.".into();
            return;
        };
        let t = &self.rec.takes[i];
        let events = self.layer_plays(t, sr);
        let len = record::ticks_to_samples(t.length, t.bpm, sr);
        let loop_len = if t.loop_bars.is_some() && self.rec.loop_on { len } else { 0 };
        let bpm = t.bpm;
        self.set_bpm(bpm);
        self.patch.sanitize();
        self.shared.set_patch(&self.patch);
        self.dirty = false;
        let range = crate::transport::Range { start: 0, looped: if loop_len > 0 { Some((0, loop_len)) } else { None }, end: len.max(1) };
        self.shared.transport.lock().unwrap_or_else(|e| e.into_inner()).start_play(sr, bpm, events, range, self.rec.metronome);
    }

    pub(super) fn stop_transport(&mut self) {
        let (release, rec) = self.shared.transport.lock().unwrap_or_else(|e| e.into_inner()).stop();
        self.shared.tr_state.store(TState::Stopped.code(), Ordering::Relaxed);
        for n in release {
            self.shared.push(Ev::NoteOff(n));
        }
        let studio = self.studio.recording.is_some();
        match rec {
            Some(rec) if studio => self.studio_finish(rec),
            Some(rec) => self.finish_recording(rec),
            None => {
                self.studio.recording = None;
            }
        }
    }

    fn finish_recording(&mut self, rec: crate::transport::Recorded) {
        let (bpm, sr) = (self.rec.rec_bpm, self.rec.rec_sr);
        let events: Vec<TimedEv> =
            rec.events.iter().map(|(s, e)| TimedEv { tick: record::samples_to_ticks(*s, bpm, sr), ev: *e }).collect();
        let stop_ticks = record::samples_to_ticks(rec.stop_pos, bpm, sr);
        let has_notes = events.iter().any(|e| matches!(e.ev, Ev::NoteOn(_, v) if v > 0.0));
        match self.rec.overdub_target.take() {
            Some(i) if i < self.rec.takes.len() => {
                if !has_notes {
                    self.message = "Nothing new was played; the take is unchanged.".into();
                    return;
                }
                let mut p = self.patch.clone();
                p.global.bpm = bpm;
                let t = &mut self.rec.takes[i];
                self.rec.undo = Some((t.path.clone(), t.layers.len(), t.length, t.loop_bars));
                // the new part keeps the sound it was played with
                t.layers.push(Layer::new(p, events));
                if t.loop_bars.is_none() {
                    if let Some(b) = self.rec.rec_loop_bars {
                        t.loop_bars = Some(b);
                        t.length = b * record::ticks_per_bar();
                    } else {
                        t.length = t.length.max(stop_ticks);
                    }
                }
                let name = t.name.clone();
                self.save_take(i);
                self.message = format!("Added a layer to \"{name}\". Press UNDO OVERDUB on the FILES page to take it back.");
            }
            _ => {
                if !has_notes {
                    self.message = "Nothing was played, so nothing was saved.".into();
                    return;
                }
                let length = match self.rec.rec_loop_bars {
                    Some(b) => b * record::ticks_per_bar(),
                    None => stop_ticks.max(events.last().map(|e| e.tick + 1).unwrap_or(1)),
                };
                let mut p = self.patch.clone();
                p.global.bpm = bpm;
                let mut take = Take {
                    name: record::next_name(&self.rec.takes),
                    created: record::now(),
                    bpm,
                    length,
                    loop_bars: self.rec.rec_loop_bars,
                    layers: vec![Layer::new(p, events)],
                    ..Default::default()
                };
                match &self.user_root {
                    Some(root) => match record::save(root, &mut take) {
                        Ok(_) => self.message = format!("Saved \"{}\" ({}). Find it on the FILES page.", take.name, time_text(take.seconds())),
                        Err(e) => self.message = format!("Could not save the recording: {e}"),
                    },
                    None => self.message = "Recorded, but there is no folder to save it in.".into(),
                }
                self.rec.takes.insert(0, take);
                self.rec.sel = Some(0);
                self.rec.undo = None;
            }
        }
    }

    // ------------------------------------------------------------ transport bar

    pub(super) fn transport_bar(&mut self, ui: &mut Ui) {
        self.ensure_takes();
        let state = self.shared.transport_state();
        let sr = self.sample_rate().max(1.0);
        let h = 30.0;
        ui.spacing_mut().item_spacing.x = 4.0;
        ui.horizontal_centered(|ui| {
            // REC: red dot, the whole button red while recording
            let lit = state == TState::Recording || (state == TState::CountIn && (self.frame / 15) % 2 == 0);
            let rb = ui
                .add(
                    egui::Button::new(RichText::new("     REC").size(12.0).strong().color(if lit { Color32::WHITE } else { Color32::from_rgb(0xf0, 0xd6, 0xd0) }))
                        .fill(if lit { REC } else { BTN })
                        .stroke(stk(1.0, if lit { REC } else { BTN_EDGE }))
                        .corner_radius(3.0)
                        .min_size(vec2(68.0, h)),
                )
                .on_hover_text("Record what you play (press again to stop)");
            ui.painter().circle_filled(rb.rect.left_center() + vec2(19.0, 0.0), 5.0, if lit { Color32::WHITE } else { REC });
            if rb.clicked() {
                if self.tab == Tab::Studio {
                    self.studio_rec_toggle();
                } else {
                    self.rec_toggle();
                }
            }
            let playing = state == TState::Playing;
            if ui
                .add(btn(if playing { "|| PAUSE" } else { "▶  PLAY" }, if playing { Kind::Light } else { Kind::Plain }, 68.0, h))
                .on_hover_text(if self.tab == Tab::Studio { "Play the project from the playhead" } else { "Play the selected take" })
                .clicked()
            {
                if self.tab == Tab::Studio {
                    self.studio_play_toggle();
                } else {
                    self.play_toggle();
                }
            }
            if button(ui, "■  STOP", Kind::Plain, 64.0, h) && state != TState::Stopped {
                self.stop_transport();
            }
            ui.add_space(4.0);
            // position: bar.beat.tick, and the time under it
            let bpm = self.bpm();
            let beat_len = 60.0 * sr as f64 / bpm.max(1.0) as f64;
            let bpb = record::BEATS_PER_BAR as u64;
            let pos_text = |beats: f64| {
                let b = beats.max(0.0);
                let whole = b as u64;
                format!("{:03}.{}.{:03}", whole / bpb + 1, whole % bpb + 1, (b.fract() * 1000.0) as u32)
            };
            let (big, small) = match state {
                TState::CountIn => {
                    let left = self.shared.tr_count.load(Ordering::Relaxed) as f64;
                    (format!("COUNT {}", (left / beat_len).ceil() as u32), "count-in".to_string())
                }
                TState::Stopped => {
                    if self.tab == Tab::Studio && self.studio.proj.is_some() {
                        let tpb = record::ticks_per_bar() as f64 / bpb as f64;
                        let beats = self.studio.playhead as f64 / tpb;
                        (pos_text(beats), time_text((beats * 60.0 / bpm.max(1.0) as f64) as f32))
                    } else {
                        ("---.-.---".to_string(), "stopped".to_string())
                    }
                }
                _ => {
                    let pos = self.shared.tr_pos.load(Ordering::Relaxed) as f64;
                    (pos_text(pos / beat_len), time_text((pos / sr as f64) as f32))
                }
            };
            let col = match state {
                TState::Recording | TState::CountIn => Color32::from_rgb(0xf0, 0x7a, 0x66),
                _ => TEXT,
            };
            let (r, _) = ui.allocate_exact_size(vec2(196.0, h + 4.0), Sense::hover());
            {
                let p = ui.painter();
                p.rect_filled(r, 2.0, FIELD);
                p.rect_stroke(r, 2.0, stk(1.0, Color32::from_rgb(0x2a, 0x2c, 0x30)), StrokeKind::Inside);
                p.text(pos2(r.left() + 9.0, r.center().y), Align2::LEFT_CENTER, big, FontId::monospace(17.0), col);
                p.text(pos2(r.left() + 118.0, r.top() + 6.0), Align2::LEFT_TOP, "BAR.BEAT.TICK", FontId::proportional(7.5), DIM);
                p.text(pos2(r.left() + 118.0, r.bottom() - 5.0), Align2::LEFT_BOTTOM, small, FontId::monospace(10.0), DIM);
            }
            // BPM: drag up/down on the read-out
            let idle = state == TState::Stopped;
            let (r, resp) = ui.allocate_exact_size(vec2(84.0, h + 4.0), if idle { Sense::click_and_drag() } else { Sense::hover() });
            let resp = resp.on_hover_text("Tempo: drag up/down (Shift = fine). For the metronome, new recordings, the arpeggiator and synced LFOs");
            if resp.dragged() {
                let fine = ui.input(|i| i.modifiers.shift);
                let d = -resp.drag_delta().y * if fine { 0.02 } else { 0.2 };
                let acc = ui.data(|m| m.get_temp::<f32>(resp.id)).unwrap_or(bpm) + d;
                ui.data_mut(|m| m.insert_temp(resp.id, acc));
                let nb = (acc * 10.0).round() / 10.0;
                if (nb - bpm).abs() > 0.01 {
                    self.set_bpm(nb.clamp(20.0, 300.0));
                    if self.tab == Tab::Studio {
                        if let Some(p) = self.studio.proj.as_mut() {
                            p.bpm = self.patch.global.bpm;
                            self.studio.touched(self.frame);
                        }
                    }
                }
            } else {
                ui.data_mut(|m| m.remove::<f32>(resp.id));
            }
            {
                let p = ui.painter();
                p.rect_filled(r, 2.0, FIELD);
                p.rect_stroke(r, 2.0, stk(1.0, if resp.hovered() { EDGE } else { Color32::from_rgb(0x2a, 0x2c, 0x30) }), StrokeKind::Inside);
                p.text(r.left_top() + vec2(7.0, 4.0), Align2::LEFT_TOP, "BPM", FontId::proportional(7.5), DIM);
                p.text(pos2(r.left() + 7.0, r.bottom() - 4.0), Align2::LEFT_BOTTOM, format!("{bpm:.1}"), FontId::monospace(14.0), if idle { TEXT } else { DIM });
                p.text(pos2(r.right() - 6.0, r.bottom() - 5.0), Align2::RIGHT_BOTTOM, "4/4", FontId::monospace(9.0), DIM);
            }
            if ui.add_enabled(idle, btn("TAP", Kind::Plain, 38.0, h)).on_hover_text("Tap the beat 4 times").clicked() {
                let t = now_secs();
                self.rec.taps.retain(|x| t - x < 2.5);
                self.rec.taps.push(t);
                if self.rec.taps.len() >= 2 {
                    let n = self.rec.taps.len();
                    let span = self.rec.taps[n - 1] - self.rec.taps[0];
                    self.set_bpm((60.0 * (n - 1) as f64 / span) as f32);
                }
            }
            ui.add_space(4.0);
            let mut m = self.rec.metronome;
            if led_toggle(ui, &mut m, "CLICK", 0.0, h) {
                self.rec.metronome = m;
                self.shared.transport.lock().unwrap_or_else(|e| e.into_inner()).metronome = m;
            }
            led_toggle(ui, &mut self.rec.count_in, "COUNT-IN", 0.0, h);
            ui.add_enabled_ui(idle && self.tab != Tab::Studio, |ui| {
                led_toggle(ui, &mut self.rec.loop_on, "LOOP", 0.0, h);
                if self.rec.loop_on && self.tab != Tab::Studio {
                    ui.add(egui::DragValue::new(&mut self.rec.loop_bars).range(1..=32).suffix(" bars").speed(0.1));
                }
                led_toggle(ui, &mut self.rec.overdub, "OVERDUB", 0.0, h);
            });
            if self.tab == Tab::Studio {
                if let Some(t) = self.studio.armed.and_then(|i| self.studio.proj.as_ref().and_then(|p| p.tracks.get(i))) {
                    ui.add_space(4.0);
                    ui.label(RichText::new(format!("REC ON {}", t.name.to_uppercase())).size(9.5).strong().color(REC));
                }
            } else if let Some(t) = self.rec.sel.and_then(|i| self.rec.takes.get(i)) {
                ui.add_space(4.0);
                let tag = if self.rec.overdub { "OVERDUB " } else { "TAKE " };
                ui.label(RichText::new(format!("{tag}{}", t.name)).size(9.5).color(DIM));
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if self.tab == Tab::Studio && self.studio.proj.is_some() {
                    self.studio_view_switch(ui);
                } else {
                    self.chord_small(ui);
                }
            });
        });
    }

    // ------------------------------------------------------------ FILES page

    pub(super) fn files_tab(&mut self, ui: &mut Ui) {
        self.ensure_takes();
        self.poll_export();
        let avail = ui.available_size();
        let h = (avail.y - 4.0).max(380.0);
        let gap = 8.0;
        let left_w = (avail.x * 0.25).clamp(240.0, 310.0);
        let right_w = (avail.x * 0.29).clamp(300.0, 360.0);
        let mid_w = (avail.x - left_w - right_w - gap * 2.0).max(380.0);
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = gap;
            fpanel(ui, vec2(left_w, h), |ui| self.take_list(ui));
            fpanel(ui, vec2(mid_w, h), |ui| {
                ScrollArea::vertical().id_salt("files_take").auto_shrink([false, false]).show(ui, |ui| {
                    self.take_detail(ui);
                });
            });
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = gap;
                // tall enough for the form rows the chosen format shows
                let eh: f32 = match self.rec.sel.and_then(|i| self.rec.takes.get(i)) {
                    None => 64.0,
                    Some(t) => {
                        let lp = if t.loop_bars.is_some() { 31.0 } else { 0.0 };
                        if self.rec.opts.format == Format::Midi {
                            let arp = t.layers.iter().any(|l| l.patch.arp.on && !l.mute);
                            187.0 + lp + if arp { 28.0 } else { 0.0 }
                        } else {
                            266.0 + lp
                        }
                    }
                };
                let eh = eh.min(h * 0.6);
                fpanel(ui, vec2(right_w, eh), |ui| self.export_section(ui));
                fpanel(ui, vec2(right_w, (h - eh - gap).max(120.0)), |ui| self.exports_list(ui));
            });
        });
    }

    fn take_list(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            ui.set_min_height(28.0);
            phead(ui, "RECORDINGS", Some(self.rec.takes.len()));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if button(ui, "Refresh", Kind::Ghost, 66.0, 26.0) {
                    self.rec.loaded = false;
                    self.rec.sel = None;
                    self.ensure_takes();
                }
            });
        });
        ui.add_space(2.0);
        ui.add(
            egui::TextEdit::singleline(&mut self.rec.filter)
                .hint_text(RichText::new("search").color(FAINT))
                .font(FontId::proportional(10.5))
                .background_color(WELL)
                .margin(Margin::symmetric(8, 7))
                .desired_width(f32::INFINITY),
        );
        ui.add_space(6.0);
        if self.rec.takes.is_empty() {
            ui.add_space(16.0);
            ui.label(RichText::new("No recordings yet.\nPress REC, play, then STOP.").size(10.5).color(DIM));
            return;
        }
        let filter = self.rec.filter.to_lowercase();
        let mut pick = None;
        ScrollArea::vertical().id_salt("takes").auto_shrink([false, false]).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 4.0;
            for (i, t) in self.rec.takes.iter().enumerate() {
                if !filter.is_empty() && !t.name.to_lowercase().contains(&filter) && !t.layers.iter().any(|l| l.patch.name.to_lowercase().contains(&filter)) {
                    continue;
                }
                let sel = self.rec.sel == Some(i);
                let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 55.0), Sense::click());
                let p = ui.painter_at(r);
                let fill = if sel { ROW_SEL } else if resp.hovered() { ROW_HOV } else { ROW };
                p.rect_filled(r, 1.0, fill);
                if sel {
                    p.rect_stroke(r, 1.0, stk(1.5, ACCENT), StrokeKind::Inside);
                } else {
                    p.rect_stroke(r, 1.0, stk(1.0, WELL_EDGE), StrokeKind::Inside);
                }
                let name = p.layout_no_wrap(t.name.clone(), FontId::proportional(12.0), if sel { SEL_TEXT } else { TEXT });
                let mut x = r.left() + 9.0 + name.size().x + 12.0;
                p.galley(pos2(r.left() + 9.0, r.top() + 8.0), name, TEXT);
                let ty = r.top() + 15.5;
                if t.loop_bars.is_some() {
                    x += paint_tag(&p, pos2(x, ty), "LOOP") + 6.0;
                }
                if t.quantize.is_some() {
                    paint_tag(&p, pos2(x, ty), "Q");
                }
                p.text(
                    pos2(r.left() + 9.0, r.bottom() - 9.0),
                    Align2::LEFT_BOTTOM,
                    format!("{}  {:.0} BPM  {} notes  {}", time_text(t.seconds()), t.bpm, t.note_count(), t.sounds_text()),
                    FontId::monospace(9.0),
                    DIM,
                );
                if resp.clicked() {
                    pick = Some(i);
                }
            }
        });
        if let Some(i) = pick {
            self.select_take(i);
        }
    }

    fn take_detail(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            ui.set_min_height(14.0);
            phead(ui, "TAKE", None);
        });
        let Some(i) = self.rec.sel.filter(|i| *i < self.rec.takes.len()) else {
            ui.add_space(4.0);
            ui.label(RichText::new("Pick a recording on the left.").size(10.5).color(DIM));
            return;
        };
        let state = self.shared.transport_state();
        let full_w = ui.available_width();
        // name / rename
        ui.horizontal(|ui| {
            ui.set_min_height(28.0);
            if let Some(name) = &mut self.rec.renaming {
                let r = ui.add(
                    egui::TextEdit::singleline(name)
                        .font(FontId::proportional(13.0))
                        .background_color(WELL)
                        .margin(Margin::symmetric(7, 5))
                        .desired_width(240.0),
                );
                let enter = r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                if button(ui, "OK", Kind::Light, 44.0, 28.0) || enter {
                    let new = name.clone();
                    if let Some(root) = self.user_root.clone() {
                        match record::rename(&root, &mut self.rec.takes[i], &new) {
                            Ok(()) => self.message = format!("Renamed to \"{new}\"."),
                            Err(e) => self.message = format!("Could not rename: {e}"),
                        }
                    }
                    self.rec.renaming = None;
                }
                if button(ui, "Cancel", Kind::Plain, 60.0, 28.0) {
                    self.rec.renaming = None;
                }
            } else {
                ui.label(RichText::new(&self.rec.takes[i].name).size(17.0).strong().color(TEXT));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if button(ui, "Rename", Kind::Plain, 78.0, 28.0) {
                        self.rec.renaming = Some(self.rec.takes[i].name.clone());
                    }
                });
            }
        });
        let t = &self.rec.takes[i];
        ui.label(
            RichText::new(format!(
                "{}   {} ({:.1} bars)   {} notes{}",
                t.created_text(),
                time_text(t.seconds()),
                t.length as f32 / record::ticks_per_bar() as f32,
                t.note_count(),
                t.loop_bars.map(|b| format!("   loop of {b} bars")).unwrap_or_default()
            ))
            .monospace()
            .size(9.5)
            .color(DIM),
        );
        ui.add_space(8.0);
        // transport buttons for this take
        let mut save = false;
        let bh = 36.0;
        ui.horizontal(|ui| {
            let playing = state == TState::Playing;
            if button(ui, if playing { "■  STOP" } else { "▶  PLAY" }, Kind::Plain, 88.0, bh) {
                self.play_toggle();
            }
            if ui
                .add(btn("TO STUDIO", Kind::Accent, 98.0, bh))
                .on_hover_text("Add every layer of this take to the studio project (one track each)")
                .clicked()
            {
                self.studio.pending_take = Some((i, vec![]));
                self.tab = Tab::Studio;
            }
            if button(ui, "Duplicate", Kind::Plain, 88.0, bh) {
                let mut c = self.rec.takes[i].clone();
                c.path = None;
                c.name = format!("{} copy", c.name);
                c.created = record::now();
                self.rec.takes.insert(0, c);
                self.save_take(0);
                self.rec.sel = Some(0);
                self.message = "Made a copy.".into();
                return;
            }
            if let Some((path, _, _, _)) = &self.rec.undo {
                if path == &self.rec.takes[i].path && button(ui, "UNDO OVERDUB", Kind::Plain, 112.0, bh) {
                    let (_, n, len, lb) = self.rec.undo.take().unwrap();
                    let t = &mut self.rec.takes[i];
                    t.layers.truncate(n);
                    t.length = len;
                    t.loop_bars = lb;
                    save = true;
                    self.message = "The last overdub was taken back.".into();
                }
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if !self.rec.confirm_delete {
                    if button(ui, "Delete", Kind::Danger, 72.0, bh) {
                        self.rec.confirm_delete = true;
                    }
                } else {
                    if button(ui, "No", Kind::Plain, 44.0, bh) {
                        self.rec.confirm_delete = false;
                    }
                    if button(ui, "Yes, delete", Kind::Danger, 90.0, bh) {
                        if state != TState::Stopped {
                            self.stop_transport();
                        }
                        let t = self.rec.takes.remove(i);
                        match record::delete(&t) {
                            Ok(()) => self.message = format!("Deleted \"{}\".", t.name),
                            Err(e) => self.message = format!("Could not delete the file: {e}"),
                        }
                        self.rec.sel = None;
                        self.rec.confirm_delete = false;
                        self.rec.undo = None;
                        return;
                    }
                    ui.label(RichText::new("Delete this take?").size(10.5).color(DANGER));
                }
            });
        });
        // Duplicate or Delete above may have changed the list
        if self.rec.sel != Some(i) || i >= self.rec.takes.len() {
            return;
        }
        let Some(t) = self.rec.takes.get_mut(i) else { return };
        ui.add_space(10.0);
        divider(ui, full_w);
        ui.add_space(9.0);
        let lab_w = 84.0;
        ui.horizontal(|ui| {
            form_label(ui, "Tempo", lab_w, 28.0);
            let r = well_drag(
                ui,
                93.0,
                28.0,
                state == TState::Stopped,
                egui::DragValue::new(&mut t.bpm).range(20.0..=300.0).speed(0.2).fixed_decimals(1).suffix(" BPM"),
            );
            if r.drag_stopped() || r.lost_focus() {
                save = true;
            }
            if r.changed() {
                self.patch.global.bpm = t.bpm;
                self.dirty = true;
            }
            ui.add_space(4.0);
            ui.label(RichText::new("plays the notes faster or slower").size(9.5).color(FAINT));
        });
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            form_label(ui, "Quantize", lab_w, 28.0);
            let mut q = t.quantize;
            let mut items: Vec<(Option<Grid>, &str)> = vec![(None, "Off")];
            items.extend(Grid::ALL.iter().map(|g| (Some(*g), g.label())));
            fcombo(ui, "quant", 93.0, 28.0, &mut q, &items);
            if q != t.quantize {
                t.quantize = q;
                save = true;
            }
            if t.quantize.is_some() {
                ui.add_space(6.0);
                ui.label(RichText::new("STRENGTH").size(9.0).strong().color(DIM));
                ui.add_space(4.0);
                let mut s = t.q_strength * 100.0;
                let sw = (ui.available_width() - 80.0).clamp(80.0, 200.0);
                let r = fbar(ui, sw, 24.0, &mut s, 0.0, 100.0, SLIDER_FILL);
                let r2 = ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    well_drag(ui, 72.0, 23.0, true, egui::DragValue::new(&mut s).range(0.0..=100.0).speed(0.5).fixed_decimals(0).suffix(" %"))
                });
                let r2 = r2.inner;
                if r.changed() || r2.changed() {
                    t.q_strength = s / 100.0;
                }
                if r.drag_stopped() || (r.changed() && !r.dragged()) || r2.drag_stopped() || r2.lost_focus() {
                    save = true;
                }
            }
        });
        // layers: every recorded part with the sound it was played with
        ui.add_space(12.0);
        divider(ui, full_w);
        ui.add_space(8.0);
        ui.horizontal(|ui| phead(ui, "LAYERS", Some(t.layers.len())));
        ui.label(RichText::new("Each layer plays with its own sound. To add one: pick a sound, switch on OVERDUB, press REC.").size(9.5).color(FAINT));
        ui.add_space(5.0);
        enum Act {
            Load(usize),
            UseCurrent(usize),
            Delete(usize),
            Studio(usize),
        }
        let mut act: Option<Act> = None;
        let only_one = t.layers.len() <= 1;
        let cur_name = self.patch.name.clone();
        let confirm = self.rec.confirm_layer_delete;
        ui.spacing_mut().item_spacing.y = 3.0;
        for (li, l) in t.layers.iter_mut().enumerate() {
            let (r, _) = ui.allocate_exact_size(vec2(full_w, 66.0), Sense::hover());
            ui.painter().rect_filled(r, 1.0, ROW);
            ui.painter().rect_stroke(r, 1.0, stk(1.0, WELL_EDGE), StrokeKind::Inside);
            let inner = r.shrink2(vec2(8.0, 3.0));
            let mut cu = ui.new_child(UiBuilder::new().max_rect(inner).layout(Layout::top_down(Align::Min)));
            cu.spacing_mut().item_spacing = vec2(4.0, 4.0);
            cu.horizontal(|ui| {
                ui.set_height(27.0);
                ui.label(RichText::new(format!("{}", li + 1)).monospace().size(10.0).strong().color(FAINT));
                ui.add_space(6.0);
                let (nr, _) = ui.allocate_exact_size(vec2(106.0, 20.0), Sense::hover());
                ui.painter_at(nr).text(
                    nr.left_center(),
                    Align2::LEFT_CENTER,
                    &l.patch.name,
                    FontId::proportional(12.0),
                    if l.mute { DIM } else { TEXT },
                );
                let (nr, _) = ui.allocate_exact_size(vec2(80.0, 20.0), Sense::hover());
                ui.painter().text(nr.left_center(), Align2::LEFT_CENTER, format!("{} notes", l.note_count()), FontId::monospace(9.5), DIM);
                let m = l.mute;
                let mb = egui::Button::new(RichText::new("MUTE").size(10.5).strong().color(if m { INK } else { TEXT }))
                    .fill(if m { MUTE_ON } else { BTN })
                    .stroke(stk(1.0, if m { MUTE_ON } else { BTN_EDGE }))
                    .corner_radius(1.5)
                    .min_size(vec2(62.0, 26.0));
                if ui.add(mb).clicked() {
                    l.mute = !l.mute;
                    save = true;
                }
                ui.add_space(8.0);
                ui.label(RichText::new("VOL").size(9.0).strong().color(DIM));
                let vw = (ui.available_width() - 4.0).max(60.0);
                let r = fbar(ui, vw, 22.0, &mut l.volume, 0.0, 1.5, NEUTRAL_FILL).on_hover_text("Layer volume");
                if r.drag_stopped() || (r.changed() && !r.dragged()) {
                    save = true;
                }
            });
            cu.horizontal(|ui| {
                let h = 27.0;
                if ui.add(btn("Load sound", Kind::Plain, 92.0, h)).on_hover_text("Put this layer's sound on the synth").clicked() {
                    act = Some(Act::Load(li));
                }
                if ui.add(btn("To studio", Kind::Plain, 82.0, h)).on_hover_text("Add only this layer to the studio project as a track").clicked() {
                    act = Some(Act::Studio(li));
                }
                if l.patch.name != cur_name || l.patch.osc != self.patch.osc {
                    if ui
                        .add(btn(format!("Use {cur_name}"), Kind::Ghost, 0.0, h))
                        .on_hover_text("Give this layer the sound that is on the synth now")
                        .clicked()
                    {
                        act = Some(Act::UseCurrent(li));
                    }
                }
                if !only_one {
                    if confirm == Some(li) {
                        if button(ui, "Delete?", Kind::Danger, 66.0, h) {
                            act = Some(Act::Delete(li));
                        }
                    } else if button(ui, "Delete", Kind::Danger, 66.0, h) {
                        self.rec.confirm_layer_delete = Some(li);
                    }
                }
            });
        }
        match act {
            Some(Act::Load(li)) => {
                let mut p = t.layers[li].patch.clone();
                p.global.bpm = t.bpm;
                self.patch = p;
                self.dirty = true;
            }
            Some(Act::UseCurrent(li)) => {
                let mut p = self.patch.clone();
                p.global.bpm = t.bpm;
                t.layers[li].name = p.name.clone();
                t.layers[li].patch = p;
                save = true;
            }
            Some(Act::Studio(li)) => {
                self.studio.pending_take = Some((i, vec![li]));
                self.tab = Tab::Studio;
            }
            Some(Act::Delete(li)) => {
                t.layers.remove(li);
                self.rec.confirm_layer_delete = None;
                self.rec.undo = None;
                save = true;
            }
            None => {}
        }
        if save {
            self.save_take(i);
        }
    }

    fn export_section(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            ui.set_min_height(14.0);
            phead(ui, "EXPORT", None);
        });
        let Some(i) = self.rec.sel.filter(|i| *i < self.rec.takes.len()) else {
            ui.add_space(4.0);
            ui.label(RichText::new("Pick a recording to export it.").size(10.5).color(DIM));
            return;
        };
        let full_w = ui.available_width();
        let is_loop = self.rec.takes[i].loop_bars.is_some();
        let arp = self.rec.takes[i].layers.iter().any(|l| l.patch.arp.on && !l.mute);
        let o = &mut self.rec.opts;
        ui.add_space(2.0);
        let labels: Vec<&str> = Format::ALL.iter().map(|f| f.label()).collect();
        let cur = Format::ALL.iter().position(|f| *f == o.format).unwrap_or(0);
        if let Some(k) = ui.horizontal(|ui| segmented(ui, &labels, cur, (full_w / labels.len() as f32).floor(), 31.0)).inner {
            o.format = Format::ALL[k];
        }
        ui.add_space(6.0);
        let lab_w = 126.0;
        let row = |ui: &mut Ui, label: &str, add: &mut dyn FnMut(&mut Ui)| {
            ui.horizontal(|ui| {
                form_label(ui, label, lab_w, 27.0);
                add(ui);
            });
        };
        if o.format != Format::Midi {
            row(ui, "Sample rate", &mut |ui| {
                fcombo(ui, "exp_sr", 103.0, 27.0, &mut o.sample_rate, &[(44100, "44.1 kHz"), (48000, "48 kHz")]);
            });
        }
        match o.format {
            Format::Wav => row(ui, "Bit depth", &mut |ui| {
                fcombo(ui, "exp_wb", 103.0, 27.0, &mut o.wav_bits, &WavBits::ALL.map(|b| (b, b.label())));
            }),
            Format::Flac => row(ui, "Bit depth", &mut |ui| {
                fcombo(ui, "exp_fb", 103.0, 27.0, &mut o.flac_bits, &[(16, "16-bit"), (24, "24-bit")]);
            }),
            Format::Mp3 => row(ui, "Quality", &mut |ui| {
                fcombo(ui, "exp_mb", 103.0, 27.0, &mut o.mp3_kbps, &[(128, "128 kbps"), (192, "192 kbps"), (320, "320 kbps")]);
            }),
            Format::Midi => {}
        }
        if is_loop {
            row(ui, "Loop repeats", &mut |ui| {
                well_drag(ui, 62.0, 27.0, true, egui::DragValue::new(&mut o.repeats).range(1..=32).suffix(" x"));
            });
        }
        if o.format != Format::Midi {
            row(ui, "Normalize", &mut |ui| {
                led_toggle(ui, &mut o.normalize, "loudest peak at -0.3 dB", (ui.available_width() - 4.0).min(206.0), 27.0);
            });
        }
        ui.add_space(2.0);
        let note = |ui: &mut Ui, s: &str| {
            ui.label(RichText::new(s).size(9.0).color(FAINT));
        };
        if o.format == Format::Midi {
            note(ui, "The MIDI file has one track per layer (on its own channel) with the notes, pedal, pitch bend, mod wheel and tempo.");
            if arp {
                note(ui, "The arpeggiator is on: the file has the keys you held, not the notes the arpeggiator played.");
            }
        } else {
            note(ui, "The sound is made again from the notes: every layer with its own sound, mixed together (muted layers are left out).");
        }
        ui.add_space(6.0);
        if let Some(job) = &self.rec.job {
            let p = job.progress.load(Ordering::Relaxed) as f32 / 1000.0;
            ui.horizontal(|ui| {
                let (r, _) = ui.allocate_exact_size(vec2((full_w - 80.0).max(80.0), 33.0), Sense::hover());
                let pt = ui.painter();
                pt.rect_filled(r, 1.0, WELL);
                pt.rect_stroke(r, 1.0, stk(1.0, WELL_EDGE), StrokeKind::Inside);
                let fr = Rect::from_min_size(r.min + vec2(2.0, 2.0), vec2((r.width() - 4.0) * p.clamp(0.0, 1.0), r.height() - 4.0));
                pt.rect_filled(fr, 0.0, SLIDER_FILL);
                pt.text(r.center(), Align2::CENTER_CENTER, format!("{}  {:.0}%", job.label, p * 100.0), FontId::monospace(10.0), TEXT_HI);
                if button(ui, "Cancel", Kind::Plain, 72.0, 33.0) {
                    job.cancel.store(true, std::sync::atomic::Ordering::Relaxed);
                }
            });
        } else if ui.add_sized(vec2(full_w, 33.0), btn(format!("EXPORT {}", self.rec.opts.format.label()), Kind::Light, full_w, 33.0)).clicked() {
            match self.user_root.clone() {
                Some(root) => {
                    let mut opt = self.rec.opts.clone();
                    if !is_loop {
                        opt.repeats = 1;
                    }
                    self.rec.job = Some(Job::start(self.rec.takes[i].clone(), self.shared.bank.clone(), opt, root));
                }
                None => self.message = "No folder to export into.".into(),
            }
        }
    }

    fn poll_export(&mut self) {
        let Some(res) = self.rec.job.as_ref().and_then(|j| j.take_result()) else { return };
        self.rec.job = None;
        self.rec.exports_loaded = false;
        match res {
            Ok(path) => {
                let name = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                #[cfg(target_os = "android")]
                {
                    self.message = match save_to_downloads(&path) {
                        Ok(where_) => format!("Exported {name}. Saved to {where_}."),
                        Err(e) => format!("Exported {name} into the app folder, but copying to Downloads failed: {e}"),
                    };
                }
                #[cfg(not(target_os = "android"))]
                {
                    self.message = format!("Exported {}", path.display());
                    let _ = name;
                }
            }
            Err(e) => self.message = format!("Export failed: {e}"),
        }
    }

    fn exports_list(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            ui.set_min_height(26.0);
            phead(ui, "EXPORTED FILES", Some(self.rec.exports.len()));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if button(ui, "Refresh", Kind::Ghost, 62.0, 25.0) {
                    self.rec.exports_loaded = false;
                }
                #[cfg(not(target_os = "android"))]
                if button(ui, "Open folder", Kind::Ghost, 83.0, 25.0) {
                    if let Some(r) = &self.user_root {
                        open_in_file_manager(&export::dir(r));
                    }
                }
            });
        });
        ui.add_space(2.0);
        if self.rec.exports.is_empty() {
            ui.label(RichText::new("Nothing exported yet.").size(10.5).color(DIM));
            #[cfg(target_os = "android")]
            ui.label(RichText::new("Exports are also saved to Download/Klarum 2 (see the Files app).").size(9.0).color(FAINT));
            return;
        }
        let mut remove: Option<PathBuf> = None;
        let mut msg: Option<String> = None;
        let foot = if cfg!(target_os = "android") { 16.0 } else { 0.0 };
        let list_h = (ui.available_height() - foot).max(60.0);
        ScrollArea::vertical().id_salt("exports").max_height(list_h).auto_shrink([false, false]).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 3.0;
            let w = ui.available_width();
            for (path, size, _) in &self.rec.exports {
                let name = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                let (r, _) = ui.allocate_exact_size(vec2(w, 50.0), Sense::hover());
                let pt = ui.painter();
                pt.rect_filled(r, 1.0, ROW);
                pt.rect_stroke(r, 1.0, stk(1.0, WELL_EDGE), StrokeKind::Inside);
                let size_t = size_text(*size);
                pt.text(pos2(r.right() - 34.0, r.top() + 11.0), Align2::RIGHT_CENTER, &size_t, FontId::monospace(9.0), DIM);
                ui.painter_at(Rect::from_min_max(r.min, pos2(r.right() - 90.0, r.bottom()))).text(
                    pos2(r.left() + 8.0, r.top() + 11.0),
                    Align2::LEFT_CENTER,
                    &name,
                    FontId::proportional(10.5),
                    TEXT,
                );
                let br = Rect::from_min_max(pos2(r.left() + 8.0, r.top() + 21.0), pos2(r.right() - 8.0, r.bottom() - 4.0));
                let mut cu = ui.new_child(UiBuilder::new().max_rect(br).layout(Layout::left_to_right(Align::Center)));
                let h = 25.0;
                #[cfg(target_os = "android")]
                {
                    if button(&mut cu, "Share", Kind::Plain, 57.0, h) {
                        msg = share_file(path).err().map(|e| format!("Could not share: {e}"));
                    }
                    if button(&mut cu, "To Downloads", Kind::Plain, 98.0, h) {
                        msg = Some(match save_to_downloads(path) {
                            Ok(w) => format!("Saved to {w}."),
                            Err(e) => format!("Could not save to Downloads: {e}"),
                        });
                    }
                }
                #[cfg(not(target_os = "android"))]
                if button(&mut cu, "Save as...", Kind::Plain, 98.0, h) {
                    let ext = path.extension().map(|e| e.to_string_lossy().to_string()).unwrap_or_default();
                    if let Some(dst) = rfd::FileDialog::new().set_file_name(&name).add_filter(&ext.to_uppercase(), &[&ext]).save_file() {
                        msg = Some(match std::fs::copy(path, &dst) {
                            Ok(_) => format!("Saved {}", dst.display()),
                            Err(e) => format!("Could not save: {e}"),
                        });
                    }
                }
                if self.rec.confirm_export_delete.as_ref() == Some(path) {
                    if button(&mut cu, "Delete?", Kind::Danger, 62.0, h) {
                        remove = Some(path.clone());
                    }
                    if button(&mut cu, "No", Kind::Plain, 40.0, h) {
                        self.rec.confirm_export_delete = None;
                    }
                } else if button(&mut cu, "Delete", Kind::Danger, 62.0, h) {
                    self.rec.confirm_export_delete = Some(path.clone());
                }
            }
        });
        #[cfg(target_os = "android")]
        ui.label(RichText::new("Exports are also saved to Download/Klarum 2 (see the Files app).").size(9.0).color(FAINT));
        if let Some(p) = remove {
            msg = Some(match std::fs::remove_file(&p) {
                Ok(()) => "Deleted.".into(),
                Err(e) => format!("Could not delete: {e}"),
            });
            self.rec.confirm_export_delete = None;
            self.rec.exports_loaded = false;
        }
        if let Some(m) = msg {
            self.message = m;
        }
    }
}

#[cfg(not(target_os = "android"))]
fn open_in_file_manager(dir: &std::path::Path) {
    let _ = std::fs::create_dir_all(dir);
    #[cfg(windows)]
    let cmd = "explorer";
    #[cfg(target_os = "macos")]
    let cmd = "open";
    #[cfg(all(unix, not(target_os = "macos")))]
    let cmd = "xdg-open";
    let _ = std::process::Command::new(cmd).arg(dir).spawn();
}

#[cfg(target_os = "android")]
fn save_to_downloads(path: &std::path::Path) -> Result<String, String> {
    let name = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    let ext = path.extension().map(|e| e.to_string_lossy().to_string()).unwrap_or_default();
    let p = path.to_string_lossy().to_string();
    match crate::android::call_strings("saveToDownloads", &[&p, &name, export::mime_for(&ext)]) {
        Some(s) if s.starts_with("error:") => Err(s.trim_start_matches("error:").trim().to_string()),
        Some(s) => Ok(s),
        None => Err("the phone did not answer".into()),
    }
}

#[cfg(target_os = "android")]
fn share_file(path: &std::path::Path) -> Result<(), String> {
    let ext = path.extension().map(|e| e.to_string_lossy().to_string()).unwrap_or_default();
    let p = path.to_string_lossy().to_string();
    match crate::android::call_strings("shareFile", &[&p, export::mime_for(&ext)]) {
        Some(s) if s.starts_with("error:") => Err(s.trim_start_matches("error:").trim().to_string()),
        Some(_) => Ok(()),
        None => Err("the phone did not answer".into()),
    }
}

impl SynthApp {
    /// Read the exported files again (after a new export).
    pub(super) fn rec_exports_dirty(&mut self) {
        self.rec.exports_loaded = false;
    }
}

// ------------------------------------------------------------ FILES page look

const WELL: Color32 = Color32::from_rgb(0x0b, 0x0c, 0x0c);
const WELL_EDGE: Color32 = Color32::from_rgb(0x2d, 0x2f, 0x33);
const ROW: Color32 = Color32::from_rgb(0x20, 0x21, 0x25);
const ROW_HOV: Color32 = Color32::from_rgb(0x25, 0x26, 0x2a);
const ROW_SEL: Color32 = Color32::from_rgb(0x26, 0x22, 0x19);
const SEL_TEXT: Color32 = Color32::from_rgb(0xf3, 0xe2, 0xc2);
const FAINT: Color32 = Color32::from_rgb(0x5d, 0x5d, 0x5a);
const TEXT_HI: Color32 = Color32::from_rgb(0xef, 0xe9, 0xda);
const SLIDER_FILL: Color32 = Color32::from_rgb(0x8a, 0x74, 0x48);
const NEUTRAL_FILL: Color32 = Color32::from_rgb(0x6a, 0x6c, 0x71);
const MUTE_ON: Color32 = Color32::from_rgb(0xc9, 0x90, 0x2f);

/// A section panel with 8 px padding.
fn fpanel<R>(ui: &mut Ui, size: Vec2, add: impl FnOnce(&mut Ui) -> R) -> R {
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    ui.painter().rect_filled(rect, 0.0, Color32::from_rgb(0x1b, 0x1c, 0x1f));
    ui.painter().rect_stroke(rect, 0.0, stk(1.0, Color32::from_rgb(0x2b, 0x2d, 0x31)), StrokeKind::Inside);
    let mut child = ui.new_child(UiBuilder::new().max_rect(rect.shrink(8.0)).layout(Layout::top_down(Align::Min)));
    child.set_clip_rect(rect.intersect(ui.clip_rect()));
    add(&mut child)
}

/// Panel caption with an optional count after it.
fn phead(ui: &mut Ui, cap: &str, count: Option<usize>) {
    ui.label(RichText::new(cap).size(9.5).strong().color(DIM));
    if let Some(n) = count {
        ui.add_space(6.0);
        ui.label(RichText::new(n.to_string()).monospace().size(10.0).color(TEXT));
    }
}

/// A 1 px divider line.
fn divider(ui: &mut Ui, w: f32) {
    let (r, _) = ui.allocate_exact_size(vec2(w, 1.0), Sense::hover());
    ui.painter().rect_filled(r, 0.0, WELL_EDGE);
}

/// A form label in a fixed-width column.
fn form_label(ui: &mut Ui, text: &str, w: f32, h: f32) {
    let (r, _) = ui.allocate_exact_size(vec2(w, h), Sense::hover());
    ui.painter().text(r.left_center(), Align2::LEFT_CENTER, text, FontId::proportional(11.0), TEXT);
}

/// A small outlined tag (LOOP, Q); returns its width.
fn paint_tag(p: &egui::Painter, at: Pos2, text: &str) -> f32 {
    let font = FontId::proportional(8.0);
    let g = p.layout_no_wrap(text.to_string(), font, DIM);
    let r = Rect::from_min_size(pos2(at.x, at.y - 7.0), vec2(g.size().x + 8.0, 14.0));
    p.rect_stroke(r, 0.0, stk(1.0, Color32::from_rgb(0x44, 0x46, 0x4b)), StrokeKind::Inside);
    p.galley(r.center() - g.size() / 2.0, g, DIM);
    r.width()
}

/// A number DragValue drawn as a recessed read-out.
fn well_drag(ui: &mut Ui, w: f32, h: f32, enabled: bool, dv: egui::DragValue) -> Response {
    ui.scope(|ui| {
        let st = ui.style_mut();
        st.drag_value_text_style = egui::TextStyle::Monospace;
        st.text_styles.insert(egui::TextStyle::Monospace, FontId::monospace(10.5));
        let v = &mut st.visuals;
        v.override_text_color = Some(TEXT_HI);
        for s in [&mut v.widgets.inactive, &mut v.widgets.hovered, &mut v.widgets.active, &mut v.widgets.noninteractive] {
            s.weak_bg_fill = WELL;
            s.bg_fill = WELL;
            s.corner_radius = 1.0.into();
            s.expansion = 0.0;
        }
        v.widgets.inactive.bg_stroke = stk(1.0, WELL_EDGE);
        v.widgets.noninteractive.bg_stroke = stk(1.0, WELL_EDGE);
        ui.add_enabled_ui(enabled, |ui| ui.add_sized(vec2(w, h), dv)).inner
    })
    .inner
}

/// A flat slider: thin track, fill from the left and a light thumb. Tap or drag to set.
fn fbar(ui: &mut Ui, w: f32, h: f32, v: &mut f32, lo: f32, hi: f32, fill: Color32) -> Response {
    let (r, mut resp) = ui.allocate_exact_size(vec2(w, h), Sense::click_and_drag());
    let track = Rect::from_min_max(pos2(r.left() + 3.5, r.center().y - 1.5), pos2(r.right() - 3.5, r.center().y + 1.5));
    if resp.dragged() || resp.clicked() {
        if let Some(p) = resp.interact_pointer_pos() {
            let f = ((p.x - track.left()) / track.width()).clamp(0.0, 1.0);
            let nv = lo + f * (hi - lo);
            if (nv - *v).abs() > f32::EPSILON {
                *v = nv;
                resp.mark_changed();
            }
        }
    }
    let f = ((*v - lo) / (hi - lo)).clamp(0.0, 1.0);
    let p = ui.painter();
    p.rect_filled(track, 0.0, Color32::from_rgb(0x2c, 0x2e, 0x32));
    let x = track.left() + track.width() * f;
    p.rect_filled(Rect::from_min_max(track.min, pos2(x, track.bottom())), 0.0, fill);
    let thumb = Rect::from_center_size(pos2(x, r.center().y), vec2(7.0, h - 2.0));
    p.rect_filled(thumb, 1.0, if resp.dragged() || resp.hovered() { Color32::WHITE } else { Color32::from_rgb(0xd9, 0xd7, 0xd0) });
    resp
}

/// A combo in the field style: mono text and a painted down-triangle. True when changed.
fn fcombo<T: PartialEq + Copy>(ui: &mut Ui, salt: impl std::hash::Hash, w: f32, h: f32, v: &mut T, items: &[(T, &str)]) -> bool {
    let cur = items.iter().find(|(x, _)| *x == *v).map(|(_, n)| *n).unwrap_or("?");
    let (r, resp) = ui.allocate_exact_size(vec2(w, h), Sense::click());
    {
        let p = ui.painter();
        p.rect_filled(r, 1.0, FIELD);
        p.rect_stroke(r, 1.0, stk(1.0, if resp.hovered() { EDGE } else { Color32::from_rgb(0x33, 0x35, 0x3a) }), StrokeKind::Inside);
        p.text(pos2(r.left() + 7.0, r.center().y), Align2::LEFT_CENTER, cur, FontId::monospace(10.0), TEXT);
        let c = pos2(r.right() - 14.0, r.center().y);
        p.add(egui::Shape::convex_polygon(
            vec![pos2(c.x - 3.5, c.y - 2.0), pos2(c.x + 3.5, c.y - 2.0), pos2(c.x, c.y + 2.0)],
            DIM,
            Stroke::NONE,
        ));
    }
    let popup = ui.make_persistent_id(("fcombo", salt));
    if resp.clicked() {
        ui.memory_mut(|m| m.toggle_popup(popup));
    }
    let mut ch = false;
    egui::popup::popup_below_widget(ui, popup, &resp, egui::PopupCloseBehavior::CloseOnClick, |ui| {
        ui.set_min_width(w - 6.0);
        for (x, n) in items {
            if ui.selectable_value(v, *x, RichText::new(*n).monospace().size(10.0)).changed() {
                ch = true;
            }
        }
    });
    ch
}
