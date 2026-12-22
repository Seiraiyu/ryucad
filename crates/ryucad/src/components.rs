//! `components place`, `components update` and `components families`
//! (ryucad 46.D, design 1404): a bought part placed in one call. Its
//! numbers come from the project's `components.json` (by series and
//! size) and what the request gives, the given winning; what is still
//! missing is refused with the entry to add (`needs_component_data`).
//! A bare part number is read by the catalogue's decoders (ryucad 46.E):
//! its series and size, and the dimensions it says.

use crate::doc::components::{COMPONENTS, Components, skeleton};
use crate::doc::id::Id;
use crate::error::{Code, Error, Result};
use serde_json::{Map, Value, json};

pub mod cache;
pub mod catalogue;
pub mod jlcmc;
pub mod net;
pub mod nuxt;
pub mod prices;
pub mod sync;

/// What a place or an update asks for.
#[derive(Clone, Debug, Default)]
pub struct Ask {
    /// A part number, or `SERIES:SIZE`.
    pub source: String,
    pub series: Option<String>,
    pub size: Option<String>,
    pub family: Option<String>,
    pub dimensions: Map<String, Value>,
    pub thread: Option<String>,
    pub ends: Option<Vec<String>>,
    pub supplier: Option<String>,
}

/// A component's fields as a request writes them, its part number, and
/// where each dimension came from.
#[derive(Clone, Debug)]
pub struct Resolved {
    pub fields: Value,
    pub mpn: Option<String>,
    pub sources: Map<String, Value>,
}

/// `needs_component_data`: what is missing and, for a series, the entry
/// to add to components.json.
pub fn needs_data(
    family: &str,
    at: Option<(&str, &str)>,
    missing: Vec<String>,
    datasheet: Option<String>,
) -> Error {
    let pdf = datasheet
        .as_ref()
        .map(|d| format!(" ({d})"))
        .unwrap_or_default();
    let what = match at {
        Some((s, z)) => format!("{s} {z}"),
        None => format!("this {family}"),
    };
    let mut e = Error::new(
        Code::InvalidParam,
        format!(
            "{what} needs {}: ryucad ships each family's generator, never a supplier's dimension \
             tables. Take the values from the part's datasheet or the supplier's catalogue page{pdf}, \
             then add them to {COMPONENTS} once per series and size (the entry given) or give \
             them with --dimension NAME=VALUE.",
            missing.join(", ")
        ),
    )
    .with("reason", "needs_component_data")
    .with("family", family)
    .with("missing", &missing)
    .with("file", COMPONENTS)
    .with(
        "hint",
        format!("add `entry` to {COMPONENTS}, or give each with --dimension NAME=VALUE"),
    );
    if let Some((s, z)) = at {
        e = e
            .with("series", s)
            .with("size", z)
            .with("entry", skeleton(s, family, z, &missing));
    }
    if let Some(d) = datasheet {
        e = e.with("datasheet", d);
    }
    e
}

/// `component_series_unsupported`: a part number no decoder reads.
fn unsupported(mpn: &str) -> Error {
    let series = mpn.split('-').next().unwrap_or(mpn);
    let decoded: Vec<&str> = CONNECTORS
        .iter()
        .flat_map(|c| c.decoded.iter().copied())
        .collect();
    Error::new(
        Code::ComponentSeriesUnsupported,
        format!(
            "no decoder reads {mpn} (series {series}; ryucad reads {}): give --series and --size \
             (its entry in {COMPONENTS}), or --family and each of its dimensions with --dimension NAME=VALUE",
            decoded.join(", ")
        ),
    )
    .with("mpn", mpn)
    .with("series", series)
    .with("decoded", &decoded)
    .with("known", crate::doc::component::family_names())
}

/// The part ID a part number gives: lower-cased, every run of other
/// characters one `-`, trimmed; none when nothing is left.
pub fn part_from_mpn(mpn: &str) -> Option<Id> {
    let mut s = String::new();
    for c in mpn.chars() {
        let c = c.to_ascii_lowercase();
        if c.is_ascii_alphanumeric() || c == '_' {
            s.push(c);
        } else if !s.ends_with('-') {
            s.push('-');
        }
    }
    let s = s.trim_matches('-');
    let s: String = s.chars().take(63).collect();
    Id::parse(s.trim_end_matches('-'), "part").ok()
}

/// What a decoder reads from a part number: its series and size (the
/// `components.json` key), its family, and the dimensions, thread and
/// ends the number itself says. Everything else comes from
/// components.json.
#[derive(Clone, Debug, PartialEq)]
pub struct Decoded {
    pub series: String,
    pub size: String,
    pub family: &'static str,
    pub dimensions: Map<String, Value>,
    pub thread: Option<String>,
    pub ends: Option<[&'static str; 2]>,
}

/// A catalogue source. Each is one module, and this is all the rest of
/// ryucad knows of it.
pub struct Connector {
    /// Its name in the cache and in a component's `catalogue.source`.
    pub name: &'static str,
    /// The supplier name a placed part records.
    pub supplier: &'static str,
    /// Its site.
    pub site: &'static str,
    /// The series its decoders read, which a plain sync fetches.
    pub decoded: &'static [&'static str],
    pub decode: fn(&str) -> Option<Decoded>,
    /// A series' catalogue PDF.
    pub datasheet: fn(&str) -> String,
    /// Every series its site lists, read from `base`.
    pub index: fn(&dyn ryueda_parts::fetch::Fetch, &str, &sync::Pace) -> Result<cache::Index>,
    /// One series read from `base`: its pages, whole.
    pub series: fn(
        &dyn ryueda_parts::fetch::Fetch,
        &str,
        &sync::Pace,
        &str,
        &cache::Listed,
    ) -> Result<cache::Series>,
}

/// Every catalogue source.
pub static CONNECTORS: [Connector; 1] = [jlcmc::CONNECTOR];

/// The source named `name`.
pub fn connector(name: &str) -> Option<&'static Connector> {
    CONNECTORS.iter().find(|c| c.name == name)
}

/// The connector that decodes series `series`, if any does.
pub fn connector_of_series(series: &str) -> Option<&'static Connector> {
    CONNECTORS.iter().find(|c| c.decoded.contains(&series))
}

/// The source of a supplier's name, as a placed part records it (case aside).
pub fn by_supplier(supplier: &str) -> Option<&'static Connector> {
    CONNECTORS.iter().find(|c| {
        c.supplier.eq_ignore_ascii_case(supplier) || c.name.eq_ignore_ascii_case(supplier)
    })
}

/// The source whose decoder reads `mpn`, and what it reads.
pub fn decode(mpn: &str) -> Option<(&'static Connector, Decoded)> {
    CONNECTORS.iter().find_map(|c| Some((c, (c.decode)(mpn)?)))
}

/// The component `ask` describes, from `table` and what it gives.
pub fn resolve(table: Option<&Components>, ask: &Ask) -> Result<Resolved> {
    let (mpn, series, size) = match ask.source.split_once(':') {
        Some((s, z)) => (None, Some(s.to_owned()), Some(z.to_owned())),
        None => (
            Some(ask.source.clone()),
            ask.series.clone(),
            ask.size.clone(),
        ),
    };
    // A part number alone: the catalogue's decoders read it (ryucad 46.E).
    let decoded = match (&mpn, &series, &size, &ask.family) {
        (Some(m), None, None, None) => Some(decode(m).ok_or_else(|| unsupported(m))?),
        _ => None,
    };
    let (series, size) = match &decoded {
        Some((_, d)) => (Some(d.series.clone()), Some(d.size.clone())),
        None => (series, size),
    };
    let at = match (&series, &size) {
        (Some(s), Some(z)) => Some((s.as_str(), z.as_str())),
        (Some(_), None) | (None, Some(_)) => {
            return Err(
                Error::new(Code::InvalidParam, "give --series and --size together")
                    .with("param", if series.is_some() { "size" } else { "series" }),
            );
        }
        // A family and its dimensions (a bare part number was read above).
        (None, None) => None,
    };
    let entry = at.and_then(|(s, z)| table.and_then(|t| t.series.get(s)).map(|e| (s, z, e)));
    if let (Some((s, z)), None, None) = (at, entry, &decoded) {
        let family = ask.family.clone().unwrap_or_else(|| "component".into());
        return Err(needs_data(
            &family,
            Some((s, z)),
            vec!["family".into()],
            None,
        ));
    }
    let datasheet = decoded.as_ref().map(|(c, d)| (c.datasheet)(&d.series));
    let family_name = ask
        .family
        .clone()
        .or_else(|| entry.map(|(_, _, e)| e.family.clone()))
        .or_else(|| decoded.as_ref().map(|(_, d)| d.family.to_owned()))
        .expect("a family, a series or a decoded part number");
    let fam = crate::doc::component::family(&family_name).ok_or_else(|| {
        Error::new(
            Code::InvalidParam,
            format!("there is no component family {family_name}"),
        )
        .with("param", "family")
        .with("known", crate::doc::component::family_names())
    })?;
    let at_size = entry.and_then(|(_, z, e)| e.sizes.get(z));
    let mut dims = Map::new();
    let mut sources = Map::new();
    if let Some(z) = at_size {
        for (k, v) in &z.dimensions {
            dims.insert(k.clone(), v.clone());
            sources.insert(k.clone(), json!(COMPONENTS));
        }
    }
    if let Some((_, d)) = &decoded {
        for (k, v) in &d.dimensions {
            dims.insert(k.clone(), v.clone());
            sources.insert(k.clone(), json!("part_number"));
        }
    }
    for (k, v) in &ask.dimensions {
        dims.insert(k.clone(), v.clone());
        sources.insert(k.clone(), json!("given"));
    }
    let ends = ask
        .ends
        .clone()
        .or_else(|| at_size.and_then(|z| z.ends.clone()))
        .or_else(|| {
            decoded
                .as_ref()
                .and_then(|(_, d)| d.ends.map(|e| e.iter().map(|x| x.to_string()).collect()))
        });
    let ends_parsed = ends.as_ref().and_then(|e| {
        let v: Option<Vec<crate::doc::component::End>> = e
            .iter()
            .map(|x| crate::doc::component::End::parse(x))
            .collect();
        v.and_then(|v| <[_; 2]>::try_from(v).ok())
    });
    let mut missing: Vec<String> = crate::doc::component::Component::needs(fam, ends_parsed)
        .into_iter()
        .filter(|k| !dims.contains_key(*k))
        .map(str::to_owned)
        .collect();
    let thread = ask
        .thread
        .clone()
        // A size's own thread, then the part number's, and only then
        // the size's name (`M3`): a decoded size such as `N-6-M3` is no
        // thread.
        .or_else(|| at_size.and_then(|z| z.thread.clone()))
        .or_else(|| decoded.as_ref().and_then(|(_, d)| d.thread.clone()))
        .or_else(|| entry.and_then(|(_, z, e)| e.thread_of(z)));
    if crate::doc::component::Component::takes_thread(fam, ends_parsed) && thread.is_none() {
        missing.push("thread".into());
    }
    if fam.threaded == crate::doc::component::Threaded::Ends && ends.is_none() {
        missing.push("ends".into());
    }
    if !missing.is_empty() {
        missing.sort();
        return Err(needs_data(fam.name, at, missing, datasheet));
    }
    let mut fields = json!({"family": fam.name, "dimensions": dims});
    if let Some(t) = &thread {
        let (standard, size) = t.split_once(':').ok_or_else(|| {
            Error::new(
                Code::InvalidParam,
                "a thread is STANDARD:SIZE, such as iso_metric:M3",
            )
            .with("param", "thread")
        })?;
        fields["thread"] = json!({"standard": standard, "size": size});
    }
    if let Some(e) = &ends {
        fields["ends"] = json!(e);
    }
    if let Some(m) = &mpn {
        let name = ask
            .supplier
            .clone()
            .or_else(|| entry.and_then(|(_, _, e)| e.supplier.clone()))
            .or_else(|| decoded.as_ref().map(|(c, _)| c.supplier.to_owned()))
            .ok_or_else(|| {
                Error::new(
                    Code::InvalidParam,
                    format!(
                        "{m} needs its supplier: give --supplier NAME, or the series' \"supplier\" in {COMPONENTS}"
                    ),
                )
                .with("param", "supplier")
            })?;
        fields["supplier"] = json!({"name": name, "mpn": m});
    }
    if let Some((s, z)) = at
        && (entry.is_some() || decoded.is_some())
    {
        fields["series"] = json!({"name": s, "size": z});
    }
    if let Some((_, z, e)) = entry
        && let Some(n) = e
            .sizes
            .get(z)
            .and_then(|z| z.note.clone())
            .or_else(|| e.note.clone())
    {
        fields["note"] = json!(n);
    }
    if let Some((c, d)) = &decoded {
        fields["catalogue"] = json!({"source": c.name, "series": d.series});
    }
    Ok(Resolved {
        fields,
        mpn,
        sources,
    })
}
/// A `components.place`.
pub struct Place {
    pub ask: Ask,
    pub into: String,
    pub part: Option<String>,
    pub id: Option<String>,
    pub placement: Option<crate::proto::PlacementArg>,
    pub expected: Option<String>,
    pub dry_run: bool,
}

/// The project's components.json, if it has one. Nothing a rebuild does
/// reads it, so it is read from the folder when a component is placed or
/// updated.
pub fn table(session: &crate::session::Session) -> Result<Option<Components>> {
    let path = session.root().join(COMPONENTS);
    let bytes = match std::fs::read(&path) {
        Ok(b) => b,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => {
            return Err(Error::new(Code::Io, format!("{COMPONENTS}: {e}")).with("path", COMPONENTS));
        }
    };
    let v: Value = serde_json::from_slice(&bytes).map_err(|e| {
        Error::new(Code::InvalidJson, format!("{COMPONENTS}: {e}")).with("path", COMPONENTS)
    })?;
    crate::doc::components::from_json(&v)
        .map(Some)
        .map_err(|e| e.with("path", COMPONENTS))
}

/// Part `p`'s component feature, if it is a component part.
pub fn component_of(
    p: &crate::doc::project::Part,
) -> Option<(&Id, &crate::doc::component::Component)> {
    p.order().iter().find_map(|fid| {
        let c = p.features.get(fid)?.as_ref().ok()?.component()?;
        Some((fid, c))
    })
}

/// A new component part's name: its family's title, thread and, for a
/// screw, length: `Socket head screw M3 x 8 mm`.
pub fn title(fields: &Value) -> String {
    let fam = crate::doc::component::family(fields["family"].as_str().unwrap_or_default());
    let mut s = fam.map_or("Component", |f| f.title).to_owned();
    if let Some(z) = fields["thread"]["size"].as_str() {
        s.push_str(&format!(" {z}"));
    }
    if fam.is_some_and(|f| f.fastener.is_some())
        && let Some(l) = fields["dimensions"]["length"].as_str()
    {
        s.push_str(&format!(" x {l}"));
    }
    s
}

/// A hole's `fastener` from component part `part`: its family's hole
/// standard, its thread's size, and its head pinned for the hole's form
/// (`counterbore`: its height; else its diameter and angle).
pub fn fastener_of(
    project: &crate::doc::project::Project,
    part: &str,
    counterbore: bool,
) -> Result<Value> {
    let pid = crate::part::part_id(part)?;
    let refuse = |why: &str| {
        Error::new(
            Code::InvalidParam,
            format!("{pid} {why}: a fastener part is a placed screw"),
        )
        .with("reason", "not_a_fastener_part")
        .with("param", "fastener_part")
        .with("part", &pid)
    };
    let p = project.part(&pid)?;
    let (_, c) = component_of(p).ok_or_else(|| refuse("isn't a component part"))?;
    let standard = c.family().fastener.ok_or_else(|| refuse("isn't a screw"))?;
    let size = c
        .thread
        .as_ref()
        .map(|t| t.size.clone())
        .ok_or_else(|| refuse("has no thread"))?;
    // Each head size as the hole pins it: its text when a literal, else
    // its value as the component's part evaluates it (an expression there
    // names that part's parameters, which the hole's part hasn't).
    let pinned = |name: &str| -> Option<Value> {
        let q = c.dimensions.get(name)?;
        if q.is_literal() {
            return Some(json!(q.text()));
        }
        Some(json!(if c.family().angles.contains(&name) {
            let deg = q.radians() * 180.0 / core::f64::consts::PI;
            format!("{} deg", (deg * 1e9).round() / 1e9)
        } else {
            format!(
                "{} mm",
                ryu_standards::mm_decimal((q.meters() * 1e9).round() as i64)
            )
        }))
    };
    let head = match counterbore {
        true if c.dimensions.contains_key("head_height") => {
            json!({"height": pinned("head_height")})
        }
        false if c.dimensions.contains_key("head_angle") => {
            json!({"sink": {"diameter": pinned("head_diameter"), "angle": pinned("head_angle")}})
        }
        true => return Err(refuse("has no head height to counterbore by")),
        false => return Err(refuse("has no head angle to countersink by")),
    };
    Ok(json!({"standard": standard, "size": size, "part": {"part": pid, "head": head}}))
}

/// `components.families`.
pub fn families() -> Value {
    use crate::doc::component::{FAMILIES, Threaded};
    json!({"families": FAMILIES.iter().map(|f| json!({
        "family": f.name, "title": f.title, "required": f.required, "optional": f.optional,
        "angles": f.angles, "fastener": f.fastener,
        "thread": match f.threaded {
            Threaded::External => "external",
            Threaded::Internal => "internal",
            Threaded::Ends => "ends",
            Threaded::Fits => "fits",
        },
    })).collect::<Vec<_>>()})
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn families_say_a_washers_thread_is_what_it_fits() {
        let v = families();
        let f = v["families"].as_array().unwrap();
        assert_eq!(f.len(), 8);
        let w = f.iter().find(|x| x["family"] == "washer").unwrap();
        assert_eq!(w["thread"], "fits");
        let n = f.iter().find(|x| x["family"] == "hex_nut").unwrap();
        assert_eq!(n["thread"], "internal");
    }

    fn table() -> Components {
        crate::doc::components::from_json(&json!({"format": 1, "kind": "ryucad.components",
            "series": {"EDLA": {"family": "socket_head_screw", "supplier": "JLCMC",
                "note": "JLCMC EDLA catalogue p. 3",
                "sizes": {"M3": {"head_diameter": "5.5 mm", "head_height": "3 mm",
                                 "socket_across_flats": "2.5 mm", "socket_depth": "1.3 mm"}}}}}))
        .unwrap()
    }

    fn ask(source: &str) -> Ask {
        Ask {
            source: source.into(),
            ..Ask::default()
        }
    }

    #[test]
    fn a_series_size_and_a_length_make_a_component() {
        let t = table();
        let mut a = ask("EDLA-S1-M3-L8");
        a.series = Some("EDLA".into());
        a.size = Some("M3".into());
        a.dimensions.insert("length".into(), json!("8 mm"));
        let r = resolve(Some(&t), &a).unwrap();
        assert_eq!(r.mpn.as_deref(), Some("EDLA-S1-M3-L8"));
        assert_eq!(r.fields["family"], "socket_head_screw");
        assert_eq!(
            r.fields["thread"],
            json!({"standard": "iso_metric", "size": "M3"})
        );
        assert_eq!(
            r.fields["supplier"],
            json!({"name": "JLCMC", "mpn": "EDLA-S1-M3-L8"})
        );
        assert_eq!(r.fields["series"], json!({"name": "EDLA", "size": "M3"}));
        assert_eq!(r.fields["note"], "JLCMC EDLA catalogue p. 3");
        assert_eq!(r.sources["length"], "given");
        assert_eq!(r.sources["head_height"], "components.json");
    }

    #[test]
    fn what_is_missing_comes_back_as_an_entry_to_add() {
        let t = table();
        let e = resolve(Some(&t), &ask("EDLA:M3")).unwrap_err();
        assert_eq!(e.details["reason"], "needs_component_data");
        assert_eq!(e.details["missing"], json!(["length"]));
        let e = resolve(Some(&t), &ask("EDLA:M4")).unwrap_err();
        assert_eq!(e.details["reason"], "needs_component_data");
        assert_eq!(e.details["file"], "components.json");
        assert_eq!(
            e.details["entry"],
            json!({"series": {"EDLA": {"family": "socket_head_screw", "sizes": {"M4": {
                "head_diameter": null, "head_height": null, "length": null,
                "socket_across_flats": null, "socket_depth": null}}}}})
        );
        let m = e.message.to_lowercase();
        for w in ["datasheet", "components.json", "--dimension"] {
            assert!(m.contains(w), "{w}: {}", e.message);
        }
        // A series the table hasn't.
        let e = resolve(Some(&t), &ask("XYZ:M3")).unwrap_err();
        assert_eq!(e.details["reason"], "needs_component_data");
        assert_eq!(e.details["series"], "XYZ");
    }

    #[test]
    fn a_decoded_part_number_places_with_no_flags_once_components_json_has_the_rest() {
        // Nothing in components.json: the entry to add, with the datasheet.
        let e = resolve(None, &ask("EDLA-S1-M3-L8")).unwrap_err();
        assert_eq!(e.details["reason"], "needs_component_data");
        assert_eq!(
            e.details["missing"],
            json!([
                "head_diameter",
                "head_height",
                "socket_across_flats",
                "socket_depth"
            ])
        );
        assert_eq!(
            e.details["entry"]["series"]["EDLA"]["family"],
            "socket_head_screw"
        );
        assert!(
            e.details["datasheet"]
                .as_str()
                .unwrap()
                .contains("serialCode=EDLA")
        );
        assert!(e.message.contains("serialCode=EDLA"), "{}", e.message);
        let t =
            crate::doc::components::from_json(&json!({"format": 1, "kind": "ryucad.components",
            "series": {"EDLA": {"family": "socket_head_screw", "sizes": {"M3": {
                "head_diameter": "5.5 mm", "head_height": "3 mm",
                "socket_across_flats": "2.5 mm", "socket_depth": "1.3 mm"}}}}}))
            .unwrap();
        let r = resolve(Some(&t), &ask("EDLA-S1-M3-L8")).unwrap();
        assert_eq!(r.fields["family"], "socket_head_screw");
        assert_eq!(r.fields["dimensions"]["length"], "8 mm");
        assert_eq!(r.sources["length"], "part_number");
        assert_eq!(r.sources["head_diameter"], "components.json");
        assert_eq!(
            r.fields["thread"],
            json!({"standard": "iso_metric", "size": "M3"})
        );
        assert_eq!(
            r.fields["supplier"],
            json!({"name": "JLCMC", "mpn": "EDLA-S1-M3-L8"})
        );
        assert_eq!(r.fields["series"], json!({"name": "EDLA", "size": "M3"}));
        assert_eq!(
            r.fields["catalogue"],
            json!({"source": "jlcmc", "series": "EDLA"})
        );
        // What is given still wins.
        let mut a = ask("EDLA-S1-M3-L8");
        a.dimensions.insert("length".into(), json!("9 mm"));
        let r = resolve(Some(&t), &a).unwrap();
        assert_eq!(
            (
                r.fields["dimensions"]["length"].as_str(),
                r.sources["length"].as_str()
            ),
            (Some("9 mm"), Some("given"))
        );
        // A rubber mount's ends and stud are in its number; its bore isn't.
        let e = resolve(None, &ask("HGYG-Z-2015-M6-L18")).unwrap_err();
        assert_eq!(e.details["missing"], json!(["bore_depth"]));
        let mut a = ask("HGYG-Z-2015-M6-L18");
        a.dimensions.insert("bore_depth".into(), json!("6 mm"));
        let r = resolve(None, &a).unwrap();
        assert_eq!(r.fields["ends"], json!(["stud", "bore"]));
        assert_eq!(r.fields["dimensions"]["diameter"], "20 mm");
        // A T-nut and a press-in nut need only components.json's numbers.
        let e = resolve(None, &ask("TPAA-N-6-M3")).unwrap_err();
        assert_eq!(
            e.details["entry"]["series"]["TPAA"]["sizes"]["N-6-M3"]
                .as_object()
                .unwrap()
                .len(),
            e.details["missing"].as_array().unwrap().len()
        );
        // Its thread is the number's M3, never the size's name.
        let t =
            crate::doc::components::from_json(&json!({"format": 1, "kind": "ryucad.components",
            "series": {"TPAA": {"family": "slot_t_nut", "sizes": {"N-6-M3": {
                "width": "10 mm", "length": "10 mm", "height": "4 mm",
                "shoulder_width": "6 mm", "shoulder_height": "1.5 mm"}}}}}))
            .unwrap();
        let r = resolve(Some(&t), &ask("TPAA-N-6-M3")).unwrap();
        assert_eq!(
            r.fields["thread"],
            json!({"standard": "iso_metric", "size": "M3"})
        );
    }

    #[test]
    fn a_part_number_alone_names_both_ways_to_place_it() {
        let e = resolve(None, &ask("DSBA-12-50")).unwrap_err();
        assert_eq!(e.code, crate::error::Code::ComponentSeriesUnsupported);
        assert!(e.message.contains("--series") && e.message.contains("--family"));
        assert_eq!(e.details["series"], "DSBA");
        assert!(
            e.details["decoded"]
                .as_array()
                .unwrap()
                .contains(&json!("HGYG"))
        );
        // A family and every dimension place it with no table; a part
        // number needs its supplier.
        let mut a = ask("EDLA-S1-M3-L8");
        a.family = Some("socket_head_screw".into());
        for (k, v) in [
            ("length", "8 mm"),
            ("head_diameter", "5.5 mm"),
            ("head_height", "3 mm"),
            ("socket_across_flats", "2.5 mm"),
            ("socket_depth", "1.3 mm"),
        ] {
            a.dimensions.insert(k.into(), json!(v));
        }
        a.thread = Some("iso_metric:M3".into());
        let e = resolve(None, &a).unwrap_err();
        assert_eq!(e.details["param"], "supplier");
        a.supplier = Some("JLCMC".into());
        assert!(resolve(None, &a).is_ok());
    }

    #[test]
    fn a_part_id_comes_from_the_part_number() {
        assert_eq!(
            part_from_mpn("EDLA-S1-M3-L8").unwrap().as_str(),
            "edla-s1-m3-l8"
        );
        assert_eq!(
            part_from_mpn("HGYG-Z 2015/M6").unwrap().as_str(),
            "hgyg-z-2015-m6"
        );
        assert!(part_from_mpn("--").is_none());
    }

    #[test]
    fn a_part_number_finds_its_connector_and_decoder() {
        let (c, d) = decode("HGYG-Z-2015-M6-L18").unwrap();
        assert_eq!((c.name, c.supplier), ("jlcmc", "JLCMC"));
        assert_eq!(d.family, "rubber_mount");
        assert!(decode("DSBA-12-50").is_none());
        assert_eq!(
            connector("jlcmc").unwrap().decoded,
            [
                "EDLA", "EDLG", "EDLJ", "TPAA", "EMJM", "HGYG", "EMLA", "EPDA"
            ]
        );
        assert!(connector("misumi").is_none());
        assert_eq!(by_supplier("jlcmc").unwrap().name, "jlcmc");
        assert_eq!(by_supplier("JLCMC").unwrap().name, "jlcmc");
        assert!(by_supplier("Acme").is_none());
        // Every decoded series has its family, and every family is ryucad's.
        let jl = connector("jlcmc").unwrap();
        assert_eq!(jl.decoded.len(), jlcmc::SERIES.len());
        for s in jl.decoded {
            assert!(jlcmc::SERIES.iter().any(|(x, _)| x == s), "{s}");
        }
        for (_, f) in jlcmc::SERIES {
            assert!(crate::doc::component::family(f).is_some(), "{f}");
        }
    }
}
