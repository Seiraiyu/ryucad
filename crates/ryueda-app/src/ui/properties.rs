//! The Properties tile (design 1835, phase 7): what is selected under its
//! icon and name, its values, and a list each of its pins, its members and
//! what names it. Only the rows in view are drawn (#2610).

use crate::core::window::Window;
use crate::ui::rows::Heights;
use eframe::egui;
use ryu_app::icon::{self, Icon};
use ryu_app::panel::table::{Cell, Column, Kept, Kind, Line, Table};
use ryu_app::panel::{self, Pairs};

/// What the tile keeps between frames.
#[derive(Default)]
pub struct Lines {
    values: Heights,
    pins: Kept<u64>,
    members: Kept<u64>,
    naming: Heights,
    comments: Heights,
    changes: Heights,
}

/// The site a datasheet's address is on.
fn site(url: &str) -> &str {
    let rest = url.split_once("://").map_or(url, |(_, r)| r);
    let host = rest.split(['/', '?', '#']).next().unwrap_or(rest);
    host.strip_prefix("www.").unwrap_or(host)
}

/// `n` texts under each other, each on as many lines as it needs.
fn texts(ui: &mut egui::Ui, kept: &mut Heights, n: usize, text: impl Fn(usize) -> String) {
    panel::section(ui, |ui| {
        kept.show(ui, n, |ui, k| {
            ui.add(egui::Label::new(text(k)).wrap());
        });
    });
}

pub fn show(ui: &mut egui::Ui, w: &mut Window, kept: &mut Lines, copy: &mut Option<String>) {
    let stamp = w.props.stamp();
    let Some(p) = w.props.as_ref() else {
        panel::empty(
            ui,
            Icon::SELECTION,
            "Nothing selected",
            "Click a part, pin, net or region.",
            None,
            |_| {},
        );
        return;
    };
    // A name people read heads it, its reference under it (#1218), after
    // the icon of what it is.
    let title = p.title.as_deref().unwrap_or(&p.reference);
    panel::strip(ui, p.icon(), title, "");
    panel::section(ui, |ui| {
        ui.horizontal(|ui| {
            // The icon keeps its place where the reference is long.
            let room =
                ui.available_width() - icon::button_size(14.0).x - ui.spacing().item_spacing.x;
            ui.scope(|ui| {
                ui.set_max_width(room.max(0.0));
                let text = egui::RichText::new(&p.reference).monospace().size(12.0);
                ui.add(egui::Label::new(text).wrap());
            });
            let name = "Copy reference";
            if icon::button(ui, Icon::COPY, 14.0, name, name, false, Ok(())).clicked() {
                *copy = Some(p.reference.clone());
            }
        });
        let pairs = Pairs::new(ui);
        kept.values.show(ui, p.rows.len(), |ui, k| {
            let (label, value) = &p.rows[k];
            pairs.text(ui, label, value);
        });
    });
    // A component's datasheets (ryueda 19.E): the maker's first, opened
    // in the browser.
    if !p.links.is_empty() {
        panel::strip(ui, None, "Datasheets", &p.links.len().to_string());
        panel::section(ui, |ui| {
            for (title, url) in &p.links {
                ui.horizontal(|ui| {
                    let r = ui.button(title.as_str());
                    if r.on_hover_text(url).clicked() {
                        ui.ctx().open_url(egui::OpenUrl::new_tab(url));
                    }
                    let ink = ui.visuals().weak_text_color();
                    icon::show(ui, Icon::ARROW_SQUARE_OUT, 14.0, icon::Ink::Flat(ink));
                    ui.add(egui::Label::new(egui::RichText::new(site(url)).weak()).truncate());
                });
            }
        });
    }
    if !p.pins.is_empty() {
        panel::strip(ui, None, "Pins", &p.pins.len().to_string());
        kept.pins.keep(stamp, || {
            (p.pins.iter())
                .map(|(pin, net)| Line {
                    said: Some(match net.is_empty() {
                        true => pin.clone(),
                        false => format!("{pin} → {net}"),
                    }),
                    ..Line::new([pin.as_str(), net.as_str()])
                })
                .collect()
        });
        let columns = [
            Column::new("Pin", Kind::Text),
            Column::new("Net", Kind::Name),
        ];
        Table::new("pins", &columns).show(ui, &mut kept.pins);
    }
    // A harness's members (plan 18.C): selecting one lights every line
    // and connector carrying it, and its net.
    let mut member = None;
    if !p.members.is_empty() {
        panel::strip(ui, None, "Members", &p.members.len().to_string());
        kept.members.keep(stamp, || {
            (p.members.iter())
                .map(|(name, _)| Line::new([Cell::from(name.as_str())]))
                .collect()
        });
        let columns = [Column::new("Member", Kind::Name)];
        let on = (p.members.iter()).position(|(_, r)| w.selection.contains(r));
        let seen = Table::new("members", &columns)
            .pick(on)
            .show(ui, &mut kept.members);
        member = seen.picked.map(|k| p.members[k].1.clone());
    }
    if !p.naming.is_empty() {
        let count = p.naming.len().to_string();
        panel::strip(ui, None, "Instructions naming it", &count);
        texts(ui, &mut kept.naming, p.naming.len(), |k| {
            p.naming[k].clone()
        });
    }
    // Open assumptions and comments on it (ryueda 19.A).
    let assumed = w.comments.assumed(&p.reference);
    let commented = w.comments.on_reference(&p.reference);
    let n = assumed.len() + commented.len();
    if n > 0 {
        panel::strip(ui, None, "Comments and assumptions", &n.to_string());
        panel::section(ui, |ui| {
            kept.comments.show(ui, n, |ui, k| {
                let Some((text, confirm, field)) = assumed.get(k) else {
                    let (n, text) = &commented[k - assumed.len()];
                    ui.add(egui::Label::new(format!("#{n} {text}")).wrap());
                    return;
                };
                let what = field.as_deref().map_or(String::new(), |f| format!("{f}: "));
                let words = egui::RichText::new(format!("? {what}{text} (unconfirmed)"))
                    .color(ui.visuals().warn_fg_color);
                ui.add(egui::Label::new(words).wrap())
                    .on_hover_text(format!("Would be confirmed by: {confirm}"));
            });
        });
    }
    if let Some(c) = w.changes.as_ref() {
        let lines = c.lines_of(&p.reference);
        if !lines.is_empty() {
            panel::strip(ui, None, &format!("Changes since {}", c.rev), "");
            texts(ui, &mut kept.changes, lines.len(), |k| lines[k].clone());
        }
    }
    if let Some(r) = member {
        w.pick(Some(r), false);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui_kittest::Harness;
    use egui_kittest::kittest::Queryable;

    /// #2610: a net with thousands of pins, values and members draws those
    /// in view; a member picked is what is selected.
    #[test]
    fn thousands_of_pins_and_values_draw_those_in_view_and_a_member_is_picked() {
        let many = |a: &str, b: &str| -> Vec<(String, String)> {
            (0..5_000)
                .map(|k| (format!("{a}{k}"), format!("{b}{k}")))
                .collect()
        };
        let mut p = crate::core::lists::Properties::new("top/n1");
        p.members = many("M", "top/m");
        p.rows = many("Row ", "value ");
        p.pins = many("U1.", "");
        p.naming = (0..5_000).map(|k| format!("text {k}")).collect();
        let mut w = Window::for_test_as("me");
        w.props = Some(p).into();
        let mut h = Harness::builder()
            .with_size(egui::vec2(300.0, 400.0))
            .with_context_setup(ryu_app::fonts::install)
            .build_ui_state(
                |ui, (w, kept): &mut (Window, Lines)| {
                    egui::ScrollArea::vertical()
                        .show(ui, |ui| panel::stack(ui, |ui| show(ui, w, kept, &mut None)));
                },
                (w, Lines::default()),
            );
        h.run_steps(6);
        let drawn = |h: &Harness<'_, (Window, Lines)>, part: &str| {
            h.query_all_by_label_contains(part).count()
        };
        let rows = drawn(&h, "Row ");
        assert!((3..60).contains(&rows), "{rows} values drawn");
        assert_eq!(drawn(&h, "text "), 0, "the last section is out of view");
        // Only members, so they are in view.
        let p = &mut h.state_mut().0.props;
        let p = (**p).as_mut().unwrap();
        (p.rows, p.pins) = (Vec::new(), Vec::new());
        h.run_steps(4);
        let members = h.query_all_by_label("M3").count();
        assert_eq!(members, 1);
        assert_eq!(drawn(&h, "M4999"), 0);
        h.get_by_label("M3").click();
        h.run_steps(2);
        assert_eq!(h.state().0.selection, ["top/m3"]);
    }
}
