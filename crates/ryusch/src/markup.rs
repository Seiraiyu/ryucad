//! Overline markup in names (plan 18.A, #1471): `~{…}` marks overlined
//! text, as KiCad writes an active-low pin (`~{RESET}`); a name may hold
//! several spans (`~{CS}/~{WR}`). An unclosed `~{` and a bare `~` are
//! text. Names are stored as written; they measure, and read, as their
//! plain text, and a bar is drawn over each overlined run.

use crate::font::{Anchor, Font, Weight, width_in};
use crate::geom::Nm;
use crate::paint::Item;
use std::borrow::Cow;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Run {
    pub text: String,
    pub over: bool,
}

/// `s` as runs of plain and overlined text, in order, none empty.
pub fn runs(s: &str) -> Vec<Run> {
    fn push(text: &str, over: bool, out: &mut Vec<Run>) {
        if text.is_empty() {
            return;
        }
        match out.last_mut() {
            Some(r) if r.over == over => r.text.push_str(text),
            _ => out.push(Run {
                text: text.to_owned(),
                over,
            }),
        }
    }
    let mut out: Vec<Run> = Vec::new();
    let mut rest = s;
    while let Some(i) = rest.find("~{") {
        match rest[i + 2..].find('}') {
            Some(j) => {
                push(&rest[..i], false, &mut out);
                push(&rest[i + 2..i + 2 + j], true, &mut out);
                rest = &rest[i + 3 + j..];
            }
            None => break,
        }
    }
    push(rest, false, &mut out);
    out
}

/// Whether `s` holds an overlined span.
pub fn has(s: &str) -> bool {
    s.contains("~{") && runs(s).iter().any(|r| r.over)
}

/// `s` without its markup: what netlists, messages and widths read.
pub fn plain(s: &str) -> Cow<'_, str> {
    if !has(s) {
        return Cow::Borrowed(s);
    }
    Cow::Owned(runs(s).into_iter().map(|r| r.text).collect())
}

/// Inter's cap height, per mille of the em.
const CAP: Nm = 727;
/// The bar's gap above the caps.
const GAP: Nm = 150_000;

/// Every text item holding markup becomes its plain text, followed by a
/// bar over each overlined run (a polyline in the text's colour, a
/// fifteenth of its size wide). `owners`, when given, stays beside
/// `items`, each bar its text's owner.
pub fn overline(items: &mut Vec<Item>, mut owners: Option<&mut Vec<Option<String>>>) {
    let mut i = 0;
    while i < items.len() {
        let Item::Text {
            text,
            at,
            size,
            anchor,
            vertical,
            colour,
            bold,
        } = &items[i]
        else {
            i += 1;
            continue;
        };
        if !has(text) {
            i += 1;
            continue;
        }
        let font = Font {
            size: *size,
            weight: if *bold {
                Weight::SemiBold
            } else {
                Weight::Regular
            },
        };
        let rs = runs(text);
        let full: String = rs.iter().map(|r| r.text.as_str()).collect();
        let total = width_in(&full, font);
        let start = match anchor {
            Anchor::Start => 0,
            Anchor::Middle => -total / 2,
            Anchor::End => -total,
        };
        let lift = size * CAP / 1000 + GAP;
        let width = (size / 15).max(1);
        let mut bars = Vec::new();
        let mut x = start;
        for r in &rs {
            let w = width_in(&r.text, font);
            if r.over {
                let points = if *vertical {
                    vec![[at[0] - lift, at[1] + x], [at[0] - lift, at[1] + x + w]]
                } else {
                    vec![[at[0] + x, at[1] + lift], [at[0] + x + w, at[1] + lift]]
                };
                bars.push(Item::Polyline {
                    points,
                    stroke: *colour,
                    fill: None,
                    width,
                    dash: false,
                });
            }
            x += w;
        }
        let owner = owners.as_ref().map(|o| o.get(i).cloned().flatten());
        if let Item::Text { text, .. } = &mut items[i] {
            *text = full;
        }
        let n = bars.len();
        for (k, b) in bars.into_iter().enumerate() {
            items.insert(i + 1 + k, b);
            if let (Some(o), Some(owner)) = (owners.as_deref_mut(), &owner)
                && o.len() >= i + 1 + k
            {
                o.insert(i + 1 + k, owner.clone());
            }
        }
        i += 1 + n;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn markup_reads_as_runs() {
        assert_eq!(
            runs("PB"),
            vec![Run {
                text: "PB".into(),
                over: false
            }]
        );
        assert_eq!(
            runs("~{PB}"),
            vec![Run {
                text: "PB".into(),
                over: true
            }]
        );
        assert_eq!(
            runs("~{CS}/~{WR}"),
            vec![
                Run {
                    text: "CS".into(),
                    over: true
                },
                Run {
                    text: "/".into(),
                    over: false
                },
                Run {
                    text: "WR".into(),
                    over: true
                },
            ]
        );
        assert_eq!(plain("~"), "~");
        assert_eq!(plain("~{PB"), "~{PB");
        assert_eq!(plain("A}B"), "A}B");
        assert_eq!(plain("~{RST}_N"), "RST_N");
    }

    #[test]
    fn a_name_measures_as_its_plain_text() {
        assert_eq!(
            width_in("~{PB}", Font::REGULAR),
            width_in("PB", Font::REGULAR)
        );
        assert!(width_in("~{PB", Font::REGULAR) > width_in("PB", Font::REGULAR));
    }

    #[test]
    fn an_overlined_run_draws_a_bar_over_itself_and_the_text_loses_its_markup() {
        use crate::style::Rgb;
        let mut items = vec![Item::Text {
            text: "A~{PB}".into(),
            at: [0, 0],
            size: 1_270_000,
            anchor: Anchor::Start,
            vertical: false,
            colour: Rgb(1, 2, 3),
            bold: false,
        }];
        let mut owners = vec![Some("U1".to_owned())];
        overline(&mut items, Some(&mut owners));
        assert_eq!(items.len(), 2);
        assert_eq!(owners, [Some("U1".to_owned()), Some("U1".to_owned())]);
        let Item::Text { text, .. } = &items[0] else {
            panic!()
        };
        assert_eq!(text, "APB");
        let Item::Polyline { points, stroke, .. } = &items[1] else {
            panic!("{:?}", items[1])
        };
        let a = width_in("A", Font::REGULAR);
        let pb = width_in("PB", Font::REGULAR);
        assert_eq!(points[0][0], a);
        assert_eq!(points[1][0], a + pb);
        assert_eq!(points[0][1], 1_270_000 * 727 / 1000 + 150_000);
        assert_eq!(*stroke, Rgb(1, 2, 3));
    }

    #[test]
    fn a_vertical_name_is_barred_on_its_left() {
        use crate::style::Rgb;
        let mut items = vec![Item::Text {
            text: "~{EN}".into(),
            at: [0, 0],
            size: 1_270_000,
            anchor: Anchor::Start,
            vertical: true,
            colour: Rgb(0, 0, 0),
            bold: false,
        }];
        overline(&mut items, None);
        let Item::Polyline { points, .. } = &items[1] else {
            panic!()
        };
        assert_eq!(points[0][0], -(1_270_000 * 727 / 1000 + 150_000));
        assert!(points[1][1] > points[0][1]);
    }
}
