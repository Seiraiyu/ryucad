//! The canvas tile (design 519, The window): the scene drawn as egui
//! shapes, culled to the view; picking, hover, links; and marks.

use crate::core::drag::{Offset, part_under};
use crate::core::geom::{Cut, band, fit};
use crate::core::paint::marks;
use crate::core::pick::{pick, pick_ghost, pick_kept};
use crate::core::scene::{Anchor, P, Shape};
use crate::core::window::{Mode, Window};
use eframe::egui::{self, Color32, Pos2, Rect, Sense, Stroke};
use ryu_app::canvas::{Camera, navigate, visible};
use std::time::Instant;

/// How near a click must come, in screen points (design 519).
pub const REACH: f64 = 6.0;

/// The PDF's layers in `ryusch::paint::Layer::ALL`'s order.
pub const LAYERS: [&str; 4] = ["frames", "notes", "intent", "pin_numbers"];

/// A drag's guide line, before [`crate::core::paint::on_paper`].
const GUIDE: Color32 = Color32::from_rgb(214, 51, 132);

/// Cut outlines, kept per scene and zoom band.
#[derive(Default)]
pub struct Kept {
    key: Option<(String, i32)>,
    cut: Option<Cut>,
    /// Logos' textures by their bytes' hash (plan 18.A).
    textures: std::collections::HashMap<u64, egui::TextureHandle>,
}

/// A PNG as 8-bit RGBA rows, whatever its colour type (plan 18.A).
fn rgba_of(bytes: &[u8]) -> Option<([usize; 2], Vec<u8>)> {
    let mut d = png::Decoder::new(std::io::Cursor::new(bytes));
    d.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut r = d.read_info().ok()?;
    let mut buf = vec![0; r.output_buffer_size()?];
    let info = r.next_frame(&mut buf).ok()?;
    buf.truncate(info.buffer_size());
    let n = (info.width as usize) * (info.height as usize);
    let rgba: Vec<u8> = match info.color_type {
        png::ColorType::Rgba => buf,
        png::ColorType::Rgb => buf
            .chunks(3)
            .flat_map(|c| [c[0], c[1], c[2], 255])
            .collect(),
        png::ColorType::GrayscaleAlpha => buf
            .chunks(2)
            .flat_map(|c| [c[0], c[0], c[0], c[1]])
            .collect(),
        png::ColorType::Grayscale => buf.iter().flat_map(|g| [*g, *g, *g, 255]).collect(),
        png::ColorType::Indexed => return None,
    };
    (rgba.len() == n * 4).then_some(([info.width as usize, info.height as usize], rgba))
}

fn layer_on(w: &Window, layer: Option<&str>) -> bool {
    layer.is_none_or(|l| {
        LAYERS
            .iter()
            .position(|x| *x == l)
            .is_none_or(|i| w.layers[i])
    })
}

pub fn show(ui: &mut egui::Ui, w: &mut Window, kept: &mut Kept, now: Instant) {
    if let Some(p) = w.peek.clone() {
        side_bar(ui, w, &p);
    } else if let Some(rev) = w.blink.of.clone() {
        let bar = sheet_bar(w, &rev);
        compare_bar(ui, w, &rev, bar);
    }
    // The selection filter (ryueda 19.C): what a click, hover or box
    // picks.
    let filter = w.filter.clone();
    let keep = |k: &str| filter.sheet(k);
    let size = ui.available_size();
    let (rect, r) = ui.allocate_exact_size(size, Sense::click_and_drag());
    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Image, true, "Schematic sheet"));
    let px: P = [f64::from(rect.width()), f64::from(rect.height())];
    let Some(sc) = w.scene.as_ref() else {
        ui.painter_at(rect)
            .rect_filled(rect, 0.0, ui.visuals().extreme_bg_color);
        ui.put(
            rect,
            egui::Label::new(if w.lost {
                "Lost the daemon: reconnecting".to_owned()
            } else if w.unloaded {
                "ryueda.json holds this merge's conflict record: settle it in Conflicts, and the sheet opens".to_owned()
            } else if let Some(e) = &w.scene_error {
                format!("Can't draw this sheet: {} ({})", e.message, code_word(e.code))
            } else {
                "Drawing the sheet…".to_owned()
            }),

        );
        return;
    };
    let mut cam = w.camera.unwrap_or_else(|| fit(sc.paper.rect, px));
    if let Some(b) = w.frame.take() {
        let g = 4.0 * 1.27;
        cam = fit([[b[0][0] - g, b[0][1] - g], [b[1][0] + g, b[1][1] + g]], px);
    }
    navigate(ui, &r, rect, &mut cam);
    let to_sheet = |cam: &Camera, p: Pos2| {
        cam.to_sheet(
            [f64::from(p.x - rect.left()), f64::from(p.y - rect.top())],
            px,
        )
    };
    let reach = REACH / cam.zoom;
    let alt = ui.input(|i| i.modifiers.alt);
    // Parts being dragged (ryueda 25.D): Esc puts them back, as does a
    // button let go where this canvas couldn't see it.
    if w.dragging()
        && (ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape))
            || !(r.dragged_by(egui::PointerButton::Primary) || r.drag_stopped()))
    {
        w.cancel_drag();
    }
    let Some(sc) = w.scene.as_ref() else { return };
    let pointer = r
        .interact_pointer_pos()
        .or(r.hover_pos())
        .map(|p| to_sheet(&cam, p));
    let offset: Option<Offset> = w.drag.as_ref().and_then(|h| match (h.dropped(), pointer) {
        (Some(steps), _) => h.preview.then(|| Offset {
            steps,
            guides: Vec::new(),
        }),
        (None, Some(p)) => Some(h.drag.offset(p, cam.zoom, alt)),
        (None, None) => Some(Offset::default()),
    });
    let dragging = w.dragging();
    if dragging {
        ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
    }
    // Hover and its tooltip: something working, else a ghost (what only
    // the compared revision draws).
    let read_only = sc.read_only();
    let hovered_any = r.hover_pos().filter(|_| !dragging).and_then(|p| {
        let at = to_sheet(&cam, p);
        pick_kept(sc, at, reach, alt, &keep)
            .map(|x| (x, false))
            .or_else(|| pick_ghost(sc, at, reach).map(|x| (x, true)))
    });
    let hovered = hovered_any
        .as_ref()
        .filter(|(_, ghost)| !ghost)
        .map(|(x, _)| x.clone());
    let mut clicked: Option<(Option<String>, bool, bool)> = None;
    let mut link: Option<String> = None;
    if r.double_clicked() {
        let at = r.interact_pointer_pos().map(|p| to_sheet(&cam, p));
        let under = at.and_then(|p| pick(sc, p, reach, true));
        let kind = under.as_ref().map(|u| w.kind_of(u));
        match (under, kind.as_deref()) {
            (Some(net), Some("net")) => link = Some(net),
            _ => cam = fit(sc.paper.rect, px),
        }
    } else if r.clicked() {
        let add = ui.input(|i| i.modifiers.shift || i.modifiers.command);
        let p = r.interact_pointer_pos().map(|p| to_sheet(&cam, p));
        let working = p.and_then(|p| pick_kept(sc, p, reach, alt, &keep));
        let ghost = match &working {
            Some(_) => None,
            None => p.and_then(|p| pick_ghost(sc, p, reach)),
        };
        clicked = Some(match ghost {
            Some(g) => (Some(g), add, true),
            None => (working, add, false),
        });
    }
    let right = if r.secondary_clicked() && !read_only {
        r.interact_pointer_pos()
            .and_then(|p| pick_kept(sc, to_sheet(&cam, p), reach, alt, &keep))
    } else {
        None
    };
    let rev = w.blink.of.clone().unwrap_or_else(|| "the revision".into());
    if let Some((h, ghost)) = &hovered_any {
        let tip = sc.tip(h, *ghost, read_only, &rev);
        // At the pointer: the canvas is one large widget, so a tooltip
        // placed by its rect lands at a corner, far from what it names.
        r.clone().on_hover_ui_at_pointer(|ui| {
            ui.label(tip);
        });
    }
    // The cut outlines for this scene and band.
    // Sheet ids repeat across blocks (`s1`), so the block and design are in
    // the key; a cut of another length is never reused.
    let key = (
        format!(
            "{:?}\u{0}{}\u{0}{}\u{0}{}\u{0}{:?}\u{0}{}\u{0}{:?}\u{0}{:?}",
            sc.design,
            sc.block,
            sc.revision,
            sc.sheet,
            sc.layer,
            sc.theme,
            sc.commit,
            sc.against.as_ref().map(|a| &a.commit)
        ),
        band(cam.zoom),
    );
    if kept.key.as_ref() != Some(&key)
        || kept
            .cut
            .as_ref()
            .is_none_or(|c| c.lines.len() != sc.items.len())
    {
        kept.cut = Some(Cut::of(sc, cam.zoom));
        kept.key = Some(key);
    }
    let cut = kept.cut.as_ref().expect("just cut");
    let m = marks(
        sc,
        w.me(),
        &w.selection,
        hovered.as_deref(),
        &w.people,
        &w.flash,
        now,
    );
    let painter = ui.painter_at(rect);
    let screen = |p: P| {
        let q = cam.to_screen(p, px);
        Pos2::new(rect.left() + q[0] as f32, rect.top() + q[1] as f32)
    };
    let zoom = cam.zoom as f32;
    painter.rect_filled(rect, 0.0, sc.paper.canvas);
    painter.rect_filled(
        Rect::from_two_pos(screen(sc.paper.rect[0]), screen(sc.paper.rect[1])),
        0.0,
        sc.paper.colour,
    );
    let view = visible(&cam, px);
    // Halos (#879) under everything the owners draw: each item's line
    // widened by 3 points a side.
    if !m.halos.is_empty() {
        let halo: std::collections::BTreeMap<usize, Color32> = m.halos.iter().copied().collect();
        for i in cut.visible(view) {
            let it = &sc.items[i];
            let Some(c) = it.owner.and_then(|o| halo.get(&o)) else {
                continue;
            };
            if !layer_on(w, it.layer.as_deref()) {
                continue;
            }
            let pts: Vec<Pos2> = cut.lines[i].iter().map(|p| screen(*p)).collect();
            let width = match &it.shape {
                Shape::Polyline { width, .. }
                | Shape::Bus { width, .. }
                | Shape::Arc { width, .. }
                | Shape::Bezier { width, .. }
                | Shape::Circle { width, .. } => *width,
                _ => 0.0,
            };
            painter.add(egui::Shape::line(
                pts,
                Stroke::new(((width as f32) * zoom).max(1.0) + 6.0, *c),
            ));
        }
    }
    // What a drag moves is faded where it was, and drawn below where it
    // is.
    let moves = w
        .drag
        .as_ref()
        .filter(|_| offset.is_some())
        .map(|h| &h.drag.owners);
    let mut faded = painter.clone();
    faded.set_opacity(0.25);
    for i in cut.visible(view) {
        let it = &sc.items[i];
        if !layer_on(w, it.layer.as_deref()) {
            continue;
        }
        let gone = it
            .owner
            .is_some_and(|o| moves.is_some_and(|m| m.contains(&o)));
        let over = it
            .owner
            .and_then(|o| m.owners.get(o).copied().flatten())
            .map(|x| x.fill);
        paint_item(
            if gone { &faded } else { &painter },
            ui.ctx(),
            it,
            &cut.lines[i],
            &screen,
            zoom,
            over,
            &mut kept.textures,
        );
    }
    if let (Some(o), Some(owners)) = (&offset, moves) {
        let by = o.mm();
        let there = |p: P| screen([p[0] + by[0], p[1] + by[1]]);
        for (it, line) in sc.items.iter().zip(&cut.lines) {
            let Some(own) = it.owner.filter(|i| owners.contains(i)) else {
                continue;
            };
            if !layer_on(w, it.layer.as_deref()) {
                continue;
            }
            let over = m.owners.get(own).copied().flatten().map(|x| x.fill);
            paint_item(
                &painter,
                ui.ctx(),
                it,
                line,
                &there,
                zoom,
                over,
                &mut kept.textures,
            );
        }
        // The two pins a row or column was drawn in to.
        let ink = crate::core::paint::on_paper(GUIDE, sc.paper.colour);
        for g in &o.guides {
            let ends = [screen(g.from), screen(g.to)];
            painter.line_segment(ends, Stroke::new(1.5, ink));
            for e in ends {
                painter.circle_stroke(e, 4.0, Stroke::new(1.5, ink));
            }
        }
    }
    // A highlight's participant edges its owner's box.
    for (o, mk) in sc.owners.iter().zip(&m.owners) {
        if let (Some(b), Some(Some(edge))) = (o.boxed, mk.map(|x| x.edge)) {
            painter.rect_stroke(
                Rect::from_two_pos(screen(b[0]), screen(b[1])),
                2.0,
                Stroke::new(1.5, edge),
                egui::StrokeKind::Outside,
            );
        }
    }
    // A component mid-merge (#1103): its box dashed in diff_changed.
    let unsettled = sc.paper.diff.map_or_else(
        || {
            crate::core::paint::on_paper(
                ryu_app::style::color32(ryu_app::style::highlight(
                    ryu_session::live::Style::Changed,
                )),
                sc.paper.colour,
            )
        },
        |d| d.changed,
    );
    for o in sc.owners.iter().filter(|o| o.unsettled) {
        if let Some(b) = o.boxed {
            let r = Rect::from_two_pos(screen(b[0]), screen(b[1])).expand(2.0);
            let ring = [
                r.left_top(),
                r.right_top(),
                r.right_bottom(),
                r.left_bottom(),
                r.left_top(),
            ];
            painter.extend(egui::Shape::dashed_line(
                &ring,
                Stroke::new(1.5, unsettled),
                6.0,
                4.0,
            ));
        }
    }
    for (k, c) in &m.pins {
        let at = screen(sc.pins[*k].at);
        painter.circle_stroke(at, (0.6 * zoom).max(4.0), Stroke::new(2.0, *c));
    }
    // Comments' and assumptions' pins on this sheet (ryueda 19.A).
    let nm = |p: [i64; 2]| screen([p[0] as f64 / 1e6, p[1] as f64 / 1e6]);
    crate::ui::comments::paint_markers(
        &painter,
        &w.comments.on_sheet(&sc.block, &sc.sheet),
        sc.paper.canvas,
        nm,
    );
    // An area being dragged out for a comment.
    if crate::ui::comments::arming(w) {
        let start = ui.make_persistent_id("comment area start");
        if r.drag_started_by(egui::PointerButton::Primary)
            // Where the button went down: the drag starts past egui's
            // threshold, a few points on.
            && let Some(p) = ui.input(|i| i.pointer.press_origin())
        {
            ui.data_mut(|d| d.insert_temp(start, p));
        }
        let from: Option<Pos2> = ui.data(|d| d.get_temp(start));
        if let (Some(a), Some(b)) = (from, r.interact_pointer_pos().or(r.hover_pos())) {
            painter.rect_stroke(
                egui::Rect::from_two_pos(a, b),
                0.0,
                Stroke::new(1.5, crate::ui::comments::AMBER),
                egui::StrokeKind::Inside,
            );
            if r.drag_stopped() {
                ui.data_mut(|d| d.remove::<Pos2>(start));
                let to_nm = |p: Pos2| {
                    let q = to_sheet(&cam, p);
                    [(q[0] * 1e6).round() as i64, (q[1] * 1e6).round() as i64]
                };
                let (block, sheet) = (sc.block.clone(), sc.sheet.clone());
                if let Some(d) = w.comments.draft.as_mut() {
                    d.sheet_area(&block, &sheet, to_nm(a), to_nm(b));
                }
            }
        }
    }
    // A press on a part drags it (ryueda 25.D), unless Shift, Ctrl or Cmd
    // is held. Else a box dragged from empty space (ryueda 19.C): left to
    // right holds what is inside it, right to left what it touches; Shift
    // adds, Ctrl or Cmd takes away.
    let mut boxed: Option<(Vec<String>, Mode)> = None;
    let mut begun: Option<(String, P)> = None;
    if !crate::ui::comments::arming(w) {
        let start = ui.make_persistent_id("sheet box start");
        if r.drag_started_by(egui::PointerButton::Primary)
            // Where the button went down, a few points back.
            && let Some(p) = ui.input(|i| i.pointer.press_origin())
        {
            let at = to_sheet(&cam, p);
            let held = ui.input(|i| i.modifiers.shift || i.modifiers.ctrl || i.modifiers.command);
            let part = (!held)
                .then(|| pick_kept(sc, at, reach, false, &keep))
                .flatten()
                .and_then(|x| part_under(sc, &x).map(str::to_owned));
            match part {
                Some(part) => begun = Some((part, at)),
                None => {
                    ui.data_mut(|d| d.insert_temp(start, p));
                }
            }
        }
        let from: Option<Pos2> = ui.data(|d| d.get_temp(start));
        if let (Some(a), Some(z)) = (from, r.interact_pointer_pos().or(r.hover_pos())) {
            let touching = z.x < a.x;
            let colour = if touching {
                Color32::from_rgb(80, 200, 120)
            } else {
                Color32::from_rgb(80, 140, 240)
            };
            let area = Rect::from_two_pos(a, z);
            painter.rect_filled(area, 0.0, colour.gamma_multiply(0.12));
            if touching {
                let ring = [
                    area.left_top(),
                    area.right_top(),
                    area.right_bottom(),
                    area.left_bottom(),
                    area.left_top(),
                ];
                painter.extend(egui::Shape::dashed_line(
                    &ring,
                    Stroke::new(1.0, colour),
                    5.0,
                    3.0,
                ));
            } else {
                painter.rect_stroke(
                    area,
                    0.0,
                    Stroke::new(1.0, colour),
                    egui::StrokeKind::Inside,
                );
            }
            if r.drag_stopped() {
                ui.data_mut(|d| d.remove::<Pos2>(start));
                let mods = ui.input(|i| i.modifiers);
                let mode = if mods.command {
                    Mode::Remove
                } else if mods.shift {
                    Mode::Add
                } else {
                    Mode::Replace
                };
                let held = crate::core::pick::in_box(
                    sc,
                    &keep,
                    [to_sheet(&cam, a), to_sheet(&cam, z)],
                    touching,
                );
                boxed = Some((held, mode));
            }
        }
    }
    // A scene that couldn't be drawn again: greyed, the error over it.
    if let Some(e) = &w.scene_error {
        painter.rect_filled(rect, 0.0, Color32::from_black_alpha(96));
        painter.text(
            rect.center_top() + egui::vec2(0.0, 24.0),
            egui::Align2::CENTER_TOP,
            format!("Not current: {} ({})", e.message, code_word(e.code)),
            egui::FontId::proportional(14.0),
            Color32::WHITE,
        );
    }
    let hover = hovered.clone();
    if w.hover != hover {
        w.hover = hover;
    }
    w.moved(cam);
    if let Some((part, press)) = begun {
        w.start_drag(&part, press);
    }
    if r.drag_stopped() && w.dragging() {
        // Let go off the sheet's tile: put back.
        let on = r.interact_pointer_pos().or(r.hover_pos());
        let steps = on
            .filter(|p| rect.contains(*p))
            .zip(w.drag.as_ref())
            .map(|(p, h)| h.drag.offset(to_sheet(&cam, p), cam.zoom, alt).steps);
        match steps {
            Some(steps) => w.drop_drag(steps),
            None => w.cancel_drag(),
        }
    }
    if let Some((refs, mode)) = boxed {
        if read_only {
            w.toasts.note(
                "A revision's sheet is read only: boxes select on the working sheet",
                false,
                Instant::now(),
            );
        } else {
            w.select_refs(refs, mode);
        }
    }
    if let Some((picked, add, ghost)) = clicked {
        if ghost || read_only {
            w.describe(picked, ghost);
        } else {
            w.pick(picked, add);
        }
    }
    // A right click picks what is under it for the context menu (ryueda
    // 19.A), unless it is selected already.
    if let Some(u) = right
        && !w.selection.contains(&u)
    {
        w.pick(Some(u), false);
    }
    crate::ui::comments::context_menu(&r, w);
    if let Some(net) = link {
        w.follow_link(&net);
    }
}

/// What a compare bar says: the counts in their colours, and why the
/// revision doesn't draw, when it doesn't (plan 14.B: the sheet's or the
/// board's).
#[derive(Default)]
pub struct Bar {
    pub counts: Option<crate::core::scene::Counts>,
    pub diff: Option<crate::core::scene::DiffColours>,
    pub invalid: Option<String>,
}

/// The sheet's [`Bar`], from its compare scene.
fn sheet_bar(w: &Window, rev: &str) -> Bar {
    let sc = w.scene.as_ref();
    Bar {
        counts: sc.and_then(|s| s.counts),
        diff: sc.and_then(|s| s.paper.diff),
        invalid: sc
            .and_then(|s| s.against.as_ref())
            .and_then(|a| a.invalid.as_ref())
            .map(|e| {
                format!(
                    "{rev} doesn't lay out: {}",
                    e["message"].as_str().unwrap_or_default()
                )
            }),
    }
}

/// The compare bar (design 688): what it is against, `bar`'s counts in
/// their colours, the sides, Stop, and why the revision doesn't draw.
pub fn compare_bar(ui: &mut egui::Ui, w: &mut Window, rev: &str, bar: Bar) {
    use crate::core::compare::Side;
    ui.horizontal(|ui| {
        let short: String = w
            .blink
            .commit
            .as_deref()
            .unwrap_or_default()
            .chars()
            .take(7)
            .collect();
        ui.label(format!("Against {rev} ({short})"));
        if let (Some(c), Some(d)) = (bar.counts, bar.diff) {
            ui.colored_label(d.added, format!("{} added", c.added));
            ui.colored_label(d.changed, format!("{} changed", c.changed));
            ui.colored_label(d.changed, format!("{} moved", c.moved));
            ui.colored_label(d.removed, format!("{} removed", c.removed));
        }
        if let Some(e) = &bar.invalid {
            ui.colored_label(ui.visuals().error_fg_color, e);
        }
        for (side, label) in [
            (Side::Both, "Both".to_owned()),
            (Side::Working, "Working".to_owned()),
            (Side::Rev, rev.to_owned()),
        ] {
            if ui.selectable_label(w.blink.side == side, label).clicked() {
                w.side(side);
            }
        }
        if w.blink.read_only() {
            ui.weak("read only");
        }
        if ui.button("Stop").on_hover_text("Stop comparing").clicked() {
            w.set_compare(None);
        }
    });
}

/// A text at `at` (screen), `size` points high, fitted to `width` points
/// as SVG stretches it, from its anchor; turned upwards when vertical.
#[allow(clippy::too_many_arguments)]
fn text_at(
    p: &egui::Painter,
    text: &str,
    at: Pos2,
    size: f32,
    width: f32,
    anchor: Anchor,
    vertical: bool,
    colour: Color32,
) {
    if size < 2.0 {
        return;
    }
    let galley = p.layout_no_wrap(text.to_owned(), egui::FontId::proportional(size), colour);
    let natural = galley.size().x.max(1.0);
    // Fit the width the scene measured (SVG's textLength): a size that
    // lays it out that wide, never more than a quarter off the scene's.
    let fitted = (size * width / natural).clamp(size * 0.75, size * 1.25);
    let galley = if (fitted - size).abs() > 0.25 {
        p.layout_no_wrap(text.to_owned(), egui::FontId::proportional(fitted), colour)
    } else {
        galley
    };
    let w = galley.size().x;
    let dx = match anchor {
        Anchor::Start => 0.0,
        Anchor::Middle => -w / 2.0,
        Anchor::End => -w,
    };
    let rise = galley
        .rows
        .first()
        .map_or(size * 0.8, |r| r.row.size.y * 0.78);
    let angle = if vertical {
        -std::f32::consts::FRAC_PI_2
    } else {
        0.0
    };
    let (s, c) = (angle.sin(), angle.cos());
    let local = egui::vec2(dx, -rise);
    let pos = at + egui::vec2(c * local.x - s * local.y, s * local.x + c * local.y);
    p.add(egui::epaint::TextShape::new(pos, galley, colour).with_angle(angle));
}

pub use crate::core::scene::code_word;

/// One item of a scene painted by `painter` (the canvas's loop, and the
/// Library tile's symbol preview, ryueda 19.E): `line` its cut outline,
/// `screen` a point to the screen, `zoom` screen points a millimetre,
/// `over` a mark's colour drawn over its own, `textures` logos' kept
/// textures.
#[allow(clippy::too_many_arguments)]
pub fn paint_item(
    painter: &egui::Painter,
    ctx: &egui::Context,
    it: &crate::core::scene::Item,
    line: &[P],
    screen: &dyn Fn(P) -> Pos2,
    zoom: f32,
    over: Option<Color32>,
    textures: &mut std::collections::HashMap<u64, egui::TextureHandle>,
) {
    let pts: Vec<Pos2> = line.iter().map(|p| screen(*p)).collect();
    let pen = |c: Color32, width: f64| {
        Stroke::new(
            ((width as f32) * zoom).max(1.0) + if over.is_some() { 1.5 } else { 0.0 },
            over.unwrap_or(c),
        )
    };
    match &it.shape {
        Shape::Polyline {
            stroke,
            fill,
            width,
            dash,
            ..
        } => {
            if let Some(f) = fill
                && pts.len() >= 3
            {
                // A concave fill (a logo's letter, plan 18.A) as
                // triangles: egui fills convex polygons only.
                let colour = over.map_or(*f, |c| tint(*f, c));
                let mut mesh = egui::Mesh::default();
                for p in &pts {
                    mesh.colored_vertex(*p, colour);
                }
                for [a, b, c] in crate::core::geom::triangulate(line) {
                    mesh.add_triangle(a as u32, b as u32, c as u32);
                }
                painter.add(egui::Shape::mesh(mesh));
            }
            if *dash {
                painter.extend(egui::Shape::dashed_line(
                    &pts,
                    pen(*stroke, *width),
                    1.0f32.max(zoom),
                    0.5f32.max(zoom * 0.5),
                ));
            } else {
                painter.add(egui::Shape::line(pts, pen(*stroke, *width)));
            }
        }
        Shape::Bus { stroke, width, .. }
        | Shape::Arc { stroke, width, .. }
        | Shape::Bezier { stroke, width, .. } => {
            painter.add(egui::Shape::line(pts, pen(*stroke, *width)));
        }
        Shape::Circle {
            stroke,
            fill,
            width,
            ..
        } => {
            if let Some(f) = fill {
                painter.add(egui::Shape::convex_polygon(
                    pts.clone(),
                    over.map_or(*f, |c| tint(*f, c)),
                    Stroke::NONE,
                ));
            }
            if let Some(s) = stroke {
                painter.add(egui::Shape::line(pts, pen(*s, *width)));
            }
        }
        Shape::Frame {
            title_tab,
            stroke,
            paper,
            width,
            frame,
            ..
        } => {
            if *frame {
                painter.extend(egui::Shape::dashed_line(
                    &pts,
                    pen(*stroke, *width),
                    2.0f32.max(zoom * 2.0),
                    1.0f32.max(zoom),
                ));
            }
            if let Some(t) = title_tab {
                let tab = Rect::from_two_pos(screen(t[0]), screen(t[1]));
                painter.rect_filled(tab, 0.0, *paper);
                painter.rect_stroke(tab, 0.0, pen(*stroke, *width), egui::StrokeKind::Inside);
            }
        }
        Shape::Image { rect: r, png } => {
            let key = {
                use std::hash::{Hash, Hasher};
                let mut h = std::collections::hash_map::DefaultHasher::new();
                png.hash(&mut h);
                h.finish()
            };
            let ctx = ctx.clone();
            let tex = textures.entry(key).or_insert_with(|| {
                let (size, rgba) = rgba_of(png).unwrap_or(([1, 1], vec![0, 0, 0, 0]));
                ctx.load_texture(
                    format!("logo-{key:x}"),
                    egui::ColorImage::from_rgba_unmultiplied(size, &rgba),
                    egui::TextureOptions::LINEAR,
                )
            });
            painter.image(
                tex.id(),
                Rect::from_two_pos(screen(r[0]), screen(r[1])),
                Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                Color32::WHITE,
            );
        }
        Shape::Text {
            text,
            at,
            size,
            anchor,
            vertical,
            colour,
            width,
            ..
        } => {
            text_at(
                painter,
                text,
                screen(*at),
                (*size as f32) * zoom,
                (*width as f32) * zoom,
                *anchor,
                *vertical,
                over.unwrap_or(*colour),
            );
        }
    }
}

/// A body's fill under a mark: a third of the way to the mark's colour,
/// so the text drawn over it (pin names, values), which takes the mark's
/// colour, stays readable.
fn tint(fill: Color32, mark: Color32) -> Color32 {
    let mix = |a: u8, b: u8| ((u16::from(a) * 2 + u16::from(b)) / 3) as u8;
    Color32::from_rgba_unmultiplied(
        mix(fill.r(), mark.r()),
        mix(fill.g(), mark.g()),
        mix(fill.b(), mark.b()),
        fill.a().max(mark.a()),
    )
}

/// While a side of the merge is shown: which, at what commit, read only.
fn side_bar(ui: &mut egui::Ui, w: &mut Window, p: &crate::core::merge::Peek) {
    ui.horizontal(|ui| {
        let short: String = p.commit.chars().take(7).collect();
        let side = if p.side == "ours" { "Ours" } else { "Theirs" };
        ui.label(format!("{side} ({short}), read only"));
        if ui.button("Back to working").clicked() {
            w.back_to_working();
        }
    });
}

/// Pointer events on the canvas with no window and no graphics adapter:
/// these run everywhere.
#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::scene::tests::small;
    use egui::{Event, Key, Modifiers, PointerButton, pos2};
    use egui_kittest::Harness;
    use serde_json::{Value, json};

    type State = (Window, Kept);

    /// [`small`] with a second part, r2, whose pin 1 (on r1's net) is ten
    /// steps right of and one step above r1's.
    fn two() -> Value {
        let mut v = small();
        v["owners"].as_array_mut().unwrap().push(json!(
            {"ref": "top/r2", "kind": "component", "net": null, "box": [[15100000, 70000], [20500000, 3970000]], "hash": "h-r2"}
        ));
        v["items"].as_array_mut().unwrap().push(json!(
            {"owner": 4, "type": "polyline", "points": [[15240000, 270000], [20320000, 270000], [20320000, 2270000], [15240000, 2270000], [15240000, 270000]],
             "stroke": "#202020", "fill": "#ffffe0", "width": 250000, "dash": false}
        ));
        v["pins"].as_array_mut().unwrap().push(json!(
            {"ref": "top/r2/1", "owner": 4, "at": [12700000, 1270000], "base": [15240000, 1270000], "number": "1", "name": "~", "type": "passive", "net": "top/sda", "nc": false}
        ));
        v
    }

    fn sheet(v: Value) -> Harness<'static, State> {
        let mut w = Window::for_test();
        w.answer_for_test("scene", v);
        // Ten points a millimetre, r1 in the middle.
        w.camera = Some(Camera {
            centre: [0.0, 0.0],
            zoom: 10.0,
        });
        let mut h = Harness::builder()
            .with_size(egui::vec2(800.0, 600.0))
            .build_ui_state(
                |ui, (w, k): &mut State| show(ui, w, k, Instant::now()),
                (w, Kept::default()),
            );
        h.run_steps(2);
        h.state_mut().0.sent_for_test();
        h
    }

    /// Where a sheet point is on the screen.
    fn on(h: &Harness<State>, p: P) -> Pos2 {
        let r = h.ctx.content_rect();
        let at = h.state().0.camera.unwrap();
        // The canvas fills the harness's margin-less central area.
        let q = at.to_screen(p, [f64::from(r.width()), f64::from(r.height())]);
        pos2(r.left() + q[0] as f32, r.top() + q[1] as f32)
    }

    fn button(h: &mut Harness<State>, at: Pos2, pressed: bool, modifiers: Modifiers) {
        h.event(Event::PointerButton {
            pos: at,
            button: PointerButton::Primary,
            pressed,
            modifiers,
        });
        h.step();
    }

    fn to(h: &mut Harness<State>, at: Pos2) {
        h.event(Event::PointerMoved(at));
        h.step();
    }

    /// Presses at `a` and moves to `b` in ten steps, the button held.
    fn drag(h: &mut Harness<State>, a: P, b: P, modifiers: Modifiers) -> Pos2 {
        let (a, b) = (on(h, a), on(h, b));
        to(h, a);
        h.event(Event::ModifiersChanged(modifiers));
        button(h, a, true, modifiers);
        for k in 1..=10 {
            to(h, a + (b - a) * (k as f32 / 10.0));
        }
        b
    }

    fn placed(h: &mut Harness<State>) -> Vec<Value> {
        h.state_mut()
            .0
            .sent_for_test()
            .into_iter()
            .filter(|a| a.method == "layout.place")
            .map(|a| a.params["moves"].clone())
            .collect()
    }

    /// From its body, its pin and its text, a part goes where the pointer
    /// takes it, snapped; let go, that is written.
    #[test]
    fn a_part_drags_from_its_body_its_pin_and_its_text() {
        for press in [[5.0, 0.0], [0.6, 0.0], [5.0, 2.3]] {
            let mut h = sheet(two());
            // Up 0.7 mm: r2's pin row, a step up, is 5.7 points off.
            let end = drag(
                &mut h,
                press,
                [press[0] - 2.5, press[1] + 0.7],
                Modifiers::NONE,
            );
            assert!(h.state().0.dragging(), "{press:?}");
            assert_eq!(h.state().0.selection, ["top/r1"]);
            assert_eq!(placed(&mut h), Vec::<Value>::new(), "nothing yet");
            button(&mut h, end, false, Modifiers::NONE);
            assert_eq!(
                placed(&mut h),
                [json!([
                    "shift component:r1 left 2 alone",
                    "shift component:r1 up 1 alone"
                ])],
                "{press:?}"
            );
            // Held where it was dropped, and not dragged again meanwhile.
            assert_eq!(h.state().0.drag.as_ref().unwrap().dropped(), Some([-2, 1]));
            let end = drag(&mut h, [17.0, 1.2], [30.0, 1.2], Modifiers::NONE);
            button(&mut h, end, false, Modifiers::NONE);
            assert_eq!(placed(&mut h), Vec::<Value>::new());
        }
    }

    #[test]
    fn a_selected_part_takes_the_selection_with_it() {
        let mut h = sheet(two());
        h.state_mut()
            .0
            .select_refs(vec!["top/r2".into(), "top/r1".into()], Mode::Replace);
        let end = drag(&mut h, [17.0, 1.2], [17.0 + 5.08, 1.2], Modifiers::NONE);
        button(&mut h, end, false, Modifiers::NONE);
        assert_eq!(
            placed(&mut h),
            [json!(["shift component:r1 component:r2 right 4 alone"])]
        );
        assert_eq!(h.state().0.selection, ["top/r2", "top/r1"]);
    }

    /// A box still starts on empty sheet, and on a part with Shift held.
    #[test]
    fn a_box_still_starts_on_empty_sheet_and_with_shift_on_a_part() {
        let mut h = sheet(two());
        let end = drag(&mut h, [-2.0, 8.0], [11.0, -4.0], Modifiers::NONE);
        assert!(h.state().0.drag.is_none());
        button(&mut h, end, false, Modifiers::NONE);
        let held = h.state().0.selection.clone();
        assert!(held.contains(&"top/r1".to_owned()), "{held:?}");
        assert!(!held.contains(&"top/r2".to_owned()), "{held:?}");
        let mut h = sheet(two());
        let end = drag(&mut h, [5.0, 0.0], [30.0, 8.0], Modifiers::SHIFT);
        assert!(h.state().0.drag.is_none());
        button(&mut h, end, false, Modifiers::SHIFT);
        assert_eq!(placed(&mut h), Vec::<Value>::new());
        // The filter hides parts: a box again.
        let mut h = sheet(two());
        h.state_mut()
            .0
            .filter
            .set(crate::core::filter::Canvas::Sheet, "part", false);
        let end = drag(&mut h, [5.0, 0.0], [30.0, 8.0], Modifiers::NONE);
        assert!(h.state().0.drag.is_none());
        button(&mut h, end, false, Modifiers::NONE);
        assert_eq!(placed(&mut h), Vec::<Value>::new());
    }

    #[test]
    fn esc_and_letting_go_off_the_sheet_put_the_part_back() {
        let mut h = sheet(two());
        let end = drag(&mut h, [5.0, 0.0], [12.0, 3.0], Modifiers::NONE);
        h.event(Event::Key {
            key: Key::Escape,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::NONE,
        });
        h.step();
        assert!(h.state().0.drag.is_none());
        to(&mut h, end + egui::vec2(20.0, 0.0));
        assert!(h.state().0.drag.is_none(), "it doesn't start again");
        button(&mut h, end, false, Modifiers::NONE);
        assert_eq!(placed(&mut h), Vec::<Value>::new());
        assert_eq!(h.state().0.selection, ["top/r1"]);
        // Off the tile.
        drag(&mut h, [5.0, 0.0], [12.0, 3.0], Modifiers::NONE);
        let off = pos2(-40.0, -40.0);
        to(&mut h, off);
        button(&mut h, off, false, Modifiers::NONE);
        assert!(h.state().0.drag.is_none());
        assert_eq!(placed(&mut h), Vec::<Value>::new());
    }

    #[test]
    fn a_stale_sheet_and_a_revisions_start_no_drag() {
        for (key, value) in [("stale", json!(true)), ("commit", json!("c0ffee"))] {
            let mut v = two();
            v[key] = value;
            let mut h = sheet(v);
            let end = drag(&mut h, [5.0, 0.0], [12.0, 3.0], Modifiers::NONE);
            assert!(h.state().0.drag.is_none(), "{key}");
            button(&mut h, end, false, Modifiers::NONE);
            assert_eq!(placed(&mut h), Vec::<Value>::new());
            assert_eq!(h.state().0.toasts.shown().len(), 1, "{key}: said once");
        }
    }

    /// Sixty moves ask nothing but what the selection shows, and the
    /// outlines are cut once.
    #[test]
    fn sixty_moves_send_nothing_and_cut_nothing_again() {
        let mut h = sheet(two());
        let a = on(&h, [5.0, 0.0]);
        drag(&mut h, [5.0, 0.0], [6.0, 0.0], Modifiers::NONE);
        h.state_mut().0.sent_for_test();
        let kept = |h: &Harness<State>| h.state().1.cut.as_ref().unwrap().lines.as_ptr();
        let before = kept(&h);
        for k in 0..60 {
            to(&mut h, a + egui::vec2(10.0 + k as f32, k as f32 / 2.0));
        }
        assert!(h.state().0.dragging());
        let sent = h.state_mut().0.sent_for_test();
        assert!(sent.is_empty(), "{sent:?}");
        assert_eq!(kept(&h), before);
    }
}
