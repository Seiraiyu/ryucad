//! Dragging parts on a sheet (ryueda 25.D, #2019): what a drag moves,
//! where it snaps, and the instructions its drop writes. No window and no
//! daemon: the parts are where the pointer says, on the 1.27 mm grid,
//! their pins lined up with the pins of the parts that stay.

use std::collections::BTreeSet;

use serde_json::Value;

use crate::core::scene::{NM, P, Scene};

/// How near, in screen points, a row or column of pins draws a pin in.
pub const SNAP: f64 = 8.0;

/// The most steps one `shift` takes.
const MOST: u64 = 40;

/// The sheets' grid, nanometres: `ryusch`'s `GRID`, which the app's
/// library doesn't depend on.
const GRID: i64 = 1_270_000;

/// Whether an owner of `kind` can be dragged: a part, a block's symbol or
/// a port's flag. Wires, labels, rails, regions and notes can't.
pub fn draggable(kind: &str) -> bool {
    matches!(kind, "component" | "instance" | "port")
}

/// The part a drag starting on `picked` moves: a pin counts as its part.
/// `None` where nothing draggable is.
pub fn part_under<'a>(scene: &'a Scene, picked: &str) -> Option<&'a str> {
    let i = match scene.owner(picked) {
        Some(i) => i,
        None => scene.pins.iter().find(|p| p.reference == picked)?.owner?,
    };
    let o = scene.owners.get(i)?;
    draggable(&o.kind).then_some(o.reference.as_str())
}

#[derive(Clone, Debug, PartialEq)]
struct PinAt {
    reference: String,
    /// Nanometres.
    at: [i64; 2],
    /// Its net; `None` on no net or a power rail, which joins most of a
    /// sheet and so says nothing about what to line up with.
    net: Option<String>,
}

/// A line between two pins the drag has made level: the moving pin where
/// it would land, and the one that stays.
#[derive(Clone, Debug, PartialEq)]
pub struct Guide {
    pub moving: String,
    pub still: String,
    pub from: P,
    pub to: P,
}

/// Where a drag has its parts: whole grid steps right and up, and a guide
/// for each axis a pin was drawn in on.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Offset {
    pub steps: [i64; 2],
    pub guides: Vec<Guide>,
}

impl Offset {
    /// In sheet millimetres.
    pub fn mm(&self) -> P {
        self.steps.map(|n| (n * GRID) as f64 / NM)
    }
}

/// Parts being dragged.
#[derive(Clone, Debug, PartialEq)]
pub struct Drag {
    pub block: String,
    pub sheet: String,
    /// The parts, by reference, in order; and their owners in the scene.
    pub parts: Vec<String>,
    pub owners: BTreeSet<usize>,
    /// The block's revision in the scene the drag began on.
    pub revision: Value,
    /// Where the button went down, sheet millimetres.
    pub press: P,
    /// How `shift` names the parts.
    names: Vec<String>,
    moving: Vec<PinAt>,
    /// The pins that stay, by x and by y.
    still: [Vec<PinAt>; 2],
}

impl Drag {
    /// A drag of `refs` (what isn't draggable on this sheet left out) from
    /// `press`; `None` when that leaves nothing.
    pub fn of(scene: &Scene, refs: &[String], press: P) -> Option<Drag> {
        let owners: BTreeSet<usize> = refs
            .iter()
            .filter_map(|r| scene.owner(r))
            .filter(|i| draggable(&scene.owners[*i].kind))
            .collect();
        if owners.is_empty() {
            return None;
        }
        let mut parts: Vec<String> = Vec::new();
        let mut names: Vec<String> = Vec::new();
        for o in owners.iter().map(|i| &scene.owners[*i]) {
            parts.push(o.reference.clone());
            if o.units.is_empty() {
                let at = format!("{}/", scene.block);
                let name = o.reference.strip_prefix(&at).unwrap_or(&o.reference);
                // A bare ID could be an instance's too, or another part's
                // designator; the other kinds' names say what they are.
                names.push(match o.kind.as_str() {
                    "component" => format!("component:{name}"),
                    _ => name.to_owned(),
                });
            } else {
                // Its units here only: another sheet may hold others.
                names.extend(o.units.iter().map(|u| format!("component:{u}")));
            }
        }
        parts.sort_unstable();
        names.sort_unstable();
        let (mut moving, mut still) = (Vec::new(), Vec::new());
        for p in &scene.pins {
            let net = p.net.as_ref().filter(|n| !rail(n)).cloned();
            let pin = PinAt {
                reference: p.reference.clone(),
                at: p.at.map(|v| (v * NM).round() as i64),
                net,
            };
            if p.owner.is_some_and(|o| owners.contains(&o)) {
                moving.push(pin);
            } else {
                still.push(pin);
            }
        }
        let by = |axis: usize| {
            let mut v = still.clone();
            v.sort_by(|a, b| (a.at[axis], &a.reference).cmp(&(b.at[axis], &b.reference)));
            v
        };
        Some(Drag {
            block: scene.block.clone(),
            sheet: scene.sheet.clone(),
            parts,
            owners,
            revision: scene
                .revisions
                .get(&format!("block/{}", scene.block))
                .cloned()
                .unwrap_or(Value::Null),
            press,
            names,
            moving,
            still: [by(0), by(1)],
        })
    }

    /// Where the parts are with the pointer at `at` (sheet millimetres),
    /// `zoom` screen points a millimetre. With `free` (Alt), on the grid
    /// only.
    pub fn offset(&self, at: P, zoom: f64, free: bool) -> Offset {
        let raw = [0, 1].map(|a| ((at[a] - self.press[a]) * NM).round() as i64);
        let near = [0, 1].map(|a| if free { None } else { self.near(a, raw, zoom) });
        let steps = [0, 1].map(|a| match near[a] {
            Some((m, s)) => (s.at[a] - m.at[a]) / GRID,
            None => (raw[a] as f64 / GRID as f64).round() as i64,
        });
        let guides = near
            .iter()
            .flatten()
            .map(|(m, s)| Guide {
                moving: m.reference.clone(),
                still: s.reference.clone(),
                from: [0, 1].map(|a| (m.at[a] + steps[a] * GRID) as f64 / NM),
                to: s.at.map(|v| v as f64 / NM),
            })
            .collect();
        Offset { steps, guides }
    }

    /// The pair to make level on `axis`: a moving pin and one that stays,
    /// within [`SNAP`]. Joined pins first, then the nearest, then the
    /// closest along the other axis, then the lower references.
    fn near(&self, axis: usize, raw: [i64; 2], zoom: f64) -> Option<(&PinAt, &PinAt)> {
        let reach = (SNAP / zoom * NM).floor() as i64;
        let still = &self.still[axis];
        /// Unjoined, how far off, how far along, and the two references.
        type Key<'a> = (bool, i64, i64, &'a str, &'a str);
        let mut best: Option<(Key, (&PinAt, &PinAt))> = None;
        for m in &self.moving {
            let to = m.at[axis] + raw[axis];
            let from = still.partition_point(|s| s.at[axis] < to - reach);
            for s in still[from..]
                .iter()
                .take_while(|s| s.at[axis] <= to + reach)
                .filter(|s| (s.at[axis] - m.at[axis]) % GRID == 0)
            {
                let apart = m.net.is_none() || m.net != s.net;
                let along = (m.at[1 - axis] + raw[1 - axis] - s.at[1 - axis]).abs();
                let key = (
                    apart,
                    (s.at[axis] - to).abs(),
                    along,
                    m.reference.as_str(),
                    s.reference.as_str(),
                );
                if best.as_ref().is_none_or(|(b, _)| key < *b) {
                    best = Some((key, (m, s)));
                }
            }
        }
        best.map(|(_, pair)| pair)
    }

    /// The instructions a drop `steps` away writes: none at no offset, and
    /// at most 40 steps in each, as `shift` takes.
    pub fn moves(&self, steps: [i64; 2]) -> Vec<String> {
        let names = self.names.join(" ");
        let mut out = Vec::new();
        for (n, words) in steps.iter().zip([["right", "left"], ["up", "down"]]) {
            let side = words[usize::from(*n < 0)];
            let mut left = n.unsigned_abs();
            while left > 0 {
                let now = left.min(MOST);
                out.push(format!("shift {names} {side} {now} alone"));
                left -= now;
            }
        }
        out
    }
}

/// How far a drag is.
#[derive(Clone, Debug, PartialEq)]
pub enum Phase {
    /// The button is down.
    Moving,
    /// Dropped, these steps away; the daemon hasn't answered. With the
    /// lasting instructions that held before.
    Sent { steps: [i64; 2], held: Vec<String> },
    /// Written as this block revision, whose sheet hasn't come yet.
    Written { steps: [i64; 2], revision: Value },
}

/// The drag a window holds, from the press until the sheet drawn after its
/// drop arrives.
#[derive(Clone, Debug, PartialEq)]
pub struct Held {
    pub drag: Drag,
    pub phase: Phase,
    /// Whether the parts are drawn where the drag has them. Not once a
    /// newer sheet came before the drop's answer.
    pub preview: bool,
}

/// What a scene's arrival does to a drag.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Arrived {
    /// It goes on, over the new scene.
    Goes,
    /// It is over: its drop is drawn, or another sheet is.
    Over,
    /// It is over, since someone changed the sheet: said in a note.
    Changed,
}

impl Held {
    pub fn new(drag: Drag) -> Held {
        Held {
            drag,
            phase: Phase::Moving,
            preview: true,
        }
    }

    /// The offset of a dropped drag; `None` while it moves.
    pub fn dropped(&self) -> Option<[i64; 2]> {
        match self.phase {
            Phase::Moving => None,
            Phase::Sent { steps, .. } | Phase::Written { steps, .. } => Some(steps),
        }
    }

    /// The scene `sc` is about to replace the one the drag is drawn over.
    pub fn arrived(&mut self, sc: &Scene) -> Arrived {
        let same = Drag::of(sc, &self.drag.parts, self.drag.press).filter(|d| {
            d.sheet == self.drag.sheet
                && d.block == self.drag.block
                && d.revision == self.drag.revision
                && d.parts == self.drag.parts
                && !sc.read_only()
        });
        match (same, &self.phase) {
            // The same sheet asked again (its theme, a compare): its
            // owners may be in another order.
            (Some(d), _) => {
                self.drag = d;
                Arrived::Goes
            }
            (None, Phase::Moving)
                if sc.block == self.drag.block
                    && sc.sheet == self.drag.sheet
                    && !sc.read_only() =>
            {
                Arrived::Changed
            }
            // The answer is still to come, and may be a refusal to say.
            (None, Phase::Sent { .. }) => {
                self.preview = false;
                Arrived::Goes
            }
            (None, _) => Arrived::Over,
        }
    }
}

/// Whether a net's reference is a power rail's.
fn rail(net: &str) -> bool {
    net.rsplit('/')
        .next()
        .is_some_and(|k| k.starts_with("rail:"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::scene::tests::small;
    use serde_json::json;

    const STEP: f64 = 1.27;

    #[test]
    fn the_grid_is_the_layout_engines() {
        assert_eq!(GRID, ryusch::geom::GRID);
    }

    /// A scene of parts, each `(owner reference, kind, pins)`, a pin `(x,
    /// y, net)` in grid steps.
    type Part<'a> = (&'a str, &'a str, &'a [(i64, i64, Option<&'a str>)]);
    fn sheet(parts: &[Part]) -> Scene {
        let mut v = small();
        let (mut owners, mut pins) = (Vec::new(), Vec::new());
        for (i, (r, kind, ps)) in parts.iter().enumerate() {
            owners.push(json!({"ref": format!("top/{r}"), "kind": kind, "net": null, "box": null, "hash": "h"}));
            for (k, (x, y, net)) in ps.iter().enumerate() {
                pins.push(json!({"ref": format!("top/{r}/{}", k + 1), "owner": i,
                    "at": [x * GRID, y * GRID], "base": [x * GRID, y * GRID], "number": (k + 1).to_string(),
                    "name": "~", "type": "passive", "net": net.map(|n| format!("top/{n}")), "nc": false}));
            }
        }
        v["owners"] = json!(owners);
        v["pins"] = json!(pins);
        v["items"] = json!([]);
        Scene::from_json(&v).expect("a scene")
    }

    fn drag(s: &Scene, refs: &[&str]) -> Drag {
        let refs: Vec<String> = refs.iter().map(|r| format!("top/{r}")).collect();
        Drag::of(s, &refs, [0.0, 0.0]).expect("a drag")
    }

    fn pairs(o: &Offset) -> Vec<(&str, &str)> {
        o.guides
            .iter()
            .map(|g| (g.moving.as_str(), g.still.as_str()))
            .collect()
    }

    #[test]
    fn a_joined_pin_wins_over_a_nearer_one_and_a_rail_joins_nothing() {
        // r1 at row 0; u1 on its net at row 6, r2 on none at row 5.
        let s = sheet(&[
            ("r1", "component", &[(0, 0, Some("sda"))]),
            ("u1", "component", &[(20, 6, Some("sda"))]),
            ("r2", "component", &[(-30, 5, None)]),
        ]);
        // 5.2 steps up, at 5 points a millimetre: r2's row is 1.3 points
        // off, u1's 5.1.
        let o = drag(&s, &["r1"]).offset([0.0, 5.2 * STEP], 5.0, false);
        assert_eq!(o.steps, [0, 6]);
        assert_eq!(pairs(&o), [("top/r1/1", "top/u1/1")]);
        assert_eq!(o.guides[0].from, [0.0, 6.0 * STEP]);
        assert_eq!(o.guides[0].to, [20.0 * STEP, 6.0 * STEP]);
        // The same nets, a rail's: the nearer row wins.
        let s = sheet(&[
            ("r1", "component", &[(0, 0, Some("rail:gnd"))]),
            ("u1", "component", &[(20, 6, Some("rail:gnd"))]),
            ("r2", "component", &[(-30, 5, None)]),
        ]);
        let o = drag(&s, &["r1"]).offset([0.0, 5.2 * STEP], 5.0, false);
        assert_eq!(pairs(&o), [("top/r1/1", "top/r2/1")]);
        assert_eq!(o.steps, [0, 5]);
    }

    #[test]
    fn eight_points_draw_a_pin_in_and_nine_do_not_at_any_zoom() {
        let s = sheet(&[
            ("r1", "component", &[(0, 0, None)]),
            ("r2", "component", &[(50, 10, None)]),
        ]);
        let d = drag(&s, &["r1"]);
        for zoom in [1.0, 2.5] {
            let row = 10.0 * STEP;
            let near = d.offset([0.0, row - 7.99 / zoom], zoom, false);
            assert_eq!((near.steps[1], near.guides.len()), (10, 1), "{zoom}");
            let far = d.offset([0.0, row - 9.0 / zoom], zoom, false);
            assert_eq!(far.guides, [], "{zoom}");
            assert_eq!(
                far.steps[1],
                ((row - 9.0 / zoom) / STEP).round() as i64,
                "the grid alone"
            );
        }
    }

    #[test]
    fn rows_and_columns_snap_apart_and_alt_leaves_the_grid() {
        let s = sheet(&[
            ("r1", "component", &[(0, 0, None)]),
            ("r2", "component", &[(40, 10, None)]),
            ("r3", "component", &[(12, -60, None)]),
        ]);
        let d = drag(&s, &["r1"]);
        let at = [11.3 * STEP, 9.2 * STEP];
        let o = d.offset(at, 4.0, false);
        assert_eq!(o.steps, [12, 10]);
        assert_eq!(
            pairs(&o),
            [("top/r1/1", "top/r3/1"), ("top/r1/1", "top/r2/1")]
        );
        // Each guide starts where the pin lands on both axes.
        assert!(
            o.guides
                .iter()
                .all(|g| g.from == [12.0 * STEP, 10.0 * STEP])
        );
        // Only a row near.
        let o = d.offset([20.4 * STEP, 9.2 * STEP], 4.0, false);
        assert_eq!((o.steps, o.guides.len()), ([20, 10], 1));
        let o = d.offset(at, 4.0, true);
        assert_eq!((o.steps, o.guides.len()), ([11, 9], 0));
    }

    #[test]
    fn a_tie_goes_to_the_closest_along_then_the_lower_reference() {
        let s = sheet(&[
            ("r1", "component", &[(0, 0, None)]),
            ("r2", "component", &[(50, 10, None)]),
            ("r3", "component", &[(-20, 10, None)]),
            ("r4", "component", &[(20, 10, None)]),
        ]);
        let o = drag(&s, &["r1"]).offset([0.0, 10.0 * STEP], 4.0, false);
        assert_eq!(pairs(&o), [("top/r1/1", "top/r3/1")]);
    }

    #[test]
    fn a_selection_ignores_its_own_pins() {
        let s = sheet(&[
            ("r1", "component", &[(0, 0, Some("a"))]),
            ("r2", "component", &[(10, 1, Some("a"))]),
            ("r3", "component", &[(20, 2, Some("a"))]),
            ("r9", "component", &[(90, 30, None)]),
        ]);
        let d = drag(&s, &["r3", "r1", "r2"]);
        let o = d.offset([0.0, 1.0 * STEP], 4.0, false);
        assert_eq!((o.steps, o.guides.len()), ([0, 1], 0));
        assert_eq!(
            d.moves([2, 0]),
            ["shift component:r1 component:r2 component:r3 right 2 alone"]
        );
        // r3's pin is the first to reach r9's row.
        let o = d.offset([0.0, 27.8 * STEP], 4.0, false);
        assert_eq!(pairs(&o), [("top/r3/1", "top/r9/1")]);
        assert_eq!(o.steps, [0, 28]);
    }

    #[test]
    fn units_symbols_and_port_flags_are_named_as_shift_names_them() {
        let mut s = sheet(&[
            ("u2", "component", &[(0, 0, None)]),
            ("instance:psu", "instance", &[]),
            ("port:sda", "port", &[]),
            ("sda", "net", &[]),
            ("rail:gnd", "rail", &[]),
        ]);
        s.owners[0].units = vec!["u2:1".into(), "u2:2".into()];
        let d = drag(&s, &["u2", "instance:psu", "port:sda", "sda", "rail:gnd"]);
        assert_eq!(d.parts, ["top/instance:psu", "top/port:sda", "top/u2"]);
        assert_eq!(
            d.moves([0, -1]),
            ["shift component:u2:1 component:u2:2 instance:psu port:sda down 1 alone"]
        );
        // No pins to line up: the grid.
        let d = drag(&s, &["port:sda"]);
        assert_eq!(d.offset([1.0, 0.0], 4.0, false).steps, [1, 0]);
        // What can't be dragged starts nothing.
        assert_eq!(Drag::of(&s, &["top/sda".into()], [0.0, 0.0]), None);
        assert_eq!(part_under(&s, "top/u2/1"), Some("top/u2"));
        assert_eq!(part_under(&s, "top/port:sda"), Some("top/port:sda"));
        assert_eq!(part_under(&s, "top/sda"), None);
        assert_eq!(part_under(&s, "top/gone"), None);
    }

    #[test]
    fn a_long_drop_is_split_and_none_writes_nothing() {
        let s = sheet(&[("r1", "component", &[(0, 0, None)])]);
        let d = drag(&s, &["r1"]);
        assert_eq!(
            d.moves([-45, 80]),
            [
                "shift component:r1 left 40 alone",
                "shift component:r1 left 5 alone",
                "shift component:r1 up 40 alone",
                "shift component:r1 up 40 alone"
            ]
        );
        assert_eq!(d.moves([0, 0]), Vec::<String>::new());
        assert_eq!(d.revision, json!("a"));
    }
}
