//! Link to the BlobTune app (note-by-note pitch editing), by files in Download/BlobTune:
//! "To BlobTune" writes the selected audio clip there as a WAV (and opens BlobTune on a phone);
//! "From BlobTune" lists the audio files in that folder (BlobTune saves its exports there on a
//! phone) to replace the selected clip with, or to add to a track.
use super::studio::{cache_entry, ClipRef};
use super::*;
use crate::audiofile;
use crate::project::{self, AudioClip, TrackKind};
use crate::record;
use std::path::Path;

const FOLDER: &str = "BlobTune";
#[cfg(target_os = "android")]
const BLOBTUNE_PACKAGE: &str = "com.blobtune.editor";
/// Names of the files Klarum wrote there (hidden from BlobTune's own file list).
const SENT_LIST: &str = ".klarum-sent.json";
/// Hand-off to BlobTune: the path of the file to open (BlobTune reads and deletes it).
const TO_BLOBTUNE: &str = ".open-in-blobtune";
/// Hand-off back: JSON {"file", "source"} written by BlobTune's "Send back to Klarum".
const TO_KLARUM: &str = ".back-to-klarum";
/// Which clip each sent file came from, so the edit can go back in its place.
const LINKS: &str = ".klarum-links.json";

#[derive(serde::Serialize, serde::Deserialize, Clone)]
struct SentLink {
    sent: String,
    project: String,
    track: u64,
    start: u32,
    clip: String,
}

#[derive(serde::Deserialize)]
struct BackMsg {
    file: PathBuf,
    #[serde(default)]
    source: Option<PathBuf>,
}

fn read_links(dir: &Path) -> Vec<SentLink> {
    std::fs::read_to_string(dir.join(LINKS)).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
}

#[derive(Default)]
pub struct BlobTuneLink {
    pub open: bool,
    /// A file BlobTune just sent back, and the clip it replaces (track index, clip index).
    pub(super) returned: Option<(PathBuf, Option<(usize, usize)>)>,
    /// Audio files in the folder, newest first: (path, modified, sent by Klarum).
    files: Vec<(PathBuf, std::time::SystemTime, bool)>,
}

/// Download/BlobTune on a phone, Downloads\BlobTune on a computer.
pub fn folder() -> Option<PathBuf> {
    #[cfg(target_os = "android")]
    {
        let root = crate::android::call_checked("storageRoot").unwrap_or_else(|_| "/storage/emulated/0".into());
        Some(PathBuf::from(root).join("Download").join(FOLDER))
    }
    #[cfg(not(target_os = "android"))]
    {
        let home = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME"))?;
        Some(PathBuf::from(home).join("Downloads").join(FOLDER))
    }
}

fn sent_names(dir: &Path) -> Vec<String> {
    std::fs::read_to_string(dir.join(SENT_LIST)).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
}

impl BlobTuneLink {
    pub fn refresh(&mut self) {
        self.files.clear();
        let Some(dir) = folder() else { return };
        let sent = sent_names(&dir);
        if let Ok(rd) = std::fs::read_dir(&dir) {
            for e in rd.filter_map(|e| e.ok()) {
                let p = e.path();
                let name = p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                if name.starts_with('.') || !p.is_file() || !audiofile::is_audio_file(&p) {
                    continue;
                }
                let t = e.metadata().and_then(|m| m.modified()).unwrap_or(std::time::UNIX_EPOCH);
                self.files.push((p, t, sent.contains(&name)));
            }
        }
        self.files.sort_by(|a, b| b.1.cmp(&a.1));
    }
}

fn age(t: std::time::SystemTime) -> String {
    let s = std::time::SystemTime::now().duration_since(t).map(|d| d.as_secs()).unwrap_or(0);
    if s < 90 {
        "just now".into()
    } else if s < 3600 {
        format!("{} min ago", s / 60)
    } else if s < 86400 {
        format!("{} h ago", s / 3600)
    } else {
        format!("{} days ago", s / 86400)
    }
}

impl SynthApp {
    /// Write the selected audio clip (only the part the clip plays) to Download/BlobTune and
    /// open BlobTune.
    pub(super) fn send_to_blobtune(&mut self) {
        let Some((ti, ClipRef::Audio(ci))) = self.studio.sel_clip else {
            self.message = "Pick an audio clip first.".into();
            return;
        };
        #[cfg(target_os = "android")]
        if !self.storage_access {
            let _ = crate::android::call_checked("askStorageAccess");
            self.message = "Allow Klarum 2 to use files (All files access), then press To BlobTune again.".into();
            return;
        }
        let Some(p) = &self.studio.proj else { return };
        let Some(c) = p.tracks.get(ti).and_then(|t| t.audio.get(ci)).cloned() else { return };
        let (Some(ad), Some(dir)) = (p.audio_dir(), folder()) else { return };
        let a = match audiofile::decode(&ad.join(&c.file)) {
            Ok(a) => a,
            Err(e) => {
                self.message = format!("Couldn't read the clip's audio: {e}");
                return;
            }
        };
        // just the part of the file the clip plays
        let from = ((c.offset.max(0.0) * a.sr as f32) as usize).min(a.frames());
        let to = (from + (c.length.max(0.0) * a.sr as f32) as usize).min(a.frames());
        let part = audiofile::Audio { sr: a.sr, data: a.data[2 * from..2 * to].to_vec() };
        if let Err(e) = std::fs::create_dir_all(&dir) {
            self.message = format!("Couldn't make {}: {e}", dir.display());
            return;
        }
        let stem = record::safe_file_name(&format!("{} - {}", p.name, c.name));
        let path = record::unique_path(&dir, &stem, ".wav");
        if let Err(e) = audiofile::write_wav(&path, &part) {
            self.message = format!("Couldn't write {}: {e}", path.display());
            return;
        }
        let name = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
        let mut sent = sent_names(&dir);
        sent.push(name.clone());
        if let Ok(t) = serde_json::to_string(&sent) {
            let _ = std::fs::write(dir.join(SENT_LIST), t);
        }
        let mut links = read_links(&dir);
        links.retain(|l| dir.join(&l.sent).exists());
        links.push(SentLink { sent: name.clone(), project: p.name.clone(), track: p.tracks[ti].id, start: c.start, clip: c.name.clone() });
        if let Ok(t) = serde_json::to_string(&links) {
            let _ = std::fs::write(dir.join(LINKS), t);
        }
        // BlobTune opens this file by itself when it starts or comes back to the front
        let _ = std::fs::write(dir.join(TO_BLOBTUNE), path.to_string_lossy().as_bytes());
        self.studio.bt.returned = None;
        self.studio.bt.open = true;
        self.studio.bt.refresh();
        #[cfg(target_os = "android")]
        {
            let r = crate::android::call_strings("openApp", &[BLOBTUNE_PACKAGE]).unwrap_or_default();
            self.message = if r == "ok" {
                format!("Opening {name} in BlobTune. Edit it there, then press \"Send back to Klarum\".")
            } else {
                format!("Saved Download/BlobTune/{name}. BlobTune isn't installed (or couldn't be opened): install BlobTune.apk, then open the file in it.")
            };
        }
        #[cfg(not(target_os = "android"))]
        {
            self.message = format!("Saved {}. A running BlobTune opens it by itself (or open it there); edit, then press \"Send back to Klarum\".", path.display());
        }
    }

    /// Called every second or so: BlobTune's "Send back to Klarum" leaves a note in the folder.
    pub(super) fn poll_blobtune_return(&mut self) {
        let Some(dir) = folder() else { return };
        let note = dir.join(TO_KLARUM);
        let Ok(text) = std::fs::read_to_string(&note) else { return };
        let _ = std::fs::remove_file(&note);
        let Ok(msg) = serde_json::from_str::<BackMsg>(&text) else { return };
        if !msg.file.exists() {
            return;
        }
        // find the clip the source file was cut from
        let mut target = None;
        if let (Some(src), Some(p)) = (msg.source.as_ref().and_then(|s| s.file_name()).map(|n| n.to_string_lossy().to_string()), &self.studio.proj) {
            if let Some(l) = read_links(&dir).into_iter().rev().find(|l| l.sent == src && l.project == p.name) {
                if let Some(ti) = p.tracks.iter().position(|t| t.id == l.track) {
                    let clips = &p.tracks[ti].audio;
                    let ci = clips
                        .iter()
                        .position(|c| c.start == l.start && c.name == l.clip)
                        .or_else(|| clips.iter().position(|c| c.start == l.start));
                    target = ci.map(|ci| (ti, ci));
                }
            }
        }
        if let Some((ti, ci)) = target {
            self.studio.sel_clip = Some((ti, ClipRef::Audio(ci)));
            self.studio.sel_track = Some(ti);
        }
        let name = msg.file.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
        self.message = if target.is_some() {
            format!("BlobTune sent back {name}: press \"Replace the original clip\" to hear it in the song.")
        } else {
            format!("BlobTune sent back {name}: add it at the playhead or replace a clip.")
        };
        self.studio.bt.returned = Some((msg.file, target));
        self.studio.bt.open = true;
        self.studio.bt.refresh();
        self.tab = Tab::Studio;
        self.studio.view = super::studio::View::Arrange;
    }

    /// Put an audio file from BlobTune into the project: replacing the selected clip's sound
    /// (same place on the timeline) or as a new clip at the playhead.
    fn blobtune_import(&mut self, path: &Path, replace: bool) {
        let a = match audiofile::decode(path) {
            Ok(a) => a,
            Err(e) => {
                self.message = format!("Couldn't read {}: {e}", path.display());
                return;
            }
        };
        let sr = self.sample_rate_out();
        let Some(mut p) = self.studio.proj.take() else { return };
        let stem = path.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| "BlobTune".into());
        let file = match project::store_audio(&p, &stem, &a) {
            Ok(f) => f,
            Err(e) => {
                self.studio.proj = Some(p);
                self.message = format!("Couldn't add it to the project: {e}");
                return;
            }
        };
        self.studio.checkpoint(&p);
        self.studio.cache.insert(file.clone(), cache_entry(&a, sr));
        let secs = a.seconds();
        let target = match self.studio.sel_clip {
            Some((ti, ClipRef::Audio(ci))) if replace && ti < p.tracks.len() && ci < p.tracks[ti].audio.len() => Some((ti, ci)),
            _ => None,
        };
        match target {
            Some((ti, ci)) => {
                let c = &mut p.tracks[ti].audio[ci];
                c.file = file;
                c.offset = 0.0;
                c.length = secs;
                c.name = format!("{} (BlobTune)", c.name.trim_end_matches(" (BlobTune)"));
                self.message = "The clip now plays the BlobTune version (Undo brings back the old one).".into();
            }
            None => {
                let ti = match self.studio.sel_track.filter(|i| p.tracks.get(*i).map(|t| t.kind == TrackKind::Audio).unwrap_or(false)) {
                    Some(i) => i,
                    None => p.add_audio("BlobTune"),
                };
                let at = self.studio.playhead;
                p.tracks[ti].audio.push(AudioClip { name: stem, start: at, file, offset: 0.0, length: secs, gain: 1.0 });
                self.studio.sel_clip = Some((ti, ClipRef::Audio(p.tracks[ti].audio.len() - 1)));
                self.studio.sel_track = Some(ti);
                self.message = format!("Added to \"{}\" at the playhead.", p.tracks[ti].name);
            }
        }
        self.studio.proj = Some(p);
        self.studio.touched(self.frame);
        self.save_project_now();
    }

    /// The "From BlobTune" strip over the timeline: a banner for the file BlobTune just sent
    /// back, and (when From BlobTune is on) the list of files in the shared folder.
    pub(super) fn blobtune_panel(&mut self, ui: &mut Ui) {
        let returned = self.studio.bt.returned.clone();
        if !self.studio.bt.open && returned.is_none() {
            return;
        }
        let can_replace = matches!(self.studio.sel_clip, Some((_, ClipRef::Audio(_))));
        let mut act: Option<(PathBuf, bool)> = None;
        let h = 28.0;
        if let Some((path, target)) = returned {
            let name = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
            let from = target.and_then(|(ti, ci)| {
                let p = self.studio.proj.as_ref()?;
                let t = p.tracks.get(ti)?;
                Some(format!("edited from clip \"{}\" on {}", t.audio.get(ci)?.name, t.name))
            });
            let r = Frame::new().fill(Color32::from_rgb(0x1f, 0x1a, 0x12)).inner_margin(Margin { left: 12, right: 8, top: 4, bottom: 4 }).show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 0.0;
                        ui.label(RichText::new("BACK FROM BLOBTUNE").size(8.5).strong().color(ACCENT));
                        ui.horizontal(|ui| {
                            ui.label(RichText::new(&name).monospace().size(12.0).strong().color(TEXT));
                            ui.label(RichText::new(format!("  {}  in {}", from.unwrap_or_default(), folder().map(|d| d.display().to_string()).unwrap_or_default())).size(9.5).color(DIM));
                        });
                    });
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if button(ui, "Dismiss", Kind::Plain, 60.0, h) {
                            self.studio.bt.returned = None;
                        }
                        if button(ui, "Add at playhead", Kind::Plain, 0.0, h) {
                            act = Some((path.clone(), false));
                        }
                        if let Some((ti, ci)) = target {
                            if button(ui, "Replace the original clip", Kind::Primary, 0.0, h) {
                                self.studio.sel_clip = Some((ti, ClipRef::Audio(ci)));
                                self.studio.sel_track = Some(ti);
                                act = Some((path.clone(), true));
                            }
                        }
                    });
                });
            });
            ui.painter().rect_filled(Rect::from_min_size(r.response.rect.min, vec2(3.0, r.response.rect.height())), 0.0, ACCENT);
        }
        if self.studio.bt.open {
            Frame::new().fill(PANEL).inner_margin(Margin::symmetric(10, 4)).show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.label(RichText::new("FROM BLOBTUNE").size(8.5).strong().color(DIM));
                    let dir = folder().map(|d| d.display().to_string()).unwrap_or_default();
                    ui.label(RichText::new(dir).monospace().size(9.5).color(DIM));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if button(ui, "Close", Kind::Plain, 50.0, 24.0) {
                            self.studio.bt.open = false;
                        }
                        if button(ui, "Refresh", Kind::Plain, 56.0, 24.0) {
                            self.studio.bt.refresh();
                        }
                    });
                });
                #[cfg(target_os = "android")]
                if !self.storage_access {
                    if button(ui, "Allow file access (to see BlobTune's files)", Kind::Accent, 0.0, 26.0) {
                        let _ = crate::android::call_checked("askStorageAccess");
                    }
                }
                if self.studio.bt.files.is_empty() {
                    ui.label(RichText::new("Nothing there yet. In BlobTune: edit, then \"Send back to Klarum\" (or Export as WAV).").size(10.0).color(DIM));
                    return;
                }
                ScrollArea::vertical().id_salt("bt_files").max_height(120.0).show(ui, |ui| {
                    for (path, t, sent) in &self.studio.bt.files {
                        ui.horizontal(|ui| {
                            let name = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                            ui.add_sized(vec2(260.0, 22.0), egui::Label::new(RichText::new(&name).monospace().size(10.5).color(if *sent { DIM } else { TEXT })).truncate());
                            ui.add_sized(vec2(150.0, 22.0), egui::Label::new(RichText::new(if *sent { format!("{}  sent from Klarum", age(*t)) } else { age(*t) }).size(9.5).color(DIM)));
                            if ui.add_enabled(can_replace, btn("Replace selected clip", Kind::Plain, 0.0, 24.0)).on_hover_text("The selected clip plays this file instead (same place)").clicked() {
                                act = Some((path.clone(), true));
                            }
                            if ui.add(btn("Add at playhead", Kind::Plain, 0.0, 24.0)).on_hover_text("A new clip on the selected audio track (or a new track)").clicked() {
                                act = Some((path.clone(), false));
                            }
                        });
                    }
                });
            });
        }
        if let Some((path, replace)) = act {
            self.studio.bt.returned = None;
            self.blobtune_import(&path, replace);
        }
    }
}
