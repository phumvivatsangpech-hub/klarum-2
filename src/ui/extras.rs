//! Preset packs (install, list, remove, make), which panels the OSC page shows, and the
//! live chord display.
use super::*;
use crate::chord::{self, Chord};
use serde::{Deserialize, Serialize};

/// Screen choices kept between runs (in "view.json").
#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct ViewPrefs {
    /// The OSC page's bottom row (envelopes, LFOs, macros, voicing) is folded away.
    pub bottom_collapsed: bool,
    pub show_env: bool,
    pub show_lfo: bool,
    pub show_macros: bool,
    pub show_voicing: bool,
    pub show_chord: bool,
}

impl Default for ViewPrefs {
    fn default() -> Self {
        ViewPrefs { bottom_collapsed: false, show_env: true, show_lfo: true, show_macros: true, show_voicing: true, show_chord: true }
    }
}

#[derive(Default)]
pub struct Extras {
    pub view: ViewPrefs,
    packs: Vec<packs::PackInfo>,
    packs_loaded: bool,
    confirm_remove: Option<String>,
    pack_note: String,
    making_pack: Option<String>,
    /// The chord shown, and when its notes were let go (it stays a moment, dimmed).
    chord: Option<Chord>,
    /// Keys the chord was last worked out for (it's only redone when they change).
    chord_keys: Vec<u8>,
    released_at: Option<f64>,
}

fn view_file(root: &std::path::Path) -> PathBuf {
    root.join("view.json")
}

impl Extras {
    pub fn load(root: Option<&std::path::Path>) -> Extras {
        let view = root
            .and_then(|r| std::fs::read_to_string(view_file(r)).ok())
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default();
        Extras { view, ..Default::default() }
    }
}

impl SynthApp {
    fn save_view(&self) {
        if let Some(r) = &self.user_root {
            if let Ok(t) = serde_json::to_string_pretty(&self.extras.view) {
                let _ = std::fs::write(view_file(r), t);
            }
        }
    }

    // ------------------------------------------------------------ OSC page bottom row

    /// The OSC page's bottom row, with a bar to fold it away.
    pub(super) fn osc_bottom_row(&mut self, ui: &mut Ui, st: &Status) -> bool {
        let mut ch = false;
        let v = self.extras.view.clone();
        let label = if v.bottom_collapsed { "[+]  ENV  ·  LFO  ·  MACROS  ·  VOICING" } else { "[–]  ENV  ·  LFO  ·  MACROS  ·  VOICING" };
        let b = egui::Button::new(RichText::new(label).size(10.5).strong().color(DIM)).fill(PANEL).min_size(vec2(ui.available_width().min(1228.0), 16.0));
        if ui.add(b).on_hover_text("Fold or unfold this row. Choose which panels it shows in GLOBAL.").clicked() {
            self.extras.view.bottom_collapsed = !v.bottom_collapsed;
            self.save_view();
        }
        if v.bottom_collapsed {
            return false;
        }
        ui.horizontal_top(|ui| {
            if v.show_env {
                ch |= panel(ui, vec2(330.0, 232.0), |ui| env_panel(ui, &mut self.patch, st, &mut self.env_tab));
            }
            if v.show_lfo {
                let drag = &mut self.lfo_drag;
                ch |= panel(ui, vec2(462.0, 232.0), |ui| lfo_panel(ui, &mut self.patch, st, &mut self.lfo_tab, drag));
            }
            if v.show_macros {
                ch |= panel(ui, vec2(246.0, 232.0), |ui| macro_panel(ui, &mut self.patch));
            }
            if v.show_voicing {
                ch |= panel(ui, vec2(172.0, 232.0), |ui| voicing_panel(ui, &mut self.patch, st));
            }
        });
        ch
    }

    /// Settings in GLOBAL: which panels the OSC page shows.
    pub(super) fn view_settings(&mut self, ui: &mut Ui) {
        title(ui, "OSC PAGE BOTTOM ROW");
        let v = &mut self.extras.view;
        let mut ch = false;
        let mut shown = !v.bottom_collapsed;
        ch |= led_toggle(ui, &mut shown, "SHOW THE BOTTOM ROW", 0.0, 26.0);
        v.bottom_collapsed = !shown;
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            ch |= tog(ui, &mut v.show_env, " Envelopes ");
            ch |= tog(ui, &mut v.show_lfo, " LFOs ");
            ch |= tog(ui, &mut v.show_macros, " Macros ");
            ch |= tog(ui, &mut v.show_voicing, " Voicing ");
        });
        ch |= led_toggle(ui, &mut v.show_chord, "SHOW THE CHORD BEING PLAYED", 0.0, 26.0);
        if ch {
            self.save_view();
        }
    }

    // ------------------------------------------------------------ chord display

    /// Recognise the chord from every note held (screen, computer keys and MIDI).
    pub(super) fn update_chord(&mut self) {
        let keys = *self.shared.keys.lock().unwrap_or_else(|e| e.into_inner());
        let held: Vec<u8> = (0..128u8).filter(|n| keys[*n as usize]).collect();
        let now = self.frame as f64 / 60.0;
        if held == self.extras.chord_keys && !held.is_empty() {
            return;
        }
        self.extras.chord_keys = held.clone();
        match chord::detect(&held) {
            Some(c) => {
                self.extras.chord = Some(c);
                self.extras.released_at = None;
            }
            None => {
                if self.extras.chord.is_some() && self.extras.released_at.is_none() {
                    self.extras.released_at = Some(now);
                }
                // keep the last chord a little while after letting go
                if self.extras.released_at.map(|t| now - t > 2.5).unwrap_or(false) {
                    self.extras.chord = None;
                    self.extras.released_at = None;
                }
            }
        }
    }

    /// Small chord readout (transport bar).
    /// The chord being played, in a read-out at the right of the transport row.
    pub(super) fn chord_small(&self, ui: &mut Ui) {
        if !self.extras.view.show_chord || self.tab == Tab::Play {
            return;
        }
        let (name, notes, col) = match &self.extras.chord {
            Some(c) => (c.name.clone(), c.full.clone(), if self.extras.released_at.is_some() { DIM } else { Color32::from_rgb(0xef, 0xe9, 0xda) }),
            None => ("-".to_string(), String::new(), DIM),
        };
        let (r, _) = ui.allocate_exact_size(vec2(240.0, 32.0), Sense::hover());
        let p = ui.painter();
        p.rect_filled(r, 2.0, FIELD);
        p.rect_stroke(r, 2.0, stk(1.0, Color32::from_rgb(0x2a, 0x2c, 0x30)), StrokeKind::Inside);
        p.text(r.left_top() + vec2(7.0, 4.0), Align2::LEFT_TOP, "CHORD", FontId::proportional(7.5), DIM);
        p.text(pos2(r.left() + 7.0, r.bottom() - 3.0), Align2::LEFT_BOTTOM, name, FontId::proportional(14.0), col);
        let g = p.layout_no_wrap(notes, FontId::monospace(9.5), DIM);
        p.with_clip_rect(r.shrink(2.0)).galley(pos2(r.left() + 84.0, r.center().y - g.size().y / 2.0 + 2.0), g, DIM);
    }

    /// Big chord readout (PLAY page).
    pub(super) fn chord_big(&self, ui: &mut Ui) {
        if !self.extras.view.show_chord {
            return;
        }
        Frame::new().fill(FIELD).stroke(stk(1.0, Color32::from_rgb(0x2d, 0x2f, 0x33))).corner_radius(2.0).inner_margin(Margin::symmetric(10, 3)).show(ui, |ui| {
            ui.set_min_width(200.0);
            ui.spacing_mut().item_spacing.y = 0.0;
            ui.label(RichText::new("CHORD").size(7.5).strong().color(DIM));
            match &self.extras.chord {
                Some(c) => {
                    let col = if self.extras.released_at.is_some() { DIM } else { Color32::from_rgb(0xef, 0xe9, 0xda) };
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(&c.name).size(20.0).strong().color(col));
                        ui.vertical(|ui| {
                            ui.spacing_mut().item_spacing.y = 0.0;
                            if !c.full.is_empty() {
                                ui.label(RichText::new(&c.full).size(9.5).color(TEXT));
                            }
                            ui.label(RichText::new(&c.notes).monospace().size(9.0).color(DIM));
                        });
                    });
                    if !c.others.is_empty() {
                        ui.label(RichText::new(format!("or: {}", c.others.join(", "))).size(8.5).color(DIM));
                    }
                }
                None => {
                    ui.label(RichText::new("-").size(20.0).color(DIM));
                    ui.label(RichText::new("play some notes").size(9.0).color(DIM));
                }
            }
        });
    }

    // ------------------------------------------------------------ preset packs

    fn refresh_packs(&mut self) {
        self.extras.packs = self.user_root.as_deref().map(packs::list).unwrap_or_default();
        self.extras.packs_loaded = true;
    }

    /// Install one pack file or folder, then list its presets.
    pub(super) fn install_pack(&mut self, src: &std::path::Path) {
        let Some(root) = self.user_root.clone() else {
            self.extras.pack_note = "No folder to install packs into.".into();
            return;
        };
        let tables = root.join("Wavetables");
        let note = match packs::install(&root, src, Some(&tables)) {
            Ok(r) => {
                let mut parts = vec![];
                if r.serum_presets > 0 {
                    parts.push(format!("{} presets of the original synth", r.serum_presets));
                }
                if r.klarum_presets > 0 {
                    parts.push(format!("{} Klarum presets", r.klarum_presets));
                }
                if r.tables > 0 {
                    parts.push(format!("{} wavetables", r.tables));
                }
                format!("Installed \"{}\": {}. Find them in the preset menu under {} > {}.", r.name, parts.join(", "), packs::PACKS, r.name)
            }
            Err(e) => format!("Could not install {}: {e}", src.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default()),
        };
        self.table_names = self.shared.bank.names();
        let folder = self.import_folder.clone();
        self.import_library(&folder);
        self.refresh_packs();
        self.extras.pack_note = note.clone();
        self.message = note;
    }

    /// Pack files copied in by the phone's file picker wait in Import/PackFiles.
    /// Returns what happened ("" when there was nothing to install).
    pub(super) fn install_pending_packs(&mut self) -> String {
        let Some(root) = self.user_root.clone() else { return String::new() };
        let pending = root.join("Import").join("PackFiles");
        let Ok(rd) = std::fs::read_dir(&pending) else { return String::new() };
        let files: Vec<PathBuf> = rd.filter_map(|e| e.ok()).map(|e| e.path()).filter(|p| p.is_file()).collect();
        let mut notes = vec![];
        for f in files {
            self.install_pack(&f);
            notes.push(self.extras.pack_note.clone());
            let _ = std::fs::remove_file(&f);
        }
        if notes.is_empty() {
            return String::new();
        }
        self.extras.pack_note = notes.join(" ");
        self.message = self.extras.pack_note.clone();
        self.extras.pack_note.clone()
    }

    fn pick_pack_file(&mut self) {
        #[cfg(not(target_os = "android"))]
        if let Some(files) = rfd::FileDialog::new()
            .add_filter("Preset packs", &["zip", "SerumPack", packs::KLARUM_EXT, "fxp"])
            .pick_files()
        {
            for f in files {
                self.install_pack(&f);
            }
        }
        #[cfg(target_os = "android")]
        match crate::android::call_checked("pickPresetFiles") {
            Ok(_) => self.extras.pack_note = "Opening the file picker... pick a .zip, .SerumPack or .klarumpack file.".into(),
            Err(e) => self.extras.pack_note = format!("Could not open the file picker: {e}"),
        }
    }

    /// Make a pack of the person's own presets, to share with other Klarum users.
    fn make_pack(&mut self, name: &str) {
        let Some(root) = self.user_root.clone() else { return };
        let mine: Vec<Patch> = presets::load_user(&root).into_iter().map(|(_, p)| p).collect();
        if mine.is_empty() {
            self.extras.pack_note = "You have no saved presets yet (press SAVE on a sound first).".into();
            return;
        }
        let name = crate::record::safe_file_name(name);
        let dir = crate::export::dir(&root);
        let _ = std::fs::create_dir_all(&dir);
        let out = crate::record::unique_path(&dir, &name, &format!(".{}", packs::KLARUM_EXT));
        match packs::make_pack(&out, &name, &mine, Some(&root.join("Wavetables"))) {
            Ok(n) => {
                self.extras.pack_note = format!("Made {} with {n} presets (in the FILES page's exported files).", out.display());
                #[cfg(target_os = "android")]
                {
                    let p = out.to_string_lossy().to_string();
                    let fname = out.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                    if let Some(w) = crate::android::call_strings("saveToDownloads", &[&p, &fname, "application/zip"]) {
                        if !w.starts_with("error:") {
                            self.extras.pack_note = format!("Made the pack with {n} presets: {w}");
                        }
                    }
                }
                #[cfg(not(target_os = "android"))]
                if let Some(dst) = rfd::FileDialog::new()
                    .set_file_name(out.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default())
                    .add_filter("Klarum pack", &[packs::KLARUM_EXT])
                    .save_file()
                {
                    if std::fs::copy(&out, &dst).is_ok() {
                        self.extras.pack_note = format!("Saved the pack with {n} presets to {}.", dst.display());
                    }
                }
            }
            Err(e) => self.extras.pack_note = format!("Could not make the pack: {e}"),
        }
    }

    /// The preset packs part of the library page.
    pub(super) fn packs_section(&mut self, ui: &mut Ui) {
        if !self.extras.packs_loaded {
            self.refresh_packs();
        }
        let big = |t: &str| egui::Button::new(RichText::new(t).size(14.0)).min_size(vec2(230.0, 38.0));
        ui.add_space(12.0);
        ui.separator();
        ui.label(RichText::new("Preset packs").strong());
        ui.label(
            RichText::new("Install packs from a .zip, a .SerumPack, a Klarum pack (.klarumpack) or a folder. Their presets appear in the preset menu under Packs.")
                .size(12.0)
                .color(DIM),
        );
        ui.horizontal_wrapped(|ui| {
            if ui.add(big("Install pack file...")).clicked() {
                self.pick_pack_file();
            }
            #[cfg(not(target_os = "android"))]
            if ui.add(big("Install pack folder...")).clicked() {
                if let Some(d) = rfd::FileDialog::new().pick_folder() {
                    self.install_pack(&d);
                }
            }
        });
        if !self.extras.pack_note.is_empty() {
            ui.label(RichText::new(&self.extras.pack_note).size(12.0).color(ACCENT));
        }
        ui.add_space(6.0);
        if self.extras.packs.is_empty() {
            ui.label(RichText::new("No packs installed.").size(12.0).color(DIM));
        } else {
            let mut remove = None;
            egui::Grid::new("packs").num_columns(3).striped(true).spacing(vec2(14.0, 6.0)).show(ui, |ui| {
                for p in &self.extras.packs {
                    ui.label(RichText::new(&p.name).strong());
                    ui.label(RichText::new(format!("{} presets", p.presets)).size(11.0).color(DIM));
                    if self.extras.confirm_remove.as_deref() == Some(p.name.as_str()) {
                        ui.horizontal(|ui| {
                            if ui.button(RichText::new("Remove?").color(Color32::from_rgb(0xf0, 0x55, 0x55))).clicked() {
                                remove = Some(p.name.clone());
                            }
                            if ui.small_button("No").clicked() {
                                self.extras.confirm_remove = None;
                            }
                        });
                    } else if ui.button("Remove").clicked() {
                        self.extras.confirm_remove = Some(p.name.clone());
                    }
                    ui.end_row();
                }
            });
            if let (Some(name), Some(root)) = (remove, self.user_root.clone()) {
                self.extras.pack_note = match packs::remove(&root, &name) {
                    Ok(()) => format!("Removed \"{name}\"."),
                    Err(e) => format!("Could not remove \"{name}\": {e}"),
                };
                self.extras.confirm_remove = None;
                let folder = self.import_folder.clone();
                self.import_library(&folder);
                self.refresh_packs();
            }
        }
        ui.add_space(8.0);
        ui.label(RichText::new("Share your own presets as a pack").size(12.0).color(DIM));
        ui.horizontal(|ui| {
            let name = self.extras.making_pack.get_or_insert_with(|| "My Klarum Pack".to_string());
            ui.add(egui::TextEdit::singleline(name).desired_width(200.0));
            if ui.add(egui::Button::new("Make pack").min_size(vec2(110.0, 30.0))).clicked() {
                let n = name.clone();
                self.make_pack(&n);
            }
        });
    }
}
