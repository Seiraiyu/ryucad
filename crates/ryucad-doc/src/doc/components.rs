//! The project's component data, `components.json` beside the manifest
//! (ryucad 46.D, design 1404): per series, its family and, per size, the
//! dimensions its part numbers don't encode, filled once per series and
//! size and reused by every length. `components place` reads it; nothing
//! a rebuild does reads it, since a placed component pins every number
//! in its own file. A supplier's numbers reach a project only through
//! this file, never as tables built into ryucad (question 1966).
//!
//! ```json
//! {"format": 1, "kind": "ryucad.components",
//!  "series": {"EDLA": {"family": "socket_head_screw", "supplier": "JLCMC",
//!                      "note": "JLCMC EDLA catalogue p. 3",
//!                      "sizes": {"M3": {"head_diameter": "5.5 mm", "head_height": "3 mm",
//!                                       "socket_across_flats": "2.5 mm",
//!                                       "socket_depth": "1.3 mm"}}}}}
//! ```
//!
//! At format 2 (ryucad 50.B) a size may list `"lengths": ["6 mm", "8 mm"]`,
//! the lengths on sale for a series outside the catalogue, which
//! `fasteners place` chooses from.
//!
//! A size's thread is its `thread` (`STANDARD:SIZE`), else the series'
//! `thread_standard` (`iso_metric` when none) with the size's key.

use super::component::family;
use super::files::{Obj, header, invalid};
use crate::error::Result;
use serde_json::{Map, Value, json};
use std::collections::BTreeMap;

pub const COMPONENTS: &str = "components.json";
pub const KIND: &str = "ryucad.components";
/// Format 2 (ryucad 50.B) adds a size's `lengths`; a file without them
/// stays format 1 and keeps its bytes.
pub const FORMAT: u64 = 2;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct SizeEntry {
    /// As written: a quantity's text or a number, checked when a
    /// component is made from them.
    pub dimensions: BTreeMap<String, Value>,
    pub thread: Option<String>,
    pub ends: Option<Vec<String>>,
    pub note: Option<String>,
    /// The lengths a series outside the catalogue sells this size in, as
    /// written: quantities' text or numbers (format 2, ryucad 50.B).
    pub lengths: Option<Vec<Value>>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct SeriesEntry {
    pub family: String,
    pub supplier: Option<String>,
    pub thread_standard: Option<String>,
    pub note: Option<String>,
    pub sizes: BTreeMap<String, SizeEntry>,
}

impl SeriesEntry {
    /// The thread of size `size`, as `STANDARD:SIZE`, when its family
    /// takes one.
    pub fn thread_of(&self, size: &str) -> Option<String> {
        let f = family(&self.family)?;
        let e = self.sizes.get(size);
        if let Some(t) = e.and_then(|e| e.thread.clone()) {
            return Some(t);
        }
        let ends = e.and_then(|e| e.ends.as_ref());
        let threaded = match f.threaded {
            super::component::Threaded::Ends => ends.is_some_and(|x| x.iter().any(|e| e != "none")),
            _ => true,
        };
        threaded.then(|| {
            format!(
                "{}:{size}",
                self.thread_standard.as_deref().unwrap_or("iso_metric")
            )
        })
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Components {
    pub series: BTreeMap<String, SeriesEntry>,
}

fn text(v: Value, at: &str, what: &str) -> Result<String> {
    v.as_str()
        .filter(|s| !s.is_empty() && s.chars().count() <= 500 && !s.chars().any(char::is_control))
        .map(str::to_owned)
        .ok_or_else(|| invalid(at, &format!("{what} is text of 1 to 500 characters")))
}

/// A table from its JSON, every key checked against its series' family.
pub fn from_json(v: &Value) -> Result<Components> {
    let mut o = header(v, KIND, FORMAT)?;
    let format = v["format"].as_u64().unwrap_or(1);
    let mut out = Components::default();
    let all = o.take_opt("series").unwrap_or_else(|| json!({}));
    let all = all
        .as_object()
        .ok_or_else(|| invalid("/series", "series is an object of series by name"))?;
    for (name, sv) in all {
        let at = format!("/series/{name}");
        let mut s = Obj::new(sv, &at)?;
        let fam_v = s.take("family")?;
        let fam = fam_v.as_str().and_then(family).ok_or_else(|| {
            invalid(&format!("{at}/family"), "family is a component family")
                .with("reason", "unknown_family")
                .with("known", super::component::family_names())
        })?;
        let mut e = SeriesEntry {
            family: fam.name.to_owned(),
            ..SeriesEntry::default()
        };
        e.supplier = s
            .take_opt("supplier")
            .map(|x| text(x, &format!("{at}/supplier"), "a supplier"))
            .transpose()?;
        e.thread_standard = s
            .take_opt("thread_standard")
            .map(|x| text(x, &format!("{at}/thread_standard"), "a thread standard"))
            .transpose()?;
        e.note = s
            .take_opt("note")
            .map(|x| text(x, &format!("{at}/note"), "a note"))
            .transpose()?;
        let sizes = s.take_opt("sizes").unwrap_or_else(|| json!({}));
        let sizes = sizes.as_object().ok_or_else(|| {
            invalid(
                &format!("{at}/sizes"),
                "sizes is an object of sizes by name",
            )
        })?;
        for (size, zv) in sizes {
            let zat = format!("{at}/sizes/{size}");
            let z = zv
                .as_object()
                .ok_or_else(|| invalid(&zat, "a size is an object of dimensions"))?;
            let mut entry = SizeEntry::default();
            for (k, x) in z {
                let kat = format!("{zat}/{k}");
                match k.as_str() {
                    "thread" => entry.thread = Some(text(x.clone(), &kat, "a thread")?),
                    "note" => entry.note = Some(text(x.clone(), &kat, "a note")?),
                    "ends" => {
                        let ends: Option<Vec<String>> = x.as_array().and_then(|a| {
                            a.iter()
                                .map(|e| {
                                    e.as_str()
                                        .filter(|s| super::component::End::parse(s).is_some())
                                        .map(str::to_owned)
                                })
                                .collect()
                        });
                        entry.ends = Some(ends.filter(|e| e.len() == 2).ok_or_else(|| {
                            invalid(&kat, "ends is [bottom, top], each stud, bore or none")
                        })?);
                    }
                    "lengths" => {
                        if format < 2 {
                            return Err(invalid(
                                &kat,
                                "lengths is format 2's: write \"format\": 2 to list a size's lengths",
                            )
                            .with("reason", "lengths_need_format_2"));
                        }
                        let list = x
                            .as_array()
                            .filter(|a| !a.is_empty())
                            .filter(|a| a.iter().all(|l| l.is_string() || l.is_number()))
                            .ok_or_else(|| {
                                invalid(
                                    &kat,
                                    "lengths is a list of quantities: [\"6 mm\", \"8 mm\"]",
                                )
                            })?;
                        entry.lengths = Some(list.clone());
                    }
                    d if fam.required.contains(&d) || fam.optional.contains(&d) => {
                        if !(x.is_string() || x.is_number()) {
                            return Err(invalid(&kat, "a dimension is a quantity: \"5.5 mm\""));
                        }
                        entry.dimensions.insert(k.clone(), x.clone());
                    }
                    _ => {
                        return Err(
                            invalid(&kat, &format!("a {} has no dimension {k}", fam.name))
                                .with("reason", "unknown_dimension"),
                        );
                    }
                }
            }
            e.sizes.insert(size.clone(), entry);
        }
        s.finish()?;
        out.series.insert(name.clone(), e);
    }
    o.finish()?;
    Ok(out)
}

/// The entry to add for series `series`'s size `size`: each missing
/// dimension null.
pub fn skeleton(series: &str, family: &str, size: &str, missing: &[String]) -> Value {
    let dims: Map<String, Value> = missing.iter().map(|m| (m.clone(), Value::Null)).collect();
    json!({"series": {series: {"family": family, "sizes": {size: dims}}}})
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn table() -> Value {
        json!({"format": 1, "kind": "ryucad.components",
               "series": {"EDLA": {"family": "socket_head_screw", "supplier": "JLCMC",
                                   "note": "JLCMC EDLA catalogue p. 3",
                                   "sizes": {"M3": {"head_diameter": "5.5 mm", "head_height": "3 mm",
                                                    "socket_across_flats": "2.5 mm",
                                                    "socket_depth": "1.3 mm"}}},
                          "HGYG": {"family": "rubber_mount", "thread_standard": "iso_metric",
                                   "sizes": {"2015-M6": {"diameter": "20 mm", "height": "15 mm",
                                                         "thread": "iso_metric:M6",
                                                         "ends": ["stud", "stud"]}}}}})
    }

    #[test]
    fn a_table_reads_by_series_and_size() {
        let t = from_json(&table()).unwrap();
        let e = &t.series["EDLA"];
        assert_eq!(e.family, "socket_head_screw");
        assert_eq!(e.supplier.as_deref(), Some("JLCMC"));
        assert_eq!(e.sizes["M3"].dimensions["head_height"], json!("3 mm"));
        assert_eq!(e.thread_of("M3").as_deref(), Some("iso_metric:M3"));
        assert_eq!(
            t.series["HGYG"].thread_of("2015-M6").as_deref(),
            Some("iso_metric:M6")
        );
        assert_eq!(
            t.series["HGYG"].sizes["2015-M6"].ends,
            Some(vec!["stud".into(), "stud".into()])
        );
        let w = from_json(&json!({"format": 1, "kind": "ryucad.components",
            "series": {"EPDA": {"family": "washer", "sizes": {"J-M3": {
                "inner_diameter": "3.2 mm", "outer_diameter": "7 mm", "thickness": "0.5 mm",
                "thread": "iso_metric:M3"}}}}}))
        .unwrap();
        assert_eq!(
            w.series["EPDA"].thread_of("J-M3").as_deref(),
            Some("iso_metric:M3")
        );
    }

    #[test]
    fn a_size_lists_its_lengths_on_sale_at_format_2() {
        let mut v = json!({"format": 2, "kind": "ryucad.components",
            "series": {"ACME": {"family": "socket_head_screw", "supplier": "Acme",
                "sizes": {"M3": {"head_diameter": "5.5 mm", "head_height": "3 mm",
                                 "socket_across_flats": "2.5 mm", "socket_depth": "1.3 mm",
                                 "lengths": ["6 mm", "8 mm", 10]}}}}});
        let t = from_json(&v).unwrap();
        assert_eq!(
            t.series["ACME"].sizes["M3"].lengths,
            Some(vec![json!("6 mm"), json!("8 mm"), json!(10)])
        );
        // At format 1, lengths is refused, naming the format it needs.
        v["format"] = json!(1);
        let e = from_json(&v).unwrap_err();
        assert_eq!(e.details["reason"], "lengths_need_format_2");
        assert_eq!(e.details["pointer"], "/series/ACME/sizes/M3/lengths");
        // An empty list, or a length that isn't a quantity, is refused.
        v["format"] = json!(2);
        v["series"]["ACME"]["sizes"]["M3"]["lengths"] = json!([]);
        assert!(from_json(&v).is_err());
        v["series"]["ACME"]["sizes"]["M3"]["lengths"] = json!([true]);
        assert!(from_json(&v).is_err());
        // Format 1 without lengths reads as it always has.
        assert_eq!(
            from_json(&table()).unwrap().series["EDLA"].sizes["M3"].lengths,
            None
        );
    }

    #[test]
    fn a_table_refuses_what_its_family_doesnt_have() {
        let mut v = table();
        v["series"]["EDLA"]["sizes"]["M3"]["shoe_size"] = json!("9 mm");
        let e = from_json(&v).unwrap_err();
        assert_eq!(e.details["pointer"], "/series/EDLA/sizes/M3/shoe_size");
        let mut v = table();
        v["series"]["EDLA"]["family"] = json!("anvil");
        assert_eq!(
            from_json(&v).unwrap_err().details["reason"],
            "unknown_family"
        );
        let mut v = table();
        v["format"] = json!(3);
        assert!(from_json(&v).is_err(), "too new");
    }

    #[test]
    fn a_skeleton_names_what_to_add() {
        assert_eq!(
            skeleton(
                "EDLA",
                "socket_head_screw",
                "M4",
                &["head_diameter".into(), "socket_depth".into()]
            ),
            json!({"series": {"EDLA": {"family": "socket_head_screw",
                   "sizes": {"M4": {"head_diameter": null, "socket_depth": null}}}}})
        );
    }
}
