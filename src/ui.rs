//! The screen: oscillators, filters, envelopes, LFOs, macros, effects, matrix, settings
//! and a playable keyboard (mouse, multi-touch and computer keys).
use crate::audio::{self, AudioOut, Shared, Status};
use crate::convert;
use crate::dsp::engine::{src_index, warp_out, warp_phase, Ev};
use crate::dsp::filter;
use crate::dsp::modsrc::{eval_points, shape, Lfo};
use crate::dsp::wavetable::{Bank, Wavetable};
use crate::midi::{self, Midi};
use crate::patch::*;
use crate::presets;
use crate::packs;

mod chords;
mod extras;
mod files;
mod pianoroll;
mod studio;
mod blobtune;
mod theme;
mod osc_page;
use theme::*;

fn stk(w: f32, c: Color32) -> Stroke {
    Stroke::new(w, c)
}
use eframe::egui::{
    self, pos2, vec2, Align, Align2, Color32, ComboBox, Event, FontId, Frame, Id, Key, Layout, Margin, Pos2, Rect,
    Response, RichText, ScrollArea, Sense, Shape, Stroke, StrokeKind, TouchPhase, Ui, UiBuilder, Vec2,
};
use std::collections::{HashMap, HashSet};
use std::f32::consts::PI;
use std::hash::Hash;
use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::sync::Arc;

const BG: Color32 = Color32::from_rgb(0x12, 0x13, 0x14);
const TOP: Color32 = Color32::from_rgb(0x0d, 0x0e, 0x0f);
const PANEL: Color32 = Color32::from_rgb(0x17, 0x18, 0x1a);
const PANEL2: Color32 = Color32::from_rgb(0x2a, 0x2b, 0x30);
const EDGE: Color32 = Color32::from_rgb(0x39, 0x3b, 0x40);
const TEXT: Color32 = Color32::from_rgb(0xdd, 0xdb, 0xd5);
const DIM: Color32 = Color32::from_rgb(0x8e, 0x8d, 0x88);
const ACCENT: Color32 = Color32::from_rgb(0xe3, 0xa3, 0x3b);
/// Modulation (sources, amounts on knobs): a cool teal, apart from the amber accent.
const MODC: Color32 = Color32::from_rgb(0x5f, 0xc4, 0xb8);
const WAVE_BG: Color32 = Color32::from_rgb(0x0b, 0x0c, 0x0c);
const GRID: Color32 = Color32::from_rgb(0x26, 0x28, 0x2b);
const KNOB: f32 = 30.0;
const KW: f32 = 46.0;
const KH: f32 = 54.0;
const DESIGN_WIDTH: f32 = 1240.0;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tab {
    Osc,
    Fx,
    Matrix,
    Global,
    Arp,
    Play,
    Files,
    Studio,
    Chords,
}

pub struct SynthApp {
    shared: Arc<Shared>,
    _audio: Option<AudioOut>,
    audio_info: String,
    midi: Midi,
    patch: Patch,
    dirty: bool,
    presets: Vec<Patch>,
    preset_idx: usize,
    user_root: Option<PathBuf>,
    tab: Tab,
    env_tab: usize,
    lfo_tab: usize,
    /// OSC page: the source being edited (0..2 = OSC A..C, 3 = SUB, 4 = NOISE)
    osc_sel: usize,
    fx_sel: usize,
    lfo_drag: Option<usize>,
    table_names: Vec<String>,
    status: Status,
    fcache: [(u64, Vec<f32>); NUM_FILTERS],
    kb_octave: i32,
    play_octave: i32,
    comp_keys: HashMap<Key, u8>,
    touches: HashMap<u64, Pos2>,
    kb_now: HashMap<u8, f32>,
    ui_notes: HashSet<u8>,
    bend: f32,
    modwheel: f32,
    saving: bool,
    save_name: String,
    message: String,
    frame: u64,
    screenshot: Option<PathBuf>,
    shot_sent: bool,
    midi_seen: u64,
    midi_flash: u32,
    auto_fit: bool,
    ui_scale: f32,
    /// Folder of the person's own preset library (typed or picked in GLOBAL).
    import_folder: String,
    /// Imported presets not converted yet: list position -> preset file.
    import_paths: HashMap<usize, PathBuf>,
    /// Phone file copies seen so far, and their last message.
    #[allow(dead_code)]
    import_seen: u64,
    #[allow(dead_code)]
    import_note: String,
    /// The folder browser's current folder while it's open.
    browse: Option<PathBuf>,
    #[allow(dead_code)]
    storage_access: bool,
    /// The preset library settings page is open, and its last message.
    library_open: bool,
    library_note: String,
    /// Recorder, takes and exports.
    rec: files::RecUi,
    /// Preset packs, panel choices and the chord display.
    extras: extras::Extras,
    /// Multitrack projects (STUDIO page) and the piano roll.
    studio: studio::StudioUi,
    /// Chord progressions (CHORDS page).
    chords: chords::ChordsUi,
}

fn same_dir(a: &std::path::Path, b: &std::path::Path) -> bool {
    match (a.canonicalize(), b.canonicalize()) {
        (Ok(x), Ok(y)) => x == y,
        _ => a == b,
    }
}

impl SynthApp {
    pub fn new(cc: &eframe::CreationContext<'_>, screenshot: Option<PathBuf>) -> Self {
        setup_style(&cc.egui_ctx);
        let shot = screenshot.is_some();
        let root = presets::data_dir();
        if !shot {
            if let Some(r) = &root {
                presets::ensure_dirs(r);
            }
        }
        let bank = Arc::new(Bank::new(root.as_ref().map(|r| r.join("Wavetables"))));
        let shared = Shared::new(bank.clone());
        midi::set_sink(shared.clone());
        let mut list = presets::factory();
        if !shot {
            if let Some(r) = &root {
                list.extend(presets::load_user(r).into_iter().map(|(_, p)| p));
            }
        }
        let patch = list[0].clone();
        shared.set_patch(&patch);
        let (audio_out, audio_info) = if shot {
            (None, "Sound is off in picture mode".to_string())
        } else {
            match audio::start(shared.clone()) {
                Ok(a) => {
                    let info = format!("{} - {} Hz", a.device, a.sample_rate);
                    (Some(a), info)
                }
                Err(e) => (None, format!("No sound output: {e}")),
            }
        };
        let mut midi = Midi::new();
        if !shot {
            midi.rescan(shared.clone());
        }
        let table_names = bank.names();
        let extras = extras::Extras::load(root.as_deref());
        let mut app = SynthApp {
            shared,
            _audio: audio_out,
            audio_info,
            midi,
            patch,
            dirty: false,
            presets: list,
            preset_idx: 0,
            user_root: root,
            // WAVECRAFT_TAB=files opens the FILES page at start (for pictures of it)
            tab: match std::env::var("WAVECRAFT_TAB").as_deref() {
                Ok("files") => Tab::Files,
                Ok("fx") => Tab::Fx,
                Ok("matrix") => Tab::Matrix,
                Ok("global") => Tab::Global,
                Ok("arp") => Tab::Arp,
                Ok("play") => Tab::Play,
                Ok("studio") => Tab::Studio,
                Ok("chords") => Tab::Chords,
                _ => Tab::Osc,
            },
            env_tab: 0,
            lfo_tab: 0,
            osc_sel: 0,
            fx_sel: 0,
            lfo_drag: None,
            table_names,
            status: Status::default(),
            fcache: Default::default(),
            kb_octave: 4,
            play_octave: 4,
            comp_keys: HashMap::new(),
            touches: HashMap::new(),
            kb_now: HashMap::new(),
            ui_notes: HashSet::new(),
            bend: 0.0,
            modwheel: 0.0,
            saving: false,
            save_name: String::new(),
            message: String::new(),
            frame: 0,
            screenshot,
            shot_sent: false,
            midi_seen: 0,
            midi_flash: 0,
            auto_fit: true,
            ui_scale: 1.0,
            import_folder: String::new(),
            import_paths: HashMap::new(),
            import_seen: 0,
            import_note: String::new(),
            browse: None,
            storage_access: false,
            // WAVECRAFT_LIBRARY=1 opens the library page at start (for pictures of it)
            library_open: std::env::var("WAVECRAFT_LIBRARY").is_ok(),
            library_note: String::new(),
            rec: files::RecUi::default(),
            extras,
            studio: studio::StudioUi::default(),
            chords: chords::ChordsUi::default(),
        };
        if !shot {
            let saved = app.user_root.as_deref().map(presets::load_settings).and_then(|s| s.import_folder);
            let folder = saved.or_else(|| presets::default_import_folder(app.user_root.as_deref())).unwrap_or_default();
            app.import_folder = folder.clone();
            let _ = app.install_pending_packs();
            app.import_library(&folder);
            app.message.clear()
        }
        // WAVECRAFT_DEMO=1: a sound with every effect and a few routes (for pictures of the pages)
        if std::env::var("WAVECRAFT_DEMO").as_deref() == Ok("1") {
            app.patch.fx = default_rack();
            for (k, m) in app.patch.fx.iter_mut().enumerate() {
                m.on = k % 3 != 0;
            }
            app.patch.routes.push(ModRoute { src: ModSource::Lfo(0), dst: Dst::FilCutoff(0), amount: 0.35, bipolar: false });
            app.patch.routes.push(ModRoute { src: ModSource::Env(1), dst: Dst::OscWtPos(0), amount: -0.5, bipolar: true });
            app.patch.routes.push(ModRoute { src: ModSource::Macro(0), dst: Dst::Fx(1, 1), amount: 0.6, bipolar: false });
            app.fx_sel = 1;
        }
        app
    }

    /// List the presets of the person's own library (converted when picked). Replaces an
    /// earlier import. Returns how many were found.
    fn import_library(&mut self, folder: &str) -> usize {
        let folder = folder.trim().trim_matches('"').to_string();
        // drop the earlier import, keeping everything else in order
        let current = self.preset_idx;
        let mut kept = vec![];
        let mut new_idx = 0;
        for (i, p) in std::mem::take(&mut self.presets).into_iter().enumerate() {
            if p.category.starts_with(convert::IMPORTED) || p.category.starts_with(packs::PACKS) {
                continue;
            }
            if i == current {
                new_idx = kept.len();
            }
            kept.push(p);
        }
        self.presets = kept;
        self.preset_idx = new_idx;
        self.import_paths.clear();
        // the chosen folder, the app's own Import folder (files copied in on a phone), and
        // single files loaded with LOAD
        let mut entries = if folder.is_empty() { vec![] } else { convert::scan(std::path::Path::new(&folder)) };
        if let Some(r) = &self.user_root {
            let own = r.join("Import");
            if !folder.is_empty() && !same_dir(&own, std::path::Path::new(&folder)) {
                entries.extend(convert::scan(&own));
            } else if folder.is_empty() {
                entries.extend(convert::scan(&own));
            }
            for f in presets::load_settings(r).loaded_files {
                let path = PathBuf::from(&f);
                if path.is_file() && !entries.iter().any(|e| e.path == path) {
                    let name = path.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
                    entries.push(convert::Entry { path, name, category: format!("{}/Loaded", convert::IMPORTED) });
                }
            }
        }
        // installed preset packs
        let mut pack_patches = vec![];
        if let Some(r) = &self.user_root {
            let (pe, pp) = packs::scan(r);
            entries.extend(pe);
            pack_patches = pp;
        }
        let n_pack_ready = pack_patches.len();
        self.presets.extend(pack_patches);
        let mut seen = HashSet::new();
        for e in &entries {
            if !seen.insert(e.path.clone()) {
                continue;
            }
            let mut p = Patch::default();
            p.name = e.name.clone();
            p.category = e.category.clone();
            self.import_paths.insert(self.presets.len(), e.path.clone());
            self.presets.push(p);
        }
        let n = seen.len() + n_pack_ready;
        self.message = if n == 0 {
            "No preset files found yet. Press LOAD to add preset files.".to_string()
        } else {
            format!("{n} presets found. Open them from the preset menu under \"{}\".", convert::IMPORTED)
        };
        n
    }

    /// Position of a not-yet-converted imported preset by its file.
    fn index_of_file(&self, path: &std::path::Path) -> Option<usize> {
        self.import_paths.iter().find(|(_, p)| p.as_path() == path).map(|(i, _)| *i)
    }

    /// Add preset files the person picked (desktop): remember them and open the first.
    #[cfg(not(target_os = "android"))]
    fn load_files(&mut self, files: Vec<PathBuf>) {
        let files: Vec<PathBuf> = files.into_iter().filter(|f| f.extension().map(|x| x.eq_ignore_ascii_case("SerumPreset")).unwrap_or(false)).collect();
        if files.is_empty() {
            self.message = "Those aren't preset files (they end in .SerumPreset).".into();
            return;
        }
        if let Some(r) = &self.user_root {
            let mut s = presets::load_settings(r);
            for f in &files {
                let t = f.display().to_string();
                if !s.loaded_files.contains(&t) {
                    s.loaded_files.push(t);
                }
            }
            presets::save_settings(r, &s);
        }
        let folder = self.import_folder.clone();
        self.import_library(&folder);
        if self.user_root.is_none() {
            // nowhere to remember them: add them for this run only
            for f in &files {
                let mut p = Patch::default();
                p.name = f.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
                p.category = format!("{}/Loaded", convert::IMPORTED);
                self.import_paths.insert(self.presets.len(), f.clone());
                self.presets.push(p);
            }
        }
        let n = files.len();
        match self.index_of_file(&files[0]).or_else(|| self.presets.iter().position(|p| p.name == files[0].file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default())) {
            Some(i) => {
                self.load_preset(i);
                if n > 1 {
                    self.message = format!("Added {n} presets (menu: {} > Loaded). {}", convert::IMPORTED, self.message);
                }
            }
            None => self.message = format!("Added {n} presets."),
        }
    }

    /// On a phone: when a copy of picked files finishes, list them and open the first.
    #[cfg(target_os = "android")]
    fn poll_import(&mut self) {
        if self.frame % 20 != 0 {
            return;
        }
        let Some((n, first, note)) = crate::android::import_state() else { return };
        if n != self.import_seen {
            self.import_seen = n;
            let pack_note = self.install_pending_packs();
            let folder = self.import_folder.clone();
            self.import_library(&folder);
            if let Some(i) = self.index_of_file(std::path::Path::new(&first)) {
                self.load_preset(i);
                self.message = format!("{note} {}", self.message);
            } else {
                self.message = note.clone();
            }
            if !pack_note.is_empty() {
                self.message = pack_note;
            }
            self.import_note = note;
            self.library_note = self.message.clone();
        } else if note != self.import_note {
            self.message = note.clone();
            self.library_note = note.clone();
            self.import_note = note;
        }
    }

    /// The LOAD button: opens the file picker straight away (a plain button, which works
    /// with touch on phones; pop-up menus there may not open).
    fn load_menu(&mut self, ui: &mut Ui) {
        if ui.add(btn("LOAD", Kind::Plain, 40.0, 26.0)).on_hover_text("Add presets from the original synth's preset files (.SerumPreset)").clicked() {
            self.pick_files();
        }
        if ui.add(btn("LIBRARY", Kind::Plain, 54.0, 26.0)).on_hover_text("Choose where your preset library folder is").clicked() {
            self.library_open = true;
        }
    }

    /// Choose a library folder and remember it: reads its presets and wavetables.
    fn use_library(&mut self, folder: PathBuf) {
        self.import_folder = folder.display().to_string();
        let f = self.import_folder.clone();
        let n = self.import_library(&f);
        if let Some(r) = &self.user_root {
            let mut s = presets::load_settings(r);
            s.import_folder = Some(f);
            presets::save_settings(r, &s);
        }
        self.library_note = if n == 0 {
            format!("No preset files found in {}.", folder.display())
        } else {
            format!("{n} presets found. Open them from the preset menu under \"{}\".", convert::IMPORTED)
        };
    }

    /// The library settings page: where the preset library is, and ways to add presets.
    fn library_window(&mut self, ctx: &egui::Context) {
        if !self.library_open || self.browse.is_some() {
            return;
        }
        let ok = self.storage_ok();
        let mut open = true;
        let n = self.presets.iter().filter(|p| p.category.starts_with(convert::IMPORTED)).count();
        let big = |t: &str| egui::Button::new(RichText::new(t).size(14.0)).min_size(vec2(230.0, 38.0));
        egui::Window::new("Preset library")
            .open(&mut open)
            .collapsible(false)
            .resizable(true)
            .default_size(vec2(600.0, 440.0))
            .anchor(Align2::CENTER_CENTER, vec2(0.0, 0.0))
            .show(ctx, |ui| {
                ScrollArea::vertical().show(ui, |ui| {
                    ui.label(RichText::new("Your preset library from the original synth (its folder with Presets and Tables inside). Presets are converted when you pick one: a close match, not exact.").size(12.0).color(DIM));
                    ui.add_space(8.0);
                    ui.label(RichText::new("Library folder").strong());
                    let shown = if self.import_folder.trim().is_empty() { "(none chosen)".to_string() } else { self.import_folder.clone() };
                    ui.label(RichText::new(shown).size(13.0).color(MODC));
                    ui.label(RichText::new(format!("{n} presets in the preset menu under \"{}\"", convert::IMPORTED)).size(12.0).color(DIM));
                    if !self.library_note.is_empty() {
                        ui.label(RichText::new(&self.library_note).size(12.0).color(ACCENT));
                    }
                    ui.add_space(10.0);
                    if cfg!(target_os = "android") && !ok {
                        ui.label("Step 1: let Klarum 2 read your folders.");
                        if ui.add(big("Allow access to files")).clicked() {
                            #[cfg(target_os = "android")]
                            if let Err(e) = crate::android::call_checked("askStorageAccess") {
                                self.library_note = format!("Could not ask for access: {e}");
                            }
                        }
                        ui.label(RichText::new("Switch on \"Allow access to manage all files\" for Klarum 2, then come back here.").size(12.0).color(DIM));
                        ui.add_space(8.0);
                    }
                    ui.horizontal_wrapped(|ui| {
                        if ui.add(big("Choose library folder...")).clicked() {
                            self.pick_folder();
                        }
                        if ui.add(big("Rescan folder")).clicked() {
                            let f = PathBuf::from(self.import_folder.trim());
                            self.use_library(f);
                        }
                    });
                    ui.horizontal_wrapped(|ui| {
                        if ui.add(big("Add single preset files...")).clicked() {
                            self.pick_files();
                        }
                        #[cfg(target_os = "android")]
                        if ui.add(big("Copy a folder in (phone picker)")).on_hover_text("Uses the phone's own folder picker and copies the presets into the app").clicked() {
                            match crate::android::call_checked("pickPresetFolder") {
                                Ok(_) => self.library_note = "Opening the phone's folder picker...".into(),
                                Err(e) => self.library_note = format!("Could not open the folder picker: {e}"),
                            }
                        }
                    });
                    ui.add_space(8.0);
                    ui.label(RichText::new("Or type the folder's path:").size(12.0).color(DIM));
                    ui.horizontal(|ui| {
                        let r = ui.add(egui::TextEdit::singleline(&mut self.import_folder).desired_width(380.0).hint_text("/storage/emulated/0/Download/My Presets"));
                        let enter = r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                        if ui.add(egui::Button::new("Use").min_size(vec2(70.0, 30.0))).clicked() || enter {
                            let f = PathBuf::from(self.import_folder.trim().trim_matches('"'));
                            self.use_library(f);
                        }
                    });
                    self.packs_section(ui);
                });
            });
        if !open {
            self.library_open = false;
        }
    }

    fn pick_files(&mut self) {
        #[cfg(not(target_os = "android"))]
        if let Some(files) = rfd::FileDialog::new().add_filter("Preset files", &["SerumPreset"]).pick_files() {
            self.load_files(files);
        }
        #[cfg(target_os = "android")]
        match crate::android::call_checked("pickPresetFiles") {
            Ok(_) => self.message = "Opening the file picker...".into(),
            Err(e) => self.message = format!("Could not open the file picker: {e}"),
        }
    }

    /// Pick a whole preset library folder (with its wavetables).
    fn pick_folder(&mut self) {
        #[cfg(not(target_os = "android"))]
        if let Some(d) = rfd::FileDialog::new().pick_folder() {
            self.use_library(d);
        }
        #[cfg(target_os = "android")]
        {
            // the app's own folder browser: the system picker refuses some folders (Download,
            // the main storage) on newer phones
            let start = std::path::Path::new(self.import_folder.trim()).to_path_buf();
            let start = if start.is_dir() && !start.starts_with(self.user_root.clone().unwrap_or_default()) {
                start.parent().map(|p| p.to_path_buf()).unwrap_or(start)
            } else {
                crate::android::call_checked("storageRoot").map(PathBuf::from).unwrap_or_else(|_| PathBuf::from("/storage/emulated/0"))
            };
            self.browse = Some(start);
        }
    }

    /// Whether the app may read files in any folder (asked once on a phone).
    fn storage_ok(&mut self) -> bool {
        #[cfg(target_os = "android")]
        {
            if self.frame % 30 == 0 || self.frame < 2 {
                self.storage_access = crate::android::call_checked("storageAccess").map(|s| s == "yes").unwrap_or(false);
            }
            self.storage_access
        }
        #[cfg(not(target_os = "android"))]
        {
            true
        }
    }

    /// A simple folder browser: tap folders to open them, then "Use this folder".
    fn folder_browser(&mut self, ctx: &egui::Context) {
        let Some(cur) = self.browse.clone() else { return };
        let ok = self.storage_ok();
        let mut open = true;
        let mut go: Option<PathBuf> = None;
        let mut choose = false;
        let mut close = false;
        egui::Window::new("Choose your preset folder")
            .open(&mut open)
            .collapsible(false)
            .resizable(true)
            .default_size(vec2(560.0, 460.0))
            .anchor(Align2::CENTER_CENTER, vec2(0.0, 0.0))
            .show(ctx, |ui| {
                let big = vec2(120.0, 34.0);
                if !ok {
                    ui.label("Klarum 2 needs permission to read files in your folders.");
                    ui.label(RichText::new("Press the button, switch on \"Allow access to manage all files\" for Klarum 2, then come back.").size(12.0).color(DIM));
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        if ui.add(egui::Button::new("Allow access to files").min_size(vec2(200.0, 34.0))).clicked() {
                            #[cfg(target_os = "android")]
                            if let Err(e) = crate::android::call_checked("askStorageAccess") {
                                self.message = format!("Could not ask for access: {e}");
                            }
                        }
                        if ui.add(egui::Button::new("Use the system picker").min_size(vec2(180.0, 34.0))).clicked() {
                            close = true;
                            #[cfg(target_os = "android")]
                            match crate::android::call_checked("pickPresetFolder") {
                                Ok(_) => self.message = "Opening the folder picker...".into(),
                                Err(e) => self.message = format!("Could not open the folder picker: {e}"),
                            }
                        }
                    });
                    return;
                }
                ui.label(RichText::new(cur.display().to_string()).size(12.0).color(MODC));
                let mut dirs: Vec<PathBuf> = vec![];
                let mut here = 0usize;
                if let Ok(rd) = std::fs::read_dir(&cur) {
                    for e in rd.filter_map(|e| e.ok()) {
                        let p = e.path();
                        let hidden = p.file_name().map(|n| n.to_string_lossy().starts_with('.')).unwrap_or(true);
                        if p.is_dir() && !hidden {
                            dirs.push(p);
                        } else if p.extension().map(|x| x.eq_ignore_ascii_case("SerumPreset")).unwrap_or(false) {
                            here += 1;
                        }
                    }
                }
                dirs.sort_by_key(|p| p.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default());
                let has_lib = cur.join("Presets").is_dir() || cur.join("Tables").is_dir();
                let hint = if has_lib {
                    "This looks like a preset library.".to_string()
                } else if here > 0 {
                    format!("{here} preset file(s) in this folder.")
                } else {
                    "Open the folder that holds your presets, then press Use this folder.".to_string()
                };
                ui.label(RichText::new(hint).size(12.0).color(DIM));
                ui.horizontal(|ui| {
                    if ui.add_enabled(cur.parent().is_some(), egui::Button::new("Up").min_size(big)).clicked() {
                        go = cur.parent().map(|p| p.to_path_buf());
                    }
                    if ui.add(egui::Button::new(RichText::new("Use this folder").strong().color(BG)).fill(ACCENT).min_size(vec2(160.0, 34.0))).clicked() {
                        choose = true;
                    }
                    if ui.add(egui::Button::new("Cancel").min_size(big)).clicked() {
                        close = true;
                    }
                });
                ui.separator();
                ScrollArea::vertical().max_height(ui.available_height().max(120.0)).show(ui, |ui| {
                    if dirs.is_empty() {
                        ui.label(RichText::new("(no folders here)").color(DIM));
                    }
                    for d in dirs {
                        let name = d.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                        let b = egui::Button::new(RichText::new(format!("[ ]  {name}")).size(14.0)).min_size(vec2(ui.available_width(), 32.0));
                        if ui.add(b).clicked() {
                            go = Some(d);
                        }
                    }
                });
            });
        if let Some(g) = go {
            self.browse = Some(g);
        }
        if choose {
            self.browse = None;
            self.library_open = true;
            self.use_library(cur.clone());
        }
        if close || !open {
            self.browse = None;
        }
    }

    fn load_preset(&mut self, i: usize) {
        if let Some(path) = self.import_paths.get(&i).cloned() {
            let table_dir = self.user_root.as_ref().map(|r| r.join("Imported Tables"));
            match convert::convert(&path, table_dir.as_deref()) {
                Ok((mut p, notes)) => {
                    p.category = self.presets[i].category.clone();
                    self.presets[i] = p;
                    self.import_paths.remove(&i);
                    self.message = if notes.is_empty() {
                        "Imported preset (the sound is a close match, not exact).".into()
                    } else {
                        format!("Imported preset, close match. {}", notes.join(" "))
                    };
                }
                Err(e) => {
                    self.preset_idx = i;
                    self.message = format!("Could not read \"{}\": {e}", path.display());
                    return;
                }
            }
        } else {
            self.message.clear();
        }
        if let Some(p) = self.presets.get(i) {
            self.preset_idx = i;
            let bpm = self.patch.global.bpm;
            self.patch = p.clone();
            self.patch.global.bpm = bpm;
            self.dirty = true;
            for o in &self.patch.osc {
                if !o.table.starts_with("File:") && !self.table_names.contains(&o.table) {
                    self.message = format!("Wavetable \"{}\" not found; using a built-in one.", o.table);
                }
            }
        }
    }

    // ------------------------------------------------------------ input

    fn handle_input(&mut self, ctx: &egui::Context) {
        let events = ctx.input(|i| i.events.clone());
        let typing = ctx.wants_keyboard_input();
        for e in events {
            match e {
                Event::Key { key, pressed, repeat, modifiers, .. } => {
                    // with Ctrl/Cmd held keys are shortcuts (undo, select all...), not notes
                    if typing || repeat || (pressed && (modifiers.command || modifiers.ctrl)) {
                        continue;
                    }
                    if pressed {
                        match key {
                            Key::Z => self.kb_octave = (self.kb_octave - 1).max(0),
                            Key::X => self.kb_octave = (self.kb_octave + 1).min(8),
                            _ => {
                                if let Some(s) = key_semi(key) {
                                    let n = ((self.kb_octave + 1) * 12 + s).clamp(0, 127) as u8;
                                    if let Some(old) = self.comp_keys.insert(key, n) {
                                        self.shared.push(Ev::NoteOff(old));
                                    }
                                    self.shared.push(Ev::NoteOn(n, 0.8));
                                }
                            }
                        }
                    } else if let Some(n) = self.comp_keys.remove(&key) {
                        self.shared.push(Ev::NoteOff(n));
                    }
                }
                Event::Touch { id, phase, pos, .. } => match phase {
                    TouchPhase::Start | TouchPhase::Move => {
                        self.touches.insert(id.0, pos);
                    }
                    TouchPhase::End | TouchPhase::Cancel => {
                        self.touches.remove(&id.0);
                    }
                },
                Event::Screenshot { image, .. } => {
                    if let Some(path) = &self.screenshot {
                        if let Err(e) = save_png(path, &image) {
                            eprintln!("could not save picture: {e}");
                        }
                    }
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
                _ => {}
            }
        }
    }

    /// Send note changes from the on-screen keyboards.
    fn flush_keyboard(&mut self) {
        let now: HashSet<u8> = self.kb_now.keys().copied().collect();
        for n in now.difference(&self.ui_notes) {
            let v = self.kb_now.get(n).copied().unwrap_or(0.8);
            self.shared.push(Ev::NoteOn(*n, v));
        }
        for n in self.ui_notes.difference(&now) {
            self.shared.push(Ev::NoteOff(*n));
        }
        self.ui_notes = now;
        self.kb_now.clear();
    }

    // ------------------------------------------------------------ top bar

    /// The preset menu (categories, your library, packs); returns the picked preset.
    pub(super) fn preset_menu(&self, ui: &mut Ui, cur: usize) -> Option<usize> {
        let mut pick = None;
                        ui.set_min_width(200.0);
                        for cat in presets::CATEGORIES {
                            let items: Vec<(usize, String)> = self
                                .presets
                                .iter()
                                .enumerate()
                                .filter(|(_, p)| {
                                    p.category == cat
                                        || (cat == "User"
                                            && !presets::CATEGORIES.contains(&p.category.as_str())
                                            && !p.category.starts_with(convert::IMPORTED)
                                            && !p.category.starts_with(packs::PACKS))
                                })
                                .map(|(i, p)| (i, p.name.clone()))
                                .collect();
                            if items.is_empty() {
                                continue;
                            }
                            ui.menu_button(format!("{cat}  ({})", items.len()), |ui| {
                                ScrollArea::vertical().max_height(520.0).show(ui, |ui| {
                                    for (i, name) in items {
                                        if ui.selectable_label(i == cur, name).clicked() {
                                            pick = Some(i);
                                            ui.close_menu();
                                        }
                                    }
                                });
                            });
                        }
                        // the person's own library and installed packs, grouped by their folders
                        for prefix in [convert::IMPORTED, packs::PACKS] {
                        let mut groups: Vec<(String, Vec<(usize, String)>)> = vec![];
                        for (i, p) in self.presets.iter().enumerate() {
                            if let Some(rest) = p.category.strip_prefix(prefix) {
                                let g = rest.trim_start_matches('/');
                                let g = if g.is_empty() { "Other" } else { g };
                                match groups.iter_mut().find(|(n, _)| n == g) {
                                    Some((_, v)) => v.push((i, p.name.clone())),
                                    None => groups.push((g.to_string(), vec![(i, p.name.clone())])),
                                }
                            }
                        }
                        if !groups.is_empty() {
                            ui.separator();
                            let total: usize = groups.iter().map(|(_, v)| v.len()).sum();
                            ui.menu_button(format!("{}  ({total})", prefix), |ui| {
                                ui.set_min_width(180.0);
                                ScrollArea::vertical().id_salt(("impgroups", prefix)).max_height(520.0).show(ui, |ui| {
                                    for (g, items) in groups {
                                        ui.menu_button(format!("{g}  ({})", items.len()), |ui| {
                                            ui.set_min_width(200.0);
                                            ScrollArea::vertical().max_height(520.0).show(ui, |ui| {
                                                for (i, name) in items {
                                                    if ui.selectable_label(i == cur, name).clicked() {
                                                        pick = Some(i);
                                                        ui.close_menu();
                                                    }
                                                }
                                            });
                                        });
                                    }
                                });
                            });
                        }
                        }
        pick
    }

    fn top_bar(&mut self, ui: &mut Ui) {
        let full = ui.max_rect();
        ui.spacing_mut().item_spacing.x = 3.0;
        ui.horizontal_centered(|ui| {
            ui.label(RichText::new("KLARUM 2").size(15.0).strong().color(TEXT));
            ui.add_space(8.0);
            let h = 26.0;
            if ui.add(btn("<", Kind::Plain, 22.0, h)).on_hover_text("Previous preset").clicked() {
                let n = self.presets.len();
                self.load_preset((self.preset_idx + n - 1) % n);
            }
            // preset box: caption, name, category
            let (rect, resp) = ui.allocate_exact_size(vec2(170.0, h), Sense::click());
            {
                let p = ui.painter();
                p.rect_filled(rect, 2.0, FIELD);
                p.rect_stroke(rect, 2.0, stk(1.0, if resp.hovered() { EDGE } else { Color32::from_rgb(0x2a, 0x2c, 0x30) }), StrokeKind::Inside);
                p.text(rect.left_top() + vec2(7.0, 2.0), Align2::LEFT_TOP, "PRESET", FontId::proportional(7.5), DIM);
                let name = p.layout_no_wrap(self.patch.name.clone(), FontId::proportional(12.0), TEXT);
                let clip = Rect::from_min_max(rect.min, pos2(rect.right() - 44.0, rect.bottom()));
                ui.painter_at(clip).galley(pos2(rect.left() + 7.0, rect.bottom() - 2.0 - name.size().y), name, TEXT);
                let p = ui.painter();
                p.text(pos2(rect.right() - 6.0, rect.bottom() - 4.0), Align2::RIGHT_BOTTOM, &self.patch.category, FontId::proportional(8.5), DIM);
            }
            let popup = ui.make_persistent_id("preset_popup");
            if resp.clicked() {
                ui.memory_mut(|m| m.toggle_popup(popup));
            }
            let mut pick = None;
            egui::popup::popup_below_widget(ui, popup, &resp, egui::PopupCloseBehavior::CloseOnClickOutside, |ui| {
                ui.set_min_width(220.0);
                pick = self.preset_menu(ui, self.preset_idx);
            });
            if let Some(i) = pick {
                ui.memory_mut(|m| m.close_popup());
                self.load_preset(i);
            }
            if ui.add(btn(">", Kind::Plain, 22.0, h)).on_hover_text("Next preset").clicked() {
                let n = self.presets.len();
                self.load_preset((self.preset_idx + 1) % n);
            }
            ui.add_space(4.0);
            if self.saving {
                ui.add(egui::TextEdit::singleline(&mut self.save_name).desired_width(120.0).hint_text("preset name"));
                if button(ui, "OK", Kind::Primary, 34.0, h) {
                    self.save_preset();
                }
                if button(ui, "Cancel", Kind::Plain, 0.0, h) {
                    self.saving = false;
                }
            } else {
                self.load_menu(ui);
                if ui.add(btn("SAVE", Kind::Plain, 40.0, h)).on_hover_text("Save this sound as your own preset").clicked() {
                    self.saving = true;
                    self.save_name = self.patch.name.clone();
                }
                if ui.add(btn("INIT", Kind::Plain, 36.0, h)).on_hover_text("Start from the basic sound").clicked() {
                    let bpm = self.patch.global.bpm;
                    self.patch = presets::init();
                    self.patch.global.bpm = bpm;
                    self.dirty = true;
                }
            }
            ui.add_space(6.0);
            // right side is laid out first so the tabs can share what is left
            let right_w = 262.0;
            let tabs = [(Tab::Osc, "OSC"), (Tab::Fx, "FX"), (Tab::Matrix, "MATRIX"), (Tab::Global, "GLOBAL"), (Tab::Arp, "ARP"), (Tab::Play, "PLAY"), (Tab::Files, "FILES"), (Tab::Chords, "CHORDS"), (Tab::Studio, "STUDIO")];
            let tw = ((ui.available_width() - right_w) / tabs.len() as f32).clamp(34.0, 90.0);
            ui.spacing_mut().item_spacing.x = 0.0;
            for (t, n) in tabs {
                let sel = self.tab == t;
                let (r, resp) = ui.allocate_exact_size(vec2(tw, full.height()), Sense::click());
                let p = ui.painter();
                if sel {
                    p.rect_filled(r, 0.0, Color32::from_rgb(0x1b, 0x1c, 0x1f));
                    p.rect_filled(Rect::from_min_max(pos2(r.left(), r.bottom() - 2.5), r.max), 0.0, ACCENT);
                } else if resp.hovered() {
                    p.rect_filled(r, 0.0, Color32::from_rgb(0x15, 0x16, 0x18));
                }
                p.line_segment([pos2(r.left(), r.top() + 8.0), pos2(r.left(), r.bottom() - 8.0)], stk(1.0, Color32::from_rgb(0x1e, 0x1f, 0x22)));
                p.text(r.center(), Align2::CENTER_CENTER, n, FontId::proportional(10.5), if sel { Color32::from_rgb(0xf2, 0xef, 0xe7) } else { Color32::from_rgb(0x7f, 0x7e, 0x79) });
                if resp.clicked() {
                    self.tab = t;
                }
            }
            ui.spacing_mut().item_spacing.x = 8.0;
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let act = self.shared.midi_activity.load(Ordering::Relaxed);
                if act != self.midi_seen {
                    self.midi_seen = act;
                    self.midi_flash = 12;
                }
                let lit = self.midi_flash > 0;
                self.midi_flash = self.midi_flash.saturating_sub(1);
                let cpu = self.shared.cpu.load(Ordering::Relaxed) as f32 / 10.0;
                stat(ui, "MIDI", if lit { "IN" } else { "--" }, Some(lit));
                stat(ui, "VOICES", &format!("{}", self.status.voices), None);
                stat(ui, "CPU", &format!("{cpu:.0} %"), None);
                if master_bar(ui, &mut self.patch.global.master) {
                    self.dirty = true;
                }
            });
        });
    }

    fn save_preset(&mut self) {
        self.saving = false;
        let Some(root) = self.user_root.clone() else {
            self.message = "No folder to save presets in.".into();
            return;
        };
        let mut p = self.patch.clone();
        p.name = if self.save_name.trim().is_empty() { "Untitled".into() } else { self.save_name.trim().to_string() };
        p.category = "User".into();
        p.author = "Me".into();
        match presets::save_user(&root, &p) {
            Ok(path) => {
                self.message = format!("Saved to {}", path.display());
                self.patch = p.clone();
                self.presets.push(p);
                self.preset_idx = self.presets.len() - 1;
                self.dirty = true;
            }
            Err(e) => self.message = format!("Could not save: {e}"),
        }
    }

    // ------------------------------------------------------------ OSC tab

    // ------------------------------------------------------------ keyboard

    fn keyboard(&mut self, ui: &mut Ui, size: Vec2, low: u8, octaves: usize) {
        let (rect, resp) = ui.allocate_exact_size(size, Sense::click_and_drag());
        let top = low as usize + octaves * 12;
        let whites: Vec<u8> = (low as usize..=top.min(127)).map(|n| n as u8).filter(|n| !is_black(*n)).collect();
        let ww = rect.width() / whites.len().max(1) as f32;
        let bw = ww * 0.62;
        let bh = rect.height() * 0.6;
        let mut white_rects = vec![];
        let mut black_rects = vec![];
        for (k, n) in whites.iter().enumerate() {
            let r = Rect::from_min_size(pos2(rect.left() + k as f32 * ww, rect.top()), vec2(ww, rect.height()));
            white_rects.push((*n, r));
            if *n < 127 && is_black(n + 1) && ((n + 1) as usize) < top {
                let br = Rect::from_min_size(pos2(r.right() - bw * 0.5, rect.top()), vec2(bw, bh));
                black_rects.push((n + 1, br));
            }
        }
        let mut presses: Vec<Pos2> = self.touches.values().copied().filter(|p| rect.contains(*p)).collect();
        if self.touches.is_empty() && resp.is_pointer_button_down_on() {
            if let Some(p) = ui.input(|i| i.pointer.interact_pos()) {
                if rect.contains(p) {
                    presses.push(p);
                }
            }
        }
        for p in presses {
            let hit = black_rects.iter().find(|(_, r)| r.contains(p)).or_else(|| white_rects.iter().find(|(_, r)| r.contains(p)));
            if let Some((n, r)) = hit {
                let v = 0.35 + 0.65 * ((p.y - r.top()) / r.height()).clamp(0.0, 1.0);
                self.kb_now.entry(*n).or_insert(v);
            }
        }
        let held = *self.shared.keys.lock().unwrap_or_else(|e| e.into_inner());
        let pt = ui.painter_at(rect);
        for (n, r) in &white_rects {
            let on = held[*n as usize] || self.kb_now.contains_key(n);
            pt.rect_filled(r.shrink2(vec2(0.5, 0.0)), egui::CornerRadius { nw: 0, ne: 0, sw: 2, se: 2 }, if on { ACCENT } else { LIGHT });
            if n % 12 == 0 {
                pt.text(pos2(r.center().x, r.bottom() - 8.0), Align2::CENTER_CENTER, format!("C{}", *n as i32 / 12 - 1), FontId::proportional(9.0), Color32::from_rgb(0x5a, 0x58, 0x52));
            }
        }
        for (n, r) in &black_rects {
            let on = held[*n as usize] || self.kb_now.contains_key(n);
            pt.rect_filled(*r, egui::CornerRadius { nw: 0, ne: 0, sw: 1, se: 1 }, if on { ACCENT } else { Color32::from_rgb(0x1d, 0x1e, 0x21) });
        }
    }

    // ------------------------------------------------------------ FX tab

    fn fx_tab(&mut self, ui: &mut Ui) {
        let st = self.status.clone();
        let mut ch = false;
        let h = (ui.available_height() - 4.0).max(440.0);
        ui.horizontal_top(|ui| {
            panel(ui, vec2(270.0, h), |ui| {
                ui.horizontal(|ui| {
                    title(ui, "EFFECTS RACK");
                    ui.label(RichText::new("top to bottom").size(8.5).color(Color32::from_rgb(0x5d, 0x5d, 0x5a)));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.label(RichText::new(format!("{}/{MAX_FX_SLOTS}", self.patch.fx.len())).monospace().size(9.0).color(DIM));
                    });
                });
                ui.add_space(2.0);
                let mut action: Option<(usize, i32)> = None;
                let rh = 30.0;
                let n = self.patch.fx.len();
                for s in 0..n {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 3.0;
                        ui.add_sized(vec2(12.0, rh), egui::Label::new(RichText::new(format!("{}", s + 1)).monospace().size(8.5).color(Color32::from_rgb(0x5d, 0x5d, 0x5a))));
                        let m = &mut self.patch.fx[s];
                        ch |= power(ui, &mut m.on, rh);
                        let sel = self.fx_sel == s;
                        let mut t = RichText::new(m.kind.name()).size(11.0).strong().color(if sel { Color32::from_rgb(0xf3, 0xe2, 0xc2) } else if m.on { TEXT } else { DIM });
                        if !m.on {
                            t = t.strikethrough();
                        }
                        let b = egui::Button::new(t)
                            .fill(if sel { ACCENT_BG } else { Color32::from_rgb(0x20, 0x21, 0x25) })
                            .stroke(stk(if sel { 1.5 } else { 1.0 }, if sel { ACCENT } else { Color32::from_rgb(0x2d, 0x2f, 0x33) }))
                            .corner_radius(1.0)
                            .min_size(vec2(118.0, rh));
                        if ui.add(b).clicked() {
                            self.fx_sel = s;
                        }
                        if ui.add_enabled(s > 0, btn("^", Kind::Plain, 26.0, rh)).on_hover_text("Move up").clicked() {
                            action = Some((s, -1));
                        }
                        if ui.add_enabled(s + 1 < n, btn("v", Kind::Plain, 26.0, rh)).on_hover_text("Move down").clicked() {
                            action = Some((s, 1));
                        }
                        if ui.add(btn("x", Kind::Plain, 26.0, rh)).on_hover_text("Remove").clicked() {
                            action = Some((s, 0));
                        }
                    });
                }
                if let Some((s, a)) = action {
                    fx_rack_action(&mut self.patch, s, a);
                    ch = true;
                }
                ui.add_space(6.0);
                if self.patch.fx.len() < MAX_FX_SLOTS {
                    let b = btn("+ Add effect", Kind::Plain, ui.available_width(), 34.0);
                    egui::menu::menu_custom_button(ui, b, |ui| {
                        for k in FX_KINDS {
                            if ui.button(k.name()).clicked() {
                                self.patch.fx.push(FxModule::new(k));
                                self.fx_sel = self.patch.fx.len() - 1;
                                ch = true;
                                ui.close_menu();
                            }
                        }
                    });
                }
                if ui.add(btn("Load the full rack (every effect, off)", Kind::Ghost, ui.available_width(), 28.0)).clicked() {
                    self.patch.fx = default_rack();
                    self.patch.routes.retain(|r| !matches!(r.dst, Dst::Fx(..)));
                    ch = true;
                }
                ui.add_space(6.0);
                ui.label(RichText::new("Drag an LFO, envelope or macro chip onto any effect knob to move it.").size(9.0).color(Color32::from_rgb(0x5d, 0x5d, 0x5a)));
            });
            ui.vertical(|ui| {
                ScrollArea::vertical().id_salt("fxscroll").max_height(h).auto_shrink([false, false]).show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 4.0;
                    if self.patch.fx.is_empty() {
                        ui.label(RichText::new("No effects yet. Use \"+ Add effect\".").color(DIM));
                    }
                    let w = ui.available_width() - 4.0;
                    for s in 0..self.patch.fx.len() {
                        let sel = s == self.fx_sel;
                        let r = Frame::new()
                            .fill(Color32::from_rgb(0x1b, 0x1c, 0x1f))
                            .stroke(stk(if sel { 1.5 } else { 1.0 }, if sel { ACCENT } else { Color32::from_rgb(0x2b, 0x2d, 0x31) }))
                            .inner_margin(Margin::same(8))
                            .show(ui, |ui| {
                                ui.set_width(w - 16.0);
                                ch |= fx_module_ui(ui, &mut self.patch, &st, s);
                            });
                        if r.response.interact(Sense::click()).clicked() {
                            self.fx_sel = s;
                        }
                    }
                });
            });
        });
        if ch {
            self.dirty = true;
        }
    }

    // ------------------------------------------------------------ MATRIX tab

    fn matrix_tab(&mut self, ui: &mut Ui) {
        let mut ch = false;
        let groups = dst_groups(&self.patch);
        let names: Vec<String> = self.patch.routes.iter().map(|r| self.patch.info(r.dst).name).collect();
        let group_of = |d: Dst| groups.iter().find(|(_, l)| l.iter().any(|(x, _)| *x == d)).map(|(g, _)| g.clone()).unwrap_or_default();
        let st = self.status.clone();
        let w = ui.available_width().min(1228.0);
        // sources, grouped, each with its live value under it
        panel(ui, vec2(w, 100.0), |ui| {
            ui.horizontal(|ui| {
                title(ui, "SOURCES");
                ui.label(RichText::new("drag a chip onto any knob").size(8.5).color(Color32::from_rgb(0x5d, 0x5d, 0x5a)));
            });
            ui.horizontal_top(|ui| {
                let all = ModSource::all();
                let groups: [(&str, Vec<ModSource>); 4] = [
                    ("ENVELOPES", all.iter().copied().filter(|s| matches!(s, ModSource::Env(_))).collect()),
                    ("LFOS", all.iter().copied().filter(|s| matches!(s, ModSource::Lfo(_))).collect()),
                    ("MACROS", all.iter().copied().filter(|s| matches!(s, ModSource::Macro(_))).collect()),
                    ("PERFORMANCE", all.iter().copied().filter(|s| !matches!(s, ModSource::Env(_) | ModSource::Lfo(_) | ModSource::Macro(_))).collect()),
                ];
                for (gi, (g, list)) in groups.iter().enumerate() {
                    if gi > 0 {
                        let (r, _) = ui.allocate_exact_size(vec2(1.0, 58.0), Sense::hover());
                        ui.painter().line_segment([r.center_top(), r.center_bottom()], stk(1.0, Color32::from_rgb(0x2d, 0x2f, 0x33)));
                    }
                    ui.vertical(|ui| {
                        ui.label(RichText::new(*g).size(8.0).strong().color(DIM));
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 3.0;
                            for s in list {
                                ui.vertical(|ui| {
                                    ui.spacing_mut().item_spacing.y = 2.0;
                                    let x0 = ui.cursor().left();
                                    chip(ui, *s, &short_src(*s));
                                    let cw = (ui.min_rect().right() - x0).max(24.0);
                                    let v = st.src[src_index(*s)];
                                    let v = if s.is_bipolar() { v.abs() } else { v };
                                    let (r, _) = ui.allocate_exact_size(vec2(cw, 3.0), Sense::hover());
                                    ui.painter().rect_filled(r, 0.0, Color32::from_rgb(0x1d, 0x2a, 0x1a));
                                    ui.painter().rect_filled(Rect::from_min_size(r.min, vec2(r.width() * v.clamp(0.0, 1.0), r.height())), 0.0, LED);
                                });
                            }
                        });
                    });
                }
            });
        });
        ui.add_space(2.0);
        let h = (ui.available_height() - 4.0).max(300.0);
        panel(ui, vec2(w, h), |ui| {
            ui.horizontal(|ui| {
                title(ui, "ROUTES");
                ui.label(RichText::new(format!("{} / 32", self.patch.routes.len())).monospace().size(9.5).color(DIM));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui.add_enabled(self.patch.routes.len() < 32, btn("+ Add route", Kind::Plain, 90.0, 26.0)).clicked() {
                        self.patch.routes.push(ModRoute { src: ModSource::Lfo(0), dst: Dst::FilCutoff(0), amount: 0.25, bipolar: false });
                        ch = true;
                    }
                });
            });
            // column captions
            let cols = [("#", 18.0), ("SOURCE", 128.0), ("AMOUNT", 230.0), ("BIPOLAR", 74.0), ("DESTINATION", 300.0), ("NOW", 80.0)];
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                for (c, cw) in cols {
                    ui.add_sized(vec2(cw, 14.0), egui::Label::new(RichText::new(c).size(8.0).strong().color(DIM)));
                }
            });
            let mut remove = None;
            ScrollArea::vertical().id_salt("mtx").auto_shrink([false, false]).show(ui, |ui| {
                let rh = 30.0;
                for (i, r) in self.patch.routes.iter_mut().enumerate() {
                    let row = ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 8.0;
                        ui.set_min_height(rh);
                        ui.add_sized(vec2(18.0, rh), egui::Label::new(RichText::new(format!("{}", i + 1)).monospace().size(9.5).color(Color32::from_rgb(0x5d, 0x5d, 0x5a))));
                        ComboBox::from_id_salt(("msrc", i)).width(120.0).height(400.0).selected_text(RichText::new(r.src.name()).monospace().size(10.0)).show_ui(ui, |ui| {
                            for s in ModSource::all() {
                                if ui.selectable_value(&mut r.src, s, s.name()).changed() {
                                    ch = true;
                                }
                            }
                        });
                        ui.allocate_ui_with_layout(vec2(230.0, rh), Layout::left_to_right(Align::Center), |ui| {
                            if let Some(v) = studio::flat_bar(ui, ("amt", i), 170.0, r.amount, -1.0, 1.0, 0.0, true) {
                                r.amount = v;
                                ch = true;
                            }
                            readout(ui, "", &format!("{:+.2}", r.amount), "", 52.0, 24.0, TEXT);
                        });
                        let mut b = r.bipolar;
                        if led_toggle(ui, &mut b, "BIPOLAR", 74.0, 26.0) {
                            r.bipolar = b;
                            ch = true;
                        }
                        let label = format!("{} / {}", group_of(r.dst), names.get(i).cloned().unwrap_or_default());
                        let db = egui::Button::new(RichText::new(label).monospace().size(10.0).color(TEXT))
                            .fill(FIELD)
                            .stroke(stk(1.0, Color32::from_rgb(0x33, 0x35, 0x3a)))
                            .corner_radius(1.0)
                            .min_size(vec2(300.0, 26.0));
                        egui::menu::menu_custom_button(ui, db, |ui| {
                            for (g, list) in &groups {
                                ui.menu_button(g.as_str(), |ui| {
                                    ScrollArea::vertical().max_height(400.0).show(ui, |ui| {
                                        for (d, n) in list {
                                            if ui.selectable_label(r.dst == *d, n.as_str()).clicked() {
                                                r.dst = *d;
                                                ch = true;
                                                ui.close_menu();
                                            }
                                        }
                                    });
                                });
                            }
                        });
                        let now = (r.amount * src_value(&st, r)).clamp(-1.0, 1.0);
                        let (nr, _) = ui.allocate_exact_size(vec2(80.0, 6.0), Sense::hover());
                        ui.painter().rect_filled(nr, 0.0, WAVE_BG);
                        let mid = nr.center().x;
                        let x = mid + now * nr.width() / 2.0;
                        ui.painter().rect_filled(Rect::from_min_max(pos2(mid.min(x), nr.top()), pos2(mid.max(x), nr.bottom())), 0.0, Color32::from_rgb(0x6a, 0x6c, 0x71));
                        ui.painter().line_segment([pos2(mid, nr.top() - 2.0), pos2(mid, nr.bottom() + 2.0)], stk(1.0, EDGE));
                        if ui.add(btn("Remove", Kind::Danger, 60.0, 26.0)).clicked() {
                            remove = Some(i);
                        }
                    });
                    let rr = row.response.rect;
                    ui.painter().line_segment([pos2(rr.left(), rr.bottom() + 2.0), pos2(rr.right(), rr.bottom() + 2.0)], stk(1.0, Color32::from_rgb(0x24, 0x25, 0x28)));
                }
                if self.patch.routes.len() < 32 {
                    let b = egui::Button::new(RichText::new("+ Add route").size(10.0).color(DIM)).fill(Color32::TRANSPARENT).stroke(stk(1.0, Color32::from_rgb(0x44, 0x46, 0x4b))).min_size(vec2(ui.available_width(), 28.0));
                    if ui.add(b).clicked() {
                        self.patch.routes.push(ModRoute { src: ModSource::Lfo(0), dst: Dst::FilCutoff(0), amount: 0.25, bipolar: false });
                        ch = true;
                    }
                }
                ui.label(RichText::new("A route moves the destination by the source times the amount. BIPOLAR makes a 0..1 source swing both ways. Ctrl-drag a modulated knob to change its amount.").size(9.0).color(Color32::from_rgb(0x5d, 0x5d, 0x5a)));
            });
            if let Some(i) = remove {
                self.patch.routes.remove(i);
                ch = true;
            }
        });
        if ch {
            self.dirty = true;
        }
    }

    // ------------------------------------------------------------ GLOBAL tab

    fn global_tab(&mut self, ui: &mut Ui) {
        let st = self.status.clone();
        let mut ch = false;
        let h = (ui.available_height() - 4.0).clamp(420.0, 640.0);
        ui.horizontal_top(|ui| {
            ch |= panel(ui, vec2(400.0, h), |ui| {
                let mut ch = false;
                title(ui, "VOICING & PITCH");
                ui.add_space(4.0);
                {
                    let g = &mut self.patch.global;
                    form_row(ui, "Polyphony", "notes at once", |ui| {
                        ch |= ui.add(egui::DragValue::new(&mut g.polyphony).range(1..=32)).changed();
                    });
                    form_row(ui, "Mono / Legato", "one note; glide without retrigger", |ui| {
                        ch |= led_toggle(ui, &mut g.mono, "MONO", 70.0, 26.0);
                        ch |= led_toggle(ui, &mut g.legato, "LEGATO", 76.0, 26.0);
                    });
                    form_row(ui, "Glide always", "off = only when notes overlap", |ui| {
                        ch |= led_toggle(ui, &mut g.porta_always, "ALWAYS", 76.0, 26.0);
                    });
                    form_row(ui, "Pitch bend", "semitones up / down", |ui| {
                        ch |= ui.add(egui::DragValue::new(&mut g.bend_up).range(0..=24).prefix("UP ")).changed();
                        ch |= ui.add(egui::DragValue::new(&mut g.bend_down).range(0..=24).prefix("DOWN ")).changed();
                    });
                    form_row(ui, "Unison range", "semitones", |ui| {
                        ch |= ui.add(egui::Slider::new(&mut g.unison_range, 0.0..=48.0).fixed_decimals(1)).changed();
                    });
                    form_row(ui, "Master tune", "cents", |ui| {
                        ch |= ui.add(egui::Slider::new(&mut g.tune, -100.0..=100.0).fixed_decimals(0)).changed();
                    });
                    form_row(ui, "Velocity to volume", "how much harder = louder", |ui| {
                        ch |= ui.add(egui::Slider::new(&mut g.amp_velocity, 0.0..=1.0).fixed_decimals(2)).changed();
                    });
                    form_row(ui, "Tempo", "BPM, also in the transport row", |ui| {
                        ch |= ui.add(egui::DragValue::new(&mut g.bpm).range(20.0..=300.0)).changed();
                    });
                    form_row(ui, "Filter routing", "serial = filter 1 into filter 2", |ui| {
                        let cur = if g.filter_routing == FilterRouting::Serial { 1 } else { 0 };
                        if let Some(k) = segmented(ui, &["PARALLEL", "SERIAL"], cur, 74.0, 26.0) {
                            g.filter_routing = if k == 1 { FilterRouting::Serial } else { FilterRouting::Parallel };
                            ch = true;
                        }
                    });
                }
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    ch |= kd(ui, &mut self.patch, &st, Dst::Porta, "GLIDE");
                    ch |= kd(ui, &mut self.patch, &st, Dst::Master, "MASTER");
                });
                ch
            });
            panel(ui, vec2(350.0, h), |ui| {
                title(ui, "MIDI KEYBOARDS");
                ui.add_space(4.0);
                if self.midi.devices.is_empty() {
                    ui.horizontal(|ui| {
                        let (r, _) = ui.allocate_exact_size(vec2(8.0, 8.0), Sense::hover());
                        ui.painter().rect_filled(r, 0.0, LED_OFF);
                        ui.label(RichText::new("No MIDI keyboard connected").size(10.5).color(DIM));
                    });
                }
                for d in &self.midi.devices {
                    ui.horizontal(|ui| {
                        let (r, _) = ui.allocate_exact_size(vec2(8.0, 8.0), Sense::hover());
                        ui.painter().rect_filled(r, 0.0, LED);
                        ui.label(RichText::new(d).monospace().size(10.5).color(TEXT));
                    });
                }
                ui.horizontal(|ui| {
                    if button(ui, "Rescan", Kind::Plain, 70.0, 30.0) {
                        self.midi.rescan(self.shared.clone());
                    }
                    if button(ui, "Find Bluetooth MIDI keyboard", Kind::Plain, 0.0, 30.0) {
                        self.midi.scan_bluetooth();
                    }
                });
                if !self.midi.note.is_empty() {
                    ui.label(RichText::new(&self.midi.note).size(9.5).color(DIM));
                }
                ui.add_space(8.0);
                form_row(ui, "Computer keys", "A W S E D ... play, Z / X octave", |ui| {
                    readout(ui, "", &format!("C{}", self.kb_octave), "", 46.0, 24.0, TEXT);
                });
                ui.add_space(8.0);
                sep(ui);
                title(ui, "SOUND OUTPUT");
                ui.label(RichText::new(&self.audio_info).monospace().size(10.0).color(TEXT));
            });
            panel(ui, vec2(ui.available_width().min(418.0), h), |ui| {
                title(ui, "WAVETABLES & SCREEN");
                ui.add_space(2.0);
                let dir = self.shared.bank.user_dir.lock().unwrap_or_else(|e| e.into_inner()).clone();
                match dir {
                    Some(d) => {
                        ui.label(RichText::new("Your wavetables (WAV, 2048 samples per frame):").size(9.5).color(DIM));
                        path_box(ui, &d.display().to_string());
                    }
                    None => {
                        ui.label(RichText::new("No wavetable folder available.").color(DIM));
                    }
                }
                ui.horizontal(|ui| {
                    if button(ui, "Rescan", Kind::Plain, 70.0, 26.0) {
                        self.table_names = self.shared.bank.names();
                    }
                    ui.label(RichText::new(format!("{} wavetables", self.table_names.len())).monospace().size(10.0).color(DIM));
                });
                sep(ui);
                title(ui, "SCREEN");
                ui.horizontal(|ui| {
                    led_toggle(ui, &mut self.auto_fit, "FIT WIDTH", 90.0, 26.0);
                    ui.label(RichText::new("Size").size(10.0).color(DIM));
                    ui.add(egui::Slider::new(&mut self.ui_scale, 0.6..=2.0).fixed_decimals(2));
                });
                sep(ui);
                self.view_settings(ui);
                sep(ui);
                title(ui, "PRESETS");
                if let Some(r) = &self.user_root {
                    path_box(ui, &r.join("Presets").display().to_string());
                }
                if button(ui, "PRESET LIBRARY SETTINGS", Kind::Plain, 220.0, 30.0) {
                    self.library_open = true;
                }
            });
        });
        if ch {
            self.dirty = true;
        }
    }

    // ------------------------------------------------------------ ARP tab

    fn arp_tab(&mut self, ui: &mut Ui) {
        let mut ch = false;
        let bpm = self.patch.global.bpm;
        let w = ui.available_width().clamp(300.0, 1228.0);
        ch |= panel(ui, vec2(w, 250.0), |ui| {
            let mut ch = false;
            let a = &mut self.patch.arp;
            ui.horizontal(|ui| {
                if led_button(ui, a.on, "ARP ON", 76.0, 32.0, LED).clicked() {
                    a.on = !a.on;
                    ch = true;
                }
                ui.add_space(6.0);
                ui.label(RichText::new("ARPEGGIATOR").size(15.0).strong().color(if a.on { TEXT } else { DIM }));
                ui.label(RichText::new(format!("follows the tempo ({bpm:.0} BPM)")).size(9.5).color(DIM));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ch |= led_toggle(ui, &mut a.latch, "LATCH", 76.0, 30.0);
                    ui.label(RichText::new("keeps playing after you let go").size(9.0).color(Color32::from_rgb(0x5d, 0x5d, 0x5a)));
                });
            });
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    title(ui, "PATTERN");
                    let names: Vec<&str> = ARP_MODES.iter().map(|(_, n)| *n).collect();
                    let cur = ARP_MODES.iter().position(|(m, _)| *m == a.mode).unwrap_or(0);
                    if let Some(k) = segmented(ui, &names, cur, 76.0, 30.0) {
                        a.mode = ARP_MODES[k].0;
                        ch = true;
                    }
                });
                ui.add_space(16.0);
                ui.vertical(|ui| {
                    title(ui, "OCTAVES");
                    if let Some(k) = segmented(ui, &["1", "2", "3", "4"], (a.octaves as usize).clamp(1, 4) - 1, 40.0, 30.0) {
                        a.octaves = (k + 1) as _;
                        ch = true;
                    }
                });
            });
            ui.add_space(4.0);
            title(ui, "RATE");
            let rates: Vec<&str> = SYNC_DIVS.iter().map(|d| d.0).collect();
            let cw = ((ui.available_width() - 2.0) / rates.len() as f32).clamp(30.0, 64.0);
            if let Some(k) = segmented(ui, &rates, a.rate_div, cw, 28.0) {
                a.rate_div = k;
                ch = true;
            }
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().slider_width = 380.0;
                ui.vertical(|ui| {
                    title(ui, "GATE LENGTH");
                    ch |= ui.add(egui::Slider::new(&mut a.gate, 0.05..=1.0).fixed_decimals(2)).changed();
                });
                ui.add_space(30.0);
                ui.vertical(|ui| {
                    title(ui, "SWING");
                    ch |= ui.add(egui::Slider::new(&mut a.swing, 0.0..=0.75).fixed_decimals(2)).changed();
                });
            });
            ch
        });
        ui.add_space(4.0);
        let kh = (ui.available_height() - 6.0).clamp(90.0, 240.0);
        self.keyboard(ui, vec2(w, kh), 36, 5);
        if ch {
            self.dirty = true;
        }
    }

    // ------------------------------------------------------------ PLAY tab (phone friendly)

    fn play_tab(&mut self, ui: &mut Ui) {
        let mut ch = false;
        let hh = 40.0;
        ui.horizontal(|ui| {
            if button(ui, "<", Kind::Plain, 44.0, hh) {
                let n = self.presets.len();
                self.load_preset((self.preset_idx + n - 1) % n);
            }
            let (r, _) = ui.allocate_exact_size(vec2(210.0, hh), Sense::hover());
            {
                let p = ui.painter();
                p.rect_filled(r, 2.0, FIELD);
                p.rect_stroke(r, 2.0, stk(1.0, Color32::from_rgb(0x2d, 0x2f, 0x33)), StrokeKind::Inside);
                p.text(r.left_top() + vec2(8.0, 4.0), Align2::LEFT_TOP, "SOUND", FontId::proportional(7.5), DIM);
                let g = p.layout_no_wrap(self.patch.name.clone(), FontId::proportional(15.0), TEXT);
                p.with_clip_rect(r.shrink(2.0)).galley(pos2(r.left() + 8.0, r.bottom() - 4.0 - g.size().y), g, TEXT);
            }
            if button(ui, ">", Kind::Plain, 44.0, hh) {
                let n = self.presets.len();
                self.load_preset((self.preset_idx + 1) % n);
            }
            ui.add_space(12.0);
            if button(ui, "OCT -", Kind::Plain, 56.0, hh) {
                self.play_octave = (self.play_octave - 1).max(1);
            }
            readout(ui, "OCTAVE", &format!("C{}", self.play_octave), "", 56.0, hh, Color32::from_rgb(0xef, 0xe9, 0xda));
            if button(ui, "OCT +", Kind::Plain, 56.0, hh) {
                self.play_octave = (self.play_octave + 1).min(7);
            }
            ui.add_space(12.0);
            if button(ui, "Bluetooth MIDI", Kind::Plain, 0.0, hh) {
                self.midi.scan_bluetooth();
            }
            if button(ui, "Rescan", Kind::Plain, 60.0, hh) {
                self.midi.rescan(self.shared.clone());
            }
            ui.add_space(6.0);
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                ui.label(RichText::new("MIDI").size(8.0).strong().color(DIM));
                ui.horizontal(|ui| {
                    let on = !self.midi.devices.is_empty();
                    let (r, _) = ui.allocate_exact_size(vec2(8.0, 8.0), Sense::hover());
                    ui.painter().rect_filled(r, 0.0, if on { LED } else { LED_OFF });
                    let t = if on { self.midi.devices.join(", ") } else if !self.midi.note.is_empty() { self.midi.note.clone() } else { "not connected".into() };
                    ui.add(egui::Label::new(RichText::new(t).size(9.5).color(if on { TEXT } else { DIM })).truncate());
                });
            });
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.allocate_ui_with_layout(vec2(230.0, hh + 6.0), Layout::top_down(Align::Min), |ui| self.chord_big(ui));
            });
        });
        ui.add_space(4.0);
        ui.horizontal_top(|ui| {
            let mw = (ui.available_width() * 0.62).min(760.0);
            ch |= panel(ui, vec2(mw, 92.0), |ui| {
                let mut ch = false;
                title(ui, "MACROS");
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = ((mw - 16.0 - KW * NUM_MACROS as f32) / NUM_MACROS as f32).max(4.0);
                    for m in 0..NUM_MACROS {
                        let info = Info::new("Macro", 0.0, 1.0, 0.0, Curve::Lin, Unit::Pct);
                        let name: String = self.patch.macro_names[m].chars().take(8).collect();
                        ch |= kr(ui, ("pmac", m), &mut self.patch.macros[m], &info, &name.to_uppercase());
                    }
                });
                ch
            });
            let sw = ui.available_width();
            ch |= panel(ui, vec2(sw, 92.0), |ui| {
                let mut ch = false;
                title(ui, "SOUND");
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = ((sw - 16.0 - KW * 5.0) / 5.0).max(4.0);
                    ch |= kd(ui, &mut self.patch, &self.status, Dst::FilCutoff(0), "CUTOFF");
                    ch |= kd(ui, &mut self.patch, &self.status, Dst::FilReso(0), "RESO");
                    ch |= kd(ui, &mut self.patch, &self.status, Dst::EnvAttack(0), "ATTACK");
                    ch |= kd(ui, &mut self.patch, &self.status, Dst::EnvRelease(0), "RELEASE");
                    ch |= kd(ui, &mut self.patch, &self.status, Dst::Master, "VOLUME");
                });
                ch
            });
        });
        ui.add_space(4.0);
        let avail = ui.available_size();
        let h = (avail.y - 8.0).clamp(140.0, 520.0);
        ui.horizontal_top(|ui| {
            let mut b = self.bend;
            if wheel(ui, vec2(64.0, h), &mut b, true, "BEND") {
                self.bend = b;
                self.shared.push(Ev::Bend(b));
            }
            let mut m = self.modwheel;
            if wheel(ui, vec2(64.0, h), &mut m, false, "MOD") {
                self.modwheel = m;
                self.shared.push(Ev::Cc(1, m));
            }
            let w = (ui.available_width() - 4.0).max(200.0);
            let low = (self.play_octave * 12 + 12).clamp(0, 103) as u8;
            self.keyboard(ui, vec2(w, h), low, 2);
        });
        if ch {
            self.dirty = true;
        }
    }
}

impl eframe::App for SynthApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.frame += 1;
        #[cfg(target_os = "android")]
        self.poll_import();
        if self.frame % 50 == 25 && self.screenshot.is_none() {
            self.poll_blobtune_return();
        }
        self.folder_browser(ctx);
        self.library_window(ctx);
        self.handle_input(ctx);
        self.update_chord();
        if let Ok(s) = self.shared.status.try_lock() {
            self.status = s.clone();
        }
        if self.auto_fit {
            let ppp = ctx.pixels_per_point();
            let w_px = ctx.screen_rect().width() * ppp;
            let target = (w_px / DESIGN_WIDTH * self.ui_scale).clamp(0.4, 4.0);
            if (target - ppp).abs() > 0.01 {
                ctx.set_pixels_per_point(target);
            }
        }
        #[cfg(target_os = "android")]
        if self.frame % 60 == 1 {
            self.midi.refresh_android();
        }

        egui::TopBottomPanel::top("top")
            .exact_height(34.0)
            .show_separator_line(false)
            .frame(Frame::new().fill(TOP).inner_margin(Margin::symmetric(8, 0)))
            .show(ctx, |ui| self.top_bar(ui));
        egui::TopBottomPanel::top("transport")
            .exact_height(40.0)
            .show_separator_line(false)
            .frame(Frame::new().fill(Color32::from_rgb(0x17, 0x18, 0x1a)).stroke(stk(1.0, Color32::from_rgb(0x22, 0x23, 0x26))).inner_margin(Margin::symmetric(8, 0)))
            .show(ctx, |ui| self.transport_bar(ui));
        if !self.message.is_empty() {
            egui::TopBottomPanel::bottom("msg").frame(Frame::new().fill(TOP).inner_margin(Margin::symmetric(8, 3))).show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(&self.message).size(11.0).color(DIM));
                    if ui.small_button("ok").clicked() {
                        self.message.clear();
                    }
                });
            });
        }
        egui::CentralPanel::default().frame(Frame::new().fill(BG).inner_margin(Margin::same(6))).show(ctx, |ui| {
            if self.tab == Tab::Studio {
                self.studio_tab(ui);
                return;
            }
            ScrollArea::both().auto_shrink([false, false]).show(ui, |ui| match self.tab {
                Tab::Osc => self.osc_tab(ui),
                Tab::Fx => self.fx_tab(ui),
                Tab::Matrix => self.matrix_tab(ui),
                Tab::Global => self.global_tab(ui),
                Tab::Arp => self.arp_tab(ui),
                Tab::Play => self.play_tab(ui),
                Tab::Files => self.files_tab(ui),
                Tab::Studio => {}
                Tab::Chords => self.chords_tab(ui),
            });
        });
        self.flush_keyboard();
        self.studio_sync_sound();
        self.studio_autosave();
        self.chords_tick();
        if self.dirty {
            self.patch.sanitize();
            self.shared.set_patch(&self.patch);
            self.dirty = false;
        }
        if self.screenshot.is_some() && !self.shot_sent && self.frame >= 120 {
            self.shot_sent = true;
            ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(egui::UserData::default()));
        }
        ctx.request_repaint();
    }
}

// ==================================================================== helpers

/// A form line: label with a faint hint under it on the left, the controls on the right.
fn form_row(ui: &mut Ui, label: &str, hint: &str, add: impl FnOnce(&mut Ui)) {
    ui.horizontal(|ui| {
        ui.set_min_height(34.0);
        ui.allocate_ui_with_layout(vec2(150.0, 34.0), Layout::top_down(Align::Min), |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            ui.add_space(3.0);
            ui.label(RichText::new(label).size(10.5).color(TEXT));
            if !hint.is_empty() {
                ui.label(RichText::new(hint).size(8.5).color(Color32::from_rgb(0x5d, 0x5d, 0x5a)));
            }
        });
        add(ui);
    });
}

/// A thin divider line across a panel.
fn sep(ui: &mut Ui) {
    ui.add_space(4.0);
    let y = ui.cursor().top();
    let r = ui.max_rect();
    ui.painter().line_segment([pos2(r.left(), y), pos2(r.right(), y)], stk(1.0, Color32::from_rgb(0x2d, 0x2f, 0x33)));
    ui.add_space(5.0);
}

/// A folder path in a recessed box.
fn path_box(ui: &mut Ui, path: &str) {
    Frame::new().fill(FIELD).stroke(stk(1.0, Color32::from_rgb(0x2d, 0x2f, 0x33))).inner_margin(Margin::symmetric(6, 3)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.add(egui::Label::new(RichText::new(path).monospace().size(9.5).color(TEXT)).wrap());
    });
}

/// Caption over a small monospace value (CPU, VOICES, MIDI in the top bar).
fn stat(ui: &mut Ui, cap: &str, value: &str, led: Option<bool>) {
    let (r, _) = ui.allocate_exact_size(vec2(44.0, 28.0), Sense::hover());
    let p = ui.painter();
    p.text(r.left_top() + vec2(0.0, 2.0), Align2::LEFT_TOP, cap, FontId::proportional(8.0), DIM);
    let mut x = r.left();
    if let Some(on) = led {
        p.rect_filled(Rect::from_center_size(pos2(x + 4.0, r.bottom() - 8.0), vec2(7.0, 7.0)), 0.0, if on { LED } else { LED_OFF });
        x += 12.0;
    }
    p.text(pos2(x, r.bottom() - 2.0), Align2::LEFT_BOTTOM, value, FontId::monospace(11.0), TEXT);
}

/// Master volume as a flat bar (drag sideways, double-click = default).
fn master_bar(ui: &mut Ui, v: &mut f32) -> bool {
    let (r, resp) = ui.allocate_exact_size(vec2(64.0, 28.0), Sense::click_and_drag());
    let resp = resp.on_hover_text("Master volume (double-click = default)");
    let mut ch = false;
    if resp.dragged() {
        *v = (*v + resp.drag_delta().x / 120.0).clamp(0.0, 1.0);
        ch = true;
    }
    if resp.double_clicked() {
        *v = 0.7;
        ch = true;
    }
    let p = ui.painter();
    p.text(r.left_top() + vec2(0.0, 2.0), Align2::LEFT_TOP, "MASTER", FontId::proportional(8.0), DIM);
    let bar = Rect::from_min_max(pos2(r.left(), r.bottom() - 9.0), pos2(r.right(), r.bottom() - 4.0));
    p.rect_filled(bar, 0.0, FIELD);
    p.rect_filled(Rect::from_min_max(bar.min, pos2(bar.left() + bar.width() * *v, bar.bottom())), 0.0, Color32::from_rgb(0x8a, 0x88, 0x82));
    let x = bar.left() + bar.width() * *v;
    p.rect_filled(Rect::from_center_size(pos2(x, bar.center().y), vec2(5.0, 11.0)), 1.0, LIGHT);
    p.text(r.right_top() + vec2(0.0, 2.0), Align2::RIGHT_TOP, format!("{:.0}%", *v * 100.0), FontId::monospace(8.5), DIM);
    ch
}

fn setup_style(ctx: &egui::Context) {
    use egui::{FontFamily::Proportional, TextStyle};
    let mut v = egui::Visuals::dark();
    v.panel_fill = BG;
    v.window_fill = PANEL;
    v.window_stroke = stk(1.0, EDGE);
    v.window_corner_radius = 3.0.into();
    v.menu_corner_radius = 3.0.into();
    v.extreme_bg_color = FIELD;
    v.faint_bg_color = Color32::from_rgb(0x1e, 0x1f, 0x22);
    v.override_text_color = Some(TEXT);
    let w = &mut v.widgets;
    w.noninteractive.bg_fill = PANEL;
    w.noninteractive.bg_stroke = stk(1.0, Color32::from_rgb(0x26, 0x28, 0x2b));
    w.inactive.bg_fill = BTN;
    w.inactive.weak_bg_fill = BTN;
    w.inactive.bg_stroke = stk(1.0, BTN_EDGE);
    w.hovered.bg_fill = Color32::from_rgb(0x34, 0x36, 0x3b);
    w.hovered.weak_bg_fill = Color32::from_rgb(0x34, 0x36, 0x3b);
    w.hovered.bg_stroke = stk(1.0, Color32::from_rgb(0x4a, 0x4c, 0x51));
    w.active.bg_fill = Color32::from_rgb(0x3d, 0x3f, 0x44);
    w.active.weak_bg_fill = Color32::from_rgb(0x3d, 0x3f, 0x44);
    w.active.bg_stroke = stk(1.0, ACCENT);
    w.open.weak_bg_fill = Color32::from_rgb(0x34, 0x36, 0x3b);
    for s in [&mut w.noninteractive, &mut w.inactive, &mut w.hovered, &mut w.active, &mut w.open] {
        s.corner_radius = 3.0.into();
    }
    v.selection.bg_fill = Color32::from_rgb(0x5a, 0x43, 0x1f);
    v.selection.stroke = stk(1.0, ACCENT);
    v.slider_trailing_fill = true;
    ctx.set_theme(egui::ThemePreference::Dark);
    ctx.set_visuals_of(egui::Theme::Dark, v);
    ctx.style_mut_of(egui::Theme::Dark, |s| {
        s.spacing.item_spacing = vec2(4.0, 4.0);
        s.spacing.button_padding = vec2(7.0, 3.0);
        s.spacing.interact_size.y = 18.0;
        s.text_styles = [
            (TextStyle::Heading, FontId::new(15.0, Proportional)),
            (TextStyle::Body, FontId::new(12.0, Proportional)),
            (TextStyle::Button, FontId::new(12.0, Proportional)),
            (TextStyle::Small, FontId::new(10.0, Proportional)),
            (TextStyle::Monospace, FontId::new(11.0, egui::FontFamily::Monospace)),
        ]
        .into();
    });
}

fn save_png(path: &PathBuf, image: &egui::ColorImage) -> Result<(), String> {
    if let Some(dir) = path.parent() {
        if !dir.as_os_str().is_empty() {
            std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        }
    }
    let [w, h] = image.size;
    let mut bytes = Vec::with_capacity(w * h * 4);
    for c in &image.pixels {
        let [r, g, b, _] = c.to_array();
        bytes.extend_from_slice(&[r, g, b, 255]);
    }
    let file = std::fs::File::create(path).map_err(|e| e.to_string())?;
    let mut enc = png::Encoder::new(std::io::BufWriter::new(file), w as u32, h as u32);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    let mut wr = enc.write_header().map_err(|e| e.to_string())?;
    wr.write_image_data(&bytes).map_err(|e| e.to_string())?;
    Ok(())
}

fn key_semi(k: Key) -> Option<i32> {
    Some(match k {
        Key::A => 0,
        Key::W => 1,
        Key::S => 2,
        Key::E => 3,
        Key::D => 4,
        Key::F => 5,
        Key::T => 6,
        Key::G => 7,
        Key::Y => 8,
        Key::H => 9,
        Key::U => 10,
        Key::J => 11,
        Key::K => 12,
        Key::O => 13,
        Key::L => 14,
        _ => return None,
    })
}

fn is_black(n: u8) -> bool {
    matches!(n % 12, 1 | 3 | 6 | 8 | 10)
}

/// A framed area of fixed size.
fn panel<R>(ui: &mut Ui, size: Vec2, add: impl FnOnce(&mut Ui) -> R) -> R {
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    ui.painter().rect_filled(rect, 0.0, Color32::from_rgb(0x1b, 0x1c, 0x1f));
    ui.painter().rect_stroke(rect, 0.0, stk(1.0, Color32::from_rgb(0x2b, 0x2d, 0x31)), StrokeKind::Inside);
    let mut child = ui.new_child(UiBuilder::new().max_rect(rect.shrink(6.0)).layout(Layout::top_down(Align::Min)));
    child.set_clip_rect(rect.intersect(ui.clip_rect()));
    add(&mut child)
}

fn title(ui: &mut Ui, t: &str) {
    ui.label(RichText::new(t).size(9.5).strong().color(DIM));
}

fn knob_angle(n: f32) -> f32 {
    PI * 0.75 + n.clamp(0.0, 1.0) * PI * 1.5
}
fn dir(a: f32) -> Vec2 {
    vec2(a.cos(), a.sin())
}
fn arc(p: &egui::Painter, c: Pos2, r: f32, n0: f32, n1: f32, s: Stroke) {
    if n1 - n0 < 0.003 {
        return;
    }
    let steps = ((n1 - n0) * 48.0).ceil() as usize + 1;
    let pts: Vec<Pos2> = (0..=steps).map(|i| c + dir(knob_angle(n0 + (n1 - n0) * i as f32 / steps as f32)) * r).collect();
    p.add(Shape::line(pts, s));
}

/// Draws a knob and handles dragging. Returns the response, the dragged-to position
/// (0..1), this frame's raw drag (for modulation amounts) and whether it was reset.
#[allow(clippy::too_many_arguments)]
fn knob_core(ui: &mut Ui, id: Id, n: f32, zero: f32, label: &str, value: &str, mods: &[f32], live: Option<f32>) -> (Response, Option<f32>, f32, bool) {
    let (rect, resp) = ui.allocate_exact_size(vec2(KW, KH), Sense::click_and_drag());
    let resp = resp.on_hover_text(format!("{label}: {value}\nDrag up/down (Shift = fine), double-click = default, right-click = modulation"));
    let mut target = None;
    let mut delta = 0.0;
    if resp.drag_started() {
        ui.data_mut(|d| d.insert_temp(id, (n, 0.0f32)));
    }
    if resp.dragged() {
        let fine = ui.input(|i| i.modifiers.shift);
        let dd = resp.drag_delta();
        delta = (-dd.y + dd.x * 0.4) / if fine { 900.0 } else { 170.0 };
        let (s, acc) = ui.data(|d| d.get_temp::<(f32, f32)>(id)).unwrap_or((n, 0.0));
        let acc = acc + delta;
        ui.data_mut(|d| d.insert_temp(id, (s, acc)));
        target = Some((s + acc).clamp(0.0, 1.0));
    }
    let reset = resp.double_clicked();
    let p = ui.painter_at(rect.expand(8.0));
    // caption above, knob, value below (monospace)
    let c = pos2(rect.center().x, rect.top() + 26.0);
    let r = 10.0;
    let ar = r + 3.0;
    let cap = p.layout_no_wrap(label.to_string(), FontId::proportional(8.0), DIM);
    let cap_w = cap.size().x;
    if cap_w > rect.width() + 10.0 {
        p.text(pos2(c.x, rect.top() + 5.0), Align2::CENTER_CENTER, label, FontId::proportional(7.0), DIM);
    } else {
        p.galley(pos2(c.x - cap_w / 2.0, rect.top() + 5.0 - cap.size().y / 2.0), cap, DIM);
    }
    arc(&p, c, ar, 0.0, 1.0, stk(2.5, Color32::from_rgb(0x2f, 0x31, 0x35)));
    arc(&p, c, ar, zero.min(n), zero.max(n), stk(2.5, ACCENT));
    let mut rr = ar + 3.0;
    for &a in mods.iter().take(3) {
        let e = (n + a).clamp(0.0, 1.0);
        arc(&p, c, rr, n.min(e), n.max(e), stk(1.5, MODC));
        rr += 2.2;
    }
    let active = resp.hovered() || resp.dragged();
    p.circle_filled(c, r, if active { Color32::from_rgb(0x33, 0x34, 0x39) } else { Color32::from_rgb(0x2a, 0x2b, 0x2f) });
    p.circle_stroke(c, r, stk(1.0, Color32::from_rgb(0x3d, 0x3f, 0x44)));
    let a = knob_angle(n);
    p.line_segment([c + dir(a) * (r * 0.2), c + dir(a) * (r - 1.5)], stk(1.8, Color32::from_rgb(0xe8, 0xe6, 0xdf)));
    if let Some(l) = live {
        p.circle_filled(c + dir(knob_angle(l)) * ar, 2.4, MODC);
    }
    p.text(pos2(c.x, rect.bottom() - 6.0), Align2::CENTER_CENTER, value, FontId::monospace(9.0), if active { ACCENT } else { TEXT });
    (resp, target, delta, reset)
}

fn src_value(st: &Status, r: &ModRoute) -> f32 {
    let mut v = st.src[src_index(r.src)];
    if r.bipolar && !r.src.is_bipolar() {
        v = v * 2.0 - 1.0;
    }
    v
}
fn mod_offset(p: &Patch, st: &Status, d: Dst) -> f32 {
    p.routes.iter().filter(|r| r.dst == d).map(|r| r.amount * src_value(st, r)).sum()
}

/// Knob for a modulatable value.
fn kd(ui: &mut Ui, p: &mut Patch, st: &Status, d: Dst, label: &str) -> bool {
    let info = p.info(d);
    let v = p.get(d);
    let n = info.to_norm(v);
    let zero = if info.min < 0.0 && info.max > 0.0 { info.to_norm(0.0) } else { 0.0 };
    let amts: Vec<f32> = p.routes.iter().filter(|r| r.dst == d).map(|r| r.amount).collect();
    let live = if amts.is_empty() { None } else { Some((n + mod_offset(p, st, d)).clamp(0.0, 1.0)) };
    let id = Id::new(("kd", d));
    let (resp, target, delta, reset) = knob_core(ui, id, n, zero, label, &info.fmt(v), &amts, live);
    let mut ch = false;
    let ctrl = ui.input(|i| i.modifiers.ctrl || i.modifiers.command);
    if ctrl && !amts.is_empty() && delta != 0.0 {
        if let Some(r) = p.routes.iter_mut().find(|r| r.dst == d) {
            r.amount = (r.amount + delta).clamp(-1.0, 1.0);
            ch = true;
        }
    } else if let Some(t) = target {
        let nv = info.from_norm(t);
        if nv != v {
            p.set(d, nv);
            ch = true;
        }
    }
    if reset {
        p.set(d, info.default);
        ch = true;
    }
    if resp.dnd_hover_payload::<ModSource>().is_some() {
        ui.painter().rect_stroke(resp.rect, 4.0, stk(1.5, MODC), StrokeKind::Outside);
    }
    if let Some(src) = resp.dnd_release_payload::<ModSource>() {
        if p.routes.len() < 32 {
            p.routes.push(ModRoute { src: *src, dst: d, amount: 0.25, bipolar: false });
            ch = true;
        }
    }
    resp.context_menu(|ui| {
        ui.label(RichText::new(&info.name).strong());
        if ui.button("Reset to default").clicked() {
            p.set(d, info.default);
            ch = true;
            ui.close_menu();
        }
        ui.separator();
        let mut remove = None;
        for (i, r) in p.routes.iter_mut().enumerate() {
            if r.dst != d {
                continue;
            }
            ui.horizontal(|ui| {
                ui.label(RichText::new(r.src.name()).color(MODC));
                if ui.add(egui::Slider::new(&mut r.amount, -1.0..=1.0).fixed_decimals(2)).changed() {
                    ch = true;
                }
                if ui.checkbox(&mut r.bipolar, "bipolar").changed() {
                    ch = true;
                }
                if ui.small_button("remove").clicked() {
                    remove = Some(i);
                }
            });
        }
        if let Some(i) = remove {
            p.routes.remove(i);
            ch = true;
        }
        if p.routes.len() < 32 {
            ui.menu_button("Add modulation from...", |ui| {
                for s in ModSource::all() {
                    if ui.button(s.name()).clicked() {
                        p.routes.push(ModRoute { src: s, dst: d, amount: 0.25, bipolar: false });
                        ch = true;
                        ui.close_menu();
                    }
                }
            });
        }
        ui.label(RichText::new("Ctrl + drag the knob changes the first modulation amount.").size(10.0).color(DIM));
    });
    ch
}

/// Knob for a plain (not modulatable) value.
fn kr(ui: &mut Ui, salt: impl Hash, v: &mut f32, info: &Info, label: &str) -> bool {
    let n = info.to_norm(*v);
    let zero = if info.min < 0.0 && info.max > 0.0 { info.to_norm(0.0) } else { 0.0 };
    let (_r, target, _d, reset) = knob_core(ui, Id::new(salt), n, zero, label, &info.fmt(*v), &[], None);
    let mut ch = false;
    if let Some(t) = target {
        let nv = info.from_norm(t);
        if nv != *v {
            *v = nv;
            ch = true;
        }
    }
    if reset {
        *v = info.default;
        ch = true;
    }
    ch
}

fn dv<T: egui::emath::Numeric>(ui: &mut Ui, v: &mut T, lo: T, hi: T, label: &str) -> bool {
    let mut ch = false;
    ui.allocate_ui_with_layout(vec2(40.0, KH), Layout::top_down(Align::Center), |ui| {
        ui.add_space(6.0);
        ui.label(RichText::new(label).size(10.0).color(DIM));
        ch = ui.add(egui::DragValue::new(v).range(lo..=hi).speed(0.08)).changed();
    });
    ch
}

fn tog(ui: &mut Ui, v: &mut bool, text: &str) -> bool {
    let b = egui::Button::new(RichText::new(text).size(10.5).strong().color(if *v { INK } else { DIM }))
        .fill(if *v { LIGHT } else { Color32::from_rgb(0x1d, 0x1e, 0x21) })
        .stroke(stk(1.0, if *v { LIGHT } else { Color32::from_rgb(0x34, 0x36, 0x3a) }))
        .corner_radius(0.0)
        .min_size(vec2(24.0, 20.0));
    if ui.add(b).clicked() {
        *v = !*v;
        true
    } else {
        false
    }
}

fn combo<T: PartialEq + Copy>(ui: &mut Ui, salt: impl Hash, width: f32, v: &mut T, items: &[(T, &str)]) -> bool {
    let cur = items.iter().find(|(x, _)| *x == *v).map(|(_, n)| *n).unwrap_or("?");
    let mut ch = false;
    ComboBox::from_id_salt(salt).width(width).selected_text(RichText::new(cur).size(11.0)).show_ui(ui, |ui| {
        for (x, n) in items {
            if ui.selectable_value(v, *x, *n).changed() {
                ch = true;
            }
        }
    });
    ch
}

fn combo_idx(ui: &mut Ui, salt: impl Hash, width: f32, v: &mut usize, items: &[&str]) -> bool {
    let cur = items.get(*v).copied().unwrap_or("?");
    let mut ch = false;
    ComboBox::from_id_salt(salt).width(width).selected_text(RichText::new(cur).size(11.0)).show_ui(ui, |ui| {
        for (i, n) in items.iter().enumerate() {
            if ui.selectable_value(v, i, *n).changed() {
                ch = true;
            }
        }
    });
    ch
}

/// A modulation source you can drag onto knobs.
fn chip(ui: &mut Ui, src: ModSource, text: &str) {
    let id = Id::new(("chip", src));
    let r = ui.dnd_drag_source(id, src, |ui| {
        let fr = Frame::new()
            .fill(Color32::from_rgb(0x1f, 0x20, 0x23))
            .stroke(stk(1.0, Color32::from_rgb(0x4a, 0x4c, 0x51)))
            .corner_radius(1.0)
            .inner_margin(Margin { left: 9, right: 5, top: 2, bottom: 2 })
            .show(ui, |ui| {
                ui.label(RichText::new(text).size(10.0).strong().color(TEXT));
            });
        // grip: two dotted lines at the left
        let r = fr.response.rect;
        for k in 0..2 {
            let x = r.left() + 3.0 + k as f32 * 2.5;
            let mut y = r.top() + 4.0;
            while y < r.bottom() - 3.0 {
                ui.painter().circle_filled(pos2(x, y), 0.6, Color32::from_rgb(0x77, 0x76, 0x6f));
                y += 2.5;
            }
        }
    });
    let _ = r.response.on_hover_text("Drag onto a knob to modulate it");
}

fn short_src(s: ModSource) -> String {
    match s {
        ModSource::Env(i) => format!("ENV {}", i + 1),
        ModSource::Lfo(i) => format!("LFO {}", i + 1),
        ModSource::Macro(i) => format!("M{}", i + 1),
        ModSource::Velocity => "VEL".into(),
        ModSource::Note => "NOTE".into(),
        ModSource::ModWheel => "MW".into(),
        ModSource::Aftertouch => "AT".into(),
        ModSource::PitchBend => "PB".into(),
        ModSource::Random => "RAND".into(),
    }
}

fn wheel(ui: &mut Ui, size: Vec2, v: &mut f32, bipolar: bool, label: &str) -> bool {
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click_and_drag());
    let mut ch = false;
    if resp.is_pointer_button_down_on() {
        if let Some(pos) = resp.interact_pointer_pos() {
            let t = (1.0 - (pos.y - rect.top()) / rect.height()).clamp(0.0, 1.0);
            let nv = if bipolar { t * 2.0 - 1.0 } else { t };
            if (nv - *v).abs() > 0.002 {
                *v = nv;
                ch = true;
            }
        }
    } else if bipolar && *v != 0.0 {
        *v = 0.0;
        ch = true;
    }
    let p = ui.painter_at(rect);
    p.rect_filled(rect, 2.0, WAVE_BG);
    p.rect_stroke(rect, 2.0, stk(1.0, Color32::from_rgb(0x2d, 0x2f, 0x33)), StrokeKind::Inside);
    let inner = Rect::from_min_max(pos2(rect.left(), rect.top() + 4.0), pos2(rect.right(), rect.bottom() - 22.0));
    let y = |t: f32| inner.bottom() - t * inner.height();
    let (a, b): (f32, f32) = if bipolar { (0.5, (*v + 1.0) * 0.5) } else { (0.0, *v) };
    // ribs, like a wheel's grip
    let mut yy = inner.top() + 6.0;
    while yy < inner.bottom() {
        p.line_segment([pos2(rect.left() + 8.0, yy), pos2(rect.right() - 8.0, yy)], stk(1.0, Color32::from_rgb(0x1e, 0x1f, 0x22)));
        yy += 8.0;
    }
    if bipolar {
        p.line_segment([pos2(rect.left() + 2.0, y(0.5)), pos2(rect.right() - 2.0, y(0.5))], stk(1.0, Color32::from_rgb(0x55, 0x57, 0x5c)));
    }
    let r = Rect::from_min_max(pos2(rect.left() + 8.0, y(a.max(b))), pos2(rect.right() - 8.0, y(a.min(b))));
    p.rect_filled(r, 0.0, Color32::from_rgb(0x6a, 0x6c, 0x71));
    p.rect_filled(Rect::from_center_size(pos2(rect.center().x, y(b)), vec2(rect.width() - 10.0, 10.0)), 2.0, LIGHT);
    p.text(pos2(rect.center().x, rect.bottom() - 11.0), Align2::CENTER_CENTER, label, FontId::proportional(9.0), DIM);
    ch
}

// ------------------------------------------------------------ sections

fn sub_panel(ui: &mut Ui, p: &mut Patch, st: &Status) -> bool {
    let mut ch = false;
    ui.horizontal(|ui| {
        ch |= tog(ui, &mut p.sub.on, "SUB");
        ch |= combo(ui, "subshape", 92.0, &mut p.sub.shape, &SUB_SHAPES);
    });
    ui.horizontal(|ui| {
        ch |= dv(ui, &mut p.sub.octave, -4, 4, "OCT");
        ch |= kd(ui, p, st, Dst::SubLevel, "LEVEL");
        ch |= kd(ui, p, st, Dst::SubPan, "PAN");
    });
    sub_wave(ui, p.sub.shape, vec2(154.0, 36.0), p.sub.on);
    ui.horizontal(|ui| {
        ch |= tog(ui, &mut p.sub.direct_out, "DIRECT OUT");
        ch |= tog(ui, &mut p.sub.to_f1, "F1");
        ch |= tog(ui, &mut p.sub.to_f2, "F2");
    });
    ch
}

fn sub_wave(ui: &mut Ui, shp: SubShape, size: Vec2, on: bool) {
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    let p = ui.painter_at(rect);
    p.rect_filled(rect, 3.0, WAVE_BG);
    let pts: Vec<Pos2> = (0..=96)
        .map(|i| {
            let ph = i as f32 / 96.0;
            let v = match shp {
                SubShape::Sine => (2.0 * PI * ph).sin(),
                SubShape::RoundRect => (4.0 * (2.0 * PI * ph).sin()).tanh() / 4f32.tanh(),
                SubShape::Triangle => 1.0 - 4.0 * (ph - 0.25 - (ph - 0.25).floor() - 0.5).abs(),
                SubShape::Saw => 1.0 - 2.0 * ph,
                SubShape::Square => {
                    if ph < 0.5 { 1.0 } else { -1.0 }
                }
                SubShape::Pulse => {
                    if ph < 0.25 { 1.0 } else { -1.0 }
                }
            };
            pos2(rect.left() + ph * rect.width(), rect.center().y - v * rect.height() * 0.4)
        })
        .collect();
    p.add(Shape::line(pts, stk(1.5, if on { ACCENT } else { DIM })));
}

fn noise_panel(ui: &mut Ui, p: &mut Patch, st: &Status) -> bool {
    let mut ch = false;
    ui.horizontal(|ui| {
        ch |= tog(ui, &mut p.noise.on, "NOISE");
        ch |= combo(ui, "noisekind", 84.0, &mut p.noise.kind, &NOISE_KINDS);
    });
    ui.horizontal(|ui| {
        ch |= kd(ui, p, st, Dst::NoiseLevel, "LEVEL");
        ch |= kd(ui, p, st, Dst::NoisePitch, "PITCH");
        ch |= kd(ui, p, st, Dst::NoisePan, "PAN");
    });
    let (rect, _) = ui.allocate_exact_size(vec2(154.0, 30.0), Sense::hover());
    let pt = ui.painter_at(rect);
    pt.rect_filled(rect, 3.0, WAVE_BG);
    let mut seed = 12345u32 + p.noise.kind as u32 * 77;
    let pts: Vec<Pos2> = (0..=120)
        .map(|i| {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            let v = (seed as f32 / u32::MAX as f32) * 2.0 - 1.0;
            pos2(rect.left() + i as f32 / 120.0 * rect.width(), rect.center().y - v * rect.height() * 0.4)
        })
        .collect();
    pt.add(Shape::line(pts, stk(1.0, if p.noise.on { ACCENT } else { DIM })));
    ui.horizontal(|ui| {
        ch |= tog(ui, &mut p.noise.keytrack, "KEY TRACK");
        ch |= tog(ui, &mut p.noise.to_f1, "F1");
        ch |= tog(ui, &mut p.noise.to_f2, "F2");
    });
    ch
}

/// One cycle of a wavetable frame with the oscillator's warps applied (129 points).
fn warped_cycle(table: &Wavetable, pos: f32, warps: [(WarpMode, f32); 2]) -> Vec<f32> {
    let base = table.preview_at(pos);
    let samp = |ph: f32| {
        let x = ph.rem_euclid(1.0) * 256.0;
        let i0 = (x as usize) % 256;
        let f = x - x.floor();
        base[i0] + (base[(i0 + 1) % 256] - base[i0]) * f
    };
    let mut st = [0.0f32; 2];
    let mut last = 0.0;
    let mut out = Vec::with_capacity(129);
    for pass in 0..2 {
        for i in 0..=128 {
            let ph0 = i as f32 / 128.0;
            let om = (2.0 * PI * ph0).sin();
            let sub = (PI * ph0).sin();
            let mut ph = ph0;
            for (m, a) in warps {
                if m != WarpMode::Off {
                    ph = warp_phase(m, a, ph, om, sub, 0.0, last);
                }
            }
            let mut x = samp(ph);
            for (k, (m, a)) in warps.into_iter().enumerate() {
                if m != WarpMode::Off {
                    x = warp_out(m, a, x, ph0, om, sub, &mut st[k]);
                }
            }
            last = x;
            if pass == 1 {
                out.push(x);
            }
        }
    }
    out
}

fn wt_view(ui: &mut Ui, table: &Wavetable, on: bool, pos: f32, warps: [(WarpMode, f32); 2], size: Vec2) {
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    let p = ui.painter_at(rect);
    p.rect_filled(rect, 0.0, WAVE_BG);
    p.rect_stroke(rect, 0.0, stk(1.0, Color32::from_rgb(0x2d, 0x2f, 0x33)), StrokeKind::Inside);
    let depth = 26.0;
    let w = rect.width() - depth - 12.0;
    let h = rect.height() - depth - 10.0;
    let origin = pos2(rect.left() + 6.0, rect.bottom() - 6.0 - h * 0.5);
    let nshow = table.frames.clamp(1, 16);
    for k in (0..nshow).rev() {
        let t = if nshow == 1 { 0.0 } else { k as f32 / (nshow - 1) as f32 };
        let fr = table.preview_at(t);
        let off = vec2(t * depth, -t * depth);
        let pts: Vec<Pos2> = (0..64).map(|i| origin + off + vec2(i as f32 / 63.0 * w, -fr[i * 4] * h * 0.45)).collect();
        p.add(Shape::line(pts, stk(1.0, Color32::from_rgb(0x3a, 0x3c, 0x41))));
    }
    let cyc = warped_cycle(table, pos, warps);
    let off = vec2(pos * depth, -pos * depth);
    let col = if on { ACCENT } else { DIM };
    let base_y = (origin + off).y;
    let pts: Vec<Pos2> = cyc.iter().enumerate().map(|(i, v)| origin + off + vec2(i as f32 / 128.0 * w, -v.clamp(-1.2, 1.2) * h * 0.45)).collect();
    for q in pts.iter().step_by(2) {
        p.line_segment([*q, pos2(q.x, base_y)], stk(1.0, col.linear_multiply(0.18)));
    }
    p.add(Shape::line(pts, stk(2.0, col)));
    let frame_no = (pos * (table.frames.max(1) - 1) as f32).round() as usize + 1;
    p.text(rect.left_top() + vec2(6.0, 4.0), Align2::LEFT_TOP, format!("pos {frame_no}"), FontId::monospace(9.5), ACCENT);
}

fn osc_panel(ui: &mut Ui, p: &mut Patch, st: &Status, bank: &Bank, names: &[String], i: usize) -> bool {
    let mut ch = false;
    let i8 = i as u8;
    ui.horizontal(|ui| {
        ch |= tog(ui, &mut p.osc[i].on, ["OSC A", "OSC B", "OSC C"][i]);
        let cur = p.osc[i].table.clone();
        // wavetables of imported presets are files: show just the file name
        let shown = match cur.strip_prefix("File:") {
            Some(f) => std::path::Path::new(f).file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default(),
            None => cur.clone(),
        };
        ComboBox::from_id_salt(("tbl", i)).width(160.0).selected_text(RichText::new(shown).size(11.0)).show_ui(ui, |ui| {
            for n in names {
                if ui.selectable_label(*n == cur, n.as_str()).clicked() {
                    p.osc[i].table = n.clone();
                    ch = true;
                }
            }
        });
    });
    {
        let pos = (p.osc[i].wt_pos + mod_offset(p, st, Dst::OscWtPos(i8))).clamp(0.0, 1.0);
        let w1 = (p.osc[i].warp[0].mode, (p.osc[i].warp[0].amount + mod_offset(p, st, Dst::OscWarp1(i8))).clamp(0.0, 1.0));
        let w2 = (p.osc[i].warp[1].mode, (p.osc[i].warp[1].amount + mod_offset(p, st, Dst::OscWarp2(i8))).clamp(0.0, 1.0));
        let table = bank.load(&p.osc[i].table);
        wt_view(ui, &table, p.osc[i].on, pos, [w1, w2], vec2(240.0, 96.0));
    }
    ui.horizontal(|ui| {
        ch |= dv(ui, &mut p.osc[i].octave, -4, 4, "OCT");
        ch |= dv(ui, &mut p.osc[i].semi, -12, 12, "SEM");
        ch |= kd(ui, p, st, Dst::OscFine(i8), "FINE");
        ch |= kd(ui, p, st, Dst::OscPitch(i8), "COARSE");
        ch |= kd(ui, p, st, Dst::OscPan(i8), "PAN");
    });
    ui.horizontal(|ui| {
        ch |= combo(ui, ("warp", i, 0), 62.0, &mut p.osc[i].warp[0].mode, &WARP_MODES);
        ch |= kd(ui, p, st, Dst::OscWarp1(i8), "WARP 1");
        ch |= combo(ui, ("warp", i, 1), 62.0, &mut p.osc[i].warp[1].mode, &WARP_MODES);
        ch |= kd(ui, p, st, Dst::OscWarp2(i8), "WARP 2");
    });
    ui.horizontal(|ui| {
        ch |= kd(ui, p, st, Dst::OscWtPos(i8), "WT POS");
        ch |= kd(ui, p, st, Dst::OscLevel(i8), "LEVEL");
        ch |= kd(ui, p, st, Dst::OscPhase(i8), "PHASE");
        let info = Info::new("Random phase", 0.0, 1.0, 1.0, Curve::Lin, Unit::Pct);
        ch |= kr(ui, ("rand", i), &mut p.osc[i].rand_phase, &info, "RAND");
        let info = Info::new("Unison WT spread", -1.0, 1.0, 0.0, Curve::Lin, Unit::Pct);
        ch |= kr(ui, ("uwt", i), &mut p.osc[i].uni_wt_spread, &info, "UNI WT");
    });
    ui.horizontal(|ui| {
        ch |= dv(ui, &mut p.osc[i].unison, 1u32, MAX_UNISON as u32, "UNISON");
        ch |= kd(ui, p, st, Dst::OscDetune(i8), "DETUNE");
        ch |= kd(ui, p, st, Dst::OscBlend(i8), "BLEND");
        ch |= kd(ui, p, st, Dst::OscWidth(i8), "WIDTH");
    });
    ui.horizontal(|ui| {
        ch |= combo(ui, ("dmode", i), 56.0, &mut p.osc[i].detune_mode, &DETUNE_MODES);
        ch |= combo(ui, ("stack", i), 78.0, &mut p.osc[i].stack, &UNISON_STACKS);
        ch |= tog(ui, &mut p.osc[i].to_f1, "F1");
        ch |= tog(ui, &mut p.osc[i].to_f2, "F2");
    });
    ch
}

fn filter_panel(ui: &mut Ui, p: &mut Patch, st: &Status, j: usize, cache: &mut (u64, Vec<f32>)) -> bool {
    let mut ch = false;
    let j8 = j as u8;
    ui.horizontal(|ui| {
        ch |= tog(ui, &mut p.filters[j].on, ["FILTER 1", "FILTER 2"][j]);
        let f = &mut p.filters[j];
        ComboBox::from_id_salt(("ftype", j)).width(104.0).height(460.0).selected_text(RichText::new(FILTER_TYPES[f.kind]).monospace().size(10.0)).show_ui(ui, |ui| {
            for (g, range) in FILTER_GROUPS.iter() {
                ui.label(RichText::new(*g).size(10.0).color(DIM));
                for k in range.clone() {
                    if ui.selectable_value(&mut f.kind, k, FILTER_TYPES[k]).changed() {
                        ch = true;
                    }
                }
            }
        });
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            for (k, n) in ["S", "N", "C", "B", "A"].iter().enumerate() {
                let v = match k {
                    0 => if j == 0 { &mut p.sub.to_f1 } else { &mut p.sub.to_f2 },
                    1 => if j == 0 { &mut p.noise.to_f1 } else { &mut p.noise.to_f2 },
                    _ => {
                        let o = 4 - k;
                        if j == 0 { &mut p.osc[o].to_f1 } else { &mut p.osc[o].to_f2 }
                    }
                };
                ch |= tog(ui, v, n);
            }
            ui.add_space(4.0);
            ui.label(RichText::new("IN").size(8.0).strong().color(DIM));
        });
    });
    {
        let f = &p.filters[j];
        let key = {
            use std::hash::Hasher;
            let mut h = std::collections::hash_map::DefaultHasher::new();
            (f.kind, f.cutoff.to_bits(), f.reso.to_bits(), f.var.to_bits(), f.drive.to_bits()).hash(&mut h);
            h.finish()
        };
        if cache.0 != key || cache.1.is_empty() {
            *cache = (key, filter::response(f.kind, f.cutoff, f.reso, f.var, f.drive, 80));
        }
        let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 30.0), Sense::hover());
        let pt = ui.painter_at(rect);
        pt.rect_filled(rect, 3.0, WAVE_BG);
        for hz in [100.0f32, 1000.0, 10000.0] {
            let x = rect.left() + (hz / 20.0).log10() / 1000f32.log10() * rect.width();
            pt.line_segment([pos2(x, rect.top()), pos2(x, rect.bottom())], stk(1.0, GRID));
        }
        let ydb = |db: f32| rect.top() + (1.0 - ((db + 36.0) / 54.0).clamp(0.0, 1.0)) * rect.height();
        pt.line_segment([pos2(rect.left(), ydb(0.0)), pos2(rect.right(), ydb(0.0))], stk(1.0, GRID));
        let n = cache.1.len().max(2);
        let pts: Vec<Pos2> = cache.1.iter().enumerate().map(|(i, db)| pos2(rect.left() + i as f32 / (n - 1) as f32 * rect.width(), ydb(*db))).collect();
        pt.add(Shape::line(pts, stk(1.8, if f.on { ACCENT } else { DIM })));
        let cut = (f.cutoff.max(8.0).ln() - 8f32.ln()) / (22000f32 / 8.0).ln();
        let live = (cut + mod_offset(p, st, Dst::FilCutoff(j8))).clamp(0.0, 1.0);
        let hz = 8.0 * (22000f32 / 8.0).powf(live);
        let x = rect.left() + ((hz / 20.0).max(1.0).log10() / 1000f32.log10()).clamp(0.0, 1.0) * rect.width();
        pt.line_segment([pos2(x, rect.top()), pos2(x, rect.bottom())], stk(1.0, MODC.linear_multiply(0.6)));
    }
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        ch |= kd(ui, p, st, Dst::FilCutoff(j8), "CUTOFF");
        ch |= kd(ui, p, st, Dst::FilReso(j8), "RES");
        ch |= kd(ui, p, st, Dst::FilDrive(j8), "DRIVE");
        ch |= kd(ui, p, st, Dst::FilVar(j8), "VAR");
        ch |= kd(ui, p, st, Dst::FilMix(j8), "MIX");
        ch |= kd(ui, p, st, Dst::FilPan(j8), "PAN");
        let info = Info::new("Key tracking", 0.0, 1.0, 0.0, Curve::Lin, Unit::Pct);
        ch |= kr(ui, ("fkt", j), &mut p.filters[j].keytrack, &info, "KEY TRK");
    });
    ch
}

fn env_panel(ui: &mut Ui, p: &mut Patch, st: &Status, tab: &mut usize) -> bool {
    let mut ch = false;
    ui.horizontal(|ui| {
        for k in 0..NUM_ENVS {
            if ui.selectable_label(*tab == k, RichText::new(format!("ENV {}", k + 1)).size(11.0).strong()).clicked() {
                *tab = k;
            }
        }
        ui.add_space(6.0);
        chip(ui, ModSource::Env(*tab as u8), &format!("ENV {}", *tab + 1));
    });
    let k = *tab;
    let k8 = k as u8;
    {
        let e = p.envs[k].clone();
        let (rect, _) = ui.allocate_exact_size(vec2(316.0, 70.0), Sense::hover());
        let pt = ui.painter_at(rect);
        pt.rect_filled(rect, 3.0, WAVE_BG);
        let tw = |t: f32| t.max(0.0).powf(0.4) + 0.04;
        let (wa, wh, wd, ws, wr) = (tw(e.attack), if e.hold > 0.0 { tw(e.hold) } else { 0.0 }, tw(e.decay), 0.5, tw(e.release));
        let total = wa + wh + wd + ws + wr;
        let sx = (rect.width() - 8.0) / total;
        let y = |v: f32| rect.bottom() - 4.0 - v * (rect.height() - 8.0);
        let mut pts = vec![];
        let mut x = rect.left() + 4.0;
        for i in 0..=24 {
            let t = i as f32 / 24.0;
            pts.push(pos2(x + t * wa * sx, y(shape(t, e.curve_a))));
        }
        x += wa * sx;
        if wh > 0.0 {
            pts.push(pos2(x + wh * sx, y(1.0)));
            x += wh * sx;
        }
        for i in 0..=24 {
            let t = i as f32 / 24.0;
            pts.push(pos2(x + t * wd * sx, y(e.sustain + (1.0 - e.sustain) * (1.0 - shape(t, e.curve_d)))));
        }
        x += wd * sx;
        pts.push(pos2(x + ws * sx, y(e.sustain)));
        x += ws * sx;
        for i in 0..=24 {
            let t = i as f32 / 24.0;
            pts.push(pos2(x + t * wr * sx, y(e.sustain * (1.0 - shape(t, e.curve_r)))));
        }
        for q in pts.iter().step_by(2) {
            pt.line_segment([*q, pos2(q.x, y(0.0))], stk(1.0, ACCENT.linear_multiply(0.15)));
        }
        pt.add(Shape::line(pts, stk(2.0, ACCENT)));
        let lv = st.src[k];
        pt.line_segment([pos2(rect.right() - 10.0, y(lv)), pos2(rect.right() - 3.0, y(lv))], stk(3.0, MODC));
    }
    ui.horizontal(|ui| {
        ch |= kd(ui, p, st, Dst::EnvAttack(k8), "ATTACK");
        let info = Info::new("Hold", 0.0, 32.0, 0.0, Curve::Pow(5.0), Unit::Sec);
        ch |= kr(ui, ("hold", k), &mut p.envs[k].hold, &info, "HOLD");
        ch |= kd(ui, p, st, Dst::EnvDecay(k8), "DECAY");
        ch |= kd(ui, p, st, Dst::EnvSustain(k8), "SUSTAIN");
        ch |= kd(ui, p, st, Dst::EnvRelease(k8), "RELEASE");
    });
    ui.horizontal(|ui| {
        let info = Info::new("Curve", -1.0, 1.0, 0.0, Curve::Lin, Unit::Pct);
        ch |= kr(ui, ("ca", k), &mut p.envs[k].curve_a, &info, "A CURVE");
        let info = Info::new("Curve", -1.0, 1.0, -0.2, Curve::Lin, Unit::Pct);
        ch |= kr(ui, ("cd", k), &mut p.envs[k].curve_d, &info, "D CURVE");
        ch |= kr(ui, ("cr", k), &mut p.envs[k].curve_r, &info, "R CURVE");
        if k == 0 {
            ui.label(RichText::new("ENV 1 shapes the volume\nof every note.").size(10.0).color(DIM));
        }
    });
    ch
}

fn lfo_value(l: &LfoParams, x: f32) -> f32 {
    match l.shape {
        LfoShape::Custom => eval_points(&l.points, x),
        LfoShape::SampleHold | LfoShape::SmoothRandom => {
            let steps = 8.0;
            let c = (x * steps).floor().min(steps - 1.0);
            Lfo::shape_value(l, x * steps - c, c as u32, 99)
        }
        _ => Lfo::shape_value(l, x, 0, 99),
    }
}

fn lfo_editor(ui: &mut Ui, l: &mut LfoParams, phase: f32, drag: &mut Option<usize>, size: Vec2) -> bool {
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click_and_drag());
    let pt = ui.painter_at(rect);
    pt.rect_filled(rect, 3.0, WAVE_BG);
    for i in 1..8 {
        let x = rect.left() + rect.width() * i as f32 / 8.0;
        pt.line_segment([pos2(x, rect.top()), pos2(x, rect.bottom())], stk(1.0, GRID));
    }
    for i in 1..4 {
        let y = rect.top() + rect.height() * i as f32 / 4.0;
        pt.line_segment([pos2(rect.left(), y), pos2(rect.right(), y)], stk(1.0, GRID));
    }
    let inner = rect.shrink2(vec2(5.0, 6.0));
    let to_s = |x: f32, y: f32| pos2(inner.left() + x * inner.width(), inner.bottom() - y * inner.height());
    let from_s = |q: Pos2| (((q.x - inner.left()) / inner.width()).clamp(0.0, 1.0), ((inner.bottom() - q.y) / inner.height()).clamp(0.0, 1.0));
    let pts: Vec<Pos2> = (0..=200)
        .map(|i| {
            let x = i as f32 / 200.0;
            to_s(x, lfo_value(l, x))
        })
        .collect();
    for q in pts.iter().step_by(3) {
        pt.line_segment([*q, pos2(q.x, inner.bottom())], stk(1.0, ACCENT.linear_multiply(0.14)));
    }
    pt.add(Shape::line(pts, stk(2.0, ACCENT)));
    let custom = l.shape == LfoShape::Custom;
    let mut ch = false;
    if custom {
        for w in l.points.windows(2) {
            let mx = (w[0].x + w[1].x) * 0.5;
            pt.circle_stroke(to_s(mx, eval_points(&l.points, mx)), 3.0, stk(1.2, LIGHT));
        }
        for q in &l.points {
            pt.circle_filled(to_s(q.x, q.y), 4.0, TEXT);
        }
        let near = |pos: Pos2, l: &LfoParams| -> Option<usize> {
            l.points
                .iter()
                .enumerate()
                .map(|(i, q)| (i, to_s(q.x, q.y).distance(pos)))
                .filter(|(_, d)| *d < 12.0)
                .min_by(|a, b| a.1.total_cmp(&b.1))
                .map(|(i, _)| i)
        };
        let near_curve = |pos: Pos2, l: &LfoParams| -> Option<usize> {
            (1..l.points.len())
                .map(|i| {
                    let mx = (l.points[i - 1].x + l.points[i].x) * 0.5;
                    (i, to_s(mx, eval_points(&l.points, mx)).distance(pos))
                })
                .filter(|(_, d)| *d < 10.0)
                .min_by(|a, b| a.1.total_cmp(&b.1))
                .map(|(i, _)| i)
        };
        if resp.drag_started() {
            if let Some(pos) = resp.interact_pointer_pos() {
                *drag = near(pos, l).or_else(|| near_curve(pos, l).map(|i| i + 1000));
            }
        }
        if resp.dragged() {
            if let (Some(d), Some(pos)) = (*drag, resp.interact_pointer_pos()) {
                if d < 1000 {
                    let (x, y) = from_s(pos);
                    let n = l.points.len();
                    if d < n {
                        let x = if d == 0 {
                            0.0
                        } else if d == n - 1 {
                            1.0
                        } else {
                            x.clamp(l.points[d - 1].x + 0.002, l.points[d + 1].x - 0.002)
                        };
                        l.points[d].x = x;
                        l.points[d].y = y;
                    }
                } else {
                    let i = d - 1000;
                    if i < l.points.len() {
                        l.points[i].curve = (l.points[i].curve + resp.drag_delta().y / 70.0).clamp(-1.0, 1.0);
                    }
                }
                ch = true;
            }
        }
        if resp.drag_stopped() {
            *drag = None;
        }
        if resp.double_clicked() {
            if let Some(pos) = resp.interact_pointer_pos() {
                if near(pos, l).is_none() {
                    let (x, y) = from_s(pos);
                    let at = l.points.iter().position(|q| q.x > x).unwrap_or(l.points.len());
                    if at > 0 && at < l.points.len() {
                        l.points.insert(at, LfoPoint { x, y, curve: 0.0 });
                        ch = true;
                    }
                }
            }
        }
        if resp.secondary_clicked() {
            if let Some(pos) = resp.interact_pointer_pos() {
                if let Some(i) = near(pos, l) {
                    if i > 0 && i + 1 < l.points.len() {
                        l.points.remove(i);
                        ch = true;
                    }
                }
            }
        }
    }
    let ph = phase.clamp(0.0, 1.0);
    let x = to_s(ph, 0.0).x;
    pt.line_segment([pos2(x, rect.top()), pos2(x, rect.bottom())], stk(1.0, Color32::from_rgb(0x55, 0x57, 0x5c)));
    pt.circle_filled(to_s(ph, lfo_value(l, ph)), 3.5, LIGHT);
    let _ = resp.on_hover_text(if custom {
        "Drag points to move them, drag the small circles to bend a line,\ndouble-click to add a point, right-click a point to delete it."
    } else {
        "Pick \"Drawn\" as the shape to draw your own."
    });
    ch
}

fn lfo_panel(ui: &mut Ui, p: &mut Patch, st: &Status, tab: &mut usize, drag: &mut Option<usize>) -> bool {
    let mut ch = false;
    ui.horizontal(|ui| {
        ui.label(RichText::new("LFO").size(11.0).strong().color(DIM));
        for l in 0..NUM_LFOS {
            if ui.selectable_label(*tab == l, RichText::new(format!("{}", l + 1)).size(11.0).strong()).clicked() {
                *tab = l;
            }
        }
        ui.add_space(6.0);
        chip(ui, ModSource::Lfo(*tab as u8), &format!("LFO {}", *tab + 1));
    });
    let l = *tab;
    let l8 = l as u8;
    ui.horizontal_top(|ui| {
        let phase = st.lfo_phase[l];
        ch |= lfo_editor(ui, &mut p.lfos[l], phase, drag, vec2(296.0, 116.0));
        ui.vertical(|ui| {
            ch |= combo(ui, ("lfoshape", l), 108.0, &mut p.lfos[l].shape, &LFO_SHAPES);
            ui.horizontal(|ui| {
                for (m, n) in [(LfoMode::Trig, "TRIG"), (LfoMode::Env, "ENV"), (LfoMode::Free, "FREE")] {
                    let mut on = p.lfos[l].mode == m;
                    if tog(ui, &mut on, n) {
                        p.lfos[l].mode = m;
                        ch = true;
                    }
                }
            });
            ui.horizontal(|ui| {
                ch |= tog(ui, &mut p.lfos[l].sync, "BPM");
                if p.lfos[l].sync {
                    ch |= combo_idx(ui, ("lfodiv", l), 62.0, &mut p.lfos[l].sync_div, &SYNC_DIVS.map(|d| d.0));
                }
            });
            if ui.small_button("Reset shape").clicked() {
                p.lfos[l].points = default_lfo_points();
                p.lfos[l].shape = LfoShape::Custom;
                ch = true;
            }
        });
    });
    ui.horizontal(|ui| {
        if p.lfos[l].sync {
            let div = SYNC_DIVS[p.lfos[l].sync_div.min(SYNC_DIVS.len() - 1)].0;
            let (rect, _) = ui.allocate_exact_size(vec2(KW, KH), Sense::hover());
            ui.painter().text(rect.center() - vec2(0.0, 6.0), Align2::CENTER_CENTER, div, FontId::proportional(13.0), ACCENT);
            ui.painter().text(pos2(rect.center().x, rect.bottom() - 7.0), Align2::CENTER_CENTER, "RATE", FontId::proportional(10.0), DIM);
        } else {
            ch |= kd(ui, p, st, Dst::LfoRate(l8), "RATE");
        }
        let info = Info::new("Rise", 0.0, 4.0, 0.0, Curve::Pow(2.0), Unit::Sec);
        ch |= kr(ui, ("rise", l), &mut p.lfos[l].rise, &info, "RISE");
        let info = Info::new("Delay", 0.0, 4.0, 0.0, Curve::Pow(2.0), Unit::Sec);
        ch |= kr(ui, ("ldly", l), &mut p.lfos[l].delay, &info, "DELAY");
        let info = Info::new("Smooth", 0.0, 1.0, 0.0, Curve::Lin, Unit::Pct);
        ch |= kr(ui, ("smooth", l), &mut p.lfos[l].smooth, &info, "SMOOTH");
        let info = Info::new("Start phase", 0.0, 1.0, 0.0, Curve::Lin, Unit::Pct);
        ch |= kr(ui, ("lph", l), &mut p.lfos[l].phase, &info, "PHASE");
        let used = p.routes.iter().filter(|r| r.src == ModSource::Lfo(l8)).count();
        ui.label(RichText::new(format!("{used} target(s)")).size(10.0).color(DIM));
    });
    ch
}

fn macro_panel(ui: &mut Ui, p: &mut Patch) -> bool {
    let mut ch = false;
    title(ui, "MACROS");
    for row in 0..2 {
        ui.horizontal(|ui| {
            for c in 0..4 {
                let m = row * 4 + c;
                ui.vertical(|ui| {
                    ui.set_width(54.0);
                    let info = Info::new("Macro", 0.0, 1.0, 0.0, Curve::Lin, Unit::Pct);
                    let short: String = p.macro_names[m].chars().take(8).collect();
                    ch |= kr(ui, ("mac", m), &mut p.macros[m], &info, &short.to_uppercase());
                    chip(ui, ModSource::Macro(m as u8), &format!("M{}", m + 1));
                });
            }
        });
    }
    ui.label(RichText::new("Drag M1..M8 onto knobs.").size(10.0).color(DIM));
    ch
}

fn voicing_panel(ui: &mut Ui, p: &mut Patch, st: &Status) -> bool {
    let mut ch = false;
    title(ui, "VOICING");
    ui.horizontal(|ui| {
        ch |= tog(ui, &mut p.global.mono, "MONO");
        ch |= tog(ui, &mut p.global.legato, "LEGATO");
    });
    ui.horizontal(|ui| {
        ch |= dv(ui, &mut p.global.polyphony, 1u32, 32u32, "VOICES");
        ch |= kd(ui, p, st, Dst::Porta, "GLIDE");
        ch |= tog(ui, &mut p.global.porta_always, "ALW");
    });
    let mut serial = p.global.filter_routing == FilterRouting::Serial;
    let label = if serial { "FILTERS: SERIAL" } else { "FILTERS: PARALLEL" };
    if tog(ui, &mut serial, label) {
        p.global.filter_routing = if serial { FilterRouting::Serial } else { FilterRouting::Parallel };
        ch = true;
    }
    for row in [[ModSource::Velocity, ModSource::Note, ModSource::ModWheel], [ModSource::Aftertouch, ModSource::PitchBend, ModSource::Random]] {
        ui.horizontal(|ui| {
            for s in row {
                chip(ui, s, &short_src(s));
            }
        });
    }
    let (rect, _) = ui.allocate_exact_size(vec2(158.0, 36.0), Sense::hover());
    let pt = ui.painter_at(rect);
    pt.rect_filled(rect, 3.0, WAVE_BG);
    let n = st.scope.len().max(2);
    let pts: Vec<Pos2> = st
        .scope
        .iter()
        .enumerate()
        .map(|(i, v)| pos2(rect.left() + i as f32 / (n - 1) as f32 * rect.width(), rect.center().y - v.clamp(-1.0, 1.0) * rect.height() * 0.45))
        .collect();
    pt.add(Shape::line(pts, stk(1.0, MODC)));
    ch
}

fn fx_module_ui(ui: &mut Ui, p: &mut Patch, st: &Status, s: usize) -> bool {
    let mut ch = false;
    let kind = p.fx[s].kind;
    let defs = kind.params();
    ui.horizontal_top(|ui| {
        // name and power
        ui.allocate_ui_with_layout(vec2(140.0, 64.0), Layout::top_down(Align::Min), |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new(format!("{:02}", s + 1)).monospace().size(9.5).color(Color32::from_rgb(0x5d, 0x5d, 0x5a)));
                ui.label(RichText::new(kind.name().to_uppercase()).size(13.0).strong().color(if p.fx[s].on { TEXT } else { DIM }));
            });
            let on = p.fx[s].on;
            if led_button(ui, on, if on { "ON" } else { "OFF" }, 58.0, 26.0, LED).clicked() {
                p.fx[s].on = !on;
                ch = true;
            }
            if !on {
                ui.label(RichText::new("bypassed").size(9.0).color(Color32::from_rgb(0x5d, 0x5d, 0x5a)));
            }
        });
        let (r, _) = ui.allocate_exact_size(vec2(1.0, 64.0), Sense::hover());
        ui.painter().line_segment([r.center_top(), r.center_bottom()], stk(1.0, Color32::from_rgb(0x2d, 0x2f, 0x33)));
        ui.add_space(8.0);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(22.0, 6.0);
            for (pi, info) in defs.iter().enumerate() {
                match info.unit {
                    Unit::Choice(c) => {
                        ui.vertical(|ui| {
                            ui.spacing_mut().item_spacing.y = 4.0;
                            ui.add_space(1.0);
                            ui.label(RichText::new(info.name.to_uppercase()).size(8.0).strong().color(DIM));
                            let mut idx = p.fx[s].get(pi).round().max(0.0) as usize;
                            if combo_idx(ui, ("fxc", s, pi), 82.0, &mut idx, c) {
                                p.fx[s].p[pi] = idx as f32;
                                ch = true;
                            }
                        });
                    }
                    Unit::Bool => {
                        ui.vertical(|ui| {
                            ui.spacing_mut().item_spacing.y = 4.0;
                            ui.add_space(1.0);
                            ui.label(RichText::new(info.name.to_uppercase()).size(8.0).strong().color(DIM));
                            let b = p.fx[s].get(pi) > 0.5;
                            if led_button(ui, b, if b { "ON" } else { "OFF" }, 60.0, 24.0, ACCENT).clicked() {
                                p.fx[s].p[pi] = if b { 0.0 } else { 1.0 };
                                ch = true;
                            }
                        });
                    }
                    _ => {
                        ch |= kd(ui, p, st, Dst::Fx(s as u8, pi as u8), &info.name.to_uppercase());
                    }
                }
            }
        });
    });
    ch
}

/// Move (-1 up, +1 down) or remove (0) an effect, keeping modulation pointing at the right module.
fn fx_rack_action(p: &mut Patch, s: usize, a: i32) {
    let n = p.fx.len();
    if a == 0 {
        p.fx.remove(s);
        p.routes.retain(|r| !matches!(r.dst, Dst::Fx(x, _) if x as usize == s));
        for r in &mut p.routes {
            if let Dst::Fx(x, k) = r.dst {
                if x as usize > s {
                    r.dst = Dst::Fx(x - 1, k);
                }
            }
        }
        return;
    }
    let t = s as i32 + a;
    if t < 0 || t as usize >= n {
        return;
    }
    let t = t as usize;
    p.fx.swap(s, t);
    for r in &mut p.routes {
        if let Dst::Fx(x, k) = r.dst {
            if x as usize == s {
                r.dst = Dst::Fx(t as u8, k);
            } else if x as usize == t {
                r.dst = Dst::Fx(s as u8, k);
            }
        }
    }
}

fn dst_groups(p: &Patch) -> Vec<(String, Vec<(Dst, String)>)> {
    let mut g: Vec<(String, Vec<(Dst, String)>)> = vec![];
    let mut push = |name: &str, list: Vec<Dst>| {
        g.push((name.to_string(), list.into_iter().map(|d| (d, p.info(d).name)).collect()));
    };
    for i in 0..NUM_OSC as u8 {
        push(
            &format!("Osc {}", ["A", "B", "C"][i as usize]),
            vec![
                Dst::OscLevel(i), Dst::OscPan(i), Dst::OscWtPos(i), Dst::OscPitch(i), Dst::OscFine(i), Dst::OscDetune(i),
                Dst::OscBlend(i), Dst::OscWidth(i), Dst::OscPhase(i), Dst::OscWarp1(i), Dst::OscWarp2(i),
            ],
        );
    }
    push("Noise / Sub", vec![Dst::NoiseLevel, Dst::NoisePan, Dst::NoisePitch, Dst::SubLevel, Dst::SubPan]);
    for j in 0..NUM_FILTERS as u8 {
        push(&format!("Filter {}", j + 1), vec![Dst::FilCutoff(j), Dst::FilReso(j), Dst::FilDrive(j), Dst::FilVar(j), Dst::FilMix(j), Dst::FilPan(j)]);
    }
    push("Envelopes", (0..NUM_ENVS as u8).flat_map(|k| [Dst::EnvAttack(k), Dst::EnvDecay(k), Dst::EnvSustain(k), Dst::EnvRelease(k)]).collect());
    push("LFO rates", (0..NUM_LFOS as u8).map(Dst::LfoRate).collect());
    push("Global", vec![Dst::Master, Dst::Porta]);
    let mut fx = vec![];
    for (s, m) in p.fx.iter().enumerate() {
        for (pi, info) in m.kind.params().iter().enumerate() {
            if !matches!(info.unit, Unit::Choice(_) | Unit::Bool) {
                fx.push(Dst::Fx(s as u8, pi as u8));
            }
        }
    }
    if !fx.is_empty() {
        push("Effects", fx);
    }
    g
}
