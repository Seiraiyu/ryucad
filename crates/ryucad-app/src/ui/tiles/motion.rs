//! The Motion tile (`motion.edit`, design 529): the shown assembly's
//! motions, one chosen to show; how far through it is, with Play and Pause
//! (back and forth) and the last sweep's marks on the slider (red at
//! colliding steps, grey at blocked ones, a line at the refined contact);
//! each drive's range and its value there, and the steps, edited through
//! `motion.save` where the mode allows; and what the last sweep found
//! colliding, each lit up when pointed at and jumped to by its eye.
//! Creating drives is an agent's work.

use crate::core::motion::{Editing, Entry, Motions, Range, Sweep, drive_name};
use crate::core::workspace::Workspace;
use crate::ui::icon::Icon;
use crate::ui::modes::{allowed, gated};
use crate::ui::view::View;
use eframe::egui;
use ryu_app::buttons;
use ryu_app::panel::table::{Action, Cell, Column, Kept, Kind, Line, Table, Tone};
use ryu_app::panel::{self, Ends, Item, Mark, Pairs};
use std::time::Instant;

/// The two tables' lines, kept while what they are made from stays the
/// same.
#[derive(Debug, Default)]
pub struct Lines {
    /// Under the listing's counter, the motion, the frame it is at, and
    /// whether its ranges are fields.
    drives: Kept<(u64, String, Option<usize>, bool)>,
    /// Under the sweep's counter and whether it is out of date.
    collisions: Kept<(u64, bool)>,
}

/// Draws the tile.
pub fn motion(ui: &mut egui::Ui, ws: &mut Workspace, view: &mut View, kept: &mut Lines) {
    // The shown motion's assembly, else the shown one: never one the
    // window stopped showing (#1027).
    let Some(part) = ws
        .assembly
        .motions
        .shown
        .as_ref()
        .map(|s| s.part.clone())
        .or_else(|| ws.shown_assembly())
    else {
        let how = "Open an assembly to play its motions (View > Open).";
        panel::empty(
            ui,
            Icon::ARROWS_LEFT_RIGHT,
            "No assembly shown",
            how,
            None,
            |_| {},
        );
        return;
    };
    if ws.assembly.motions.part.as_deref() != Some(part.as_str()) {
        ws.assembly.motions.part = Some(part.clone());
        ws.read_motions();
    }
    panel::strip(ui, None, "Motions", &part);
    let motions = &ws.assembly.motions;
    let list = &motions.list;
    let shown = motions.current(&part).map(|e| e.id.clone());
    let chosen = panel::section(ui, |ui| {
        if list.is_empty() {
            ui.weak("None yet: an agent saves motions (ryucad motion save).");
        }
        panel::choice(
            ui,
            list.iter().map(|e| Item {
                name: &e.id,
                on: shown.as_deref() == Some(e.id.as_str()),
                refused: e.error.as_deref(),
            }),
        )
        .map(|k| list[k].id.clone())
    });
    if let Some(id) = chosen {
        ws.show_motion(Some(&id), Some(0.0), Some(false), false);
    }
    let Some(entry) = ws.assembly.motions.current(&part).cloned() else {
        return;
    };
    // One time for the whole tile, so the frame it names is the one its
    // values are at.
    let now = Instant::now();
    position(ui, ws, &entry.id, now);
    drives(ui, ws, &entry, now, &mut kept.drives);
    collisions(ui, ws, view, &entry.id, &mut kept.collisions);
}

/// The last sweep, when it is of motion `id`.
fn swept<'a>(m: &'a Motions, id: &str) -> Option<&'a Sweep> {
    m.sweep.as_ref().filter(|w| w.motion == id)
}

/// How far through it is, Play, and Stop showing.
fn position(ui: &mut egui::Ui, ws: &mut Workspace, id: &str, now: Instant) {
    let m = &ws.assembly.motions;
    let mut f = m.fraction(now).unwrap_or(0.0);
    let playing = m.playing();
    let at = m.frame(now);
    let ready = at.is_some();
    let blocked = at.is_some_and(|(_, x)| !x.holds);
    let count = m.frames.as_ref().map_or(0, |x| x.frames.len());
    let title = at.map_or(String::new(), |(k, _)| {
        format!("frame {} of {count}", k + 1)
    });
    let marks: Vec<Mark> = swept(m, id)
        .filter(|w| !w.stale)
        .map(|w| w.marks().into_iter().map(|x| mark(ui, x)).collect())
        .unwrap_or_default();
    panel::strip(ui, None, "Position", &title);
    panel::section(ui, |ui| {
        let value = format!("{:.0}%", f * 100.0);
        let ends = Ends {
            from: "Start",
            to: "End",
            value: &value,
            spoken: "motion fraction",
            marks: &marks,
        };
        let r = panel::slider(ui, &mut f, ends);
        if r.changed() {
            ws.slide_motion(f);
        }
        // Written when let go, or at once when typed.
        if r.drag_stopped() || (r.changed() && !r.dragged()) {
            ws.show_motion(None, Some(f), Some(false), false);
        }
        ui.horizontal_wrapped(|ui| {
            let b = buttons::main(true, if playing { "Pause" } else { "Play" });
            let what = "Play it back and forth, or stop where it is";
            if ui.add(b).on_hover_text(what).clicked() {
                ws.play_motion(!playing);
            }
            if ui.button("Stop showing").clicked() {
                ws.show_motion(None, None, None, true);
            }
            if blocked {
                let why = "The mates can't follow the drives to here: drawn where they last could.";
                ui.colored_label(ui.visuals().warn_fg_color, "blocked")
                    .on_hover_text(why);
            }
            if !ready {
                ui.spinner();
            }
        });
    });
}

/// A sweep's mark as the slider paints it.
fn mark(ui: &egui::Ui, m: crate::core::motion::Mark) -> Mark {
    use crate::core::motion::Mark as M;
    let v = ui.visuals();
    let (at, colour, width) = match m {
        M::Contact(t) => (t, v.strong_text_color(), 2.0),
        M::Collision(t) => (t, v.error_fg_color, 1.5),
        M::Blocked(t) => (t, v.weak_text_color(), 1.5),
    };
    Mark { at, colour, width }
}

/// Each drive's range and where it is now, and the steps: fields where
/// the mode allows, else what the file says.
fn drives(
    ui: &mut egui::Ui,
    ws: &mut Workspace,
    entry: &Entry,
    now: Instant,
    kept: &mut Kept<(u64, String, Option<usize>, bool)>,
) {
    let gate = ws.control("motion.save");
    let edits = allowed(&gate);
    let m = &ws.assembly.motions;
    let at = m.frame(now);
    let key = (m.rev, entry.id.clone(), at.map(|(k, _)| k), edits);
    kept.keep(key, || {
        let value = |r: &Range| at.and_then(|(_, f)| r.now(&entry.drives, f));
        lines(entry, value, edits)
    });
    panel::strip(ui, None, "Drives", "");
    // The fields give a narrow panel's room to the drive's name.
    let wide = ((ui.available_width() - 190.0) / 2.0).clamp(50.0, 70.0);
    let kind = if edits {
        Kind::Field(wide)
    } else {
        Kind::Number
    };
    let columns = [
        Column::new("Drive", Kind::Name),
        Column::new("From", kind),
        Column::new("To", kind),
        Column::new("Now", Kind::Number),
    ];
    let table = Table::new("drives", &columns);
    if !edits {
        table.show(ui, kept);
        panel::section(ui, |ui| {
            Pairs::new(ui).text(ui, "Steps", &entry.steps.to_string());
        });
    } else {
        let Editing { ranges, steps, .. } = ws.assembly.motions.edit(entry);
        table
            .fields(&mut |ui, k, c| {
                let Range {
                    drive,
                    key,
                    from,
                    to,
                } = &mut ranges[k];
                let (text, end) = if c == 1 { (from, "from") } else { (to, "to") };
                let edit = egui::TextEdit::singleline(text).margin(egui::Margin::symmetric(4, 2));
                let r = ui.add(edit.desired_width(f32::INFINITY));
                r.widget_info(|| {
                    let said = format!("drive {} {key} {end}", *drive + 1);
                    egui::WidgetInfo::labeled(egui::Role::TextInput, true, said)
                });
            })
            .show(ui, kept);
        panel::section(ui, |ui| {
            Pairs::new(ui).field(ui, "Steps", false, |ui| {
                let r = ui.add(egui::TextEdit::singleline(steps).desired_width(66.0));
                r.widget_info(|| {
                    egui::WidgetInfo::labeled(egui::Role::TextInput, true, "motion steps")
                });
                r
            });
        });
    }
    if !entry.warnings.is_empty() {
        panel::section(ui, |ui| {
            for w in &entry.warnings {
                ui.colored_label(ui.visuals().warn_fg_color, w);
            }
        });
    }
    if edits {
        panel::buttons(ui, |ui| {
            if gated(ui, &gate, egui::Button::new("Save motion"))
                .on_hover_text("Write the ranges and steps (motion.save)")
                .clicked()
            {
                ws.save_motion();
            }
        });
    }
}

/// What the last sweep found colliding, and Sweep.
fn collisions(
    ui: &mut egui::Ui,
    ws: &mut Workspace,
    view: &mut View,
    id: &str,
    kept: &mut Kept<(u64, bool)>,
) {
    let m = &ws.assembly.motions;
    let sweep = swept(m, id);
    let found = sweep.filter(|w| w.loaded && w.error.is_none());
    let count = found.map_or(String::new(), |w| w.pairs.len().to_string());
    panel::strip(ui, None, "Collisions", &count);
    let mut jump = None;
    if let Some(w) = found.filter(|w| !w.pairs.is_empty()) {
        let rev = m.sweeps;
        kept.keep((rev, w.stale), || pairs(w));
        let columns = [
            Column::new("Parts", Kind::Name),
            Column::new("At", Kind::Number),
        ];
        let actions = [Action {
            icon: Icon::EYE,
            name: &|k| format!("Show {} colliding", w.pairs[k].label(&w.part)),
            note: "",
        }];
        let seen = Table::new("collisions", &columns)
            .actions(&actions)
            .show(ui, kept);
        if let Some(k) = seen.pointed {
            let p = &w.pairs[k];
            let refs = || vec![p.a.clone(), p.b.clone()];
            (ws.hover).point(&ws.model, "motion", format!("{id}/{k}"), rev, refs);
        }
        jump = seen
            .action
            .map(|(k, _)| (w.pairs[k].t, w.pairs[k].faces.clone()));
    }
    let v = ui.visuals();
    let (plain, weak) = (v.text_color(), v.weak_text_color());
    let (bad, warn) = (v.error_fg_color, v.warn_fg_color);
    let said = match sweep {
        None => Some((weak, "Not swept yet.")),
        Some(w) if !w.loaded => {
            panel::section(ui, |ui| ui.spinner());
            None
        }
        Some(w) if w.stale => Some((warn, "The assembly changed since this sweep.")),
        Some(w) => match &w.error {
            Some(e) => Some((bad, e.as_str())),
            None if w.pairs.is_empty() => Some((plain, "Nothing collides along it.")),
            None => None,
        },
    };
    if let Some((colour, text)) = said {
        panel::section(ui, |ui| ui.colored_label(colour, text));
    }
    let again = sweep.is_some_and(|w| w.loaded);
    panel::buttons(ui, |ui| {
        let what = "Check interference at every step of it";
        if ui
            .button(if again { "Sweep again" } else { "Sweep" })
            .on_hover_text(what)
            .clicked()
        {
            ws.sweep_motion();
        }
    });
    if let Some((t, faces)) = jump {
        ws.jump_motion(t);
        view.fit_entities(ws, &faces);
    }
}

/// The drives' lines, `value` giving where each is now; in fields the
/// ranges are the caller's to draw.
fn lines(entry: &Entry, value: impl Fn(&Range) -> Option<String>, fields: bool) -> Vec<Line> {
    (crate::core::motion::ranges(&entry.drives).iter())
        .map(|r| {
            let (name, full) = drive_name(&entry.drives[r.drive]);
            let said = |s: &str| Cell::from(if fields { "" } else { s });
            Line::new([
                Cell::from(format!("{name}, {}", r.key)).full(format!("{full}, {}", r.key)),
                said(&r.from),
                said(&r.to),
                Cell::from(value(r).unwrap_or_default()),
            ])
        })
        .collect()
}

/// A sweep's collisions as lines, greyed once it is out of date.
fn pairs(w: &Sweep) -> Vec<Line> {
    (w.pairs.iter())
        .map(|p| {
            let mut l = Line::new([
                Cell::from(p.label(&w.part)),
                Cell::from(format!("{:.1}%", p.t * 100.0)).tone(Tone::Bad),
            ]);
            l.greyed = w.stale;
            l
        })
        .collect()
}
