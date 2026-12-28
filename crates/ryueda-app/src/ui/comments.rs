//! The Comments tile and the pins (ryueda 19.A): a thin view over
//! `core::comments`. Comments, requests to the agent and assumptions,
//! open first; each with its pins (Show), its thread, and what can be
//! done to it; a comment being written at the top. The pins are drawn on
//! the sheet and the board by [`paint_markers`].

use crate::core::comments::{Comment, Draft, Marker, Type};
use crate::core::window::Window;
use eframe::egui::{self, Color32, Pos2, Stroke};
use ryu_app::style::{color32, participant};
use serde_json::json;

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

/// The tile.
pub fn show(ui: &mut egui::Ui, w: &mut Window) {
    composer(ui, w);
    ui.separator();
    filter(ui, w);
    let me = w.my_name();
    let rows: Vec<Comment> = w.comments.rows(&me).into_iter().cloned().collect();
    egui::ScrollArea::vertical()
        .id_salt("comments")
        .show(ui, |ui| {
            if rows.is_empty() {
                ui.weak(if w.comments.list.is_empty() {
                    "No comments yet. Select something and choose Comment on selection, or drag out an area."
                } else {
                    "No comments match."
                });
            }
            for c in &rows {
                ui.push_id(&c.id, |ui| row(ui, w, c, &me));
                ui.separator();
            }
        });
}

/// A comment being written, or the buttons that begin one.
fn composer(ui: &mut egui::Ui, w: &mut Window) {
    let Some(mut d) = w.comments.draft.clone() else {
        ui.horizontal_wrapped(|ui| {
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
    ui.horizontal(|ui| {
        let kind = d.kind.unwrap_or(Type::Comment);
        egui::ComboBox::from_id_salt("comment kind")
            .selected_text(kind.title())
            .show_ui(ui, |ui| {
                for k in [Type::Comment, Type::Request, Type::Assumption] {
                    ui.selectable_value(&mut d.kind, Some(k), k.title());
                }
            });
        ui.weak(match d.pins.len() {
            0 if d.arming => "drag out an area on the sheet or board".to_owned(),
            0 => "no pins yet".to_owned(),
            n => format!("{n} pin(s)"),
        });
    });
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
    ui.horizontal_wrapped(|ui| {
        if ui.button("Post").clicked() {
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
            });
        ui.weak(format!("{} open", w.comments.open));
    });
}

fn row(ui: &mut egui::Ui, w: &mut Window, c: &Comment, me: &str) {
    let paper = ui.visuals().panel_fill;
    let colour = if c.kind == Type::Assumption {
        AMBER
    } else {
        author(&c.by, paper)
    };
    let chosen = w.comments.chosen.as_deref() == Some(c.id.as_str());
    ui.horizontal_wrapped(|ui| {
        let head = egui::RichText::new(c.heading()).strong().color(colour);
        if ui
            .selectable_label(chosen, head)
            .on_hover_text("Show it")
            .clicked()
        {
            w.show_comment(&c.id);
        }
        ui.weak(&c.by);
        if c.outdated {
            ui.colored_label(ui.visuals().warn_fg_color, "outdated")
                .on_hover_text("a pin's item is gone");
        }
        if c.moved {
            ui.weak("moved");
        }
        if c.stale {
            ui.colored_label(ui.visuals().warn_fg_color, "stale")
                .on_hover_text("its suggestion was made at revisions that have moved");
        }
    });
    ui.add(egui::Label::new(&c.text).wrap());
    if let Some(confirm) = &c.confirm {
        ui.add(
            egui::Label::new(egui::RichText::new(format!("Confirmed by: {confirm}")).weak()).wrap(),
        );
    }
    ui.horizontal_wrapped(|ui| {
        for (i, p) in c.pins.iter().enumerate() {
            let b = ui.add_enabled(p.stands, egui::Button::new(p.label()).small());
            let b = if p.stands {
                b.on_hover_text("Show")
            } else {
                b.on_disabled_hover_text(p.why.as_deref().unwrap_or("gone"))
            };
            if b.clicked() {
                if let Some(r) = &p.reference {
                    w.go_to(r);
                    w.selection = vec![r.clone()];
                } else if i == 0 {
                    w.show_comment(&c.id);
                }
            }
        }
        if let Some(m) = &c.suggests {
            ui.weak(format!("suggests {m}"));
        }
    });
    for r in &c.replies {
        ui.horizontal_wrapped(|ui| {
            ui.strong(&r.by);
            ui.add(egui::Label::new(&r.text).wrap());
        });
    }
    if let Some((who, note)) = &c.settled {
        let verdict = c
            .verdict
            .as_deref()
            .map_or(String::new(), |v| format!(" ({v})"));
        ui.weak(format!("{} by {who}{verdict}: {note}", c.status));
    }
    actions(ui, w, c, me);
}

fn actions(ui: &mut egui::Ui, w: &mut Window, c: &Comment, me: &str) {
    let id = c.id.clone();
    let mut reply = w.comments.replying.get(&id).cloned().unwrap_or_default();
    ui.horizontal(|ui| {
        ui.add(
            egui::TextEdit::singleline(&mut reply)
                .id(egui::Id::unique(("comment reply", &id)))
                .hint_text("Reply")
                .desired_width(ui.available_width() - 60.0),
        );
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
    w.comments.replying.insert(id.clone(), reply);
    let mut note = w.comments.noting.get(&id).cloned().unwrap_or_default();
    ui.horizontal_wrapped(|ui| {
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
                if ui
                    .add_enabled(!note.trim().is_empty(), egui::Button::new("Confirm"))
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
            if c.suggests.is_some()
                && ui
                    .add_enabled(!c.stale && !theirs, egui::Button::new("Apply"))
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
