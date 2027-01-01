//! What the window opens and had open (#2403), a sub-state of the
//! window's workspace: every opening of the person's goes through
//! [`Workspace::open_part`], and the strip over the model is worked out here
//! ([`Workspace::strip`]) for `ui::path` to draw.

use super::*;
use crate::core::route::Above;
use crate::core::visited::{Visit, Visited};

/// What was opened, and what is on its way.
#[derive(Debug, Default)]
pub struct Opening {
    pub visited: Visited,
    /// The window's own opening, until its model shows.
    coming: Option<Coming>,
    /// Someone else opened what is open.
    pub told: Option<Told>,
    /// What this window's participant showed before the window came: no
    /// one has just opened it.
    pub(super) found: Option<String>,
    /// `part.uses` has been asked of this daemon.
    pub(super) asked_uses: bool,
    /// Bumped whenever anything here changes.
    pub generation: u64,
}

/// An opening the person asked for.
#[derive(Debug)]
struct Coming {
    part: Option<String>,
    came: Option<Vec<String>>,
    /// The camera to land on; framed without one.
    camera: Option<Camera>,
    back: bool,
}

/// Who else opened what is open: their name is kept, so that it is said
/// when they have left.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Told {
    /// Their participant's ID, empty when the session can't tell.
    pub by: String,
    pub name: String,
}

/// A step of the strip.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Step {
    Go { part: String, assembly: bool },
    Pick { label: String, from: Vec<String> },
}

/// Something in Recent.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Before {
    pub name: String,
    pub note: String,
}

/// The strip's words.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Strip {
    pub steps: Vec<Step>,
    pub name: String,
    /// Whether what is open is an assembly; `None` for several parts.
    pub assembly: Option<bool>,
    pub note: String,
    /// What Back goes to.
    pub back: Option<String>,
    pub recent: Vec<Before>,
    /// The whole project is open.
    pub whole: bool,
}

/// What nothing in the strip but its words is worked out again for while
/// it stays the same.
pub type StripKey = (u64, u64, [Option<String>; 2], bool);

fn named(part: Option<&str>) -> String {
    part.unwrap_or(crate::core::model::WHOLE_PROJECT).to_owned()
}

impl Workspace {
    /// Opens `part`, or the whole project, in this window, as the person
    /// asks: every way of opening something comes here. `came` is the way
    /// down to it, where the window knows it (a row or a body of an
    /// assembly, the strip itself).
    pub fn open_part(&mut self, part: Option<String>, came: Option<Vec<String>>) {
        self.go(Coming {
            part,
            came,
            camera: None,
            back: false,
        });
    }

    /// Goes back to what was open before, as it was looked at.
    pub fn go_back(&mut self) {
        let Some(v) = self.before().cloned() else {
            return;
        };
        self.go(Coming {
            part: v.part,
            came: v.came,
            camera: v.camera,
            back: true,
        });
    }

    /// Opens the `i`th of [`Strip::recent`], as it was looked at.
    pub fn open_recent(&mut self, i: usize) {
        let Some(v) = self.recent().get(i).map(|v| (*v).clone()) else {
            return;
        };
        self.go(Coming {
            part: v.part,
            came: v.came,
            camera: v.camera,
            back: false,
        });
    }

    fn go(&mut self, c: Coming) {
        let part = c.part.clone();
        self.opening.coming = Some(c);
        self.set_focus(part);
    }

    /// Puts the notice of someone else's opening away.
    pub fn close_told(&mut self) {
        self.opening.told = None;
        self.opening.generation += 1;
    }

    /// What Back goes to.
    pub fn before(&self) -> Option<&Visit> {
        self.opening.visited.before(|p| self.has(p))
    }

    /// What was open lately, without what is now.
    pub fn recent(&self) -> Vec<&Visit> {
        self.opening.visited.recent(|p| self.has(p))
    }

    fn has(&self, part: &str) -> bool {
        self.model.listed.contains_key(part) || self.model.parts.contains_key(part)
    }

    /// What a focus opens, by name: a project's one root assembly or only
    /// part is that one, however it was opened.
    fn opens_as(&self, focus: Option<String>) -> Option<String> {
        focus.or_else(|| match self.model.model_parts.as_slice() {
            [one] => Some(one.clone()),
            _ => None,
        })
    }

    /// What the session's focus asks for shows now, or did already
    /// (`moved`): what was open before, `was`, becomes a step back, and
    /// someone else's opening is told.
    pub(super) fn arrived(&mut self, was: Option<String>, moved: bool) {
        let focus = self.model.focus.clone();
        let coming = (self.opening.coming.take()).filter(|c| c.part == focus);
        if !moved && coming.is_none() {
            return;
        }
        let found = self.opening.found.take();
        let said = self.myself().and_then(|m| m.focus_by.clone());
        // No one else's: the window's own, what it found as it came, and
        // where an older daemon doesn't say.
        let by = said
            .filter(|_| coming.is_none() && (found.is_none() || found != focus))
            .map(Option::unwrap_or_default)
            .filter(|by| *by != self.link.participant);
        let leaving = self.camera_due.clone().or_else(|| self.camera_last.clone());
        let (was, part) = (self.opens_as(was), self.opens_as(focus));
        if self.opening.visited.now().is_none() {
            let first = Visit {
                part: was,
                ..Visit::default()
            };
            self.opening.visited.opened(first, None);
        }
        let back = coming.as_ref().is_some_and(|c| c.back)
            && self.before().is_some_and(|b| b.part == part);
        let (came, camera) = coming.map_or((None, None), |c| (c.came, c.camera));
        if back {
            let there =
                |p: &str| self.model.listed.contains_key(p) || self.model.parts.contains_key(p);
            self.opening.visited.back(leaving, there);
        } else {
            let v = Visit {
                part,
                came,
                camera: None,
                by: by.clone(),
            };
            self.opening.visited.opened(v, leaving);
        }
        if moved {
            self.view.land_on = camera;
        }
        self.opening.told = by.map(|by| Told {
            name: (self.session.people.get(&by)).map_or("Someone".into(), |p| p.name.clone()),
            by,
        });
        self.opening.generation += 1;
    }

    /// The way down to what the occurrence of the body `key` places, from
    /// what is open: each step the assembly it places. `None` when it goes
    /// through an assembly that isn't loaded.
    pub fn way_to(&self, key: &BodyKey) -> Option<Vec<String>> {
        let m = &self.model;
        let open = m.parts.get(&key.0).filter(|p| p.assembly)?;
        let (o, _) = open.split_key(&key.1)?;
        let mut way = self.came_to(&key.0);
        way.push(key.0.clone());
        let steps: Vec<&str> = o.path.split('/').collect();
        let mut at = open;
        for s in &steps[..steps.len() - 1] {
            // A copy's step is its pattern's and the instance's it copies:
            // the way isn't told from it.
            let placed = at.feature(s)?.instance.as_ref()?;
            if placed.project.is_some() {
                return None;
            }
            way.push(placed.part.clone());
            at = m.parts.get(&placed.part)?;
        }
        Some(way)
    }

    /// The way down to what a tree's row places (`frame/b1`): its
    /// assembly's, and the assembly.
    pub fn way_of_row(&self, reference: &str) -> Option<Vec<String>> {
        let (asm, _) = reference.split_once('/')?;
        let mut way = self.came_to(asm);
        way.push(asm.to_owned());
        Some(way)
    }

    /// The way the person came to `part`, if that is what is open.
    fn came_to(&self, part: &str) -> Vec<String> {
        (self.opening.visited.now())
            .filter(|v| v.part.as_deref() == Some(part))
            .and_then(|v| v.came.clone())
            .unwrap_or_default()
    }

    /// What the strip says changes with this.
    pub fn strip_key(&self) -> StripKey {
        let m = &self.model;
        (
            m.generation,
            self.opening.generation,
            [m.focus.clone(), m.opening.clone()],
            self.lost,
        )
    }

    /// What the strip over the model says.
    pub fn strip(&self) -> Strip {
        let m = &self.model;
        let shown = m.shown();
        let open = match shown.as_slice() {
            [one] => Some(*one),
            _ => None,
        };
        let whole = m.focus.as_deref().is_none_or(|f| !m.parts.contains_key(f))
            || (open.is_some() && m.model_parts.as_slice() == [open.unwrap_or_default()]);
        let mut s = Strip {
            name: named(open),
            assembly: open.map(|p| m.is_assembly(p)),
            whole,
            back: self.before().map(|v| named(v.part.as_deref())),
            recent: self
                .recent()
                .into_iter()
                .map(|v| self.recalled(v))
                .collect(),
            ..Strip::default()
        };
        let go = |p: &String| Step::Go {
            part: p.clone(),
            assembly: m.is_assembly(p),
        };
        let mut over = None;
        if let Some(open) = open {
            let came = (self.opening.visited.now())
                .filter(|v| v.part.as_deref() == Some(open))
                .and_then(|v| v.came.as_deref());
            match m.uses.above(open, came) {
                Above::Path(p) if p.is_empty() && m.is_assembly(open) => {
                    s.note = "top assembly".into();
                }
                Above::Path(p) => {
                    s.steps = p.iter().map(go).collect();
                    over = p.last().cloned();
                }
                Above::Several { top, by, below } => {
                    s.steps = top.iter().map(go).collect();
                    s.steps.push(Step::Pick {
                        label: format!("used in {} places", by.len()),
                        from: by,
                    });
                    s.steps.extend(below.iter().map(go));
                    over = below.last().cloned();
                }
                Above::Unused => s.note = "not used anywhere".into(),
                Above::Unknown => {}
            }
        } else if let n @ 2.. = m.uses.tops().len() {
            s.note = format!("{n} top assemblies, see Tree");
        }
        if let (Some(over), Some(open)) = (over, open)
            && let Some(rev) = m.placed_at(&over, open)
        {
            s.note = format!(
                "working copy; {over} uses {}",
                rev.trim_start_matches("label ")
            );
        }
        if let Some(gone) = &m.gone {
            s.note = format!("{gone} is no longer in this project");
        }
        if let Some(p) = m.opening.as_ref().filter(|_| !self.lost) {
            s.note = format!("Opening {p}…");
        }
        s
    }

    fn recalled(&self, v: &Visit) -> Before {
        let m = &self.model;
        let note = match (&v.by, &v.part) {
            (Some(by), _) => match self.session.people.get(by) {
                Some(p) => format!("opened by {}", p.name),
                None => "opened by someone else".into(),
            },
            (None, Some(p)) => match m.uses.above(p, v.came.as_deref()) {
                Above::Path(w) => match w.last() {
                    Some(over) => format!("in {over}"),
                    None if m.is_assembly(p) => "top assembly".into(),
                    None => String::new(),
                },
                _ => String::new(),
            },
            (None, None) => String::new(),
        };
        Before {
            name: named(v.part.as_deref()),
            note,
        }
    }

    /// Opens what a step of the strip names: the `k`th of its list, for
    /// one that is a list.
    pub fn open_step(&mut self, strip: &Strip, i: usize, k: usize) {
        // The steps before it are the way there, unless one is a list.
        let before = |s: &Step| match s {
            Step::Go { part, .. } => Some(part.clone()),
            Step::Pick { .. } => None,
        };
        match strip.steps.get(i) {
            Some(Step::Go { part, .. }) => {
                let came = strip.steps[..i].iter().map(before).collect();
                self.open_part(Some(part.clone()), came);
            }
            Some(Step::Pick { from, .. }) => {
                if let Some(p) = from.get(k) {
                    self.open_part(Some(p.clone()), None);
                }
            }
            None => {}
        }
    }
}
