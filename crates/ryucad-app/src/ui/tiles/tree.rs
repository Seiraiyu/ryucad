//! The Tree tile (design 199, Tree): a search field and filters over
//! `core::tree`'s rows, each row an icon, today's text and its state's
//! badges, kept to 20 points; the keyboard moves through it while it has
//! focus.

use crate::core::model::BodyKey;
use crate::core::tree::{Act, Inputs, Key, Row, Shown, Source, Tint};
pub use crate::core::tree::{assembly_text, mark_text, part_text, row_of, row_text};
use crate::core::workspace::Workspace;
use crate::ui::icon::{self, Icon, Ink};
use crate::ui::style::{self, Palette};
use crate::ui::view::View;
use eframe::egui::{self, Color32, Sense, text::LayoutJob};
use std::sync::Arc;

/// A row's height at `ui.scale` 1.0.
pub const ROW: f32 = 20.0;
/// An icon's size in a row.
const ICON: f32 = 16.0;
/// How far each level is indented.
const INDENT: f32 = 16.0;

/// The colour a tint is in this look.
pub fn tint(p: &Palette, t: Tint) -> Color32 {
    style::rgb(match t {
        Tint::Plain => p.text,
        Tint::Accent => p.accent,
        Tint::Weak => p.text_weak,
        Tint::Danger => p.danger,
        Tint::Warn => p.warning,
        Tint::Ok => p.ok,
    })
}

/// How a row's or a badge's icon is drawn: in the look's colours, but an
/// outline when its tint says it is used up, hidden, failed or stale. On
/// the chosen row and under the pointer (`lit`) weak grey is too faint, so
/// it reads as the row's text does. In high contrast nothing rests on
/// colour: it is the text's, on the chosen row too.
pub fn ink(p: &Palette, t: Tint, chosen: bool, lit: bool) -> Ink {
    let high = p.icon.is_none();
    match t {
        _ if chosen && high => Ink::Flat(style::rgb(p.select_fg)),
        Tint::Accent if high => Ink::Flat(style::rgb(p.text)),
        Tint::Plain | Tint::Accent => Ink::Colour(tint(p, t)),
        Tint::Weak if chosen => Ink::Flat(style::rgb(p.select_fg)),
        Tint::Weak if lit => Ink::Flat(style::rgb(p.text)),
        _ => Ink::Flat(tint(p, t)),
    }
}

/// An icon by its name, else a question mark.
pub fn icon_named(name: &str) -> Icon {
    crate::ui::toolbar::icon_of(name).unwrap_or(Icon::QUESTION)
}

/// Design 199's icon sheet (`core::tree::SHEET`): every icon a row or a
/// badge takes at 32 and 16 points, tinted as the tree tints it, with
/// what it stands for and its name, by section in two columns, as 11.A's
/// approved sheet lays them out.
pub fn sheet(ui: &mut egui::Ui, p: &Palette) {
    use crate::core::tree::SHEET;
    let section = |ui: &mut egui::Ui, title: &str| {
        ui.add_space(8.0);
        ui.label(
            egui::RichText::new(title.to_uppercase())
                .size(11.0)
                .strong()
                .color(style::rgb(p.text_weak)),
        );
        ui.add_space(4.0);
    };
    let entry = |ui: &mut egui::Ui, (label, name, t): &crate::core::tree::SheetEntry| {
        ui.horizontal(|ui| {
            let c = ink(p, *t, false, false);
            let glyph = icon_named(name);
            icon::show(ui, glyph, 28.0, c);
            ui.add_space(4.0);
            icon::show(ui, glyph, 14.0, c);
            ui.add_space(6.0);
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                ui.label(*label);
                ui.label(
                    egui::RichText::new(*name)
                        .monospace()
                        .size(11.0)
                        .color(style::rgb(p.text_weak)),
                );
            });
        });
    };
    ui.horizontal_top(|ui| {
        for part in [&SHEET[..4], &SHEET[4..]] {
            ui.vertical(|ui| {
                ui.set_width(380.0);
                for (title, entries) in part {
                    section(ui, title);
                    for e in *entries {
                        entry(ui, e);
                    }
                }
            });
        }
    });
}

/// The tree's keyboard focus: one widget over the rows, so arrows reach
/// it rather than moving egui's focus between rows.
fn focus_id(ui: &egui::Ui) -> egui::Id {
    ui.scope_id().with("tree focus")
}

/// Whether a stable name of `body` starts with the hex query `q`.
fn names(ws: &Workspace, body: &BodyKey, q: &str) -> bool {
    let Some(m) = ws.model.meshes.get(body).and_then(|m| m.mesh.as_ref().ok()) else {
        return false;
    };
    let hex = ryucad::mesh::name_hex;
    m.faces.iter().any(|f| hex(&f.name).starts_with(q))
        || m.edges.iter().any(|(n, _)| hex(n).starts_with(q))
        || m.vertices.iter().any(|(n, _)| hex(n).starts_with(q))
}

/// The search field, its count and the filters.
fn search(ui: &mut egui::Ui, view: &mut View, shown: usize) {
    let tree = &mut view.tree;
    let keys = view
        .commands
        .keys
        .get("tree.find")
        .cloned()
        .unwrap_or_default();
    ui.horizontal(|ui| {
        icon::show(
            ui,
            Icon::MAGNIFYING_GLASS,
            14.0,
            ui.visuals().weak_text_color(),
        );
        let searching = !tree.query.is_empty();
        // Room for the count and its clear button when searching.
        let room = if searching { 90.0 } else { 8.0 };
        let edit = egui::TextEdit::singleline(&mut tree.query)
            .hint_text(format!("Search tree  {keys}"))
            .desired_width((ui.available_width() - room).max(60.0));
        let r = ui.add(edit);
        r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::SearchInput, true, "Search tree"));
        if std::mem::take(&mut view.tree_find) {
            r.request_focus();
        }
        // Down from the field goes into the rows.
        if r.has_focus() && ui.input(|i| i.key_pressed(egui::Key::ArrowDown)) {
            view.tree_take_focus = true;
        }
        if searching {
            ui.weak(format!("{shown} rows"));
            let clear = icon::button(
                ui,
                Icon::X,
                12.0,
                "Clear search",
                "Clear search",
                false,
                Ok(()),
            );
            if clear.clicked() {
                tree.query.clear();
            }
        }
    });
    // The filters wrap where the tile is narrow (#387).
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        for (label, on, tip) in [
            (
                "Failing",
                &mut tree.failing,
                "Only what failed, and what holds it",
            ),
            ("Changed", &mut tree.changed, "Only what a compare marks"),
            ("Hidden", &mut tree.hidden, "Only what is hidden"),
        ] {
            let b = egui::Button::selectable(*on, egui::RichText::new(label).small());
            if ui.add(b).on_hover_text(tip).clicked() {
                *on = !*on;
            }
        }
    });
}

/// A row's text as drawn: its id in the text colour, the rest weak, the
/// query's match marked.
fn text_job(
    ui: &egui::Ui,
    row: &Row,
    mark: Option<(usize, usize)>,
    colour: Color32,
    weak: Color32,
) -> LayoutJob {
    let font = egui::TextStyle::Body.resolve(ui.style());
    let split = row
        .text
        .find(" (")
        .or_else(|| row.text.find(": "))
        .unwrap_or(row.text.len());
    let mut job = LayoutJob::default();
    // What a badge says beside its icon isn't painted twice.
    let said = row.badges.iter().find_map(|b| {
        let words = format!(", {}", b.label.as_ref()?);
        let at = row.text.find(&words)?;
        Some((at, at + words.len()))
    });
    // Pieces at the id's end, the match's ends and what is left out.
    let mut cuts = vec![0, split, row.text.len()];
    if let Some((a, b)) = said {
        cuts.extend([a, b]);
    }
    if let Some((a, b)) = mark {
        cuts.extend([a, b]);
    }
    cuts.sort_unstable();
    cuts.dedup();
    for w in cuts.windows(2) {
        let (a, b) = (w[0], w[1]);
        if a == b || !row.text.is_char_boundary(a) || !row.text.is_char_boundary(b) {
            continue;
        }
        if said.is_some_and(|(x, y)| a >= x && b <= y) {
            continue;
        }
        let in_mark = mark.is_some_and(|(x, y)| a >= x && b <= y);
        let (color, background) =
            mark_colours(in_mark, if a < split { colour } else { weak }, ui.visuals());
        let fmt = egui::TextFormat {
            font_id: font.clone(),
            color,
            background,
            ..Default::default()
        };
        job.append(&row.text[a..b], 0.0, fmt);
    }
    job
}

/// What happened on one row this frame.
#[derive(Default)]
struct Did {
    clicked: bool,
    caret: bool,
    act: Option<Act>,
    run: Option<(&'static str, String)>,
    /// The keyboard's menu on this row: drawn (`Some`), open or not.
    keyed: Option<bool>,
}

/// The tree's rows from what the window holds, and whether the project is
/// small enough to load whole (at most `LOAD_WHOLE` parts), so Expand all
/// may load what it opens. Built again only when one of their inputs'
/// revisions moves (`core::tree::Inputs`, #1503); the tile, the tree's
/// saving and its commands share them.
pub fn rows(ws: &Workspace) -> (Arc<Vec<Row>>, bool) {
    let whole = ws.model.listed.len() <= crate::core::workspace::LOAD_WHOLE;
    let shown: Vec<String> = ws.model.shown().into_iter().map(str::to_owned).collect();
    let inputs = Inputs {
        model: ws.model.tree_rev(),
        compare: ws.comparing.compare.as_ref().map(|c| c.generation),
        states: ws.pdm.states.generation,
        doctor: ws.session.doctor_rev,
        merge: ws.branches.merge_rev,
        bom: ws.pdm.bom.rev,
        drawings: ws.drawings.rows_rev,
        annotations: ws.annotations.generation,
        shown: shown.clone(),
    };
    let mut cached = ws
        .tree_rows
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let rows = cached.rows(inputs, || {
        let pdm = crate::core::palette::pdm_names(&ws.pdm.bom);
        let assumed = ws.annotations.assumed();
        let src = Source {
            model: &ws.model,
            compare: ws.comparing.compare.as_ref(),
            states: &ws.pdm.states,
            doctor: ws.session.doctor.as_ref(),
            merge: ws.branches.merge.as_ref().map(|m| &m.status),
            pdm: &pdm,
            shown: &shown,
            drawings: &ws.drawings.drawing_rows,
            assumed: &assumed,
        };
        crate::core::tree::rows(&src)
    });
    (rows, whole)
}

/// Draws one row.
#[allow(clippy::too_many_arguments)]
fn row_ui(
    ui: &mut egui::Ui,
    ws: &Workspace,
    view: &View,
    row: &Row,
    shown: &Shown,
    open: bool,
    narrowing: bool,
    focused: bool,
) -> Did {
    let mut did = Did::default();
    let p = view.palette(ui.visuals().dark_mode);
    let chosen = row.choose.is_some() && view.chosen == row.choose;
    let cursor = focused && view.tree.cursor.as_deref() == Some(row.id.as_str());
    let colour = if chosen {
        style::rgb(p.select_fg)
    } else if let Some(c) = row.colour {
        style::color32(c)
    } else if row.failed && row.tint == Tint::Danger {
        style::rgb(p.danger)
    } else if row.weak {
        style::rgb(p.text_weak)
    } else {
        style::rgb(p.text)
    };
    let weak = if chosen || row.colour.is_some() || row.failed {
        colour
    } else {
        style::rgb(p.text_weak)
    };
    // A solid's row stands out, as a strong label does.
    let colour = if row.strong && !chosen && !row.failed && !row.weak {
        ui.visuals().strong_text_color()
    } else {
        colour
    };
    let job = text_job(ui, row, shown.mark, colour, weak);
    let galley = ui.painter().layout_job(job);
    let text_w = galley.size().x;
    let labels: Vec<Option<std::sync::Arc<egui::Galley>>> = row
        .badges
        .iter()
        .map(|b| {
            let font = egui::TextStyle::Body.resolve(ui.style());
            let text = b.label.clone()?;
            Some(ui.painter().layout_no_wrap(text, font, weak))
        })
        .collect();
    let labels_w: f32 = labels.iter().flatten().map(|g| g.size().x + 4.0).sum();
    // As wide as what it draws, so a long row scrolls rather than being
    // cut at the tile's edge (#387: at 200 % the tree is narrow).
    let needed = 4.0
        + row.depth as f32 * INDENT
        + 14.0
        + if row.hideable { 20.0 } else { 0.0 }
        + ICON
        + 5.0
        + text_w
        + 5.0
        + row.badges.len() as f32 * 17.0
        + labels_w;
    let width = ui.available_width().max(needed).max(120.0);
    let (rect, r) = ui.allocate_exact_size(egui::vec2(width, ROW), Sense::click());
    r.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, chosen, &row.text));
    // Under the pointer weak text is too faint on the row's fill, so it
    // reads as the rest does.
    let lit = r.hovered() && !chosen;
    let (galley, colour) = if lit && !row.failed && row.colour.is_none() {
        let text = style::rgb(p.text);
        let colour = if row.weak { text } else { colour };
        let job = text_job(ui, row, shown.mark, colour, text);
        (ui.painter().layout_job(job), colour)
    } else {
        (galley, colour)
    };
    let visible = ui.is_rect_visible(rect);
    let painter = ui.painter_at(rect.expand2(egui::vec2(0.0, 1.0)));
    if visible {
        if chosen {
            painter.rect_filled(rect, 0.0, style::rgb(p.select_bg));
        } else if r.hovered() {
            painter.rect_filled(rect, 0.0, ui.visuals().widgets.hovered.weak_bg_fill);
        }
        if cursor {
            painter.rect_stroke(
                rect.shrink(0.5),
                0.0,
                egui::Stroke::new(1.0, style::rgb(p.focus)),
                egui::StrokeKind::Inside,
            );
        }
    }
    let mut x = rect.min.x + 4.0 + row.depth as f32 * INDENT;
    let mid = rect.center().y;
    // The caret: open or close what is under the row.
    if row.children && !narrowing {
        let c = egui::Rect::from_center_size(egui::pos2(x + 6.0, mid), egui::vec2(12.0, ROW));
        let cr = ui.interact(c, ui.scope_id().with(("caret", &row.id)), Sense::click());
        let name = format!("{} {}", if open { "Collapse" } else { "Expand" }, row.text);
        cr.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &name));
        if visible {
            let i = if open {
                Icon::CARET_DOWN
            } else {
                Icon::CARET_RIGHT
            };
            icon::paint(
                ui.painter(),
                egui::Rect::from_center_size(c.center(), egui::vec2(11.0, 11.0)),
                i,
                &p,
                style::rgb(p.text_weak),
            );
        }
        did.caret = cr.clicked();
    }
    x += 14.0;
    // An instance's or a copy's Show box.
    if row.hideable
        && let Some(reference) = &row.reference
    {
        let b =
            egui::Rect::from_min_size(egui::pos2(x, rect.min.y + 1.0), egui::vec2(18.0, ROW - 2.0));
        let mut shown_now = !row.hidden;
        let label = format!("Show {reference}");
        // Placed, not put: the row stays `ROW` high (`put` moved the
        // cursor past the box, so a row with one was 23 points).
        let cb = ui.place(b, egui::Checkbox::without_text(&mut shown_now));
        cb.widget_info(|| {
            egui::WidgetInfo::selected(egui::Role::CheckBox, true, shown_now, &label)
        });
        let cb = cb.on_hover_text(if shown_now {
            "Shown: click to hide (Tab in the view, Space in the tree)"
        } else {
            "Hidden: click to show (Shift+Tab in the view, Space in the tree)"
        });
        if cb.changed() {
            did.act = Some(if shown_now {
                Act::Show(reference.clone())
            } else {
                Act::Hide(reference.clone())
            });
        }
        x += 20.0;
    }
    let icon_rect =
        egui::Rect::from_center_size(egui::pos2(x + ICON / 2.0, mid), egui::vec2(ICON, ICON));
    if visible {
        let ink = ink(&p, row.tint, chosen, lit);
        icon::paint(ui.painter(), icon_rect, icon_named(row.icon), &p, ink);
    }
    x += ICON + 5.0;
    if visible {
        ui.painter()
            .galley(egui::pos2(x, mid - galley.size().y / 2.0), galley, colour);
    }
    x += text_w + 5.0;
    for (k, (b, label)) in row.badges.iter().zip(labels).enumerate() {
        let mut br = egui::Rect::from_center_size(egui::pos2(x + 7.0, mid), egui::vec2(14.0, 14.0));
        if visible {
            let ink = ink(&p, b.tint, chosen, lit);
            icon::paint(ui.painter(), br, icon_named(b.icon), &p, ink);
        }
        if let Some(g) = label {
            let w = g.size().x + 4.0;
            if visible {
                let at = egui::pos2(br.max.x + 3.0, mid - g.size().y / 2.0);
                let c = if lit { colour } else { weak };
                ui.painter().galley_with_override_text_color(at, g, c);
            }
            br.max.x += w;
            x += w;
        }
        ui.interact(
            br,
            ui.scope_id().with(("badge", &row.id, k)),
            Sense::hover(),
        )
        .on_hover_text(&b.tip);
        x += 17.0;
    }
    let r = match &row.tip {
        Some(t) => r.on_hover_text(t),
        None => r,
    };
    did.clicked = r.clicked();
    // A part's row opened by a double click, as View > Open does (#541).
    if r.double_clicked() && row.menu == Some(crate::core::command::Row::Part) {
        did.run = row.reference.clone().map(|t| ("view.show_row", t));
    }
    // The registry's commands for the row, and a solid's Hide or Unhide
    // ("Open" is View > Open's: the window's focus, #541).
    // A menu the keyboard opened stays that popup until it closes (a
    // context menu is another popup, so it would never show).
    let keyed = view.tree_menu.as_deref() == Some(row.id.as_str());
    if row.menu.is_some() || row.solid {
        let popup = if keyed {
            let opening = view.tree_menu_opening;
            egui::Popup::menu(&r).open_memory(opening.then_some(egui::SetOpenCommand::Bool(true)))
        } else {
            egui::Popup::context_menu(&r)
        };
        let shown = popup.show(|ui| {
            let reference = row.reference.clone().unwrap_or_default();
            if row.solid {
                let (label, act) = if row.hidden {
                    ("Unhide", Act::Show(reference.clone()))
                } else {
                    ("Hide", Act::Hide(reference.clone()))
                };
                if ui.button(label).clicked() {
                    did.act = Some(act);
                    ui.close();
                }
            }
            if let Some(kind) = row.menu {
                use crate::core::command::{Context, offered_through};
                let through = ws.model.all_see_through(&reference);
                // Expand and Collapse below only where rows come under it.
                if let Some((id, _)) = crate::ui::commands::context_menu_where(
                    ui,
                    &view.commands,
                    Context::Row(kind),
                    Some(&reference),
                    row.import,
                    |id| {
                        (row.children || !crate::core::command::below(id))
                            && offered_through(id, through)
                    },
                ) {
                    // The tree's own commands act on the row by its id.
                    let target = if id.starts_with("tree.") {
                        row.id.clone()
                    } else {
                        reference.clone()
                    };
                    did.run = Some((id, target));
                }
            }
        });
        if keyed {
            did.keyed = Some(shown.is_some());
        }
    }
    did
}

/// Chooses a tree row's feature, as a click does: its form opens, and a
/// sketch frames itself, an instance everything it places, anything else
/// its solid. Choosing the chosen row with Ctrl/Cmd unchooses it.
pub(crate) fn choose(
    ws: &mut Workspace,
    view: &mut View,
    key: Option<BodyKey>,
    gone: bool,
    frame: bool,
) {
    view.chosen = key;
    view.marked.clear();
    if gone {
        ws.open_form(None);
        ws.choose(None);
        return;
    }
    ws.open_form(view.chosen.clone());
    ws.choose(view.chosen.clone());
    if frame && let Some(k) = view.chosen.clone() {
        let bodies = ws.model.framed(&k);
        view.fit_all(ws, &bodies);
    }
}

/// Goes to `key` from the tree or the palette (#737, #778): shows its
/// part if the window doesn't, then chooses and frames it as a click on
/// its row does. The viewport's picks call [`choose`]: what they pick is
/// shown already.
pub(crate) fn go_to(ws: &mut Workspace, view: &mut View, key: BodyKey, gone: bool) {
    ws.show_part(&key.0);
    choose(ws, view, Some(key), gone, true);
}

/// The keys the tree takes this frame, while it has the keyboard.
fn keys(ui: &egui::Ui) -> Vec<Key> {
    // By each press's own modifiers, as the window's keymap reads them.
    ui.input(|i| {
        i.events
            .iter()
            .filter_map(|e| match e {
                egui::Event::Key {
                    key,
                    pressed: true,
                    modifiers,
                    ..
                } => match key {
                    egui::Key::F10 if modifiers.shift_only() => Some(Key::Menu),
                    _ if modifiers.any() => None,
                    egui::Key::ArrowUp => Some(Key::Up),
                    egui::Key::ArrowDown => Some(Key::Down),
                    egui::Key::ArrowLeft => Some(Key::Left),
                    egui::Key::ArrowRight => Some(Key::Right),
                    egui::Key::Enter => Some(Key::Enter),
                    egui::Key::Space => Some(Key::Space),
                    _ => None,
                },
                _ => None,
            })
            .collect()
    })
}

/// Parts with their solids and sketches in order, an assembly's
/// instances, mates and copies, under a search and filters. Choosing a
/// feature paints what it made and frames its solid, or paints its
/// sketch. In a compare, features are marked by how they differ, and
/// those only the other side has follow, to be chosen for their changes.
pub fn tree(ui: &mut egui::Ui, ws: &mut Workspace, view: &mut View) {
    let (rows, _) = rows(ws);
    // Find in tree (#1272): its own row once there; a subassembly not
    // loaded yet is opened by hand, which loads it, and sought again.
    if let Some((path, since)) = view.tree_seek.clone() {
        let waited = ui.input(|i| i.time) - since;
        match view.tree.seek(&rows, &path, waited) {
            crate::core::tree::Seek::Found(id) => {
                view.tree_take_focus = true;
                view.tree_reveal = Some(id);
                view.tree_seek = None;
            }
            crate::core::tree::Seek::Waiting => ui.ctx().request_repaint(),
            crate::core::tree::Seek::Gone => view.tree_seek = None,
        }
    }
    // A row the palette went to (#782): every row above it opened here,
    // and scrolled to as it is drawn below.
    let reveal = view
        .tree_reveal
        .take()
        .filter(|id| view.tree.reveal(&rows, id));
    let shown = view
        .tree_shown
        .shown(&view.tree, &rows, ws.model.generation, &|b, q| {
            names(ws, b, q)
        });
    let narrowed_by =
        |t: &crate::core::tree::Tree| (t.query.clone(), t.failing, t.changed, t.hidden);
    let before = narrowed_by(&view.tree);
    search(ui, view, shown.len());
    let renarrowed = narrowed_by(&view.tree) != before;
    if let Some(n) = &view.tree_note {
        ui.colored_label(ui.visuals().warn_fg_color, n);
    }
    ui.separator();
    if ws.model.parts.is_empty() && ws.model.listed.is_empty() {
        ryu_app::panel::empty(
            ui,
            crate::ui::icon::Icon::PART,
            "No parts yet",
            "An agent makes one through the CLI, and it shows here as it is built:",
            Some("ryucad part create bracket"),
            |_| {},
        );
    } else if shown.is_empty() {
        ui.weak("Nothing matches");
    }
    let narrowing = view.tree.narrowing();
    let id = focus_id(ui);
    let mut acts: Vec<Act> = Vec::new();
    let mut run = None;
    let mut toggled: Vec<(String, bool)> = Vec::new();
    let mut area = egui::ScrollArea::both()
        .id_salt("tree rows")
        .auto_shrink(false);
    // A new search or filter starts at the first row (#736).
    if renarrowed {
        area = area.vertical_scroll_offset(0.0);
    }
    // Only the rows in view are drawn (#1503): each is `ROW` high, so the
    // scroll area's content is sized for every row, and the rows the
    // viewport meets are laid out at their place.
    let scroll = area.show_viewport(ui, |ui, viewport| {
        // Names are IDs: never broken across lines.
        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
        ui.spacing_mut().item_spacing.y = 0.0;
        let top = ui.max_rect().top();
        let height = shown.len() as f32 * ROW;
        // The space under the rows: the whole tree's commands. Measured
        // from the rows, not the screen: from the screen it grew with
        // the scroll offset, so the offset never clamped (#736).
        let room = (viewport.height() - height).max(ROW);
        ui.set_height(height + room);
        let first = ((viewport.min.y / ROW).floor().max(0.0) as usize).min(shown.len());
        let last = ((viewport.max.y / ROW).ceil().max(0.0) as usize + 1).min(shown.len());
        // A row the palette went to: scrolled to by its place, drawn or
        // not.
        if let Some(at) = reveal
            .as_deref()
            .and_then(|id| shown.iter().position(|s| rows[s.index].id == id))
        {
            let y = top + at as f32 * ROW;
            let r = egui::Rect::from_x_y_ranges(ui.max_rect().x_range(), y..=y + ROW);
            ui.scroll_to_rect(r, Some(egui::Align::Center));
        }
        let focused = ui.memory(|m| m.has_focus(id));
        let band = egui::Rect::from_x_y_ranges(
            ui.max_rect().x_range(),
            top + first as f32 * ROW..=top + last as f32 * ROW,
        );
        ui.scope_builder(egui::UiBuilder::new().max_rect(band), |ui| {
            // Rows touch: each is exactly `ROW` below the last, as the
            // band's place assumes (a child doesn't take the spacing set
            // above).
            ui.spacing_mut().item_spacing.y = 0.0;
            for s in &shown[first..last] {
                let row = &rows[s.index];
                let open = narrowing || view.tree.is_open(row);
                let did = row_ui(ui, ws, view, row, s, open, narrowing, focused);
                if did.caret || (did.clicked && row.choose.is_none() && row.children && !narrowing)
                {
                    toggled.push((row.id.clone(), !view.tree.is_open(row)));
                }
                if did.clicked || did.caret {
                    view.tree.cursor = Some(row.id.clone());
                    view.tree_take_focus = true;
                }
                if did.clicked
                    && let Some((p, d)) = &row.drawing
                {
                    acts.push(Act::Drawing(p.clone(), d.clone()));
                }
                if did.clicked
                    && let Some(k) = &row.choose
                {
                    let chosen = view.chosen.as_ref() == Some(k);
                    // The release's own modifiers, as egui's clicks are
                    // judged at it.
                    let command = ui.input(|i| {
                        i.modifiers.command || i.events.iter().any(|e| {
                            matches!(e, egui::Event::PointerButton { pressed: false, modifiers, .. }
                                    if modifiers.command)
                        })
                    });
                    match (chosen, command) {
                        (true, true) => acts.push(Act::Choose {
                            key: (String::new(), String::new()),
                            gone: false,
                        }),
                        (true, false) => {}
                        (false, _) => acts.push(Act::Choose {
                            key: k.clone(),
                            gone: row.gone,
                        }),
                    }
                }
                if let Some(a) = did.act {
                    acts.push(a);
                }
                if did.run.is_some() {
                    run = did.run;
                }
                if let Some(open) = did.keyed {
                    view.tree_menu_opening = false;
                    if !open {
                        view.tree_menu = None;
                    }
                }
            }
        });
        // A part or subassembly opened by hand loads, drawn or not; one a
        // search or filter shows doesn't.
        for s in shown.iter() {
            if let Some(l) = view.tree.loads(&rows[s.index]) {
                ws.want(l);
            }
        }
        let under = egui::Rect::from_min_size(
            egui::pos2(ui.max_rect().left(), top + height),
            egui::vec2(ui.max_rect().width(), room),
        );
        let r = ui.interact(under, ui.scope_id().with("under the rows"), Sense::click());
        r.widget_info(|| {
            egui::WidgetInfo::labeled(egui::Role::Pane, true, "Space under the tree's rows")
        });
        r.context_menu(|ui| {
            if let Some(ran) = crate::ui::commands::context_menu(
                ui,
                &view.commands,
                crate::core::command::Context::Tree,
                None,
                None,
            ) {
                run = Some((ran.0, String::new()));
            }
        });
    });
    // The rows hold the keyboard: arrows, Enter, Space and the menu key.
    let area = ui.interact(scroll.inner_rect, id, Sense::focusable_noninteractive());
    area.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Tree, true, "Tree rows"));
    view.tree_focus = Some(id);
    if std::mem::take(&mut view.tree_take_focus) {
        area.request_focus();
    }
    if area.has_focus() {
        ui.memory_mut(|m| {
            m.set_focus_lock_filter(
                id,
                egui::EventFilter {
                    horizontal_arrows: true,
                    vertical_arrows: true,
                    tab: false,
                    escape: false,
                },
            );
        });
        for k in keys(ui) {
            match view.tree.key(&rows, &shown, k) {
                Some(Act::Menu(_)) => {
                    view.tree_menu = view.tree.cursor.clone();
                    view.tree_menu_opening = true;
                }
                Some(a) => acts.push(a),
                None => {}
            }
        }
    }
    for (row, open) in toggled {
        view.tree.set_open(&row, open);
        view.tree_note = None;
    }
    ws.load_wanted();
    for a in acts {
        match a {
            // An empty key unchooses (Ctrl/Cmd+click on the chosen row).
            Act::Choose { key, gone } if key.0.is_empty() => choose(ws, view, None, gone, true),
            Act::Choose { key, gone } => go_to(ws, view, key, gone),
            Act::Hide(r) => ws.set_visibility(vec![r], Vec::new(), Vec::new(), false),
            Act::Show(r) => ws.set_visibility(Vec::new(), vec![r], Vec::new(), false),
            Act::Menu(_) => {}
            Act::Drawing(part, drawing) => ws.open_drawing(&part, &drawing),
        }
    }
    if let Some((id, r)) = run {
        view.ran = Some((id, (!r.is_empty()).then_some(r)));
    }
}

/// A row piece's text and background: a find match is the selection's
/// fill with the selection's own text colour, which every look makes
/// readable on it (#868); anything else keeps `colour` on nothing.
pub(crate) fn mark_colours(
    in_mark: bool,
    colour: Color32,
    visuals: &egui::Visuals,
) -> (Color32, Color32) {
    if in_mark {
        (visuals.selection.stroke.color, visuals.selection.bg_fill)
    } else {
        (colour, Color32::TRANSPARENT)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::style::{Contrast, Look};

    #[test]
    fn a_row_s_icon_is_in_colour_unless_its_state_says_otherwise() {
        let flat = |x: u32| Ink::Flat(style::rgb(x));
        for dark in [false, true] {
            let p = Look::Drafting.palette(dark);
            for (chosen, lit) in [(false, false), (true, false), (false, true)] {
                for t in [Tint::Plain, Tint::Accent] {
                    assert!(matches!(ink(&p, t, chosen, lit), Ink::Colour(_)));
                }
                assert_eq!(ink(&p, Tint::Danger, chosen, lit), flat(p.danger));
            }
            assert_eq!(ink(&p, Tint::Weak, false, false), flat(p.text_weak));
            assert_eq!(ink(&p, Tint::Weak, true, false), flat(p.select_fg));
            assert_eq!(ink(&p, Tint::Weak, false, true), flat(p.text));
            // In high contrast, the text's own colour, chosen or not.
            let p = Look::Drafting.colours(dark, Contrast::High);
            for t in [Tint::Plain, Tint::Accent, Tint::Weak, Tint::Danger] {
                assert_eq!(ink(&p, t, true, false), flat(p.select_fg));
            }
            for t in [Tint::Plain, Tint::Accent] {
                let (Ink::Colour(c) | Ink::Flat(c)) = ink(&p, t, false, false);
                assert_eq!(c, style::rgb(p.text));
            }
        }
    }
}
