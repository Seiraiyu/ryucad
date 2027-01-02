//! The Library tile (ryueda 19.E, design 1361 phase 10): the project's
//! libraries and what each holds, a search by `parts search`'s
//! conditions, and a chosen object's page: its symbol drawn as the sheet
//! is, its footprint as the board is (a footprint is a one-part board),
//! its fields, datasheet links, where the open design places it, its
//! faults and, in a library project, its release state.

use crate::core::library::{Kind, Row, datasheets};
use crate::core::window::Window;
use crate::ui::board::{Frame, Gpu};
use crate::ui::plain;
use crate::ui::rows::Heights;
use eframe::egui::{self, Color32, Pos2};
use eframe::egui_wgpu::{RenderState, wgpu};
use ryu_app::canvas::Camera;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

/// The previews' height, in points.
const PREVIEW: f32 = 180.0;

/// The rows' heights, by library and kind.
type Lists = BTreeMap<(String, Kind), Heights>;

/// What the tile keeps between frames: its lists' heights, the footprint
/// preview's pass, texture and cut, and the symbol preview's cut and logos.
#[derive(Default)]
pub struct Kept {
    lists: Lists,
    gpu: Option<Gpu>,
    /// Why this card can't draw the footprint, once it has refused.
    cant: plain::Refusal,
    texture: Option<egui::TextureId>,
    /// The footprint's cut, by the reference it was cut for.
    cut: Option<(String, crate::core::board::Cut)>,
    /// The symbol's cut outlines, by reference.
    lines: Option<(String, crate::core::geom::Cut)>,
    textures: std::collections::HashMap<u64, egui::TextureHandle>,
}

pub fn show(
    ui: &mut egui::Ui,
    w: &mut Window,
    gpu: Option<&RenderState>,
    kept: &mut Kept,
    copy: &mut Option<String>,
) {
    if let Some(e) = &w.library.error {
        ui.colored_label(
            ui.visuals().error_fg_color,
            format!("{}: {}", crate::ui::canvas::code_word(e.code), e.message),
        );
    }
    let before = w.library.filter.clone();
    filter(ui, w);
    if w.library.filter != before {
        // Other rows, and other ones with a category over them.
        kept.lists.clear();
        w.library_search();
    }
    ui.separator();
    let used: BTreeSet<String> = {
        let design = w.shown.design.clone().unwrap_or_default();
        w.nav
            .occurrences_of(&design)
            .iter()
            .map(|o| o.2.clone())
            .collect()
    };
    ui.columns(2, |c| {
        egui::ScrollArea::vertical()
            .id_salt("library list")
            .show(&mut c[0], |ui| list(ui, w, &used, &mut kept.lists));
        egui::ScrollArea::vertical()
            .id_salt("library page")
            .show(&mut c[1], |ui| page(ui, w, gpu, kept, copy));
    });
}

/// The search box, the category, the maker and "used in this design".
fn filter(ui: &mut egui::Ui, w: &mut Window) {
    let f = &mut w.library.filter;
    ui.add(
        egui::TextEdit::singleline(&mut f.query)
            .id(egui::Id::unique("library search"))
            .hint_text("capacitance=100nF package~0603, or words")
            .desired_width(f32::INFINITY),
    )
    .widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, "Library search"));
    let categories = w.library.categories();
    let f = &mut w.library.filter;
    ui.horizontal(|ui| {
        let l = ui.label("Category");
        egui::ComboBox::from_id_salt("library category")
            .selected_text(f.category.as_deref().unwrap_or("All"))
            .show_ui(ui, |ui| {
                ui.selectable_value(&mut f.category, None, "All");
                for c in categories {
                    ui.selectable_value(&mut f.category, Some(c.clone()), c);
                }
            })
            .response
            .labelled_by(l.id);
        let l = ui.label("Maker");
        ui.add(
            egui::TextEdit::singleline(&mut f.maker)
                .id(egui::Id::unique("library maker"))
                .desired_width(100.0),
        )
        .labelled_by(l.id);
        ui.checkbox(&mut f.used, "Used in this design");
    });
}

/// Each library, and under it each kind's rows the filter keeps, those in
/// view laid out (#2610).
fn list(ui: &mut egui::Ui, w: &mut Window, used: &BTreeSet<String>, kept: &mut Lists) {
    let mut chosen: Option<(Kind, String)> = None;
    let searching = w.library.filter.search().is_some() && w.library.found.is_none();
    if searching {
        ui.label("Searching…");
    }
    for lib in &w.library.libs {
        // One that can't be read holds nothing to open (#1969).
        if let Some(e) = &lib.error {
            ui.colored_label(ui.visuals().warn_fg_color, format!("⚠ {}: {e}", lib.alias));
            continue;
        }
        let title = format!(
            "{} ({})",
            lib.alias,
            lib.revision.get(..8).unwrap_or(&lib.revision)
        );
        egui::CollapsingHeader::new(title)
            .id_salt(("library", &lib.alias))
            .default_open(lib.alias == "self")
            .show(ui, |ui| {
                for kind in Kind::ALL {
                    let rows = w.library.shown(&lib.alias, kind, used);
                    let listed = lib.rows.contains_key(&kind);
                    let count = lib.counts.get(&kind).copied().unwrap_or(0);
                    let head = if listed {
                        format!("{} ({} of {count})", kind.title(), rows.len())
                    } else {
                        format!("{} ({count})", kind.title())
                    };
                    egui::CollapsingHeader::new(head)
                        .id_salt(("library", &lib.alias, kind))
                        .default_open(kind == Kind::Libcomp)
                        .show(ui, |ui| {
                            let heights = kept.entry((lib.alias.clone(), kind)).or_default();
                            // Components by category: its heading is part
                            // of its first row.
                            let headed = |k: usize| {
                                let over = k.checked_sub(1).map(|k| &rows[k].category);
                                kind == Kind::Libcomp && over != Some(&rows[k].category)
                            };
                            heights.show_headed(ui, rows.len(), headed, |ui, k| {
                                let r = rows[k];
                                if headed(k) {
                                    ui.weak(&r.category);
                                }
                                let on = w.library.page.reference == r.reference;
                                if row(ui, on, r) {
                                    chosen = Some((kind, r.reference.clone()));
                                }
                            });
                        });
                }
            });
    }
    if let Some((k, r)) = chosen {
        w.library_choose(k, &r);
    }
}

/// One row: its title, its part number and its faults; clicked chooses
/// it.
fn row(ui: &mut egui::Ui, on: bool, r: &Row) -> bool {
    let mut text = r.title.clone();
    if !r.mpn.is_empty() {
        text.push_str("  ");
        text.push_str(&r.mpn);
    }
    if r.faults > 0 {
        text.push_str(&format!("  ⚠{}", r.faults));
    }
    let resp = ui.selectable_label(on, text);
    let resp = match &r.error {
        Some(e) => resp.on_hover_text(e),
        None => resp.on_hover_text(&r.reference),
    };
    resp.clicked()
}

/// The chosen object's page.
fn page(
    ui: &mut egui::Ui,
    w: &mut Window,
    gpu: Option<&RenderState>,
    kept: &mut Kept,
    copy: &mut Option<String>,
) {
    let Some(kind) = w.library.page.kind else {
        ui.weak("Choose a component, symbol or footprint.");
        return;
    };
    let reference = w.library.page.reference.clone();
    ui.strong(&reference);
    ui.horizontal(|ui| {
        if ui.button("Copy reference").clicked() {
            *copy = Some(reference.clone());
        }
        if ui
            .button("Request…")
            .on_hover_text("Ask the agent to do something with it")
            .clicked()
        {
            w.comment_on(
                crate::core::comments::Type::Request,
                std::slice::from_ref(&reference),
            );
        }
    });
    if matches!(kind, Kind::Libcomp | Kind::Symbol) {
        symbol(ui, w, kept);
    }
    if matches!(kind, Kind::Libcomp | Kind::Footprint) {
        footprint(ui, w, gpu, kept);
    }
    if let Some(v) = w.library.page.show.clone() {
        component(ui, w, &reference, &v);
    }
    late(ui, w);
}

/// What arrives after the page is up: a refusal, the footprint's facts and
/// a component's release. It comes last, so nothing above it moves: a
/// button that moved between a click's press and release lost the click
/// (#2543).
fn late(ui: &mut egui::Ui, w: &Window) {
    let p = &w.library.page;
    if let Some(e) = &p.error {
        ui.colored_label(
            ui.visuals().error_fg_color,
            format!("{}: {}", crate::ui::canvas::code_word(e.code), e.message),
        );
    }
    if let Some(state) = &p.release {
        ui.label(format!("Release: {state}"));
    }
    if let Some(f) = &p.facts {
        if p.kind == Some(Kind::Libcomp) {
            ui.separator();
            ui.strong("Footprint");
        }
        for line in f.lines() {
            ui.label(line);
        }
    }
}

/// What a component's `libcomp.show` says: its fields, datasheets, uses in
/// this design and faults.
fn component(ui: &mut egui::Ui, w: &mut Window, reference: &str, v: &Value) {
    fields(ui, v);
    let links = datasheets(v);
    if !links.is_empty() {
        ui.separator();
        for (title, url) in links {
            ui.hyperlink_to(title, url);
        }
    }
    let placed = w.library_where_used(reference);
    ui.separator();
    ui.strong(format!("Used in this design ({})", placed.len()));
    let mut go = None;
    for (refdes, r) in &placed {
        ui.horizontal(|ui| {
            ui.label(refdes);
            let b = ui.small_button("Show");
            // Named for its designator: other tiles have Show buttons.
            b.widget_info(|| {
                egui::WidgetInfo::labeled(egui::Role::Button, true, format!("Show {refdes}"))
            });
            if b.on_hover_text(format!("Show {refdes}")).clicked() {
                go = Some(r.clone());
            }
        });
    }
    if let Some(r) = go {
        w.go_to(&r);
    }
    let faults = v["faults"].as_array().cloned().unwrap_or_default();
    if !faults.is_empty() {
        ui.separator();
        ui.strong(format!("Faults ({})", faults.len()));
        for f in faults {
            ui.colored_label(
                ui.visuals().warn_fg_color,
                f["message"].as_str().unwrap_or(""),
            );
        }
    }
}

/// A component's fields from `libcomp.show`.
fn fields(ui: &mut egui::Ui, v: &Value) {
    let l = &v["libcomp"];
    let s = |x: &Value| x.as_str().unwrap_or("").to_owned();
    let mut rows: Vec<(String, String)> = vec![
        ("Value".into(), s(&l["value"])),
        ("Description".into(), s(&l["description"])),
        ("Category".into(), s(&v["category"])),
        ("Maker".into(), s(&l["manufacturer"])),
        ("MPN".into(), s(&l["mpn"])),
    ];
    for (k, x) in l["parameters"].as_object().into_iter().flatten() {
        rows.push((k.clone(), s(x)));
    }
    let alternates: Vec<String> = l["alternates"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|a| format!("{} {}", s(&a["manufacturer"]), s(&a["mpn"])))
        .collect();
    if !alternates.is_empty() {
        rows.push(("Alternates".into(), alternates.join(", ")));
    }
    let offers: Vec<String> = l["offers"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|o| format!("{} {}", s(&o["supplier"]), s(&o["sku"])))
        .collect();
    if !offers.is_empty() {
        rows.push(("Offers".into(), offers.join(", ")));
    }
    egui::Grid::new("library fields")
        .striped(true)
        .show(ui, |ui| {
            for (k, x) in rows.into_iter().filter(|(_, x)| !x.is_empty()) {
                ui.label(k);
                ui.label(x);
                ui.end_row();
            }
        });
}

/// The symbol drawn as the sheet draws it, fitted to its paper.
fn symbol(ui: &mut egui::Ui, w: &Window, kept: &mut Kept) {
    let (rect, r) = ui.allocate_exact_size(
        egui::vec2(ui.available_width(), PREVIEW),
        egui::Sense::hover(),
    );
    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Image, true, "Symbol preview"));
    let Some(sc) = &w.library.page.symbol else {
        ui.painter_at(rect)
            .rect_filled(rect, 4.0, ui.visuals().faint_bg_color);
        return;
    };
    let px = [f64::from(rect.width()), f64::from(rect.height())];
    let [a, b] = sc.paper.rect;
    let mut cam = Camera::fit([(b[0] - a[0]).abs(), (b[1] - a[1]).abs()], px);
    cam.centre = [(a[0] + b[0]) / 2.0, (a[1] + b[1]) / 2.0];
    let key = format!(
        "{} {}",
        sc.revision,
        w.library.page.symbol_of.as_deref().unwrap_or_default()
    );
    if kept.lines.as_ref().is_none_or(|(k, _)| *k != key) {
        kept.lines = Some((key, crate::core::geom::Cut::of(sc, cam.zoom)));
    }
    let lines = &kept.lines.as_ref().expect("just cut").1;
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 4.0, sc.paper.colour);
    let screen = |p: [f64; 2]| {
        let q = cam.to_screen(p, px);
        Pos2::new(rect.left() + q[0] as f32, rect.top() + q[1] as f32)
    };
    for (i, it) in sc.items.iter().enumerate() {
        crate::ui::canvas::paint_item(
            &painter,
            ui.ctx(),
            it,
            &lines.lines[i],
            &screen,
            cam.zoom as f32,
            None,
            &mut kept.textures,
        );
    }
}

/// The footprint drawn as the board draws it, every layer, seen from
/// above; boards need a GPU, as the Board tile says.
fn footprint(ui: &mut egui::Ui, w: &Window, gpu: Option<&RenderState>, kept: &mut Kept) {
    let (rect, r) = ui.allocate_exact_size(
        egui::vec2(ui.available_width(), PREVIEW),
        egui::Sense::hover(),
    );
    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Image, true, "Footprint preview"));
    let (Some(board), Some(rs)) = (&w.library.page.footprint, gpu) else {
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, 4.0, ui.visuals().faint_bg_color);
        if gpu.is_none() {
            painter.text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                "Footprints need a GPU",
                egui::FontId::proportional(12.0),
                ui.visuals().weak_text_color(),
            );
        }
        return;
    };
    // By the footprint: every footprint.scene names its board "" (#1966).
    let key = format!(
        "{} {}",
        board.revision,
        w.library.page.footprint_of.as_deref().unwrap_or_default()
    );
    if let Some(why) = kept.cant.of(rect.size(), &key) {
        return plain::cant_draw(ui, rect, "footprints", why);
    }
    if kept.cut.as_ref().is_none_or(|(k, _)| *k != key) {
        kept.cut = Some((key.clone(), crate::core::board::Cut::of(board)));
    }
    let cut = &kept.cut.as_ref().expect("just cut").1;
    let ppp = ui.ctx().pixels_per_point();
    let size = [
        (rect.width() * ppp).round().max(1.0) as u32,
        (rect.height() * ppp).round().max(1.0) as u32,
    ];
    let frame = Frame::fitted(cut, board, size);
    let gpu = &mut kept.gpu;
    let drawn = plain::tried(&rs.device, || {
        gpu.get_or_insert_with(|| Gpu::new(&rs.device, &rs.adapter))
            .render(&rs.device, &rs.queue, size, &frame)
    });
    let view = match drawn {
        Ok(view) => view,
        Err(why) => {
            kept.gpu = None;
            let why = kept.cant.keep(rect.size(), &key, why);
            return plain::cant_draw(ui, rect, "footprints", why);
        }
    };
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
    ui.painter_at(rect).image(id, rect, uv, Color32::WHITE);
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui_kittest::Harness;
    use egui_kittest::kittest::{NodeT, Queryable};
    use serde_json::json;

    /// The window, what the lists keep, and the content's height.
    type State = (Window, Lists, f32);

    /// The list of a library of `n` components in two categories.
    fn tile(n: usize) -> Harness<'static, State> {
        sized(n, 400.0)
    }

    /// The same in a window `high` points high.
    fn sized(n: usize, high: f32) -> Harness<'static, State> {
        let mut w = Window::for_test_as("me");
        w.library.listed(&json!({"libraries": [
            {"alias": "self", "revision": "s1", "libcomps": n, "symbols": 0, "footprints": 0}]}));
        let comps: Vec<Value> = (0..n)
            .map(|k| {
                json!({"id": format!("c{k}"), "reference": format!("lib/self/libcomp/c{k}"),
                       "value": format!("part {k}"),
                       "category": if k < n / 2 { "capacitor" } else { "resistor" }})
            })
            .collect();
        (w.library).rows_of("self", Kind::Libcomp, &json!({"libcomps": comps}));
        let mut h = Harness::builder()
            .with_size(egui::vec2(320.0, high))
            .with_context_setup(ryu_app::fonts::install)
            .build_ui_state(
                |ui, (w, kept, height): &mut State| {
                    let out = egui::ScrollArea::vertical()
                        .show(ui, |ui| list(ui, w, &BTreeSet::new(), kept));
                    *height = out.content_size.y;
                },
                (w, Lists::new(), 0.0),
            );
        h.run_steps(4);
        h
    }

    /// #2610: a library of thousands lays out the rows in view, the rest
    /// reached by scrolling, and a row clicked is its component.
    #[test]
    fn thousands_of_components_draw_only_those_in_view() {
        let mut h = tile(5_000);
        let drawn = h.query_all_by_label_contains("part ").count();
        assert!((4..40).contains(&drawn), "{drawn} rows laid out");
        h.hover_at(egui::pos2(100.0, 200.0));
        // Past the second category's heading.
        for _ in 0..600 {
            if h.query_by_label("part 2510").is_some() {
                break;
            }
            h.event(egui::Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                delta: egui::vec2(0.0, -200.0),
                modifiers: egui::Modifiers::NONE,
                phase: egui::TouchPhase::Move,
                source: egui::MouseWheelSource::Wheel,
            });
            h.run_steps(2);
        }
        h.run_steps(20);
        let drawn = h.query_all_by_label_contains("part ").count();
        assert!((4..40).contains(&drawn), "{drawn} rows laid out");
        let (k, at) = (2_490..2_600)
            .filter_map(|k| Some((k, h.query_by_label(&format!("part {k}"))?.rect())))
            .find(|(_, at)| (100.0..300.0).contains(&at.center().y))
            .expect("a row in view");
        h.hover_at(at.center());
        h.get_by_label(&format!("part {k}")).click();
        h.run_steps(3);
        let chosen = &h.state().0.library.page.reference;
        assert_eq!(*chosen, format!("lib/self/libcomp/c{k}"));
    }

    /// Each category is headed once, over its first component.
    #[test]
    fn each_category_is_headed_once() {
        let h = tile(6);
        for (category, first) in [("capacitor", "part 0"), ("resistor", "part 3")] {
            let head = h.get_by_label(category).rect();
            let row = h.get_by_label(first).rect();
            assert!(head.bottom() <= row.top() && row.top() - head.bottom() < 10.0);
        }
    }
    /// The list is as long before its rows were seen as with each laid out:
    /// a category's heading isn't counted for every row, so the scroll bar
    /// is right and the wheel moves as far as it asks.
    #[test]
    fn the_list_is_as_long_as_its_rows() {
        let (part, whole) = (tile(300), sized(300, 12_000.0));
        let drawn = whole.query_all_by_label_contains("part ").count();
        assert_eq!(drawn, 300, "the tall window shows them all");
        let (part, whole) = (part.state().2, whole.state().2);
        assert!((part - whole).abs() < 1.0, "{part} against {whole}");
    }

    /// Tab goes from the first component to the last, as it did when every
    /// row was laid out.
    #[test]
    fn the_keyboard_reaches_every_component() {
        let mut h = tile(200);
        let mut reached = BTreeSet::new();
        for _ in 0..210 {
            h.key_press(egui::Key::Tab);
            h.run_steps(2);
            let on = h.query_all_by(|n| n.is_focused());
            reached.extend(on.filter_map(|n| n.accesskit_node().label()));
        }
        let parts = (0..200).filter(|k| reached.contains(&format!("part {k}")));
        assert_eq!(parts.count(), 200);
    }
}
