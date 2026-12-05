//! KiCad's IPC-D-356 netlists read for tests (ryueda 11.A's fixture
//! check and 11.B's corpus).

#![allow(dead_code)]

/// Each pad's (designator, number), place and net in a KiCad IPC-D-356
/// netlist: its `317`/`327` records, X and Y in nanometres (y up, as
/// IPC-D-356 has it), the net as columns 4 to 17 give it (`N/C` for
/// none; KiCad shortens long names to aliases, so only the grouping is
/// comparable). KiCad writes `UNITS CUST 0`: tenths of a mil, 2,540 nm
/// each.
pub fn pads(text: &str) -> std::collections::BTreeMap<String, ((i64, i64), String)> {
    let mut out = std::collections::BTreeMap::new();
    for l in text.lines() {
        if !(l.starts_with("317") || l.starts_with("327")) || l.len() < 60 {
            continue;
        }
        let net = l.get(3..17).unwrap_or("").trim().to_owned();
        let reference = l.get(20..26).unwrap_or("").trim().to_owned();
        let pin = l.get(27..31).unwrap_or("").trim().to_owned();
        let coord = |axis: char| -> Option<i64> {
            let i = l[40..].find(axis)? + 41;
            let digits: String = l[i..]
                .chars()
                .take_while(|c| *c == '+' || *c == '-' || c.is_ascii_digit())
                .collect();
            digits.parse().ok()
        };
        if let (Some(x), Some(y)) = (coord('X'), coord('Y')) {
            out.insert(format!("{reference}.{pin}"), ((x * 2_540, y * 2_540), net));
        }
    }
    out
}
