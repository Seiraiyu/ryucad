//! What a window paints over the scene (design 519, Pointing and
//! highlighting): each owner's mark colour from this window's selection,
//! its hover, others' selections and highlights, and changed flashes, in
//! that order; and the pins to ring. The colours are `ryu_session`'s, so
//! a highlight looks the same in every window and every render.

use crate::core::board::Board;
use crate::core::flash::Flash;
use crate::core::nav::Navigator;
use crate::core::people::People;
use crate::core::scene::Scene;
use eframe::egui::Color32;
use ryu_app::style::{HOVER, SELECTED, color32, highlight, participant};
use ryu_session::live::Style;
use std::time::Instant;

/// An owner's mark: the colour its items are drawn in, and an edge round
/// its box (a highlight's participant).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Mark {
    pub fill: Color32,
    pub edge: Option<Color32>,
}

/// Marks by owner index, and pins to ring as `(pin index, colour)`.
#[derive(Debug, Default, PartialEq)]
pub struct Marks {
    pub owners: Vec<Option<Mark>>,
    pub pins: Vec<(usize, Color32)>,
    /// Owners with a changed halo, and its colour (its alpha the fade).
    pub halos: Vec<(usize, Color32)>,
}

/// The owners a selected reference paints: its own, and for a net every
/// label of it.
fn owners_of<'a>(scene: &'a Scene, r: &'a str) -> impl Iterator<Item = usize> + 'a {
    scene
        .owners
        .iter()
        .enumerate()
        .filter(move |(_, o)| o.reference == r || o.net.as_deref() == Some(r))
        .map(|(i, _)| i)
        // A harness member (plan 18.C): what carries it, and its net.
        .chain(scene.lit_by(r))
}

pub use ryu_app::style::contrast;

/// The least needed for a mark on paper (WCAG 2.1's non-text contrast).
pub const ON_PAPER: f64 = 3.0;

/// `c`, or the nearest shade of it at least [`ON_PAPER`] against `paper`:
/// mixed toward black on light paper, toward white on dark, in 5 % steps
/// (#879). `ryu-app`'s colours are never changed, so no ryucad picture
/// moves.
pub fn on_paper(c: Color32, paper: Color32) -> Color32 {
    on_paper_at(c, paper, ON_PAPER)
}

/// The selection's contrast on the paper: above [`ON_PAPER`], so it stays
/// apart from the hover and the participants' colours for colour-blind
/// eyes (#879, the vision test).
pub const SELECTED_ON_PAPER: f64 = 4.5;
/// The hover's: further still, so it and the selection differ in
/// lightness where their hues look alike.
pub const HOVER_ON_PAPER: f64 = 7.5;

/// [`on_paper`] to `ratio` rather than [`ON_PAPER`]
/// (`ryu_app::style::held`, #879).
pub fn on_paper_at(c: Color32, paper: Color32, ratio: f64) -> Color32 {
    ryu_app::style::held(c, paper, ratio)
}

pub fn marks(
    scene: &Scene,
    me: &str,
    mine: &[String],
    hover: Option<&str>,
    people: &People,
    flash: &Flash,
    now: Instant,
) -> Marks {
    let mut m = Marks {
        owners: vec![None; scene.owners.len()],
        pins: Vec::new(),
        halos: Vec::new(),
    };
    // Changed flashes (#879): a halo under the owner in the theme's
    // diff_changed, fading; never a recolour, so never a selection.
    let paper = scene.paper.colour;
    let halo = scene.paper.diff.map_or_else(
        || on_paper(color32(highlight(Style::Changed)), paper),
        |d| d.changed,
    );
    for (i, o) in scene.owners.iter().enumerate() {
        let s = flash.strength(&o.reference, now);
        if s > 0.0 {
            m.halos.push((i, halo.gamma_multiply(s)));
        }
    }
    // Lowest precedence first; later writes win.
    // Compare colours (plan 13.A): over flashes, under everything else.
    if let Some(d) = scene.paper.diff {
        for (i, o) in scene.owners.iter().enumerate() {
            let fill = match o.mark {
                Some(crate::core::scene::Diff::Added) => d.added,
                Some(_) => d.changed,
                None => continue,
            };
            m.owners[i] = Some(Mark { fill, edge: None });
        }
    }
    let others: Vec<_> = people.others(me).collect();
    for p in &others {
        for h in &p.highlights {
            for r in &h.entities {
                for i in owners_of(scene, r) {
                    m.owners[i] = Some(Mark {
                        fill: on_paper(color32(highlight(h.style)), paper),
                        edge: Some(on_paper(color32(participant(&p.id)), paper)),
                    });
                }
            }
        }
    }
    let paint = |m: &mut Marks, r: &str, c: Color32| {
        for i in owners_of(scene, r) {
            m.owners[i] = Some(Mark {
                fill: c,
                edge: None,
            });
        }
        for (k, pin) in scene.pins.iter().enumerate() {
            if pin.reference == r {
                m.pins.retain(|(j, _)| *j != k);
                m.pins.push((k, c));
            }
        }
    };
    for p in &others {
        let c = on_paper(color32(participant(&p.id)), paper);
        for r in &p.selection {
            paint(&mut m, r, c);
        }
    }
    if let Some(h) = hover {
        paint(
            &mut m,
            h,
            on_paper_at(color32(HOVER), paper, HOVER_ON_PAPER),
        );
    }
    for r in mine {
        paint(
            &mut m,
            r,
            on_paper_at(color32(SELECTED), paper, SELECTED_ON_PAPER),
        );
    }
    m
}

/// The board owners a reference marks: its own owner, and for
/// `<board>:net:<name>` every owner of that board on that net.
fn board_owners_of<'a>(board: &'a Board, r: &'a str) -> Vec<&'a str> {
    let net = crate::core::board::net_of(r)
        .zip(r.split_once(':'))
        .map(|(n, (b, _))| (n, b));
    match net {
        Some((n, b)) => board
            .owners
            .values()
            .filter(|o| {
                o.net.as_deref() == Some(n)
                    && o.reference.split_once(':').is_some_and(|(ob, _)| ob == b)
            })
            .map(|o| o.reference.as_str())
            .collect(),
        // An owner by its reference: a lookup, not a walk of the scale
        // board's 60,000 owners every frame.
        None => board
            .owners
            .get_key_value(r)
            .map(|(k, _)| k.as_str())
            .into_iter()
            .collect(),
    }
}

/// The board's marks as `(owner, colour)`, lowest first (a later one for
/// the same owner wins): others' highlights, others' selections in their
/// colours, the hover, then this window's selection; [`marks`]' order,
/// each colour held against the board's background as the sheet's are
/// against paper. The board has no flashes and no edges yet; a compare's
/// marks are [`board_tints`], under these. `nav` gives the parts a
/// schematic component is placed as, which it marks (#2015).
pub fn board_marks(
    board: &Board,
    nav: &Navigator,
    me: &str,
    mine: &[String],
    hover: Option<&str>,
    people: &People,
    _now: Instant,
) -> Vec<(String, Color32)> {
    let paper = board.paper();
    let mut m = Vec::new();
    let mut paint = |r: &str, c: Color32| {
        for r in std::iter::once(r.to_owned()).chain(nav.placed_on(&board.id, r)) {
            m.extend(
                board_owners_of(board, &r)
                    .into_iter()
                    .map(|o| (o.to_owned(), c)),
            );
        }
    };
    let others: Vec<_> = people.others(me).collect();
    for p in &others {
        for h in &p.highlights {
            let c = on_paper(color32(highlight(h.style)), paper);
            for r in &h.entities {
                paint(r, c);
            }
        }
    }
    for p in &others {
        let c = on_paper(color32(participant(&p.id)), paper);
        for r in &p.selection {
            paint(r, c);
        }
    }
    if let Some(h) = hover {
        paint(h, on_paper_at(color32(HOVER), paper, HOVER_ON_PAPER));
    }
    let c = on_paper_at(color32(SELECTED), paper, SELECTED_ON_PAPER);
    for r in mine {
        paint(r, c);
    }
    m
}

/// How opaque a compare's tint is over the board's layers (the daemon's
/// render draws its marks at 160 too): a whole plane marked changed
/// still shows what lies under it.
pub const TINT_ALPHA: u8 = 160;

/// A compare's marks on the board as `(owner, colour)` in the diff
/// colours (added, else changed), drawn at [`TINT_ALPHA`] before
/// [`board_marks`], which cover them (plan 14.B); none without a compare.
pub fn board_tints(board: &Board) -> Vec<(String, Color32)> {
    let Some(c) = &board.compare else {
        return Vec::new();
    };
    c.marks
        .iter()
        .map(|(r, d)| {
            let rgb = match d {
                crate::core::scene::Diff::Added => c.added,
                _ => c.changed,
            };
            (r.clone(), Color32::from_rgb(rgb[0], rgb[1], rgb[2]))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::people::People;
    use crate::core::scene::{Scene, tests::small};
    use serde_json::json;

    #[test]
    fn mine_then_hover_then_others_then_highlights_then_flashes() {
        let s = Scene::from_json(&small()).unwrap();
        let mut people = People::default();
        people.reset(&json!([
            {"id": "me", "kind": "human", "name": "Dana", "selection": [], "highlights": []},
            {"id": "a-1", "kind": "agent", "name": "agent", "selection": ["top/r1"],
             "highlights": [{"style": "pending", "entities": ["top/region:power"]}]},
        ]));
        let flash = crate::core::flash::Flash::default();
        let now = std::time::Instant::now();
        let mine = vec!["top/sda".to_owned()];
        let m = marks(&s, "me", &mine, None, &people, &flash, now);
        let white = Color32::WHITE;
        let sel = on_paper_at(color32(SELECTED), white, SELECTED_ON_PAPER);
        // The net and its label are mine.
        assert_eq!(m.owners[1].map(|x| x.fill), Some(sel));
        assert_eq!(m.owners[2].map(|x| x.fill), Some(sel));
        // The agent's selection, in its colour.
        assert_eq!(
            m.owners[0].map(|x| x.fill),
            Some(on_paper(color32(participant("a-1")), white))
        );
        // The agent's highlight, in its style's colour, edged in its own.
        let h = m.owners[3].unwrap();
        assert_eq!(h.fill, on_paper(color32(highlight(Style::Pending)), white));
        assert_eq!(h.edge, Some(on_paper(color32(participant("a-1")), white)));
        // Hovering the region: hover is over another's highlight.
        let m = marks(
            &s,
            "me",
            &[],
            Some("top/region:power"),
            &people,
            &flash,
            now,
        );
        assert_eq!(
            m.owners[3].map(|x| x.fill),
            Some(on_paper_at(color32(HOVER), white, HOVER_ON_PAPER))
        );
        // A selected pin rings its pin.
        let m = marks(
            &s,
            "me",
            &["top/r1/2".to_owned()],
            None,
            &people,
            &flash,
            now,
        );
        assert_eq!(m.pins, [(1, sel)]);
    }

    #[test]
    fn compare_colours_sit_under_highlights_and_selections() {
        use crate::core::scene::tests::compared;
        let s = Scene::from_json(&compared()).unwrap();
        let d = s.paper.diff.unwrap();
        let mut people = People::default();
        people.reset(&json!([
            {"id": "me", "kind": "human", "name": "Dana", "selection": [], "highlights": []},
        ]));
        let flash = crate::core::flash::Flash::default();
        let now = std::time::Instant::now();
        let m = marks(&s, "me", &[], None, &people, &flash, now);
        assert_eq!(
            m.owners[0].map(|x| x.fill),
            Some(d.changed),
            "moved: diff_changed"
        );
        assert_eq!(m.owners[1].map(|x| x.fill), Some(d.added));
        assert_eq!(m.owners[2], None, "unmarked");
        // Mine over the compare colour.
        let m = marks(&s, "me", &["top/r1".to_owned()], None, &people, &flash, now);
        assert_eq!(
            m.owners[0].map(|x| x.fill),
            Some(on_paper_at(
                color32(SELECTED),
                s.paper.colour,
                SELECTED_ON_PAPER
            ))
        );
    }

    #[test]
    fn a_flash_is_a_fading_halo_never_a_recolour() {
        use crate::core::scene::tests::compared;
        let s = Scene::from_json(&compared()).unwrap();
        let people = People::default();
        let mut flash = crate::core::flash::Flash::default();
        let now = std::time::Instant::now();
        flash.start("top/label:sda@1", now);
        let m = marks(&s, "me", &[], None, &people, &flash, now);
        assert_eq!(m.owners[2], None, "a flash recolours nothing");
        let changed = s.paper.diff.unwrap().changed;
        assert_eq!(m.halos, [(2, changed)]);
        let later = now + std::time::Duration::from_secs(1);
        let faded = marks(&s, "me", &[], None, &people, &flash, later).halos[0].1;
        assert!(faded.a() < 255 && faded.a() > 0, "{faded:?}");
        // A plain scene from before paper.diff: ryu-session's changed colour.
        let mut v = crate::core::scene::tests::small();
        v["paper"].as_object_mut().unwrap().remove("diff");
        let plain = Scene::from_json(&v).unwrap();
        let m = marks(&plain, "me", &[], None, &people, &flash, now);
        assert_eq!(
            m.halos[0].1,
            on_paper(color32(highlight(Style::Changed)), plain.paper.colour)
        );
    }

    #[test]
    fn every_mark_is_three_to_one_on_either_paper() {
        let papers = [Color32::WHITE, Color32::from_rgb(0x1d, 0x20, 0x25)];
        let mut colours = vec![color32(SELECTED), color32(HOVER)];
        colours.extend(ryu_app::style::PALETTE.iter().map(|c| color32(*c)));
        for s in [Style::Pending, Style::Changed, Style::Note] {
            colours.push(color32(highlight(s)));
        }
        for paper in papers {
            for c in &colours {
                let on = on_paper(*c, paper);
                assert!(
                    contrast(on, paper) >= 3.0,
                    "{c:?} on {paper:?}: {:.2}",
                    contrast(on, paper)
                );
                if contrast(*c, paper) >= 3.0 {
                    assert_eq!(on, *c, "a colour that passes is kept");
                }
            }
        }
        assert!(
            contrast(color32(SELECTED), Color32::WHITE) < 3.0,
            "the reason for #879"
        );
        assert_eq!(
            ryu_app::style::SELECTED,
            [0.50, 0.67, 1.0],
            "ryu-app's own is untouched"
        );
    }

    /// The built-in style's diff colours (added, changed, removed), as
    /// `scene` answers them in `paper.diff`, in the light or dark theme.
    fn diff(dark: bool) -> [Color32; 3] {
        use ryusch::style::{Theme, builtin};
        let theme = if dark { Theme::Dark } else { Theme::Light };
        ["diff_added", "diff_changed", "diff_removed"].map(|r| {
            let c = builtin(r, theme).unwrap();
            Color32::from_rgb(c.0, c.1, c.2)
        })
    }

    /// ryueda's marks stay apart (CIEDE2000 at least 10) under each of
    /// ryu-app's visions, on white and dark paper (#879, #921): every pair
    /// among the selection, the hover, the three diff roles (the changed
    /// one is the halo too) and ryu-session's six participants. The diff
    /// and participant palettes were picked for it by
    /// `core::palette_search`; shape stays a second cue (ghosts and
    /// leaders dashed, added and changed solid).
    #[test]
    fn ryuedas_marks_stay_apart_for_colour_blind_eyes() {
        use ryu_app::style::vision::{VISIONS, apart};
        let rgb = |c: Color32| [c.r(), c.g(), c.b()].map(|x| f32::from(x) / 255.0);
        let mut fails = Vec::new();
        for (dark, paper) in [
            (false, Color32::WHITE),
            (true, Color32::from_rgb(0x1d, 0x20, 0x25)),
        ] {
            let [added, changed, removed] = diff(dark);
            let mut all: Vec<(String, Color32)> = vec![
                (
                    "selection".into(),
                    on_paper_at(color32(SELECTED), paper, SELECTED_ON_PAPER),
                ),
                (
                    "hover".into(),
                    on_paper_at(color32(HOVER), paper, HOVER_ON_PAPER),
                ),
                ("diff_added".into(), added),
                ("diff_changed and the halo".into(), changed),
                ("diff_removed".into(), removed),
            ];
            all.extend(
                ryu_app::style::PALETTE
                    .iter()
                    .enumerate()
                    .map(|(i, c)| (format!("participant {i}"), on_paper(color32(*c), paper))),
            );
            for (vision, m) in VISIONS {
                for (i, (a, x)) in all.iter().enumerate() {
                    for (b, y) in &all[i + 1..] {
                        let d = apart(rgb(*x), rgb(*y), &m);
                        if d < 10.0 {
                            fails.push(format!("dark={dark} {vision}: {a} vs {b}: {d:.1}"));
                        }
                    }
                }
            }
        }
        assert!(fails.is_empty(), "{}", fails.join("\n"));
    }

    /// `me` and one agent, `id`, selecting `selection`.
    fn people_with(id: &str, selection: Vec<String>) -> People {
        let mut people = People::default();
        people.reset(&json!([
            {"id": "me", "kind": "human", "name": "Dana", "selection": [], "highlights": []},
            {"id": id, "kind": "agent", "name": "agent", "selection": selection, "highlights": []},
        ]));
        people
    }

    #[test]
    fn board_marks_are_mine_over_hover_over_others_and_a_net_marks_its_copper() {
        let b = crate::core::board::tests::pad_in_pour_fixture();
        let people = people_with("agent", vec!["b:pour/p".into()]);
        let m = board_marks(
            &b,
            &Navigator::default(),
            "me",
            &["b:R1/1".into()],
            Some("b:pour/p"),
            &people,
            Instant::now(),
        );
        let colour = |r: &str| m.iter().rev().find(|(o, _)| o == r).map(|(_, c)| *c);
        assert_eq!(
            colour("b:R1/1"),
            Some(on_paper_at(color32(SELECTED), b.paper(), SELECTED_ON_PAPER))
        );
        assert_eq!(
            colour("b:pour/p"),
            Some(on_paper_at(color32(HOVER), b.paper(), HOVER_ON_PAPER)),
            "hover over another's selection"
        );
        // Without the hover, the agent's selection in its colour.
        let m = board_marks(
            &b,
            &Navigator::default(),
            "me",
            &[],
            None,
            &people,
            Instant::now(),
        );
        assert_eq!(
            m.last().map(|(o, c)| (o.as_str(), *c)),
            Some((
                "b:pour/p",
                on_paper(color32(participant("agent")), b.paper())
            ))
        );
        let net = board_marks(
            &b,
            &Navigator::default(),
            "me",
            &["b:net:gnd".into()],
            None,
            &Default::default(),
            Instant::now(),
        );
        assert!(
            net.iter().any(|(o, _)| o == "b:pour/p"),
            "the pour is gnd's"
        );
        assert!(net.iter().any(|(o, _)| o == "b:R1/1"), "so is the pad");
        // Another board's net marks nothing here.
        let other = board_marks(
            &b,
            &Navigator::default(),
            "me",
            &["c:net:gnd".into()],
            None,
            &Default::default(),
            Instant::now(),
        );
        assert!(other.is_empty(), "{other:?}");
    }

    /// #2015: a schematic component marks the parts it is placed as, one
    /// for each use of its block, mine and another's alike.
    #[test]
    fn a_component_marks_every_part_it_is_placed_as() {
        let b = crate::core::board::tests::pad_in_pour_fixture();
        let mut nav = Navigator::default();
        nav.boards(&json!({"boards": [{"id": "b", "design": "d"}, {"id": "e", "design": "x"}]}));
        nav.netlist(
            "d",
            &json!({"root": "top", "occurrences": [
                {"refdes": "R1", "reference": "d:s1/r1", "block": "chan", "component": "r1"},
                {"refdes": "R2", "reference": "d:s2/r1", "block": "chan", "component": "r1"},
                {"refdes": "R3", "reference": "d:r3", "block": "top", "component": "r3"},
            ]}),
        );
        assert_eq!(nav.placed_on("b", "chan/r1"), ["b:R1", "b:R2"]);
        assert_eq!(nav.placed_on("b", "d:s2/r1"), ["b:R2"], "one use of it");
        assert!(nav.placed_on("b", "chan/r9").is_empty());
        assert!(nav.placed_on("e", "chan/r1").is_empty(), "another design's");
        // The fixture's own R1 pad stands for the part.
        let mut b = b;
        let mut part = b.owners["b:R1/1"].clone();
        part.reference = "b:R1".into();
        part.kind = "part".into();
        b.owners.insert(part.reference.clone(), part);
        let marked = |mine: &[String], people: &People| -> Vec<String> {
            board_marks(&b, &nav, "me", mine, None, people, Instant::now())
                .into_iter()
                .map(|(o, _)| o)
                .collect()
        };
        assert_eq!(marked(&["chan/r1".into()], &Default::default()), ["b:R1"]);
        assert_eq!(
            marked(&[], &people_with("agent", vec!["chan/r1".into()])),
            ["b:R1"]
        );
        // Not placed: nothing.
        assert!(marked(&["top/r3".into()], &Default::default()).is_empty());
    }

    #[test]
    fn board_compare_marks_are_tints_under_the_marks() {
        let mut b = crate::core::board::tests::pad_in_pour_fixture();
        assert!(board_tints(&b).is_empty());
        b.compare = Some(crate::core::board::BoardCompare {
            marks: [
                ("b:R1/1".to_string(), crate::core::scene::Diff::Changed),
                ("b:pour/p".to_string(), crate::core::scene::Diff::Added),
            ]
            .into(),
            added: [0, 200, 0],
            changed: [200, 150, 0],
            ..Default::default()
        });
        assert_eq!(
            board_tints(&b),
            [
                ("b:R1/1".to_string(), Color32::from_rgb(200, 150, 0)),
                ("b:pour/p".to_string(), Color32::from_rgb(0, 200, 0)),
            ]
        );
        // The marks don't repeat them.
        let m = board_marks(
            &b,
            &Navigator::default(),
            "me",
            &[],
            None,
            &Default::default(),
            Instant::now(),
        );
        assert!(m.is_empty(), "{m:?}");
    }
}
