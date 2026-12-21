//! Component parts (ryucad 46.D, design 1404): a bought part as a part
//! whose one feature is a `component`, its solid a family's generator's
//! (ryucad's `component` module) from the dimensions the file pins, with
//! its thread, its supplier and part number, and where in the project's
//! `components.json` its numbers came from. Every number is in the file,
//! so the project rebuilds with no catalogue and no `components.json`.
//!
//! ```json
//! {"family": "socket_head_screw",
//!  "dimensions": {"length": "8 mm", "head_diameter": "5.5 mm", "head_height": "3 mm",
//!                 "socket_across_flats": "2.5 mm", "socket_depth": "1.3 mm"},
//!  "thread": {"standard": "iso_metric", "size": "M3"},
//!  "supplier": {"name": "JLCMC", "mpn": "EDLA-S1-M3-L8"},
//!  "series": {"name": "EDLA", "size": "M3"}}
//! ```

use super::files::{Obj, invalid};
use crate::error::Result;
use crate::expr::Env;
use crate::units::{Field, Quantity, Unit};
use serde_json::{Map, Value, json};
use std::collections::BTreeMap;

/// The feature format a component, and a hole whose fastener names a
/// component part, are written at (ryucad 46.D).
pub const FORMAT: u64 = 34;

/// A component placed from a catalogue records which (ryucad 46.E).
pub const CATALOGUE_FORMAT: u64 = 35;

/// The catalogue a component was placed from: its source, its series,
/// and when the machine's cache had fetched that series, if it had.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Catalogue {
    pub source: String,
    pub series: String,
    pub fetched_at: Option<String>,
}

/// Where a family's thread is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Threaded {
    /// A screw's shank.
    External,
    /// A nut's bore.
    Internal,
    /// Each end's: a stud or a tapped bore (a rubber mount's).
    Ends,
    /// None of its own: the thread is the one it fits (a washer's), with
    /// no threaded run and no cosmetic thread (ryucad 50.B).
    Fits,
}

/// A family: its generator's name, the dimensions it takes, and which are
/// angles (the rest are lengths).
#[derive(Debug)]
pub struct Family {
    pub name: &'static str,
    /// What `properties.json`'s `name` starts with for a new part.
    pub title: &'static str,
    pub required: &'static [&'static str],
    pub optional: &'static [&'static str],
    pub angles: &'static [&'static str],
    pub threaded: Threaded,
    /// A screw's: the fastener standard a hole for it reads its
    /// clearance and counterbore diameter from (`hole --fastener-part`).
    pub fastener: Option<&'static str>,
}

const SCREW: &[&str] = &[
    "length",
    "head_diameter",
    "head_height",
    "socket_across_flats",
    "socket_depth",
];

/// The first cut's families (design 1404, Component parts), and the nut
/// and washer (design 1500, ryucad 50.B).
pub const FAMILIES: [Family; 8] = [
    Family {
        name: "socket_head_screw",
        title: "Socket head screw",
        required: SCREW,
        optional: &[],
        angles: &[],
        threaded: Threaded::External,
        fastener: Some("iso4762"),
    },
    Family {
        name: "button_head_screw",
        title: "Button head screw",
        required: SCREW,
        optional: &[],
        angles: &[],
        threaded: Threaded::External,
        fastener: Some("iso7380"),
    },
    Family {
        name: "countersunk_screw",
        title: "Countersunk screw",
        required: &[
            "length",
            "head_diameter",
            "head_angle",
            "socket_across_flats",
            "socket_depth",
        ],
        optional: &[],
        angles: &["head_angle"],
        threaded: Threaded::External,
        fastener: Some("iso10642"),
    },
    Family {
        name: "slot_t_nut",
        title: "Slot T-nut",
        required: &[
            "width",
            "length",
            "height",
            "shoulder_width",
            "shoulder_height",
        ],
        optional: &[],
        angles: &[],
        threaded: Threaded::Internal,
        fastener: None,
    },
    Family {
        name: "press_in_nut",
        title: "Press-in nut",
        required: &[
            "body_diameter",
            "body_height",
            "shank_diameter",
            "shank_height",
        ],
        optional: &[],
        angles: &[],
        threaded: Threaded::Internal,
        fastener: None,
    },
    Family {
        name: "rubber_mount",
        title: "Rubber mount",
        required: &["diameter", "height"],
        optional: &["stud_length", "bore_depth"],
        angles: &[],
        threaded: Threaded::Ends,
        fastener: None,
    },
    Family {
        name: "hex_nut",
        title: "Hex nut",
        required: &["across_flats", "height"],
        optional: &[],
        angles: &[],
        threaded: Threaded::Internal,
        fastener: None,
    },
    Family {
        name: "washer",
        title: "Washer",
        required: &["inner_diameter", "outer_diameter", "thickness"],
        optional: &[],
        angles: &[],
        threaded: Threaded::Fits,
        fastener: None,
    },
];

pub fn family(name: &str) -> Option<&'static Family> {
    FAMILIES.iter().find(|f| f.name == name)
}

pub fn family_names() -> Vec<&'static str> {
    FAMILIES.iter().map(|f| f.name).collect()
}

/// A rubber mount's end: a threaded stud, a tapped bore, or flat.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum End {
    Stud,
    Bore,
    None,
}

impl End {
    pub fn key(self) -> &'static str {
        match self {
            End::Stud => "stud",
            End::Bore => "bore",
            End::None => "none",
        }
    }

    pub fn parse(s: &str) -> Option<End> {
        [End::Stud, End::Bore, End::None]
            .into_iter()
            .find(|e| e.key() == s)
    }
}

/// A component's thread: standard, size, and a pitch or TPI only when
/// not the size's own. Its class is its side's default.
#[derive(Clone, Debug, PartialEq)]
pub struct ComponentThread {
    pub standard: String,
    pub size: String,
    pub pitch: Option<Quantity>,
    pub tpi: Option<Quantity>,
}

impl ComponentThread {
    pub fn to_json(&self) -> Value {
        let mut v = json!({"standard": self.standard, "size": self.size});
        if let Some(p) = &self.pitch {
            v["pitch"] = json!(p.text());
        }
        if let Some(t) = &self.tpi {
            v["tpi"] = json!(t.text());
        }
        v
    }

    fn from_json(v: &Value, default: Unit, env: &Env) -> Result<ComponentThread> {
        let mut o = Obj::new(v, "/thread")?;
        let text = |x: Value, at: &str| {
            x.as_str()
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
                .ok_or_else(|| invalid(at, "a thread's standard and size are text"))
        };
        let standard = text(o.take("standard")?, "/thread/standard")?;
        let size = text(o.take("size")?, "/thread/size")?;
        let q = |x: Option<Value>, field: Field, at: &str| {
            x.map(|x| {
                Quantity::from_json_as(&x, field, &|n| env.get(n))
                    .map_err(|e| e.with("pointer", at))
            })
            .transpose()
        };
        let pitch = q(o.take_opt("pitch"), Field::Length(default), "/thread/pitch")?;
        let tpi = q(o.take_opt("tpi"), Field::Number, "/thread/tpi")?;
        o.finish()?;
        Ok(ComponentThread {
            standard,
            size,
            pitch,
            tpi,
        })
    }

    /// As a hole's thread (no class, depth or drill), for the standards'
    /// lookups.
    pub fn as_hole(&self) -> super::hole::Thread {
        super::hole::Thread {
            standard: self.standard.clone(),
            size: self.size.clone(),
            pitch: self.pitch.clone(),
            tpi: self.tpi.clone(),
            class: None,
            left: false,
            starts: None,
            depth: None,
            drill: super::hole::TapDrill::Rule,
            taper_wall: false,
        }
    }

    /// `STANDARD:SIZE`.
    pub fn text(&self) -> String {
        format!("{}:{}", self.standard, self.size)
    }
}

/// Who sells it and their part number.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Supplier {
    pub name: String,
    pub mpn: String,
    pub url: Option<String>,
}

/// The `components.json` entry its numbers came from, which
/// `components update` reads again.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Series {
    pub name: String,
    pub size: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Component {
    pub family: String,
    pub dimensions: BTreeMap<String, Quantity>,
    /// A rubber mount's `[bottom, top]`; none for every other family.
    pub ends: Option<[End; 2]>,
    pub thread: Option<ComponentThread>,
    pub supplier: Option<Supplier>,
    pub series: Option<Series>,
    pub note: Option<String>,
    /// The catalogue it was placed from (format 35).
    pub catalogue: Option<Catalogue>,
}

fn text_at(v: Value, at: &str, what: &str) -> Result<String> {
    v.as_str()
        .filter(|s| !s.is_empty() && s.chars().count() <= 500 && !s.chars().any(char::is_control))
        .map(str::to_owned)
        .ok_or_else(|| invalid(at, &format!("{what} is text of 1 to 500 characters")))
}

impl Component {
    /// Its family; a component read from a file always has one.
    pub fn family(&self) -> &'static Family {
        family(&self.family).expect("a component's family is checked when read")
    }

    /// Dimension `name` in metres, or radians for an angle.
    pub fn si(&self, name: &str) -> Option<f64> {
        let q = self.dimensions.get(name)?;
        Some(if self.family().angles.contains(&name) {
            q.radians()
        } else {
            q.meters()
        })
    }

    /// The dimensions its family and ends need.
    pub fn needs(family: &Family, ends: Option<[End; 2]>) -> Vec<&'static str> {
        let mut out: Vec<&'static str> = family.required.to_vec();
        if let Some(e) = ends {
            if e.contains(&End::Stud) {
                out.push("stud_length");
            }
            if e.contains(&End::Bore) {
                out.push("bore_depth");
            }
        }
        out
    }

    /// Whether it has a thread at all: a screw or a nut always, a rubber
    /// mount with a stud or a bore.
    pub fn takes_thread(family: &Family, ends: Option<[End; 2]>) -> bool {
        match family.threaded {
            Threaded::External | Threaded::Internal | Threaded::Fits => true,
            Threaded::Ends => ends.is_some_and(|e| e.iter().any(|x| *x != End::None)),
        }
    }

    pub fn fields(&self) -> Value {
        let dims: Map<String, Value> = self
            .dimensions
            .iter()
            .map(|(k, q)| (k.clone(), json!(q.text())))
            .collect();
        let mut v = json!({"family": self.family, "dimensions": dims});
        if let Some(e) = self.ends {
            v["ends"] = json!([e[0].key(), e[1].key()]);
        }
        if let Some(t) = &self.thread {
            v["thread"] = t.to_json();
        }
        if let Some(s) = &self.supplier {
            v["supplier"] = json!({"name": s.name, "mpn": s.mpn});
            if let Some(u) = &s.url {
                v["supplier"]["url"] = json!(u);
            }
        }
        if let Some(s) = &self.series {
            v["series"] = json!({"name": s.name, "size": s.size});
        }
        if let Some(n) = &self.note {
            v["note"] = json!(n);
        }
        if let Some(c) = &self.catalogue {
            v["catalogue"] = json!({"source": c.source, "series": c.series});
            if let Some(t) = &c.fetched_at {
                v["catalogue"]["fetched_at"] = json!(t);
            }
        }
        v
    }

    #[doc(hidden)]
    pub fn from_fields(o: &mut Obj, default: Unit, env: &Env) -> Result<Component> {
        let name = o.take("family")?;
        let fam = name.as_str().and_then(family).ok_or_else(|| {
            invalid(
                "/family",
                &format!("family is one of {}", family_names().join(", ")),
            )
            .with("reason", "unknown_family")
            .with("known", family_names())
        })?;
        let ends = match (fam.threaded, o.take_opt("ends")) {
            (Threaded::Ends, Some(v)) => {
                let e: Vec<End> = v
                    .as_array()
                    .filter(|a| a.len() == 2)
                    .map(|a| {
                        a.iter()
                            .filter_map(|x| x.as_str().and_then(End::parse))
                            .collect()
                    })
                    .unwrap_or_default();
                let [a, b] = e[..] else {
                    return Err(invalid(
                        "/ends",
                        "ends is [bottom, top], each stud, bore or none",
                    ));
                };
                Some([a, b])
            }
            (Threaded::Ends, None) => {
                return Err(invalid(
                    "/ends",
                    "a rubber mount gives its ends: [bottom, top], each stud, bore or none",
                ));
            }
            (_, Some(_)) => {
                return Err(invalid("/ends", &format!("a {} has no ends", fam.name)));
            }
            (_, None) => None,
        };
        let dims_v = o.take("dimensions")?;
        let dims_o = dims_v.as_object().ok_or_else(|| {
            invalid(
                "/dimensions",
                "dimensions is an object of quantities by name",
            )
        })?;
        let mut dimensions = BTreeMap::new();
        for (k, v) in dims_o {
            let at = format!("/dimensions/{k}");
            if !fam.required.contains(&k.as_str()) && !fam.optional.contains(&k.as_str()) {
                let mut known: Vec<&str> = fam.required.to_vec();
                known.extend(fam.optional);
                return Err(
                    invalid(&at, &format!("a {} has no dimension {k}", fam.name))
                        .with("reason", "unknown_dimension")
                        .with("known", known),
                );
            }
            let field = if fam.angles.contains(&k.as_str()) {
                Field::Angle
            } else {
                Field::Length(default)
            };
            let q = Quantity::from_json_as(v, field, &|n| env.get(n))
                .map_err(|e| e.with("pointer", at.clone()))?;
            let si = match field {
                Field::Angle => q.radians(),
                _ => q.meters(),
            };
            if si <= 0.0 || (field == Field::Angle && si >= core::f64::consts::PI) {
                return Err(invalid(
                    &at,
                    &format!(
                        "{k} is greater than zero (an angle under 180 deg), not {}",
                        q.text()
                    ),
                )
                .with("reason", "bad_dimension"));
            }
            dimensions.insert(k.clone(), q);
        }
        let missing: Vec<&str> = Component::needs(fam, ends)
            .into_iter()
            .filter(|k| !dimensions.contains_key(*k))
            .collect();
        if !missing.is_empty() {
            return Err(invalid(
                "/dimensions",
                &format!("a {} needs {}", fam.name, missing.join(", ")),
            )
            .with("reason", "missing_dimensions")
            .with("names", missing));
        }
        let thread = o
            .take_opt("thread")
            .map(|v| ComponentThread::from_json(&v, default, env))
            .transpose()?;
        match (Component::takes_thread(fam, ends), &thread) {
            (true, None) => {
                return Err(
                    invalid("/thread", &format!("a {} gives its thread", fam.name))
                        .with("reason", "needs_thread"),
                );
            }
            (false, Some(_)) => {
                return Err(invalid(
                    "/thread",
                    &format!(
                        "this {} has nothing threaded: take its thread out",
                        fam.name
                    ),
                )
                .with("reason", "takes_no_thread"));
            }
            _ => {}
        }
        let supplier = match o.take_opt("supplier") {
            None => None,
            Some(v) => {
                let mut s = Obj::new(&v, "/supplier")?;
                let name = text_at(s.take("name")?, "/supplier/name", "a supplier's name")?;
                let mpn = text_at(s.take("mpn")?, "/supplier/mpn", "a supplier's part number")?;
                let url = s
                    .take_opt("url")
                    .map(|u| text_at(u, "/supplier/url", "a supplier's URL"))
                    .transpose()?;
                s.finish()?;
                Some(Supplier { name, mpn, url })
            }
        };
        let series = match o.take_opt("series") {
            None => None,
            Some(v) => {
                let mut s = Obj::new(&v, "/series")?;
                let name = text_at(s.take("name")?, "/series/name", "a series' name")?;
                let size = text_at(s.take("size")?, "/series/size", "a series' size")?;
                s.finish()?;
                Some(Series { name, size })
            }
        };
        let note = o
            .take_opt("note")
            .map(|n| text_at(n, "/note", "a note"))
            .transpose()?;
        let catalogue = match o.take_opt("catalogue") {
            None => None,
            Some(v) => {
                let mut c = Obj::new(&v, "/catalogue")?;
                let source = text_at(c.take("source")?, "/catalogue/source", "a catalogue's name")?;
                let series = text_at(c.take("series")?, "/catalogue/series", "a catalogue series")?;
                let fetched_at = c
                    .take_opt("fetched_at")
                    .map(|t| text_at(t, "/catalogue/fetched_at", "when the series was fetched"))
                    .transpose()?;
                c.finish()?;
                Some(Catalogue {
                    source,
                    series,
                    fetched_at,
                })
            }
        };
        Ok(Component {
            family: fam.name.to_owned(),
            dimensions,
            ends,
            thread,
            supplier,
            series,
            note,
            catalogue,
        })
    }
}

/// The expressions in a component's `field`: each dimension, and its
/// thread's pitch and TPI.
pub fn expression_strings<'a>(k: &str, field: &'a mut Value) -> Vec<&'a mut String> {
    match (k, field) {
        ("dimensions", Value::Object(m)) => m
            .values_mut()
            .filter_map(|v| match v {
                Value::String(s) => Some(s),
                _ => None,
            })
            .collect(),
        _ => Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::{Component, Threaded, family, family_names};
    use crate::doc::files::Feature;
    use crate::expr::Env;
    use crate::units::Unit;
    use serde_json::json;

    fn screw() -> serde_json::Value {
        json!({"format": 34, "kind": "ryucad.feature", "type": "component",
               "family": "socket_head_screw",
               "dimensions": {"length": "8 mm", "head_diameter": "5.5 mm", "head_height": "3 mm",
                              "socket_across_flats": "2.5 mm", "socket_depth": "1.3 mm"},
               "thread": {"standard": "iso_metric", "size": "M3"},
               "supplier": {"name": "JLCMC", "mpn": "EDLA-S1-M3-L8"},
               "series": {"name": "EDLA", "size": "M3"}})
    }

    fn read(v: &serde_json::Value) -> crate::error::Result<Feature> {
        Feature::from_json(v, Unit::Mm, &Env::empty())
    }

    #[test]
    fn a_component_reads_and_writes_at_format_34() {
        let f = read(&screw()).unwrap();
        assert_eq!(f.format(), 34);
        assert_eq!(f.to_json(), screw());
        assert_eq!(crate::doc::files::feature_format(&screw()), 34);
        let c = f.component().unwrap();
        assert_eq!(c.family().fastener, Some("iso4762"));
        assert!((c.si("head_height").unwrap() - 0.003).abs() < 1e-15);
    }

    #[test]
    fn missing_and_unknown_dimensions_are_named() {
        let mut v = screw();
        v["dimensions"]
            .as_object_mut()
            .unwrap()
            .remove("socket_depth");
        let e = read(&v).unwrap_err();
        assert_eq!(e.details["reason"], "missing_dimensions");
        assert_eq!(e.details["names"], json!(["socket_depth"]));
        let mut v = screw();
        v["dimensions"]["shoe_size"] = json!("9 mm");
        let e = read(&v).unwrap_err();
        assert_eq!(e.details["reason"], "unknown_dimension");
        assert_eq!(e.details["pointer"], "/dimensions/shoe_size");
        let mut v = screw();
        v["family"] = json!("anvil");
        assert_eq!(read(&v).unwrap_err().details["reason"], "unknown_family");
        // A screw has a thread.
        let mut v = screw();
        v.as_object_mut().unwrap().remove("thread");
        assert_eq!(read(&v).unwrap_err().details["reason"], "needs_thread");
    }

    #[test]
    fn a_rubber_mounts_ends_say_which_dimensions_it_needs() {
        let mut v = json!({"format": 34, "kind": "ryucad.feature", "type": "component",
            "family": "rubber_mount", "ends": ["stud", "bore"],
            "dimensions": {"diameter": "20 mm", "height": "15 mm", "stud_length": "18 mm",
                           "bore_depth": "6 mm"},
            "thread": {"standard": "iso_metric", "size": "M6"}});
        assert!(read(&v).is_ok());
        v["dimensions"]
            .as_object_mut()
            .unwrap()
            .remove("bore_depth");
        assert_eq!(
            read(&v).unwrap_err().details["names"],
            json!(["bore_depth"])
        );
        v["ends"] = json!(["none", "none"]);
        v["dimensions"]
            .as_object_mut()
            .unwrap()
            .remove("stud_length");
        // No stud, no bore: no thread.
        assert_eq!(read(&v).unwrap_err().details["reason"], "takes_no_thread");
        v.as_object_mut().unwrap().remove("thread");
        assert!(read(&v).is_ok());
        v.as_object_mut().unwrap().remove("ends");
        assert_eq!(read(&v).unwrap_err().details["pointer"], "/ends");
    }

    #[test]
    fn an_angle_is_an_angle_and_a_length_a_length() {
        let v = json!({"format": 34, "kind": "ryucad.feature", "type": "component",
            "family": "countersunk_screw",
            "dimensions": {"length": "10 mm", "head_diameter": "6 mm", "head_angle": "90 deg",
                           "socket_across_flats": "2 mm", "socket_depth": "1.5 mm"},
            "thread": {"standard": "iso_metric", "size": "M3"}});
        let f = read(&v).unwrap();
        let c = f.component().unwrap();
        assert!((c.si("head_angle").unwrap() - core::f64::consts::FRAC_PI_2).abs() < 1e-15);
        let mut w = v.clone();
        w["dimensions"]["head_angle"] = json!("6 mm");
        assert!(read(&w).is_err());
        let mut w = v.clone();
        w["dimensions"]["length"] = json!("0 mm");
        assert!(read(&w).is_err());
    }
    #[test]
    fn a_component_from_the_catalogue_says_so_at_format_35() {
        let mut v = screw();
        v["format"] = json!(35);
        v["catalogue"] =
            json!({"source": "jlcmc", "series": "EDLA", "fetched_at": "2025-12-06T05:46:40Z"});
        assert_eq!(crate::doc::files::feature_format(&v), 35);
        let f = read(&v).unwrap();
        assert_eq!(f.format(), 35);
        assert_eq!(f.to_json(), v);
        let c = f.component().unwrap().catalogue.clone().unwrap();
        assert_eq!((c.source.as_str(), c.series.as_str()), ("jlcmc", "EDLA"));
        // fetched_at is left out when the series wasn't in the cache.
        v["catalogue"].as_object_mut().unwrap().remove("fetched_at");
        assert_eq!(read(&v).unwrap().to_json(), v);
        // Nothing else goes in it.
        v["catalogue"]["price"] = json!("0.0105");
        assert!(read(&v).is_err());
        // A component without one keeps format 34 and its bytes.
        assert_eq!(read(&screw()).unwrap().format(), 34);
    }

    #[test]
    fn a_hex_nut_and_a_washer_are_families_with_their_threads() {
        let nut = family("hex_nut").unwrap();
        assert_eq!(nut.required, ["across_flats", "height"]);
        assert_eq!(nut.threaded, Threaded::Internal);
        assert_eq!(nut.fastener, None);
        let w = family("washer").unwrap();
        assert_eq!(
            w.required,
            ["inner_diameter", "outer_diameter", "thickness"]
        );
        assert_eq!(w.threaded, Threaded::Fits);
        assert!(Component::takes_thread(w, None));
        // A washer records the thread it fits, as any threaded family does.
        let f = read(
            &json!({"format": 34, "kind": "ryucad.feature", "type": "component",
            "family": "washer", "thread": {"standard": "iso_metric", "size": "M3"},
            "dimensions": {"inner_diameter": "3.2 mm", "outer_diameter": "7 mm",
                           "thickness": "0.5 mm"}}),
        )
        .unwrap();
        let c = f.component().unwrap();
        assert_eq!(c.thread.as_ref().unwrap().text(), "iso_metric:M3");
        assert_eq!(family_names().len(), 8);
    }

    /// The fuzz corpus's 46.D seeds read (nightly isn't needed to know).
    #[test]
    fn the_fuzz_seeds_read() {
        let root =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fuzz/corpus/feature");
        let read = |f: &str| -> serde_json::Value {
            serde_json::from_slice(&std::fs::read(root.join(f)).unwrap()).unwrap()
        };
        for f in [
            "component-shcs.json",
            "component-mount.json",
            "hole-fastener-part.json",
        ] {
            let p = [("d".to_owned(), crate::expr::Expr::parse("6 mm").unwrap())].into();
            let v = read(f);
            let feature = Feature::from_json(&v, Unit::Mm, &Env::new(&p))
                .unwrap_or_else(|e| panic!("{f}: {e}"));
            assert_eq!(feature.format(), 34, "{f}");
        }
        crate::doc::components::from_json(&read("components.json")).unwrap();
    }
}
