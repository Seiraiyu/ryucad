//! Where KiCad draws a text from its place and its `(justify …)` (#2398).
//! KiCad places a text by an anchor, ryueda by its centre.
//!
//! Every figure here is measured from the silkscreen Gerbers kicad-cli
//! 9.0.8 wrote of our own probe board, `tests/data/kicad/justify`: its
//! `justify.txt` holds what each of 500 texts came out as, and the tests
//! below hold this file to it. Reference, value, user and board texts are
//! drawn alike:
//!
//! - `left` and `right` move the centre along the text by half its length
//!   and the line's width over 1.52 (first seen on lpddr4-test-board,
//!   ryueda 25.B), the line counting as a quarter of the smaller of the
//!   character's width and height at most. A mirrored text runs the other
//!   way.
//! - `top` and `bottom` move it by 0.585 of a height, whatever the line.
//! - A footprint's text that would read upside down, its angle on the
//!   board in (90°, 270°], is turned half round about its place and
//!   justified as it then reads, unless it is `unlocked`. A board's own
//!   text never is.

use super::sexpr::Sexpr;
use crate::board::text::drawn_size;
use ryu_board::geom::{Mdeg, Place, Point};

/// What an unplaced field is drawn as, and so what its length is until a
/// placement says (as Altium's importer has it, #1815).
pub const REFERENCE: &str = "REF**";
pub const VALUE: &str = "VALUE";

/// How a text hangs from its place.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Hang {
    /// Which way the text runs from its place along the way it is drawn:
    /// 1, or -1, or 0 when it is centred. The mirror is in it.
    along: i64,
    /// Which way it stands from its place: 1 up, -1 down, 0 centred.
    up: i64,
    /// Drawn in an outline font (`(face …)`): it has no line.
    outline: bool,
    /// Whether KiCad leaves it upside down.
    unlocked: bool,
}

impl Hang {
    /// A `gr_text`'s, `fp_text`'s or `property`'s.
    pub fn read(node: &Sexpr) -> Hang {
        let effects = node.child("effects");
        let word = |w: &str| {
            effects
                .and_then(|e| e.child("justify"))
                .is_some_and(|j| j.items().iter().any(|x| x.text() == Some(w)))
        };
        let one = |a: bool, b: bool| i64::from(a) - i64::from(b);
        let along = one(word("left"), word("right"));
        Hang {
            along: if word("mirror") { -along } else { along },
            up: one(word("bottom"), word("top")),
            outline: effects
                .and_then(|e| e.child("font"))
                .is_some_and(|f| f.child("face").is_some()),
            unlocked: node.child("unlocked").is_some_and(super::yes)
                || node.has_atom("unlocked")
                || node.child("at").is_some_and(|a| a.has_atom("unlocked")),
        }
    }

    /// The angle KiCad draws a footprint's text at that its file has at
    /// `board_mdeg` on the board.
    pub fn drawn(&self, board_mdeg: i64) -> i64 {
        let a = board_mdeg.rem_euclid(360_000);
        if !self.unlocked && 90_000 < a && a <= 270_000 {
            (a + 180_000).rem_euclid(360_000)
        } else {
            a
        }
    }

    /// The centre of `text`, whose place is `at`, drawn at `rotation_mdeg`
    /// with characters of `size_nm` (ryueda's width) and lines of
    /// `thickness_nm`.
    pub fn centre(
        &self,
        text: &str,
        at: [i64; 2],
        rotation_mdeg: i64,
        size_nm: [i64; 2],
        thickness_nm: i64,
    ) -> [i64; 2] {
        if self.along == 0 && self.up == 0 {
            return at;
        }
        let [w, h] = size_nm;
        let [long, tall] = drawn_size(super::footprint::drawn_text(text), size_nm);
        // KiCad's length counts a gap before the first character's ink and
        // after the last's that ryueda's doesn't: 4/21 of KiCad's width
        // each, the mean over designators' letters and digits (a
        // character's own is 2 to 5), and so 11/42 of ryueda's, which is
        // 8/11 of KiCad's (`char_width`).
        let off = if self.outline {
            0
        } else {
            let line = thickness_nm.min((w * 11 / 8).min(h) / 4);
            line * 25 / 38 + w * 11 / 42
        };
        // 0.585 of a height for one line; each more is a line's pitch.
        let rise = tall / 2 + h * 17 / 200;
        let p = Place {
            at: Point::new(at[0], at[1]),
            rot: Mdeg::new(rotation_mdeg),
            mirror: false,
            scale: None,
        }
        .point(Point::new(self.along * (long / 2 + off), self.up * rise));
        [p.x, p.y]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::board::text::{drawn_width, substitute};
    use crate::footprint::{Field, Shape};
    use crate::kicad::{Notes, embedded::library_form, footprint, sexpr};
    use std::collections::BTreeMap;

    const BOARD: &str = include_str!("../../tests/data/kicad/justify/justify.kicad_pcb");
    const DRAWN: &str = include_str!("../../tests/data/kicad/justify/justify.txt");

    /// A text as ryueda draws it on the board.
    struct Ours {
        at: [i64; 2],
        turn: i64,
        mirrored: bool,
        width: i64,
        text: String,
    }

    fn placed(b: &footprint::OnBoard, turn: i64, f: &Field, text: &str) -> Ours {
        let p = Place {
            at: Point::new(b.at[0], b.at[1]),
            rot: Mdeg::new(turn),
            mirror: b.bottom,
            scale: None,
        }
        .point(Point::new(f.at[0], f.at[1]));
        let way = if b.bottom { -1 } else { 1 };
        Ours {
            at: [p.x, p.y],
            turn: (turn + way * f.rotation_mdeg).rem_euclid(360_000),
            mirrored: b.bottom != f.mirrored.unwrap_or(false),
            width: f.size_nm[0],
            text: text.to_owned(),
        }
    }

    /// Every probe text is drawn where kicad-cli drew it, turned and
    /// mirrored alike: across the text to the nanometre the Gerber says,
    /// along it with its ink starting where KiCad's does to a twentieth of
    /// a character (the ryueda font's spacing isn't KiCad's).
    #[test]
    fn a_justified_text_is_where_kicad_cli_draws_it() {
        let top = sexpr::parse(BOARD).unwrap();
        let mut ours = BTreeMap::new();
        for n in top.items() {
            let mut notes = Notes::default();
            match n.head() {
                Some("gr_text") => {
                    let f = footprint::field(n, &mut notes).unwrap().unwrap();
                    let text = n.arg(0, "text").unwrap();
                    let at = Hang::read(n).centre(
                        text,
                        f.at,
                        f.rotation_mdeg,
                        f.size_nm,
                        f.thickness_nm,
                    );
                    let on = footprint::OnBoard::default();
                    let got = placed(&on, 0, &Field { at, ..f }, text);
                    ours.insert(text.to_owned(), got);
                }
                Some("footprint") => {
                    let r = footprint::read_node(n, &mut notes, true).unwrap();
                    let (f, b, turn) = library_form(&r);
                    let kind = n.arg(0, "name").unwrap();
                    let got = match kind {
                        "probe:reference" => {
                            placed(&b, turn, b.shown.reference.as_ref().unwrap(), &b.reference)
                        }
                        "probe:value" => {
                            placed(&b, turn, b.shown.value.as_ref().unwrap(), &b.value)
                        }
                        _ => {
                            let g = f.graphics.values().next().unwrap();
                            let Shape::Text {
                                text,
                                at,
                                rotation_mdeg,
                                size_nm,
                                thickness_nm,
                                mirrored,
                                ..
                            } = &g.shape
                            else {
                                panic!("{g:?}")
                            };
                            let fl = Field {
                                layer: g.layer.clone(),
                                at: *at,
                                rotation_mdeg: *rotation_mdeg,
                                size_nm: *size_nm,
                                thickness_nm: *thickness_nm,
                                hidden: false,
                                mirrored: *mirrored,
                            };
                            // A variable is centred as `REF**`, whatever
                            // its part is called, so only its near edge is
                            // KiCad's.
                            placed(&b, turn, &fl, &substitute(text, REFERENCE, VALUE))
                        }
                    };
                    ours.insert(b.reference.clone(), got);
                }
                _ => {}
            }
        }
        let (mut seen, mut far) = (0, 0.0_f64);
        for row in DRAWN
            .lines()
            .filter(|l| !l.is_empty() && !l.starts_with('#'))
        {
            let w: Vec<&str> = row.split_whitespace().collect();
            let num = |i: usize| w[i].parse::<f64>().unwrap();
            let o = &ours[w[0]];
            assert_eq!(o.turn as f64 / 1000.0, num(12), "{row}: its turn");
            assert_eq!(o.mirrored, w[13] == "yes", "{row}: its mirror");
            // The place, as justify.py puts it, and our centre from it
            // along the text and across.
            let n: usize = w[0][1..].parse::<usize>().unwrap() - 100;
            let mut place = [
                20e6 + 14e6 * (n % 24) as f64,
                -20e6 - 14e6 * (n / 24) as f64,
            ];
            if w[1] != "board" {
                let (s, c) = ryu_math::sin_cos(num(3).to_radians());
                place[0] += 0.7e6 * c + 0.4e6 * s;
                place[1] += 0.7e6 * s - 0.4e6 * c;
            }
            let (s, c) = ryu_math::sin_cos(num(12).to_radians());
            let d = [o.at[0] as f64 - place[0], o.at[1] as f64 - place[1]];
            let (along, across) = (d[0] * c + d[1] * s, d[1] * c - d[0] * s);
            assert!(
                (across - num(16) * 1e6).abs() < 20.0,
                "{row}: {across} nm across"
            );
            let half = drawn_width(&o.text, o.width) as f64 / 2.0;
            let (from, to) = (along - half, along + half);
            let miss = [from - num(17) * 1e6, to - num(18) * 1e6].map(f64::abs);
            // The edge at its place, or a centred one's middle.
            let near = if w[7].starts_with("centre,") {
                (along - (num(17) + num(18)) * 0.5e6).abs()
            } else if num(15) > 0.0 {
                miss[0]
            } else {
                miss[1]
            };
            let kicad_width = num(8) * 1e6;
            assert!(
                near < 0.051 * kicad_width,
                "{row}: {near} nm off from its place along it"
            );
            far = far.max(miss[0].max(miss[1]) / kicad_width);
            seen += 1;
        }
        assert_eq!(seen, 500);
        eprintln!("the far edge misses by {far} of a character at most");
    }

    #[test]
    fn unlocked_reads_every_kicad_form() {
        // KiCad 8 on writes `(unlocked yes)`, 6 and 7 a bare word in the
        // text or in its place.
        for (text, want) in [
            (r#"(fp_text user "T" (at 0 0 180) (unlocked yes))"#, true),
            (r#"(fp_text user "T" (at 0 0 180) (unlocked no))"#, false),
            (r#"(fp_text user "T" (at 0 0 180 unlocked))"#, true),
            (r#"(fp_text user "T" (at 0 0 180) unlocked)"#, true),
            (r#"(fp_text user "unlocked" (at 0 0 180))"#, false),
        ] {
            let h = Hang::read(&sexpr::parse(text).unwrap());
            assert_eq!(h.drawn(180_000), if want { 180_000 } else { 0 }, "{text}");
        }
    }
}
