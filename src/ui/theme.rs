//! The look shared by every page: graphite panels, one amber accent (selected / needs action),
//! red only for recording, green only for meters and power LEDs, monospace values.
//! Sizes are logical px (the screen is scaled so it is 1240 wide).
use super::*;

/// Amber, dimmed: the fill behind a selected item.
pub const ACCENT_BG: Color32 = Color32::from_rgb(0x33, 0x29, 0x1a);
/// Off-white: the "on" segment of a switch and the main button of a row.
pub const LIGHT: Color32 = Color32::from_rgb(0xd8, 0xd6, 0xcf);
/// Buttons and their border.
pub const BTN: Color32 = Color32::from_rgb(0x2a, 0x2b, 0x30);
pub const BTN_EDGE: Color32 = Color32::from_rgb(0x39, 0x3b, 0x40);
/// Recessed read-outs and text fields.
pub const FIELD: Color32 = Color32::from_rgb(0x11, 0x12, 0x13);
/// Green of power LEDs and meters.
pub const LED: Color32 = Color32::from_rgb(0x6f, 0xae, 0x4e);
pub const LED_OFF: Color32 = Color32::from_rgb(0x3c, 0x3d, 0x40);
pub const RED: Color32 = Color32::from_rgb(0xd8, 0x43, 0x2e);
pub const DANGER: Color32 = Color32::from_rgb(0xec, 0x8a, 0x78);
/// Text on light or amber fills.
pub const INK: Color32 = Color32::from_rgb(0x16, 0x16, 0x16);

#[derive(Clone, Copy, PartialEq)]
pub enum Kind {
    Plain,
    /// amber fill: the one thing to do next
    Primary,
    /// off-white fill: the main button of a bar (EXPORT)
    Light,
    /// amber outline: suggested
    Accent,
    /// red text: removes something
    Danger,
    /// no fill: rarely used
    Ghost,
}

/// A button in the shared style, `h` tall (0: the default height).
pub fn btn(text: impl Into<String>, kind: Kind, w: f32, h: f32) -> egui::Button<'static> {
    let t = RichText::new(text.into()).size(11.5).strong();
    let (fill, edge, col) = match kind {
        Kind::Plain => (BTN, BTN_EDGE, TEXT),
        Kind::Primary => (ACCENT, ACCENT, INK),
        Kind::Light => (LIGHT, LIGHT, INK),
        Kind::Accent => (ACCENT_BG, ACCENT, ACCENT),
        Kind::Danger => (Color32::from_rgb(0x26, 0x19, 0x1a), Color32::from_rgb(0x5a, 0x2b, 0x23), DANGER),
        Kind::Ghost => (Color32::TRANSPARENT, Color32::from_rgb(0x2f, 0x31, 0x35), DIM),
    };
    egui::Button::new(t.color(col)).fill(fill).stroke(stk(1.0, edge)).corner_radius(3.0).min_size(vec2(w, if h > 0.0 { h } else { 24.0 }))
}

/// Adds a button; true when tapped.
pub fn button(ui: &mut Ui, text: impl Into<String>, kind: Kind, w: f32, h: f32) -> bool {
    ui.add(btn(text, kind, w, h)).clicked()
}

/// A toggle with a small square LED (amber when on) and its name. Returns true when it changed.
pub fn led_toggle(ui: &mut Ui, v: &mut bool, text: &str, w: f32, h: f32) -> bool {
    let r = led_button(ui, *v, text, w, h, ACCENT);
    if r.clicked() {
        *v = !*v;
        true
    } else {
        false
    }
}

/// A button with an LED square of colour `led` when `on`.
pub fn led_button(ui: &mut Ui, on: bool, text: &str, w: f32, h: f32, led: Color32) -> Response {
    let font = FontId::proportional(11.5);
    let galley = ui.painter().layout_no_wrap(text.to_string(), font.clone(), TEXT);
    let w = w.max(galley.size().x + 34.0);
    let (rect, resp) = ui.allocate_exact_size(vec2(w, h), Sense::click());
    let p = ui.painter();
    let hov = resp.hovered();
    let fill = if on { Color32::from_rgb(0x2c, 0x2a, 0x25) } else if hov { Color32::from_rgb(0x30, 0x31, 0x36) } else { BTN };
    let edge = if on { Color32::from_rgb(0x4c, 0x44, 0x34) } else { BTN_EDGE };
    p.rect_filled(rect, 3.0, fill);
    p.rect_stroke(rect, 3.0, stk(1.0, edge), StrokeKind::Inside);
    let sq = Rect::from_center_size(pos2(rect.left() + 13.0, rect.center().y), vec2(7.0, 7.0));
    p.rect_filled(sq, 0.0, if on { led } else { LED_OFF });
    p.text(pos2(rect.left() + 24.0, rect.center().y), Align2::LEFT_CENTER, text, font, if on { TEXT } else { DIM });
    resp
}

/// Segmented switch: adjacent buttons, the chosen one off-white. Returns the tapped index.
pub fn segmented(ui: &mut Ui, items: &[&str], cur: usize, w: f32, h: f32) -> Option<usize> {
    let mut hit = None;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        for (i, n) in items.iter().enumerate() {
            let on = i == cur;
            let b = egui::Button::new(RichText::new(*n).size(11.5).strong().color(if on { INK } else { DIM }))
                .fill(if on { LIGHT } else { Color32::from_rgb(0x1d, 0x1e, 0x21) })
                .stroke(stk(1.0, if on { LIGHT } else { Color32::from_rgb(0x34, 0x36, 0x3a) }))
                .corner_radius(0.0)
                .min_size(vec2(w, h));
            if ui.add(b).clicked() {
                hit = Some(i);
            }
        }
    });
    hit
}

/// Small caps-style caption over a group of controls.
pub fn caption(ui: &mut Ui, text: &str) -> Response {
    ui.label(RichText::new(text).size(8.5).strong().color(DIM))
}

/// A recessed box with a monospace value, a caption above and an optional second line.
pub fn readout(ui: &mut Ui, cap: &str, value: &str, sub: &str, w: f32, h: f32, col: Color32) -> Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(w, h), Sense::click());
    let p = ui.painter();
    p.rect_filled(rect, 2.0, FIELD);
    p.rect_stroke(rect, 2.0, stk(1.0, Color32::from_rgb(0x2a, 0x2c, 0x30)), StrokeKind::Inside);
    if cap.is_empty() {
        p.text(pos2(rect.left() + 8.0, rect.center().y), Align2::LEFT_CENTER, value, FontId::monospace(15.0), col);
    } else {
        p.text(rect.left_top() + vec2(8.0, 4.0), Align2::LEFT_TOP, cap, FontId::proportional(8.0), DIM);
        p.text(pos2(rect.left() + 8.0, rect.bottom() - 4.0), Align2::LEFT_BOTTOM, value, FontId::monospace(13.0), col);
    }
    if !sub.is_empty() {
        p.text(pos2(rect.right() - 8.0, rect.bottom() - 5.0), Align2::RIGHT_BOTTOM, sub, FontId::monospace(9.5), DIM);
    }
    resp
}

/// A flat panel with an optional caption in its top-left corner; returns the inner area result.
pub fn section<R>(ui: &mut Ui, cap: &str, add: impl FnOnce(&mut Ui) -> R) -> R {
    Frame::new()
        .fill(PANEL)
        .stroke(stk(1.0, Color32::from_rgb(0x26, 0x28, 0x2b)))
        .corner_radius(2.0)
        .inner_margin(Margin::same(6))
        .show(ui, |ui| {
            if !cap.is_empty() {
                caption(ui, cap);
            }
            add(ui)
        })
        .inner
}

/// Segmented stereo-ish meter (one column) in `rect`, level 0..1 (1 = 0 dBFS).
pub fn meter(p: &egui::Painter, rect: Rect, level: f32) {
    let n = ((rect.height() / 4.0) as usize).max(4);
    let seg = rect.height() / n as f32;
    let lit = (level.clamp(0.0, 1.0) * n as f32).round() as usize;
    for i in 0..n {
        let y1 = rect.bottom() - i as f32 * seg;
        let r = Rect::from_min_max(pos2(rect.left(), y1 - seg + 1.0), pos2(rect.right(), y1));
        let f = i as f32 / n as f32;
        let on_col = if f > 0.92 { RED } else if f > 0.72 { ACCENT } else { LED };
        let col = if i < lit { on_col } else { Color32::from_rgb(0x1d, 0x2a, 0x1a).gamma_multiply(if f > 0.72 { 0.8 } else { 1.0 }) };
        p.rect_filled(r, 0.0, col);
    }
}

/// A square power button holding only an LED (green when on).
pub fn power(ui: &mut Ui, on: &mut bool, size: f32) -> bool {
    let (r, resp) = ui.allocate_exact_size(vec2(size, size), Sense::click());
    let p = ui.painter();
    p.rect_filled(r, 2.0, if resp.hovered() { Color32::from_rgb(0x30, 0x31, 0x36) } else { BTN });
    p.rect_stroke(r, 2.0, stk(1.0, BTN_EDGE), StrokeKind::Inside);
    p.rect_filled(Rect::from_center_size(r.center(), vec2(8.0, 8.0)), 0.0, if *on { LED } else { LED_OFF });
    if resp.on_hover_text("On / off").clicked() {
        *on = !*on;
        true
    } else {
        false
    }
}

