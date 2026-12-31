//! The Comments tile and the pins (ryueda 19.A): a thin view over
//! `core::comments`. Comments, requests to the agent and assumptions,
//! open first, only those near the view drawn; each with its pins (an eye
//! each), its thread, and what can be done to it; a comment being written
//! at the top. The pins are drawn on the sheet and the board by
//! [`paint_markers`].

use crate::core::comments::{Comment, Draft, Marker, Reply, Type};
use crate::core::window::Window;
use eframe::egui::{self, Color32, Pos2, Stroke};
use ryu_app::icon::Icon;
use ryu_app::panel::entries::Entries;
use ryu_app::panel::table::{Act, Action, Cell, Column, Kept, Kind, Line, Table, Tone};
use ryu_app::panel::{self, Badge};
use ryu_app::style::{ON_BACKGROUND, color32, held, participant};
use serde_json::json;
use std::collections::BTreeMap;

/// Assumptions' colour: amber, apart from every participant's.
pub const AMBER: Color32 = Color32::from_rgb(0xd9, 0x8e, 0x04);

/// A comment's author's colour, held to the paper.
fn author(name: &str, paper: Color32) -> Color32 {
    crate::core::paint::on_paper(color32(participant(name)), paper)
}

/// Draws each marker: a ring 9 points across (wider while chosen), its
/// comment's number beside it in a box of the paper's colour, and an
/// area's outline dashed; an assumption's in amber, else its author's
/// colour. `screen` takes a point in nanometres to the screen.
pub fn paint_markers(
    painter: &egui::Painter,
    markers: &[Marker],
    paper: Color32,
    screen: impl Fn([i64; 2]) -> Pos2,
) {
    for m in markers {
        let c = if m.assumption {
            AMBER
        } else {
            author(&m.author, paper)
        };
        let width = if m.chosen { 3.0 } else { 2.0 };
        if let Some([[x0, y0], [x1, y1]]) = m.area {
            let corners = [
                screen([x0, y0]),
                screen([x1, y0]),
                screen([x1, y1]),
                screen([x0, y1]),
                screen([x0, y0]),
            ];
            painter.extend(egui::Shape::dashed_line(
                &corners,
                Stroke::new(width, c),
                6.0,
                4.0,
            ));
        }
        let at = screen(m.at);
        painter.circle_stroke(at, 9.0, Stroke::new(width, c));
        let label = if m.assumption {
            format!("?{}", m.number)
        } else {
            m.number.to_string()
        };
        let galley = painter.layout_no_wrap(label, egui::FontId::proportional(12.0), c);
        let corner = at + egui::vec2(10.0, -10.0 - galley.size().y);
        painter.rect_filled(
            egui::Rect::from_min_size(corner, galley.size()).expand(2.0),
            3.0,
            paper,
        );
        painter.galley(corner, galley, c);
    }
}

/// What the tile keeps between frames: its entries' heights, and the
/// pins' table of each one drawn.
#[derive(Default)]
pub struct Lines {
    pub entries: Entries,
    pins: BTreeMap<String, Kept<u64>>,
}

/// The tile: the composer and the filter on top, and the entries.
pub fn show(ui: &mut egui::Ui, w: &mut Window, kept: &mut Lines) {
    composer(ui, w);
    let open = format!("{} open", w.comments.open);
    panel::strip(ui, Some(Icon::CHAT_CIRCLE_TEXT), "Comments", &open);
    panel::section(ui, |ui| filter(ui, w));
    let me = w.my_name();
    let ids: Vec<String> = (w.comments.rows(&me).iter())
        .map(|c| c.id.clone())
        .collect();
    let chosen = w.comments.chosen.clone();
    let Lines { entries, pins } = kept;
    egui::ScrollArea::vertical()
        .id_salt("comments")
        .auto_shrink(false)
        .show(ui, |ui| {
            panel::stack(ui, |ui| {
                if ids.is_empty() && !w.comments.list.is_empty() {
                    panel::words(ui, &[(Tone::Weak, "No comments match.".into())]);
                } else if ids.is_empty() {
                    panel::empty(
                        ui,
                        Icon::CHAT_CIRCLE_TEXT,
                        "No comments yet",
                        "Select something and choose Comment on selection, or drag out an area.",
                        None,
                        |_| {},
                    );
                }
                pins.retain(|id, _| w.comments.get(id).is_some());
                entries.show(ui, &ids, chosen.as_deref(), |ui, id| {
                    // The one drawn: a thousand aren't copied for the few
                    // in view.
                    if let Some(c) = w.comments.get(id).cloned() {
                        one(ui, w, &c, &me, pins.entry(c.id.clone()).or_default());
                    }
                });
            });
        });
}

/// A comment being written, or the buttons that begin one.
fn composer(ui: &mut egui::Ui, w: &mut Window) {
    let Some(mut d) = w.comments.draft.clone() else {
        panel::buttons(ui, |ui| {
            let some = !w.selection.is_empty();
            for (label, kind) in [
                ("Comment on selection", Type::Comment),
                ("Request", Type::Request),
                ("Assume", Type::Assumption),
            ] {
                let b = ui.add_enabled(some, egui::Button::new(label));
                if b.on_disabled_hover_text("select something first").clicked() {
                    w.comment_on_selection(kind);
                }
            }
            if ui.button("Comment on area").clicked() {
                w.comment_on_area();
            }
        });
        return;
    };
    let mut post = false;
    let mut cancel = false;
    let pinned = match d.pins.len() {
        0 if d.arming => "drag out an area on the sheet or board".to_owned(),
        0 => "no pins yet".to_owned(),
        1 => "1 pin".to_owned(),
        n => format!("{n} pins"),
    };
    panel::strip(ui, Some(Icon::NOTE_PENCIL), "New comment", &pinned);
    panel::section(ui, |ui| {
        let kind = d.kind.unwrap_or(Type::Comment);
        egui::ComboBox::from_id_salt("comment kind")
            .selected_text(kind.title())
            .show_ui(ui, |ui| {
                for k in [Type::Comment, Type::Request, Type::Assumption] {
                    ui.selectable_value(&mut d.kind, Some(k), k.title());
                }
            })
            .response
            .accessible_name("Type");
        for p in &d.pins {
            let label = p["ref"].as_str().map_or_else(
                || {
                    let a = &p["area"];
                    format!(
                        "area on {}",
                        a["board"].as_str().or(a["sheet"].as_str()).unwrap_or("?")
                    )
                },
                str::to_owned,
            );
            ui.add(egui::Label::new(egui::RichText::new(label).monospace().small()).wrap());
        }
        let text = ui.add(
            egui::TextEdit::multiline(&mut d.text)
                .id(egui::Id::unique("comment draft"))
                .hint_text("What is it about?")
                .desired_rows(2)
                .desired_width(f32::INFINITY),
        );
        // A draft just begun is typed at once (#2161).
        if std::mem::take(&mut w.comments.typing) {
            text.request_focus();
        }
        if d.kind == Some(Type::Assumption) {
            ui.add(
                egui::TextEdit::singleline(&mut d.confirm)
                    .id(egui::Id::unique("comment draft confirm"))
                    .hint_text("What would confirm it?")
                    .desired_width(f32::INFINITY),
            );
        }
    });
    panel::buttons(ui, |ui| {
        if ui.add(ryu_app::buttons::main(true, "Post")).clicked() {
            post = true;
        }
        if ui
            .add_enabled(!w.selection.is_empty(), egui::Button::new("Add selection"))
            .clicked()
        {
            for r in &w.selection {
                if !d.pins.iter().any(|p| p["ref"] == r.as_str()) {
                    d.pins.push(json!({"ref": r}));
                }
            }
        }
        if ui.button("Add area").clicked() {
            d.arming = true;
        }
        if ui.button("Cancel").clicked() {
            cancel = true;
        }
    });
    w.comments.draft = (!cancel).then_some(d);
    if post {
        w.post_comment();
    }
}

fn filter(ui: &mut egui::Ui, w: &mut Window) {
    ui.horizontal_wrapped(|ui| {
        let f = &mut w.comments.filter;
        ui.checkbox(&mut f.all, "Settled too");
        ui.checkbox(&mut f.mine, "Mine");
        egui::ComboBox::from_id_salt("comment filter kind")
            .selected_text(f.kind.map_or("All types", Type::title))
            .show_ui(ui, |ui| {
                ui.selectable_value(&mut f.kind, None, "All types");
                for k in [Type::Comment, Type::Request, Type::Assumption] {
                    ui.selectable_value(&mut f.kind, Some(k), k.title());
                }
            })
            .response
            .accessible_name("Which type");
    });
}

fn one(ui: &mut egui::Ui, w: &mut Window, c: &Comment, me: &str, pins: &mut Kept<u64>) {
    let assumed = c.kind == Type::Assumption;
    let tag = match (c.number, assumed) {
        (Some(n), true) => format!("?{n}"),
        (Some(n), false) => format!("#{n}"),
        (None, _) => "·".to_owned(),
    };
    let badge = Badge {
        text: &tag,
        fill: match assumed {
            true => AMBER,
            false => color32(participant(&c.by)),
        },
        ink: if assumed {
            Color32::BLACK
        } else {
            Color32::WHITE
        },
    };
    let state = match &c.claimed_by {
        Some(who) => format!("{} · {} by {who}", c.kind.title(), c.status),
        None => format!("{} · {}", c.kind.title(), c.status),
    };
    let r = panel::badged(ui, badge, &c.by, &state);
    // Named for a screen reader as its heading was: its number, what it
    // is, how it stands and who wrote it.
    let spoken = format!("{}, {}", c.heading(), c.by);
    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Heading, true, &spoken));
    let mut words = vec![(Tone::Plain, c.text.clone())];
    words.extend((c.confirm.iter()).map(|t| (Tone::Weak, format!("Confirmed by: {t}"))));
    if c.outdated {
        words.push((Tone::Warning, "Outdated: a pin's item is gone".into()));
    }
    if c.moved {
        words.push((Tone::Weak, "Moved".into()));
    }
    if c.stale {
        let why = "Stale: its suggestion was made at revisions that have moved";
        words.push((Tone::Warning, why.into()));
    }
    words.extend((c.suggests.iter()).map(|m| (Tone::Weak, format!("Suggests {m}"))));
    panel::words(ui, &words);
    pinned(ui, w, c, pins);
    if !c.replies.is_empty() {
        panel::section(ui, |ui| c.replies.iter().for_each(|r| said(ui, r)));
    }
    if let Some((who, note)) = &c.settled {
        let verdict = (c.verdict.as_deref()).map_or(String::new(), |v| format!(" ({v})"));
        let how = format!("{} by {who}{verdict}: {note}", c.status);
        panel::words(ui, &[(Tone::Weak, how)]);
    }
    actions(ui, w, c, me, &tag);
}

/// A reply, after a dot in its author's colour: the name itself is in the
/// text's (#2252).
fn said(ui: &mut egui::Ui, r: &Reply) {
    ui.horizontal_wrapped(|ui| {
        let (dot, _) = ui.allocate_exact_size(egui::vec2(8.0, 8.0), egui::Sense::hover());
        let back = ui.visuals().panel_fill;
        let colour = held(color32(participant(&r.by)), back, ON_BACKGROUND);
        ui.painter().circle_filled(dot.center(), 4.0, colour);
        ui.strong(&r.by);
        ui.label(&r.text);
    });
}

/// What it is pinned to, a row each with an eye; a pin that no longer
/// stands says why.
fn pinned(ui: &mut egui::Ui, w: &mut Window, c: &Comment, kept: &mut Kept<u64>) {
    if c.pins.is_empty() {
        return;
    }
    kept.keep(w.comments.list.stamp(), || {
        (c.pins.iter())
            .map(|p| Line {
                mark: (!p.stands).then(|| (Tone::Warning, p.why.clone().unwrap_or("gone".into()))),
                ..Line::new([Cell::from(p.label()).mono()])
            })
            .collect()
    });
    let name = |k: usize| format!("Show {}", c.pins[k].label());
    let eye = [Action {
        icon: Icon::EYE,
        name: &name,
        note: "",
    }];
    let acts = |k: usize, _: usize| match c.pins[k].stands {
        true => Act::Do(Icon::EYE),
        false => Act::Not(Icon::EYE, c.pins[k].why.clone().unwrap_or("gone".into())),
    };
    let columns = [Column::new("Pins", Kind::Name)];
    let seen = Table::new("pins", &columns)
        .actions(&eye)
        .acts(&acts)
        .show(ui, kept);
    if let Some((k, _)) = seen.action {
        if let Some(r) = &c.pins[k].reference {
            w.go_to(r);
            w.selection = vec![r.clone()];
        } else if k == 0 {
            w.show_comment(&c.id);
        }
    }
}

fn actions(ui: &mut egui::Ui, w: &mut Window, c: &Comment, me: &str, tag: &str) {
    let id = c.id.clone();
    let mut reply = w.comments.replying.get(&id).cloned().unwrap_or_default();
    panel::section(ui, |ui| {
        ui.horizontal(|ui| {
            ui.add(
                egui::TextEdit::singleline(&mut reply)
                    .id(egui::Id::unique(("comment reply", &id)))
                    .hint_text("Reply")
                    .desired_width(ui.available_width() - 60.0),
            )
            .accessible_name(format!("Reply to {tag}"));
            if ui
                .add_enabled(!reply.trim().is_empty(), egui::Button::new("Reply"))
                .clicked()
            {
                w.comment_write(
                    "comment.reply",
                    json!({"comment": id, "text": reply.trim()}),
                    "Reply",
                );
                reply.clear();
            }
        });
    });
    w.comments.replying.insert(id.clone(), reply);
    let mut note = w.comments.noting.get(&id).cloned().unwrap_or_default();
    panel::buttons(ui, |ui| {
        let show = ui
            .button("Show")
            .on_hover_text("Shows what it is pinned to");
        if show.accessible_name(format!("Show {tag}")).clicked() {
            w.show_comment(&id);
        }
        if c.is_open() {
            if c.status == "open" && ui.button("Claim").clicked() {
                w.comment_write("comment.claim", json!({"comment": id}), "Claim");
            }
            if c.kind != Type::Assumption {
                ui.add(
                    egui::TextEdit::singleline(&mut note)
                        .id(egui::Id::unique(("comment note", &id)))
                        .hint_text("Note")
                        .desired_width(120.0),
                );
                if ui.button("Resolve").clicked() {
                    w.comment_write(
                        "comment.resolve",
                        json!({"comment": id, "note": note.trim()}),
                        "Resolve",
                    );
                    note.clear();
                }
            } else {
                ui.add(
                    egui::TextEdit::singleline(&mut note)
                        .id(egui::Id::unique(("comment note", &id)))
                        .hint_text("Evidence")
                        .desired_width(120.0),
                );
                let sure = !note.trim().is_empty();
                if ui
                    .add_enabled(sure, ryu_app::buttons::main(sure, "Confirm"))
                    .clicked()
                {
                    w.comment_write(
                        "comment.resolve",
                        json!({"comment": id, "verdict": "confirmed", "evidence": note.trim()}),
                        "Confirm",
                    );
                    note.clear();
                }
                if ui.button("Corrected").clicked() {
                    w.comment_write(
                        "comment.resolve",
                        json!({"comment": id, "verdict": "corrected", "note": note.trim()}),
                        "Corrected",
                    );
                    note.clear();
                }
            }
            if ui
                .add_enabled(!note.trim().is_empty(), egui::Button::new("Reject"))
                .on_disabled_hover_text("say why in the note")
                .clicked()
            {
                w.comment_write(
                    "comment.reject",
                    json!({"comment": id, "note": note.trim()}),
                    "Reject",
                );
                note.clear();
            }
            // Someone else's claim is theirs to apply (the daemon refuses
            // it too, before writing anything).
            let theirs = c.claimed_by.as_deref().is_some_and(|who| who != me);
            let able = !c.stale && !theirs;
            if c.suggests.is_some()
                && ui
                    .add_enabled(able, ryu_app::buttons::main(able, "Apply"))
                    .on_hover_text("make its suggested write and resolve it")
                    .on_disabled_hover_text(if theirs {
                        "someone else is working on it"
                    } else {
                        "its revisions have moved"
                    })
                    .clicked()
            {
                w.comment_write("comment.apply", json!({"comment": id}), "Apply");
            }
            if c.by == me && c.status == "open" && ui.button("Delete").clicked() {
                w.comment_write("comment.delete", json!({"comment": id}), "Delete");
            }
        } else if ui.button("Reopen").clicked() {
            w.comment_write("comment.reopen", json!({"comment": id}), "Reopen");
        }
    });
    w.comments.noting.insert(id, note);
}

/// The sheet's and board's context menu (ryueda 19.A): a right click
/// picks what is under the pointer (the caller did) and offers to
/// comment on it, request something of it, or mark it assumed, or to
/// comment on an area. A right drag still pans.
pub fn context_menu(r: &egui::Response, w: &mut Window) {
    r.context_menu(|ui| {
        let some = !w.selection.is_empty();
        for (label, kind) in [
            ("Comment on this…", Type::Comment),
            ("Request…", Type::Request),
            ("Assume…", Type::Assumption),
        ] {
            if ui.add_enabled(some, egui::Button::new(label)).clicked() {
                w.comment_on_selection(kind);
                ui.close();
            }
        }
        if ui.button("Comment on area…").clicked() {
            w.comment_on_area();
            ui.close();
        }
        // Acting on the selection (ryueda 19.C).
        ui.separator();
        let sel = w.selection.clone();
        let deletable = !crate::core::act::deletes(&sel).0.is_empty();
        if ui
            .add_enabled(deletable, egui::Button::new("Delete"))
            .clicked()
        {
            w.act_delete();
            ui.close();
        }
        let widths = !crate::core::act::widths(&sel, "0").is_empty();
        if ui
            .add_enabled(widths, egui::Button::new("Set width…"))
            .clicked()
        {
            w.asking = Some(crate::core::act::Asking::Width("0.25mm".into()));
            ui.close();
        }
        let nets = !crate::core::act::classes(&sel, "x", &|r| w.kind_of(r)).is_empty();
        let r = ui.add_enabled(nets, egui::Button::new("Set net class…"));
        let r = if nets {
            r
        } else {
            r.on_disabled_hover_text("Set a net's class on its sheet")
        };
        if r.clicked() {
            w.asking = Some(crate::core::act::Asking::Class(String::new()));
            ui.close();
        }
        // The board's rules and stackup, and the rules between two board
        // items (ryueda 19.D).
        ui.separator();
        if ui.button("Rules…").clicked() {
            w.open_rules();
            ui.close();
        }
        if ui.button("Stackup…").clicked() {
            w.open_stackup();
            ui.close();
        }
        let two = w.board.as_ref().is_some_and(|b| {
            sel.len() == 2 && sel.iter().all(|r| r.starts_with(&format!("{}:", b.id)))
        });
        if ui
            .add_enabled(two, egui::Button::new("Why? (rules between these two)"))
            .clicked()
        {
            w.explain_selection();
            ui.close();
        }
    });
}

/// Whether a drag on a canvas makes the draft's area, and the draft.
pub fn arming(w: &Window) -> bool {
    w.comments.draft.as_ref().is_some_and(|d: &Draft| d.arming)
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui_kittest::Harness;
    use egui_kittest::kittest::Queryable;

    fn comment(k: usize) -> serde_json::Value {
        json!({"comment": format!("c{k}"), "number": k + 1, "type": "comment",
               "by": {"participant": "dana", "kind": "person"}, "text": format!("words {k}"),
               "state": {"status": "open"},
               "replies": {"r": {"by": {"participant": "agent"}, "at": 1, "text": "seen"}},
               "at_now": [{"ref": format!("top/r{k}"), "block": "top", "stands": k != 1,
                           "why": if k == 1 { json!("gone") } else { json!(null) }}]})
    }

    /// #2610: thousands of comments draw those near the view, and a reply
    /// half typed is there after scrolling away and back.
    #[test]
    fn thousands_of_comments_draw_those_near_and_keep_what_is_typed() {
        let mut w = Window::for_test_as("me");
        let all: Vec<_> = (0..3_000).map(comment).collect();
        w.comments.read(&json!({"comments": all, "open": 3_000}));
        let mut h = Harness::builder()
            .with_size(egui::vec2(300.0, 600.0))
            .with_context_setup(ryu_app::fonts::install)
            .build_ui_state(
                |ui, (w, kept): &mut (Window, Lines)| panel::stack(ui, |ui| show(ui, w, kept)),
                (w, Lines::default()),
            );
        h.run_steps(8);
        let drawn = h.state().1.entries.drawn;
        assert!((2..12).contains(&drawn), "{drawn} entries drawn");
        h.get_by_label("#1 Comment · open, dana");
        h.get_by_label("Show top/r0");
        let field = h.get_by_label("Reply to #1");
        field.focus();
        h.run_steps(2);
        h.get_by_label("Reply to #1").type_text("half a");
        h.run_steps(2);
        for down in [-3000.0, 3000.0] {
            h.hover_at(egui::pos2(150.0, 400.0));
            h.event(egui::Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                delta: egui::vec2(0.0, down),
                modifiers: egui::Modifiers::NONE,
                phase: egui::TouchPhase::Move,
                source: egui::MouseWheelSource::Wheel,
            });
            h.run_steps(30);
            let there = h.query_by_label("Reply to #1").is_some();
            assert_eq!(there, down > 0.0);
        }
        assert_eq!(h.state().0.comments.replying["c0"], "half a");
    }
}
