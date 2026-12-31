//! ryuplm's tiles (design 938, The window) and what each draws.

use crate::core::launch;
use crate::core::lists::BomLine;
use crate::core::marks::{Mark, Marking, mark, mark_item};
use crate::core::rows::Row;
use crate::core::tiles::TILES;
use crate::core::window::{STATES, Window};
use eframe::egui::{self, Color32};
use egui_tiles::TileId;
use ryu_app::layout::{Dir, Home, Node, Spec, tabs};
use ryu_app::panel;
use ryu_app::shell::Pane;
use ryu_doc::error::{Code, Error};
use std::time::Instant;

/// The tabs below Items, in their order.
pub const BOTTOM: [&str; 9] = [
    "bom",
    "where_used",
    "findings",
    "changes",
    "ecos",
    "releases",
    "imports",
    "documents",
    "activity",
];

fn home(id: &str) -> Home {
    match id {
        "navigator" => Home::Left,
        "items" => Home::Centre,
        "item" | "eco" => Home::Right,
        _ => Home::Bottom,
    }
}

fn default() -> Node {
    Node::Split(
        Dir::Horizontal,
        vec![
            (tabs(&["navigator"]), 240.0),
            (
                Node::Split(
                    Dir::Vertical,
                    vec![(tabs(&["items"]), 560.0), (tabs(&BOTTOM), 240.0)],
                ),
                900.0,
            ),
            (tabs(&["item", "eco"]), 340.0),
        ],
    )
}

pub const SPEC: Spec = Spec {
    tiles: &TILES,
    centre: "items",
    home,
    default,
    id: "ryuplm tiles",
};

/// What the tiles keep between frames besides the window.
#[derive(Default)]
pub struct Local {
    pub search: String,
    /// Find (Mod+F) asked for the search box.
    pub focus_search: bool,
    pub doc_search: String,
    /// A row's menu asked for this tab.
    pub open_tab: Option<&'static str>,
}

pub struct Behavior<'a> {
    pub w: &'a mut Window,
    pub local: &'a mut Local,
    pub now: Instant,
    /// Text to copy, when a Copy was chosen.
    pub copy: &'a mut Option<String>,
    pub look: (ryu_app::style::Look, ryu_app::style::Contrast),
}

impl egui_tiles::Behavior<Pane> for Behavior<'_> {
    fn pane_ui(&mut self, ui: &mut egui::Ui, _: TileId, pane: &mut Pane) -> egui_tiles::UiResponse {
        self.w.shows(pane);
        // The tiles in sections: their strips run from edge to edge.
        let margin = match *pane {
            "navigator" | "item" | "eco" => 0.0,
            _ => 4.0,
        };
        egui::Frame::NONE.inner_margin(margin).show(ui, |ui| {
            if self.w.lost {
                ui.disable();
            }
            match *pane {
                "navigator" => navigator(ui, self.w),
                "items" => items(ui, self.w, self.local, self.now, self.copy),
                "item" => item(ui, self.w, self.copy),
                "bom" => bom(ui, self.w, self.local, self.now, self.copy),
                "where_used" => where_used(ui, self.w),
                "findings" => findings(ui, self.w),
                "changes" => changes(ui, self.w),
                "ecos" => ecos_tab(ui, self.w, self.now, self.copy),
                "eco" => eco(ui, self.w, self.copy),
                "releases" => releases(ui, self.w, self.copy),
                "imports" => imports(ui, self.w, self.copy),
                "documents" => documents(ui, self.w, self.local, self.copy),
                "activity" => activity(ui, self.w),
                _ => {}
            }
        });
        egui_tiles::UiResponse::None
    }

    fn tab_bar_color(&self, visuals: &egui::Visuals) -> egui::Color32 {
        ryu_app::tabs::bar(visuals)
    }

    fn tab_bar_height(&self, _: &egui::Style) -> f32 {
        ryu_app::tabs::HEIGHT
    }

    fn tab_ui(
        &mut self,
        tiles: &mut egui_tiles::Tiles<Pane>,
        ui: &mut egui::Ui,
        id: egui::Id,
        tile: TileId,
        state: &egui_tiles::TabState,
    ) -> egui::Response {
        let p = self.look.0.colours(ui.visuals().dark_mode, self.look.1);
        let (r, _) = ryu_app::tabs::tab(self, &p, tiles, ui, id, tile, state, Default::default());
        self.on_tab_button(tiles, tile, r)
    }

    fn tab_title_for_pane(&mut self, pane: &Pane) -> egui::WidgetText {
        SPEC.title(pane).unwrap_or(pane).into()
    }

    /// Every tile has its tab, as ryucad-app's and ryueda-app's: its name
    /// for screen readers and the window tests.
    fn simplification_options(&self) -> egui_tiles::SimplificationOptions {
        egui_tiles::SimplificationOptions {
            all_panes_must_have_tabs: true,
            ..Default::default()
        }
    }
}

const ROW: f32 = 20.0;

/// An error code as the CLI writes it (`item_not_found`).
pub fn code_word(c: Code) -> String {
    serde_json::to_value(c)
        .ok()
        .and_then(|v| v.as_str().map(str::to_owned))
        .unwrap_or_else(|| format!("{c:?}"))
}

/// A tile's newest answer failed: why, over what it keeps.
fn failed(ui: &mut egui::Ui, e: Option<&Error>) {
    if let Some(e) = e {
        ui.colored_label(
            ui.visuals().error_fg_color,
            format!("{} ({})", e.message, code_word(e.code)),
        );
    }
}

/// A section: its strip, with `right` at its right, and `add` under it.
fn section<R>(
    ui: &mut egui::Ui,
    title: &str,
    right: &str,
    add: impl FnOnce(&mut egui::Ui) -> R,
) -> R {
    panel::strip(ui, None, title, right);
    panel::section(ui, add)
}

/// A tile's one line where it has nothing to show.
fn nothing(ui: &mut egui::Ui, words: &str) {
    panel::section(ui, |ui| ui.weak(words));
}

/// A tile in sections, scrolled down.
fn sections(ui: &mut egui::Ui, id: &str, add: impl FnOnce(&mut egui::Ui)) {
    egui::ScrollArea::vertical()
        .id_salt(id)
        .auto_shrink(false)
        .show(ui, |ui| panel::stack(ui, add));
}

/// What `key`'s answer couldn't read, when it couldn't read everything
/// (#2550): `says`, then each file or representation and why.
fn incomplete(ui: &mut egui::Ui, w: &Window, key: &str, says: &str) {
    let Some(why) = w.short.get(key) else {
        return;
    };
    ui.colored_label(ui.visuals().error_fg_color, says);
    for m in why.iter().take(8) {
        ui.label(m);
    }
    if why.len() > 8 {
        ui.weak(format!("…and {} more", why.len() - 8));
    }
}

/// What fills an empty tile: the command that would, with Copy.
fn command(ui: &mut egui::Ui, copy: &mut Option<String>, says: &str, cmd: String) {
    ui.weak(says);
    ui.horizontal(|ui| {
        ui.monospace(&cmd);
        if ui
            .small_button("Copy")
            .on_hover_text("Copy the command")
            .clicked()
        {
            *copy = Some(cmd.clone());
        }
    });
}

fn marking(w: &Window, now: Instant, background: Color32) -> Marking<'_> {
    Marking {
        me: w.me(),
        mine: &w.selection,
        hover: w.hover.as_deref(),
        people: &w.people,
        flash: &w.flash,
        now,
        background,
    }
}

/// A row's mark under it: a stripe at its left edge in the mark's colour
/// (the cue colour-blind eyes and the contrast rule read) and a tint.
fn paint_mark(ui: &egui::Ui, rect: egui::Rect, m: Option<&Mark>) {
    if let Some(m) = m {
        ui.painter()
            .rect_filled(rect, 0.0, m.colour.gamma_multiply(0.18));
        ui.painter().rect_filled(
            egui::Rect::from_min_size(rect.min, egui::vec2(4.0, rect.height())),
            0.0,
            m.colour,
        );
    }
}

/// One clickable row of painted columns, named for accesskit (`label`):
/// its response.
fn row(
    ui: &mut egui::Ui,
    cols: &[(f32, String)],
    label: &str,
    selected: bool,
    m: Option<&Mark>,
) -> egui::Response {
    let width = ui.available_width();
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(width, ROW), egui::Sense::click());
    paint_mark(ui, rect, m);
    if resp.hovered() {
        ui.painter().rect_stroke(
            rect,
            0.0,
            ui.visuals().widgets.hovered.bg_stroke,
            egui::StrokeKind::Inside,
        );
    }
    let font = egui::TextStyle::Body.resolve(ui.style());
    let colour = ui.visuals().text_color();
    let mut x = rect.left() + 8.0;
    for (w, text) in cols {
        let clip = egui::Rect::from_min_size(egui::pos2(x, rect.top()), egui::vec2(*w - 6.0, ROW));
        ui.painter().with_clip_rect(clip).text(
            egui::pos2(x, rect.center().y),
            egui::Align2::LEFT_CENTER,
            text,
            font.clone(),
            colour,
        );
        x += w;
    }
    let label = label.to_owned();
    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, selected, &label));
    resp
}

fn navigator(ui: &mut egui::Ui, w: &mut Window) {
    let f = w.rows.filter.clone();
    let count = |w: &Window, k: &str| {
        w.counts
            .get(k)
            .map_or_else(|| "…".to_owned(), |n| n.to_string())
    };
    let classes: Vec<String> = w
        .info
        .value
        .as_ref()
        .map(|v| ryu_app::people::strings(&v["classes"]))
        .unwrap_or_default();
    let mut chosen = None;
    let mut eco_chosen: Option<Option<String>> = None;
    sections(ui, "navigator", |ui| {
        let all = f.class.is_none()
            && f.state.is_none()
            && f.faults.is_none()
            && f.source.is_none()
            && f.compliance.is_none();
        let words = format!("All items ({})", count(w, "count:all"));
        if panel::section(ui, |ui| ui.selectable_label(all, words).clicked()) {
            chosen = Some(crate::core::rows::Filter {
                text: f.text.clone(),
                sort: f.sort.clone(),
                ..Default::default()
            });
        }
        let mut pick = |ui: &mut egui::Ui,
                        on: bool,
                        text: String,
                        set: &dyn Fn(&mut crate::core::rows::Filter)| {
            if ui.selectable_label(on, text).clicked() {
                let mut g = f.clone();
                set(&mut g);
                chosen = Some(g);
            }
        };
        section(ui, "Classes", "", |ui| {
            for c in &classes {
                let on = f.class.as_deref() == Some(c.as_str());
                let t = format!("{c} ({})", count(w, &format!("count:class:{c}")));
                pick(ui, on, t, &|g| g.class = (!on).then(|| c.clone()));
            }
        });
        section(ui, "States", "", |ui| {
            for s in STATES {
                let on = f.state.as_deref() == Some(s);
                let t = format!(
                    "{} ({})",
                    s.replace('_', " "),
                    count(w, &format!("count:state:{s}"))
                );
                pick(ui, on, t, &|g| g.state = (!on).then(|| s.to_owned()));
            }
        });
        section(ui, "Findings", "", |ui| {
            for (k, title) in [("errors", "With errors"), ("warnings", "With warnings")] {
                let on = f.faults.as_deref() == Some(k);
                let t = format!("{title} ({})", count(w, &format!("count:faults:{k}")));
                pick(ui, on, t, &|g| g.faults = (!on).then(|| k.to_owned()));
            }
        });
        section(ui, "Imports", "", |ui| {
            for i in w.imports.value.clone().unwrap_or_default() {
                let on = f.source.as_deref() == Some(i.name.as_str());
                let t = format!("{} ({} items)", i.name, i.items);
                pick(ui, on, t, &|g| g.source = (!on).then(|| i.name.clone()));
            }
        });
        let groups = w
            .ecos
            .value
            .as_deref()
            .map(crate::core::ecos::group_counts)
            .unwrap_or_default();
        // Drawn only when the catalogue has an ECO.
        if groups.iter().any(|g| g.2 > 0) {
            section(ui, "ECOs", "", |ui| {
                for (k, title, n) in groups {
                    let on = w.eco_group.as_deref() == Some(k);
                    if ui
                        .selectable_label(on, format!("{title} ECOs ({n})"))
                        .clicked()
                    {
                        eco_chosen = Some((!on).then(|| k.to_owned()));
                    }
                }
            });
        }
        let regs = crate::core::window::regulations(&w.counts);
        if regs.is_empty() {
            return;
        }
        section(ui, "Compliance", "", |ui| {
            for reg in regs {
                ui.label(&reg);
                for (status, n) in crate::core::window::statuses(&w.counts, &reg) {
                    let key = format!("{reg}:{status}");
                    let on = f.compliance.as_deref() == Some(key.as_str());
                    let t = format!("{} ({n})", status.replace('_', " "));
                    ui.horizontal(|ui| {
                        let (rect, _) =
                            ui.allocate_exact_size(egui::vec2(10.0, 10.0), egui::Sense::hover());
                        paint_status(ui, rect, &status);
                        let r = ui.selectable_label(on, t);
                        // Named with its regulation: two regulations can
                        // share a status and a count.
                        let name = format!("{reg} {} ({n})", status.replace('_', " "));
                        r.widget_info(|| {
                            egui::WidgetInfo::selected(egui::Role::Button, true, on, &name)
                        });
                        if r.clicked() {
                            let mut g = f.clone();
                            g.compliance = (!on).then(|| key.clone());
                            chosen = Some(g);
                        }
                    });
                }
            }
        });
    });
    if let Some(g) = chosen {
        w.set_filter(g);
    }
    if let Some(g) = eco_chosen {
        w.eco_group = g;
        w.open_tab = Some("ecos".to_owned());
    }
}

/// A compliance status's colour (design 1028), held to 3:1 on `bg`;
/// `None` for `unknown`, which is drawn outlined.
pub fn status_colour(status: &str, bg: Color32) -> Option<Color32> {
    let c = match status {
        "compliant" => 0x2e7d32,
        "exempt" => 0x00838f,
        "contains" => 0xef6c00,
        "not_compliant" => 0xc62828,
        "not_applicable" => 0x757575,
        _ => return None,
    };
    Some(ryu_app::style::held(
        ryu_app::style::rgb(c),
        bg,
        ryu_app::style::ON_BACKGROUND,
    ))
}

/// A status's mark at `rect`: filled in its colour, or outlined in the
/// text colour for `unknown`.
fn paint_status(ui: &egui::Ui, rect: egui::Rect, status: &str) {
    let bg = ui.visuals().panel_fill;
    match status_colour(status, bg) {
        Some(c) => ui.painter().rect_filled(rect, 2.0, c),
        None => ui.painter().rect_stroke(
            rect,
            2.0,
            egui::Stroke::new(1.5, ui.visuals().text_color()),
            egui::StrokeKind::Inside,
        ),
    };
}

/// A row's accesskit name: number, name, statuses and unit cost, those
/// it has.
fn row_label(r: &Row) -> String {
    [
        r.number.clone(),
        r.name.clone().unwrap_or_default(),
        compliance_label(r),
        r.unit_cost.clone().unwrap_or_default(),
    ]
    .into_iter()
    .filter(|s| !s.is_empty())
    .collect::<Vec<_>>()
    .join(" ")
}

/// A row's statuses as words, for accesskit and hover.
fn compliance_label(r: &Row) -> String {
    r.compliance
        .iter()
        .map(|(k, s)| format!("{k} {}", s.replace('_', " ")))
        .collect::<Vec<_>>()
        .join(", ")
}

/// Whether the Items list draws its Cost column: the catalogue has a
/// currency, or some row read had a unit cost.
fn cost_shown(w: &Window) -> bool {
    w.rows.priced
        || w.info
            .value
            .as_ref()
            .is_some_and(|v| v["currency"].is_string())
}

/// The Items list's columns: title, the sort it takes, width.
const COLUMNS: [(&str, Option<&str>, f32); 9] = [
    ("Number", Some("number"), 130.0),
    ("Name", Some("name"), 170.0),
    ("Class", Some("class"), 100.0),
    ("Compliance", Some("compliance"), 90.0),
    ("Cost", Some("cost"), 120.0),
    ("State", None, 90.0),
    ("Unit", None, 50.0),
    ("Make or buy", None, 90.0),
    ("Findings", None, 70.0),
];

/// Where the Compliance column is: beside Class, with Cost after it.
const COMPLIANCE: usize = 3;
/// Where the Cost column is.
const COST: usize = 4;

/// A row's columns. `regs`: the catalogue declares regulations; `priced`:
/// something is priced. Without, the Compliance or Cost column has no
/// width, so a catalogue without them shows its list as it did.
fn row_cols(r: &Row, regs: bool, priced: bool) -> Vec<(f32, String)> {
    let findings = match (r.errors, r.warnings) {
        (0, 0) => String::new(),
        (e, 0) => format!("{e} err"),
        (0, w) => format!("{w} warn"),
        (e, w) => format!("{e} err {w} warn"),
    };
    vec![
        (COLUMNS[0].2, r.number.clone()),
        (COLUMNS[1].2, r.name.clone().unwrap_or_default()),
        (COLUMNS[2].2, r.class.clone().unwrap_or_default()),
        // The marks are painted, not written.
        (if regs { COLUMNS[3].2 } else { 0.0 }, String::new()),
        (
            if priced { COLUMNS[4].2 } else { 0.0 },
            r.unit_cost.clone().unwrap_or_default(),
        ),
        (COLUMNS[5].2, r.state.replace('_', " ")),
        (COLUMNS[6].2, r.unit.clone()),
        (COLUMNS[7].2, r.make_buy.clone().unwrap_or_default()),
        (COLUMNS[8].2, findings),
    ]
}

/// What a row's menu asked for.
enum Act {
    Pick(String, bool),
    Open(String),
    Tab(String, &'static str),
    Expand(String, bool),
}

fn row_menu(
    resp: &egui::Response,
    id: &str,
    number: &str,
    copy: &mut Option<String>,
    acts: &mut Vec<Act>,
) {
    resp.context_menu(|ui| {
        if ui.button("Copy reference").clicked() {
            *copy = Some(format!("item/{id}"));
            ui.close();
        }
        if ui.button("Copy number").clicked() {
            *copy = Some(number.to_owned());
            ui.close();
        }
        if ui.button("Show in BOM").clicked() {
            acts.push(Act::Tab(id.to_owned(), "bom"));
            ui.close();
        }
        if ui.button("Where used").clicked() {
            acts.push(Act::Tab(id.to_owned(), "where_used"));
            ui.close();
        }
    });
}

fn apply(w: &mut Window, local: Option<&mut Local>, acts: Vec<Act>) {
    let mut tab = None;
    for a in acts {
        match a {
            Act::Pick(r, add) => w.pick(Some(r), add),
            Act::Open(id) => w.open_item(Some(id)),
            Act::Tab(id, t) => {
                w.open_item(Some(id));
                tab = Some(t);
            }
            Act::Expand(id, open) => w.expand(&id, open),
        }
    }
    if let (Some(l), Some(t)) = (local, tab) {
        l.open_tab = Some(t);
    }
}

fn items(
    ui: &mut egui::Ui,
    w: &mut Window,
    local: &mut Local,
    now: Instant,
    copy: &mut Option<String>,
) {
    let bg = ui.visuals().panel_fill;
    let r = ui.add(
        egui::TextEdit::singleline(&mut local.search)
            .hint_text("Find: a number, a previous number, a name or a description")
            .desired_width(f32::INFINITY),
    );
    if std::mem::take(&mut local.focus_search) {
        r.request_focus();
    }
    if r.changed() {
        let mut f = w.rows.filter.clone();
        let t = local.search.trim();
        f.text = (!t.is_empty()).then(|| t.to_owned());
        w.set_filter(f);
    }
    failed(
        ui,
        w.rows
            .error
            .then(|| Error::new(Code::Daemon, "the list didn't read"))
            .as_ref(),
    );
    let sort = w.rows.filter.sort.clone();
    let regs = !crate::core::window::regulations(&w.counts).is_empty();
    let priced = cost_shown(w);
    let mut resort = None;
    ui.horizontal(|ui| {
        ui.add_space(8.0);
        for (k, (title, key, width)) in COLUMNS.into_iter().enumerate() {
            if (k == COMPLIANCE && !regs) || (k == COST && !priced) {
                continue;
            }
            match key {
                Some(k) => {
                    let on = sort.as_deref() == Some(k);
                    let t = if on {
                        format!("{title} ↓")
                    } else {
                        title.to_owned()
                    };
                    if ui
                        .add_sized(
                            [width - 6.0, ROW],
                            egui::Button::new(t).selected(on).frame(false),
                        )
                        .on_hover_text(format!("Sort by {}", title.to_lowercase()))
                        .clicked()
                    {
                        resort = Some((!on).then(|| k.to_owned()));
                    }
                }
                None => {
                    ui.add_sized(
                        [width - 6.0, ROW],
                        egui::Label::new(egui::RichText::new(title).strong()),
                    );
                }
            }
        }
    });
    if let Some(s) = resort {
        let mut f = w.rows.filter.clone();
        f.sort = s;
        w.set_filter(f);
    }
    let total = w.rows.total.unwrap_or(0);
    if w.rows.total == Some(0) && w.rows.filter == Default::default() {
        command(
            ui,
            copy,
            "No items yet. An agent or the CLI makes them:",
            "ryuplm item create <NUMBER> --name <NAME>".into(),
        );
        return;
    }
    let mut acts = Vec::new();
    let mut hover = None;
    egui::ScrollArea::vertical()
        .id_salt("items")
        .auto_shrink([false, false])
        .show_rows(ui, ROW, total, |ui, range| {
            w.rows.view(range.start, range.len());
            for i in range {
                let Some(r) = w.rows.get(i).cloned() else {
                    ui.add_sized([ui.available_width(), ROW], egui::Label::new("…"));
                    continue;
                };
                let m = mark_item(&r.id, &marking(w, now, bg));
                let label = row_label(&r);
                let selected = w.item.as_deref() == Some(r.id.as_str());
                let resp = row(
                    ui,
                    &row_cols(&r, regs, priced),
                    &label,
                    selected,
                    m.as_ref(),
                );
                // A cost or statuses the cells clip, whole.
                let more = [
                    compliance_label(&r),
                    r.unit_cost.clone().unwrap_or_default(),
                ]
                .into_iter()
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
                .join("\n");
                let resp = if more.is_empty() {
                    resp
                } else {
                    resp.on_hover_text(more)
                };
                if regs {
                    let x0 = resp.rect.left()
                        + 8.0
                        + COLUMNS[..COMPLIANCE].iter().map(|c| c.2).sum::<f32>()
                        + 4.0;
                    for (k, (_, s)) in r.compliance.iter().enumerate() {
                        let at = egui::Rect::from_min_size(
                            egui::pos2(x0 + 14.0 * k as f32, resp.rect.center().y - 5.0),
                            egui::vec2(10.0, 10.0),
                        );
                        paint_status(ui, at, s);
                    }
                }
                if resp.clicked() {
                    let add = ui.input(|i| i.modifiers.command);
                    acts.push(Act::Pick(r.reference(), add));
                    acts.push(Act::Open(r.id.clone()));
                }
                if resp.hovered() {
                    hover = Some(r.reference());
                }
                row_menu(&resp, &r.id, &r.number, copy, &mut acts);
            }
        });
    w.hover = hover;
    apply(w, Some(local), acts);
}

fn item(ui: &mut egui::Ui, w: &mut Window, copy: &mut Option<String>) {
    if w.card.error.is_some() {
        panel::section(ui, |ui| failed(ui, w.card.error.as_ref()));
    }
    let Some(c) = w.card.value.clone() else {
        let words = match w.item {
            None => "Choose an item in Items, or an agent shows you one.",
            Some(_) => "Reading…",
        };
        nothing(ui, words);
        return;
    };
    let title = format!("{} {}", c.number, c.name.clone().unwrap_or_default());
    let state = match &c.label {
        Some(l) => format!("{} ({l})", c.state.replace('_', " ")),
        None => c.state.replace('_', " "),
    };
    let mut open = None;
    sections(ui, "item", |ui| {
        panel::strip(ui, None, title.trim(), &state);
        panel::section(ui, |ui| {
            ui.horizontal(|ui| {
                if ui.small_button("Copy reference").clicked() {
                    *copy = Some(c.reference());
                }
                if ui.small_button("Copy number").clicked() {
                    *copy = Some(c.number.clone());
                }
            });
            egui::Grid::new("fields").num_columns(2).show(ui, |ui| {
                for (k, v) in [
                    ("Number", Some(c.number.clone())),
                    ("Name", c.name.clone()),
                    ("Description", c.description.clone()),
                    ("Class", c.class.clone()),
                    ("Unit", Some(c.unit.clone())),
                    ("Make or buy", c.make_buy.clone()),
                    ("ID", Some(c.id.clone())),
                ] {
                    ui.label(k);
                    ui.label(v.unwrap_or_default());
                    ui.end_row();
                }
            });
        });
        if !c.properties.is_empty() {
            section(ui, "Properties", &c.properties.len().to_string(), |ui| {
                egui::Grid::new("properties").num_columns(3).show(ui, |ui| {
                    for p in &c.properties {
                        ui.label(&p.name);
                        ui.label(&p.value);
                        ui.weak(p.kind.as_deref().unwrap_or("undeclared"));
                        ui.end_row();
                    }
                });
            });
        }
        section(ui, "AML", &c.aml.len().to_string(), |ui| {
            if c.aml.is_empty() {
                ui.weak("No manufacturers");
            }
            for a in &c.aml {
                let star = if a.preferred { "preferred · " } else { "" };
                ui.label(format!("{} {} ({star}{})", a.manufacturer, a.mpn, a.status));
            }
        });
        compliance_section(ui, w);
        cost_section(ui, w, &c);
        history_section(ui, w);
        section(ui, "Representations", &c.links.len().to_string(), |ui| {
            if c.links.is_empty() {
                ui.weak("Not linked to a ryucad part or a ryueda design");
            }
            for (k, l) in c.links.iter().enumerate() {
                ui.push_id(k, |ui| {
                    // #1320: Open first, the project's hash only on hover and
                    // the folder on a line of its own, so nothing pushes Open
                    // off a narrow tile.
                    ui.horizontal(|ui| {
                        let can = l.folder.is_some() && launch::installed(&l.product);
                        let b = ui.add_enabled(can, egui::Button::new("Open").small());
                        let b = if can {
                            b.on_hover_text(format!("{} open", l.product))
                        } else {
                            b.on_disabled_hover_text(format!(
                                "{} isn't installed, or the project wasn't found",
                                l.product
                            ))
                        };
                        if b.clicked() {
                            open = Some((l.product.clone(), l.folder.clone().unwrap_or_default()));
                        }
                        ui.label(format!("{} {}", l.product, l.part))
                            .on_hover_text(format!("in project {}", l.project));
                    });
                    match &l.folder {
                        Some(f) => ui.weak(f),
                        None => ui.colored_label(ui.visuals().warn_fg_color, "not found"),
                    };
                });
            }
        });
        if !c.previous.is_empty() {
            section(
                ui,
                "Previous numbers",
                &c.previous.len().to_string(),
                |ui| {
                    ui.label(c.previous.join(", "));
                },
            );
        }
        if !c.provenance.is_empty() {
            section(ui, "Provenance", &c.provenance.len().to_string(), |ui| {
                for (import, key) in &c.provenance {
                    ui.label(format!("{import}, key {key}"));
                }
            });
        }
        section(ui, "Documents", &c.documents.len().to_string(), |ui| {
            ui.label(match c.documents.len() {
                0 => "None".to_owned(),
                1 => "1 document (the Documents tab)".to_owned(),
                n => format!("{n} documents (the Documents tab)"),
            });
        });
        if !c.faults.is_empty() {
            section(ui, "Findings", &c.faults.len().to_string(), |ui| {
                for f in &c.faults {
                    ui.label(format!("{} {}: {}", f.severity, f.code, f.message));
                }
            });
        }
    });
    if let Some((product, folder)) = open
        && let Err(e) = launch::representation(&product, &folder)
    {
        w.toasts.error("Open", &e, 0, Instant::now());
    }
}

/// The open item's standing under each regulation (design 1028): the
/// effective status with its mark, own, supplied and rolled, what is
/// behind them, unknown children with Show, evidence with Open.
fn compliance_section(ui: &mut egui::Ui, w: &mut Window) {
    if let Some(e) = &w.compliance.error {
        let colour = ui.visuals().error_fg_color;
        panel::section(ui, |ui| ui.colored_label(colour, &e.message));
    }
    let Some(s) = w.compliance.value.clone() else {
        return;
    };
    if s.regs.is_empty() {
        return;
    }
    // Evidence this catalogue holds: its cards, read once, say how to open it.
    for d in s
        .regs
        .iter()
        .flat_map(|r| &r.evidence)
        .filter_map(|e| e.document.as_deref())
    {
        w.doc_card(d);
    }
    let mut show = None;
    let mut open_doc = None;
    let day = format!("as of {}", w.today.day);
    section(ui, "Compliance", &day, |ui| {
        for r in &s.regs {
            ui.push_id(&r.key, |ui| {
                ui.horizontal_wrapped(|ui| {
                    let (rect, _) =
                        ui.allocate_exact_size(egui::vec2(10.0, 10.0), egui::Sense::hover());
                    paint_status(ui, rect, &r.effective);
                    ui.label(format!(
                        "{} ({}): {}",
                        r.key,
                        r.title,
                        r.effective.replace('_', " ")
                    ));
                });
                if !r.in_scope {
                    ui.weak("Not in scope");
                    return;
                }
                let says = |x: &Option<String>| x.as_deref().unwrap_or("none").replace('_', " ");
                ui.label(format!(
                    "Own {} · supplied {} · rolled {}",
                    says(&r.own),
                    says(&r.supplied),
                    says(&r.rolled)
                ));
                for (e, path) in &r.exemptions {
                    ui.label(format!("Exemption {e}, from {path}"));
                }
                for (sub, path) in &r.substances {
                    ui.label(format!("Substance {sub}, from {path}"));
                }
                for (k, u) in r.unknown.iter().enumerate() {
                    ui.push_id(k, |ui| {
                        ui.horizontal_wrapped(|ui| {
                            let b =
                                ui.add_enabled(u.item.is_some(), egui::Button::new("Show").small());
                            b.widget_info(|| {
                                egui::WidgetInfo::labeled(
                                    egui::Role::Button,
                                    u.item.is_some(),
                                    format!("Show {}", u.path),
                                )
                            });
                            if b.clicked() {
                                show = u.item.clone();
                            }
                            ui.label(format!("Unknown: {} ({})", u.path, u.why));
                        });
                    });
                }
                for (k, e) in r.evidence.iter().enumerate() {
                    ui.push_id(("evidence", k), |ui| {
                        ui.horizontal_wrapped(|ui| {
                            let can = e
                                .document
                                .as_ref()
                                .and_then(|d| w.doc_cards.get(d))
                                .is_some_and(|g| g.value.is_some());
                            let b = ui.add_enabled(can, egui::Button::new("Open").small());
                            b.widget_info(|| {
                                egui::WidgetInfo::labeled(
                                    egui::Role::Button,
                                    can,
                                    format!("Open {}", e.text),
                                )
                            });
                            if b.clicked() {
                                open_doc = e.document.clone();
                            }
                            ui.label(format!("Evidence {}", e.text));
                        });
                    });
                }
            });
        }
    });
    if let Some(r) = show {
        w.go_to(&r);
    }
    if let Some(d) = open_doc {
        w.open_document(&d);
    }
}

/// The open item's ECOs (design 1027, The window): implemented newest
/// first with their day and the labels they made official, then the
/// open ones; each with Show. Drawn only when there are any.
fn history_section(ui: &mut egui::Ui, w: &mut Window) {
    let Some(rows) = w.history.value.clone() else {
        return;
    };
    if rows.is_empty() {
        return;
    }
    let mut show = None;
    section(ui, "History", &rows.len().to_string(), |ui| {
        for (k, r) in rows.iter().enumerate() {
            ui.push_id(("history", k), |ui| {
                ui.horizontal_wrapped(|ui| {
                    if named_show(ui, true, &format!("Show {}", r.number)) {
                        show = Some(r.reference());
                    }
                    ui.label(r.text());
                });
            });
        }
    });
    if let Some(r) = show {
        w.go_to(&r);
    }
}

/// The open item's cost (design 1028): as recorded, its unit cost, and
/// for an item with lines its BOM's rolled sum, recorded material only.
fn cost_section(ui: &mut egui::Ui, w: &Window, c: &crate::core::lists::Card) {
    let rolled = w
        .bom_sum
        .clone()
        .filter(|_| w.bom.value.as_ref().is_some_and(|l| !l.is_empty()));
    // Nothing priced, here or below: no section (a catalogue without costs
    // looks as it did).
    if c.cost.is_none() && !rolled.as_ref().is_some_and(|s| s.priced()) {
        return;
    }
    section(ui, "Cost", "", |ui| {
        match (&c.cost, &c.unit_cost) {
            (Some(line), Some(u)) => {
                ui.label(format!("Recorded {line}"));
                ui.label(format!("Unit cost {u}"));
            }
            (Some(line), None) => {
                ui.label(format!("Recorded {line}"));
                ui.colored_label(
                    ui.visuals().warn_fg_color,
                    "No currency: `ryuplm check` says why",
                );
            }
            (None, _) => {
                ui.weak("No recorded cost");
            }
        }
        if let Some(s) = rolled {
            let approx = if s.rounded { "≈" } else { "" };
            let sums: Vec<String> = s
                .currencies
                .iter()
                .map(|(cur, x)| format!("{approx}{x} {cur}"))
                .collect();
            let sums = if sums.is_empty() {
                "nothing priced".to_owned()
            } else {
                sums.join(", ")
            };
            ui.label(format!("Rolled, recorded material: {sums}"));
            if s.no_cost > 0 {
                ui.weak(format!("{} line(s) without a cost", s.no_cost));
            }
        }
    });
}

/// A BOM line's columns; `priced`: the Unit cost and Extended columns too.
fn line_cols(l: &BomLine, depth: usize, priced: bool) -> Vec<(f32, String)> {
    let mut cols = vec![
        (230.0, format!("{}{}", "   ".repeat(depth), l.title())),
        (60.0, l.quantity.clone()),
        (50.0, l.unit.clone().unwrap_or_default()),
        (50.0, l.find.clone().unwrap_or_default()),
        (120.0, l.refdes.clone().unwrap_or_default()),
        (70.0, l.from.clone()),
        (140.0, l.problem.clone().unwrap_or_default()),
    ];
    if priced {
        // After the unit, where the default BOM tab shows them.
        cols.insert(3, (110.0, l.extended.clone()));
        cols.insert(3, (140.0, l.unit_cost.clone()));
    }
    cols
}

/// One BOM line and, opened, its child's own lines. `above` holds the
/// items from the open one down to `parent`: a child already among them
/// closes a loop (writes refuse one, but a merged or hand-edited catalogue
/// can hold it, and `check` reports it), so it is drawn with no lines of
/// its own.
#[allow(clippy::too_many_arguments)]
fn line_row(
    ui: &mut egui::Ui,
    w: &Window,
    above: &mut Vec<String>,
    l: &BomLine,
    depth: usize,
    priced: bool,
    now: Instant,
    copy: &mut Option<String>,
    acts: &mut Vec<Act>,
) {
    let parent = above.last().cloned().unwrap_or_default();
    let parent = parent.as_str();
    let bg = ui.visuals().panel_fill;
    let reference = l.reference(parent);
    let m = reference
        .as_deref()
        .and_then(|r| mark(r, &marking(w, now, bg)))
        .or_else(|| {
            l.child
                .as_deref()
                .and_then(|c| mark(c, &marking(w, now, bg)))
        });
    let child = l
        .child
        .as_ref()
        .and_then(|c| c.strip_prefix("item/"))
        .map(str::to_owned);
    let looped = child.as_ref().is_some_and(|id| above.contains(id));
    ui.horizontal(|ui| {
        match &child {
            Some(_) if looped => {
                ui.add_space(22.0);
            }
            Some(id) => {
                let open = w.children.contains_key(id);
                let b = ui
                    .small_button(if open { "-" } else { "+" })
                    .on_hover_text("Its own lines");
                b.widget_info(|| {
                    egui::WidgetInfo::labeled(
                        egui::Role::Button,
                        true,
                        format!("Lines of {}", l.title()),
                    )
                });
                if b.clicked() {
                    acts.push(Act::Expand(id.clone(), !open));
                }
            }
            None => {
                ui.add_space(22.0);
            }
        }
        let selected = reference.as_ref().is_some_and(|r| w.selection.contains(r));
        let resp = row(
            ui,
            &line_cols(l, depth, priced),
            &l.title(),
            selected,
            m.as_ref(),
        );
        // Costs the cells clip (a rolled child's in each currency), whole.
        let resp = if priced && !l.unit_cost.is_empty() {
            let mut t = format!("Unit cost {}", l.unit_cost);
            if !l.extended.is_empty() {
                t.push_str(&format!("\nExtended {}", l.extended));
            }
            resp.on_hover_text(t)
        } else {
            resp
        };
        if resp.clicked()
            && let Some(r) = &reference
        {
            acts.push(Act::Pick(r.clone(), ui.input(|i| i.modifiers.command)));
        }
        if resp.double_clicked()
            && let Some(id) = &child
        {
            acts.push(Act::Open(id.clone()));
        }
        if let Some(id) = &child {
            row_menu(&resp, id, l.number.as_deref().unwrap_or(""), copy, acts);
        }
    });
    if looped {
        ui.weak(format!(
            "{}{} is above this line: a loop (`ryuplm check` reports it)",
            "   ".repeat(depth + 1),
            l.title()
        ));
        return;
    }
    if let Some(id) = &child
        && let Some(g) = w.children.get(id)
    {
        if let Some(e) = &g.error {
            ui.colored_label(ui.visuals().error_fg_color, &e.message);
        }
        incomplete(
            ui,
            w,
            &format!("child:{id}"),
            "This item's BOM is incomplete:",
        );
        above.push(id.clone());
        for (k, c) in g.value.iter().flatten().enumerate() {
            ui.push_id(k, |ui| {
                line_row(ui, w, above, c, depth + 1, priced, now, copy, acts)
            });
        }
        above.pop();
    }
}

fn bom(
    ui: &mut egui::Ui,
    w: &mut Window,
    local: &mut Local,
    now: Instant,
    copy: &mut Option<String>,
) {
    let Some(parent) = w.item.clone() else {
        ui.weak("Open an item to see its BOM.");
        return;
    };
    failed(ui, w.bom.error.as_ref());
    let lines = w.bom.value.clone().unwrap_or_default();
    incomplete(
        ui,
        w,
        "bom",
        "This BOM is incomplete: not everything placed could be read.",
    );
    if lines.is_empty() {
        if w.bom.value.is_some() && !w.short.contains_key("bom") {
            let number = w
                .card
                .value
                .as_ref()
                .map_or_else(|| parent.clone(), |c| c.number.clone());
            command(
                ui,
                copy,
                "No lines. An agent or the CLI adds them:",
                format!("ryuplm bom add {number} <CHILD> <QUANTITY>"),
            );
        }
        return;
    }
    // The cost columns only once something is priced: a catalogue without
    // costs shows its BOM as it did.
    let priced = lines.iter().any(|l| l.priced) || w.bom_sum.as_ref().is_some_and(|s| s.priced());
    let mut acts = Vec::new();
    egui::ScrollArea::vertical().id_salt("bom").show(ui, |ui| {
        for (k, l) in lines.iter().enumerate() {
            let mut above = vec![parent.clone()];
            ui.push_id(k, |ui| {
                line_row(ui, w, &mut above, l, 0, priced, now, copy, &mut acts)
            });
        }
        if priced && let Some(s) = &w.bom_sum {
            ui.separator();
            let approx = if s.rounded { "≈" } else { "" };
            for (cur, x) in &s.currencies {
                ui.horizontal(|ui| {
                    ui.add_space(22.0);
                    let r = ui.strong(format!("Sum {cur} {approx}{x}"));
                    r.widget_info(|| {
                        egui::WidgetInfo::labeled(egui::Role::Label, true, format!("Sum {cur}"))
                    });
                });
            }
            if s.no_cost > 0 {
                ui.weak(format!(
                    "{} line(s) without a cost (recorded material only)",
                    s.no_cost
                ));
            }
        }
    });
    apply(w, Some(local), acts);
}

/// A Show button, always drawn so a list's buttons line up; disabled
/// when the row names nothing here.
fn show_button(ui: &mut egui::Ui, w: &mut Window, reference: Option<&str>, about: &str) {
    let b = ui.add_enabled(reference.is_some(), egui::Button::new("Show").small());
    let b = match reference {
        Some(_) => b.on_hover_text(about),
        None => b.on_disabled_hover_text("nothing to show here"),
    };
    if b.clicked()
        && let Some(r) = reference
    {
        w.go_to(r);
    }
}

fn where_used(ui: &mut egui::Ui, w: &mut Window) {
    if w.item.is_none() {
        ui.weak("Open an item to see where it is used.");
        return;
    }
    failed(ui, w.used.error.as_ref());
    incomplete(
        ui,
        w,
        "used",
        "Some BOMs couldn't be read whole, so a parent may be missing:",
    );
    let rows = w.used.value.clone().unwrap_or_default();
    if rows.is_empty() && w.used.value.is_some() && !w.short.contains_key("used") {
        ui.weak("Nothing uses it, here or in the catalogues searched.");
    }
    let own = w
        .info
        .value
        .as_ref()
        .and_then(|v| v["project"].as_str().map(str::to_owned));
    egui::ScrollArea::vertical()
        .id_salt("where_used")
        .show(ui, |ui| {
            for (k, u) in rows.iter().enumerate() {
                ui.push_id(k, |ui| {
                    ui.horizontal(|ui| {
                        let here = own.as_deref() == Some(u.catalogue.as_str());
                        show_button(ui, w, here.then(|| u.reference()).as_deref(), &u.number);
                        ui.strong(&u.number);
                        ui.label(format!("via {} × {}", u.via, u.quantity));
                        ui.weak(
                            u.release
                                .as_deref()
                                .map_or_else(|| "working".to_owned(), |l| format!("released {l}")),
                        );
                        if !here {
                            ui.weak(u.folder.as_deref().unwrap_or(&u.catalogue));
                        }
                    });
                });
            }
        });
}

fn findings(ui: &mut egui::Ui, w: &mut Window) {
    let b = ui.add_enabled(
        !w.checking,
        egui::Button::new(if w.checking {
            "Checking…"
        } else {
            "Run check"
        }),
    );
    if b.clicked() {
        w.run_check();
    }
    failed(ui, w.findings.error.as_ref());
    let all = w.findings.value.clone().unwrap_or_default();
    if all.is_empty() && w.findings.value.is_some() {
        ui.weak("No findings.");
    }
    egui::ScrollArea::vertical()
        .id_salt("findings")
        .show(ui, |ui| {
            for (k, f) in all.iter().enumerate() {
                ui.push_id(k, |ui| {
                    ui.horizontal(|ui| {
                        show_button(ui, w, f.reference().as_deref(), &f.code);
                        ui.strong(format!("{} {}", f.severity, f.code));
                        if f.new {
                            ui.weak("new");
                        }
                        ui.label(&f.message);
                    });
                });
            }
        });
}

fn changes(ui: &mut egui::Ui, w: &mut Window) {
    if let Some(e) = &w.changes.error {
        if e.code == Code::NotAGitRepo {
            ui.weak("Changes are Git's: this catalogue isn't in a repository.");
            return;
        }
        failed(ui, Some(e));
    }
    incomplete(
        ui,
        w,
        "bom_diff",
        "Some BOMs couldn't be read whole, so changes may be missing:",
    );
    let all = w.changes.value.clone().unwrap_or_default();
    if all.is_empty() && w.changes.value.is_some() && !w.short.contains_key("bom_diff") {
        ui.weak("No changes since HEAD.");
    }
    egui::ScrollArea::vertical()
        .id_salt("changes")
        .show(ui, |ui| {
            for (k, c) in all.iter().enumerate() {
                ui.push_id(k, |ui| {
                    ui.horizontal(|ui| {
                        let r = (c.verb != "removed").then(|| c.reference());
                        show_button(ui, w, r.as_deref(), &c.number);
                        ui.strong(format!("{} {}", c.verb, c.number));
                        if let Some(b) = &c.bom {
                            ui.weak(b);
                        }
                    });
                    for l in c.lines.iter().take(8) {
                        ui.monospace(l);
                    }
                    if c.lines.len() > 8 {
                        ui.weak(format!("…and {} more", c.lines.len() - 8));
                    }
                });
            }
        });
}

/// The ECOs tab's columns: title, the sort it takes, width.
const ECO_COLUMNS: [(&str, Option<crate::core::ecos::Sort>, f32); 7] = [
    ("Number", Some(crate::core::ecos::Sort::Number), 110.0),
    ("Title", None, 260.0),
    ("Priority", Some(crate::core::ecos::Sort::Priority), 80.0),
    ("Type", None, 110.0),
    ("State", Some(crate::core::ecos::Sort::State), 100.0),
    ("Affected", None, 70.0),
    ("Approval", None, 120.0),
];
const ECO_TYPE: usize = 3;
const ECO_APPROVAL: usize = 6;

/// An ECO row's columns. `typed`: some ECO has a type; `ruled`: some
/// ECO has an approval. Without, that column has no width.
fn eco_cols(r: &crate::core::ecos::EcoRow, typed: bool, ruled: bool) -> Vec<(f32, String)> {
    let c = |k: usize| ECO_COLUMNS[k].2;
    vec![
        (c(0), r.number.clone()),
        (c(1), r.title.clone()),
        (c(2), r.priority.clone()),
        (
            if typed { c(ECO_TYPE) } else { 0.0 },
            r.change_type.clone().unwrap_or_default().replace('_', " "),
        ),
        (c(4), r.state.clone()),
        (c(5), r.affected.to_string()),
        (
            if ruled { c(ECO_APPROVAL) } else { 0.0 },
            r.approval.clone().unwrap_or_default(),
        ),
    ]
}

/// An ECO row's accesskit name: number, title, priority, state and
/// approval, those it has.
fn eco_label(r: &crate::core::ecos::EcoRow) -> String {
    [
        r.number.clone(),
        r.title.clone(),
        r.priority.clone(),
        r.state.clone(),
        r.approval.clone().unwrap_or_default(),
    ]
    .into_iter()
    .filter(|s| !s.is_empty())
    .collect::<Vec<_>>()
    .join(" ")
}

/// Every ECO (design 1027, The window), sortable by number, priority and
/// state, filtered by the Navigator's group; choosing one opens it in the
/// ECO tile.
fn ecos_tab(ui: &mut egui::Ui, w: &mut Window, now: Instant, copy: &mut Option<String>) {
    use crate::core::ecos::{Sort, shown_rows};
    failed(ui, w.ecos.error.as_ref());
    let all = w.ecos.value.clone().unwrap_or_default();
    if all.is_empty() {
        if w.ecos.value.is_some() {
            command(
                ui,
                copy,
                "No ECOs yet. An agent or the CLI writes one:",
                "ryuplm eco create --title <TITLE> --next".into(),
            );
            if w.coverage.value.as_ref().is_some_and(|c| c.uncovered > 0) {
                command(
                    ui,
                    copy,
                    "Then lists every part this change leaves uncovered:",
                    "ryuplm eco affect <ECO> --uncovered --stock use_as_is --wip use_as_is --field use_as_is --effectivity immediate".into(),
                );
            }
        }
        return;
    }
    if let Some(g) = w.eco_group.clone() {
        ui.horizontal(|ui| {
            ui.weak(format!("{g} ECOs only"));
            if ui.small_button("All ECOs").clicked() {
                w.eco_group = None;
            }
        });
    }
    let typed = all.iter().any(|r| r.change_type.is_some());
    let ruled = all.iter().any(|r| r.approval.is_some());
    let mut resort = None;
    ui.horizontal(|ui| {
        ui.add_space(8.0);
        for (k, (title, sort, width)) in ECO_COLUMNS.into_iter().enumerate() {
            if (k == ECO_TYPE && !typed) || (k == ECO_APPROVAL && !ruled) {
                continue;
            }
            match sort {
                Some(s) => {
                    let on = w.eco_sort == s;
                    let t = if on {
                        format!("{title} ↓")
                    } else {
                        title.to_owned()
                    };
                    if ui
                        .add_sized(
                            [width - 6.0, ROW],
                            egui::Button::new(t).selected(on).frame(false),
                        )
                        .on_hover_text(format!("Sort by {}", title.to_lowercase()))
                        .clicked()
                    {
                        resort = Some(if on { Sort::Number } else { s });
                    }
                }
                None => {
                    ui.add_sized(
                        [width - 6.0, ROW],
                        egui::Label::new(egui::RichText::new(title).strong()),
                    );
                }
            }
        }
    });
    if let Some(s) = resort {
        w.eco_sort = s;
    }
    let rows = shown_rows(&all, w.eco_group.as_deref(), w.eco_sort);
    let bg = ui.visuals().panel_fill;
    let mut picked = None;
    let mut hover = None;
    egui::ScrollArea::vertical()
        .id_salt("ecos")
        .auto_shrink([false, false])
        .show_rows(ui, ROW, rows.len(), |ui, range| {
            for r in &rows[range] {
                let m = crate::core::marks::mark_eco(&r.id, &marking(w, now, bg));
                let selected = w.eco.as_deref() == Some(r.id.as_str());
                let resp = row(
                    ui,
                    &eco_cols(r, typed, ruled),
                    &eco_label(r),
                    selected,
                    m.as_ref(),
                );
                // The title and approval the cells clip, whole.
                let more = [r.title.clone(), r.approval.clone().unwrap_or_default()]
                    .into_iter()
                    .filter(|s| !s.is_empty())
                    .collect::<Vec<_>>()
                    .join("\n");
                let resp = resp.on_hover_text(more);
                if resp.clicked() {
                    picked = Some((r.clone(), ui.input(|i| i.modifiers.command)));
                }
                if resp.hovered() {
                    hover = Some(r.reference());
                }
            }
        });
    if hover.is_some() {
        w.hover = hover;
    }
    if let Some((r, add)) = picked {
        w.pick(Some(r.reference()), add);
        w.open_eco(Some(r.id));
    }
}

/// A small Show, named for accesskit (`name`), disabled when there is
/// nothing to show: whether it was clicked.
fn named_show(ui: &mut egui::Ui, enabled: bool, name: &str) -> bool {
    let b = ui.add_enabled(enabled, egui::Button::new("Show").small());
    let name = name.to_owned();
    b.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled, &name));
    b.clicked()
}

/// The open ECO (design 1027, The window): its fields, the parts it
/// affects with Show, what it covers, where they are used with Show, its
/// supporting documents with Open, what it closes, its approval and
/// where it arrived. A section is drawn only when it has something.
fn eco(ui: &mut egui::Ui, w: &mut Window, copy: &mut Option<String>) {
    if w.eco_card.error.is_some() {
        panel::section(ui, |ui| failed(ui, w.eco_card.error.as_ref()));
    }
    let Some(c) = w.eco_card.value.clone() else {
        let words = match w.eco {
            None => "Choose an ECO in ECOs, or an agent shows you one.",
            Some(_) => "Reading…",
        };
        nothing(ui, words);
        return;
    };
    // Supporting documents' cards, read once, say how to open them.
    for d in &c.documents {
        w.doc_card(d);
    }
    let own = w
        .info
        .value
        .as_ref()
        .and_then(|v| v["project"].as_str().map(str::to_owned));
    let mut show = None;
    let mut open_doc = None;
    sections(ui, "eco", |ui| {
        panel::strip(ui, None, &format!("{} {}", c.number, c.title), &c.state);
        panel::section(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.label(format!("{} priority", c.priority));
                if let Some(t) = &c.change_type {
                    ui.label(t.replace('_', " "));
                }
                let cmd = format!("ryuplm eco show {}", c.number);
                if ui
                    .small_button("Copy command")
                    .on_hover_text(cmd.clone())
                    .clicked()
                {
                    *copy = Some(cmd);
                }
                if ui.small_button("Copy reference").clicked() {
                    *copy = Some(c.reference());
                }
            });
            if let Some(d) = &c.description {
                ui.label(d);
            }
            if let Some(r) = &c.reason {
                ui.label(format!("Reason: {r}"));
            }
            if let Some(r) = &c.resolution {
                ui.label(format!("Resolved: {r}"));
            }
        });
        section(ui, "Affected", &c.affected.len().to_string(), |ui| {
            if c.affected.is_empty() {
                ui.weak("Nothing yet");
            }
            for (k, e) in c.affected.iter().enumerate() {
                ui.push_id(("affected", k), |ui| {
                    ui.horizontal_wrapped(|ui| {
                        let r = e.reference();
                        if named_show(ui, r.is_some(), &format!("Show {}", e.title())) {
                            show = r;
                        }
                        ui.label(e.title());
                        if e.document {
                            ui.weak("document");
                        }
                    });
                    for l in e.lines() {
                        ui.weak(l);
                    }
                });
            }
        });
        if let Some(cov) = w.coverage.value.as_ref() {
            let covers: Vec<_> = cov.covered_by(&c.id).collect();
            let faults: Vec<_> = cov.faults_of(&c.id).collect();
            if !covers.is_empty() || !faults.is_empty() {
                section(ui, "Coverage", "", |ui| {
                    for x in covers {
                        ui.label(format!("Covers {} ({})", x.number, x.changes.join(", ")));
                    }
                    for f in faults {
                        ui.colored_label(
                            ui.visuals().warn_fg_color,
                            format!("{} {}: {}", f.severity, f.code, f.message),
                        );
                    }
                });
            }
        }
        if w.short.contains_key("impact") {
            let says = "Some BOMs couldn't be read whole, so a parent may be missing:";
            panel::section(ui, |ui| incomplete(ui, w, "impact", says));
        }
        if let Some(imp) = w.impact.value.as_ref()
            && imp.iter().any(|i| !i.parents.is_empty())
        {
            let parents: usize = imp.iter().map(|i| i.parents.len()).sum();
            section(ui, "Where used", &parents.to_string(), |ui| {
                for (k, i) in imp.iter().enumerate() {
                    for (j, u) in i.parents.iter().enumerate() {
                        ui.push_id(("used", k, j), |ui| {
                            ui.horizontal_wrapped(|ui| {
                                let here = own.as_deref() == Some(u.catalogue.as_str());
                                if named_show(ui, here, &format!("Show {}", u.number)) {
                                    show = Some(u.reference());
                                }
                                ui.label(format!(
                                    "{} uses {} ({})",
                                    u.number,
                                    i.number,
                                    u.release.as_deref().map_or_else(
                                        || "working".to_owned(),
                                        |l| format!("released {l}")
                                    )
                                ));
                                if !here {
                                    ui.weak(u.folder.as_deref().unwrap_or(&u.catalogue));
                                }
                            });
                        });
                    }
                }
            });
        }
        if !c.documents.is_empty() {
            section(
                ui,
                "Supporting documents",
                &c.documents.len().to_string(),
                |ui| {
                    for (k, d) in c.documents.iter().enumerate() {
                        ui.push_id(("doc", k), |ui| {
                            ui.horizontal_wrapped(|ui| {
                                let card = w.doc_cards.get(d).and_then(|g| g.value.clone());
                                let can = card.is_some() && !w.opening();
                                let number = card.as_ref().map_or(d.clone(), |c| c.number.clone());
                                let b = ui.add_enabled(can, egui::Button::new("Open").small());
                                let name = format!("Open {number} (supporting)");
                                b.widget_info(|| {
                                    egui::WidgetInfo::labeled(egui::Role::Button, can, &name)
                                });
                                if b.clicked() {
                                    open_doc = Some(d.clone());
                                }
                                match &card {
                                    Some(c) => ui.label(format!("{} {}", c.number, c.title)),
                                    None => ui.weak(d),
                                };
                            });
                        });
                    }
                },
            );
        }
        if !c.closes.is_empty() {
            section(ui, "Closes", &c.closes.len().to_string(), |ui| {
                ui.label(c.closes.join(", "));
            });
        }
        if let Some(a) = &c.approval {
            section(ui, "Approval", "", |ui| {
                ui.label(&a.status);
                for r in &a.rules {
                    ui.weak(r);
                }
                if a.self_allowed {
                    ui.weak("The author may approve it (self-approval allowed)");
                }
                for p in &a.approvers {
                    ui.label(p);
                }
            });
        }
        if let Some(i) = &c.implemented {
            section(ui, "Implemented", "", |ui| {
                ui.label(i.text());
                for m in &i.releases {
                    let who = c
                        .affected
                        .iter()
                        .find(|e| e.part == m.part)
                        .map_or(m.part.clone(), |e| e.title());
                    let kind = if m.obsolete { "obsolete" } else { "released" };
                    ui.weak(format!("{who} {kind} {}", m.label));
                }
            });
        }
        if !c.faults.is_empty() {
            section(ui, "Findings", &c.faults.len().to_string(), |ui| {
                for f in &c.faults {
                    ui.label(format!("{} {}: {}", f.severity, f.code, f.message));
                }
            });
        }
    });
    if let Some(r) = show {
        w.go_to(&r);
    }
    if let Some(d) = open_doc {
        w.open_document(&d);
    }
}

fn releases(ui: &mut egui::Ui, w: &mut Window, copy: &mut Option<String>) {
    let mut all = w.releases_all;
    if ui.checkbox(&mut all, "Every item").changed() {
        w.set_releases_all(all);
    }
    failed(ui, w.releases.error.as_ref());
    let rows = w.releases.value.clone().unwrap_or_default();
    if rows.is_empty() && w.releases.value.is_some() {
        let number = w.card.value.as_ref().map(|c| c.number.clone());
        match number.filter(|_| !all) {
            Some(n) => command(
                ui,
                copy,
                "Never released. An agent or the CLI proposes it:",
                format!("ryuplm release propose {n}"),
            ),
            None => {
                ui.weak("No releases.");
            }
        }
    }
    egui::ScrollArea::vertical()
        .id_salt("releases")
        .show(ui, |ui| {
            for (k, r) in rows.iter().enumerate() {
                ui.push_id(k, |ui| {
                    ui.horizontal(|ui| {
                        let target = (r.kind == "item").then(|| format!("item/{}", r.part));
                        show_button(ui, w, target.as_deref(), &r.label);
                        ui.weak(&r.part);
                        ui.label(r.text());
                    });
                });
            }
        });
}

fn imports(ui: &mut egui::Ui, w: &mut Window, copy: &mut Option<String>) {
    failed(ui, w.imports.error.as_ref());
    let rows = w.imports.value.clone().unwrap_or_default();
    if rows.is_empty() && w.imports.value.is_some() {
        command(
            ui,
            copy,
            "No mappings. An agent or the CLI proposes one from a file:",
            "ryuplm import guess <FILE> --save <NAME>".into(),
        );
    }
    let mut listed = None;
    for (k, i) in rows.iter().enumerate() {
        ui.push_id(k, |ui| {
            ui.horizontal(|ui| {
                show_button(ui, w, Some(&i.reference()), &i.name);
                ui.strong(&i.name);
                ui.label(i.text());
                if ui.small_button("List its items").clicked() {
                    listed = Some(i.name.clone());
                }
            });
        });
    }
    if let Some(n) = listed {
        let mut f = w.rows.filter.clone();
        f.source = Some(n);
        w.set_filter(f);
    }
}

fn activity(ui: &mut egui::Ui, w: &mut Window) {
    let list = w.activity.value.clone().unwrap_or_default();
    let undo = list.iter().find(|e| e.undo).map(|e| e.text.clone());
    let redo = list.iter().find(|e| e.redo).map(|e| e.text.clone());
    ui.horizontal(|ui| {
        let t = undo
            .as_ref()
            .map_or_else(|| "Undo".to_owned(), |u| format!("Undo {u}"));
        if ui
            .add_enabled(undo.is_some(), egui::Button::new(t))
            .clicked()
        {
            w.undo();
        }
        let t = redo
            .as_ref()
            .map_or_else(|| "Redo".to_owned(), |r| format!("Redo {r}"));
        if ui
            .add_enabled(redo.is_some(), egui::Button::new(t))
            .clicked()
        {
            w.redo();
        }
    });
    failed(ui, w.activity.error.as_ref());
    egui::ScrollArea::vertical()
        .id_salt("activity")
        .show(ui, |ui| {
            for e in &list {
                ui.label(format!("{}  {}", e.seq, e.text));
            }
        });
}

fn doc_row(
    ui: &mut egui::Ui,
    w: &mut Window,
    c: &crate::core::documents::Card,
    copy: &mut Option<String>,
) {
    ui.horizontal(|ui| {
        let busy = w.opening();
        let b = ui
            .add_enabled(!busy, egui::Button::new("Open").small())
            .on_hover_text(format!(
                "{} with this computer's program for {}",
                c.file_name, c.media_type
            ));
        b.widget_info(|| {
            egui::WidgetInfo::labeled(egui::Role::Button, !busy, format!("Open {}", c.number))
        });
        if b.clicked() {
            w.open_document(&c.id);
        }
        ui.strong(&c.number);
        ui.label(&c.title);
        ui.weak(format!(
            "{} · {} · {}",
            c.doc_type,
            crate::core::documents::size(c.size),
            c.storage
        ));
        if ui.small_button("Copy number").clicked() {
            *copy = Some(c.number.clone());
        }
    });
    for f in &c.faults {
        ui.colored_label(
            ui.visuals().warn_fg_color,
            format!("{} {}: {}", f.severity, f.code, f.message),
        );
    }
}

fn documents(ui: &mut egui::Ui, w: &mut Window, local: &mut Local, copy: &mut Option<String>) {
    // With no item open the tab lists every document, but that isn't the
    // person's choice: opening an item shows its own again.
    let all = w.docs_listing();
    ui.horizontal(|ui| {
        let mut chosen = all;
        let b = ui.add_enabled(
            w.item.is_some(),
            egui::Checkbox::new(&mut chosen, "Every document"),
        );
        if b.changed() {
            w.set_docs(chosen, &local.doc_search);
        }
        if all {
            let r = ui.add(
                egui::TextEdit::singleline(&mut local.doc_search)
                    .hint_text("A number, a title or a description"),
            );
            if r.changed() {
                w.set_docs(w.docs_all, &local.doc_search);
            }
        }
    });
    if all {
        failed(ui, w.documents.error.as_ref());
        let rows = w.documents.value.clone().unwrap_or_default();
        if rows.is_empty() && w.documents.value.is_some() {
            command(
                ui,
                copy,
                "No documents. An agent or the CLI adds them:",
                "ryuplm document add <FILE> --title <TITLE>".into(),
            );
        }
        egui::ScrollArea::vertical()
            .id_salt("documents")
            .show(ui, |ui| {
                for (k, d) in rows.iter().enumerate() {
                    ui.push_id(k, |ui| {
                        let open = w.doc_cards.contains_key(&d.id);
                        if ui.add(egui::Button::new(d.text()).selected(open)).clicked() {
                            w.doc_card(&d.id);
                        }
                        if let Some(c) = w.doc_cards.get(&d.id).and_then(|g| g.value.clone()) {
                            doc_row(ui, w, &c, copy);
                            for (id, number) in &c.items {
                                ui.horizontal(|ui| {
                                    show_button(ui, w, Some(&format!("item/{id}")), number);
                                    ui.label(number);
                                });
                            }
                        }
                    });
                }
            });
        return;
    }
    let Some(card) = w.card.value.clone() else {
        ui.weak("Reading…");
        return;
    };
    if card.documents.is_empty() {
        command(
            ui,
            copy,
            "No documents. An agent or the CLI attaches one:",
            format!("ryuplm document attach <DOCUMENT> {}", card.number),
        );
        return;
    }
    egui::ScrollArea::vertical()
        .id_salt("documents")
        .show(ui, |ui| {
            for (k, r) in card.documents.iter().enumerate() {
                ui.push_id(k, |ui| {
                    if r.contains(':') {
                        ui.weak(format!("{r} (another catalogue's)"));
                        return;
                    }
                    match w
                        .doc_cards
                        .get(r)
                        .map(|g| (g.value.clone(), g.error.clone()))
                    {
                        Some((Some(c), _)) => doc_row(ui, w, &c, copy),
                        Some((None, Some(e))) => {
                            ui.colored_label(
                                ui.visuals().error_fg_color,
                                format!("{r}: {}", e.message),
                            );
                        }
                        _ => {
                            ui.weak(format!("{r}…"));
                        }
                    }
                });
            }
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bom_columns_gain_costs_only_when_priced() {
        let v = serde_json::json!({"lines": [{"from": "own", "line": "0000000000001", "item": "0000000000002",
            "number": "SCREW", "quantity": "4", "unit_cost": "0.125", "extended": "0.5", "currency": "USD"}]});
        let l = &crate::core::lists::bom(&v)[0];
        assert_eq!(line_cols(l, 0, false).len(), 7);
        let priced = line_cols(l, 0, true);
        assert_eq!(priced.len(), 9);
        assert_eq!(
            (priced[3].1.as_str(), priced[4].1.as_str()),
            ("0.125 USD", "0.5 USD")
        );
    }

    #[test]
    fn statuses_have_colours_held_to_the_background_and_rows_say_them() {
        for bg in [Color32::WHITE, Color32::from_gray(27)] {
            for s in [
                "compliant",
                "exempt",
                "contains",
                "not_compliant",
                "not_applicable",
            ] {
                let c = status_colour(s, bg).unwrap();
                assert!(
                    ryu_app::style::contrast(c, bg) >= 3.0 - 1e-6,
                    "{s} on {bg:?}"
                );
            }
            assert_eq!(status_colour("unknown", bg), None, "unknown is outlined");
        }
        let mut r = crate::core::rows::Row::read(
            &serde_json::json!({"id": "0000000000001", "number": "A-1"}),
        )
        .unwrap();
        r.compliance = vec![
            ("rohs".into(), "compliant".into()),
            ("reach".into(), "unknown".into()),
        ];
        r.unit_cost = Some("0.125 USD".into());
        let cols = row_cols(&r, true, true);
        assert_eq!(cols.len(), COLUMNS.len());
        assert_eq!(cols[COST].1, "0.125 USD");
        assert!(cols[COST].0 > 0.0);
        let bare = row_cols(&r, false, false);
        assert_eq!(bare[COMPLIANCE].0, 0.0, "no regulations, no width");
        assert_eq!(bare[COST].0, 0.0, "nothing priced, no width");
        assert_eq!(compliance_label(&r), "rohs compliant, reach unknown");
        assert_eq!(
            row_label(&r),
            "A-1 rohs compliant, reach unknown 0.125 USD",
            "accesskit reads the clipped cells whole"
        );
    }

    #[test]
    fn the_default_layout_has_every_tile_once_round_its_items() {
        let d = (SPEC.default)();
        let mut tiles = d.tiles();
        assert_eq!(tiles[0], "navigator");
        tiles.sort();
        let mut all: Vec<&str> = crate::core::tiles::TILES
            .iter()
            .map(|(id, _)| *id)
            .collect();
        all.sort();
        assert_eq!(tiles, all);
        assert_eq!(SPEC.read(&d.to_value()).root, d);
        assert_eq!(SPEC.centre, "items");
        assert_eq!((SPEC.home)("findings"), Home::Bottom);
        assert_eq!((SPEC.home)("item"), Home::Right);
        for t in BOTTOM {
            assert!(ryuplm::view::TABS.contains(&t), "{t} is a view's tab");
        }
    }

    #[test]
    fn ecos_are_a_bottom_tab_and_the_eco_tile_sits_beside_item() {
        assert_eq!(
            BOTTOM.iter().position(|t| *t == "ecos"),
            Some(4),
            "after Changes"
        );
        assert_eq!(home("eco"), Home::Right);
        assert_eq!(SPEC.title("ecos"), Some("ECOs"));
        assert_eq!(SPEC.title("eco"), Some("ECO"));
    }
    #[test]
    fn eco_columns_are_drawn_only_when_they_say_something() {
        let r = crate::core::ecos::EcoRow {
            id: "e000000000001".into(),
            number: "ECO-00001".into(),
            title: "A very long title that the cell clips".into(),
            priority: "high".into(),
            change_type: Some("cost_reduction".into()),
            state: "open".into(),
            affected: 2,
            approval: Some("needs approval".into()),
        };
        let w =
            |typed, ruled| -> Vec<f32> { eco_cols(&r, typed, ruled).iter().map(|c| c.0).collect() };
        assert_eq!(w(false, false)[ECO_TYPE], 0.0);
        assert_eq!(w(false, false)[ECO_APPROVAL], 0.0);
        assert!(w(true, true)[ECO_TYPE] > 0.0 && w(true, true)[ECO_APPROVAL] > 0.0);
        assert_eq!(eco_cols(&r, true, true)[ECO_TYPE].1, "cost reduction");
        assert_eq!(
            eco_label(&r),
            "ECO-00001 A very long title that the cell clips high open needs approval"
        );
    }
}
