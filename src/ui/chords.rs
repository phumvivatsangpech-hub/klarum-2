//! CHORDS page: chord progressions. Each chord is the keys it plays, so a chord picked from the
//! dictionary can be changed note by note (tap keys on the keyboard, or play them on a MIDI
//! keyboard and press CAPTURE); its name is worked out again from the notes. Scales and modes
//! that suit the progression are suggested, the chords of the key can be added, and the
//! progression goes to the studio as a MIDI clip (and loop), or out as a MIDI file. Files from
//! the Chord Companion app (Download/Chord Companion) can be opened here.
use super::*;
use crate::chord;
use egui::CornerRadius;
use crate::dsp::engine::Engine;
use crate::progression::{self, ProgChord, Progression, ScaleFit, Style};
use crate::project::MidiClip;
use crate::record;
use crate::theory::{self, ChordRef, Note, Notation};
use crate::transport::{LayerPlay, Range, TState};


#[derive(Clone, Copy, PartialEq, Eq)]
pub enum DocTarget {
    Chords,
    StudioMidi,
}

pub struct ChordsUi {
    pub list: Vec<Progression>,
    loaded: bool,
    pub cur: usize,
    pub sel: Option<usize>,
    pick_root: Note,
    pick_id: u32,
    pick_inv: usize,
    pick_oct: i32,
    pub style: Style,
    pub times: u32,
    pub bass: bool,
    pub set_loop: bool,
    /// Index into the sound list for the chord track (0 = the synth's current sound).
    pub sound: usize,
    /// Lowest key on the keyboard (a C).
    kb_low: u8,
    scales: Vec<ScaleFit>,
    scales_key: String,
    /// Scale shown on the keyboard (clicked in the suggestions).
    show_scale: Option<(Note, u32)>,
    sevenths: bool,
    shared: Vec<PathBuf>,
    shared_loaded: bool,
    playing: bool,
    renaming: Option<String>,
    confirm_delete: bool,
    changed_at: Option<u64>,
    offs: Vec<(u8, u64)>,
    pub doc_target: DocTarget,
    #[allow(dead_code)]
    doc_seen: u64,
}

impl Default for ChordsUi {
    fn default() -> Self {
        ChordsUi {
            list: vec![],
            loaded: false,
            cur: 0,
            sel: Some(0),
            pick_root: Note::new(0, 0),
            pick_id: 10,
            pick_inv: 0,
            pick_oct: 4,
            style: Style::AsWritten,
            times: 2,
            bass: true,
            set_loop: true,
            sound: 0,
            kb_low: 48,
            scales: vec![],
            scales_key: String::new(),
            show_scale: None,
            sevenths: false,
            shared: vec![],
            shared_loaded: false,
            playing: false,
            renaming: None,
            confirm_delete: false,
            changed_at: None,
            offs: vec![],
            doc_target: DocTarget::Chords,
            doc_seen: 0,
        }
    }
}

/// Sounds offered for the chord track in the studio.
fn sound_names() -> Vec<String> {
    let mut v = vec!["Current synth sound".to_string()];
    v.extend(presets::factory().into_iter().skip(1).filter(|p| matches!(p.category.as_str(), "Pad" | "Keys" | "Pluck" | "Synth")).map(|p| p.name));
    v
}

fn factory_named(name: &str) -> Option<Patch> {
    presets::factory().into_iter().find(|p| p.name == name)
}

fn nn(n: Note) -> String {
    theory::note_name(n, Notation::English)
}

impl SynthApp {
    fn prog_root(&self) -> Option<PathBuf> {
        self.user_root.clone()
    }

    fn ensure_progs(&mut self) {
        if self.chords.loaded {
            return;
        }
        self.chords.loaded = true;
        if let Some(r) = self.prog_root() {
            self.chords.list = progression::list(&r);
            if self.chords.list.is_empty() {
                for mut p in progression::examples() {
                    let _ = progression::save(&r, &mut p);
                    self.chords.list.push(p);
                }
            }
        } else {
            self.chords.list = progression::examples();
        }
    }

    fn prog(&self) -> Option<&Progression> {
        self.chords.list.get(self.chords.cur)
    }

    fn prog_mut(&mut self) -> Option<&mut Progression> {
        self.chords.list.get_mut(self.chords.cur)
    }

    fn prog_changed(&mut self) {
        self.chords.changed_at = Some(self.frame);
    }

    fn save_prog_now(&mut self) {
        self.chords.changed_at = None;
        let Some(r) = self.prog_root() else { return };
        let cur = self.chords.cur;
        if let Some(p) = self.chords.list.get_mut(cur) {
            if let Err(e) = progression::save(&r, p) {
                self.message = format!("Could not save the progression: {e}");
            }
        }
    }

    /// Called every frame: saves a moment after a change, lets auditioned notes go.
    pub(super) fn chords_tick(&mut self) {
        if let Some(f) = self.chords.changed_at {
            if self.frame > f + 40 {
                self.save_prog_now();
            }
        }
        let frame = self.frame;
        let mut keep = vec![];
        for (k, f) in std::mem::take(&mut self.chords.offs) {
            if frame >= f {
                self.shared.push(Ev::NoteOff(k));
            } else {
                keep.push((k, f));
            }
        }
        self.chords.offs = keep;
        if self.chords.playing && self.shared.transport_state() == TState::Stopped {
            self.chords.playing = false;
        }
        self.poll_docs();
    }

    fn hear(&mut self, keys: &[u8]) {
        if self.shared.transport_state() != TState::Stopped {
            return;
        }
        for (k, _) in std::mem::take(&mut self.chords.offs) {
            self.shared.push(Ev::NoteOff(k));
        }
        for k in keys {
            self.shared.push(Ev::NoteOn(*k, 0.75));
            self.chords.offs.push((*k, self.frame + 45));
        }
    }

    // ------------------------------------------------------------ playing / studio

    fn prog_play_toggle(&mut self) {
        if self.shared.transport_state() != TState::Stopped {
            self.stop_transport();
            self.chords.playing = false;
            return;
        }
        let Some(p) = self.prog().cloned() else { return };
        if p.chords.is_empty() {
            return;
        }
        let sr = self.sample_rate();
        if sr <= 0.0 || self._audio.is_none() {
            self.message = "Playing needs a working sound output.".into();
            return;
        }
        let (c, b) = p.to_clips(self.chords.style, 1, self.chords.bass);
        let mut layers = vec![];
        let mk = |me: &Self, patch: &Patch, clip: &MidiClip| {
            let bank = &me.shared.bank;
            for o in &patch.osc {
                bank.load(&o.table);
            }
            let mut e = Engine::new(sr, bank.clone());
            let mut patch = patch.clone();
            patch.global.bpm = p.bpm;
            e.set_patch(patch);
            let ev = clip.events().iter().map(|x| (record::ticks_to_samples(x.tick, p.bpm, sr), x.ev)).collect();
            LayerPlay::new(e, ev, 0.8)
        };
        let chord_patch = self.chord_sound();
        layers.push(mk(self, &chord_patch, &c));
        if let Some(b) = &b {
            let bp = factory_named("Sub Foundation").unwrap_or_else(|| self.patch.clone());
            layers.push(mk(self, &bp, b));
        }
        let len = record::ticks_to_samples(c.len, p.bpm, sr);
        self.patch.global.bpm = p.bpm;
        self.patch.sanitize();
        self.shared.set_patch(&self.patch);
        self.dirty = false;
        self.shared.transport.lock().unwrap_or_else(|e| e.into_inner()).start_play(sr, p.bpm, layers, Range { start: 0, looped: Some((0, len)), end: len }, false);
        self.chords.playing = true;
    }

    /// Play a scale up and down (eighth notes at the progression's tempo).
    fn play_scale(&mut self, root: Note, id: u32) {
        self.chords.show_scale = Some((root, id));
        let run = progression::scale_run(root, id, 4);
        if run.is_empty() {
            return;
        }
        if self.shared.transport_state() != TState::Stopped {
            self.stop_transport();
        }
        let sr = self.sample_rate();
        if sr <= 0.0 || self._audio.is_none() {
            self.message = "Playing needs a working sound output.".into();
            return;
        }
        let bpm = self.prog().map(|p| p.bpm).unwrap_or(120.0);
        let step = record::PPQ / 2;
        let mut clip = MidiClip { len: step * run.len() as u32 + record::PPQ, ..Default::default() };
        for (i, k) in run.iter().enumerate() {
            let last = i + 1 == run.len();
            clip.notes.push(crate::project::Note { key: *k, start: i as u32 * step, len: if last { step * 2 } else { step * 9 / 10 }, vel: 0.75 });
        }
        let patch = self.chord_sound();
        let bank = &self.shared.bank;
        for o in &patch.osc {
            bank.load(&o.table);
        }
        let mut e = Engine::new(sr, bank.clone());
        let mut pp = patch.clone();
        pp.global.bpm = bpm;
        e.set_patch(pp);
        let ev = clip.events().iter().map(|x| (record::ticks_to_samples(x.tick, bpm, sr), x.ev)).collect();
        let len = record::ticks_to_samples(clip.len, bpm, sr);
        self.shared.transport.lock().unwrap_or_else(|e| e.into_inner()).start_play(sr, bpm, vec![LayerPlay::new(e, ev, 0.8)], Range { start: 0, looped: None, end: len }, false);
        self.chords.playing = false;
    }

    fn chord_sound(&self) -> Patch {
        let names = sound_names();
        match self.chords.sound {
            0 => self.patch.clone(),
            i => names.get(i).and_then(|n| factory_named(n)).unwrap_or_else(|| self.patch.clone()),
        }
    }

    fn prog_to_studio(&mut self) {
        let Some(p) = self.prog().cloned() else { return };
        if p.chords.is_empty() {
            self.message = "The progression has no chords.".into();
            return;
        }
        let fresh = self.studio.proj.is_none();
        if fresh {
            self.new_project();
        }
        let Some(mut proj) = self.studio.proj.take() else { return };
        self.studio.checkpoint(&proj);
        if fresh {
            proj.bpm = p.bpm;
            proj.name = p.name.clone();
        }
        let bar = record::ticks_per_bar();
        let at = (self.studio.playhead / bar) * bar;
        let (mut c, b) = p.to_clips(self.chords.style, self.chords.times, self.chords.bass);
        c.start = at;
        c.name = p.name.clone();
        let patch = self.chord_sound();
        let empty_first = proj.tracks.len() == 1 && proj.tracks[0].midi.is_empty() && proj.tracks[0].audio.is_empty() && proj.tracks[0].kind == crate::project::TrackKind::Instrument;
        let ti = if empty_first {
            proj.tracks[0].patch = patch.clone();
            0
        } else {
            proj.add_instrument(&patch.name, patch.clone())
        };
        proj.tracks[ti].name = format!("Chords: {}", p.name);
        let len = c.len;
        proj.tracks[ti].midi.push(c);
        if let Some(mut b) = b {
            b.start = at;
            let bp = factory_named("Sub Foundation").unwrap_or_else(|| self.patch.clone());
            let bi = proj.add_instrument("Bass", bp);
            proj.tracks[bi].name = format!("Bass: {}", p.name);
            proj.tracks[bi].midi.push(b);
        }
        if self.chords.set_loop {
            proj.loop_on = true;
            proj.loop_start = at;
            proj.loop_end = at + len;
        }
        self.studio.proj = Some(proj);
        self.studio.touched(self.frame);
        self.save_project_now();
        self.refresh_project_list();
        self.select_track(ti);
        self.tab = Tab::Studio;
        self.message = format!("\"{}\" is in the studio ({} chords x{}).", p.name, p.chords.len(), self.chords.times);
    }

    /// From the piano roll: the clip's notes, grouped into chords, as a new progression.
    pub(super) fn clip_to_progression(&mut self, clip: &MidiClip, bpm: f32) {
        self.ensure_progs();
        let mut p = Progression::from_clip(clip, &format!("{} chords", clip.name), bpm);
        if p.chords.is_empty() {
            self.message = "The clip has no notes.".into();
            return;
        }
        if let Some(f) = progression::suggest_scales(&p).first() {
            p.key = Some((f.root.letter, f.root.acc, f.id));
        }
        if let Some(r) = self.prog_root() {
            let _ = progression::save(&r, &mut p);
        }
        self.chords.list.push(p);
        self.chords.cur = self.chords.list.len() - 1;
        self.chords.sel = Some(0);
        self.tab = Tab::Chords;
        self.message = "Made a chord progression from the clip.".into();
    }

    // ------------------------------------------------------------ files

    fn add_imported(&mut self, mut p: Progression) {
        if p.key.is_none() {
            if let Some(f) = progression::suggest_scales(&p).first() {
                p.key = Some((f.root.letter, f.root.acc, f.id));
            }
        }
        if let Some(r) = self.prog_root() {
            let _ = progression::save(&r, &mut p);
        }
        let name = p.name.clone();
        self.chords.list.push(p);
        self.chords.cur = self.chords.list.len() - 1;
        self.chords.sel = Some(0);
        self.message = format!("Opened \"{name}\".");
    }

    pub(super) fn import_doc(&mut self, path: &std::path::Path, target: DocTarget) {
        let lower = path.to_string_lossy().to_lowercase();
        let is_midi = lower.ends_with(".mid") || lower.ends_with(".midi");
        if target == DocTarget::StudioMidi && is_midi {
            self.import_midi_to_studio(path);
            return;
        }
        self.ensure_progs();
        match progression::import_file(path) {
            Ok(p) => self.add_imported(p),
            Err(e) => self.message = format!("Could not open {}: {e}", path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default()),
        }
    }

    pub(super) fn import_midi_to_studio(&mut self, path: &std::path::Path) {
        let bytes = match std::fs::read(path) {
            Ok(b) => b,
            Err(e) => {
                self.message = format!("Could not read the file: {e}");
                return;
            }
        };
        let (bpm, clips) = match progression::read_midi(&bytes) {
            Ok(x) => x,
            Err(e) => {
                self.message = format!("Could not open the MIDI file: {e}");
                return;
            }
        };
        let fresh = self.studio.proj.is_none();
        if fresh {
            self.new_project();
        }
        let Some(mut proj) = self.studio.proj.take() else { return };
        self.studio.checkpoint(&proj);
        if fresh {
            proj.bpm = bpm;
            proj.tracks.clear();
        }
        let bar = record::ticks_per_bar();
        let at = (self.studio.playhead / bar) * bar;
        let n = clips.len();
        for mut c in clips {
            c.start = at;
            let i = proj.add_instrument(&c.name.clone(), self.patch.clone());
            proj.tracks[i].midi.push(c);
        }
        self.studio.proj = Some(proj);
        self.studio.touched(self.frame);
        self.save_project_now();
        self.message = format!("Imported {n} track(s) from the MIDI file.");
    }

    /// Pick progression / MIDI files (desktop: dialog; phone: the system picker).
    pub(super) fn pick_docs(&mut self, target: DocTarget) {
        self.chords.doc_target = target;
        #[cfg(not(target_os = "android"))]
        {
            let mut d = rfd::FileDialog::new().add_filter("Progressions and MIDI", &["json", "mid", "midi"]);
            if let Some(s) = progression::shared_dir().filter(|d| d.exists()) {
                d = d.set_directory(s);
            }
            if let Some(files) = d.pick_files() {
                for f in files {
                    self.import_doc(&f, target);
                }
            }
        }
        #[cfg(target_os = "android")]
        match crate::android::call_checked("pickDocFiles") {
            Ok(_) => self.message = "Opening the file picker...".into(),
            Err(e) => self.message = format!("Could not open the file picker: {e}"),
        }
    }

    fn poll_docs(&mut self) {
        #[cfg(target_os = "android")]
        if self.frame % 20 == 7 {
            if let Some(s) = crate::android::call_string("getDocState") {
                let n: u64 = s.split('|').next().and_then(|x| x.parse().ok()).unwrap_or(0);
                if n != self.chords.doc_seen {
                    self.chords.doc_seen = n;
                    if let Some(r) = &self.user_root {
                        let d = r.join("Import").join("DocFiles");
                        let files: Vec<PathBuf> = std::fs::read_dir(&d).map(|rd| rd.filter_map(|e| e.ok()).map(|e| e.path()).filter(|p| p.is_file()).collect()).unwrap_or_default();
                        let target = self.chords.doc_target;
                        for f in files {
                            self.import_doc(&f, target);
                            let _ = std::fs::remove_file(&f);
                        }
                    }
                }
            }
        }
    }

    fn export_prog(&mut self, midi: bool) {
        let Some(p) = self.prog().cloned() else { return };
        let Some(root) = self.prog_root() else { return };
        let dir = crate::export::dir(&root);
        let _ = std::fs::create_dir_all(&dir);
        let stem = record::safe_file_name(&p.name);
        let res = if midi {
            let path = record::unique_path(&dir, &stem, ".mid");
            std::fs::write(&path, p.to_midi(self.chords.style, self.chords.bass)).map(|_| path)
        } else {
            let path = record::unique_path(&dir, &stem, &format!(".{}", progression::EXT));
            let mut q = p.clone();
            q.path = None;
            for c in q.chords.iter_mut() {
                c.name = c.detect_name();
            }
            std::fs::write(&path, serde_json::to_string_pretty(&q).unwrap_or_default()).map(|_| path)
        };
        self.rec_exports_dirty();
        match res {
            Ok(path) => {
                #[cfg(target_os = "android")]
                {
                    let name = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                    let mime = if midi { "audio/midi" } else { "application/json" };
                    let ps = path.to_string_lossy().to_string();
                    self.message = match crate::android::call_strings("saveToDownloads", &[&ps, &name, mime]) {
                        Some(w) if !w.starts_with("error:") => format!("Saved {name} to {w}."),
                        _ => format!("Saved {name} (FILES page)."),
                    };
                }
                #[cfg(not(target_os = "android"))]
                {
                    self.message = format!("Saved {}", path.display());
                }
            }
            Err(e) => self.message = format!("Could not save: {e}"),
        }
    }

    // ------------------------------------------------------------ the page

    pub(super) fn chords_tab(&mut self, ui: &mut Ui) {
        self.ensure_progs();
        if self.chords.list.is_empty() {
            self.chords.list.push(Progression { name: "Progression 1".into(), ..Default::default() });
        }
        self.chords.cur = self.chords.cur.min(self.chords.list.len() - 1);
        self.refresh_scales();
        ui.spacing_mut().item_spacing = vec2(4.0, 4.0);
        // the visible width (the scroll area would otherwise offer what was drawn last time)
        let full = (ui.clip_rect().right() - ui.cursor().left()).min(ui.available_width()).max(900.0);
        self.chords_header(ui);
        ui.add_space(6.0);
        ui.horizontal_top(|ui| {
            let studio_w = 604.0f32.min(full * 0.5);
            let left_w = (full - studio_w - 4.0).max(140.0);
            ui.allocate_ui_with_layout(vec2(left_w, CARD_H), Layout::left_to_right(Align::Min).with_main_wrap(true), |ui| {
                ui.set_max_width(left_w);
                self.chord_cards(ui);
            });
            self.to_studio_panel(ui, studio_w);
        });
        ui.add_space(4.0);
        ui.horizontal_top(|ui| {
            let lw = ((full - 8.0) * 0.595).max(600.0);
            let rw = (full - lw - 8.0).max(320.0);
            ui.vertical(|ui| {
                ui.set_width(lw);
                self.chord_editor(ui, lw);
            });
            ui.add_space(4.0);
            ui.vertical(|ui| {
                ui.set_width(rw);
                self.scale_panel(ui, rw);
                self.key_chords_panel(ui, rw);
                self.shared_panel(ui, rw);
            });
        });
    }

    fn refresh_scales(&mut self) {
        let Some(p) = self.prog() else { return };
        let key = format!("{:?}", p.chords.iter().map(|c| (&c.notes, c.bass)).collect::<Vec<_>>());
        if key != self.chords.scales_key {
            self.chords.scales = progression::suggest_scales(p);
            self.chords.scales_key = key;
        }
    }

    fn chords_header(&mut self, ui: &mut Ui) {
        let state = self.shared.transport_state();
        let h = 31.0;
        ui.horizontal_top(|ui| {
            let names: Vec<String> = self.chords.list.iter().map(|p| p.name.clone()).collect();
            group(ui, "PROGRESSION", |ui| {
                ui.horizontal(|ui| {
                    if let Some(n) = &mut self.chords.renaming {
                        let r = ui.add(egui::TextEdit::singleline(n).desired_width(171.0).min_size(vec2(171.0, h)).vertical_align(Align::Center).font(FontId::monospace(10.5)));
                        let enter = r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                        if ui.add(btn("OK", Kind::Primary, 44.0, h)).clicked() || enter {
                            let n = n.trim().to_string();
                            self.chords.renaming = None;
                            if !n.is_empty() {
                                if let Some(p) = self.prog_mut() {
                                    p.name = n;
                                }
                                self.save_prog_now();
                            }
                        }
                    } else {
                        let mut pick = self.chords.cur;
                        fcombo(ui, "prog_pick", 171.0, h, &names[self.chords.cur], |ui| {
                            for (i, n) in names.iter().enumerate() {
                                ui.selectable_value(&mut pick, i, n);
                            }
                        });
                        if pick != self.chords.cur {
                            self.save_prog_now();
                            self.chords.cur = pick;
                            self.chords.sel = Some(0);
                            self.chords.show_scale = None;
                        }
                        if ui.add(btn("Rename", Kind::Plain, 66.0, h)).clicked() {
                            self.chords.renaming = Some(names[self.chords.cur].clone());
                        }
                    }
                    if ui.add(btn("New", Kind::Plain, 47.0, h)).clicked() {
                        self.save_prog_now();
                        let mut p = Progression { name: format!("Progression {}", self.chords.list.len() + 1), bpm: self.patch.global.bpm, ..Default::default() };
                        p.chords.push(ProgChord::from_ref(ChordRef { root: Note::new(0, 0), id: 10, inv: 0 }, 4));
                        p.key = Some((0, 0, theory::MAJOR_SCALE_ID));
                        self.chords.list.push(p);
                        self.chords.cur = self.chords.list.len() - 1;
                        self.chords.sel = Some(0);
                        self.save_prog_now();
                    }
                    if ui.add(btn("Copy", Kind::Plain, 50.0, h)).clicked() {
                        if let Some(mut p) = self.prog().cloned() {
                            p.name = format!("{} copy", p.name);
                            p.path = None;
                            self.chords.list.push(p);
                            self.chords.cur = self.chords.list.len() - 1;
                            self.save_prog_now();
                        }
                    }
                    if !self.chords.confirm_delete {
                        if ui.add(btn("Delete", Kind::Danger, 58.0, h)).clicked() {
                            self.chords.confirm_delete = true;
                        }
                    } else {
                        if ui.add(btn("Really delete?", Kind::Danger, 0.0, h)).clicked() {
                            let p = self.chords.list.remove(self.chords.cur);
                            let _ = progression::delete(&p);
                            self.chords.cur = 0;
                            self.chords.sel = Some(0);
                            self.chords.confirm_delete = false;
                            self.chords.changed_at = None;
                            return;
                        }
                        if ui.add(btn("No", Kind::Plain, 40.0, h)).clicked() {
                            self.chords.confirm_delete = false;
                        }
                    }
                });
            });
            ui.add_space(8.0);
            group(ui, "BPM", |ui| {
                ui.horizontal(|ui| {
                    let mut bpm = self.prog().map(|p| p.bpm).unwrap_or(120.0);
                    let r = ui.add_enabled_ui(state == TState::Stopped, |ui| num(ui, 57.0, h, egui::DragValue::new(&mut bpm).range(30.0..=300.0).speed(0.3).fixed_decimals(0))).inner;
                    if r.changed() {
                        if let Some(p) = self.prog_mut() {
                            p.bpm = bpm;
                        }
                        self.prog_changed();
                    }
                    let playing = self.chords.playing && state == TState::Playing;
                    let b = btn(if playing { "■ STOP" } else { "▶ PLAY" }, if playing { Kind::Accent } else { Kind::Plain }, 78.0, h);
                    if ui.add(b).on_hover_text("Play the progression on a loop (with the sound chosen below)").clicked() {
                        self.prog_play_toggle();
                    }
                });
            });
            ui.add_space(8.0);
            group(ui, "KEY", |ui| {
                let key = self.prog().and_then(|p| p.key_note());
                let th = chord::engine();
                let text = key.map(|(r, id)| format!("{} {}", nn(r), th.scale(id).map(|s| progression::clean_name(&s.name)).unwrap_or_default())).unwrap_or_else(|| "none".into());
                let mut new_key: Option<Option<(i32, i32, u32)>> = None;
                fcombo(ui, "prog_key", 114.0, h, &text, |ui| {
                    ui.set_min_width(260.0);
                    if ui.selectable_label(key.is_none(), "No key").clicked() {
                        new_key = Some(None);
                    }
                    for f in self.chords.scales.iter().take(12) {
                        let label = if f.fit < 0.999 { format!("{}  ({:.0}%)", f.label(), f.fit * 100.0) } else { f.label() };
                        if ui.selectable_label(key == Some((f.root, f.id)), label).clicked() {
                            new_key = Some(Some((f.root.letter, f.root.acc, f.id)));
                        }
                    }
                });
                if let Some(k) = new_key {
                    if let Some(p) = self.prog_mut() {
                        p.key = k;
                    }
                    self.prog_changed();
                }
            });
            group(ui, " ", |ui| vsep(ui, h));
            group(ui, "FILE", |ui| {
                ui.horizontal(|ui| {
                    if ui.add(btn("Open file...", Kind::Plain, 83.0, h)).on_hover_text("A progression (.klprog.json) or a MIDI file").clicked() {
                        self.pick_docs(DocTarget::Chords);
                    }
                    if ui.add(btn("Save .mid", Kind::Plain, 73.0, h)).clicked() {
                        self.export_prog(true);
                    }
                    if ui.add(btn("Save .klprog", Kind::Plain, 87.0, h)).on_hover_text("For the Plachord app").clicked() {
                        self.export_prog(false);
                    }
                });
            });
        });
    }

    /// TO STUDIO: how the progression goes to the studio, and the button that sends it.
    fn to_studio_panel(&mut self, ui: &mut Ui, w: f32) {
        let h = 31.0;
        pane(ui, w, CARD_H, |ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            cap(ui, "TO STUDIO");
            ui.add_space(2.0);
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                sub_group(ui, "PLAY AS", |ui| {
                    let cur = self.chords.style.label();
                    fcombo(ui, "prog_style", 104.0, h, cur, |ui| {
                        for s in Style::ALL {
                            ui.selectable_value(&mut self.chords.style, s, s.label());
                        }
                    });
                });
                sub_group(ui, "REPEAT", |ui| {
                    num(ui, 47.0, h, egui::DragValue::new(&mut self.chords.times).range(1..=32).prefix("x").speed(0.1)).on_hover_text("How many times the progression is repeated");
                });
                sub_group(ui, " ", |ui| {
                    ui.horizontal(|ui| {
                        led_toggle(ui, &mut self.chords.bass, "Bass track", 89.0, h);
                        led_toggle(ui, &mut self.chords.set_loop, "Loop it", 70.0, h);
                    });
                });
                sub_group(ui, "SOUND", |ui| {
                    let names = sound_names();
                    let mut s = self.chords.sound.min(names.len() - 1);
                    fcombo(ui, "prog_sound", 140.0, h, &names[s], |ui| {
                        for (i, n) in names.iter().enumerate() {
                            ui.selectable_value(&mut s, i, n);
                        }
                    });
                    self.chords.sound = s;
                });
                sub_group(ui, " ", |ui| {
                    let bw = ui.available_width().max(110.0);
                    if ui.add(btn("SEND TO STUDIO", Kind::Light, bw, h)).on_hover_text("Add the progression to the studio project as a MIDI clip, at the playhead").clicked() {
                        self.prog_to_studio();
                    }
                });
            });
        });
    }

    fn chord_cards(&mut self, ui: &mut Ui) {
        let state = self.shared.transport_state();
        let Some(p) = self.prog().cloned() else { return };
        let starts = p.starts();
        let play_tick = if self.chords.playing && state == TState::Playing {
            let sr = self.sample_rate().max(1.0);
            let len = p.to_clips(self.chords.style, 1, false).0.len.max(1);
            Some(record::samples_to_ticks(self.shared.tr_pos.load(Ordering::Relaxed), p.bpm, sr) % len)
        } else {
            None
        };
        let mut click = None;
        let mut add = false;
        ui.spacing_mut().item_spacing = vec2(4.0, 4.0);
        for (i, c) in p.chords.iter().enumerate() {
            let (rect, resp) = ui.allocate_exact_size(vec2(127.0, CARD_H), Sense::click());
            let active = play_tick.map(|t| t >= starts[i] && t < starts[i + 1]).unwrap_or(false);
            let sel = self.chords.sel == Some(i);
            let hov = resp.hovered();
            let pt = ui.painter();
            let fill = if active {
                Color32::from_rgb(0x1f, 0x2a, 0x1c)
            } else if sel {
                ROW_SEL
            } else if hov {
                Color32::from_rgb(0x25, 0x26, 0x2a)
            } else {
                ROW
            };
            pt.rect_filled(rect, 1.0, fill);
            let edge = if active { LED } else if sel { ACCENT } else { WELL_EDGE };
            pt.rect_stroke(rect, 1.0, stk(if sel || active { 1.5 } else { 1.0 }, edge), StrokeKind::Inside);
            pt.text(rect.min + vec2(7.0, 5.0), Align2::LEFT_TOP, format!("{}", i + 1), FontId::monospace(9.0), FAINT);
            let rn = progression::roman(&p, c);
            pt.text(rect.right_top() + vec2(-7.0, 4.0), Align2::RIGHT_TOP, rn, FontId::proportional(10.5), if sel { ACCENT } else { DIM });
            pt.text(rect.center_top() + vec2(0.0, 26.0), Align2::CENTER_CENTER, c.detect_name(), FontId::proportional(18.0), if sel { Color32::from_rgb(0xf3, 0xe2, 0xc2) } else { TEXT });
            // mini keyboard of the chord's notes
            let kr = Rect::from_min_size(pos2(rect.min.x + 7.0, rect.min.y + 41.0), vec2(rect.width() - 14.0, 19.0));
            mini_keys(pt, kr, &c.notes);
            pt.text(rect.center_bottom() + vec2(0.0, -8.0), Align2::CENTER_CENTER, format!("{} x {} beat{}{}", c.strikes, c.beats, if c.beats == 1.0 { "" } else { "s" }, if c.arpeggio { " arp" } else { "" }), FontId::proportional(9.0), DIM);
            if resp.clicked() {
                click = Some(i);
            }
        }
        // "+ ADD CHORD", dashed
        let (rect, resp) = ui.allocate_exact_size(vec2(88.0, CARD_H), Sense::click());
        {
            let pt = ui.painter();
            if resp.hovered() {
                pt.rect_filled(rect, 1.0, Color32::from_rgb(0x1d, 0x1e, 0x21));
            }
            let r = rect.shrink(0.5);
            let col = Color32::from_rgb(0x44, 0x46, 0x4b);
            for (a, b) in [(r.left_top(), r.right_top()), (r.right_top(), r.right_bottom()), (r.right_bottom(), r.left_bottom()), (r.left_bottom(), r.left_top())] {
                pt.extend(Shape::dashed_line(&[a, b], stk(1.0, col), 3.0, 2.0));
            }
            pt.text(rect.center() - vec2(0.0, 7.0), Align2::CENTER_CENTER, "+ ADD", FontId::proportional(10.5), DIM);
            pt.text(rect.center() + vec2(0.0, 7.0), Align2::CENTER_CENTER, "CHORD", FontId::proportional(10.5), DIM);
        }
        if resp.clicked() {
            add = true;
        }
        if let Some(i) = click {
            self.chords.sel = Some(i);
            let keys = p.chords[i].notes.clone();
            self.hear(&keys);
        }
        if add {
            let c = p.chords.last().cloned().unwrap_or_default();
            if let Some(pm) = self.prog_mut() {
                pm.chords.push(c);
                let n = pm.chords.len() - 1;
                self.chords.sel = Some(n);
            }
            self.prog_changed();
        }
    }

    fn chord_editor(&mut self, ui: &mut Ui, w: f32) {
        let Some(i) = self.chords.sel.filter(|i| self.prog().map(|p| *i < p.chords.len()).unwrap_or(false)) else {
            pane(ui, w, 200.0, |ui| {
                ui.label(RichText::new("Pick a chord above, or add one.").size(10.5).color(DIM));
            });
            return;
        };
        let th = chord::engine();
        let mut c = self.prog().unwrap().chords[i].clone();
        let orig = c.clone();
        let n = self.prog().unwrap().chords.len();
        let h = 31.0;
        pane(ui, w, 0.0, |ui| {
            ui.spacing_mut().item_spacing = vec2(4.0, 6.0);
            // what the notes make, and picking one from the dictionary
            let mut keys = c.notes.clone();
            if let Some(b) = c.bass {
                keys.push(b);
            }
            let det = chord::detect(&keys);
            ui.horizontal_top(|ui| {
                ui.vertical(|ui| {
                    ui.set_width(294.0);
                    ui.spacing_mut().item_spacing.y = 2.0;
                    cap(ui, &format!("CHORD {} OF {}", i + 1, n));
                    match &det {
                        Some(d) => {
                            ui.horizontal_top(|ui| {
                                ui.label(RichText::new(&d.name).size(28.0).strong().color(ACCENT));
                                ui.add_space(6.0);
                                ui.vertical(|ui| {
                                    ui.spacing_mut().item_spacing.y = 1.0;
                                    ui.add_space(2.0);
                                    ui.label(RichText::new(&d.full).size(12.0).strong().color(TEXT));
                                    ui.horizontal(|ui| {
                                        ui.label(RichText::new(&d.notes).monospace().size(10.0).color(DIM));
                                        if !d.others.is_empty() {
                                            ui.add_space(10.0);
                                            ui.label(RichText::new(format!("or: {}", d.others.join(", "))).monospace().size(9.5).color(FAINT));
                                        }
                                    });
                                });
                            });
                        }
                        None => {
                            ui.add_space(6.0);
                            ui.label(RichText::new("no notes").size(12.0).color(DIM));
                        }
                    }
                });
                let mut changed = false;
                group(ui, "FROM THE LIST", |ui| {
                    ui.horizontal(|ui| {
                        fcombo(ui, "pk_root", 52.0, h, nn(self.chords.pick_root), |ui| {
                            for r in theory::ROOTS17 {
                                changed |= ui.selectable_value(&mut self.chords.pick_root, r, nn(r)).changed();
                            }
                        });
                        let ctext = th.chord(self.chords.pick_id).map(|c| format!("{}  {}", c.symbol(), c.name)).unwrap_or_default();
                        fcombo(ui, "pk_type", 130.0, h, ctext, |ui| {
                            ScrollArea::vertical().max_height(340.0).show(ui, |ui| {
                                for ct in th.chords.iter().filter(|c| !c.is_relative()) {
                                    if ui.selectable_label(self.chords.pick_id == ct.id, format!("{}  {}", ct.symbol(), ct.name)).clicked() {
                                        self.chords.pick_id = ct.id;
                                        self.chords.pick_inv = 0;
                                        changed = true;
                                    }
                                }
                            });
                        });
                    });
                });
                ui.add_space(6.0);
                let maxinv = th.chord(self.chords.pick_id).map(|c| c.max_inversion()).unwrap_or(0);
                group(ui, "INV", |ui| {
                    changed |= num(ui, 41.0, h, egui::DragValue::new(&mut self.chords.pick_inv).range(0..=maxinv)).changed();
                });
                group(ui, "OCT", |ui| {
                    changed |= num(ui, 41.0, h, egui::DragValue::new(&mut self.chords.pick_oct).range(1..=7)).changed();
                });
                ui.add_space(4.0);
                group(ui, " ", |ui| {
                    if ui.add(btn("Use", Kind::Plain, 57.0, h)).on_hover_text("Replace this chord's notes with the chord picked here").clicked() || changed {
                        let nc = ProgChord::from_ref(ChordRef { root: self.chords.pick_root, id: self.chords.pick_id, inv: self.chords.pick_inv }, self.chords.pick_oct);
                        c.notes = nc.notes;
                        c.bass = None;
                    }
                });
            });
            // the keyboard range
            ui.horizontal(|ui| {
                if ui.add(btn("<", Kind::Plain, 31.0, 27.0)).on_hover_text("Lower octaves").clicked() {
                    self.chords.kb_low = self.chords.kb_low.saturating_sub(12).max(12);
                }
                let (r, _) = ui.allocate_exact_size(vec2(72.0, 27.0), Sense::hover());
                well(ui.painter(), r);
                ui.painter().text(r.center(), Align2::CENTER_CENTER, format!("C{} - B{}", self.chords.kb_low as i32 / 12 - 1, self.chords.kb_low as i32 / 12 + 2), FontId::monospace(10.0), HI);
                if ui.add(btn(">", Kind::Plain, 31.0, 27.0)).on_hover_text("Higher octaves").clicked() {
                    self.chords.kb_low = (self.chords.kb_low + 12).min(84);
                }
                ui.add_space(8.0);
                ui.label(RichText::new("Tap keys to add or remove notes.  Dots = notes of the key / scale.").size(9.0).color(FAINT));
            });
            // the keyboard: tap keys to add or take away notes
            let scale = self.chords.show_scale.or_else(|| self.prog().and_then(|p| p.key_note()));
            let (spcs, sroot) = scale.map(|(r, id)| (progression::scale_pcs(r, id), Some(r.pc()))).unwrap_or((vec![], None));
            if let Some(k) = chord_keyboard(ui, self.chords.kb_low, 4, &c.notes, c.bass, &spcs, sroot) {
                if let Some(p) = c.notes.iter().position(|x| *x == k) {
                    c.notes.remove(p);
                } else if c.bass == Some(k) {
                    c.bass = None;
                } else {
                    c.notes.push(k);
                    c.notes.sort_unstable();
                    self.hear(&[k]);
                }
            }
            // edit the notes
            let bh = 33.0;
            ui.horizontal(|ui| {
                if ui.add(btn("CAPTURE", Kind::Accent, 72.0, bh)).on_hover_text("Use the keys held now (MIDI keyboard or the PLAY page)").clicked() {
                    let held = *self.shared.keys.lock().unwrap_or_else(|e| e.into_inner());
                    let ks: Vec<u8> = (0..128u8).filter(|n| held[*n as usize]).collect();
                    if ks.is_empty() {
                        self.message = "Hold the chord on your keyboard, then press CAPTURE.".into();
                    } else {
                        c.notes = ks;
                        c.bass = None;
                    }
                }
                if ui.add(btn("Hear", Kind::Plain, 52.0, bh)).clicked() {
                    let mut ks = c.notes.clone();
                    ks.extend(c.bass);
                    self.hear(&ks);
                }
                vsep(ui, bh);
                for (t, d, bw) in [("-12", -12i32, 39.0), ("-1", -1, 34.0), ("+1", 1, 34.0), ("+12", 12, 39.0)] {
                    if ui.add(btn(t, Kind::Plain, bw, bh)).on_hover_text("Transpose").clicked() {
                        c.notes = c.notes.iter().map(|k| (*k as i32 + d).clamp(0, 127) as u8).collect();
                        c.bass = c.bass.map(|b| (b as i32 + d).clamp(0, 127) as u8);
                    }
                }
                vsep(ui, bh);
                if ui.add(btn("Invert up", Kind::Plain, 78.0, bh)).on_hover_text("Lowest note up an octave").clicked() && !c.notes.is_empty() {
                    let k = c.notes.remove(0);
                    c.notes.push((k + 12).min(127));
                    c.notes.sort_unstable();
                }
                if ui.add(btn("Invert down", Kind::Plain, 88.0, bh)).on_hover_text("Highest note down an octave").clicked() && !c.notes.is_empty() {
                    let k = c.notes.pop().unwrap();
                    c.notes.push(k.saturating_sub(12));
                    c.notes.sort_unstable();
                    c.notes.dedup();
                }
                vsep(ui, bh);
                if ui.add(btn("Clear", Kind::Ghost, 52.0, bh)).clicked() {
                    c.notes.clear();
                    c.bass = None;
                }
            });
            // timing, bass, order
            ui.horizontal(|ui| {
                cap(ui, "BEATS / STRIKE");
                num(ui, 52.0, h, egui::DragValue::new(&mut c.beats).range(0.25..=16.0).speed(0.05).fixed_decimals(2));
                ui.add_space(4.0);
                cap(ui, "STRIKES");
                num(ui, 41.0, h, egui::DragValue::new(&mut c.strikes).range(1..=32).speed(0.1));
                ui.add_space(4.0);
                led_toggle(ui, &mut c.arpeggio, "Arpeggio", 72.0, h);
                ui.add_space(2.0);
                cap(ui, "BASS");
                let low = c.notes.first().copied().unwrap_or(60);
                let btxt = c.bass.map(chord::note_name).unwrap_or_else(|| "none".into());
                fcombo(ui, "pc_bass", 62.0, h, btxt, |ui| {
                    ui.selectable_value(&mut c.bass, None, "none");
                    for pc in 0..12u8 {
                        // the nearest key of that name below the chord
                        let mut k = (low / 12) * 12 + pc;
                        while k >= low && k >= 12 {
                            k -= 12;
                        }
                        ui.selectable_value(&mut c.bass, Some(k), chord::note_name(k));
                    }
                });
                vsep(ui, h);
                let mut act = 0;
                if ui.add_enabled(i > 0, btn("Move left", Kind::Plain, 64.0, h)).clicked() {
                    act = 1;
                }
                if ui.add_enabled(i + 1 < n, btn("Move right", Kind::Plain, 70.0, h)).clicked() {
                    act = 2;
                }
                if ui.add(btn("Duplicate", Kind::Plain, 64.0, h)).clicked() {
                    act = 3;
                }
                if ui.add(btn("Remove", Kind::Danger, 58.0, h)).clicked() {
                    act = 4;
                }
                if act != 0 {
                    let cur = self.chords.cur;
                    let p = &mut self.chords.list[cur];
                    match act {
                        1 => {
                            p.chords.swap(i, i - 1);
                            self.chords.sel = Some(i - 1);
                        }
                        2 => {
                            p.chords.swap(i, i + 1);
                            self.chords.sel = Some(i + 1);
                        }
                        3 => {
                            p.chords.insert(i + 1, p.chords[i].clone());
                            self.chords.sel = Some(i + 1);
                        }
                        _ => {
                            p.chords.remove(i);
                            self.chords.sel = if p.chords.is_empty() { None } else { Some(i.saturating_sub(1).min(p.chords.len() - 1)) };
                        }
                    }
                    self.prog_changed();
                }
            });
            // modes on this chord
            let modes = progression::modes_for_chord(&c);
            if !modes.is_empty() {
                let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover());
                ui.painter().rect_filled(r, 0.0, WELL_EDGE);
                cap(ui, "MODES ON THIS CHORD");
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = vec2(3.0, 3.0);
                    ui.spacing_mut().button_padding.x = 12.0;
                    for m in &modes {
                        let on = self.chords.show_scale == Some((m.root, m.id));
                        let b = btn(m.label(), if on { Kind::Accent } else { Kind::Ghost }, 0.0, 24.0);
                        if ui.add(b).on_hover_text("Show on the keyboard").clicked() {
                            self.chords.show_scale = if on { None } else { Some((m.root, m.id)) };
                        }
                    }
                });
            }
        });
        // write back if anything changed (and the chord still exists)
        if c != orig {
            let cur = self.chords.cur;
            if let Some(slot) = self.chords.list.get_mut(cur).and_then(|p| p.chords.get_mut(i)) {
                if *slot == orig {
                    c.name = c.detect_name();
                    *slot = c;
                    self.prog_changed();
                }
            }
        }
    }

    fn scale_panel(&mut self, ui: &mut Ui, w: f32) {
        pane(ui, w, 0.0, |ui| {
            ui.spacing_mut().item_spacing = vec2(4.0, 4.0);
            cap(ui, "SCALES & MODES FOR THIS PROGRESSION");
            if self.chords.scales.is_empty() {
                ui.label(RichText::new("Add chords to see which scales fit.").size(9.5).color(FAINT));
                return;
            }
            let key = self.prog().and_then(|p| p.key_note());
            let mut set_key = None;
            let mut play: Option<(Note, u32)> = None;
            // the shown scale: its notes, big, and a play button
            if let Some((root, id)) = self.chords.show_scale.or(key) {
                ui.horizontal(|ui| {
                    if ui.add(btn("▶ PLAY SCALE", Kind::Plain, 103.0, 27.0)).clicked() {
                        play = Some((root, id));
                    }
                    ui.add_space(4.0);
                    ui.label(RichText::new(progression::scale_note_names(root, id)).monospace().size(11.5).color(TEXT));
                });
            }
            ScrollArea::vertical().id_salt("scales").max_height(6.0 * 25.0 - 2.0).show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                for f in self.chords.scales.clone() {
                    let rw = ui.available_width();
                    let (r, _) = ui.allocate_exact_size(vec2(rw, 23.0), Sense::hover());
                    let on = self.chords.show_scale == Some((f.root, f.id));
                    let is_key = key == Some((f.root, f.id));
                    let name_r = Rect::from_min_max(pos2(r.left() + 36.0, r.top()), pos2(r.right() - 84.0, r.bottom()));
                    let resp = ui.interact(name_r, ui.id().with(("scale_row", f.root.letter, f.root.acc, f.id)), Sense::click()).on_hover_text("Show its notes on the keyboard");
                    {
                        let pt = ui.painter();
                        let fill = if is_key {
                            ROW_SEL
                        } else if on {
                            Color32::from_rgb(0x2a, 0x2b, 0x2f)
                        } else if resp.hovered() {
                            Color32::from_rgb(0x25, 0x26, 0x2a)
                        } else {
                            ROW
                        };
                        pt.rect_filled(r, 0.0, fill);
                        let edge = if is_key { ACCENT } else if on { LIGHT } else { WELL_EDGE };
                        pt.rect_filled(Rect::from_min_size(r.min, vec2(2.0, r.height())), 0.0, edge);
                        pt.text(pos2(r.left() + 38.0, r.center().y), Align2::LEFT_CENTER, f.label(), FontId::proportional(10.5), if is_key { ACCENT } else { TEXT });
                        let x = r.left() + (rw * 0.3).max(140.0);
                        pt.text(pos2(x, r.center().y), Align2::LEFT_CENTER, progression::scale_note_names(f.root, f.id), FontId::monospace(9.0), DIM);
                        if f.fit < 0.999 {
                            pt.text(pos2(r.right() - 88.0, r.center().y), Align2::RIGHT_CENTER, format!("{:.0}% fit", f.fit * 100.0), FontId::monospace(9.0), FAINT);
                        }
                        if is_key {
                            pt.text(pos2(r.right() - 8.0, r.center().y), Align2::RIGHT_CENTER, "the key", FontId::proportional(10.0), ACCENT);
                        }
                    }
                    if resp.clicked() {
                        self.chords.show_scale = if on { None } else { Some((f.root, f.id)) };
                    }
                    if ui.put(Rect::from_min_size(r.min + vec2(5.0, 2.0), vec2(27.0, 19.0)), btn("▶", Kind::Plain, 27.0, 19.0)).on_hover_text("Hear the scale").clicked() {
                        play = Some((f.root, f.id));
                    }
                    if !is_key && ui.put(Rect::from_min_size(pos2(r.right() - 78.0, r.top() + 2.0), vec2(73.0, 19.0)), btn("Use as key", Kind::Plain, 73.0, 19.0)).clicked() {
                        set_key = Some((f.root.letter, f.root.acc, f.id));
                    }
                }
            });
            if let Some(k) = set_key {
                if let Some(p) = self.prog_mut() {
                    p.key = Some(k);
                }
                self.prog_changed();
            }
            if let Some((r, id)) = play {
                self.play_scale(r, id);
            }
        });
    }

    /// The chords of the shown scale (or the key); tap one to add it.
    fn key_chords_panel(&mut self, ui: &mut Ui, w: f32) {
        if self.chords.scales.is_empty() {
            return;
        }
        let key = self.prog().and_then(|p| p.key_note());
        let Some((root, id)) = self.chords.show_scale.or(key) else { return };
        pane(ui, w, 0.0, |ui| {
            ui.spacing_mut().item_spacing = vec2(4.0, 4.0);
            ui.horizontal(|ui| {
                let sname = chord::engine().scale(id).map(|s| progression::clean_name(&s.name)).unwrap_or_default();
                cap(ui, &format!("CHORDS IN {} {}", nn(root), sname.to_uppercase()));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    led_toggle(ui, &mut self.chords.sevenths, "7ths", 57.0, 24.0);
                });
            });
            let list = progression::key_chords(root, id, self.chords.sevenths);
            let mut add = None;
            if !list.is_empty() {
                ui.horizontal(|ui| {
                    let gap = 4.0;
                    let n = list.len() as f32;
                    let bw = ((ui.available_width() - gap * (n - 1.0)) / n).max(36.0);
                    for (label, cref) in &list {
                        let name = chord::engine().chord_name(cref, Notation::English);
                        let (r, resp) = ui.allocate_exact_size(vec2(bw, 41.0), Sense::click());
                        let resp = resp.on_hover_text("Add to the progression");
                        let pt = ui.painter();
                        pt.rect_filled(r, 1.0, if resp.hovered() { Color32::from_rgb(0x34, 0x36, 0x3b) } else { BTN });
                        pt.rect_stroke(r, 1.0, stk(1.0, BTN_EDGE), StrokeKind::Inside);
                        pt.text(pos2(r.center().x, r.top() + 12.0), Align2::CENTER_CENTER, label, FontId::proportional(9.0), DIM);
                        pt.text(pos2(r.center().x, r.top() + 28.0), Align2::CENTER_CENTER, name, FontId::proportional(12.0), TEXT);
                        if resp.clicked() {
                            add = Some(*cref);
                        }
                    }
                });
            }
            if let Some(cref) = add {
                let mut nc = ProgChord::from_ref(cref, 4);
                if let Some(last) = self.prog().and_then(|p| p.chords.last()) {
                    nc.beats = last.beats;
                    nc.strikes = last.strikes;
                }
                let keys = nc.notes.clone();
                if let Some(p) = self.prog_mut() {
                    p.chords.push(nc);
                    let n = p.chords.len() - 1;
                    self.chords.sel = Some(n);
                }
                self.hear(&keys);
                self.prog_changed();
            }
        });
    }

    fn shared_panel(&mut self, ui: &mut Ui, w: f32) {
        if !self.chords.shared_loaded {
            self.chords.shared_loaded = true;
            self.chords.shared = progression::shared_files();
        }
        pane(ui, w, 0.0, |ui| {
            ui.spacing_mut().item_spacing = vec2(4.0, 4.0);
            ui.horizontal(|ui| {
                cap(ui, "FROM PLACHORD");
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui.add(btn("Refresh", Kind::Plain, 62.0, 27.0)).clicked() {
                        self.chords.shared = progression::shared_files();
                    }
                });
            });
            let dir = progression::shared_dir().map(|d| d.display().to_string()).unwrap_or_default();
            ui.label(RichText::new(format!("Files the Plachord app saves in {dir}")).size(9.0).color(FAINT));
            #[cfg(target_os = "android")]
            if !self.storage_access {
                if ui.add(btn("Allow file access (to see them)", Kind::Plain, 0.0, 27.0)).clicked() {
                    let _ = crate::android::call_checked("askStorageAccess");
                }
                ui.label(RichText::new("Or use Open file... above to pick one.").size(9.0).color(FAINT));
            }
            if self.chords.shared.is_empty() {
                ui.label(RichText::new("Nothing there yet. In Plachord: Chord Progression > Export for Klarum.").size(9.5).color(FAINT));
                return;
            }
            let mut open = None;
            ScrollArea::vertical().id_salt("shared").max_height(160.0).show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                for f in &self.chords.shared {
                    let name = f.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(&name).monospace().size(10.0).color(TEXT));
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if ui.add(btn("Open", Kind::Plain, 52.0, 24.0)).clicked() {
                                open = Some(f.clone());
                            }
                        });
                    });
                }
            });
            if let Some(f) = open {
                self.import_doc(&f, DocTarget::Chords);
            }
        });
    }
}

// ------------------------------------------------------------ look

const CARD_H: f32 = 78.0;
/// Recessed readouts and wells.
const WELL: Color32 = Color32::from_rgb(0x0b, 0x0c, 0x0c);
const WELL_EDGE: Color32 = Color32::from_rgb(0x2d, 0x2f, 0x33);
const FIELD_EDGE: Color32 = Color32::from_rgb(0x33, 0x35, 0x3a);
const FAINT: Color32 = Color32::from_rgb(0x5d, 0x5d, 0x5a);
const HI: Color32 = Color32::from_rgb(0xef, 0xe9, 0xda);
const ROW: Color32 = Color32::from_rgb(0x20, 0x21, 0x25);
const ROW_SEL: Color32 = Color32::from_rgb(0x26, 0x22, 0x19);
const PANE: Color32 = Color32::from_rgb(0x1b, 0x1c, 0x1f);
const PANE_EDGE: Color32 = Color32::from_rgb(0x2b, 0x2d, 0x31);
const KEY_BLACK: Color32 = Color32::from_rgb(0x1d, 0x1e, 0x21);
const KEY_LABEL: Color32 = Color32::from_rgb(0x5a, 0x58, 0x52);
const DOT: Color32 = Color32::from_rgb(0x6f, 0x6d, 0x66);
/// A bass note on the keyboard: a darker amber than the chord's keys.
const BASS_KEY: Color32 = Color32::from_rgb(0xa8, 0x74, 0x24);

/// Bold caption.
fn cap(ui: &mut Ui, t: &str) {
    ui.label(RichText::new(t).size(9.0).strong().color(DIM));
}

/// A caption over a group of controls.
fn group<R>(ui: &mut Ui, t: &str, add: impl FnOnce(&mut Ui) -> R) -> R {
    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing.y = 3.0;
        cap(ui, t);
        add(ui)
    })
    .inner
}

/// A fainter caption over a group of controls (inside a panel).
fn sub_group<R>(ui: &mut Ui, t: &str, add: impl FnOnce(&mut Ui) -> R) -> R {
    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing.y = 3.0;
        ui.label(RichText::new(t).size(8.5).strong().color(FAINT));
        add(ui)
    })
    .inner
}

/// Vertical divider between groups of buttons.
fn vsep(ui: &mut Ui, h: f32) {
    let (r, _) = ui.allocate_exact_size(vec2(7.0, h), Sense::hover());
    ui.painter().rect_filled(Rect::from_min_max(pos2(r.center().x, r.top() + 4.0), pos2(r.center().x + 1.0, r.bottom() - 4.0)), 0.0, Color32::from_rgb(0x3b, 0x3d, 0x42));
}

fn well(p: &egui::Painter, r: Rect) {
    p.rect_filled(r, 1.0, WELL);
    p.rect_stroke(r, 1.0, stk(1.0, WELL_EDGE), StrokeKind::Inside);
}

/// A section panel `w` wide (at least `min_h` tall).
fn pane<R>(ui: &mut Ui, w: f32, min_h: f32, add: impl FnOnce(&mut Ui) -> R) -> R {
    Frame::new()
        .fill(PANE)
        .stroke(stk(1.0, PANE_EDGE))
        .inner_margin(Margin::same(8))
        .show(ui, |ui| {
            ui.set_width(w - 18.0);
            ui.set_min_height((min_h - 18.0).max(0.0));
            ui.vertical(|ui| add(ui)).inner
        })
        .inner
}

/// A combo in the field style: dark fill, monospace text, a painted down-triangle.
fn fcombo<R>(ui: &mut Ui, salt: impl std::hash::Hash, w: f32, h: f32, text: impl Into<String>, add: impl FnOnce(&mut Ui) -> R) -> Option<R> {
    ui.scope(|ui| {
        ui.set_max_width(w);
        let s = ui.style_mut();
        s.spacing.button_padding = vec2(7.0, ((h - 13.0) * 0.5).max(1.0));
        s.spacing.interact_size.y = h;
        s.spacing.icon_width = 10.0;
        s.spacing.icon_spacing = 4.0;
        let v = &mut s.visuals.widgets;
        for x in [&mut v.inactive, &mut v.hovered, &mut v.active, &mut v.open] {
            x.weak_bg_fill = FIELD;
            x.bg_fill = FIELD;
            x.corner_radius = CornerRadius::same(1);
            x.expansion = 0.0;
            x.fg_stroke.color = TEXT;
        }
        v.inactive.bg_stroke = stk(1.0, FIELD_EDGE);
        v.hovered.bg_stroke = stk(1.0, Color32::from_rgb(0x4a, 0x4c, 0x51));
        v.active.bg_stroke = stk(1.0, ACCENT);
        v.open.bg_stroke = stk(1.0, ACCENT);
        ComboBox::from_id_salt(salt)
            .width(w)
            .wrap_mode(egui::TextWrapMode::Truncate)
            .selected_text(RichText::new(text.into()).monospace().size(10.5).color(TEXT))
            .icon(|ui, r, _v, _open, _ab| {
                let c = r.center();
                ui.painter().add(Shape::convex_polygon(vec![pos2(c.x - 3.5, c.y - 2.0), pos2(c.x + 3.5, c.y - 2.0), pos2(c.x, c.y + 2.0)], DIM, Stroke::NONE));
            })
            .show_ui(ui, add)
            .inner
    })
    .inner
}

/// A number readout (drag up or down, double-tap to type) in the recessed style.
fn num(ui: &mut Ui, w: f32, h: f32, dv: egui::DragValue) -> Response {
    ui.scope(|ui| {
        let s = ui.style_mut();
        s.text_styles.insert(egui::TextStyle::Monospace, FontId::monospace(12.0));
        s.drag_value_text_style = egui::TextStyle::Monospace;
        s.visuals.override_text_color = Some(HI);
        let v = &mut s.visuals.widgets;
        for x in [&mut v.inactive, &mut v.hovered, &mut v.active] {
            x.weak_bg_fill = WELL;
            x.bg_fill = WELL;
            x.corner_radius = CornerRadius::same(1);
            x.expansion = 0.0;
        }
        v.inactive.bg_stroke = stk(1.0, WELL_EDGE);
        v.hovered.bg_stroke = stk(1.0, Color32::from_rgb(0x4a, 0x4c, 0x51));
        v.active.bg_stroke = stk(1.0, ACCENT);
        ui.add_sized(vec2(w, h), dv)
    })
    .inner
}

/// A small keyboard picture with the chord's keys lit (two octaves or more).
fn mini_keys(p: &egui::Painter, r: Rect, keys: &[u8]) {
    p.rect_filled(r, 0.0, WELL);
    if keys.is_empty() {
        return;
    }
    let lo = (keys[0] / 12) * 12;
    let mut hi = (keys[keys.len() - 1] / 12 + 1) * 12;
    if hi < lo + 24 {
        hi = lo + 24;
    }
    let whites: Vec<u8> = (lo..hi).filter(|k| !is_black(*k)).collect();
    let ww = r.width() / whites.len() as f32;
    let round = CornerRadius { nw: 0, ne: 0, sw: 1, se: 1 };
    for (i, k) in whites.iter().enumerate() {
        let kr = Rect::from_min_size(pos2(r.min.x + i as f32 * ww + 0.5, r.min.y), vec2(ww - 1.0, r.height() - 1.0));
        p.rect_filled(kr, round, if keys.contains(k) { ACCENT } else { LIGHT });
    }
    for (i, k) in whites.iter().enumerate() {
        let b = k + 1;
        if is_black(b) && b < hi {
            let bw = ww * 0.6;
            let kr = Rect::from_min_size(pos2(r.min.x + (i as f32 + 1.0) * ww - bw * 0.5, r.min.y), vec2(bw, r.height() * 0.6));
            p.rect_filled(kr, round, if keys.contains(&b) { ACCENT } else { KEY_BLACK });
        }
    }
}

/// A clickable keyboard of `octaves` octaves from `low`. Returns the key tapped.
fn chord_keyboard(ui: &mut Ui, low: u8, octaves: u8, on: &[u8], bass: Option<u8>, scale: &[i32], root: Option<i32>) -> Option<u8> {
    let w = ui.available_width().max(400.0);
    let h = 83.0;
    let (rect, resp) = ui.allocate_exact_size(vec2(w, h), Sense::click());
    let p = ui.painter_at(rect);
    p.rect_filled(rect, 0.0, WELL);
    let top = (low as u16 + octaves as u16 * 12).min(128) as u8;
    let whites: Vec<u8> = (low..top).filter(|k| !is_black(*k)).collect();
    let ww = rect.width() / whites.len().max(1) as f32;
    let round = CornerRadius { nw: 0, ne: 0, sw: 2, se: 2 };
    let lit_col = |k: u8| if bass == Some(k) { BASS_KEY } else { ACCENT };
    let mut white_rects = vec![];
    for (i, k) in whites.iter().enumerate() {
        let r = Rect::from_min_size(pos2(rect.min.x + i as f32 * ww + 0.5, rect.min.y), vec2(ww - 1.0, h - 1.0));
        let lit = on.contains(k) || bass == Some(*k);
        p.rect_filled(r, round, if lit { lit_col(*k) } else { LIGHT });
        if scale.contains(&((*k % 12) as i32)) {
            let is_root = root == Some((*k % 12) as i32);
            p.circle_filled(pos2(r.center().x, r.top() + h * 0.69), 3.5, if is_root { ACCENT } else { DOT });
        }
        if k % 12 == 0 {
            p.text(pos2(r.left() + 3.0, r.bottom() - 4.0), Align2::LEFT_BOTTOM, chord::note_name(*k), FontId::proportional(8.5), KEY_LABEL);
        }
        white_rects.push((*k, r));
    }
    let mut black_rects = vec![];
    for (i, k) in whites.iter().enumerate() {
        let b = k + 1;
        if is_black(b) && b < top {
            let bw = ww * 0.58;
            let r = Rect::from_min_size(pos2(rect.min.x + (i as f32 + 1.0) * ww - bw * 0.5, rect.min.y), vec2(bw, h * 0.58));
            let lit = on.contains(&b) || bass == Some(b);
            p.rect_filled(r, round, if lit { lit_col(b) } else { KEY_BLACK });
            p.rect_stroke(r, round, stk(1.0, WELL), StrokeKind::Inside);
            if scale.contains(&((b % 12) as i32)) {
                let is_root = root == Some((b % 12) as i32);
                p.circle_filled(pos2(r.center().x, r.bottom() - 8.0), 3.0, if is_root { ACCENT } else { DOT });
            }
            black_rects.push((b, r));
        }
    }
    if resp.clicked() {
        let pos = resp.interact_pointer_pos()?;
        if let Some((k, _)) = black_rects.iter().find(|(_, r)| r.contains(pos)) {
            return Some(*k);
        }
        if let Some((k, _)) = white_rects.iter().find(|(_, r)| r.contains(pos)) {
            return Some(*k);
        }
    }
    None
}
