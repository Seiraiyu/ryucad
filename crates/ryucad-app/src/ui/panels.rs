//! What the window draws outside its tiles (the People strip, the
//! compare bar, the status line) and what its tiles share.

use crate::core::model::Part;
use crate::core::workspace::Workspace;
use crate::ui::style;
use eframe::egui::{self, RichText};
use ryucad::live::Kind;

/// An error as one line for people.
pub fn message(e: &serde_json::Value) -> String {
    e["message"].as_str().unwrap_or("failed").to_owned()
}

/// Everyone attached, what they say they are doing, and "Follow" for
/// anyone with a camera.
pub fn people(ui: &mut egui::Ui, ws: &mut Workspace) {
    let me = ws.me().to_owned();
    let now = std::time::Instant::now();
    let lines: Vec<ryu_app::people::Line> = ws
        .session
        .people
        .all
        .values()
        .map(|p| ryu_app::people::Line {
            id: p.id.clone(),
            name: p.name.clone(),
            agent: p.kind == Kind::Agent,
            you: p.id == me,
            // A human's mode goes in their own label.
            mark: mode_mark(p.mode)
                .filter(|_| p.kind == Kind::Human)
                .map(str::to_owned),
            status: p.status.as_ref().map(|(text, _)| text.clone()),
            busy: ws.progress.of(&p.id, now).map(|r| r.short()),
            followable: p.camera.is_some(),
        })
        .collect();
    // Drawn in the toolbar's right-to-left run: the strip at the right,
    // then View > Follow agents' work, where the people are (#812). The
    // strip gets what the button leaves, its names cut short and the rest
    // clipped past that: given all of it, a longer name ("runneradmin",
    // Windows' runners') pushed the button left over the toolbar's last
    // one, Markup, which then took no clicks (#994).
    let follow =
        crate::ui::icon::button_size(crate::ui::toolbar::ICON).x + ui.spacing().item_spacing.x;
    let room = (ui.available_width() - follow).max(0.0);
    let mut region = ui.available_rect_before_wrap();
    region.min.x = region.max.x - room;
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(region).layout(*ui.layout()));
    child.set_clip_rect(region.intersect(ui.clip_rect()));
    let pressed = ryu_app::people::strip(&mut child, &lines, ws.session.following.as_deref());
    let used = child.min_rect().size().min(egui::vec2(room, f32::INFINITY));
    ui.allocate_exact_size(used, egui::Sense::hover());
    if let Some(f) = pressed {
        ws.follow(f);
    }
    // An icon, so the toolbar keeps its room at 1000 points.
    let on = ws.follows_work();
    let r = crate::ui::icon::button(
        ui,
        crate::ui::icon::Icon::ROBOT,
        crate::ui::toolbar::ICON,
        "Follow work",
        "Follow agents' work: keep what agents change in frame",
        on,
        Ok(()),
    );
    if r.clicked() {
        ws.set_config("view.follow_work", serde_json::json!(!on));
    }
}

/// A compare: its buttons, the revision, what differs and the colours that
/// say so; or, while one is typed (`typed`), the revision to compare
/// with.
pub fn compare_bar(ui: &mut egui::Ui, ws: &mut Workspace, typed: &mut Option<String>) {
    ui.horizontal_wrapped(|ui| {
        if let Some(text) = typed {
            ui.label("Compare with");
            let edit = egui::TextEdit::singleline(text)
                .hint_text("HEAD, a branch or a commit")
                .desired_width(180.0);
            let r = ui.add(edit);
            r.widget_info(|| {
                egui::WidgetInfo::labeled(egui::Role::TextInput, true, "revision to compare with")
            });
            let go = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            if (ui.button("Start comparing").clicked() || go) && !text.trim().is_empty() {
                ws.set_compare(Some(text.trim().to_owned()));
                *typed = None;
            } else if ui.button("Cancel").clicked() {
                *typed = None;
            }
            return;
        }
        let Some(c) = &ws.comparing.compare else {
            return;
        };
        let blink = ws.comparing.blink.clone();
        let named = c.named().to_owned();
        let commit = match (&c.swapped, c.commit.as_deref()) {
            (None, Some(c)) => format!(" ({})", &c[..c.len().min(10)]),
            _ => String::new(),
        };
        // The buttons come first: what follows them changes as the diff
        // comes and as sides are swapped, and before them it moved them
        // between a press and its release, losing the click (#2195).
        // Both sides, one alone, and the swap (B): the window's own view,
        // for a compare with a revision (not a draft's).
        use crate::core::compare::Front;
        let mut act: Option<u8> = None;
        if blink.of.is_some() {
            let only = |f: Front| blink.alone && blink.front == f;
            if ui.selectable_label(!blink.alone, "Both").clicked() {
                act = Some(0);
            }
            if ui
                .selectable_label(only(Front::Rev), format!("Only {named}"))
                .clicked()
            {
                act = Some(1);
            }
            if ui
                .selectable_label(only(Front::Working), "Only working")
                .clicked()
            {
                act = Some(2);
            }
            if ui
                .button("Swap")
                .on_hover_text("Swap compared sides (B)")
                .clicked()
            {
                act = Some(3);
            }
            ui.separator();
        }
        let stop = ui.button("Stop comparing").clicked();
        ui.separator();
        ui.label(blink.says(&named, &commit));
        ui.separator();
        match &c.error {
            Some(e) => {
                ui.colored_label(ui.visuals().error_fg_color, &e.message);
            }
            None if !c.loaded => {
                ui.spinner();
            }
            None => {
                let (added, removed, changed) = c.counts();
                for (n, what, colour) in [
                    (added, "added", style::NEW),
                    (removed, "removed", style::REMOVED),
                    (changed, "changed", style::CHANGED),
                ] {
                    let text = RichText::new(format!("{n} {what}")).color(style::color32(colour));
                    ui.label(text);
                }
            }
        }
        if stop {
            ws.set_compare(None);
        }
        match act {
            Some(0) => ws.compare_both(),
            Some(1) => ws.compare_only(Front::Rev),
            Some(2) => ws.compare_only(Front::Working),
            Some(3) => ws.swap_compare(),
            _ => {}
        }
    });
}

/// The status line, as `design/app/progress.html` and `feedback.html`
/// draw it: at the left the window's long request with its bar and
/// Cancel, else the latest failure's title (click for its card), else the
/// model's state; at the right what the window waits for, the merge, the
/// branch checked out (#671), the connection and the look. Returns
/// whether the branch was clicked: the caller lists the others, as File >
/// Switch branch… does.
pub fn status(ui: &mut egui::Ui, ws: &mut Workspace, view: &crate::ui::view::View) -> bool {
    let p = crate::ui::feedback::palette(ui, view);
    let mut switch = false;
    ui.horizontal(|ui| {
        let busy = crate::ui::feedback::progress(ui, ws, &p);
        if !busy {
            match ws.shown_error(std::time::Instant::now()) {
                Some(e) => {
                    let title = crate::ui::feedback::title(e.code);
                    let i = ws.errors.len() - 1;
                    ui.horizontal(|ui| {
                        crate::ui::icon::show(
                            ui,
                            crate::ui::icon::Icon::X_CIRCLE,
                            14.0,
                            crate::ui::style::rgb(p.danger),
                        );
                        let r = ui.add(
                            egui::Label::new(
                                egui::RichText::new(title).color(crate::ui::style::rgb(p.danger)),
                            )
                            .sense(egui::Sense::click()),
                        );
                        ui.weak("· click for details");
                        if r.clicked() {
                            ws.card = Some(i);
                        }
                    });
                }
                None => model_state(ui, ws),
            }
        }
        // Its own id, so a click on the branch holds while the left's widgets
        // come and go: the spinner of a request that starts or ends between
        // the press and the release (#2195).
        let right = egui::UiBuilder::new()
            .scope_id(egui::Id::unique("status: right"))
            .layout(egui::Layout::right_to_left(egui::Align::Center));
        ui.scope_builder(right, |ui| {
            ryu_app::status::look(ui, view.look, view.contrast);
            ryu_app::status::connection(ui, ws.lost, &ryucad::proto::VersionInfo::current().ryucad);
            // The branch checked out here (#671), its icon before it.
            if let Some(b) = ws.branches.status_text() {
                let r = ui
                    .add(egui::Label::new(b).sense(egui::Sense::click()))
                    .on_hover_text("The branch checked out here: click to switch");
                crate::ui::icon::show(
                    ui,
                    crate::ui::icon::Icon::GIT_BRANCH,
                    14.0,
                    ui.visuals().text_color(),
                );
                switch |= r.clicked();
            }
            crate::ui::feedback::waiting(ui, ws);
            if ws.model.xray {
                ui.weak("X-ray").on_hover_text(
                    "A click takes the nearest part inside a larger one. Click again for the next.",
                );
            }
            if crate::ui::platform::software() {
                ui.weak("Software rendering");
            }
            if let Some(m) = &ws.branches.merge {
                ui.colored_label(ui.visuals().warn_fg_color, m.summary());
            }
            // A motion playing, whoever started it, with a way to end it
            // (#1515): an agent's `--play` loops until stopped. Its own
            // scope, so Stop's id holds while the widgets before it come
            // and go (the waiting spinner).
            if ws.assembly.motions.playing() {
                let scope =
                    egui::UiBuilder::new().scope_id(egui::Id::unique("status: motion playing"));
                ui.scope_builder(scope, |ui| {
                    if ui
                        .small_button("Stop")
                        .on_hover_text("Stop playing: the motion stays shown where it is")
                        .clicked()
                    {
                        ws.play_motion(false);
                    }
                    let name = (ws.assembly.motions.shown.as_ref())
                        .map_or("a motion", |s| s.motion.as_str());
                    ui.weak(format!("Playing {name}"));
                });
            }
            if let Some(a) = ws.orbit_about() {
                ui.weak(crate::core::nav::about_text(a));
            }
            // What can't move, said before a drag or Move is tried (#731).
            let unmovable = (ws.session.mode != crate::core::modes::Mode::View
                && ws.assembly.mover.is_none())
            .then(|| crate::ui::commands::move_target(ws, view.chosen.as_ref()))
            .flatten()
            .and_then(Result::err)
            .map(|why| format!("Can't move: {why}"));
            if let Some(n) = ws.assembly.drag_note.clone().or(unmovable) {
                ui.colored_label(ui.visuals().warn_fg_color, n);
            }
        });
    });
    switch
}

/// The model's state, when nothing else holds the status line's left:
/// what agents are doing, the parts and features, what failed.
fn model_state(ui: &mut egui::Ui, ws: &Workspace) {
    let busy: Vec<String> = ws
        .session
        .people
        .others(ws.me())
        .filter_map(|p| p.status.as_ref().map(|(s, _)| format!("{}: {s}", p.name)))
        .collect();
    if !busy.is_empty() {
        ui.label(busy.join(" · "));
        ui.separator();
    }
    // Every part listed, loaded or not.
    let m = &ws.model;
    let loaded_failed = |p: &Part| p.features.iter().filter(|f| f.error.is_some()).count();
    let mut parts = m.parts.len();
    let mut features: usize = m.parts.values().map(|p| p.features.len()).sum();
    let mut failed: usize = m.parts.values().map(loaded_failed).sum();
    let unloaded = m.listed.iter().filter(|(id, _)| !m.parts.contains_key(*id));
    for (_, l) in unloaded {
        parts += 1;
        features += l.features;
        failed += l.failed.unwrap_or(0) as usize;
    }
    ui.label(format!("{parts} part(s), {features} feature(s)"));
    if failed > 0 {
        ui.colored_label(ui.visuals().error_fg_color, format!("{failed} failed"));
    }
    // Solids drawn with holes where faces wouldn't mesh (#2419).
    let missing = m.missing_faces();
    if let Some(text) = crate::core::tree::missing_status(&missing) {
        let r = ui.colored_label(ui.visuals().warn_fg_color, text);
        // A big import can have many: the tree marks each.
        const LISTED: usize = 20;
        r.on_hover_ui(|ui| {
            for (key, n) in missing.iter().take(LISTED) {
                ui.label(crate::core::tree::missing_status(&[(*key, *n)]).unwrap_or_default());
            }
            if missing.len() > LISTED {
                ui.label(format!("and {} more", missing.len() - LISTED));
            }
        });
    }
    if !ws.idle() {
        ui.spinner();
    }
}

/// How long ago `ms` (Unix milliseconds) was, for people.
pub fn ago(ms: u64) -> String {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64);
    let s = now.saturating_sub(ms) / 1000;
    match s {
        0..60 => format!("{s} s ago"),
        60..3600 => format!("{} min ago", s / 60),
        3600..86_400 => format!("{} h ago", s / 3600),
        _ => format!("{} d ago", s / 86_400),
    }
}

/// What the People strip says of a participant's mode: nothing in View.
pub fn mode_mark(mode: ryucad::live::Mode) -> Option<&'static str> {
    match mode {
        ryucad::live::Mode::View => None,
        ryucad::live::Mode::Annotate => Some("annotating"),
        ryucad::live::Mode::Edit => Some("editing directly"),
    }
}

#[cfg(test)]
mod mode_tests {
    use super::*;
    use ryucad::live::Mode;

    #[test]
    fn a_participant_s_mode_is_named_beside_them() {
        assert_eq!(mode_mark(Mode::View), None);
        assert_eq!(mode_mark(Mode::Annotate), Some("annotating"));
        assert_eq!(mode_mark(Mode::Edit), Some("editing directly"));
    }
}
