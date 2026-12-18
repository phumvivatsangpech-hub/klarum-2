//! OSC page: a list of the sound sources (OSC A/B/C, SUB, NOISE) and one large editor for the
//! source picked there, the two filters on the right, envelopes / LFOs / macros / voicing below.
use super::*;

const SOURCES: [&str; 5] = ["OSC A", "OSC B", "OSC C", "SUB", "NOISE"];
const TOP_H: f32 = 276.0;

/// A section caption inside the editor ("PITCH", "WAVE", "UNISON").
fn sec(ui: &mut Ui, t: &str) {
    ui.label(RichText::new(t).size(9.0).strong().color(DIM));
}

fn route_text(f1: bool, f2: bool) -> &'static str {
    match (f1, f2) {
        (true, true) => "F1+2",
        (true, false) => "F1",
        (false, true) => "F2",
        _ => "OUT",
    }
}

fn db_text(v: f32) -> String {
    if v <= 0.0001 {
        "-inf".into()
    } else {
        format!("{:.1}", 20.0 * v.log10())
    }
}

/// Little picture of a source for the list.
fn mini_wave(ui: &Ui, r: Rect, pts: &[f32], on: bool) {
    let p = ui.painter();
    p.rect_filled(r, 0.0, WAVE_BG);
    let n = pts.len().max(2);
    let line: Vec<Pos2> = pts.iter().enumerate().map(|(i, v)| pos2(r.left() + 2.0 + i as f32 / (n - 1) as f32 * (r.width() - 4.0), r.center().y - v.clamp(-1.0, 1.0) * r.height() * 0.38)).collect();
    p.add(Shape::line(line, stk(1.2, if on { TEXT } else { Color32::from_rgb(0x55, 0x57, 0x5c) })));
}

impl SynthApp {
    pub(super) fn osc_tab(&mut self, ui: &mut Ui) {
        let bank = self.shared.bank.clone();
        let st = self.status.clone();
        let mut ch = false;
        ui.spacing_mut().item_spacing = vec2(4.0, 4.0);
        ui.horizontal_top(|ui| {
            let sel = &mut self.osc_sel;
            ch |= panel(ui, vec2(210.0, TOP_H), |ui| source_list(ui, &mut self.patch, &bank, sel));
            let w = (ui.available_width() - 342.0).clamp(560.0, 640.0);
            let names = &self.table_names;
            let sel = self.osc_sel;
            ch |= panel(ui, vec2(w, TOP_H), |ui| match sel {
                0..=2 => osc_editor(ui, &mut self.patch, &st, &bank, names, sel),
                3 => sub_editor(ui, &mut self.patch, &st),
                _ => noise_editor(ui, &mut self.patch, &st),
            });
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 4.0;
                for j in 0..NUM_FILTERS {
                    let cache = &mut self.fcache[j];
                    ch |= panel(ui, vec2(338.0, (TOP_H - 4.0) / 2.0), |ui| filter_panel(ui, &mut self.patch, &st, j, cache));
                }
            });
        });
        ch |= self.osc_bottom_row(ui, &st);
        let w = ui.available_width().clamp(300.0, 1228.0);
        self.keyboard(ui, vec2(w, 58.0), 36, 5);
        if ch {
            self.dirty = true;
        }
    }
}

fn source_list(ui: &mut Ui, p: &mut Patch, bank: &Bank, sel: &mut usize) -> bool {
    let mut ch = false;
    ui.horizontal(|ui| {
        sec(ui, "SOURCES");
        ui.label(RichText::new("tap to edit").size(8.5).color(Color32::from_rgb(0x5d, 0x5d, 0x5a)));
    });
    ui.spacing_mut().item_spacing.y = 3.0;
    for k in 0..5 {
        let (row, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 46.0), Sense::click());
        let is_sel = *sel == k;
        {
            let pt = ui.painter();
            pt.rect_filled(row, 1.0, if is_sel { Color32::from_rgb(0x26, 0x22, 0x19) } else { Color32::from_rgb(0x20, 0x21, 0x25) });
            pt.rect_stroke(row, 1.0, stk(if is_sel { 1.5 } else { 1.0 }, if is_sel { ACCENT } else { Color32::from_rgb(0x2d, 0x2f, 0x33) }), StrokeKind::Inside);
        }
        // power
        let mut pu = ui.new_child(UiBuilder::new().max_rect(Rect::from_min_size(row.min + vec2(5.0, 10.0), vec2(26.0, 26.0))));
        let on = match k {
            0..=2 => &mut p.osc[k].on,
            3 => &mut p.sub.on,
            _ => &mut p.noise.on,
        };
        ch |= power(&mut pu, on, 26.0);
        let on = *on;
        // name, what it plays
        let (sub, pts, route, level): (String, Vec<f32>, &str, f32) = match k {
            0..=2 => {
                let o = &p.osc[k];
                let shown = match o.table.strip_prefix("File:") {
                    Some(f) => std::path::Path::new(f).file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default(),
                    None => o.table.clone(),
                };
                let fr = bank.load(&o.table).preview_at(o.wt_pos);
                (shown, (0..64).map(|i| fr[i * 4]).collect(), route_text(o.to_f1, o.to_f2), o.level)
            }
            3 => {
                let s = &p.sub;
                let name = SUB_SHAPES.iter().find(|(x, _)| *x == s.shape).map(|(_, n)| *n).unwrap_or("?");
                let pts = (0..64)
                    .map(|i| {
                        let ph = i as f32 / 63.0;
                        match s.shape {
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
                        }
                    })
                    .collect();
                (format!("{name}  oct {}", s.octave), pts, if s.direct_out { "DIR" } else { route_text(s.to_f1, s.to_f2) }, s.level)
            }
            _ => {
                let nz = &p.noise;
                let name = NOISE_KINDS.iter().find(|(x, _)| *x == nz.kind).map(|(_, n)| *n).unwrap_or("?");
                let mut seed = 12345u32 + nz.kind as u32 * 77;
                let pts = (0..64)
                    .map(|_| {
                        seed ^= seed << 13;
                        seed ^= seed >> 17;
                        seed ^= seed << 5;
                        (seed as f32 / u32::MAX as f32) * 2.0 - 1.0
                    })
                    .collect();
                (name.to_string(), pts, route_text(nz.to_f1, nz.to_f2), nz.level)
            }
        };
        let pt = ui.painter();
        let tc = if on { TEXT } else { DIM };
        pt.text(row.min + vec2(38.0, 7.0), Align2::LEFT_TOP, SOURCES[k], FontId::proportional(12.0), tc);
        let subg = pt.layout_no_wrap(sub, FontId::proportional(9.5), DIM);
        pt.with_clip_rect(Rect::from_min_max(row.min, pos2(row.right() - 88.0, row.bottom()))).galley(row.min + vec2(38.0, 25.0), subg, DIM);
        let wr = Rect::from_min_size(pos2(row.right() - 86.0, row.top() + 6.0), vec2(46.0, 34.0));
        mini_wave(ui, wr, &pts, on);
        let pt = ui.painter();
        pt.text(pos2(row.right() - 34.0, row.top() + 8.0), Align2::LEFT_TOP, route, FontId::monospace(9.0), DIM);
        pt.text(pos2(row.right() - 34.0, row.bottom() - 8.0), Align2::LEFT_BOTTOM, db_text(level), FontId::monospace(9.0), if on { TEXT } else { Color32::from_rgb(0x55, 0x57, 0x5c) });
        if resp.clicked() {
            *sel = k;
        }
    }
    ch
}

/// Editor header: power, name and what comes after it.
fn head(ui: &mut Ui, on: &mut bool, name: &str, rest: impl FnOnce(&mut Ui) -> bool) -> bool {
    let mut ch = false;
    ui.horizontal(|ui| {
        ui.set_min_height(30.0);
        let r = led_button(ui, *on, "ON", 46.0, 28.0, LED);
        if r.clicked() {
            *on = !*on;
            ch = true;
        }
        ui.add_space(4.0);
        ui.label(RichText::new(name).size(15.0).strong().color(if *on { TEXT } else { DIM }));
        ui.add_space(10.0);
        ch |= rest(ui);
    });
    ui.add_space(2.0);
    let y = ui.cursor().top();
    let r = ui.max_rect();
    ui.painter().line_segment([pos2(r.left(), y), pos2(r.right(), y)], stk(1.0, Color32::from_rgb(0x2d, 0x2f, 0x33)));
    ui.add_space(4.0);
    ch
}

fn osc_editor(ui: &mut Ui, p: &mut Patch, st: &Status, bank: &Bank, names: &[String], i: usize) -> bool {
    let i8 = i as u8;
    let mut ch = false;
    let mut on = p.osc[i].on;
    let mut to = (p.osc[i].to_f1, p.osc[i].to_f2);
    ch |= head(ui, &mut on, SOURCES[i], |ui| {
        let mut c = false;
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            ui.label(RichText::new("WAVETABLE").size(8.0).strong().color(DIM));
            ui.horizontal(|ui| {
                let cur = p.osc[i].table.clone();
                let k = names.iter().position(|n| *n == cur);
                if button(ui, "<", Kind::Plain, 22.0, 22.0) && !names.is_empty() {
                    p.osc[i].table = names[k.map(|k| (k + names.len() - 1) % names.len()).unwrap_or(0)].clone();
                    c = true;
                }
                let shown = match cur.strip_prefix("File:") {
                    Some(f) => std::path::Path::new(f).file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default(),
                    None => cur.clone(),
                };
                ComboBox::from_id_salt(("tbl", i)).width(150.0).height(420.0).selected_text(RichText::new(shown).monospace().size(10.5)).show_ui(ui, |ui| {
                    for n in names {
                        if ui.selectable_label(*n == cur, n.as_str()).clicked() {
                            p.osc[i].table = n.clone();
                            c = true;
                        }
                    }
                });
                if button(ui, ">", Kind::Plain, 22.0, 22.0) && !names.is_empty() {
                    p.osc[i].table = names[k.map(|k| (k + 1) % names.len()).unwrap_or(0)].clone();
                    c = true;
                }
            });
        });
        ui.add_space(8.0);
        let frames = bank.load(&p.osc[i].table).frames.max(1);
        let pos = (p.osc[i].wt_pos + mod_offset(p, st, Dst::OscWtPos(i8))).clamp(0.0, 1.0);
        let fr = (pos * (frames - 1) as f32).round() as usize + 1;
        readout(ui, "FRAME", &format!("{fr} / {frames}"), "", 72.0, 30.0, Color32::from_rgb(0xef, 0xe9, 0xda));
        ui.add_space(8.0);
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            ui.label(RichText::new("TO FILTER").size(8.0).strong().color(DIM));
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 0.0;
                c |= tog(ui, &mut to.0, " F1 ");
                c |= tog(ui, &mut to.1, " F2 ");
            });
        });
        c
    });
    p.osc[i].on = on;
    p.osc[i].to_f1 = to.0;
    p.osc[i].to_f2 = to.1;
    ui.horizontal_top(|ui| {
        // wavetable view and warps
        ui.vertical(|ui| {
            let pos = (p.osc[i].wt_pos + mod_offset(p, st, Dst::OscWtPos(i8))).clamp(0.0, 1.0);
            let w1 = (p.osc[i].warp[0].mode, (p.osc[i].warp[0].amount + mod_offset(p, st, Dst::OscWarp1(i8))).clamp(0.0, 1.0));
            let w2 = (p.osc[i].warp[1].mode, (p.osc[i].warp[1].amount + mod_offset(p, st, Dst::OscWarp2(i8))).clamp(0.0, 1.0));
            let table = bank.load(&p.osc[i].table);
            wt_view(ui, &table, p.osc[i].on, pos, [w1, w2], vec2(248.0, 140.0));
            ui.horizontal(|ui| {
                for k in 0..2 {
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 1.0;
                        sec(ui, ["WARP 1", "WARP 2"][k]);
                        ch |= combo(ui, ("warp", i, k), 70.0, &mut p.osc[i].warp[k].mode, &WARP_MODES);
                    });
                    ch |= kd(ui, p, st, if k == 0 { Dst::OscWarp1(i8) } else { Dst::OscWarp2(i8) }, "AMOUNT");
                }
            });
        });
        ui.add_space(6.0);
        // pitch, wave, unison
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    sec(ui, "PITCH");
                    ui.horizontal(|ui| {
                        ch |= dv(ui, &mut p.osc[i].octave, -4, 4, "OCT");
                        ch |= dv(ui, &mut p.osc[i].semi, -12, 12, "SEM");
                    });
                });
                ch |= kd(ui, p, st, Dst::OscFine(i8), "FINE");
                ch |= kd(ui, p, st, Dst::OscPitch(i8), "COARSE");
                ch |= kd(ui, p, st, Dst::OscPan(i8), "PAN");
            });
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.set_width(88.0);
                    sec(ui, "WAVE");
                    ui.label(RichText::new("drag WT POS to move\nthrough the table").size(8.5).color(Color32::from_rgb(0x5d, 0x5d, 0x5a)));
                });
                ch |= kd(ui, p, st, Dst::OscWtPos(i8), "WT POS");
                ch |= kd(ui, p, st, Dst::OscLevel(i8), "LEVEL");
                ch |= kd(ui, p, st, Dst::OscPhase(i8), "PHASE");
                let info = Info::new("Random phase", 0.0, 1.0, 1.0, Curve::Lin, Unit::Pct);
                ch |= kr(ui, ("rand", i), &mut p.osc[i].rand_phase, &info, "RAND");
            });
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 2.0;
                    sec(ui, "UNISON");
                    ch |= combo(ui, ("dmode", i), 70.0, &mut p.osc[i].detune_mode, &DETUNE_MODES);
                    ch |= combo(ui, ("stack", i), 70.0, &mut p.osc[i].stack, &UNISON_STACKS);
                });
                ch |= dv(ui, &mut p.osc[i].unison, 1u32, MAX_UNISON as u32, "VOICES");
                ch |= kd(ui, p, st, Dst::OscDetune(i8), "DETUNE");
                ch |= kd(ui, p, st, Dst::OscBlend(i8), "BLEND");
                ch |= kd(ui, p, st, Dst::OscWidth(i8), "WIDTH");
                let info = Info::new("Unison WT spread", -1.0, 1.0, 0.0, Curve::Lin, Unit::Pct);
                ch |= kr(ui, ("uwt", i), &mut p.osc[i].uni_wt_spread, &info, "UNI WT");
            });
        });
    });
    ch
}

fn sub_editor(ui: &mut Ui, p: &mut Patch, st: &Status) -> bool {
    let mut ch = false;
    let mut on = p.sub.on;
    ch |= head(ui, &mut on, "SUB", |ui| {
        let mut c = false;
        ui.label(RichText::new("SHAPE").size(8.0).strong().color(DIM));
        c |= combo(ui, "subshape", 110.0, &mut p.sub.shape, &SUB_SHAPES);
        c
    });
    p.sub.on = on;
    ui.horizontal_top(|ui| {
        sub_wave(ui, p.sub.shape, vec2(248.0, 140.0), p.sub.on);
        ui.add_space(8.0);
        ui.vertical(|ui| {
            ui.horizontal(|ui| {
                ch |= dv(ui, &mut p.sub.octave, -4, 4, "OCT");
                ch |= kd(ui, p, st, Dst::SubLevel, "LEVEL");
                ch |= kd(ui, p, st, Dst::SubPan, "PAN");
            });
            ui.add_space(6.0);
            sec(ui, "ROUTING");
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 0.0;
                ch |= tog(ui, &mut p.sub.direct_out, " DIRECT OUT ");
                ui.add_space(8.0);
                ch |= tog(ui, &mut p.sub.to_f1, " F1 ");
                ch |= tog(ui, &mut p.sub.to_f2, " F2 ");
            });
            ui.label(RichText::new("DIRECT OUT skips the filters.").size(9.0).color(Color32::from_rgb(0x5d, 0x5d, 0x5a)));
        });
    });
    ch
}

fn noise_editor(ui: &mut Ui, p: &mut Patch, st: &Status) -> bool {
    let mut ch = false;
    let mut on = p.noise.on;
    ch |= head(ui, &mut on, "NOISE", |ui| {
        let mut c = false;
        ui.label(RichText::new("TYPE").size(8.0).strong().color(DIM));
        c |= combo(ui, "noisekind", 110.0, &mut p.noise.kind, &NOISE_KINDS);
        c
    });
    p.noise.on = on;
    ui.horizontal_top(|ui| {
        let (rect, _) = ui.allocate_exact_size(vec2(248.0, 140.0), Sense::hover());
        let pt = ui.painter_at(rect);
        pt.rect_filled(rect, 0.0, WAVE_BG);
        let mut seed = 12345u32 + p.noise.kind as u32 * 77;
        let pts: Vec<Pos2> = (0..=160)
            .map(|i| {
                seed ^= seed << 13;
                seed ^= seed >> 17;
                seed ^= seed << 5;
                let v = (seed as f32 / u32::MAX as f32) * 2.0 - 1.0;
                pos2(rect.left() + i as f32 / 160.0 * rect.width(), rect.center().y - v * rect.height() * 0.4)
            })
            .collect();
        pt.add(Shape::line(pts, stk(1.0, if p.noise.on { ACCENT } else { DIM })));
        ui.add_space(8.0);
        ui.vertical(|ui| {
            ui.horizontal(|ui| {
                ch |= kd(ui, p, st, Dst::NoiseLevel, "LEVEL");
                ch |= kd(ui, p, st, Dst::NoisePitch, "PITCH");
                ch |= kd(ui, p, st, Dst::NoisePan, "PAN");
            });
            ui.add_space(6.0);
            sec(ui, "ROUTING");
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 0.0;
                ch |= tog(ui, &mut p.noise.keytrack, " KEY TRACK ");
                ui.add_space(8.0);
                ch |= tog(ui, &mut p.noise.to_f1, " F1 ");
                ch |= tog(ui, &mut p.noise.to_f2, " F2 ");
            });
        });
    });
    ch
}
