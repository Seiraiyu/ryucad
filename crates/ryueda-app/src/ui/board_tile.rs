//! The Board tile (design 1035): the board the window shows, drawn by
//! [`crate::ui::board::Gpu`] into a texture egui shows, as ryucad-app's
//! viewport (`ui/view.rs`): registered once as a native texture, updated
//! after. Without a wgpu state (`--smoke`) it says boards need a GPU.

use crate::core::board::{Board, Look, Looks, Preset, Side, Single, alt_pick};
use crate::core::paint::board_marks;
use crate::core::window::BoardShown;
use crate::core::window::{Mode, Window};
use crate::ui::board::{Frame, Gpu};
use crate::ui::canvas::REACH;
use crate::ui::plain;
use eframe::egui;
use eframe::egui_wgpu::{RenderState, wgpu};
use ryu_app::canvas::{Camera, navigate};

/// What the tile keeps between frames: its pass and its texture.
#[derive(Default)]
pub struct Kept {
    gpu: Option<Gpu>,
    /// Why this card can't draw the board, once it has refused.
    cant: plain::Refusal,
    texture: Option<egui::TextureId>,
    /// Where the last plain click landed and what it took: the next one
    /// there, the board not moved since, takes the next thing (#2016).
    step: Option<(egui::Pos2, Camera, String)>,
}

/// A click further than this from the last one starts over, in points.
const SAME_SPOT: f32 = 4.0;

/// The whole board on a screen of `px` points, y up, in millimetres.
fn fit(b: &Board, px: [f64; 2]) -> Camera {
    fit_box(b.bbox, px)
}

/// A box (nm) on a screen of `px` points, y up, in millimetres.
fn fit_box(b: [i64; 4], px: [f64; 2]) -> Camera {
    let mm = |nm: i64| nm as f64 / 1e6;
    let mut c = Camera::fit([mm(b[2] - b[0]), mm(b[3] - b[1])], px);
    c.centre = [mm(b[0] + b[2]) / 2.0, mm(b[1] + b[3]) / 2.0];
    c
}

/// The strip over the board: the side it is seen from, the presets, and
/// a menu of every layer with its colour.
fn strip(ui: &mut egui::Ui, b: &mut BoardShown) {
    ui.horizontal(|ui| {
        for (side, title) in [(Side::Top, "Top"), (Side::Bottom, "Bottom")] {
            if ui
                .selectable_label(b.side == side, title)
                .on_hover_text(format!("See the board from the {} (B flips)", side.name()))
                .clicked()
            {
                b.side = side;
            }
        }
        ui.separator();
        for p in Preset::ALL {
            if ui
                .selectable_label(b.layers.preset == p, p.title())
                .clicked()
            {
                b.layers.choose(p);
            }
        }
        ui.separator();
        let Some(scene) = b.scene.as_ref() else {
            return;
        };
        ui.menu_button("Layers", |ui| {
            for l in &scene.layers {
                ui.horizontal(|ui| {
                    let (rect, _) =
                        ui.allocate_exact_size(egui::vec2(12.0, 12.0), egui::Sense::hover());
                    let [r, g, bl] = l.colour;
                    ui.painter()
                        .rect_filled(rect, 2.0, egui::Color32::from_rgb(r, g, bl));
                    let mut on = b.layers.shows(l, b.side);
                    if ui.checkbox(&mut on, &l.name).changed() {
                        b.layers.set(&l.name, on);
                    }
                });
            }
        });
    });
}

/// A layer's word on the layer bar: `top`, `in1`, `bottom`; any other
/// layer by its name.
pub fn short(name: &str) -> &str {
    name.strip_prefix("copper.").unwrap_or(name)
}

/// A layer's swatch: a button in its colour.
fn swatch(ui: &mut egui::Ui, name: &str, colour: [u8; 3], alpha: u8) -> egui::Response {
    let (rect, r) = ui.allocate_exact_size(egui::vec2(12.0, 12.0), egui::Sense::click());
    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, format!("{name} colour")));
    let [red, green, blue] = colour;
    ui.painter().rect_filled(
        rect,
        2.0,
        egui::Color32::from_rgba_unmultiplied(red, green, blue, alpha.max(40)),
    );
    r.on_hover_text(format!("{name}: colour and transparency"))
}

/// What a swatch opens: the layer's colour, its opacity, and a copper
/// layer's pours as outlines. A change comes back, and whether it was the
/// board render's colour taken again, which ends the choosing.
///
/// Red, green and blue are sliders here: egui's picker button opens a
/// popup of its own, which closed this one (#2155), and its picker draws
/// a glyph the window's fonts don't have.
fn look_controls(
    ui: &mut egui::Ui,
    name: &str,
    colour: [u8; 3],
    alpha: u8,
    look: Look,
) -> Option<(Look, bool)> {
    let mut out = None;
    let mut c = colour;
    let mut moved = false;
    for (v, channel) in c.iter_mut().zip(["Red", "Green", "Blue"]) {
        moved |= ui
            .add(egui::Slider::new(v, 0..=255).text(channel))
            .changed();
    }
    if moved {
        out = Some(Look {
            colour: Some(c),
            ..look
        });
    }
    let mut a = alpha;
    if ui
        .add(egui::Slider::new(&mut a, 0..=255).text("Opacity"))
        .changed()
    {
        out = Some(Look {
            alpha: Some(a),
            ..look
        });
    }
    if name.starts_with("copper.") {
        let mut o = look.outlined;
        if ui.checkbox(&mut o, "Pours as outlines").changed() {
            out = Some(Look {
                outlined: o,
                ..look
            });
        }
    }
    if ui.button("Board render's colour").clicked() {
        return Some((Look::default(), true));
    }
    out.map(|l| (l, false))
}

/// A swatch with its controls in a menu.
fn swatch_menu(
    ui: &mut egui::Ui,
    name: &str,
    colour: [u8; 3],
    alpha: u8,
    look: Look,
) -> Option<(String, Look)> {
    let r = swatch(ui, name, colour, alpha);
    let mut out = None;
    egui::Popup::menu(&r)
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
        .show(|ui| {
            if let Some((l, done)) = look_controls(ui, name, colour, alpha, look) {
                out = Some((name.to_owned(), l));
                if done {
                    ui.close();
                }
            }
        });
    out
}

/// The layer bar (ryueda 19.B, #1582): each copper layer in stack order
/// with its swatch, the current one chosen by a click (`+` and `-` step
/// it); single-layer mode's state (Shift+S); and More, every other layer
/// shown or hidden with its swatch. A swatch's change comes back.
fn layer_bar(ui: &mut egui::Ui, b: &mut BoardShown, looks: &Looks) -> Option<(String, Look)> {
    let scene = b.scene.as_ref()?;
    let current = b.layers.current(scene, b.side).map(str::to_owned);
    let mut changed = None;
    let mut chosen = None;
    let mut single = b.layers.single;
    let mut shows: Vec<(String, bool)> = Vec::new();
    ui.horizontal(|ui| {
        for name in &scene.copper {
            let Some(l) = scene.layers.iter().find(|l| &l.name == name) else {
                continue;
            };
            let look = looks.of(name);
            let colour = look.colour.unwrap_or(l.colour);
            if let Some(c) = swatch_menu(ui, name, colour, look.alpha.unwrap_or(l.alpha), look) {
                changed = Some(c);
            }
            if ui
                .selectable_label(current.as_deref() == Some(name.as_str()), short(name))
                .on_hover_text(format!("Make {name} the current layer (+ and - step)"))
                .clicked()
            {
                chosen = Some(name.clone());
            }
        }
        ui.separator();
        if ui
            .selectable_label(single != Single::Off, single.title())
            .on_hover_text(
                "Single layer mode (Shift+S): every layer, the others dimmed, or the others hidden",
            )
            .clicked()
        {
            single = single.next();
        }
        // egui holds one popup open at a time, so a swatch here unfolds its
        // controls under its row, in this menu, which clicks don't close.
        let stays = egui::containers::menu::MenuConfig::new()
            .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside);
        let more = egui::containers::menu::MenuButton::new("More").config(stays);
        more.ui(ui, |ui| {
            let id = ui.scope_id().with("unfolded");
            let mut unfolded: Option<String> = ui.data(|d| d.get_temp(id));
            for l in scene
                .layers
                .iter()
                .filter(|l| !scene.copper.contains(&l.name))
            {
                let look = looks.of(&l.name);
                let colour = look.colour.unwrap_or(l.colour);
                let alpha = look.alpha.unwrap_or(l.alpha);
                ui.horizontal(|ui| {
                    if !l.cut && swatch(ui, &l.name, colour, alpha).clicked() {
                        let open = unfolded.as_ref() == Some(&l.name);
                        unfolded = (!open).then(|| l.name.clone());
                    }
                    let mut on = b.layers.shows(l, b.side);
                    if ui.checkbox(&mut on, &l.name).changed() {
                        shows.push((l.name.clone(), on));
                    }
                });
                if unfolded.as_ref() == Some(&l.name)
                    && let Some((k, done)) = look_controls(ui, &l.name, colour, alpha, look)
                {
                    changed = Some((l.name.clone(), k));
                    if done {
                        unfolded = None;
                    }
                }
            }
            ui.data_mut(|d| match unfolded {
                Some(u) => {
                    d.insert_temp(id, u);
                }
                None => {
                    d.remove::<String>(id);
                }
            });
        });
    });
    if let Some(c) = chosen {
        b.layers.current = Some(c);
    }
    b.layers.single = single;
    for (name, on) in shows {
        b.layers.set(&name, on);
    }
    changed
}

/// The board's compare bar: its compare's counts and colours, and why
/// the revision's board doesn't check when it doesn't (plan 14.B).
fn board_bar(w: &Window, rev: &str) -> crate::ui::canvas::Bar {
    let c = w
        .board
        .as_ref()
        .and_then(|b| b.scene.as_ref())
        .and_then(|s| s.compare.as_ref());
    let colour = |c: [u8; 3]| egui::Color32::from_rgb(c[0], c[1], c[2]);
    crate::ui::canvas::Bar {
        counts: c.map(|c| c.counts),
        diff: c.map(|c| crate::core::scene::DiffColours {
            added: colour(c.added),
            changed: colour(c.changed),
            removed: colour(c.removed),
        }),
        invalid: c.and_then(|c| c.invalid.as_ref()).map(|e| {
            format!(
                "{rev}'s board doesn't check: {}",
                e["message"].as_str().unwrap_or_default()
            )
        }),
    }
}

pub fn show(ui: &mut egui::Ui, w: &mut Window, gpu: Option<&RenderState>, kept: &mut Kept) {
    // What `view.set` sends of the board: sent again when this frame
    // moves it.
    let view = |w: &Window| {
        w.board
            .as_ref()
            .map(|b| (b.id.clone(), b.side, b.layers.clone(), b.camera))
    };
    let before = view(w);
    let me = w.me().to_owned();
    // The compare bar, as over the sheet, with the board's counts (plan
    // 14.B); none while peeking a merge's side.
    if let (None, Some(rev)) = (w.peek.as_ref(), w.blink.of.clone()) {
        let bar = board_bar(w, &rev);
        crate::ui::canvas::compare_bar(ui, w, &rev, bar);
    }
    let mut look = None;
    if let Some(b) = w.board.as_mut() {
        strip(ui, b);
        look = layer_bar(ui, b, &w.board_looks);
    }
    if let Some((layer, l)) = look {
        w.set_board_look(&layer, l);
    }
    // The selection filter (ryueda 19.C): what a click, hover or box
    // picks.
    let filter = w.filter.clone();
    let keep = |k: &str| filter.board(k);
    let size = ui.available_size();
    let (rect, r) = ui.allocate_exact_size(size, egui::Sense::click_and_drag());
    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Image, true, "Board"));
    let px = [f64::from(rect.width()), f64::from(rect.height())];
    let Some(b) = w.board.as_mut() else {
        ui.painter_at(rect)
            .rect_filled(rect, 0.0, ui.visuals().extreme_bg_color);
        ui.put(rect, egui::Label::new("Open a board from the Navigator"));
        return;
    };
    b.hovered = r.hovered();
    let mut drawn = false;
    let mut clicked: Option<(Option<String>, bool)> = None;
    let mut boxed: Option<(Vec<String>, Mode)> = None;
    if let (Some(scene), Some(cut)) = (b.scene.as_ref(), b.cut.as_ref()) {
        let mut cam = b.camera.unwrap_or_else(|| fit(scene, px));
        if let Some(f) = b.frame.take() {
            cam = fit_box(f, px);
        }
        if r.double_clicked() {
            cam = fit(scene, px);
            kept.step = None;
        }
        // From below the board is mirrored about the camera's centre:
        // navigate the mirror image, so a drag still moves it with the
        // pointer.
        let mirror = b.side == Side::Bottom;
        if mirror {
            cam.centre[0] = -cam.centre[0];
        }
        navigate(ui, &r, rect, &mut cam);
        if mirror {
            cam.centre[0] = -cam.centre[0];
        }
        b.camera = Some(cam);
        // The pointer on the board, in nm: through the camera, and the
        // mirror from below.
        let to_board = |q: egui::Pos2| -> [i64; 2] {
            let [mut x, y] = cam.to_sheet(
                [f64::from(q.x - rect.left()), f64::from(q.y - rect.top())],
                px,
            );
            if mirror {
                x = 2.0 * cam.centre[0] - x;
            }
            [(x * 1e6).round() as i64, (y * 1e6).round() as i64]
        };
        let reach = (REACH / cam.zoom * 1e6).round() as i64;
        let alt = ui.input(|i| i.modifiers.alt);
        let visible: Vec<String> = b
            .layers
            .visible(scene, b.side)
            .iter()
            .map(|l| l.name.clone())
            .collect();
        let current = b.layers.current(scene, b.side).map(str::to_owned);
        let under = |q: egui::Pos2| {
            crate::core::board::pick_kept(
                scene,
                &visible,
                current.as_deref(),
                to_board(q),
                reach,
                &keep,
            )
            .map(|x| if alt { alt_pick(scene, x) } else { x })
        };
        let hovered = r.hover_pos().and_then(under);
        if let Some(h) = hovered.clone() {
            let tip = match scene.owners.get(&h) {
                Some(o) => format!(
                    "{}\n{}\nnet {}",
                    o.kind,
                    o.reference,
                    o.net.as_deref().map_or_else(
                        || "none".to_owned(),
                        |n| crate::core::board::net_label(&scene.nets, n)
                    )
                ),
                None => match crate::core::board::net_of(&h) {
                    Some(n) => format!("net\n{}", crate::core::board::net_label(&scene.nets, n)),
                    None => h.clone(),
                },
            };
            // At the pointer, as the sheet's: the tile is one widget.
            r.clone().on_hover_ui_at_pointer(|ui| {
                ui.label(tip);
            });
        }
        // The second click of a fast pair fits the board and the third
        // does nothing: neither moves the selection the first made.
        if r.clicked() && !r.double_clicked() && !r.triple_clicked() {
            let mods = ui.input(|i| i.modifiers);
            let add = mods.shift || mods.command;
            let at = r.interact_pointer_pos();
            let mut took = at.and_then(under);
            if let (Some(q), false, false) = (at, add, alt) {
                if let Some((was, seen, last)) = &kept.step
                    && was.distance(q) <= SAME_SPOT
                    && *seen == cam
                    && w.selection == [last.as_str()]
                {
                    let all = crate::core::board::stack_at(
                        scene,
                        &visible,
                        current.as_deref(),
                        to_board(q),
                        reach,
                        &keep,
                    );
                    if let Some(i) = all.iter().position(|x| x == last) {
                        took = Some(all[(i + 1) % all.len()].clone());
                    }
                }
                kept.step = took.clone().map(|x| (q, cam, x));
            } else {
                kept.step = None;
            }
            clicked = Some((took, add));
        }
        // A right click picks what is under it for the context menu
        // (ryueda 19.A), unless it is selected already.
        if r.secondary_clicked()
            && let Some(u) = r.interact_pointer_pos().and_then(under)
            && !w.selection.contains(&u)
        {
            clicked = Some((Some(u), false));
        }
        if let Some(why) = kept.cant.of(rect.size(), &scene.revision) {
            plain::cant_draw(ui, rect, "boards", why);
        } else if let Some(rs) = gpu {
            let marks = board_marks(
                scene,
                &w.nav,
                &me,
                &w.selection,
                hovered.as_deref(),
                &w.people,
                std::time::Instant::now(),
            )
            .into_iter()
            .map(|(o, c)| (o, [c.r(), c.g(), c.b()]))
            .collect();
            let drawing = b
                .layers
                .frame(scene, b.side, &w.board_looks, cut, &mut b.strokes);
            let frame = Frame {
                cut,
                background: scene.background,
                layers: drawing.layers,
                extra: drawing.extra,
                only: drawing.only,
                camera: cam,
                screen: px,
                mirror,
                marks,
                tints: crate::core::paint::board_tints(scene)
                    .into_iter()
                    .map(|(o, c)| (o, [c.r(), c.g(), c.b()]))
                    .collect(),
                compare: crate::ui::board::compare_groups(scene),
            };
            let ppp = ui.ctx().pixels_per_point();
            let size_px = [
                (rect.width() * ppp).round().max(1.0) as u32,
                (rect.height() * ppp).round().max(1.0) as u32,
            ];
            let gpu = &mut kept.gpu;
            let picture = plain::tried(&rs.device, || {
                gpu.get_or_insert_with(|| Gpu::new(&rs.device, &rs.adapter))
                    .render(&rs.device, &rs.queue, size_px, &frame)
            });
            match picture {
                Ok(view) => {
                    let mut renderer = rs.renderer.write();
                    let id = match kept.texture {
                        Some(id) => {
                            renderer.update_egui_texture_from_wgpu_texture(
                                &rs.device,
                                view,
                                wgpu::FilterMode::Linear,
                                id,
                            );
                            id
                        }
                        None => *kept.texture.insert(renderer.register_native_texture(
                            &rs.device,
                            view,
                            wgpu::FilterMode::Linear,
                        )),
                    };
                    let uv = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0));
                    ui.painter_at(rect)
                        .image(id, rect, uv, egui::Color32::WHITE);
                    drawn = true;
                }
                Err(why) => {
                    // What it had made by then may be no good.
                    kept.gpu = None;
                    let why = kept.cant.keep(rect.size(), &scene.revision, why);
                    plain::cant_draw(ui, rect, "boards", why);
                }
            }
        }
        // Comments' and assumptions' pins on this board (ryueda 19.A),
        // and an area being dragged out for a comment.
        let to_screen = |p: [i64; 2]| {
            let mut x = p[0] as f64 / 1e6;
            if mirror {
                x = 2.0 * cam.centre[0] - x;
            }
            let q = cam.to_screen([x, p[1] as f64 / 1e6], px);
            egui::Pos2::new(rect.left() + q[0] as f32, rect.top() + q[1] as f32)
        };
        let background = egui::Color32::from_rgb(
            scene.background[0],
            scene.background[1],
            scene.background[2],
        );
        let painter = ui.painter_at(rect);
        crate::ui::comments::paint_markers(
            &painter,
            &w.comments.on_board(&b.id),
            background,
            to_screen,
        );
        if w.comments.draft.as_ref().is_some_and(|d| d.arming) {
            let start = ui.make_persistent_id("comment board area start");
            if r.drag_started_by(egui::PointerButton::Primary)
                // Where the button went down: the drag starts past egui's
            // threshold, a few points on.
            && let Some(p) = ui.input(|i| i.pointer.press_origin())
            {
                ui.data_mut(|d| d.insert_temp(start, p));
            }
            let from: Option<egui::Pos2> = ui.data(|d| d.get_temp(start));
            if let (Some(a), Some(z)) = (from, r.interact_pointer_pos().or(r.hover_pos())) {
                painter.rect_stroke(
                    egui::Rect::from_two_pos(a, z),
                    0.0,
                    egui::Stroke::new(1.5, crate::ui::comments::AMBER),
                    egui::StrokeKind::Inside,
                );
                if r.drag_stopped() {
                    ui.data_mut(|d| d.remove::<egui::Pos2>(start));
                    let id = b.id.clone();
                    if let Some(d) = w.comments.draft.as_mut() {
                        d.board_area(&id, to_board(a), to_board(z));
                    }
                }
            }
        }
        // A box dragged from empty space (ryueda 19.C): left to right
        // holds what is inside it, right to left what it touches; Shift
        // adds, Ctrl or Cmd takes away.
        let arming = w.comments.draft.as_ref().is_some_and(|d| d.arming);
        if !arming {
            let start = ui.make_persistent_id("board box start");
            if r.drag_started_by(egui::PointerButton::Primary)
                && let Some(p) = ui.input(|i| i.pointer.press_origin())
            {
                ui.data_mut(|d| d.insert_temp(start, p));
            }
            let from: Option<egui::Pos2> = ui.data(|d| d.get_temp(start));
            if let (Some(a), Some(z)) = (from, r.interact_pointer_pos().or(r.hover_pos())) {
                let touching = z.x < a.x;
                let colour = if touching {
                    egui::Color32::from_rgb(80, 200, 120)
                } else {
                    egui::Color32::from_rgb(80, 140, 240)
                };
                let rect = egui::Rect::from_two_pos(a, z);
                painter.rect_filled(rect, 0.0, colour.gamma_multiply(0.12));
                if touching {
                    let ring = [
                        rect.left_top(),
                        rect.right_top(),
                        rect.right_bottom(),
                        rect.left_bottom(),
                        rect.left_top(),
                    ];
                    painter.extend(egui::Shape::dashed_line(
                        &ring,
                        egui::Stroke::new(1.0, colour),
                        5.0,
                        3.0,
                    ));
                } else {
                    painter.rect_stroke(
                        rect,
                        0.0,
                        egui::Stroke::new(1.0, colour),
                        egui::StrokeKind::Inside,
                    );
                }
                if r.drag_stopped() {
                    ui.data_mut(|d| d.remove::<egui::Pos2>(start));
                    let (p, q) = (to_board(a), to_board(z));
                    let bx = [
                        p[0].min(q[0]),
                        p[1].min(q[1]),
                        p[0].max(q[0]),
                        p[1].max(q[1]),
                    ];
                    let mods = ui.input(|i| i.modifiers);
                    let mode = if mods.command {
                        Mode::Remove
                    } else if mods.shift {
                        Mode::Add
                    } else {
                        Mode::Replace
                    };
                    boxed = Some((
                        crate::core::board::in_box(scene, &visible, &keep, bx, touching),
                        mode,
                    ));
                }
            }
        }
    }
    if let Some((reference, add)) = clicked {
        w.board_click(reference, add);
    }
    if let Some((refs, mode)) = boxed {
        if w.board_read_only() {
            w.toasts.note(
                "A revision's board is read only: boxes select on the working board",
                false,
                std::time::Instant::now(),
            );
        } else {
            w.select_refs(refs, mode);
        }
    }
    crate::ui::comments::context_menu(&r, w);
    if view(w) != before {
        w.board_view_changed();
    }
    let Some(b) = w.board.as_ref() else {
        return;
    };
    if !drawn {
        ui.painter_at(rect)
            .rect_filled(rect, 0.0, ui.visuals().extreme_bg_color);
    }
    let note = if gpu.is_none() {
        Some("Boards need a GPU".to_owned())
    } else if w.lost {
        Some("Lost the daemon: reconnecting".to_owned())
    } else if let Some(e) = &b.error {
        Some(format!(
            "Can't draw this board: {} ({})",
            e.message,
            crate::ui::canvas::code_word(e.code)
        ))
    } else if b.scene.is_none() {
        Some("Drawing the board…".to_owned())
    } else {
        None
    };
    if let Some(note) = note {
        if drawn {
            // The last scene, greyed under why it isn't the latest.
            let grey = ui.visuals().extreme_bg_color.gamma_multiply(0.7);
            ui.painter_at(rect).rect_filled(rect, 0.0, grey);
        }
        ui.put(rect, egui::Label::new(note));
    }
}
