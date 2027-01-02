//! The tiles that are lists (design 1835, phase 7): Findings, Changes,
//! History, Activity and Instructions, each a heading and a table of the
//! shared pieces. Only the rows in view are drawn, and a table's lines are
//! kept until its data changes (#2594, #2610).

use crate::core::changes::{Changes, Show};
use crate::core::lists;
use crate::core::window::Window;
use eframe::egui;
use ryu_app::icon::{Icon, glyphs::Glyph};
use ryu_app::panel::table::{Act, Action, Cell, Column, Kept, Kind, Line, Table, Tone};
use ryu_app::panel::{self, ROW};

/// What the list tiles keep between frames.
#[derive(Default)]
pub struct Lists {
    pub findings: FindingRows,
    pub changes: ChangeRows,
    pub history: Kept<u64>,
    pub activity: Kept<u64>,
    pub instructions: Kept<u64>,
}

/// What a picked row says in full, under its list and always in view: the
/// list gives it at most half the tile's height.
#[derive(Default)]
pub struct Foot {
    high: f32,
    /// The list is about to be another height: its picked row may be out
    /// of view.
    moved: bool,
}

impl Foot {
    /// The list, `id`, over the foot. `add` is told whether to bring its
    /// picked row back into view.
    pub fn over(&mut self, ui: &mut egui::Ui, id: &str, add: impl FnOnce(&mut egui::Ui, bool)) {
        let room = ui.available_height();
        let moved = std::mem::take(&mut self.moved);
        egui::ScrollArea::vertical()
            .id_salt(id)
            .max_height(room - self.high.min(room / 2.0))
            .auto_shrink([false, true])
            .show(ui, |ui| panel::stack(ui, |ui| add(ui, moved)));
    }

    /// The foot itself, or none.
    pub fn show(&mut self, ui: &mut egui::Ui, add: Option<impl FnOnce(&mut egui::Ui)>) {
        let high = add.map_or(0.0, |add| {
            egui::ScrollArea::vertical()
                .id_salt("foot")
                .auto_shrink([false, true])
                .show(ui, |ui| panel::stack(ui, add))
                .content_size
                .y
        });
        if high != self.high {
            self.high = high;
            self.moved = true;
            ui.ctx().request_repaint();
        }
    }
}

/// Scrolls the `k`th row of a table that starts at `top` into view.
pub fn bring(ui: &egui::Ui, top: f32, k: usize) {
    let y = top + ROW * (k + 1) as f32;
    let row = egui::Rect::from_x_y_ranges(ui.max_rect().x_range(), y..=y + ROW);
    ui.scroll_to_rect(row, None);
}

const NOTHING: &str = "nothing to show";

fn eye(shows: bool) -> Act {
    match shows {
        true => Act::Do(Icon::EYE),
        false => Act::Not(Icon::EYE, NOTHING.into()),
    }
}

/// An empty list's one line.
fn none(ui: &mut egui::Ui, words: &str) {
    panel::words(ui, &[(Tone::Weak, words.to_owned())]);
}

/// Goes to what `refs` names, all of it selected.
fn show_refs(w: &mut Window, refs: Vec<String>) {
    if let Some(first) = refs.first() {
        w.go_to(first);
        w.selection = refs;
    }
}

/// The finding picked, by what stays the same when the list is read again.
#[derive(Clone, Debug, PartialEq)]
enum Picked {
    Board(String),
    Sheet(lists::Finding),
}

/// The counters of the board's findings, its lint's and the sheet's.
type Stamps = (u64, u64, u64);

/// What the Findings tile keeps between frames.
#[derive(Default)]
pub struct FindingRows {
    board: Kept<(u64, u64)>,
    sheet: Kept<u64>,
    picked: Option<Picked>,
    /// Which row the picked one is, found once for these lists.
    at: Option<(Stamps, usize)>,
    foot: Foot,
}

impl FindingRows {
    /// The picked finding's row; the choice is dropped with its finding.
    fn row(&mut self, w: &Window, stamps: Stamps) -> Option<usize> {
        let picked = self.picked.as_ref()?;
        if let Some((s, k)) = self.at
            && s == stamps
        {
            return Some(k);
        }
        let k = match picked {
            Picked::Board(id) => w
                .board
                .as_ref()
                .and_then(|b| b.scene.as_ref())
                .and_then(|b| {
                    let lint = b.lint.iter().flat_map(|l| l.findings.iter());
                    b.findings.iter().chain(lint).position(|f| f.id == *id)
                }),
            Picked::Sheet(f) => {
                (0..w.findings.len()).find(|k| w.findings.get(*k).as_ref() == Some(f))
            }
        };
        self.at = k.map(|k| (stamps, k));
        if k.is_none() {
            self.picked = None;
        }
        k
    }
}

fn severity(s: &str) -> Tone {
    match s {
        "error" => Tone::Bad,
        _ => Tone::Warning,
    }
}

/// A board finding's line; it is said with the words its row led with
/// before it was a table (`lint warning pcb_jog`).
fn board_line(b: &crate::core::board::Board, k: usize) -> Line {
    let Some((head, f)) = lists::board_row(b, k) else {
        return Line::default();
    };
    let (sign, rule) = match head.strip_prefix("lint ") {
        Some(rest) => (format!("lint {}", f.severity), rest),
        None => (f.severity.clone(), &head[..]),
    };
    let rule = rule.strip_prefix(&f.severity).unwrap_or(rule).trim();
    Line {
        mark: Some((severity(&f.severity), sign)),
        said: Some(format!("{head}, {}", f.message)),
        ..Line::new([rule.to_owned(), f.message])
    }
}

fn sheet_line(f: lists::Finding) -> Line {
    let mut said = format!("{} {}, {}", f.severity, f.code, f.message);
    let mut rule = Cell::from(f.code);
    if let Some(user) = f.rule {
        said = format!("{said}, {user}");
        rule = Cell::from(user).full("A user rule's: the Lint rules tile lists it");
    }
    Line {
        mark: Some((
            severity(&f.severity),
            format!("{} {}", f.source, f.severity),
        )),
        said: Some(said),
        ..Line::new([rule, Cell::from(f.message)])
    }
}

pub fn findings(ui: &mut egui::Ui, w: &mut Window, kept: &mut FindingRows) {
    let mut check = false;
    let score = w.scene.as_ref().and_then(|s| s.score);
    panel::buttons(ui, |ui| {
        let running = w.checked == Some(false);
        let words = if running { "Checking…" } else { "Run check" };
        check = ui.add_enabled(!running, egui::Button::new(words)).clicked();
        if let Some(s) = score {
            ui.weak(format!("Sheet score {s}"));
        }
    });
    let board = w.board.as_ref().and_then(|b| b.scene.as_ref());
    let of_board = board.map_or((0, 0), |b| {
        let lint = b.lint.as_ref().map_or(0, |l| l.findings.stamp());
        (b.findings.stamp(), lint)
    });
    let stamps = (of_board.0, of_board.1, w.findings.stamp());
    let at = kept.row(w, stamps);
    let (on_board, on_sheet) = match &kept.picked {
        Some(Picked::Board(_)) => (at, None),
        Some(Picked::Sheet(_)) => (None, at),
        None => (None, None),
    };
    let columns = [
        Column::new("Rule", Kind::Text),
        Column::new("Message", Kind::Name),
    ];
    let actions = [
        Action {
            icon: Icon::EYE,
            name: &|_| "Show".into(),
            note: "",
        },
        Action {
            icon: Icon::LIST_MAGNIFYING_GLASS,
            name: &|_| "Rule".into(),
            note: "Open the rule that judged it",
        },
    ];
    // What was pressed: the row picked, and the action if one was.
    let (mut board_pressed, mut sheet_pressed) = (None, None);
    let (board_rows, sheet_rows) = (&mut kept.board, &mut kept.sheet);
    kept.foot.over(ui, "findings", |ui, moved| {
        if let Some(b) = board {
            let (title, n) = lists::board_group(b);
            panel::strip(ui, Some(Icon::Glyph(Glyph::Board)), &title, &n.to_string());
            // What DRC left out of that count (#2501).
            if let Some(words) = &b.import_rounding {
                none(ui, words);
            }
            if n == 0 {
                none(ui, "No findings");
            } else {
                board_rows.keep(of_board, || (0..n).map(|k| board_line(b, k)).collect());
                let acts = |k: usize, a: usize| match a {
                    0 => Act::Do(Icon::EYE),
                    // The rule that judged it (ryueda 19.D).
                    _ => (lists::board_finding(b, k).is_some_and(|f| f.rule.is_some()))
                        .then_some(Icon::LIST_MAGNIFYING_GLASS)
                        .into(),
                };
                let top = ui.cursor().top();
                let seen = Table::new("board findings", &columns)
                    .pick(on_board)
                    .actions(&actions)
                    .acts(&acts)
                    .show(ui, board_rows);
                board_pressed =
                    (seen.action.map(|(k, a)| (k, Some(a)))).or(seen.picked.map(|k| (k, None)));
                if let Some(k) = on_board.filter(|_| moved) {
                    bring(ui, top, k);
                }
            }
        }
        let n = w.findings.len();
        let icon = Icon::Glyph(Glyph::SchematicSheet);
        panel::strip(ui, Some(icon), "Sheet", &n.to_string());
        if n == 0 {
            none(ui, "No findings");
            return;
        }
        sheet_rows.keep(stamps.2, || {
            w.findings.all().into_iter().map(sheet_line).collect()
        });
        let acts =
            |k: usize, _: usize| eye((w.findings.get(k)).is_some_and(|f| !f.refs.is_empty()));
        let top = ui.cursor().top();
        let seen = Table::new("sheet findings", &columns)
            .pick(on_sheet)
            .actions(&actions[..1])
            .acts(&acts)
            .show(ui, sheet_rows);
        sheet_pressed = (seen.action.map(|(k, a)| (k, Some(a)))).or(seen.picked.map(|k| (k, None)));
        if let Some(k) = on_sheet.filter(|_| moved) {
            bring(ui, top, k);
        }
    });
    let words = at.and_then(|k| explained(w, kept.picked.as_ref()?, k));
    let foot = words.map(|(title, words)| {
        move |ui: &mut egui::Ui| {
            panel::strip(ui, None, &title, "");
            panel::section(ui, |ui| {
                for (k, t) in ["What", "Why", "Fix"].iter().zip(&words) {
                    if !t.is_empty() {
                        let mut job = egui::text::LayoutJob::default();
                        let font = egui::TextStyle::Body.resolve(ui.style());
                        let ink = ui.visuals().text_color();
                        job.append(k, 0.0, ryu_app::fonts::bold(font.clone(), ink));
                        job.append(t, 6.0, egui::TextFormat::simple(font, ink));
                        ui.add(egui::Label::new(job).wrap());
                    }
                }
            });
        }
    });
    kept.foot.show(ui, foot);
    if check {
        w.run_check();
    }
    if let Some((k, action)) = board_pressed {
        let f = (w.board.as_ref())
            .and_then(|b| lists::board_finding(b.scene.as_ref()?, k))
            .cloned();
        if let Some(f) = f {
            (kept.picked, kept.at) = (Some(Picked::Board(f.id.clone())), Some((stamps, k)));
            match action {
                Some(0) => w.show_board_finding(&f),
                Some(_) => w.show_rule_of(&f),
                None => {}
            }
        }
    } else if let Some((k, action)) = sheet_pressed
        && let Some(f) = w.findings.get(k)
    {
        if action.is_some() {
            let refs = f.refs.iter().map(|r| w.nav.local(r)).collect();
            show_refs(w, refs);
        }
        (kept.picked, kept.at) = (Some(Picked::Sheet(f)), Some((stamps, k)));
    }
}

/// The picked finding's rule, and its What, Why and Fix. One with none
/// says its whole message, which its row may have cut short.
fn explained(w: &Window, picked: &Picked, k: usize) -> Option<(String, [String; 3])> {
    let (title, message, words) = match picked {
        Picked::Board(_) => {
            let f = lists::board_finding(w.board.as_ref()?.scene.as_ref()?, k)?;
            let words = lists::board_words(f, &w.lint_rules).map(|w| w.map(str::to_owned));
            (lists::lint_rule_of(f).to_owned(), f.message.clone(), words)
        }
        Picked::Sheet(f) => {
            let words =
                (!f.what.is_empty()).then(|| [f.what.clone(), f.why.clone(), f.fix.clone()]);
            (f.code.clone(), f.message.clone(), words)
        }
    };
    Some((
        title,
        words.unwrap_or([message, String::new(), String::new()]),
    ))
}

/// What the Changes tile keeps between frames.
#[derive(Default)]
pub struct ChangeRows {
    /// A table a block and a board, in their order.
    tables: Vec<Kept<u64>>,
    electrical: Kept<u64>,
    /// The picked row: its strip, its verb and its reference; an
    /// electrical one's words.
    picked: Option<(String, String, String)>,
    foot: Foot,
}

const ELECTRICAL: &str = "Electrical";

fn verb(v: &str) -> Tone {
    match v {
        "added" | "new" => Tone::New,
        "removed" | "orphaned" => Tone::Removed,
        _ => Tone::Changed,
    }
}

pub fn changes(ui: &mut egui::Ui, w: &mut Window, kept: &mut ChangeRows) {
    let stamp = w.changes.stamp();
    let Some(c) = w.changes.as_ref() else {
        kept.picked = None;
        panel::empty(
            ui,
            Icon::GIT_DIFF,
            "Not comparing",
            "An agent shows you its work with:",
            Some("ryueda compare HEAD"),
            |_| {},
        );
        return;
    };
    let mut go: Option<Show> = None;
    let mut pick = None;
    let mut words: Option<(String, Vec<String>)> = None;
    let groups = c.groups();
    kept.tables.resize_with(groups.len(), Kept::default);
    let picked = kept.picked.as_ref();
    let (tables, electrical) = (&mut kept.tables, &mut kept.electrical);
    kept.foot.over(ui, "changes", |ui, moved| {
        if !c.loaded() {
            panel::section(ui, |ui| ui.spinner());
        } else if groups.is_empty() && c.electrical.is_empty() {
            none(ui, &format!("Nothing changed since {}", c.rev));
        }
        let columns = [
            Column::new("What", Kind::Text),
            Column::new("Reference", Kind::Text),
            Column::new("Name", Kind::Text),
            Column::new("Change", Kind::Name),
        ];
        let actions = [Action {
            icon: Icon::EYE,
            name: &|_| "Show".into(),
            note: "",
        }];
        for ((title, board, rows), table) in groups.iter().zip(tables) {
            let glyph = if *board {
                Glyph::Board
            } else {
                Glyph::SchematicSheet
            };
            let count = rows.len().to_string();
            panel::strip(ui, Some(Icon::Glyph(glyph)), title, &count);
            table.keep(stamp, || {
                (rows.iter())
                    .map(|r| {
                        Line::new([
                            Cell::from(r.verb.as_str()).tone(verb(&r.verb)),
                            Cell::from(r.reference.as_str()).mono(),
                            Cell::from(r.name.clone().unwrap_or_default()),
                            Cell::from(r.lines.join("; ")),
                        ])
                    })
                    .collect()
            });
            let on = picked
                .filter(|(t, ..)| t == title)
                .and_then(|(_, v, r)| rows.iter().position(|x| x.verb == *v && x.reference == *r));
            let acts = |k: usize, _: usize| eye(Changes::show(&rows[k]) != Show::Nowhere);
            let top = ui.cursor().top();
            let seen = Table::new(title, &columns)
                .pick(on)
                .actions(&actions)
                .acts(&acts)
                .show(ui, table);
            if let Some((k, _)) = seen.action {
                go = Some(Changes::show(&rows[k]));
            }
            if let Some(k) = seen.action.map(|(k, _)| k).or(seen.picked) {
                pick = Some((
                    title.clone(),
                    rows[k].verb.clone(),
                    rows[k].reference.clone(),
                ));
            }
            if let Some(k) = on {
                if moved {
                    bring(ui, top, k);
                }
                let r = &rows[k];
                words = Some((format!("{} {}", r.reference, r.verb), r.lines.clone()));
            }
        }
        if c.electrical.is_empty() {
            return;
        }
        let count = c.electrical.len().to_string();
        panel::strip(ui, Some(Icon::Glyph(Glyph::Net)), ELECTRICAL, &count);
        electrical.keep(stamp, || {
            (c.electrical.iter())
                .map(|e| Line::new([e.text.as_str()]))
                .collect()
        });
        let on = (picked.filter(|(t, ..)| t == ELECTRICAL))
            .and_then(|(.., text)| c.electrical.iter().position(|e| e.text == *text));
        let acts = |k: usize, _: usize| eye(c.electrical[k].reference.is_some());
        let columns = [Column::new("Change", Kind::Name)];
        let top = ui.cursor().top();
        let seen = Table::new(ELECTRICAL, &columns)
            .pick(on)
            .actions(&actions)
            .acts(&acts)
            .show(ui, electrical);
        if let Some((k, _)) = seen.action {
            go = c.electrical[k].reference.clone().map(Show::Working);
        }
        if let Some(k) = seen.action.map(|(k, _)| k).or(seen.picked) {
            let text = c.electrical[k].text.clone();
            pick = Some((ELECTRICAL.into(), String::new(), text));
        }
        if let Some(k) = on {
            if moved {
                bring(ui, top, k);
            }
            words = Some((ELECTRICAL.into(), vec![c.electrical[k].text.clone()]));
        }
    });
    // Gone from the list, it is no longer chosen.
    if words.is_none() && c.loaded() {
        kept.picked = None;
    }
    let foot = (words.filter(|(_, l)| !l.is_empty())).map(|(title, lines)| {
        move |ui: &mut egui::Ui| {
            panel::strip(ui, None, &title, "");
            let lines: Vec<(Tone, String)> = lines.into_iter().map(|l| (Tone::Plain, l)).collect();
            panel::words(ui, &lines);
        }
    });
    kept.foot.show(ui, foot);
    if pick.is_some() {
        kept.picked = pick;
    }
    if let Some(s) = go {
        w.show_change(&s);
    }
}

/// A commit's time as `YYYY-MM-DD` (UTC), from seconds since the Unix
/// epoch, in integers.
fn date(secs: i64) -> String {
    let days = secs.div_euclid(86_400);
    // Howard Hinnant's civil_from_days.
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!("{y:04}-{m:02}-{d:02}")
}

pub fn history(ui: &mut egui::Ui, w: &mut Window, kept: &mut Kept<u64>) {
    let h = w.history.as_ref();
    let right = match h.map_or(0, |h| h.uncommitted) {
        0 => String::new(),
        1 => "1 uncommitted change".to_owned(),
        n => format!("{n} uncommitted changes"),
    };
    let icon = Some(Icon::CLOCK_COUNTER_CLOCKWISE);
    panel::strip(ui, icon, "History", &right);
    let Some(h) = h else {
        panel::section(ui, |ui| ui.spinner());
        return;
    };
    if h.not_a_repo() {
        panel::empty(
            ui,
            Icon::CLOCK_COUNTER_CLOCKWISE,
            "Not a Git repository",
            "This project's history is Git's: make its folder a repository, and commits show here.",
            Some("git init"),
            |_| {},
        );
        return;
    }
    if let Some(e) = &h.error {
        panel::words(ui, &[(Tone::Bad, format!("Can't read the history: {e}"))]);
        return;
    }
    kept.keep(w.history.stamp(), || {
        (h.commits.iter())
            .map(|c| {
                Line::new([
                    Cell::from(c.short.as_str()).full(c.id.as_str()).mono(),
                    Cell::from(c.author.as_str()),
                    Cell::from(date(c.time)),
                    Cell::from(c.subject.as_str()),
                ])
            })
            .collect()
    });
    let columns = [
        Column::new("Commit", Kind::Text),
        Column::new("Who", Kind::Text),
        Column::new("When", Kind::Text),
        Column::new("What", Kind::Name),
    ];
    let on = (w.blink.of.as_deref()).and_then(|of| h.commits.iter().position(|c| c.id == of));
    let actions = [Action {
        icon: Icon::GIT_DIFF,
        name: &|_| "Compare".into(),
        note: "Compare the working files with this commit",
    }];
    let acts = |k: usize, _: usize| match on == Some(k) {
        true => Act::On(Icon::GIT_DIFF),
        false => Act::Do(Icon::GIT_DIFF),
    };
    let seen = Table::new("history", &columns)
        .chosen(on)
        .actions(&actions)
        .acts(&acts)
        .show(ui, kept);
    let rev = (seen.action).map(|(k, _)| (on != Some(k)).then(|| h.commits[k].id.clone()));
    if let Some(rev) = rev {
        w.set_compare(rev);
    }
}

pub fn activity(ui: &mut egui::Ui, w: &mut Window, kept: &mut Kept<u64>) {
    let count = w.activity.len().to_string();
    panel::strip(ui, Some(Icon::CLOCK), "Activity", &count);
    let (mut undo, mut redo) = (false, false);
    panel::buttons(ui, |ui| {
        undo = ui.button("Undo").clicked();
        redo = ui.button("Redo").clicked();
    });
    if !w.activity.is_empty() {
        kept.keep(w.activity.stamp(), || {
            (w.activity.iter())
                .map(|e| Line::new([e.seq.to_string(), e.text.clone()]))
                .collect()
        });
        let columns = [
            Column::new("#", Kind::Number),
            Column::new("What", Kind::Name),
        ];
        Table::new("activity", &columns).show(ui, kept);
    }
    if undo {
        w.undo();
    }
    if redo {
        w.redo();
    }
}

pub fn instructions(ui: &mut egui::Ui, w: &mut Window, kept: &mut Kept<u64>) {
    let count = w.instructions.len().to_string();
    panel::strip(ui, Some(Icon::PUSH_PIN), "Instructions", &count);
    if w.instructions.is_empty() {
        none(ui, "No lasting instructions for this layout");
        return;
    }
    kept.keep(w.instructions.stamp(), || {
        (w.instructions.iter())
            .map(|i| {
                let tone = match i.state.as_str() {
                    "held" => Tone::Good,
                    _ => Tone::Warning,
                };
                Line {
                    mark: Some((tone, i.state_text().to_owned())),
                    ..Line::new([
                        Cell::from(i.state_text()),
                        Cell::from(i.text.as_str()).mono(),
                        Cell::from(i.why.clone().unwrap_or_default()),
                    ])
                }
            })
            .collect()
    });
    let columns = [
        Column::new("State", Kind::Text),
        Column::new("Instruction", Kind::Name),
        Column::new("Why", Kind::Name),
    ];
    let actions = [Action {
        icon: Icon::EYE,
        name: &|_| "Show".into(),
        note: "",
    }];
    let acts = |k: usize, _: usize| eye(!w.instructions[k].refs.is_empty());
    let seen = Table::new("instructions", &columns)
        .actions(&actions)
        .acts(&acts)
        .show(ui, kept);
    if let Some((k, _)) = seen.action {
        let refs = w.instructions[k].refs.clone();
        show_refs(w, refs);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui_kittest::Harness;
    use egui_kittest::kittest::{NodeT, Queryable};
    use serde_json::json;

    /// A tile 600 by 240 points over `w`, and what it keeps.
    fn tile(
        w: Window,
        scroll: bool,
        draw: fn(&mut egui::Ui, &mut Window, &mut Lists),
    ) -> Harness<'static, (Window, Lists)> {
        let mut h = Harness::builder()
            .with_size(egui::vec2(600.0, 240.0))
            .with_context_setup(ryu_app::fonts::install)
            .build_ui_state(
                move |ui, (w, kept): &mut (Window, Lists)| {
                    if scroll {
                        egui::ScrollArea::vertical()
                            .show(ui, |ui| panel::stack(ui, |ui| draw(ui, w, kept)));
                    } else {
                        panel::stack(ui, |ui| draw(ui, w, kept));
                    }
                },
                (w, Lists::default()),
            );
        h.run_steps(4);
        h
    }

    fn count<S>(h: &Harness<'_, S>, label: &str) -> usize {
        h.query_all_by_label(label).count()
    }

    fn finding(i: usize) -> crate::core::board::Finding {
        crate::core::board::Finding {
            id: format!("f{i}"),
            code: "drc_clearance".into(),
            severity: "error".into(),
            message: format!("finding {i}"),
            refs: vec!["b:R1/1".into()],
            at: None,
            waived: false,
            rule: None,
        }
    }

    fn board_with(findings: Vec<crate::core::board::Finding>) -> Window {
        let mut w = Window::for_test_as("me");
        w.show_board("b");
        w.board.as_mut().unwrap().scene = Some(crate::core::board::Board {
            id: "b".into(),
            findings: findings.into(),
            ..Default::default()
        });
        w
    }

    /// #2594: laying out every finding took each frame's time once a board
    /// had thousands. Counted, not timed, so any machine can check it.
    #[test]
    fn a_board_s_thousands_of_findings_lay_out_only_those_in_sight() {
        let w = board_with((0..5_000).map(finding).collect());
        let h = tile(w, false, |ui, w, k| findings(ui, w, &mut k.findings));
        let shows = count(&h, "Show");
        assert!((5..60).contains(&shows), "{shows} rows laid out");
    }

    /// #2501: the gaps DRC leaves out for an import's rounding are said
    /// beside the count they aren't in, with findings and without.
    #[test]
    fn gaps_left_out_for_an_imports_rounding_are_said_in_the_tile() {
        for found in [vec![], vec![finding(0)]] {
            let mut w = board_with(found);
            let b = w.board.as_mut().unwrap().scene.as_mut().unwrap();
            b.rounded(
                &json!({"import_rounding": {"count": 7, "message": "7 gaps are under the rule"}}),
            );
            let mut h = tile(w, false, |ui, w, k| findings(ui, w, &mut k.findings));
            assert_eq!(count(&h, "7 gaps are under the rule"), 1);
            let b = h.state_mut().0.board.as_mut().unwrap();
            b.scene.as_mut().unwrap().rounded(&json!({}));
            h.run_steps(4);
            assert_eq!(count(&h, "7 gaps are under the rule"), 0);
        }
    }

    /// Picking a finding says that one's words, in view under the list,
    /// and the choice goes with its finding.
    #[test]
    fn a_picked_finding_is_explained_until_it_is_gone() {
        let mut lint = finding(1);
        lint.code = "pcb_jog".into();
        let mut w = board_with(vec![finding(0)]);
        let board = w.board.as_mut().unwrap().scene.as_mut().unwrap();
        board.lint = Some(crate::core::board::Lint {
            score: 90,
            leaves_out: Vec::new(),
            findings: vec![lint].into(),
        });
        w.findings.check(&json!({"files": (0..400).map(|i| json!({
            "code": "format_too_new", "severity": "error", "message": format!("file {i}")
        })).collect::<Vec<_>>()}));
        let mut h = tile(w, false, |ui, w, k| findings(ui, w, &mut k.findings));
        assert_eq!(count(&h, "pcb_jog"), 0);
        h.get_by_label("lint error pcb_jog, finding 1").click();
        h.run_steps(4);
        let fix = ryueda::board::lint::rule("pcb_jog").unwrap().rule.fix;
        let words = h.get_by_label_contains(fix).rect();
        assert!(words.bottom() <= 240.0, "out of view: {words:?}");
        assert_eq!(count(&h, "pcb_jog"), 1, "its heading");
        assert!(h.state().0.selection.is_empty(), "picked, not shown");
        // The eye shows it and picks it; one with nothing to show is
        // greyed.
        h.get_by_label("error drc_clearance, finding 0").click();
        h.run_steps(4);
        assert_eq!(count(&h, "drc_clearance"), 1);
        assert_eq!(count(&h, "pcb_jog"), 0, "one is explained at a time");
        // Read again, it is found again; gone, so is the choice.
        let board = |h: &mut Harness<'_, (Window, Lists)>, f: Vec<_>| {
            let w = &mut h.state_mut().0;
            let b = w.board.as_mut().unwrap().scene.as_mut().unwrap();
            b.findings = f.into();
        };
        board(&mut h, vec![finding(7), finding(0)]);
        h.run_steps(4);
        assert_eq!(count(&h, "drc_clearance"), 1);
        board(&mut h, vec![finding(7)]);
        h.run_steps(4);
        assert_eq!(count(&h, "drc_clearance"), 0);
        assert_eq!(h.state().1.findings.picked, None);
    }

    /// #2610: a compare of thousands of objects.
    #[test]
    fn thousands_of_changes_draw_only_those_in_view_and_one_s_lines() {
        let mut w = Window::for_test_as("me");
        let mut c = Changes::new("HEAD");
        let nets: Vec<_> = (0..5_000)
            .map(|i| {
                json!({"ref": format!("top/n{i}"), "status": "changed", "name": format!("N{i}"),
                   "changes": [{"at": "/value", "from": i, "to": "x"}]})
            })
            .collect();
        c.layout(&json!({"blocks": [{"block": "top", "nets": nets}]}));
        c.netlist(&json!({"netlist": []}));
        w.changes = Some(c).into();
        let mut h = tile(w, false, |ui, w, k| changes(ui, w, &mut k.changes));
        let shows = count(&h, "Show");
        assert!((5..60).contains(&shows), "{shows} rows laid out");
        assert_eq!(count(&h, "value: 1 → x"), 0);
        h.get_by_label("changed, top/n1, N1, value: 1 → x").click();
        h.run_steps(4);
        assert_eq!(count(&h, "value: 1 → x"), 1, "its lines under the list");
    }

    #[test]
    fn ten_thousand_activity_rows_draw_only_those_in_view() {
        let mut w = Window::for_test_as("me");
        let entries: Vec<_> = (0..10_000)
            .map(|i| {
                json!({"seq": i, "method": "component.edit",
                              "participant": {"name": "agent"}})
            })
            .collect();
        w.activity = lists::activity(&json!({"entries": entries})).into();
        let h = tile(w, true, |ui, w, k| activity(ui, w, &mut k.activity));
        let rows = h.query_all_by_label_contains(", agent ").count();
        assert!((3..60).contains(&rows), "{rows} rows laid out");
        assert_eq!(h.state().1.activity.built, 1, "built once, drawn often");
    }

    #[test]
    fn an_instruction_with_nothing_to_show_has_a_greyed_eye_that_says_so() {
        let mut w = Window::for_test_as("me");
        w.instructions = lists::instructions(&json!({"instructions": [
            {"id": "i1", "text": "near R1 U1", "state": "not_held", "why": "U2 in the way", "refs": []}]}))
        .into();
        let h = tile(w, true, |ui, w, k| instructions(ui, w, &mut k.instructions));
        h.get_by_label("not held, near R1 U1, U2 in the way");
        assert!(h.get_by_label("Show").accesskit_node().is_disabled());
        assert_eq!(eye(false), Act::Not(Icon::EYE, NOTHING.into()));
    }

    /// History compares with a commit and stops, by the one button.
    #[test]
    fn a_commit_s_compare_is_on_while_it_is_compared_with() {
        let mut w = Window::for_test_as("me");
        w.history = Some(crate::core::history::History::read(&json!({
            "commits": [{"id": "ab".repeat(20), "author": "dana", "time": 0, "subject": "one"}],
            "uncommitted": ["a", "b"]})))
        .into();
        w.blink.of = Some("ab".repeat(20));
        let h = tile(w, true, |ui, w, k| history(ui, w, &mut k.history));
        h.get_by_label("abababa, dana, 1970-01-01, one");
        h.get_by_label("History, 2 uncommitted changes");
        let on = h.get_by_label("Compare").accesskit_node().toggled();
        assert_eq!(on, Some(egui::accesskit::Toggled::True));
    }

    #[test]
    fn a_commit_s_date_is_its_utc_day() {
        assert_eq!(date(0), "1970-01-01");
        assert_eq!(date(1_767_225_600), "2026-01-01");
        assert_eq!(date(951_782_400), "2000-02-29");
    }
}
