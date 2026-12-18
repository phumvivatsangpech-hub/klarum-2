//! PIANO ROLL: edit the notes of a MIDI clip: draw, select (click or box), move, resize,
//! delete, duplicate, transpose and quantize notes, with lanes below for velocity, pitch
//! bend and the mod wheel.
use super::studio::{track_color, ClipRef, View};
use super::*;
use crate::project::{MidiClip, Note, Point};
use crate::record::{self, Grid, PPQ};
use crate::transport::TState;

const KEYS_W: f32 = 75.0;
const LANE_H: f32 = 120.0;
const RULER: f32 = 20.0;
/// Height of the scroll bar under the grid (and the gaps around it).
const SCROLL_H: f32 = 5.0;
/// Key heights of the KEYS S / M / L switch.
const KEY_SIZES: [f32; 3] = [9.0, 12.0, 18.0];

// colours of this page
const BAR_BG: Color32 = Color32::from_rgb(0x1b, 0x1c, 0x1f);
const RULER_BG: Color32 = Color32::from_rgb(0x18, 0x19, 0x1b);
const ROW_WHITE: Color32 = Color32::from_rgb(0x15, 0x16, 0x18);
const ROW_BLACK: Color32 = Color32::from_rgb(0x13, 0x14, 0x15);
const ROW_LINE: Color32 = Color32::from_rgb(0x1c, 0x1d, 0x20);
const LINE_BAR: Color32 = Color32::from_rgb(0x2e, 0x30, 0x34);
const LINE_BEAT: Color32 = Color32::from_rgb(0x24, 0x26, 0x2a);
const LINE_SUB: Color32 = Color32::from_rgb(0x1b, 0x1c, 0x1f);
const KEY_WHITE: Color32 = Color32::from_rgb(0xd8, 0xd6, 0xcf);
const KEY_WHITE_EDGE: Color32 = Color32::from_rgb(0xb5, 0xb2, 0xaa);
const KEY_BLACK: Color32 = Color32::from_rgb(0x1d, 0x1e, 0x21);
const KEY_LABEL: Color32 = Color32::from_rgb(0x5a, 0x58, 0x52);
const PLAYHEAD: Color32 = Color32::from_rgb(0xf0, 0xec, 0xe2);
const FIELD_EDGE: Color32 = Color32::from_rgb(0x2d, 0x2f, 0x33);

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Tool {
    Draw,
    Select,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Lane {
    Velocity,
    Bend,
    Mod,
}

#[derive(Clone, Copy)]
enum Drag {
    /// Move the selected notes; pointer start (tick, key) and whether anything moved.
    Move { t0: f32, k0: i32, dt: i64, dk: i32 },
    /// Resize the selected notes by dragging an end.
    Resize { t0: f32, dl: i64 },
    /// Drawing a new note: its index; its length follows the pointer.
    Draw { idx: usize },
    Box { from: Pos2 },
    /// Painting in the lane below (last point painted).
    Paint { last: Option<(u32, f32)>, erase: bool },
    Velocity,
    Pan { sx: f32, sk: f32, from: Pos2 },
    ClipEnd,
    /// Two fingers on the screen: zooming/scrolling; ignore the pointer until all are lifted.
    Pinch,
}

pub struct PianoRoll {
    pub track: usize,
    pub clip: usize,
    pub tool: Tool,
    pub lane: Lane,
    /// Pixels per beat.
    pub zoom: f32,
    /// Key row height.
    pub key_h: f32,
    /// Left edge (ticks from the clip start) and top key (fractional).
    pub scroll_x: f32,
    pub top_key: f32,
    pub sel: Vec<bool>,
    /// Length of new notes (ticks), taken from the last note drawn or resized.
    pub new_len: u32,
    pub new_vel: f32,
    drag: Option<Drag>,
    /// Notes being moved: their positions when the drag started.
    orig: Vec<Note>,
    audition: Option<(u8, u64)>,
    pub q_strength: f32,
    pub vel_set: f32,
}

impl Default for PianoRoll {
    fn default() -> Self {
        PianoRoll {
            track: 0,
            clip: 0,
            tool: Tool::Draw,
            lane: Lane::Velocity,
            zoom: 66.0,
            key_h: 12.0,
            scroll_x: 0.0,
            top_key: 84.0,
            sel: vec![],
            new_len: PPQ / 4,
            new_vel: 0.8,
            drag: None,
            orig: vec![],
            audition: None,
            q_strength: 1.0,
            vel_set: 0.8,
        }
    }
}

impl PianoRoll {
    pub fn open(&mut self, track: usize, clip: usize) {
        if self.track != track || self.clip != clip {
            self.sel.clear();
            self.scroll_x = 0.0;
            self.top_key = f32::NAN;
        }
        self.track = track;
        self.clip = clip;
        self.drag = None;
    }

    pub fn dragging(&self) -> bool {
        self.drag.is_some()
    }

    fn selected(&self, i: usize) -> bool {
        self.sel.get(i).copied().unwrap_or(false)
    }

    fn any_selected(&self) -> bool {
        self.sel.iter().any(|s| *s)
    }
}

fn note_label(k: u8) -> String {
    format!("{}{}", crate::chord::NOTE_NAMES[(k % 12) as usize], k as i32 / 12 - 1)
}

/// Small bold caption in front of a group of controls (TOOL, SNAP...).
fn cap(ui: &mut Ui, text: &str) -> Response {
    ui.add(egui::Label::new(RichText::new(text).size(9.5).strong().color(DIM)).selectable(false))
}

/// A thin vertical divider between groups of a toolbar row.
fn vsep(ui: &mut Ui, h: f32) {
    let (r, _) = ui.allocate_exact_size(vec2(9.0, h), Sense::hover());
    ui.painter().line_segment([pos2(r.center().x, r.top() + 3.0), pos2(r.center().x, r.bottom() - 3.0)], stk(1.0, Color32::from_rgb(0x3b, 0x3d, 0x42)));
}

/// Draws combo boxes and number fields inside as recessed monospace fields, `h` tall.
fn field_scope<R>(ui: &mut Ui, h: f32, add: impl FnOnce(&mut Ui) -> R) -> R {
    ui.scope(|ui| {
        ui.spacing_mut().interact_size.y = h;
        ui.spacing_mut().button_padding.x = 7.0;
        ui.style_mut().override_font_id = Some(FontId::monospace(10.5));
        let w = &mut ui.visuals_mut().widgets;
        for (st, edge) in [(&mut w.inactive, FIELD_EDGE), (&mut w.hovered, Color32::from_rgb(0x44, 0x46, 0x4b)), (&mut w.active, ACCENT)] {
            st.bg_fill = FIELD;
            st.weak_bg_fill = FIELD;
            st.bg_stroke = stk(1.0, edge);
            st.fg_stroke.color = TEXT;
            st.corner_radius = 2.0.into();
            st.expansion = 0.0;
        }
        add(ui)
    })
    .inner
}

/// A recessed read-out with centred monospace text.
fn field_text(ui: &mut Ui, text: &str, w: f32, h: f32, col: Color32, size: f32) -> Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(w, h), Sense::hover());
    let p = ui.painter();
    p.rect_filled(rect, 2.0, FIELD);
    p.rect_stroke(rect, 2.0, stk(1.0, FIELD_EDGE), StrokeKind::Inside);
    p.text(rect.center(), Align2::CENTER_CENTER, text, FontId::monospace(size), col);
    resp
}

/// The colour bar, TRACK / CLIP caption and the names of the track and clip.
fn track_clip_label(ui: &mut Ui, col: Color32, track: &str, clip: &str, h: f32) {
    let f_name = FontId::proportional(12.0);
    let f_clip = FontId::proportional(10.5);
    let (gn, gc) = ui.fonts(|f| (f.layout_no_wrap(track.to_string(), f_name.clone(), TEXT), f.layout_no_wrap(format!("/ {clip}"), f_clip.clone(), DIM)));
    let w = (gn.size().x + gc.size().x + 4.0).clamp(70.0, 220.0) + 10.0;
    let (rect, resp) = ui.allocate_exact_size(vec2(w, h), Sense::hover());
    let p = ui.painter_at(rect);
    p.rect_filled(Rect::from_min_size(rect.min, vec2(3.0, h)), 0.0, col);
    let x = rect.left() + 9.0;
    p.text(pos2(x, rect.top() + 1.0), Align2::LEFT_TOP, "TRACK / CLIP", FontId::proportional(7.5), DIM);
    let base = rect.bottom() - 2.0;
    p.galley(pos2(x, base - gn.size().y), gn.clone(), TEXT);
    p.galley(pos2(x + gn.size().x + 4.0, base - gc.size().y), gc, DIM);
    resp.on_hover_text(format!("{track} / {clip}"));
}

/// Horizontal slider for 10..100 % (stored 0.1..1): a thin track, amber fill, light handle.
fn strength_slider(ui: &mut Ui, v: &mut f32, w: f32, h: f32) -> Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(w, h), Sense::click_and_drag());
    let (x0, x1) = (rect.left() + 4.0, rect.right() - 4.0);
    if let (true, Some(pp)) = (resp.dragged() || resp.clicked(), resp.interact_pointer_pos()) {
        let f = ((pp.x - x0) / (x1 - x0)).clamp(0.0, 1.0);
        *v = 0.1 + f * 0.9;
    }
    let f = ((*v - 0.1) / 0.9).clamp(0.0, 1.0);
    let hx = x0 + (x1 - x0) * f;
    let p = ui.painter();
    let cy = rect.center().y;
    p.rect_filled(Rect::from_min_max(pos2(x0, cy - 1.5), pos2(x1, cy + 1.5)), 0.0, Color32::from_rgb(0x2c, 0x2e, 0x32));
    p.rect_filled(Rect::from_min_max(pos2(x0, cy - 1.5), pos2(hx, cy + 1.5)), 0.0, Color32::from_rgb(0x8a, 0x74, 0x48));
    let hc = if resp.hovered() || resp.dragged() { Color32::WHITE } else { Color32::from_rgb(0xd9, 0xd7, 0xd0) };
    p.rect_filled(Rect::from_center_size(pos2(hx, cy), vec2(7.0, 20.0)), 1.0, hc);
    resp
}

/// Replace the points between two ticks with a straight line of points.
fn paint_points(pts: &mut Vec<Point>, a: (u32, f32), b: (u32, f32), step: u32) {
    let (a, b) = if a.0 <= b.0 { (a, b) } else { (b, a) };
    pts.retain(|p| p.tick < a.0 || p.tick > b.0);
    let span = b.0 - a.0;
    let n = (span / step.max(1)).max(1);
    for k in 0..=n {
        let f = k as f32 / n as f32;
        let t = a.0 + (span as f32 * f) as u32;
        let v = a.1 + (b.1 - a.1) * f;
        if k > 0 && t == a.0 {
            continue;
        }
        pts.push(Point { tick: t, v });
    }
    pts.sort_by_key(|p| p.tick);
    pts.dedup_by_key(|p| p.tick);
}

fn erase_points(pts: &mut Vec<Point>, a: u32, b: u32) {
    let (a, b) = if a <= b { (a, b) } else { (b, a) };
    pts.retain(|p| p.tick < a || p.tick > b);
}

impl SynthApp {
    fn pr_clip(&mut self) -> Option<&mut MidiClip> {
        let (ti, ci) = (self.studio.pr.track, self.studio.pr.clip);
        self.studio.proj.as_mut()?.tracks.get_mut(ti)?.midi.get_mut(ci)
    }

    fn pr_checkpoint(&mut self) {
        if let Some(p) = self.studio.proj.clone() {
            self.studio.checkpoint(&p);
        }
    }

    fn pr_changed(&mut self) {
        let f = self.frame;
        self.studio.touched(f);
    }

    fn audition(&mut self, key: u8, vel: f32) {
        if self.shared.transport_state() != TState::Stopped {
            return;
        }
        if let Some((k, _)) = self.studio.pr.audition.take() {
            self.shared.push(Ev::NoteOff(k));
        }
        self.shared.push(Ev::NoteOn(key, vel.clamp(0.05, 1.0)));
        self.studio.pr.audition = Some((key, self.frame));
    }

    fn audition_tick(&mut self) {
        if let Some((k, f)) = self.studio.pr.audition {
            if self.frame > f + 14 {
                self.shared.push(Ev::NoteOff(k));
                self.studio.pr.audition = None;
            }
        }
    }

    // ------------------------------------------------------------ note operations

    fn pr_delete_selected(&mut self) {
        if !self.studio.pr.any_selected() {
            return;
        }
        self.pr_checkpoint();
        let sel = self.studio.pr.sel.clone();
        if let Some(c) = self.pr_clip() {
            let mut i = 0;
            c.notes.retain(|_| {
                let keep = !sel.get(i).copied().unwrap_or(false);
                i += 1;
                keep
            });
        }
        self.studio.pr.sel.clear();
        self.pr_changed();
    }

    fn pr_transpose(&mut self, semis: i32) {
        let any = self.studio.pr.any_selected();
        self.pr_checkpoint();
        let sel = self.studio.pr.sel.clone();
        if let Some(c) = self.pr_clip() {
            for (i, n) in c.notes.iter_mut().enumerate() {
                if !any || sel.get(i).copied().unwrap_or(false) {
                    n.key = (n.key as i32 + semis).clamp(0, 127) as u8;
                }
            }
        }
        self.pr_changed();
    }

    fn pr_duplicate(&mut self) {
        let any = self.studio.pr.any_selected();
        self.pr_checkpoint();
        let sel = self.studio.pr.sel.clone();
        let bar = record::ticks_per_bar();
        let Some(c) = self.pr_clip() else { return };
        let picked: Vec<Note> = c.notes.iter().enumerate().filter(|(i, _)| !any || sel.get(*i).copied().unwrap_or(false)).map(|(_, n)| *n).collect();
        if picked.is_empty() {
            return;
        }
        let lo = picked.iter().map(|n| n.start).min().unwrap_or(0);
        let hi = picked.iter().map(|n| n.start + n.len).max().unwrap_or(0);
        // move by the selection's length rounded up to whole beats (or a bar for everything)
        let shift = if any { (hi - lo).div_ceil(PPQ).max(1) * PPQ } else { (hi - lo).div_ceil(bar).max(1) * bar };
        let n0 = c.notes.len();
        for n in &picked {
            c.notes.push(Note { start: n.start + shift, ..*n });
        }
        let needed = picked.iter().map(|n| n.start + shift + n.len).max().unwrap_or(0);
        if needed > c.len {
            c.len = needed.div_ceil(bar) * bar;
        }
        let total = c.notes.len();
        let mut s = vec![false; total];
        for x in s.iter_mut().skip(n0) {
            *x = true;
        }
        self.studio.pr.sel = s;
        self.pr_changed();
    }

    fn pr_quantize(&mut self, ends: bool) {
        let g = self.studio.snap.map(|g| g.ticks()).unwrap_or(PPQ / 4) as f32;
        let st = self.studio.pr.q_strength;
        let any = self.studio.pr.any_selected();
        self.pr_checkpoint();
        let sel = self.studio.pr.sel.clone();
        if let Some(c) = self.pr_clip() {
            for (i, n) in c.notes.iter_mut().enumerate() {
                if any && !sel.get(i).copied().unwrap_or(false) {
                    continue;
                }
                let s = n.start as f32;
                let target = (s / g).round() * g;
                let ns = s + (target - s) * st;
                if ends {
                    let e = (n.start + n.len) as f32;
                    let te = ((e / g).round() * g).max(target + g * 0.5);
                    let ne = e + (te - e) * st;
                    n.len = (ne - ns).max(1.0) as u32;
                }
                n.start = ns.max(0.0) as u32;
            }
            c.notes.sort_by_key(|n| (n.start, n.key));
        }
        self.studio.pr.sel.clear();
        self.pr_changed();
    }

    fn pr_set_velocity(&mut self, v: f32) {
        let any = self.studio.pr.any_selected();
        self.pr_checkpoint();
        let sel = self.studio.pr.sel.clone();
        if let Some(c) = self.pr_clip() {
            for (i, n) in c.notes.iter_mut().enumerate() {
                if !any || sel.get(i).copied().unwrap_or(false) {
                    n.vel = v.clamp(0.01, 1.0);
                }
            }
        }
        self.pr_changed();
    }

    // ------------------------------------------------------------ the page

    pub(super) fn piano_roll(&mut self, ui: &mut Ui) {
        self.audition_tick();
        let (ti, ci) = (self.studio.pr.track, self.studio.pr.clip);
        let ok = self.studio.proj.as_ref().and_then(|p| p.tracks.get(ti)).map(|t| ci < t.midi.len()).unwrap_or(false);
        if !ok {
            ui.label(RichText::new("No clip open. Pick a MIDI clip in ARRANGE and press Edit notes.").color(DIM));
            if ui.button("Back to arrange").clicked() {
                self.studio.view = View::Arrange;
            }
            return;
        }
        // keep the selection the length of the notes
        let n = self.pr_clip().map(|c| c.notes.len()).unwrap_or(0);
        self.studio.pr.sel.resize(n, false);
        self.pr_toolbar(ui);
        self.pr_keys(ui);
        self.pr_editor(ui);
    }

    fn pr_toolbar(&mut self, ui: &mut Ui) {
        let (ti, ci) = (self.studio.pr.track, self.studio.pr.clip);
        let (tname, tcol, cname, clen) = {
            let p = self.studio.proj.as_ref().unwrap();
            let t = &p.tracks[ti];
            (t.name.clone(), track_color(t.color), t.midi[ci].name.clone(), t.midi[ci].len)
        };
        const H: f32 = 30.0;
        Frame::new().fill(BAR_BG).inner_margin(Margin::symmetric(0, 4)).show(ui, |ui| {
            ui.spacing_mut().item_spacing = vec2(3.0, 4.0);
            ui.set_min_width(ui.available_width());
            // ---- row 1: where we are, the tool, the grid
            ui.horizontal(|ui| {
                if button(ui, "< ARRANGE", Kind::Plain, 85.0, H) {
                    self.studio.view = View::Arrange;
                }
                ui.add_space(5.0);
                track_clip_label(ui, tcol, &tname, &cname, H);
                ui.add_space(4.0);
                // other clips of this track
                let clips: Vec<String> = self.studio.proj.as_ref().unwrap().tracks[ti].midi.iter().map(|c| c.name.clone()).collect();
                let mut pick = ci;
                field_scope(ui, H, |ui| {
                    ComboBox::from_id_salt("pr_clip").width(67.0).selected_text(format!("clip {}", ci + 1)).show_ui(ui, |ui| {
                        for (k, n) in clips.iter().enumerate() {
                            ui.selectable_value(&mut pick, k, format!("{}: {n}", k + 1));
                        }
                    });
                });
                if pick != ci {
                    self.studio.pr.open(ti, pick);
                    self.studio.sel_clip = Some((ti, ClipRef::Midi(pick)));
                }
                vsep(ui, H);
                cap(ui, "TOOL");
                let cur = if self.studio.pr.tool == Tool::Draw { 0 } else { 1 };
                match segmented(ui, &["DRAW", "SELECT"], cur, 61.0, H) {
                    Some(0) => self.studio.pr.tool = Tool::Draw,
                    Some(_) => self.studio.pr.tool = Tool::Select,
                    None => {}
                }
                vsep(ui, H);
                cap(ui, "SNAP");
                let cur = self.studio.snap.map(|g| g.label()).unwrap_or("Off");
                field_scope(ui, H, |ui| {
                    ComboBox::from_id_salt("pr_snap").width(62.0).selected_text(cur).show_ui(ui, |ui| {
                        ui.selectable_value(&mut self.studio.snap, None, "Off");
                        for g in Grid::ALL {
                            ui.selectable_value(&mut self.studio.snap, Some(g), g.label());
                        }
                    });
                });
                ui.add_space(4.0);
                cap(ui, "CLIP");
                let bar = record::ticks_per_bar();
                let mut bars = (clen as f32 / bar as f32 * 4.0).round() / 4.0;
                let ch = field_scope(ui, H, |ui| {
                    ui.add_sized(vec2(78.0, H), egui::DragValue::new(&mut bars).range(0.25..=256.0).speed(0.05).fixed_decimals(2).suffix(" bars")).on_hover_text("Length of the clip").changed()
                });
                if ch {
                    if let Some(c) = self.pr_clip() {
                        c.len = ((bars * bar as f32) as u32).max(PPQ / 4);
                    }
                    self.pr_changed();
                }
                ui.add_space(4.0);
                cap(ui, "ZOOM");
                if ui.add(btn("-", Kind::Plain, 31.0, H)).on_hover_text("Zoom out").clicked() {
                    self.studio.pr.zoom = (self.studio.pr.zoom / 1.3).max(12.0);
                }
                if ui.add(btn("+", Kind::Plain, 31.0, H)).on_hover_text("Zoom in").clicked() {
                    self.studio.pr.zoom = (self.studio.pr.zoom * 1.3).min(800.0);
                }
                ui.add_space(4.0);
                cap(ui, "KEYS").on_hover_text("Key height: small, medium, large");
                let kh = self.studio.pr.key_h;
                let cur = KEY_SIZES.iter().position(|s| (s - kh).abs() < 0.5).unwrap_or(9);
                if let Some(i) = segmented(ui, &["S", "M", "L"], cur, 29.0, H) {
                    self.studio.pr.key_h = KEY_SIZES[i];
                }
                ui.add_space(6.0);
                if ui.add(btn("To chords", Kind::Plain, 83.0, H)).on_hover_text("Make a chord progression (CHORDS page) from this clip's notes").clicked() {
                    let p = self.studio.proj.as_ref().unwrap();
                    let clip = p.tracks[ti].midi[ci].clone();
                    let bpm = p.bpm;
                    self.clip_to_progression(&clip, bpm);
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let stopped = self.shared.transport_state() == TState::Stopped;
                    if ui.add_enabled(stopped && !self.studio.redo_empty(), btn("Redo", Kind::Plain, 52.0, H)).clicked() {
                        ui.ctx().data_mut(|d| d.insert_temp(Id::new("pr_hist"), 2u8));
                    }
                    if ui.add_enabled(stopped && !self.studio.undo_empty(), btn("Undo", Kind::Plain, 52.0, H)).clicked() {
                        ui.ctx().data_mut(|d| d.insert_temp(Id::new("pr_hist"), 1u8));
                    }
                });
            });
            // ---- row 2: the selection
            ui.horizontal(|ui| {
                let any = self.studio.pr.any_selected();
                let count = self.studio.pr.sel.iter().filter(|s| **s).count();
                field_text(ui, &if any { format!("{count} selected") } else { "all notes".into() }, 85.0, H, if any { ACCENT } else { DIM }, 10.0)
                    .on_hover_text("The buttons work on the selected notes, or on all notes when none are selected");
                if button(ui, "Select all", Kind::Plain, 72.0, H) {
                    for s in self.studio.pr.sel.iter_mut() {
                        *s = true;
                    }
                }
                if ui.add_enabled(any, btn("Deselect", Kind::Plain, 66.0, H)).clicked() {
                    self.studio.pr.sel.iter_mut().for_each(|s| *s = false);
                }
                if ui.add_enabled(any, btn("Delete", Kind::Danger, 57.0, H)).clicked() {
                    self.pr_delete_selected();
                }
                if ui.add(btn("Duplicate", Kind::Plain, 70.0, H)).on_hover_text("Copy the notes right after themselves (Ctrl+D)").clicked() {
                    self.pr_duplicate();
                }
                vsep(ui, H);
                cap(ui, "TRANSPOSE");
                for (t, s) in [("-12", -12), ("-1", -1), ("+1", 1), ("+12", 12)] {
                    if button(ui, t, Kind::Plain, 34.0, H) {
                        self.pr_transpose(s);
                    }
                }
                vsep(ui, H);
                if ui.add(btn("Quantize", Kind::Plain, 72.0, H)).on_hover_text("Move note starts to the snap grid").clicked() {
                    self.pr_quantize(false);
                }
                if ui.add(btn("Quantize + ends", Kind::Plain, 101.0, H)).on_hover_text("Starts and ends to the snap grid").clicked() {
                    self.pr_quantize(true);
                }
                ui.add_space(2.0);
                strength_slider(ui, &mut self.studio.pr.q_strength, 78.0, H).on_hover_text("Quantize strength");
                field_text(ui, &format!("{:.0}%", self.studio.pr.q_strength * 100.0), 43.0, 23.0, TEXT, 9.5);
                vsep(ui, H);
                cap(ui, "VELOCITY");
                let mut v = self.studio.pr.vel_set * 127.0;
                field_scope(ui, H, |ui| {
                    ui.add_sized(vec2(47.0, H), egui::DragValue::new(&mut v).range(1.0..=127.0).speed(0.5).fixed_decimals(0)).on_hover_text("Drag or type a velocity, then press Set");
                });
                self.studio.pr.vel_set = v / 127.0;
                if ui.add(btn("Set", Kind::Plain, 41.0, H)).on_hover_text("Give the selected notes (or all) this velocity").clicked() {
                    let v = self.studio.pr.vel_set;
                    self.pr_set_velocity(v);
                    self.studio.pr.new_vel = v;
                }
            });
        });
        ui.add_space(4.0);
    }

    /// Keyboard shortcuts.
    fn pr_keys(&mut self, ui: &mut Ui) {
        if ui.ctx().wants_keyboard_input() {
            return;
        }
        let (del, a, d, up, down, shift, esc) = ui.input(|i| {
            (
                i.key_pressed(Key::Delete) || i.key_pressed(Key::Backspace),
                i.modifiers.command && i.key_pressed(Key::A),
                i.modifiers.command && i.key_pressed(Key::D),
                i.key_pressed(Key::ArrowUp),
                i.key_pressed(Key::ArrowDown),
                i.modifiers.shift,
                i.key_pressed(Key::Escape),
            )
        });
        if del {
            self.pr_delete_selected();
        }
        if a {
            self.studio.pr.sel.iter_mut().for_each(|s| *s = true);
        }
        if d {
            self.pr_duplicate();
        }
        if esc {
            self.studio.pr.sel.iter_mut().for_each(|s| *s = false);
        }
        if (up || down) && self.studio.pr.any_selected() {
            let s = if shift { 12 } else { 1 };
            self.pr_transpose(if up { s } else { -s });
        }
    }

    fn pr_editor(&mut self, ui: &mut Ui) {
        let state = self.shared.transport_state();
        let sr = self.sample_rate().max(1.0);
        let (ti, ci) = (self.studio.pr.track, self.studio.pr.clip);
        let (bpm, col, clip) = {
            let p = self.studio.proj.as_ref().unwrap();
            (p.bpm, track_color(p.tracks[ti].color), p.tracks[ti].midi[ci].clone())
        };
        let avail = ui.available_rect_before_wrap();
        let (rect, _) = ui.allocate_exact_size(vec2(avail.width(), avail.height().max(260.0)), Sense::hover());
        let grid = Rect::from_min_max(pos2(rect.min.x + KEYS_W, rect.min.y + RULER), pos2(rect.max.x, rect.max.y - LANE_H - SCROLL_H - 10.0));
        let keys = Rect::from_min_max(pos2(rect.min.x, grid.min.y), pos2(grid.min.x, grid.max.y));
        let ruler = Rect::from_min_max(pos2(grid.min.x, rect.min.y), pos2(grid.max.x, grid.min.y));
        let hbar = Rect::from_min_max(pos2(grid.min.x, grid.max.y + 3.0), pos2(grid.max.x, grid.max.y + 3.0 + SCROLL_H));
        let lane = Rect::from_min_max(pos2(grid.min.x, rect.max.y - LANE_H), pos2(grid.max.x, rect.max.y));
        let lane_label = Rect::from_min_max(pos2(rect.min.x, lane.min.y), pos2(grid.min.x, lane.max.y));
        let touch_screen = ui.input(|i| i.any_touches() || i.has_touch_screen());
        // two fingers: pinch to zoom (sideways = time, up/down = key height) and move to scroll
        let mut pinched = false;
        if let Some(mt) = ui.ctx().multi_touch() {
            if rect.contains(mt.center_pos) && !self.studio.pr.top_key.is_nan() {
                let pr = &mut self.studio.pr;
                let prev = mt.center_pos - mt.translation_delta;
                let old_ppt = pr.zoom / PPQ as f32;
                let t_c = pr.scroll_x + (prev.x - grid.min.x) / old_ppt;
                let k_c = pr.top_key - (prev.y - grid.min.y) / pr.key_h;
                pr.zoom = (pr.zoom * mt.zoom_delta_2d.x).clamp(12.0, 800.0);
                pr.key_h = (pr.key_h * mt.zoom_delta_2d.y).clamp(7.0, 44.0);
                let new_ppt = pr.zoom / PPQ as f32;
                pr.scroll_x = (t_c - (mt.center_pos.x - grid.min.x) / new_ppt).max(0.0);
                pr.top_key = k_c + (mt.center_pos.y - grid.min.y) / pr.key_h;
                pinched = true;
            }
        }
        if pinched {
            // a second finger arrived: take back what the first one started (a note, a move...)
            match self.studio.pr.drag {
                Some(Drag::Draw { .. }) | Some(Drag::Move { .. }) | Some(Drag::Resize { .. }) | Some(Drag::ClipEnd) | Some(Drag::Velocity) | Some(Drag::Paint { .. }) => {
                    self.studio_undo();
                    self.studio.pr.sel.clear();
                }
                _ => {}
            }
            self.studio.pr.drag = Some(Drag::Pinch);
        } else if matches!(self.studio.pr.drag, Some(Drag::Pinch)) && !ui.input(|i| i.pointer.any_down() || i.any_touches()) {
            self.studio.pr.drag = None;
        }
        let clip = self.pr_clip().cloned().unwrap_or(clip);
        let pr = &mut self.studio.pr;
        let kh = pr.key_h;
        let rows = grid.height() / kh;
        if pr.top_key.is_nan() {
            let (lo, hi) = clip.notes.iter().fold((127u8, 0u8), |(a, b), n| (a.min(n.key), b.max(n.key)));
            pr.top_key = if clip.notes.is_empty() { 84.0 } else { ((lo as f32 + hi as f32) / 2.0 + rows / 2.0).min(127.0) };
        }
        // scrolling and zoom
        if ui.rect_contains_pointer(rect) {
            let (dx, dy, ctrl, shift) = ui.input(|i| (i.smooth_scroll_delta.x, i.smooth_scroll_delta.y, i.modifiers.ctrl, i.modifiers.shift));
            if ctrl && dy != 0.0 {
                pr.zoom = (pr.zoom * if dy > 0.0 { 1.1 } else { 1.0 / 1.1 }).clamp(12.0, 800.0);
            } else if shift {
                pr.scroll_x = (pr.scroll_x - (dy + dx) / (pr.zoom / PPQ as f32)).max(0.0);
            } else {
                pr.top_key = (pr.top_key + dy / kh).clamp(rows.min(127.0), 127.0);
                pr.scroll_x = (pr.scroll_x - dx / (pr.zoom / PPQ as f32)).max(0.0);
            }
        }
        pr.top_key = pr.top_key.clamp(rows.min(127.0), 127.0);
        let ppt = pr.zoom / PPQ as f32;
        let sx = pr.scroll_x;
        let top = pr.top_key;
        let x_of = |t: f32| grid.min.x + (t - sx) * ppt;
        let t_of = |x: f32| sx + (x - grid.min.x) / ppt;
        let y_of = |k: f32| grid.min.y + (top - k - 1.0) * kh + kh; // top edge of key k row is y_of(k) - kh
        let k_of = |y: f32| (top - (y - grid.min.y) / kh).floor() as i32 + 0;
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, 0.0, BG);
        painter.rect_filled(Rect::from_min_max(rect.min, pos2(grid.min.x, grid.min.y)), 0.0, BAR_BG);
        painter.rect_filled(ruler, 0.0, RULER_BG);
        painter.line_segment([pos2(ruler.min.x, ruler.max.y - 0.5), pos2(ruler.max.x, ruler.max.y - 0.5)], stk(1.0, Color32::from_rgb(0x2a, 0x2c, 0x30)));
        // key rows
        let k_hi = top.floor() as i32;
        let k_lo = (top - rows).floor().max(0.0) as i32;
        let label_size = (kh - 2.5).clamp(6.5, 9.0);
        for k in k_lo..=k_hi.min(127) {
            let y1 = y_of(k as f32);
            let y0 = y1 - kh;
            let black = is_black(k as u8);
            let row = Rect::from_min_max(pos2(grid.min.x, y0.max(grid.min.y)), pos2(grid.max.x, y1.min(grid.max.y)));
            if row.height() > 0.0 {
                painter.rect_filled(row, 0.0, if black { ROW_BLACK } else { ROW_WHITE });
                if y1 <= grid.max.y {
                    painter.line_segment([pos2(grid.min.x, y1 - 0.5), pos2(grid.max.x, y1 - 0.5)], stk(1.0, if k % 12 == 0 { LINE_BEAT } else { ROW_LINE }));
                }
            }
            // piano key: every row is a light key; black keys sit on it, 60 % wide
            let kr = Rect::from_min_max(pos2(keys.min.x, y0.max(keys.min.y)), pos2(keys.max.x, y1.min(keys.max.y)));
            if kr.height() > 0.0 {
                painter.rect_filled(kr, 0.0, KEY_WHITE);
                if y1 <= keys.max.y {
                    painter.line_segment([pos2(kr.min.x, y1 - 0.5), pos2(kr.max.x, y1 - 0.5)], stk(1.0, KEY_WHITE_EDGE));
                }
                if black {
                    let br = Rect::from_min_max(pos2(keys.min.x, (y0 + 1.0).max(keys.min.y)), pos2(keys.min.x + KEYS_W * 0.6, (y1 - 1.0).min(keys.max.y)));
                    if br.height() > 0.0 {
                        painter.rect_filled(br, egui::CornerRadius { nw: 0, sw: 0, ne: 2, se: 2 }, KEY_BLACK);
                    }
                }
                if k % 12 == 0 && kh >= 9.0 {
                    painter.with_clip_rect(keys).text(pos2(kr.max.x - 5.0, y1 - kh / 2.0), Align2::RIGHT_CENTER, note_label(k as u8), FontId::monospace(label_size), KEY_LABEL);
                }
            }
        }
        painter.line_segment([pos2(keys.max.x - 0.5, keys.min.y), pos2(keys.max.x - 0.5, keys.max.y)], stk(1.0, KEY_WHITE_EDGE));
        // beat lines + ruler
        let bar = record::ticks_per_bar() as f32;
        let snap = self.studio.snap.map(|g| g.ticks()).unwrap_or(PPQ / 4) as f32;
        let t_end = t_of(grid.max.x);
        if snap * ppt >= 6.0 {
            let mut t = (sx / snap).floor() * snap;
            while t <= t_end {
                let x = x_of(t);
                let on_beat = (t % PPQ as f32).abs() < 0.5;
                if (t % bar).abs() >= 0.5 && x >= grid.min.x {
                    painter.line_segment([pos2(x, grid.min.y), pos2(x, grid.max.y)], stk(1.0, if on_beat { LINE_BEAT } else { LINE_SUB }));
                }
                t += snap;
            }
        }
        // beat ticks on the ruler
        if PPQ as f32 * ppt >= 8.0 {
            let mut t = (sx / PPQ as f32).floor() * PPQ as f32;
            while t <= t_end {
                if (t % bar).abs() >= 0.5 {
                    let x = x_of(t);
                    painter.line_segment([pos2(x, ruler.max.y - 6.0), pos2(x, ruler.max.y)], stk(1.0, Color32::from_rgb(0x3a, 0x3c, 0x41)));
                }
                t += PPQ as f32;
            }
        }
        let bar_step = if bar * ppt < 28.0 { (28.0 / (bar * ppt)).ceil() } else { 1.0 };
        let mut b = (sx / bar).floor();
        while b * bar <= t_end {
            let x = x_of(b * bar);
            painter.line_segment([pos2(x, grid.min.y), pos2(x, grid.max.y)], stk(1.0, LINE_BAR));
            if (b as i32) % (bar_step as i32) == 0 {
                painter.line_segment([pos2(x, ruler.min.y + 3.0), pos2(x, ruler.max.y)], stk(1.0, Color32::from_rgb(0x4a, 0x4c, 0x51)));
                painter.text(pos2(x + 3.0, ruler.min.y + 3.0), Align2::LEFT_TOP, format!("{}", b as i32 + 1), FontId::monospace(9.0), TEXT);
            }
            b += 1.0;
        }
        // outside the clip: darker; the clip end can be dragged on the ruler
        let xe = x_of(clip.len as f32);
        if xe < grid.max.x {
            painter.rect_filled(Rect::from_min_max(pos2(xe.max(grid.min.x), grid.min.y), pos2(grid.max.x, lane.max.y)), 0.0, Color32::from_rgba_unmultiplied(0, 0, 0, 110));
        }
        if xe >= grid.min.x && xe <= grid.max.x {
            painter.line_segment([pos2(xe, ruler.min.y), pos2(xe, grid.max.y)], stk(2.0, col));
            painter.line_segment([pos2(xe, lane.min.y), pos2(xe, lane.max.y)], stk(2.0, col));
            painter.add(Shape::convex_polygon(vec![pos2(xe - 7.0, ruler.min.y), pos2(xe, ruler.min.y), pos2(xe, ruler.max.y)], col, Stroke::NONE));
        }
        // notes
        let sel = self.studio.pr.sel.clone();
        for (i, n) in clip.notes.iter().enumerate() {
            let x0 = x_of(n.start as f32);
            let x1 = x_of((n.start + n.len) as f32).max(x0 + 3.0);
            let y1 = y_of(n.key as f32);
            let r = Rect::from_min_max(pos2(x0, y1 - kh + 1.0), pos2(x1, y1 - 1.5));
            if r.max.x < grid.min.x || r.min.x > grid.max.x || r.max.y < grid.min.y || r.min.y > grid.max.y {
                continue;
            }
            let s = sel.get(i).copied().unwrap_or(false);
            // track colour; quiet notes a little darker
            let fill = col.gamma_multiply(0.7 + 0.3 * n.vel.clamp(0.0, 1.0));
            let cr = r.intersect(grid);
            if cr.width() <= 0.0 || cr.height() <= 0.0 {
                continue;
            }
            let pc = painter.with_clip_rect(grid);
            pc.rect_filled(cr, 1.0, fill);
            // light left edge where the note starts
            if r.min.x >= grid.min.x {
                pc.rect_filled(Rect::from_min_max(r.min, pos2((r.min.x + 2.5).min(r.max.x), r.max.y)), 0.0, Color32::from_rgb(0xe6, 0xee, 0xf2));
            }
            if s {
                pc.rect_stroke(cr, 1.0, stk(1.5, ACCENT), StrokeKind::Outside);
            }
            if r.width() > 40.0 && kh >= 14.0 {
                painter.with_clip_rect(cr).text(r.left_center() + vec2(5.0, 0.0), Align2::LEFT_CENTER, note_label(n.key), FontId::proportional(9.0), Color32::from_black_alpha(190));
            }
        }
        // playhead (where play starts when stopped)
        let pt = if state == TState::Playing || state == TState::Recording {
            record::samples_to_ticks(self.shared.tr_pos.load(Ordering::Relaxed), bpm, sr) as f32 - clip.start as f32
        } else {
            self.studio.playhead as f32 - clip.start as f32
        };
        let px = x_of(pt);
        if px >= grid.min.x && px <= grid.max.x {
            painter.line_segment([pos2(px, ruler.min.y + 2.0), pos2(px, grid.max.y)], stk(1.0, PLAYHEAD));
            painter.line_segment([pos2(px, lane.min.y), pos2(px, lane.max.y)], stk(1.0, PLAYHEAD));
            painter.add(Shape::convex_polygon(vec![pos2(px - 5.0, ruler.min.y + 1.0), pos2(px + 5.0, ruler.min.y + 1.0), pos2(px, ruler.min.y + 8.0)], PLAYHEAD, Stroke::NONE));
        }
        // horizontal scroll bar: the shown part of the clip (and the space after it)
        {
            let total = (clip.len as f32).max(t_end) + bar;
            let span = t_end - sx;
            let tw = hbar.width();
            let a = hbar.min.x + sx / total * tw;
            let w = (span / total * tw).max(24.0).min(tw);
            let thumb = Rect::from_min_size(pos2(a.min(hbar.max.x - w), hbar.min.y), vec2(w, hbar.height()));
            let sresp = ui.interact(hbar.expand2(vec2(0.0, 3.0)), Id::new("pr_hscroll"), Sense::click_and_drag());
            if sresp.dragged() && !matches!(self.studio.pr.drag, Some(Drag::Pinch)) {
                let dx = sresp.drag_delta().x;
                self.studio.pr.scroll_x = (self.studio.pr.scroll_x + dx / tw * total).max(0.0);
            }
            let hc = if sresp.hovered() || sresp.dragged() { Color32::from_rgb(0x55, 0x57, 0x5c) } else { Color32::from_rgb(0x3a, 0x3c, 0x41) };
            painter.rect_filled(thumb, 2.0, hc);
        }
        // ---------------- interaction: ruler (clip end)
        let rr = ui.interact(ruler, Id::new("pr_ruler"), Sense::click_and_drag());
        if rr.drag_started() {
            self.pr_checkpoint();
            self.studio.pr.drag = Some(Drag::ClipEnd);
        }
        if let (Some(Drag::ClipEnd), Some(pp)) = (self.studio.pr.drag, rr.interact_pointer_pos()) {
            let t = self.studio.snap_tick(t_of(pp.x)).max(PPQ / 4);
            if let Some(c) = self.pr_clip() {
                c.len = t;
            }
            self.pr_changed();
        }
        if rr.drag_stopped() {
            self.studio.pr.drag = None;
        }
        // ---------------- interaction: keys (audition)
        let kresp = ui.interact(keys, Id::new("pr_keys"), Sense::click_and_drag());
        if kresp.dragged() && !matches!(self.studio.pr.drag, Some(Drag::Pinch)) {
            let dy = kresp.drag_delta().y;
            self.studio.pr.top_key = (self.studio.pr.top_key + dy / kh).clamp(rows.min(127.0), 127.0);
        }
        if kresp.clicked() {
            if let Some(pp) = kresp.interact_pointer_pos() {
                let k = k_of(pp.y).clamp(0, 127) as u8;
                self.audition(k, 0.8);
            }
        }
        // ---------------- interaction: notes
        let resp = ui.interact(grid, Id::new("pr_grid"), Sense::click_and_drag());
        let hit = |c: &MidiClip, pos: Pos2| -> Option<(usize, bool)> {
            let k = k_of(pos.y);
            let t = t_of(pos.x);
            let edge = (6.0 / ppt).min(PPQ as f32 / 8.0);
            c.notes.iter().enumerate().rev().find(|(_, n)| n.key as i32 == k && t >= n.start as f32 && t <= (n.start + n.len) as f32).map(|(i, n)| (i, t > (n.start + n.len) as f32 - edge.min(n.len as f32 * 0.4)))
        };
        let (shift, cmd) = ui.input(|i| (i.modifiers.shift, i.modifiers.command));
        // right click: delete
        if resp.secondary_clicked() {
            if let Some(pp) = resp.interact_pointer_pos() {
                if let Some((i, _)) = hit(&clip, pp) {
                    self.pr_checkpoint();
                    if let Some(c) = self.pr_clip() {
                        c.notes.remove(i);
                    }
                    self.studio.pr.sel.clear();
                    self.pr_changed();
                }
            }
        }
        let pinching = matches!(self.studio.pr.drag, Some(Drag::Pinch));
        if pinching {
        } else if resp.drag_started_by(egui::PointerButton::Middle) {
            if let Some(pp) = resp.interact_pointer_pos() {
                self.studio.pr.drag = Some(Drag::Pan { sx, sk: top, from: pp });
            }
        } else if resp.drag_started_by(egui::PointerButton::Primary) {
            if let Some(pp) = resp.interact_pointer_pos() {
                let t = t_of(pp.x);
                let k = k_of(pp.y);
                match hit(&clip, pp) {
                    Some((i, edge)) => {
                        if !self.studio.pr.selected(i) {
                            if !shift {
                                self.studio.pr.sel.iter_mut().for_each(|s| *s = false);
                            }
                            if let Some(s) = self.studio.pr.sel.get_mut(i) {
                                *s = true;
                            }
                        }
                        self.pr_checkpoint();
                        self.studio.pr.orig = clip.notes.clone();
                        self.studio.pr.drag = Some(if edge { Drag::Resize { t0: t, dl: 0 } } else { Drag::Move { t0: t, k0: k, dt: 0, dk: 0 } });
                        if !edge {
                            let n = clip.notes[i];
                            self.audition(n.key, n.vel);
                        }
                    }
                    None if self.studio.pr.tool == Tool::Draw && touch_screen => {
                        self.studio.pr.drag = Some(Drag::Pan { sx, sk: top, from: pp });
                    }
                    None if self.studio.pr.tool == Tool::Draw && !shift && (0..=127).contains(&k) => {
                        self.pr_checkpoint();
                        let start = self.studio.snap_floor(t);
                        let len = self.studio.pr.new_len.max(1);
                        let vel = self.studio.pr.new_vel;
                        let idx = if let Some(c) = self.pr_clip() {
                            c.notes.push(Note { key: k as u8, start, len, vel });
                            if start + len > c.len {
                                let bar = record::ticks_per_bar();
                                c.len = (start + len).div_ceil(bar) * bar;
                            }
                            c.notes.len() - 1
                        } else {
                            0
                        };
                        let mut s = vec![false; idx + 1];
                        s[idx] = true;
                        self.studio.pr.sel = s;
                        self.studio.pr.drag = Some(Drag::Draw { idx });
                        self.audition(k as u8, vel);
                        self.pr_changed();
                    }
                    None => {
                        if !shift {
                            self.studio.pr.sel.iter_mut().for_each(|s| *s = false);
                        }
                        self.studio.pr.drag = Some(Drag::Box { from: pp });
                    }
                }
            }
        }
        if let Some(pp) = resp.interact_pointer_pos().or(ui.ctx().pointer_latest_pos()) {
            let t = t_of(pp.x);
            let k = k_of(pp.y);
            match self.studio.pr.drag {
                Some(Drag::Move { t0, k0, dt, dk }) => {
                    let raw = t - t0;
                    let ndt = match self.studio.snap {
                        Some(g) => ((raw / g.ticks() as f32).round() * g.ticks() as f32) as i64,
                        None => raw as i64,
                    };
                    let ndk = k - k0;
                    if ndt != dt || ndk != dk {
                        let orig = self.studio.pr.orig.clone();
                        let sel = self.studio.pr.sel.clone();
                        // keep the earliest selected note from going before the clip start
                        let min_start = orig.iter().enumerate().filter(|(i, _)| sel.get(*i).copied().unwrap_or(false)).map(|(_, n)| n.start as i64).min().unwrap_or(0);
                        let ndt = ndt.max(-min_start);
                        let mut first_key = None;
                        if let Some(c) = self.pr_clip() {
                            for (i, n) in c.notes.iter_mut().enumerate() {
                                if sel.get(i).copied().unwrap_or(false) {
                                    if let Some(o) = orig.get(i) {
                                        n.start = (o.start as i64 + ndt).max(0) as u32;
                                        n.key = (o.key as i32 + ndk).clamp(0, 127) as u8;
                                        first_key.get_or_insert((n.key, n.vel));
                                    }
                                }
                            }
                        }
                        if ndk != dk {
                            if let Some((key, vel)) = first_key {
                                self.audition(key, vel);
                            }
                        }
                        self.studio.pr.drag = Some(Drag::Move { t0, k0, dt: ndt, dk: ndk });
                        self.pr_changed();
                    }
                }
                Some(Drag::Resize { t0, dl }) => {
                    let raw = t - t0;
                    let ndl = match self.studio.snap {
                        Some(g) => ((raw / g.ticks() as f32).round() * g.ticks() as f32) as i64,
                        None => raw as i64,
                    };
                    if ndl != dl {
                        let orig = self.studio.pr.orig.clone();
                        let sel = self.studio.pr.sel.clone();
                        let min_len = self.studio.snap.map(|g| g.ticks()).unwrap_or(PPQ / 16).min(PPQ / 4) as i64;
                        let mut last = 0;
                        if let Some(c) = self.pr_clip() {
                            for (i, n) in c.notes.iter_mut().enumerate() {
                                if sel.get(i).copied().unwrap_or(false) {
                                    if let Some(o) = orig.get(i) {
                                        n.len = (o.len as i64 + ndl).max(min_len) as u32;
                                        last = n.len;
                                    }
                                }
                            }
                        }
                        if last > 0 {
                            self.studio.pr.new_len = last;
                        }
                        self.studio.pr.drag = Some(Drag::Resize { t0, dl: ndl });
                        self.pr_changed();
                    }
                }
                Some(Drag::Draw { idx }) => {
                    let snapped = self.studio.snap_tick(t);
                    let min_len = self.studio.snap.map(|g| g.ticks()).unwrap_or(PPQ / 16);
                    let mut nl = None;
                    if let Some(c) = self.pr_clip() {
                        if let Some(n) = c.notes.get_mut(idx) {
                            let len = snapped.saturating_sub(n.start).max(min_len);
                            // only longer than the default when dragged right
                            if snapped > n.start + min_len || len != n.len {
                                if t > n.start as f32 + min_len as f32 * 0.5 {
                                    n.len = len;
                                    nl = Some(len);
                                }
                            }
                        }
                    }
                    if let Some(l) = nl {
                        self.studio.pr.new_len = l;
                        self.pr_changed();
                    }
                }
                Some(Drag::Box { from }) => {
                    let r = Rect::from_two_pos(from, pp);
                    painter.rect_filled(r, 0.0, Color32::from_rgba_unmultiplied(0xe3, 0xa3, 0x3b, 22));
                    painter.rect_stroke(r, 0.0, stk(1.0, ACCENT), StrokeKind::Inside);
                    let (ta, tb) = (t_of(r.min.x), t_of(r.max.x));
                    let (ka, kb) = (k_of(r.max.y), k_of(r.min.y));
                    let base = if shift { self.studio.pr.sel.clone() } else { vec![false; clip.notes.len()] };
                    let mut s = base;
                    s.resize(clip.notes.len(), false);
                    for (i, n) in clip.notes.iter().enumerate() {
                        let k = n.key as i32;
                        if k >= ka && k <= kb && (n.start + n.len) as f32 >= ta && (n.start as f32) <= tb {
                            s[i] = true;
                        }
                    }
                    self.studio.pr.sel = s;
                }
                Some(Drag::Pan { sx, sk, from }) => {
                    self.studio.pr.scroll_x = (sx - (pp.x - from.x) / ppt).max(0.0);
                    self.studio.pr.top_key = (sk + (pp.y - from.y) / kh).clamp(rows.min(127.0), 127.0);
                }
                _ => {}
            }
        }
        if resp.drag_stopped() && !pinching {
            if matches!(self.studio.pr.drag, Some(Drag::Move { .. }) | Some(Drag::Resize { .. }) | Some(Drag::Draw { .. })) {
                // keep notes in time order; the selection follows them
                let sel = self.studio.pr.sel.clone();
                if let Some(c) = self.pr_clip() {
                    let mut pairs: Vec<(Note, bool)> = c.notes.iter().copied().zip(sel.iter().copied().chain(std::iter::repeat(false))).collect();
                    pairs.sort_by_key(|(n, _)| (n.start, n.key));
                    c.notes = pairs.iter().map(|p| p.0).collect();
                    let s: Vec<bool> = pairs.iter().map(|p| p.1).collect();
                    self.studio.pr.sel = s;
                }
            }
            self.studio.pr.drag = None;
        }
        // plain click on a note selects it (and only it); on empty space clears the selection
        if resp.clicked() && !pinching {
            if let Some(pp) = resp.interact_pointer_pos() {
                match hit(&clip, pp) {
                    Some((i, _)) => {
                        if !(shift || cmd) {
                            self.studio.pr.sel.iter_mut().for_each(|s| *s = false);
                        }
                        if let Some(s) = self.studio.pr.sel.get_mut(i) {
                            *s = !*s || !(shift || cmd);
                        }
                        let n = clip.notes[i];
                        self.studio.pr.new_len = n.len;
                        self.studio.pr.new_vel = n.vel;
                        self.audition(n.key, n.vel);
                    }
                    None => {
                        if self.studio.pr.tool == Tool::Draw && !shift {
                            // a click without a drag in DRAW adds a note (drag_started didn't fire)
                            let k = k_of(pp.y);
                            if (0..=127).contains(&k) {
                                self.pr_checkpoint();
                                let start = self.studio.snap_floor(t_of(pp.x));
                                let len = self.studio.pr.new_len.max(1);
                                let vel = self.studio.pr.new_vel;
                                if let Some(c) = self.pr_clip() {
                                    c.notes.push(Note { key: k as u8, start, len, vel });
                                    c.notes.sort_by_key(|n| (n.start, n.key));
                                    if start + len > c.len {
                                        let bar = record::ticks_per_bar();
                                        c.len = (start + len).div_ceil(bar) * bar;
                                    }
                                }
                                self.studio.pr.sel.clear();
                                self.audition(k as u8, vel);
                                self.pr_changed();
                            }
                        } else {
                            self.studio.pr.sel.iter_mut().for_each(|s| *s = false);
                        }
                    }
                }
            }
        }
        if resp.double_clicked() && self.studio.pr.tool == Tool::Select {
            if let Some(pp) = resp.interact_pointer_pos() {
                if let Some((i, _)) = hit(&clip, pp) {
                    self.pr_checkpoint();
                    if let Some(c) = self.pr_clip() {
                        c.notes.remove(i);
                    }
                    self.studio.pr.sel.clear();
                    self.pr_changed();
                }
            }
        }
        // hover cursor
        if let Some(hp) = resp.hover_pos() {
            match hit(&clip, hp) {
                Some((_, true)) => ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal),
                Some((_, false)) => ui.ctx().set_cursor_icon(egui::CursorIcon::Grab),
                None => {}
            }
            let k = k_of(hp.y);
            if (0..=127).contains(&k) {
                painter.text(pos2(grid.max.x - 6.0, grid.min.y + 4.0), Align2::RIGHT_TOP, note_label(k as u8), FontId::proportional(10.0), DIM);
            }
        }
        // ---------------- the lane below
        self.pr_lane(ui, &painter, lane, lane_label, &x_of, &t_of, col);
    }

    #[allow(clippy::too_many_arguments)]
    fn pr_lane(&mut self, ui: &mut Ui, painter: &egui::Painter, lane: Rect, label: Rect, x_of: &dyn Fn(f32) -> f32, t_of: &dyn Fn(f32) -> f32, col: Color32) {
        let which = self.studio.pr.lane;
        painter.rect_filled(lane, 0.0, Color32::from_rgb(0x14, 0x15, 0x17));
        painter.rect_filled(label, 0.0, PANEL);
        painter.rect_stroke(lane.union(label), 0.0, stk(1.0, Color32::from_rgb(0x24, 0x26, 0x2a)), StrokeKind::Inside);
        painter.line_segment([pos2(lane.min.x, lane.min.y), pos2(lane.min.x, lane.max.y)], stk(1.0, Color32::from_rgb(0x24, 0x26, 0x2a)));
        // the lane switch: vertical segments in the key column, then Clear lane
        {
            let inner = label.shrink2(vec2(4.0, 4.0));
            let gap = 3.0;
            let bh = ((inner.height() - gap * 3.0) / 4.0).max(10.0);
            let mut y = inner.min.y;
            for (l, n) in [(Lane::Velocity, "VELOCITY"), (Lane::Bend, "BEND"), (Lane::Mod, "MOD")] {
                let on = self.studio.pr.lane == l;
                let r = Rect::from_min_size(pos2(inner.min.x, y), vec2(inner.width(), bh));
                let b = egui::Button::new(RichText::new(n).size(9.0).strong().color(if on { INK } else { DIM }))
                    .fill(if on { LIGHT } else { Color32::from_rgb(0x1d, 0x1e, 0x21) })
                    .stroke(stk(1.0, if on { LIGHT } else { Color32::from_rgb(0x34, 0x36, 0x3a) }))
                    .corner_radius(0.0);
                if ui.put(r, b).clicked() {
                    self.studio.pr.lane = l;
                }
                y += bh + gap;
            }
            let r = Rect::from_min_size(pos2(inner.min.x, y), vec2(inner.width(), bh));
            let b = egui::Button::new(RichText::new("Clear lane").size(9.0).color(DIM)).fill(Color32::from_rgb(0x1f, 0x20, 0x23)).stroke(stk(1.0, Color32::from_rgb(0x2a, 0x2b, 0x2e))).corner_radius(2.0);
            if ui.add_enabled_ui(which != Lane::Velocity, |ui| ui.put(r, b)).inner.on_hover_text("Remove every point of this lane").clicked() {
                self.pr_checkpoint();
                if let Some(c) = self.pr_clip() {
                    match which {
                        Lane::Bend => c.bend.clear(),
                        Lane::Mod => c.modw.clear(),
                        Lane::Velocity => {}
                    }
                }
                self.pr_changed();
            }
        }
        let Some(clip) = self.pr_clip().cloned() else { return };
        let which = self.studio.pr.lane;
        let h = lane.height() - 12.0;
        let base_y = lane.max.y - 6.0;
        // guides: 127 / 64 / 1 (velocity, mod wheel) or +/0/- (bend)
        let guides: [(f32, &str); 3] = if which == Lane::Bend { [(1.0, "+"), (0.5, "0"), (0.0, "-")] } else { [(1.0, "127"), (64.0 / 127.0, "64"), (1.0 / 127.0, "1")] };
        for (f, t) in guides {
            let y = base_y - f * h;
            painter.line_segment([pos2(lane.min.x, y), pos2(lane.max.x, y)], stk(1.0, Color32::from_rgb(0x1b, 0x1c, 0x1f)));
            let (pos, al) = if f >= 1.0 { (pos2(lane.max.x - 8.0, y + 2.0), Align2::RIGHT_TOP) } else { (pos2(lane.max.x - 8.0, y - 2.0), Align2::RIGHT_BOTTOM) };
            painter.text(pos, al, t, FontId::monospace(7.5), DIM.gamma_multiply(0.8));
        }
        let sel = self.studio.pr.sel.clone();
        let any = sel.iter().any(|s| *s);
        match which {
            Lane::Velocity => {
                for (i, n) in clip.notes.iter().enumerate() {
                    let x = x_of(n.start as f32);
                    if x < lane.min.x - 4.0 || x > lane.max.x {
                        continue;
                    }
                    let y = base_y - n.vel.clamp(0.0, 1.0) * h;
                    let s = sel.get(i).copied().unwrap_or(false);
                    let c = if s { ACCENT } else { col };
                    let pc = painter.with_clip_rect(lane);
                    pc.line_segment([pos2(x + 1.0, base_y + 4.0), pos2(x + 1.0, y)], stk(1.5, c));
                    pc.rect_filled(Rect::from_center_size(pos2(x + 1.0, y), vec2(7.0, 3.0)), 0.0, c);
                }
            }
            Lane::Bend | Lane::Mod => {
                let pts = if which == Lane::Bend { &clip.bend } else { &clip.modw };
                let to_y = |v: f32| if which == Lane::Bend { lane.center().y - v.clamp(-1.0, 1.0) * h / 2.0 } else { base_y - v.clamp(0.0, 1.0) * h };
                if which == Lane::Bend {
                    painter.line_segment([pos2(lane.min.x, lane.center().y), pos2(lane.max.x, lane.center().y)], stk(1.0, EDGE));
                }
                // step line: a value holds until the next point
                let start_v = if which == Lane::Bend { 0.0 } else { pts.first().map(|_| 0.0).unwrap_or(0.0) };
                let mut prev = (lane.min.x, to_y(start_v));
                let mut line = vec![];
                for p in pts.iter() {
                    let x = x_of(p.tick as f32).clamp(lane.min.x, lane.max.x);
                    line.push(pos2(x, prev.1));
                    let y = to_y(p.v);
                    line.push(pos2(x, y));
                    prev = (x, y);
                }
                line.push(pos2(lane.max.x, prev.1));
                painter.add(Shape::line(line, stk(1.5, MODC)));
                for p in pts.iter() {
                    let x = x_of(p.tick as f32);
                    if x >= lane.min.x && x <= lane.max.x {
                        painter.circle_filled(pos2(x, to_y(p.v)), 2.0, MODC);
                    }
                }
            }
        }
        let hint = match which {
            Lane::Velocity => "Drag up/down on a note's line to set how hard it plays",
            Lane::Bend => "Draw the pitch bend (middle = no bend). Right-drag erases",
            Lane::Mod => "Draw the mod wheel. Right-drag erases",
        };
        let resp = ui.interact(lane, Id::new("pr_lane"), Sense::click_and_drag()).on_hover_text(hint);
        let value_at = |y: f32| -> f32 {
            match which {
                Lane::Bend => ((lane.center().y - y) / (h / 2.0)).clamp(-1.0, 1.0),
                _ => ((base_y - y) / h).clamp(0.0, 1.0),
            }
        };
        let started = resp.drag_started() || resp.clicked() || resp.secondary_clicked() || resp.drag_started_by(egui::PointerButton::Secondary);
        let pinching = matches!(self.studio.pr.drag, Some(Drag::Pinch));
        if started && self.studio.pr.drag.is_none() && !pinching {
            self.pr_checkpoint();
            let erase = ui.input(|i| i.pointer.secondary_down()) || resp.secondary_clicked();
            self.studio.pr.drag = Some(if which == Lane::Velocity { Drag::Velocity } else { Drag::Paint { last: None, erase } });
        }
        let active = resp.dragged() || resp.clicked() || resp.secondary_clicked() || resp.drag_started();
        if let (true, Some(pp)) = (active, resp.interact_pointer_pos()) {
            let t = t_of(pp.x).max(0.0);
            let v = value_at(pp.y);
            match self.studio.pr.drag {
                Some(Drag::Velocity) => {
                    // the notes starting near the pointer (selected ones, if any are selected)
                    let tol = 5.0;
                    let mut nv = None;
                    if let Some(c) = self.pr_clip() {
                        for (i, n) in c.notes.iter_mut().enumerate() {
                            if any && !sel.get(i).copied().unwrap_or(false) {
                                continue;
                            }
                            if (x_of(n.start as f32) - pp.x).abs() <= tol {
                                n.vel = v.max(0.01);
                                nv = Some(n.vel);
                            }
                        }
                    }
                    if let Some(v) = nv {
                        self.studio.pr.new_vel = v;
                        self.pr_changed();
                    }
                }
                Some(Drag::Paint { last, erase }) => {
                    let step = (self.studio.snap.map(|g| g.ticks()).unwrap_or(PPQ / 4) / 4).max(PPQ / 32);
                    let tick = (t / step as f32).round() as u32 * step;
                    if let Some(c) = self.pr_clip() {
                        let pts = if which == Lane::Bend { &mut c.bend } else { &mut c.modw };
                        if erase {
                            let a = last.map(|l| l.0).unwrap_or(tick);
                            erase_points(pts, a.saturating_sub(step / 2), tick + step / 2);
                        } else {
                            let a = last.unwrap_or((tick, v));
                            paint_points(pts, a, (tick, v), step);
                        }
                    }
                    self.studio.pr.drag = Some(Drag::Paint { last: Some((tick, v)), erase });
                    self.pr_changed();
                }
                _ => {}
            }
        }
        if resp.drag_stopped() || resp.clicked() || resp.secondary_clicked() {
            if matches!(self.studio.pr.drag, Some(Drag::Velocity) | Some(Drag::Paint { .. })) {
                self.studio.pr.drag = None;
            }
        }
        let _ = Grid::Quarter;
    }
}
