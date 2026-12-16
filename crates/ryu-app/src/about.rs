//! Help › About, the same window in every ryu app (moved from ryucad-app's
//! `ui::help` by ryueda 19.B, #1578): a sentence on what the product is,
//! a grid of name–value lines (versions, the build, the adapter, where
//! things live), links to the docs and the release notes, and Copy,
//! which puts the lines on the clipboard for a bug report. Each app
//! passes its own lines.

use egui::{Context, Pos2};

/// What an About window says.
pub struct About<'a> {
    /// The window's title: `About ryueda`.
    pub title: &'a str,
    /// What the product is, one sentence.
    pub blurb: &'a str,
    /// Name–value lines, in order.
    pub lines: &'a [(String, String)],
    /// Links (what, URL), opened in the browser.
    pub links: &'a [(String, String)],
    /// The licences' small print, under the rest.
    pub note: Option<&'a str>,
}

/// The lines as text, `what: value` each, for a bug report.
pub fn text(lines: &[(String, String)]) -> String {
    lines
        .iter()
        .map(|(what, value)| format!("{what}: {value}"))
        .collect::<Vec<_>>()
        .join("\n")
}

/// The window, while `open`, first placed with its top centre at `at`.
pub fn show(ctx: &Context, open: &mut bool, at: Pos2, a: &About) {
    egui::Window::new(a.title)
        .open(open)
        .resizable(false)
        .collapsible(false)
        .pivot(egui::Align2::CENTER_TOP)
        .default_pos(at)
        .show(ctx, |ui| {
            ui.label(a.blurb);
            egui::Grid::new(("about", a.title))
                .num_columns(2)
                .show(ui, |ui| {
                    for (what, value) in a.lines {
                        ui.weak(what);
                        ui.monospace(value);
                        ui.end_row();
                    }
                });
            if !a.links.is_empty() {
                ui.horizontal_wrapped(|ui| {
                    for (what, url) in a.links {
                        ui.hyperlink_to(what, url);
                    }
                });
            }
            if ui
                .button("Copy")
                .on_hover_text("Copy these lines, for a bug report")
                .clicked()
            {
                ui.ctx().copy_text(text(a.lines));
            }
            if let Some(n) = a.note {
                ui.weak(n);
            }
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_lines_copy_as_what_and_value() {
        let lines = [
            ("ryueda".to_owned(), "0.4.0".to_owned()),
            ("Commit".to_owned(), "abc1234".to_owned()),
        ];
        assert_eq!(text(&lines), "ryueda: 0.4.0\nCommit: abc1234");
        assert_eq!(text(&[]), "");
    }
}
