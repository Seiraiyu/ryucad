//! How a panel's table says a step in a few characters (design 1835,
//! Short moves): only the axes moved, in the unit its column's heading
//! names, and names that run in order as a range. The text as the file
//! writes it is the hover's.

use ryucad::explode::Step;

/// `x` to a thousandth, with its sign: `+45`, `−120`, `+0.125`.
fn signed(x: f64) -> String {
    let x = (x * 1000.0).round() / 1000.0;
    if x < 0.0 {
        format!("−{}", -x)
    } else {
        format!("+{x}")
    }
}

/// The axis a step turns about: `Z`, `−X`, or its direction with its
/// largest part 1.
fn axis(a: [f64; 3]) -> String {
    let big = a.iter().fold(0.0, |m: f64, x| m.max(x.abs()));
    let r = a.map(|x| (x / big * 1000.0).round() / 1000.0 + 0.0);
    for (k, name) in ["X", "Y", "Z"].iter().enumerate() {
        if (0..3).all(|j| j == k || r[j] == 0.0) {
            return if r[k] < 0.0 {
                format!("−{name}")
            } else {
                (*name).to_owned()
            };
        }
    }
    let part = |x: f64| signed(x).replace('+', "");
    format!("({}, {}, {})", part(r[0]), part(r[1]), part(r[2]))
}

/// How a step moves what it moves, in units of `factor` meters: `Z +45`,
/// `Y −120  Z +350`, `90° about Z`, or both; `0` for neither.
pub fn step(s: &Step, factor: f64) -> String {
    let mut out: Vec<String> = Vec::new();
    for (k, name) in ["X", "Y", "Z"].iter().enumerate() {
        let d = signed(s.translate_m[k] / factor);
        if d != "+0" && d != "−0" {
            out.push(format!("{name} {d}"));
        }
    }
    if let Some((a, angle)) = s.rotate {
        let deg = signed(angle.to_degrees()).replace('+', "");
        out.push(format!("{deg}° about {}", axis(a)));
    }
    if out.is_empty() {
        return "0".to_owned();
    }
    out.join("  ")
}

/// A name's text and the number at its end, none for one that starts
/// with a zero: `br07` runs in no order a reader would count.
fn numbered(name: &str) -> Option<(&str, u64)> {
    let digits = name.bytes().rev().take_while(u8::is_ascii_digit).count();
    let (head, n) = name.split_at(name.len() - digits);
    if n.is_empty() || (n.len() > 1 && n.starts_with('0')) {
        return None;
    }
    Some((head, n.parse().ok()?))
}

/// Names in one line, three or more that run in order as a range:
/// `br1–br4, lid`.
pub fn names(all: &[&str]) -> String {
    let mut out: Vec<String> = Vec::new();
    let mut k = 0;
    while k < all.len() {
        let mut end = k;
        if let Some((head, n)) = numbered(all[k]) {
            while all.get(end + 1).and_then(|x| numbered(x))
                == Some((head, n + (end - k) as u64 + 1))
            {
                end += 1;
            }
        }
        if end >= k + 2 {
            out.push(format!("{}–{}", all[k], all[end]));
        } else {
            out.extend(all[k..=end].iter().map(|x| (*x).to_owned()));
        }
        k = end + 1;
    }
    out.join(", ")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn moved(mm: [f64; 3], rotate: Option<([f64; 3], f64)>) -> Step {
        Step {
            occurrences: vec!["p1".into()],
            translate_m: mm.map(|x| x * 0.001),
            rotate: rotate.map(|(a, d): ([f64; 3], f64)| (a, d.to_radians())),
            centre_m: [0.0; 3],
        }
    }

    #[test]
    fn a_step_says_only_the_axes_it_moves() {
        let (mm, z) = (0.001, [0.0, 0.0, 1.0]);
        for (at, turn, said) in [
            ([0.0, 0.0, 45.0], None, "Z +45"),
            ([-0.125, 0.0, 0.0], None, "X −0.125"),
            ([0.0, -120.0, 350.0], None, "Y −120  Z +350"),
            ([1.0, 2.0, -3.0], None, "X +1  Y +2  Z −3"),
            ([0.0; 3], Some((z, 90.0)), "90° about Z"),
            ([0.0; 3], Some(([-1.0, 0.0, 0.0], 45.0)), "45° about −X"),
            ([0.0, 0.0, 5.0], Some((z, -30.0)), "Z +5  −30° about Z"),
            ([0.0; 3], None, "0"),
            // Under a thousandth is nothing.
            ([0.0, 0.0001, 0.0], None, "0"),
        ] {
            assert_eq!(step(&moved(at, turn), mm), said);
        }
        let r = 0.5_f64.sqrt();
        let s = moved([0.0; 3], Some(([r, -r, 0.0], 90.0)));
        assert_eq!(step(&s, mm), "90° about (1, −1, 0)");
        // In the project's unit.
        assert_eq!(step(&moved([0.0, 25.4, 0.0], None), 0.0254), "Y +1");
    }

    #[test]
    fn names_that_run_in_order_are_a_range() {
        for (all, said) in [
            (&["br1", "br2", "br3", "br4"][..], "br1–br4"),
            (&["pin1", "pin2"], "pin1, pin2"),
            (&["p9", "p10", "p11"], "p9–p11"),
            (&["b1", "b2", "b4", "b5", "b6"], "b1, b2, b4–b6"),
            (&["b1", "c2", "c3"], "b1, c2, c3"),
            (&["br01", "br02", "br03"], "br01, br02, br03"),
            (
                &["front/clip1", "front/clip2", "front/clip3"],
                "front/clip1–front/clip3",
            ),
            (
                &["top", "clip_l1", "rt1", "rt2", "rt3"],
                "top, clip_l1, rt1–rt3",
            ),
            (&["lid"], "lid"),
            (&["1", "2", "3"], "1–3"),
            (&[], ""),
        ] {
            assert_eq!(names(all), said);
        }
    }
}
