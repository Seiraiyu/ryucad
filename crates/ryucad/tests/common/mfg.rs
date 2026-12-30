//! What `mfg.check` says of real imported parts, one line a part, held to
//! a recorded table (ryumfg 1.B): verdicts and counts, never geometry.

use serde_json::Value;
use std::collections::BTreeMap;
use std::path::Path;

/// A report of one part as one line: each rule's verdict and how many
/// places it judged, how many places each finding is about with why it
/// can't be said, and how many places nobody judged.
pub fn line(v: &Value) -> String {
    let word = |x: &Value| x.as_str().unwrap_or("?").to_owned();
    let mut out = vec![word(&v["verdict"])];
    let rules = v["rules"].as_array().into_iter().flatten();
    out.extend(rules.map(|r| {
        let n = r["judged"].as_u64().unwrap_or(0);
        format!("{} {} {n}", word(&r["rule"]), word(&r["verdict"]))
    }));
    let mut found: BTreeMap<String, u64> = BTreeMap::new();
    for f in v["findings"].as_array().into_iter().flatten() {
        let what = match f["reason"].as_str() {
            Some(why) => format!("{} \"{why}\"", word(&f["rule"])),
            None => format!("{} {}", word(&f["code"]), word(&f["severity"])),
        };
        *found.entry(what).or_default() += f["count"].as_u64().unwrap_or(1);
    }
    out.extend(found.into_iter().map(|(what, n)| format!("{what} x{n}")));
    let left = v["parts"][0]["not_judged"].as_u64().unwrap_or(0);
    out.push(format!("not judged {left}"));
    out.join("; ")
}

/// Holds `now`, by part, to the table in `file`. Parts in `unreached` keep
/// their lines. Every difference is returned; with `update` the table is
/// written instead.
pub fn hold(
    file: &Path,
    now: &BTreeMap<String, String>,
    unreached: &[String],
    update: bool,
) -> Vec<String> {
    let text = std::fs::read_to_string(file).unwrap_or_default();
    let note: Vec<&str> = text.lines().filter(|l| l.starts_with('#')).collect();
    let was: BTreeMap<String, String> = text
        .lines()
        .filter(|l| !l.starts_with('#') && !l.is_empty())
        .map(|l| {
            let (part, said) = l.split_once(": ").expect("`part: line`");
            (part.to_owned(), said.to_owned())
        })
        .collect();
    if update {
        let mut all = now.clone();
        for p in unreached {
            if let Some(l) = was.get(p) {
                all.insert(p.clone(), l.clone());
            }
        }
        let lines = all.iter().map(|(p, l)| format!("{p}: {l}"));
        let whole: Vec<String> = note.iter().map(|n| (*n).to_owned()).chain(lines).collect();
        std::fs::write(file, whole.join("\n") + "\n").unwrap();
        return Vec::new();
    }
    let mut out = Vec::new();
    for (p, l) in now {
        match was.get(p) {
            Some(w) if w == l => {}
            Some(w) => out.push(format!("{p}:\n    was {w}\n    now {l}")),
            None => out.push(format!("{p}: not in the table: {l}")),
        }
    }
    for p in was.keys() {
        if !now.contains_key(p) && !unreached.contains(p) {
            out.push(format!("{p}: in the table, and no such part"));
        }
    }
    out
}
