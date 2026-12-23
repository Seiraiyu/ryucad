//! What would pass (22.E, #1537 item 5): for each failing timing measure
//! (`rise_time`, `fall_time`, `delay`, `settling`) on a net's voltage,
//! the one resistor on the probed net (else its one capacitor) and the
//! nearest E24 value within two decades that passes, found by bisection
//! over re-runs of the testbench with that part's value overridden.
//! Every re-run goes through the same caches as any run, and the
//! suggestion is verified: its `measured` is the re-run's own value.
//! Timing grows with R and C, so a value over `max` searches down and
//! one under `min` up (question 3).

use super::bench::What;
use super::measure::{Outcome, Verdict};
use crate::netlist::Netlist;
use serde_json::{Value, json};

/// E24's mantissas, times ten.
pub const E24: [u32; 24] = [
    10, 11, 12, 13, 15, 16, 18, 20, 22, 24, 27, 30, 33, 36, 39, 43, 47, 51, 56, 62, 68, 75, 82, 91,
];

/// The most re-runs one suggestion makes.
pub const RUNS: usize = 8;

/// `m·10^e`: the nearest `f64` to the decimal.
pub fn num(m: u32, e: i32) -> f64 {
    format!("{m}e{e}").parse().unwrap_or(f64::NAN)
}

/// E24's values from `from` towards `down` or up, over two decades,
/// nearest first, as (value, its text with an SI prefix).
pub fn ladder(from: f64, down: bool) -> Vec<(f64, String)> {
    let mut out = Vec::new();
    // 1 p to 9.1 G: a capacitor's picofarads to a resistor's gigaohms.
    for k in -12..=9 {
        for m in E24 {
            let v = num(m, k - 1);
            // Two decades exactly, by a part in a billion: `1e-6 * 100.0`
            // rounds below 100 µ, which is the ladder's top.
            let inside = if down {
                v < from && v >= from / 100.0 * (1.0 - 1e-9)
            } else {
                v > from && v <= from * 100.0 * (1.0 + 1e-9)
            };
            if inside {
                out.push((v, text(m, k - 1)));
            }
        }
    }
    if down {
        out.reverse();
    }
    out
}

/// `m·10^e` with an SI prefix: `9.1k`, `470`, `1.5n`.
pub fn text(m: u32, e: i32) -> String {
    let digits = e + 2; // m has two digits
    let group = (digits - 1).div_euclid(3);
    let prefix = match group {
        -4 => "p",
        -3 => "n",
        -2 => "u",
        -1 => "m",
        0 => "",
        1 => "k",
        2 => "M",
        3 => "G",
        _ => "",
    };
    let shift = e - 3 * group; // m·10^shift in the prefix's unit
    let s = match shift {
        1 => format!("{}", m * 10),
        0 => format!("{m}"),
        -1 => format!("{}.{}", m / 10, m % 10)
            .trim_end_matches(".0")
            .to_owned(),
        _ => format!("{m}e{shift}"),
    };
    format!("{s}{prefix}")
}

/// Whether measure `what` is one a suggestion is made for.
pub fn timing(w: What) -> bool {
    matches!(
        w,
        What::RiseTime | What::FallTime | What::Delay | What::Settling
    )
}

/// The one part a suggestion changes for a measure of the voltage of
/// net `net` (by index), with its value: the one built-in resistor with
/// a pin on it, else the one capacitor; or why there is none.
pub fn part_for(
    built_parts: &[Value],
    n: &Netlist,
    net: usize,
) -> Result<(String, String, String), &'static str> {
    let on = |builtin: &str| -> Vec<(String, String)> {
        built_parts
            .iter()
            .filter(|p| p["builtin"] == builtin && p["how"] != "excluded" && p["how"] != "missing")
            .filter_map(|p| {
                let r = p["component"].as_str()?;
                let o = n.occurrences.iter().find(|o| o.reference == r)?;
                (o.pins.len() == 2 && o.pins.iter().any(|x| x.net == Some(net))).then(|| {
                    (
                        r.to_owned(),
                        p["value"].as_str().unwrap_or_default().to_owned(),
                    )
                })
            })
            .collect()
    };
    for kind in ["r", "c"] {
        match on(kind).as_slice() {
            [] => continue,
            [(r, v)] => return Ok((r.clone(), kind.to_owned(), v.clone())),
            _ => return Err("several_parts"),
        }
    }
    Err("no_part")
}

/// Which way a failing outcome's value must move: down when over its
/// `max` (or unmeasured with one), up when under its `min`.
pub fn down(o: &Outcome) -> Option<bool> {
    match (o.verdict, o.value, o.max, o.min) {
        (Verdict::Fail, Some(v), Some(hi), _) if v > hi => Some(true),
        (Verdict::Fail, Some(v), _, Some(lo)) if v < lo => Some(false),
        (Verdict::Unmeasured, _, Some(_), _) => Some(true),
        _ => None,
    }
}

/// The suggestion's answer, or `{reason}` for none.
pub fn none(reason: &str) -> Value {
    json!({"reason": reason})
}

pub fn found(part: &str, value: &str, measured: f64, runs: usize) -> Value {
    json!({"part": part, "param": "value", "value": value, "measured": measured, "runs": runs})
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn e24_values_are_written_with_their_prefix() {
        assert_eq!(text(91, 2), "9.1k");
        assert_eq!(text(47, 3), "47k");
        assert_eq!(text(47, 1), "470");
        assert_eq!(text(15, -12), "15p");
        assert_eq!(text(10, 2), "1k");
        let l = ladder(47e3, true);
        assert_eq!(l.first().map(|x| x.1.as_str()), Some("43k"));
        assert_eq!(l.last().map(|x| x.1.as_str()), Some("470"));
        assert_eq!(l.len(), 48);
    }

    /// A capacitor's values (PR #1965's review): the ladder reaches down
    /// to picofarads, so 100 pF has its two decades below and 1 µF its
    /// two above.
    #[test]
    fn capacitances_have_their_ladder() {
        let l = ladder(100e-12, true);
        assert_eq!(l.first().map(|x| x.1.as_str()), Some("91p"));
        assert_eq!(l.last().map(|x| x.1.as_str()), Some("1p"));
        assert_eq!(l.len(), 48);
        let l = ladder(1e-6, false);
        assert_eq!(l.first().map(|x| x.1.as_str()), Some("1.1u"));
        assert_eq!(l.last().map(|x| x.1.as_str()), Some("100u"));
        assert_eq!(l.len(), 48);
    }
}
