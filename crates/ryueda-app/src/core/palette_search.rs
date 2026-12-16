//! The search that picked the diff palette and ryu-session's participant
//! palette for colour-blind eyes (#921, design 1361): an ignored test
//! that prints its pick, run by hand when the colours must change again.
//!
//! ```sh
//! cargo test -p ryueda-app --release --lib palette_search -- --ignored --nocapture
//! ```
//!
//! It holds every pair the vision tests hold at CIEDE2000 11 (1 above
//! their bar, so a colour rounded to a byte still clears 10), under
//! normal, protan, deutan and tritan vision:
//! - ryueda's marks on white and on dark paper (`#1d2025`): the selection
//!   and the hover (held to their contrasts), the three diff roles of
//!   that theme, and the six participants after `on_paper`;
//! - ryucad's: the participants against each other, ryucad-app's
//!   selection, hover and chosen colours, every look's viewport and the
//!   model's surface (`ryucad::render::SURFACE`, copied: ryueda-app never
//!   depends on ryucad).
//!
//! The diff roles stay 3:1 on their paper (`sch_contrast`) and keep
//! their meaning by hue: added blue, changed orange, removed magenta.
//! The participants stay saturated and of middling lightness, their hues
//! spread. A seeded hill climb from the design's proposal and the old
//! participants lowers the sum of each pair's shortfall squared.

use eframe::egui::Color32;
use ryu_app::style::vision::{VISIONS, apart, lab, seen};
use ryu_app::style::{Contrast, HOVER, Look, SELECTED, held};

type Rgb8 = [u8; 3];

fn f(c: Rgb8) -> [f32; 3] {
    c.map(|x| f32::from(x) / 255.0)
}

fn c32(c: Rgb8) -> Color32 {
    Color32::from_rgb(c[0], c[1], c[2])
}

fn of(c: Color32) -> Rgb8 {
    [c.r(), c.g(), c.b()]
}

const WHITE: Rgb8 = [0xff, 0xff, 0xff];
const DARK: Rgb8 = [0x1d, 0x20, 0x25];
/// ryucad-app's chosen feature and ryucad's model surface.
const CHOSEN: [f32; 3] = [0.62, 0.68, 0.79];
const SURFACE: [f32; 3] = [0.78, 0.80, 0.84];
const TARGET: f64 = 11.0;

/// The least CIEDE2000 of `a` and `b` over every vision.
fn least(a: [f32; 3], b: [f32; 3]) -> f64 {
    VISIONS
        .iter()
        .map(|(_, m)| apart(a, b, m))
        .fold(f64::INFINITY, f64::min)
}

/// L, C and h (degrees) under normal vision.
fn lch(c: Rgb8) -> [f64; 3] {
    let [l, a, b] = lab(seen(f(c), &VISIONS[0].1));
    [
        l,
        ryu_math::hypot(a, b),
        ryu_math::atan2(b, a).to_degrees().rem_euclid(360.0),
    ]
}

/// How far `x` lies outside `lo..=hi`, squared.
fn band(x: f64, lo: f64, hi: f64) -> f64 {
    let d = if x < lo {
        lo - x
    } else if x > hi {
        x - hi
    } else {
        0.0
    };
    d * d
}

/// How far a hue lies outside `lo..=hi`, round the circle.
fn hue_off(h: f64, lo: f64, hi: f64) -> f64 {
    if (lo..=hi).contains(&h) {
        return 0.0;
    }
    let d = |x: f64| {
        let d = (h - x).abs();
        d.min(360.0 - d)
    };
    d(lo).min(d(hi))
}

/// The colours searched: the light theme's diff roles (added, changed,
/// removed) and the dark theme's in bytes, then the six participants in
/// hundredths, as ryu-session writes them (`[0.79, 0.34, 0.73]`).
type State = [Rgb8; 12];

/// A participant's hundredths as ryu-session's colour.
fn hundredths(c: Rgb8) -> [f32; 3] {
    c.map(|x| f32::from(x) / 100.0)
}

/// A participant as the window draws it: its bytes.
fn person(c: Rgb8) -> Rgb8 {
    of(ryu_app::style::color32(hundredths(c)))
}

/// The penalty of `s` and its least pair.
fn score(s: &State) -> (f64, f64) {
    let mut total = 0.0;
    let mut worst = f64::INFINITY;
    // Diff roles under 3:1 on their paper, weighed heavily.
    let mut dim = 0.0;
    let mut pair = |a: [f32; 3], b: [f32; 3]| {
        let d = least(a, b);
        worst = worst.min(d);
        if d < TARGET {
            total += (TARGET - d) * (TARGET - d);
        }
    };
    for (paper, diff) in [(WHITE, &s[0..3]), (DARK, &s[3..6])] {
        let p = c32(paper);
        let mut ours = vec![
            f(of(held(
                ryu_app::style::color32(SELECTED),
                p,
                super::paint::SELECTED_ON_PAPER,
            ))),
            f(of(held(
                ryu_app::style::color32(HOVER),
                p,
                super::paint::HOVER_ON_PAPER,
            ))),
        ];
        for c in diff {
            let r = ryu_app::style::contrast(c32(*c), p);
            if r < 3.05 {
                dim += 100.0 * (3.05 - r);
            }
            ours.push(f(*c));
        }
        for c in &s[6..12] {
            ours.push(f(of(held(c32(person(*c)), p, super::paint::ON_PAPER))));
        }
        // The selection and the hover against each other are theirs.
        for i in 0..ours.len() {
            for j in (i + 1).max(2)..ours.len() {
                pair(ours[i], ours[j]);
            }
        }
    }
    let grounds: Vec<[f32; 3]> = [Look::Drafting, Look::Graphite, Look::Studio]
        .iter()
        .flat_map(|l| {
            [Contrast::Normal, Contrast::High]
                .iter()
                .flat_map(move |c| [false, true].map(|d| l.viewport_background(d, *c)))
        })
        .chain([SURFACE])
        .collect();
    let people: Vec<[f32; 3]> = s[6..12].iter().map(|c| hundredths(*c)).collect();
    for (i, a) in people.iter().enumerate() {
        for b in &people[i + 1..] {
            pair(*a, *b);
        }
        for g in &grounds {
            pair(*a, *g);
        }
        for x in [SELECTED, HOVER, CHOSEN] {
            pair(x, *a);
        }
    }
    total += dim;
    // Their looks: the diff roles by hue, chroma and lightness, the
    // participants saturated, of middling lightness, hues apart.
    const HUES: [(f64, f64); 3] = [(235.0, 290.0), (35.0, 75.0), (320.0, 358.0)];
    for (k, c) in s[0..6].iter().enumerate() {
        let [l, ch, h] = lch(*c);
        let (lo, hi) = HUES[k % 3];
        let off = hue_off(h, lo, hi);
        total += 0.05 * off * off + 0.05 * band(ch, 40.0, 200.0);
        total += 0.05
            * if k < 3 {
                band(l, 28.0, 58.0)
            } else {
                band(l, 55.0, 82.0)
            };
    }
    let hues: Vec<f64> = s[6..12].iter().map(|c| lch(person(*c))[2]).collect();
    for c in &s[6..12] {
        let [l, ch, _] = lch(person(*c));
        total += 0.05 * band(ch, 40.0, 200.0) + 0.05 * band(l, 42.0, 72.0);
    }
    for i in 0..6 {
        for j in i + 1..6 {
            let d = (hues[i] - hues[j]).abs();
            let d = d.min(360.0 - d);
            if d < 35.0 {
                total += 0.02 * (35.0 - d) * (35.0 - d);
            }
        }
    }
    (total, worst)
}

/// xorshift64*: the same numbers everywhere.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_f491_4f6c_dd1d)
    }

    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
}

/// The design's proposal (blue, orange and magenta, light then dark) and
/// ryu-session's participants before #921.
const START: State = [
    [0x00, 0x5f, 0xcc],
    [0xb3, 0x5c, 0x00],
    [0xb0, 0x1e, 0x8c],
    [0x4d, 0xa3, 0xff],
    [0xe8, 0x8a, 0x2e],
    [0xe0, 0x5c, 0xc0],
    [79, 34, 73],
    [97, 59, 34],
    [35, 57, 7],
    [54, 47, 99],
    [90, 35, 40],
    [28, 63, 61],
];

/// A hill climb of `steps` from `start`, seeded.
fn climb(start: State, seed: u64, steps: usize) -> (State, f64, f64) {
    let mut rng = Rng(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1);
    let mut s = start;
    let (mut best, mut worst) = score(&s);
    for _ in 0..steps {
        let mut t = s;
        let k = rng.below(12) as usize;
        // Bytes for the diff roles, hundredths for the participants.
        let (top, steps) = if k < 6 {
            (255, [2, 4, 8, 16, 32])
        } else {
            (100, [1, 2, 3, 6, 12])
        };
        let step = steps[rng.below(5) as usize];
        for x in t[k].iter_mut() {
            if rng.below(10) < 7 {
                let d = rng.below(2 * step + 1) as i64 - step as i64;
                *x = (i64::from(*x) + d).clamp(0, top) as u8;
            }
        }
        let (v, w) = score(&t);
        if v <= best {
            (s, best, worst) = (t, v, w);
        }
    }
    (s, best, worst)
}

#[test]
#[ignore = "the palettes' search, run by hand: --ignored --nocapture"]
fn palette_search() {
    let hex = |c: Rgb8| format!("#{:02x}{:02x}{:02x}", c[0], c[1], c[2]);
    let mut picks: Vec<(State, f64, f64)> =
        (1..=8).map(|seed| climb(START, seed, 40_000)).collect();
    // The least penalty, the least pair breaking a tie.
    picks.sort_by(|a, b| a.1.total_cmp(&b.1).then(b.2.total_cmp(&a.2)));
    for (s, pen, worst) in &picks {
        let mut shown: Vec<String> = s[..6].iter().map(|c| hex(*c)).collect();
        shown.extend(s[6..].iter().map(|c| hex(person(*c))));
        println!("{pen:.3} {worst:.2} {shown:?}");
    }
    let (s, _, worst) = &picks[0];
    println!("pick: least pair {worst:.2}");
    for (k, role) in ["diff_added", "diff_changed", "diff_removed"]
        .iter()
        .enumerate()
    {
        println!(
            "    (\"{role}\", Rgb(0x{:02x}, 0x{:02x}, 0x{:02x}), Rgb(0x{:02x}, 0x{:02x}, 0x{:02x})),",
            s[k][0],
            s[k][1],
            s[k][2],
            s[k + 3][0],
            s[k + 3][1],
            s[k + 3][2]
        );
    }
    for c in &s[6..12] {
        println!(
            "    [{:.2}, {:.2}, {:.2}], // {}",
            f32::from(c[0]) / 100.0,
            f32::from(c[1]) / 100.0,
            f32::from(c[2]) / 100.0,
            hex(person(*c))
        );
    }
}
