//! The strip over the model (#2403): `core::workspace::opening` works out
//! its words, `ryu_app::panel::path` draws them, and what is pressed opens
//! here.

use crate::core::command;
use crate::core::workspace::Workspace;
use crate::core::workspace::opening::{Step, Strip, StripKey};
use crate::ui::commands::Shown;
use crate::ui::icon::Icon;
use crate::ui::style;
use eframe::egui;
use ryu_app::panel::path::{Before, Chosen, Here, Notice, Path, Step as Drawn, show};

/// The strip's words, kept until what they come from moves.
#[derive(Debug, Default)]
pub struct Kept(Option<(StripKey, Strip)>);

impl Kept {
    fn of(&mut self, ws: &Workspace) -> &Strip {
        let key = ws.strip_key();
        if self.0.as_ref().is_none_or(|(k, _)| *k != key) {
            self.0 = Some((key, ws.strip()));
        }
        let (_, strip) = self.0.as_ref().expect("just made");
        debug_assert_eq!(*strip, ws.strip(), "it changed without its key");
        strip
    }
}

fn icon(assembly: bool) -> Icon {
    match assembly {
        true => Icon::ASSEMBLY,
        false => Icon::PART,
    }
}

/// Draws the strip across `ui`'s top, and opens what is pressed in it.
pub fn strip(ui: &mut egui::Ui, ws: &mut Workspace, commands: &Shown, kept: &mut Kept) {
    let s = kept.of(ws);
    if s.name == crate::core::model::WHOLE_PROJECT && ws.model.listed.is_empty() {
        // Not loaded yet, or a project with nothing in it: its place is
        // kept, so the model doesn't jump.
        let empty = Path {
            whole: true,
            ..Path::default()
        };
        show(ui, &empty);
        return;
    }
    let lists: Vec<Vec<&str>> = (s.steps.iter())
        .map(|s| match s {
            Step::Go { .. } => Vec::new(),
            Step::Pick { from, .. } => from.iter().map(String::as_str).collect(),
        })
        .collect();
    let steps: Vec<Drawn> = (s.steps.iter().zip(&lists))
        .map(|(s, from)| match s {
            Step::Go { part, assembly } => Drawn::Go {
                icon: Some(icon(*assembly)),
                name: part,
            },
            Step::Pick { label, .. } => Drawn::Pick { label, from },
        })
        .collect();
    let recent: Vec<Before> = (s.recent.iter())
        .map(|b| Before {
            icon: None,
            name: &b.name,
            note: &b.note,
        })
        .collect();
    let told = ws.opening.told.clone();
    let lost = ws
        .lost
        .then_some("The daemon is gone: nothing opens until it is back.");
    let refused = lost.or(command::mode_allows("view.show", &commands.state).err());
    let path = Path {
        steps: &steps,
        here: Here {
            icon: s.assembly.map(icon),
            name: &s.name,
            note: &s.note,
        },
        back: s.back.as_deref(),
        recent: &recent,
        whole: s.whole,
        notice: told.as_ref().map(|t| Notice {
            colour: style::color32(style::participant(&t.by)),
            who: &t.name,
            did: "opened this",
            back: s.back.as_deref(),
        }),
        refused,
    };
    let Some(chosen) = show(ui, &path) else {
        return;
    };
    match chosen {
        Chosen::Back | Chosen::NoticeBack => ws.go_back(),
        Chosen::Recent(i) => ws.open_recent(i),
        Chosen::Whole => ws.open_part(None, None),
        Chosen::Step(i) => ws.open_step(&s.clone(), i, 0),
        Chosen::Pick(i, k) => ws.open_step(&s.clone(), i, k),
        Chosen::NoticeClose => ws.close_told(),
    }
}
