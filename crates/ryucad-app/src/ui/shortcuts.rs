//! The Shortcuts tile (design 199, Help menu > Keyboard shortcuts): every
//! command by category with its keys, a search, each command's keys
//! rebound by pressing a chord, and Reset per command and for all. A
//! chord another command has where their scopes meet is refused before
//! anything is written, naming that command. What it writes is the
//! `ui.keys` preference, through `config.set`.

use crate::core::command::{self, Category, Scope};
use crate::core::keys::{Chord, Keymap};
use crate::ui::app::Opened;
use crate::ui::commands::keys_text;
use crate::ui::form;
use crate::ui::icon::Icon;
use eframe::egui;
use ryu_app::panel;
use ryu_app::panel::table::{Action, Cell, Column, Kept, Kind, Line, Table, Tone};
use serde_json::json;
use std::collections::BTreeMap;

/// Each group's lines, by its title.
pub type Lines = BTreeMap<&'static str, Kept<Vec<Line>>>;

/// The tile's own state.
#[derive(Clone, Debug, Default)]
pub struct Shortcuts {
    pub search: String,
    /// The command whose next chord is being pressed.
    pub capturing: Option<&'static str>,
    /// Why the last chord pressed was refused.
    pub refused: Option<String>,
}

/// Whether a command matches the search, by title, id or keys' text.
fn matches(search: &str, c: &command::Command, keys: &str) -> bool {
    let s = search.trim().to_lowercase();
    s.is_empty()
        || c.title.to_lowercase().contains(&s)
        || c.id.contains(&s)
        || keys.to_lowercase().contains(&s)
}

/// What the press of `key` with `modifiers` does while `id` waits for
/// its chord: Esc cancels, Backspace unbinds, anything else binds that
/// chord or is refused.
fn pressed(
    o: &mut Opened,
    ctx: &egui::Context,
    id: &'static str,
    key: egui::Key,
    m: egui::Modifiers,
) {
    let s = &mut o.shortcuts;
    if key == egui::Key::Escape && !m.any() {
        s.capturing = None;
        return;
    }
    let mac = crate::ui::commands::mac(ctx);
    let chords = if key == egui::Key::Backspace && !m.any() {
        Vec::new()
    } else {
        vec![Chord::pressed(key, m, mac)]
    };
    // A chord the daemon wouldn't take is never sent: the tile says so
    // and keeps waiting.
    if let Some(c) = chords.iter().find(|c| !ryucad::config::chord_ok(&c.text())) {
        o.shortcuts.refused = Some(format!(
            "{} can't be bound. Choose another chord.",
            c.text()
        ));
        return;
    }
    match o.keymap.rebind(id, &chords, mac) {
        Ok(keys) => {
            o.ws.set_config("ui.keys", keys);
            o.shortcuts.capturing = None;
            o.shortcuts.refused = None;
        }
        Err(c) => {
            let title = command::get(c.with).map_or(c.with, |x| x.title);
            let text = ctx.format_shortcut(&c.chord.shortcut(mac));
            o.shortcuts.refused = Some(format!(
                "{text} is already {title} ({}). Choose another chord, or unbind that one first.",
                c.with
            ));
        }
    }
}

/// The tile.
pub fn show(ui: &mut egui::Ui, o: &mut Opened) {
    // A chord pressed for the command waiting for one.
    if let Some(id) = o.shortcuts.capturing {
        // Past the modifiers' own presses (#385).
        let press = ui.input(|i| crate::core::keys::captured(&i.events));
        if let Some((key, m)) = press {
            pressed(o, ui.ctx(), id, key, m);
        }
    }
    header(ui, o);
    let mut kept = std::mem::take(&mut o.kept.shortcuts);
    let asked = egui::ScrollArea::vertical()
        .auto_shrink(false)
        .show(ui, |ui| groups(ui, &o.keymap, &o.shortcuts, &mut kept))
        .inner;
    o.kept.shortcuts = kept;
    match asked {
        Some(Asked::Capture(id)) => {
            o.shortcuts.capturing = Some(id);
            o.shortcuts.refused = None;
        }
        Some(Asked::Reset(id)) => {
            let keys = o.keymap.reset(id);
            o.ws.set_config("ui.keys", keys);
        }
        None => {}
    }
}

/// The search, Reset all, and which navigation keys there are.
fn header(ui: &mut egui::Ui, o: &mut Opened) {
    let style = (o.ws.session.settings)
        .text("ui.navigation", "ryucad")
        .to_owned();
    let any = o.keymap.all().any(|(id, _)| o.keymap.overridden(id));
    let controls = |ui: &mut egui::Ui| {
        let search = egui::TextEdit::singleline(&mut o.shortcuts.search)
            .hint_text("Search commands or keys")
            .desired_width(240.0);
        let r = ui.add(search);
        r.widget_info(|| {
            egui::WidgetInfo::labeled(egui::Role::SearchInput, true, "Search shortcuts")
        });
        let all = ui.add_enabled(any, egui::Button::new("Reset all"));
        let all = all.on_disabled_hover_text("Every command has its usual keys");
        if all.clicked() {
            o.ws.set_config("ui.keys", json!({}));
            o.shortcuts.refused = None;
        }
        ui.weak(format!(
            "Navigation keys follow {style} (Preferences › Navigation)"
        ));
    };
    panel::section(ui, |ui| ui.horizontal_wrapped(controls));
}

/// What was pressed in the tables.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Asked {
    /// The next chord pressed is this command's.
    Capture(&'static str),
    Reset(&'static str),
}

/// Every group the search leaves something of.
fn groups(
    ui: &mut egui::Ui,
    keymap: &Keymap,
    state: &Shortcuts,
    kept: &mut Lines,
) -> Option<Asked> {
    let of = |keep: &dyn Fn(&command::Command) -> bool| -> Vec<&'static command::Command> {
        command::COMMANDS.iter().filter(|c| keep(c)).collect()
    };
    let list = (Category::ALL.iter())
        .map(|cat| {
            let here = of(&|c| {
                c.category == *cat && c.scope == Scope::Window && c.kind != command::Kind::Choices
            });
            (cat.title(), here)
        })
        .chain([(Scope::Viewport.title(), of(&|c| c.scope == Scope::Viewport))]);
    let mut asked = None;
    for (title, commands) in list {
        let rows: Vec<Row> = (commands.into_iter())
            .map(|c| (c, keys_text(ui.ctx(), keymap, c.id).unwrap_or_default()))
            .filter(|(c, k)| matches(&state.search, c, k))
            .collect();
        if rows.is_empty() {
            continue;
        }
        let kept = kept.entry(title).or_default();
        asked = group(ui, title, &rows, keymap, state, kept).or(asked);
    }
    asked
}

/// A command and its keys' text.
type Row = (&'static command::Command, String);

/// One group: its commands, their keys as buttons, and an arrow that puts
/// a changed one's usual keys back.
fn group(
    ui: &mut egui::Ui,
    title: &str,
    rows: &[Row],
    keymap: &Keymap,
    state: &Shortcuts,
    kept: &mut Kept<Vec<Line>>,
) -> Option<Asked> {
    panel::strip(ui, None, title, &rows.len().to_string());
    let waiting = (rows.iter()).position(|(c, _)| state.capturing == Some(c.id));
    let text = |k: usize| match (waiting == Some(k), rows[k].1.as_str()) {
        (true, _) => "Press the keys…".to_owned(),
        (_, "") => "none".to_owned(),
        (_, keys) => keys.to_owned(),
    };
    let lines: Vec<Line> = (rows.iter())
        .map(|(c, keys)| {
            let id = Cell::from(c.id).mono().tone(Tone::Weak);
            Line::new([Cell::from(c.title), id, Cell::from(keys.as_str())])
        })
        .collect();
    kept.keep(lines.clone(), || lines.clone());
    let font = egui::FontId::monospace(12.0);
    let wide = (0..rows.len())
        .map(|k| {
            let ink = egui::Color32::PLACEHOLDER;
            let g = ui.painter().layout_no_wrap(text(k), font.clone(), ink);
            g.size().x + 2.0 * ui.spacing().button_padding.x
        })
        .fold(130.0, f32::max);
    let columns = [
        Column::new("Command", Kind::Name),
        Column::new("Name in settings", Kind::Text),
        Column::new("Keys", Kind::Field(wide.ceil())),
    ];
    let mut capture = None;
    let mut fields = |ui: &mut egui::Ui, k: usize, _: usize| {
        let label = egui::RichText::new(text(k)).font(font.clone());
        let r = ui.add(ryu_app::buttons::main(waiting == Some(k), label).small());
        let name = format!("Keys of {}", rows[k].0.title);
        r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &name));
        if r.on_hover_text("Press to give it other keys").clicked() {
            capture = Some(Asked::Capture(rows[k].0.id));
        }
    };
    let name = |k: usize| format!("Reset the keys of {}", rows[k].0.title);
    let actions = [Action {
        icon: Icon::ARROW_COUNTER_CLOCKWISE,
        name: &name,
        note: "",
    }];
    let acts = |k: usize, _: usize| {
        let changed = keymap.overridden(rows[k].0.id);
        changed.then_some(Icon::ARROW_COUNTER_CLOCKWISE).into()
    };
    let seen = Table::new(title, &columns)
        .chosen(waiting)
        .actions(&actions)
        .acts(&acts)
        .fields(&mut fields)
        .show(ui, kept);
    if waiting.is_some() {
        let refused = state.refused.iter().map(|why| (Tone::Bad, why.clone()));
        let hint = (Tone::Weak, "Esc cancels, Backspace clears it.".to_owned());
        form::words(ui, &refused.chain([hint]).collect::<Vec<_>>());
    }
    (seen.action.map(|(k, _)| Asked::Reset(rows[k].0.id))).or(capture)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_search_reads_titles_ids_and_keys() {
        let fit = command::get("view.fit").unwrap();
        assert!(matches("zoom", fit, "F"));
        assert!(matches("view.fit", fit, "F"));
        assert!(matches("", fit, ""));
        assert!(matches(
            "ctrl+k",
            command::get("edit.undo").unwrap(),
            "Ctrl+K"
        ));
        assert!(!matches("undo", fit, "F"));
    }

    #[test]
    fn a_refused_chord_says_why_under_its_group_and_only_a_changed_row_resets() {
        use egui_kittest::Harness;
        use egui_kittest::kittest::Queryable;
        let changed = json!({"view.xray": ["Q"]});
        let keymap = Keymap::new(crate::core::nav::Navigation::default(), &changed);
        let state = Shortcuts {
            capturing: Some("measure.tool"),
            refused: Some("G is already taken".into()),
            ..Shortcuts::default()
        };
        let mut h = Harness::builder()
            .with_size([620.0, 4000.0])
            .with_context_setup(crate::ui::fonts::install)
            .build_ui_state(
                |ui, (keymap, state, kept, asked): &mut (Keymap, Shortcuts, Lines, _)| {
                    let now = panel::stack(ui, |ui| groups(ui, keymap, state, kept));
                    *asked = now.or(*asked);
                },
                (keymap, state, Lines::default(), None),
            );
        h.run();
        let why = h.get_by_label("G is already taken").rect();
        let row = h.get_by_label("Keys of Measure").rect();
        assert!(why.top() > row.bottom());
        h.get_by_label("Esc cancels, Backspace clears it.");
        assert_eq!(
            h.query_all_by_label_contains("Reset the keys of").count(),
            1
        );
        h.get_by_label("Reset the keys of X-ray").click();
        h.run();
        assert_eq!(h.state().3, Some(Asked::Reset("view.xray")));
        // Another command chosen: the reason goes with the one it was about.
        h.state_mut().1 = Shortcuts::default();
        h.run();
        assert!(h.query_by_label("G is already taken").is_none());
        h.get_by_label("Keys of X-ray").click();
        h.run();
        assert_eq!(h.state().3, Some(Asked::Capture("view.xray")));
    }
}
