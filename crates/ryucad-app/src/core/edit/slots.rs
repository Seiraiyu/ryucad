//! What was typed or chosen in a form, laid over the same form read again
//! (#2540): a value nobody else changed stays where it was typed; one
//! someone did is listed with both, never dropped.

use super::{Changed, Choice, Field, Flag, Picks};

/// One thing a form edits, whatever its control.
pub enum Slot<'a> {
    Field(&'a mut Field),
    Choice(&'a mut Choice),
    Flag(&'a mut Flag),
    Picks(&'a mut Picks),
}

impl<'a> From<&'a mut Field> for Slot<'a> {
    fn from(f: &'a mut Field) -> Slot<'a> {
        Slot::Field(f)
    }
}

impl<'a> From<&'a mut Choice> for Slot<'a> {
    fn from(c: &'a mut Choice) -> Slot<'a> {
        Slot::Choice(c)
    }
}

impl<'a> From<&'a mut Flag> for Slot<'a> {
    fn from(f: &'a mut Flag) -> Slot<'a> {
        Slot::Flag(f)
    }
}

impl<'a> From<&'a mut Picks> for Slot<'a> {
    fn from(p: &'a mut Picks) -> Slot<'a> {
        Slot::Picks(p)
    }
}

/// `items` as slots, whatever they are.
pub fn slots<'a, T: Into<Slot<'a>>>(items: impl IntoIterator<Item = T>) -> Vec<Slot<'a>> {
    items.into_iter().map(Into::into).collect()
}

impl Slot<'_> {
    fn name(&self) -> &str {
        match self {
            Slot::Field(f) => &f.name,
            Slot::Choice(c) => &c.name,
            Slot::Flag(f) => &f.name,
            Slot::Picks(p) => &p.name,
        }
    }

    fn dirty(&self) -> bool {
        match self {
            Slot::Field(f) => f.dirty(),
            Slot::Choice(c) => c.dirty(),
            Slot::Flag(f) => f.dirty(),
            Slot::Picks(p) => p.dirty(),
        }
    }

    /// As read, as people read it.
    fn read(&self) -> String {
        match self {
            Slot::Field(f) => f.read.clone(),
            Slot::Choice(c) => c.read.clone(),
            Slot::Flag(f) => f.read.to_string(),
            Slot::Picks(p) => p.read.join(", "),
        }
    }

    /// As typed or chosen.
    fn typed(&self) -> String {
        match self {
            Slot::Field(f) => f.text.trim().to_owned(),
            Slot::Choice(c) => c.chosen.clone(),
            Slot::Flag(f) => f.chosen.to_string(),
            Slot::Picks(p) => p.chosen.join(", "),
        }
    }

    /// Types or chooses `typed`, as [`Slot::typed`] writes it.
    fn put(&mut self, typed: &str) {
        match self {
            Slot::Field(f) => f.text = typed.to_owned(),
            Slot::Choice(c) => {
                if !c.options.iter().any(|o| o == typed) {
                    c.options.push(typed.to_owned());
                }
                c.chosen = typed.to_owned();
            }
            Slot::Flag(f) => f.chosen = typed == "true",
            Slot::Picks(p) => {
                p.chosen = typed
                    .split(", ")
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned)
                    .collect();
                for c in &p.chosen {
                    if !p.options.contains(c) {
                        p.options.push(c.clone());
                    }
                }
            }
        }
    }

    /// As it was read, with nothing said beside it and nothing offered:
    /// what two readings of one feature are compared by.
    pub(super) fn plain(&mut self) {
        match self {
            Slot::Field(f) => {
                f.text.clone_from(&f.read);
                f.value = None;
                f.error = None;
            }
            Slot::Choice(c) => {
                c.chosen.clone_from(&c.read);
                c.options.clear();
            }
            Slot::Flag(f) => f.chosen = f.read,
            Slot::Picks(p) => {
                p.chosen.clone_from(&p.read);
                p.options.clear();
            }
        }
    }
}

/// Lays what was typed into `mine` over `theirs`, the same form read
/// again: each value stays where the one under it is as it was, and is
/// listed where someone changed it (and not to what was typed). Where the
/// form has other slots now (a fillet's group came or went), its groups
/// may have moved, so every value typed is listed.
pub fn carry(mine: &[Slot], theirs: &mut [Slot]) -> Vec<Changed> {
    let same = mine
        .iter()
        .map(Slot::name)
        .eq(theirs.iter().map(Slot::name));
    let mut changed = Vec::new();
    for (i, m) in mine.iter().enumerate().filter(|(_, m)| m.dirty()) {
        let now = match same {
            true => theirs.get_mut(i),
            false => theirs.iter_mut().find(|t| t.name() == m.name()),
        };
        let typed = m.typed();
        let listed = match now {
            Some(t) if same && t.read() == m.read() => {
                t.put(&typed);
                continue;
            }
            Some(t) if same && t.read() == typed => continue,
            Some(t) => t.read(),
            None => "(gone)".to_owned(),
        };
        changed.push(Changed {
            name: m.name().to_owned(),
            theirs: listed,
            yours: typed,
        });
    }
    changed
}

/// Puts what was typed back over what it was listed against ("Keep
/// mine"); what has no place any more is left listed.
pub fn put_back(slots: &mut [Slot], changed: &mut Vec<Changed>) {
    let mut used = vec![false; slots.len()];
    changed.retain(|c| {
        let at = (0..slots.len())
            .find(|&i| !used[i] && slots[i].name() == c.name && slots[i].read() == c.theirs);
        if let Some(i) = at {
            used[i] = true;
            slots[i].put(&c.yours);
        }
        at.is_none()
    });
}

/// What an earlier refusal listed and nobody has answered yet, over what
/// this reading lists: a banner outlives the readings that follow it.
pub fn still_listed(before: &[Changed], now: &mut Vec<Changed>, slots: &[Slot]) {
    for c in before.iter().rev() {
        if now.iter().any(|n| n.name == c.name) {
            continue;
        }
        let theirs = match slots.iter().find(|s| s.name() == c.name) {
            Some(s) if s.read() == c.yours => continue,
            // Repeated names keep what was said of them.
            Some(s) if slots.iter().filter(|x| x.name() == c.name).count() == 1 => s.read(),
            _ => c.theirs.clone(),
        };
        now.insert(
            0,
            Changed {
                theirs,
                ..c.clone()
            },
        );
    }
}
