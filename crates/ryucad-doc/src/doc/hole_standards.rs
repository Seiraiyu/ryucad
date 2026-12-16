//! The project's own hole standards, `hole_standards.json` beside the
//! manifest: what ryucad doesn't ship (design 533, Project tables).
//!
//! - **New standards** (`threads` and `fasteners` under a name no
//!   built-in uses): a thread size's `pitch` or `tpi`, `major` and
//!   `minor` (basic, or `[min, max]` per class), `tap_drill`,
//!   `roll_form_drill`, `gauge_diameter`, `gauge_length`; a fastener
//!   size's `clearance` by fit (`close`, `normal`, `loose`),
//!   `counterbore {diameter, depth}`, `countersink {diameter, angle}`,
//!   `spotface {diameter}`.
//! - **Gaps in a built-in standard** (under `iso_metric`, `unc`, `npt`,
//!   ...): a size the built-in lacks, or a value a built-in size lacks.
//!   Never a value the built-in derives (`shadows_builtin`), so `M6x1.0-6H`
//!   means the same in every project.
//!
//! Every length carries its unit (`"5.6 mm"`, `"0.339 in"`); `tpi` is a
//! number. A part's revision hashes the entries its holes read (tag
//! `ryucad.hole_standards`).
//!
//! A `note` (text, 1 to 500 characters, no control characters) may cite
//! where values came from, at four levels, the most specific winning: the
//! file, a standard (a key beside its sizes), a size (a key in its entry)
//! and one value (`{"value": "3.4 mm", "note": "ISO 273 medium"}` where a
//! length, angle or number stands). A file with any note is format 2, so
//! older builds refuse it as too new; one with none is format 1, its
//! bytes unchanged (design 1404). Notes aren't sizes: no revision hashes
//! them.
//!
//! ```json
//! {
//!   "fasteners": {"house_cap": {"M5": {"clearance": {"normal": "5.6 mm"}}}},
//!   "format": 1,
//!   "kind": "ryucad.hole_standards",
//!   "threads": {"npt": {"1/8": {"tap_drill": "8.7 mm"}}}
//! }
//! ```

use super::canonical;
use super::files::{Obj, header, invalid};
use super::project::conflicted;
use super::source::Source;
use crate::error::{Code, Error, Result};
use crate::units::{Field, Quantity, Unit};
use ryu_standards::thread::{Standard, lookup};
use serde_json::{Map, Value, json};
use std::collections::BTreeMap;

pub const HOLE_STANDARDS: &str = "hole_standards.json";
pub const KIND: &str = "ryucad.hole_standards";
pub const FORMAT: u64 = 2;
/// The format of a table with no note, which every build reads.
pub const PLAIN_FORMAT: u64 = 1;
/// The tag of the piece of a part's revision holding the entries its
/// holes read.
pub const TAG: &str = "ryucad.hole_standards";

/// The fits a fastener's clearance is given by.
pub const FITS: [&str; 3] = ["close", "normal", "loose"];

/// A diameter: basic, or `[min, max]` per class.
#[derive(Clone, Debug, PartialEq)]
pub enum Diameters {
    Basic(Quantity),
    Classes(BTreeMap<String, [Quantity; 2]>),
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ThreadEntry {
    pub pitch: Option<Quantity>,
    pub tpi: Option<Quantity>,
    pub major: Option<Diameters>,
    pub minor: Option<Diameters>,
    pub tap_drill: Option<Quantity>,
    pub roll_form_drill: Option<Quantity>,
    pub gauge_diameter: Option<Quantity>,
    pub gauge_length: Option<Quantity>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct FastenerEntry {
    /// By fit: `close`, `normal`, `loose`.
    pub clearance: BTreeMap<String, Quantity>,
    /// Diameter and depth.
    pub counterbore: Option<(Quantity, Quantity)>,
    /// Diameter and included angle.
    pub countersink: Option<(Quantity, Quantity)>,
    pub spotface: Option<Quantity>,
}

/// Which table an entry is in.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Kind {
    Thread,
    Fastener,
}

impl Kind {
    pub fn key(self) -> &'static str {
        match self {
            Kind::Thread => "threads",
            Kind::Fastener => "fasteners",
        }
    }
}

/// Where a note stands.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum NoteAt {
    File,
    Standard(Kind, String),
    Size(Kind, String, String),
    /// One value: a JSON pointer within the size's entry (`/clearance/normal`).
    Value(Kind, String, String, String),
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct HoleStandards {
    pub threads: BTreeMap<String, BTreeMap<String, ThreadEntry>>,
    pub fasteners: BTreeMap<String, BTreeMap<String, FastenerEntry>>,
    pub notes: BTreeMap<NoteAt, String>,
}

fn check_note(v: &Value, at: &str) -> Result<String> {
    v.as_str()
        .filter(|s| (1..=500).contains(&s.chars().count()) && !s.chars().any(char::is_control))
        .map(str::to_owned)
        .ok_or_else(|| {
            invalid(
                at,
                "a note is text of 1 to 500 characters, with no control characters",
            )
        })
}

/// `{"value": x, "note": n}` anywhere under `x`, replaced by `x`; each
/// found with its pointer within the entry.
fn noted_values(
    x: &mut Value,
    inner: &str,
    at: &str,
    found: &mut Vec<(String, String)>,
) -> Result<()> {
    match x {
        Value::Object(o) if o.len() == 2 && o.contains_key("value") && o.contains_key("note") => {
            let n = check_note(&o["note"], &format!("{at}{inner}/note"))?;
            let value = o["value"].clone();
            if !(value.is_string() || value.is_number()) {
                return Err(invalid(
                    &format!("{at}{inner}/value"),
                    "a noted value is a length, an angle or a number",
                ));
            }
            found.push((inner.to_owned(), n));
            *x = value;
        }
        Value::Object(o) => {
            for (k, y) in o.iter_mut() {
                noted_values(y, &format!("{inner}/{}", esc(k)), at, found)?;
            }
        }
        Value::Array(a) => {
            for (i, y) in a.iter_mut().enumerate() {
                noted_values(y, &format!("{inner}/{i}"), at, found)?;
            }
        }
        _ => {}
    }
    Ok(())
}

/// The table without its notes, the notes by where they stand, and the
/// pointer of the first (for a format 1 file's refusal).
type Stripped = (Value, BTreeMap<NoteAt, String>, Option<String>);

fn strip_notes(v: &Value) -> Result<Stripped> {
    let mut v = v.clone();
    let mut notes = BTreeMap::new();
    let mut first: Option<String> = None;
    let Some(root) = v.as_object_mut() else {
        return Ok((v, notes, None));
    };
    if let Some(n) = root.remove("note") {
        notes.insert(NoteAt::File, check_note(&n, "/note")?);
        first.get_or_insert_with(|| "/note".to_owned());
    }
    for kind in [Kind::Thread, Kind::Fastener] {
        let Some(Value::Object(standards)) = root.get_mut(kind.key()) else {
            continue;
        };
        for (std, sizes) in standards.iter_mut() {
            let at = format!("/{}/{}", kind.key(), esc(std));
            let Value::Object(sizes) = sizes else {
                continue;
            };
            if let Some(n) = sizes.remove("note") {
                let p = format!("{at}/note");
                notes.insert(NoteAt::Standard(kind, std.clone()), check_note(&n, &p)?);
                first.get_or_insert(p);
            }
            for (size, entry) in sizes.iter_mut() {
                let at = format!("{at}/{}", esc(size));
                let Value::Object(e) = entry else {
                    continue;
                };
                if let Some(n) = e.remove("note") {
                    let p = format!("{at}/note");
                    notes.insert(
                        NoteAt::Size(kind, std.clone(), size.clone()),
                        check_note(&n, &p)?,
                    );
                    first.get_or_insert(p);
                }
                let mut found = Vec::new();
                for (field, x) in e.iter_mut() {
                    noted_values(x, &format!("/{}", esc(field)), &at, &mut found)?;
                }
                for (inner, n) in found {
                    first.get_or_insert_with(|| format!("{at}{inner}/note"));
                    notes.insert(NoteAt::Value(kind, std.clone(), size.clone(), inner), n);
                }
            }
        }
    }
    Ok((v, notes, first))
}

/// The lowest format that holds `v`: format 2 when a note stands
/// anywhere in it, else 1 (the merge driver writes merged tables so).
pub fn format_of(v: &Value) -> u64 {
    match strip_notes(v) {
        Ok((_, notes, _)) if notes.is_empty() => PLAIN_FORMAT,
        _ => FORMAT,
    }
}

/// A JSON pointer's escaping of one key (`1/8` is `1~18`).
fn esc(k: &str) -> String {
    k.replace('~', "~0").replace('/', "~1")
}

/// A standard's name: lower case letters, digits and `_`, a letter first.
fn check_standard(name: &str, at: &str) -> Result<()> {
    let ok = name.starts_with(|c: char| c.is_ascii_lowercase())
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_');
    if ok {
        Ok(())
    } else {
        Err(invalid(
            at,
            &format!("a standard's name is lower case letters, digits and _: not {name:?}"),
        ))
    }
}

/// A length with its unit, a literal (no parameters here).
fn length(v: &Value, at: &str) -> Result<Quantity> {
    let s = v
        .as_str()
        .filter(|s| s.contains(|c: char| c.is_ascii_alphabetic()))
        .ok_or_else(|| invalid(at, "expected a length with its unit, such as \"5.6 mm\""))?;
    let q = Quantity::parse(s, Unit::Mm).map_err(|e| e.with("pointer", at))?;
    if !q.is_literal() || q.meters() <= 0.0 {
        return Err(invalid(at, "expected a positive length, not an expression"));
    }
    Ok(q)
}

fn angle(v: &Value, at: &str) -> Result<Quantity> {
    let q = Quantity::from_json_as(v, Field::Angle, &|_| {
        Err(Error::new(Code::InvalidDocument, "no parameters here"))
    })
    .map_err(|e| e.with("pointer", at))?;
    Ok(q)
}

fn number(v: &Value, at: &str) -> Result<Quantity> {
    Quantity::from_json_as(v, Field::Number, &|_| {
        Err(Error::new(Code::InvalidDocument, "no parameters here"))
    })
    .map_err(|e| e.with("pointer", at))
}

impl Diameters {
    fn from_json(v: &Value, at: &str) -> Result<Diameters> {
        if v.is_string() {
            return Ok(Diameters::Basic(length(v, at)?));
        }
        let o = v
            .as_object()
            .ok_or_else(|| invalid(at, "a diameter is a length, or [min, max] by class"))?;
        let mut out = BTreeMap::new();
        for (class, pair) in o {
            let p = format!("{at}/{}", esc(class));
            let [lo, hi] = pair.as_array().map(Vec::as_slice).unwrap_or(&[]) else {
                return Err(invalid(&p, "a class's limits are [min, max]"));
            };
            let (lo, hi) = (length(lo, &p)?, length(hi, &p)?);
            if lo.meters() > hi.meters() {
                return Err(invalid(&p, "a class's min is past its max"));
            }
            out.insert(class.clone(), [lo, hi]);
        }
        Ok(Diameters::Classes(out))
    }

    fn to_json(&self) -> Value {
        match self {
            Diameters::Basic(q) => json!(q.text()),
            Diameters::Classes(m) => Value::Object(
                m.iter()
                    .map(|(k, [a, b])| (k.clone(), json!([a.text(), b.text()])))
                    .collect(),
            ),
        }
    }
}

impl ThreadEntry {
    fn from_json(v: &Value, at: &str) -> Result<ThreadEntry> {
        let mut o = Obj::new(v, at)?;
        let mut len = |k: &str| -> Result<Option<Quantity>> {
            o.take_opt(k)
                .map(|x| length(&x, &format!("{at}/{k}")))
                .transpose()
        };
        let pitch = len("pitch")?;
        let tap_drill = len("tap_drill")?;
        let roll_form_drill = len("roll_form_drill")?;
        let gauge_diameter = len("gauge_diameter")?;
        let gauge_length = len("gauge_length")?;
        let tpi = o
            .take_opt("tpi")
            .map(|x| number(&x, &format!("{at}/tpi")))
            .transpose()?;
        let major = o
            .take_opt("major")
            .map(|x| Diameters::from_json(&x, &format!("{at}/major")))
            .transpose()?;
        let minor = o
            .take_opt("minor")
            .map(|x| Diameters::from_json(&x, &format!("{at}/minor")))
            .transpose()?;
        o.finish()?;
        if pitch.is_some() && tpi.is_some() {
            return Err(invalid(at, "a size has a pitch or a tpi, not both"));
        }
        Ok(ThreadEntry {
            pitch,
            tpi,
            major,
            minor,
            tap_drill,
            roll_form_drill,
            gauge_diameter,
            gauge_length,
        })
    }

    fn to_json(&self) -> Value {
        let mut v = Map::new();
        for (k, q) in [
            ("pitch", &self.pitch),
            ("tpi", &self.tpi),
            ("tap_drill", &self.tap_drill),
            ("roll_form_drill", &self.roll_form_drill),
            ("gauge_diameter", &self.gauge_diameter),
            ("gauge_length", &self.gauge_length),
        ] {
            if let Some(q) = q {
                // A tpi is a number, written whole when it is (`27`, `11.5`).
                let value = match k {
                    "tpi" if q.number().fract() == 0.0 => json!(q.number() as i64),
                    "tpi" => json!(q.number()),
                    _ => json!(q.text()),
                };
                v.insert(k.into(), value);
            }
        }
        for (k, d) in [("major", &self.major), ("minor", &self.minor)] {
            if let Some(d) = d {
                v.insert(k.into(), d.to_json());
            }
        }
        Value::Object(v)
    }
}

impl FastenerEntry {
    fn from_json(v: &Value, at: &str) -> Result<FastenerEntry> {
        let mut o = Obj::new(v, at)?;
        let mut clearance = BTreeMap::new();
        if let Some(c) = o.take_opt("clearance") {
            let c = c
                .as_object()
                .ok_or_else(|| invalid(&format!("{at}/clearance"), "clearance is by fit"))?;
            for (fit, q) in c {
                let p = format!("{at}/clearance/{}", esc(fit));
                if !FITS.contains(&fit.as_str()) {
                    return Err(invalid(&p, "a fit is close, normal or loose"));
                }
                clearance.insert(fit.clone(), length(q, &p)?);
            }
        }
        let pair = |o: &mut Obj,
                    k: &str,
                    second: &str,
                    angled: bool|
         -> Result<Option<(Quantity, Quantity)>> {
            let Some(x) = o.take_opt(k) else {
                return Ok(None);
            };
            let p = format!("{at}/{k}");
            let mut m = Obj::new(&x, &p)?;
            let d = length(&m.take("diameter")?, &format!("{p}/diameter"))?;
            let s = m.take(second)?;
            let s = if angled {
                angle(&s, &format!("{p}/{second}"))?
            } else {
                length(&s, &format!("{p}/{second}"))?
            };
            m.finish()?;
            Ok(Some((d, s)))
        };
        let counterbore = pair(&mut o, "counterbore", "depth", false)?;
        let countersink = pair(&mut o, "countersink", "angle", true)?;
        let spotface = match o.take_opt("spotface") {
            None => None,
            Some(x) => {
                let p = format!("{at}/spotface");
                let mut m = Obj::new(&x, &p)?;
                let d = length(&m.take("diameter")?, &format!("{p}/diameter"))?;
                m.finish()?;
                Some(d)
            }
        };
        o.finish()?;
        Ok(FastenerEntry {
            clearance,
            counterbore,
            countersink,
            spotface,
        })
    }

    fn to_json(&self) -> Value {
        let mut v = Map::new();
        if !self.clearance.is_empty() {
            let c: Map<String, Value> = self
                .clearance
                .iter()
                .map(|(k, q)| (k.clone(), json!(q.text())))
                .collect();
            v.insert("clearance".into(), Value::Object(c));
        }
        if let Some((d, h)) = &self.counterbore {
            v.insert(
                "counterbore".into(),
                json!({"diameter": d.text(), "depth": h.text()}),
            );
        }
        if let Some((d, a)) = &self.countersink {
            v.insert(
                "countersink".into(),
                json!({"diameter": d.text(), "angle": a.text()}),
            );
        }
        if let Some(d) = &self.spotface {
            v.insert("spotface".into(), json!({"diameter": d.text()}));
        }
        Value::Object(v)
    }
}

/// `shadows_builtin` at `at`, for a built-in standard's size.
fn shadows(standard: &str, size: &str, what: &str, at: &str) -> Error {
    Error::new(
        Code::InvalidDocument,
        format!(
            "{standard} {size}'s {what} is built in: ryucad derives it, so a project table may \
             not restate it; take it out"
        ),
    )
    .with("reason", "shadows_builtin")
    .with("pointer", at)
}

/// Refuses an entry under a built-in standard that restates what it
/// derives: a built-in size's pitch or TPI, its basic diameters, or the
/// limits of a class it has a formula for.
fn check_gap(standard: Standard, size: &str, e: &ThreadEntry, at: &str) -> Result<()> {
    let key = standard.key();
    let Ok(t) = lookup(standard, size, None, None) else {
        // A size the built-in lacks: the project defines it.
        if e.pitch.is_none() && e.tpi.is_none() {
            return Err(invalid(
                at,
                "a size ryucad doesn't build in needs its pitch or tpi",
            ));
        }
        return Ok(());
    };
    // A unified size built in since ryucad 46 may have been the
    // project's: an exact restatement of it reads, and the built-in is
    // used (design 1404, "no existing file moves").
    let widened = !standard.is_pipe()
        && standard != Standard::IsoMetric
        && t.major
            .is_some_and(|m| m.value > ryu_standards::unified::WIDENED_ABOVE);
    let nm = |q: &Quantity| (q.meters() * 1e9).round() as i64;
    let same_tpi = e.tpi.as_ref().is_some_and(|n| {
        ryu_standards::thread::Pitch::Tpi10((n.number() * 10.0).round() as u32) == t.pitch.value
    });
    if e.pitch.is_some() {
        return Err(shadows(key, size, "pitch", &format!("{at}/pitch")));
    }
    if e.tpi.is_some() && !(widened && same_tpi) {
        return Err(shadows(key, size, "tpi", &format!("{at}/tpi")));
    }
    for (k, d) in [("major", &e.major), ("minor", &e.minor)] {
        let p = format!("{at}/{k}");
        match d {
            Some(Diameters::Basic(q)) if t.major.is_some() => {
                let same = k == "major" && t.major.is_some_and(|m| m.value == nm(q));
                if !(widened && same) {
                    return Err(shadows(key, size, k, &p));
                }
            }
            Some(Diameters::Classes(m)) => {
                for (class, [lo, hi]) in m {
                    let Ok(b) = lookup(standard, size, None, Some(class)) else {
                        continue;
                    };
                    let same = match k {
                        "minor" => b
                            .minor
                            .is_some_and(|(a, c)| (a.value, c.value) == (nm(lo), nm(hi))),
                        _ => b.major_min.is_some_and(|a| a.value == nm(lo)),
                    };
                    if !(widened && same) {
                        return Err(shadows(key, size, &format!("{k} in {class}"), &p));
                    }
                }
            }
            _ => {}
        }
    }
    Ok(())
}

impl HoleStandards {
    pub fn from_json(v: &Value) -> Result<HoleStandards> {
        let (plain, notes, first) = strip_notes(v)?;
        let mut o = header(&plain, KIND, FORMAT)?;
        if let Some(at) = first
            && plain["format"].as_u64() == Some(PLAIN_FORMAT)
        {
            return Err(
                invalid(&at, "a note needs format 2: write \"format\": 2")
                    .with("reason", "note_needs_format_2"),
            );
        }
        let mut out = HoleStandards::default();
        if let Some(t) = o.take_opt("threads") {
            let t = t
                .as_object()
                .ok_or_else(|| invalid("/threads", "threads is by standard"))?;
            for (std, sizes) in t {
                let at = format!("/threads/{}", esc(std));
                check_standard(std, &at)?;
                let sizes = sizes
                    .as_object()
                    .ok_or_else(|| invalid(&at, "a standard is by size"))?;
                let mut m = BTreeMap::new();
                for (size, e) in sizes {
                    let p = format!("{at}/{}", esc(size));
                    let entry = ThreadEntry::from_json(e, &p)?;
                    match Standard::parse(std) {
                        Some(b) => check_gap(b, size, &entry, &p)?,
                        None if entry.pitch.is_none() && entry.tpi.is_none() => {
                            return Err(invalid(&p, "a thread size needs its pitch or tpi"));
                        }
                        None => {}
                    }
                    m.insert(size.clone(), entry);
                }
                out.threads.insert(std.clone(), m);
            }
        }
        if let Some(f) = o.take_opt("fasteners") {
            let f = f
                .as_object()
                .ok_or_else(|| invalid("/fasteners", "fasteners is by standard"))?;
            for (std, sizes) in f {
                let at = format!("/fasteners/{}", esc(std));
                check_standard(std, &at)?;
                let sizes = sizes
                    .as_object()
                    .ok_or_else(|| invalid(&at, "a standard is by size"))?;
                let mut m = BTreeMap::new();
                for (size, e) in sizes {
                    let p = format!("{at}/{}", esc(size));
                    m.insert(size.clone(), FastenerEntry::from_json(e, &p)?);
                }
                out.fasteners.insert(std.clone(), m);
            }
        }
        o.finish()?;
        out.notes = notes;
        Ok(out)
    }

    pub fn to_json(&self) -> Value {
        let format = if self.notes.is_empty() {
            PLAIN_FORMAT
        } else {
            FORMAT
        };
        let mut v = json!({"format": format, "kind": KIND});
        if !self.threads.is_empty() {
            v["threads"] = json!(
                self.threads
                    .iter()
                    .map(|(s, m)| {
                        (
                            s.clone(),
                            Value::Object(
                                m.iter().map(|(k, e)| (k.clone(), e.to_json())).collect(),
                            ),
                        )
                    })
                    .collect::<Map<String, Value>>()
            );
        }
        if !self.fasteners.is_empty() {
            v["fasteners"] = json!(
                self.fasteners
                    .iter()
                    .map(|(s, m)| {
                        (
                            s.clone(),
                            Value::Object(
                                m.iter().map(|(k, e)| (k.clone(), e.to_json())).collect(),
                            ),
                        )
                    })
                    .collect::<Map<String, Value>>()
            );
        }
        self.dress(&mut v);
        v
    }

    /// Puts each note back where it stands in `v`, this table's JSON.
    fn dress(&self, v: &mut Value) {
        for (at, n) in &self.notes {
            match at {
                NoteAt::File => v["note"] = json!(n),
                NoteAt::Standard(k, s) => v[k.key()][s]["note"] = json!(n),
                NoteAt::Size(k, s, z) => v[k.key()][s][z]["note"] = json!(n),
                NoteAt::Value(k, s, z, p) => {
                    if let Some(x) = v[k.key()][s][z].pointer_mut(p) {
                        let value = x.take();
                        *x = json!({"value": value, "note": n});
                    }
                }
            }
        }
    }

    /// The note that applies to one value of an entry, the most specific
    /// first: the value's, the size's, the standard's, the file's.
    pub fn note(&self, kind: Kind, standard: &str, size: &str, at: &str) -> Option<&str> {
        let (s, z) = (standard.to_owned(), size.to_owned());
        [
            NoteAt::Value(kind, s.clone(), z.clone(), at.to_owned()),
            NoteAt::Size(kind, s.clone(), z),
            NoteAt::Standard(kind, s),
            NoteAt::File,
        ]
        .iter()
        .find_map(|k| self.notes.get(k))
        .map(String::as_str)
    }

    /// The note of a standard as a whole: its own, else the file's.
    pub fn standard_note(&self, kind: Kind, standard: &str) -> Option<&str> {
        self.notes
            .get(&NoteAt::Standard(kind, standard.to_owned()))
            .or(self.notes.get(&NoteAt::File))
            .map(String::as_str)
    }

    /// One entry with the notes on it (the size's and its values'), as
    /// `standards` shows it; `entry_json` is what a revision hashes.
    pub fn entry_json_noted(&self, kind: Kind, standard: &str, size: &str) -> Option<Value> {
        let mut e = self.entry_json(kind, standard, size)?;
        for (at, n) in &self.notes {
            match at {
                NoteAt::Size(k, s, z) if (*k, s.as_str(), z.as_str()) == (kind, standard, size) => {
                    e["note"] = json!(n);
                }
                NoteAt::Value(k, s, z, p)
                    if (*k, s.as_str(), z.as_str()) == (kind, standard, size) =>
                {
                    if let Some(x) = e.pointer_mut(p) {
                        let value = x.take();
                        *x = json!({"value": value, "note": n});
                    }
                }
                _ => {}
            }
        }
        Some(e)
    }

    pub fn thread(&self, standard: &str, size: &str) -> Option<&ThreadEntry> {
        self.threads.get(standard)?.get(size)
    }

    pub fn fastener(&self, standard: &str, size: &str) -> Option<&FastenerEntry> {
        self.fasteners.get(standard)?.get(size)
    }

    /// One entry as its file holds it, for hashing and `standards`.
    pub fn entry_json(&self, kind: Kind, standard: &str, size: &str) -> Option<Value> {
        match kind {
            Kind::Thread => self.thread(standard, size).map(ThreadEntry::to_json),
            Kind::Fastener => self.fastener(standard, size).map(FastenerEntry::to_json),
        }
    }
}

/// The entries a part's holes read, in a fixed order: each thread's and
/// fastener's (table, standard, size).
pub fn reads<'a>(
    features: impl IntoIterator<Item = &'a super::files::Feature>,
) -> std::collections::BTreeSet<(Kind, String, String)> {
    let mut out = std::collections::BTreeSet::new();
    for f in features {
        let super::files::Feature::Hole(h) = f else {
            continue;
        };
        if let Some(t) = &h.thread {
            out.insert((Kind::Thread, t.standard.clone(), t.size.clone()));
        }
        if let Some(x) = &h.fastener {
            out.insert((Kind::Fastener, x.standard.clone(), x.size.clone()));
        }
    }
    out
}

/// The project's table as read: its bytes and what they hold, or `None`
/// when it has none. Bytes that don't read are kept with the error, so a
/// part reading the table while it's broken hashes them.
pub fn read(src: &dyn Source) -> Result<Option<(Vec<u8>, Result<HoleStandards>)>> {
    let Some(bytes) = src
        .read(HOLE_STANDARDS)
        .map_err(|e| e.with("path", HOLE_STANDARDS))?
    else {
        return Ok(None);
    };
    let bytes = bytes.to_vec();
    let parsed = (|| {
        let text = std::str::from_utf8(&bytes)
            .map_err(|_| Error::new(Code::InvalidJson, format!("{HOLE_STANDARDS} is not UTF-8")))?;
        let v = canonical::parse(text)?;
        if let Some(e) = conflicted(&v, HOLE_STANDARDS) {
            return Err(e);
        }
        HoleStandards::from_json(&v)
    })()
    .map_err(|e| e.with("path", HOLE_STANDARDS));
    Ok(Some((bytes, parsed)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn house() -> Value {
        crate::doc::fixtures::house_standards()
    }

    #[test]
    fn tables_read_and_write_back_canonically() {
        let t = HoleStandards::from_json(&house()).unwrap();
        assert_eq!(t.to_json(), house());
        let cap = t.fastener("house_cap", "M5").unwrap();
        assert_eq!(cap.clearance["normal"].meters(), 0.0056);
        assert_eq!(cap.counterbore.as_ref().unwrap().1.text(), "5.3 mm");
        assert!(t.thread("iso_metric", "M6").unwrap().tap_drill.is_some());
        assert_eq!(
            t.entry_json(Kind::Thread, "npt", "1/8").unwrap(),
            json!({"tap_drill": "8.7 mm"})
        );
        assert!(t.entry_json(Kind::Fastener, "house_cap", "M6").is_none());
        assert_eq!(
            HoleStandards::default().to_json(),
            json!({"format": 1, "kind": KIND})
        );
    }

    #[test]
    fn a_built_in_value_is_never_restated() {
        for (standard, size, key, value) in [
            ("iso_metric", "M6", "pitch", json!("1 mm")),
            ("iso_metric", "M6", "major", json!("6 mm")),
            (
                "iso_metric",
                "M6",
                "minor",
                json!({"6H": ["4.917 mm", "5.153 mm"]}),
            ),
            (
                "unc",
                "1/4",
                "minor",
                json!({"2B": ["0.196 in", "0.207 in"]}),
            ),
            ("npt", "1/8", "tpi", json!(27)),
        ] {
            let mut v = house();
            v["threads"][standard][size][key] = value;
            let e = HoleStandards::from_json(&v).unwrap_err();
            assert_eq!(
                (e.code, e.details["reason"].as_str()),
                (Code::InvalidDocument, Some("shadows_builtin")),
                "{standard} {size} {key}: {e}"
            );
        }
        // What a built-in size lacks is the project's to add: a house tap
        // drill, a roll-form drill, a pipe thread's sizes.
        assert!(HoleStandards::from_json(&house()).is_ok());
    }

    #[test]
    fn a_size_built_in_since_46_may_be_restated_exactly() {
        // #790's workaround: 2-4.5 UNC defined by the project before
        // ryucad built it in. The same values still read.
        let mut v = house();
        v["threads"]["unc"] = json!({"2": {"tpi": 4.5, "major": "2 in", "tap_drill": "1.75 in"}});
        assert!(HoleStandards::from_json(&v).is_ok());
        // A differing value is the project's numbers against H28/2B's.
        v["threads"]["unc"]["2"]["tpi"] = json!(4);
        let e = HoleStandards::from_json(&v).unwrap_err();
        assert_eq!(e.details["reason"], "shadows_builtin", "{e}");
        assert_eq!(e.details["pointer"], "/threads/unc/2/tpi");
        // At 1-3/4 in and below, restating is refused as before.
        let mut v = house();
        v["threads"]["unc"] = json!({"1-3/4": {"tpi": 5}});
        assert_eq!(
            HoleStandards::from_json(&v).unwrap_err().details["reason"],
            "shadows_builtin"
        );
    }

    #[test]
    fn notes_read_at_every_level_and_write_back() {
        let v = crate::doc::fixtures::noted_standards();
        let t = HoleStandards::from_json(&v).unwrap();
        assert_eq!(t.to_json(), v);
        let note = |k, s, z, at| t.note(k, s, z, at);
        assert_eq!(
            note(Kind::Fastener, "house_cap", "M5", "/clearance/normal"),
            Some("ISO 273 medium")
        );
        assert_eq!(
            note(Kind::Fastener, "house_cap", "M5", "/clearance/close"),
            Some("HS-12 table 4, the M5 row")
        );
        assert_eq!(
            note(Kind::Fastener, "house_cap", "M6", "/clearance/close"),
            Some("HS-12 table 4")
        );
        assert_eq!(
            note(Kind::Fastener, "house_flat", "M5", "/clearance/normal"),
            Some("house standard HS-12, rev C")
        );
        assert_eq!(
            note(Kind::Thread, "iso_metric", "M6.5", "/minor/6H/0"),
            Some("HS-12 table 2")
        );
        // The values read as they did without notes.
        let plain = HoleStandards::from_json(&house()).unwrap();
        assert_eq!(t.fasteners, plain.fasteners);
        assert_eq!(t.threads, plain.threads);
        // A table with no note writes format 1, its bytes unchanged.
        assert_eq!(plain.to_json()["format"], 1);
        assert_eq!(format_of(&v), 2);
        assert_eq!(format_of(&house()), 1);
    }

    #[test]
    fn a_note_needs_format_2_and_is_text() {
        let mut v = crate::doc::fixtures::noted_standards();
        v["format"] = json!(1);
        let e = HoleStandards::from_json(&v).unwrap_err();
        assert_eq!(e.code, Code::InvalidDocument);
        assert_eq!(e.details["reason"], "note_needs_format_2");
        assert_eq!(e.details["pointer"], "/note");
        for bad in [
            json!(""),
            json!("a\u{7}b"),
            json!(5),
            json!("x".repeat(501)),
        ] {
            let mut v = crate::doc::fixtures::noted_standards();
            v["fasteners"]["house_cap"]["note"] = bad;
            let e = HoleStandards::from_json(&v).unwrap_err();
            assert_eq!(e.details["pointer"], "/fasteners/house_cap/note", "{e}");
        }
        let mut v = crate::doc::fixtures::noted_standards();
        v["format"] = json!(3);
        assert_eq!(
            HoleStandards::from_json(&v).unwrap_err().code,
            Code::FormatTooNew
        );
    }

    #[test]
    fn an_entry_hashes_without_notes_and_shows_with_them() {
        let t = HoleStandards::from_json(&crate::doc::fixtures::noted_standards()).unwrap();
        let plain = HoleStandards::from_json(&house()).unwrap();
        assert_eq!(
            t.entry_json(Kind::Fastener, "house_cap", "M5"),
            plain.entry_json(Kind::Fastener, "house_cap", "M5")
        );
        let shown = t
            .entry_json_noted(Kind::Fastener, "house_cap", "M5")
            .unwrap();
        assert_eq!(shown["note"], "HS-12 table 4, the M5 row");
        assert_eq!(
            shown["clearance"]["normal"],
            json!({"value": "5.6 mm", "note": "ISO 273 medium"})
        );
    }

    #[test]
    fn bad_tables_say_where() {
        type Edit<'a> = &'a dyn Fn(&mut Value);
        let cases: [(Edit, &str); 4] = [
            (
                &|v| v["threads"]["house_acme"]["T10"]["pitch"] = json!("2"),
                "/threads/house_acme/T10/pitch",
            ),
            (
                &|v| v["threads"]["house_acme"]["T10"]["tpi"] = json!(12),
                "/threads/house_acme/T10",
            ),
            (
                &|v| v["fasteners"]["house_cap"]["M5"]["clearance"] = json!({"snug": "5 mm"}),
                "/fasteners/house_cap/M5/clearance/snug",
            ),
            (
                &|v| v["fasteners"]["House"] = json!({"M5": {}}),
                "/fasteners/House",
            ),
        ];
        for (edit, pointer) in cases {
            let mut v = house();
            edit(&mut v);
            let e = HoleStandards::from_json(&v).unwrap_err();
            assert_eq!(e.details["pointer"], pointer, "{pointer}: {e}");
        }
        let mut v = house();
        v["format"] = json!(3);
        assert_eq!(
            HoleStandards::from_json(&v).unwrap_err().code,
            Code::FormatTooNew
        );
    }
}
