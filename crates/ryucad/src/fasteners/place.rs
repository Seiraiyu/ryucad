//! `fasteners.place` (ryucad 50.B, design 1500 Placing fastener stacks):
//! each joint's screw, washers and nut chosen, their parts made the first
//! time, and their instances, fastened mates and following patterns
//! written as one batch. Lengths on sale come from the machine's
//! catalogue cache for a catalogue series, else `components.json`'s
//! `lengths` (question 2089); nothing here reaches the network.

use crate::doc::components::Components;
use crate::doc::id::Id;
use crate::error::{Code, Error, Result};
use crate::fasteners::{Joint, Role};
use crate::proto::BatchOp;
use crate::session::Session;
use crate::units::{Quantity, Unit};
use ryukei::geom::{Point3, Vector3};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

/// One length on sale: metres, and the part number and product code when
/// the catalogue's.
#[derive(Clone, Debug, PartialEq)]
pub struct OnSale {
    pub length: f64,
    pub mpn: Option<String>,
    pub code: Option<String>,
}

/// A series' lengths on sale in one size, shortest first, and where they
/// were read: `catalogue`, `components.json` or `part`.
#[derive(Clone, Debug, PartialEq)]
pub struct Sale {
    pub series: String,
    pub size: String,
    pub source: &'static str,
    pub lengths: Vec<OnSale>,
}

/// A length as `components.json` or a decoder writes it, in metres: its
/// text, or a bare number in millimetres.
pub(crate) fn metres(v: &Value) -> Option<f64> {
    Quantity::from_json(v, Unit::Mm).ok().map(|q| q.meters())
}

/// A length in millimetres as a quantity's text: `8 mm`, `2.5 mm`.
pub(crate) fn mm_text(metres: f64) -> String {
    let mm = (metres * 1e3 * 1e6).round() / 1e6;
    format!("{mm} mm")
}

/// `series`'s lengths on sale in `size`: the cache's models when a
/// connector decodes the series (none when it isn't synced), else the
/// table's `lengths`. `code` keeps one product code's models only.
pub fn on_sale(
    cache: Option<&Path>,
    table: Option<&Components>,
    series: &str,
    size: &str,
    code: Option<&str>,
) -> Result<Option<Sale>> {
    if let Some(c) = crate::components::connector_of_series(series) {
        let Some(root) = cache else { return Ok(None) };
        let Some(s) = crate::components::cache::read_series(root, c.name, series)? else {
            return Ok(None);
        };
        let mut lengths: Vec<OnSale> = s
            .models
            .iter()
            .filter(|m| code.is_none_or(|k| m.code == k))
            .filter_map(|m| {
                let d = (c.decode)(&m.mpn)?;
                if d.size != size {
                    return None;
                }
                Some(OnSale {
                    length: metres(d.dimensions.get("length")?)?,
                    mpn: Some(m.mpn.clone()),
                    code: Some(m.code.clone()),
                })
            })
            .collect();
        lengths.sort_by(|a, b| a.length.total_cmp(&b.length).then(a.mpn.cmp(&b.mpn)));
        return Ok(Some(Sale {
            series: series.into(),
            size: size.into(),
            source: "catalogue",
            lengths,
        }));
    }
    let Some(e) = table.and_then(|t| t.series.get(series)) else {
        return Ok(None);
    };
    let Some(list) = e.sizes.get(size).and_then(|z| z.lengths.as_ref()) else {
        return Ok(None);
    };
    let mut lengths = list
        .iter()
        .map(|v| {
            metres(v)
                .map(|length| OnSale {
                    length,
                    mpn: None,
                    code: None,
                })
                .ok_or_else(|| {
                    Error::new(
                        Code::InvalidParam,
                        format!("{series} {size}'s length {v} isn't a length"),
                    )
                    .with("path", crate::doc::components::COMPONENTS)
                    .with("pointer", format!("/series/{series}/sizes/{size}/lengths"))
                })
        })
        .collect::<Result<Vec<_>>>()?;
    lengths.sort_by(|a, b| a.length.total_cmp(&b.length));
    Ok(Some(Sale {
        series: series.into(),
        size: size.into(),
        source: "components.json",
        lengths,
    }))
}

impl Sale {
    pub fn to_json(&self) -> Value {
        json!({"series": self.series, "size": self.size, "source": self.source,
               "lengths": self.lengths.iter().map(|l| json!({
                   "length_mm": l.length * 1e3, "mpn": l.mpn, "code": l.code}))
                   .collect::<Vec<_>>()})
    }
}

// ---- Tasks 9-16: choosing and placing ----

/// What a `--screw`, `--washer` or `--nut` names.
#[derive(Clone, Debug, PartialEq)]
pub enum Pick {
    Part(Id),
    Mpn(String),
    Series {
        series: String,
        code: Option<String>,
    },
}

/// `v` read as a pick: a component part, an MPN a connector decodes, a
/// product code (`EDLA-S1`, question Q-A), then a series.
pub fn pick_of(session: &Session, table: Option<&Components>, v: &str) -> Result<Pick> {
    if let Ok(id) = Id::parse(v, "part")
        && let Ok(p) = session.project().part(&id)
        && crate::components::component_of(p).is_some()
    {
        return Ok(Pick::Part(id));
    }
    if crate::components::decode(v).is_some() {
        return Ok(Pick::Mpn(v.into()));
    }
    if let Some((series, _)) = v.split_once('-')
        && crate::components::connector_of_series(series).is_some()
    {
        return Ok(Pick::Series {
            series: series.into(),
            code: Some(v.into()),
        });
    }
    if crate::components::connector_of_series(v).is_some()
        || table.is_some_and(|t| t.series.contains_key(v))
    {
        return Ok(Pick::Series {
            series: v.into(),
            code: None,
        });
    }
    Err(Error::new(
        Code::InvalidParam,
        format!("{v:?} is no component part, part number, product code or series"),
    )
    .with("reason", "unknown_pick")
    .with("value", v)
    .with(
        "hint",
        "give a series in components.json or the catalogue, a product code, a part number, or a component part",
    ))
}

/// A series' family: `components.json`'s, else its connector's.
pub(crate) fn series_family(table: Option<&Components>, series: &str) -> Option<String> {
    table
        .and_then(|t| t.series.get(series))
        .map(|e| e.family.clone())
        .or_else(|| {
            crate::components::jlcmc::SERIES
                .iter()
                .find(|(s, _)| *s == series)
                .map(|(_, f)| (*f).to_owned())
        })
}

/// A joint's screw before its length: what was picked, and the size.
#[derive(Clone, Debug, PartialEq)]
pub struct Screwing {
    pub pick: Pick,
    pub size: String,
}

/// The joint's size key (`M3`), from its thread's designation.
pub(crate) fn size_of(j: &Joint) -> Option<String> {
    let t = j.thread.as_ref()?;
    let d = &t.designation;
    Some(d.split('x').next().unwrap_or(d).to_owned())
}

/// Joint `j`'s screw: `given` (a pick's text), else the head's intent.
pub fn screw_for(
    session: &Session,
    table: Option<&Components>,
    j: &Joint,
    given: Option<&str>,
) -> Result<Screwing> {
    let no_size = || {
        Error::new(
            Code::InvalidParam,
            format!(
                "joint {} has no thread or fastener intent to size a screw by",
                j.id
            ),
        )
        .with("reason", "joint_unsized")
        .with("joint", &j.id)
        .with(
            "hint",
            "tap the thread, give the head hole a fastener (`hole --fastener`), or give --screw a part or MPN",
        )
    };
    let head = j
        .members
        .first()
        .filter(|m| m.role == Role::Head)
        .map(|m| &m.member);
    let pick = match given {
        Some(v) => pick_of(session, table, v)?,
        None => match head.and_then(|h| h.fastener_part.clone()) {
            Some(p) => Pick::Part(p),
            None => {
                let standard = head
                    .and_then(|h| h.fastener.as_ref())
                    .map(|f| f.0.clone())
                    .ok_or_else(|| {
                        Error::new(
                            Code::InvalidParam,
                            format!("joint {} has no fastener intent and no --screw", j.id),
                        )
                        .with("reason", "no_screw")
                        .with("joint", &j.id)
                        .with("hint", "give --screw <SERIES|MPN|part>")
                    })?;
                let family = crate::doc::component::FAMILIES
                    .iter()
                    .find(|f| f.fastener == Some(standard.as_str()))
                    .map_or("", |f| f.name);
                let series: Vec<&String> = table
                    .map(|t| {
                        t.series
                            .iter()
                            .filter(|(_, e)| e.family == family)
                            .map(|(k, _)| k)
                            .collect()
                    })
                    .unwrap_or_default();
                match series.as_slice() {
                    [one] => Pick::Series {
                        series: (*one).clone(),
                        code: None,
                    },
                    _ => {
                        return Err(Error::new(
                            Code::InvalidParam,
                            format!(
                                "joint {}'s {standard} intent names {} series of {family:?} in components.json",
                                j.id,
                                series.len()
                            ),
                        )
                        .with("reason", "choose_series")
                        .with("joint", &j.id)
                        .with("family", family)
                        .with("series", json!(series))
                        .with("hint", "give --screw <SERIES|MPN|part>"));
                    }
                }
            }
        },
    };
    let family = match &pick {
        Pick::Part(id) => {
            let p = session.project().part(id)?;
            crate::components::component_of(p).map(|(_, c)| c.family.clone())
        }
        Pick::Mpn(m) => crate::components::decode(m).map(|(_, d)| d.family.to_owned()),
        Pick::Series { series, .. } => series_family(table, series),
    };
    if let Some(f) = family
        && !crate::doc::component::FAMILIES
            .iter()
            .any(|x| x.name == f && x.fastener.is_some())
    {
        return Err(Error::new(
            Code::InvalidParam,
            format!("{:?} is a {f}, not a screw", given.unwrap_or_default()),
        )
        .with("reason", "not_a_screw")
        .with("joint", &j.id)
        .with("value", json!(given))
        .with("hint", "give --screw a screw's series, part number or part"));
    }
    let fixed = match &pick {
        Pick::Part(id) => {
            let p = session.project().part(id)?;
            let (_, c) = crate::components::component_of(p).expect("pick_of checked");
            c.thread.as_ref().map(|t| t.size.clone())
        }
        Pick::Mpn(m) => {
            let (_, d) = crate::components::decode(m).expect("pick_of checked");
            d.thread
                .as_deref()
                .and_then(|t| t.split_once(':'))
                .map(|(_, s)| s.to_owned())
        }
        Pick::Series { .. } => None,
    };
    // The joint's size, else the picked screw's own (a plain through
    // hole has neither thread nor intent).
    let size = match (size_of(j), fixed) {
        (Some(size), Some(t)) if t != size => {
            return Err(Error::new(
                Code::FastenerSizeMismatch,
                format!("joint {} is {size}; the screw picked is {t}", j.id),
            )
            .with("reason", "screw")
            .with("joint", &j.id)
            .with("size", &size)
            .with("screw", t));
        }
        (Some(size), _) | (None, Some(size)) => size,
        (None, None) => return Err(no_size()),
    };
    Ok(Screwing { pick, size })
}

/// How near a length on sale may be to the range's ends and still fit.
const FITS: f64 = 1e-9;

/// The length chosen for joint `joint` from `sale`: the shortest within
/// `lengths` (its minimum raised by `stack`, the nut's and its washers'
/// height, on a nut side), or `given` when it is on sale and in range.
pub fn length_for(
    joint: &str,
    sale: &Sale,
    lengths: &crate::fasteners::Lengths,
    stack: f64,
    given: Option<f64>,
) -> Result<OnSale> {
    let min = lengths.min + if lengths.plus_nut { stack } else { 0.0 };
    let fits = |l: f64| l + FITS >= min && lengths.max.is_none_or(|m| l <= m + FITS);
    if let Some(g) = given
        && sale.lengths.is_empty()
        && fits(g)
    {
        // `--length` with nothing on sale: a one-off (design 1500, 3).
        return Ok(OnSale {
            length: g,
            mpn: None,
            code: None,
        });
    }
    let ok: Vec<&OnSale> = sale
        .lengths
        .iter()
        .filter(|l| fits(l.length) && given.is_none_or(|g| (g - l.length).abs() <= FITS))
        .collect();
    let Some(first) = ok.first() else {
        return Err(Error::new(
            Code::FastenerNoLength,
            format!(
                "no {} {} on sale fits joint {joint}",
                sale.series, sale.size
            ),
        )
        .with("joint", joint)
        .with("series", &sale.series)
        .with("size", &sale.size)
        .with("min_mm", min * 1e3)
        .with("max_mm", json!(lengths.max.map(|m| m * 1e3)))
        .with(
            "on_sale_mm",
            json!(
                sale.lengths
                    .iter()
                    .map(|l| l.length * 1e3)
                    .collect::<Vec<_>>()
            ),
        )
        .with("source", sale.source));
    };
    let same: BTreeSet<&str> = ok
        .iter()
        .take_while(|l| (l.length - first.length).abs() <= FITS)
        .filter_map(|l| l.code.as_deref())
        .collect();
    if same.len() > 1 {
        let codes: Vec<&str> = same.into_iter().collect();
        return Err(Error::new(
            Code::InvalidParam,
            format!(
                "{} {} × {} is sold as {}",
                sale.series,
                sale.size,
                mm_text(first.length),
                codes.join(", ")
            ),
        )
        .with("reason", "choose_product_code")
        .with("joint", joint)
        .with("codes", json!(codes))
        .with(
            "hint",
            format!("give the product code, such as --screw {}", codes[0]),
        ));
    }
    Ok((*first).clone())
}

/// A screw part's ID: its MPN's, else `<series>-<size>-l<length>`.
pub fn screw_part(series: &str, size: &str, l: &OnSale) -> Result<Id> {
    if let Some(m) = &l.mpn
        && let Some(id) = crate::components::part_from_mpn(m)
    {
        return Ok(id);
    }
    let mm = mm_text(l.length);
    let mm = mm.trim_end_matches(" mm");
    Id::parse(
        &format!("{series}-{size}-l{mm}")
            .to_lowercase()
            .replace('.', "p"),
        "part",
    )
}

/// One piece of a stack, chosen: its part (made the first time when
/// `made`), the fields `components::resolve` gave, and its thickness
/// along the joint (a screw's 0: it seats at its origin).
#[derive(Clone, Debug)]
pub struct Piece {
    /// `screw`, `head_washer`, `washer` or `nut`.
    pub role: &'static str,
    pub part: Id,
    pub resolved: Option<crate::components::Resolved>,
    pub mpn: Option<String>,
    pub made: bool,
    pub thickness: f64,
}

/// The family a role takes.
fn family_of_role(role: &str) -> &'static str {
    if role == "nut" { "hex_nut" } else { "washer" }
}

/// A resolved component's part ID: its MPN's, else `<series>-<size>`.
fn part_of(r: &crate::components::Resolved, series: &str, size: &str) -> Result<Id> {
    match r.mpn.as_deref().and_then(crate::components::part_from_mpn) {
        Some(id) => Ok(id),
        None => Id::parse(
            &format!("{series}-{size}").to_lowercase().replace('.', "p"),
            "part",
        ),
    }
}

fn resolve(
    table: Option<&Components>,
    source: String,
    dimensions: serde_json::Map<String, Value>,
) -> Result<crate::components::Resolved> {
    crate::components::resolve(
        table,
        &crate::components::Ask {
            source,
            series: None,
            size: None,
            family: None,
            dimensions,
            thread: None,
            ends: None,
            supplier: None,
        },
    )
}

/// A nut or washer from pick text `v` in size `size`.
pub fn stack_piece(
    session: &Session,
    table: Option<&Components>,
    cache: Option<&Path>,
    role: &'static str,
    v: &str,
    size: &str,
) -> Result<Piece> {
    let want = family_of_role(role);
    let dim = if want == "hex_nut" {
        "height"
    } else {
        "thickness"
    };
    let not = |had: &str| {
        Error::new(
            Code::InvalidParam,
            format!("{v:?} is a {had}, not a {want}"),
        )
        .with(
            "reason",
            if want == "hex_nut" {
                "not_a_nut"
            } else {
                "not_a_washer"
            },
        )
        .with("value", v)
    };
    let (source, series) = match pick_of(session, table, v)? {
        Pick::Part(id) => {
            let p = session.project().part(&id)?;
            let (_, c) = crate::components::component_of(p).expect("pick_of checked");
            if c.family != want {
                return Err(not(&c.family));
            }
            return Ok(Piece {
                role,
                part: id,
                resolved: None,
                mpn: c.supplier.as_ref().map(|s| s.mpn.clone()),
                made: false,
                thickness: c.si(dim).unwrap_or(0.0),
            });
        }
        Pick::Mpn(m) => {
            let s = m.split('-').next().unwrap_or_default().to_owned();
            (m, s)
        }
        Pick::Series { series, code } => match crate::components::connector_of_series(&series) {
            None => (format!("{series}:{size}"), series),
            Some(c) => (one_model(cache, c, &series, code.as_deref(), size)?, series),
        },
    };
    if let Some(f) = series_family(table, &series)
        && f != want
    {
        return Err(not(&f));
    }
    let r = resolve(table, source, Default::default())?;
    let family = r.fields["family"].as_str().unwrap_or_default().to_owned();
    if family != want {
        return Err(not(&family));
    }
    let thickness = metres(&r.fields["dimensions"][dim]).unwrap_or(0.0);
    let part = part_of(&r, &series, size)?;
    let made = to_make(session, &part, &r)?;
    Ok(Piece {
        role,
        part,
        mpn: r.mpn.clone(),
        resolved: Some(r),
        made,
        thickness,
    })
}

/// Whether part `part` is still to be made for `r`: not if it exists as
/// that component (the same family and MPN), refused if it exists as
/// anything else.
fn to_make(session: &Session, part: &Id, r: &crate::components::Resolved) -> Result<bool> {
    let Ok(p) = session.project().part(part) else {
        return Ok(true);
    };
    let same = crate::components::component_of(p).is_some_and(|(_, c)| {
        r.fields["family"] == json!(c.family)
            && r.mpn.as_deref() == c.supplier.as_ref().map(|s| s.mpn.as_str())
    });
    if same {
        return Ok(false);
    }
    Err(Error::new(
        Code::InvalidParam,
        format!("part {part} exists and isn't this component"),
    )
    .with("reason", "part_taken")
    .with("part", part)
    .with(
        "hint",
        format!("rename or remove {part}, or give --screw {part}"),
    ))
}

/// The one cached model of catalogue series `series` (and `code`) whose
/// decoded thread is `iso_metric:<size>`.
fn one_model(
    cache: Option<&Path>,
    c: &crate::components::Connector,
    series: &str,
    code: Option<&str>,
    size: &str,
) -> Result<String> {
    let models = match cache {
        Some(root) => crate::components::cache::read_series(root, c.name, series)?
            .map(|s| s.models)
            .unwrap_or_default(),
        None => Vec::new(),
    };
    let want = format!("iso_metric:{size}");
    let ok: Vec<_> = models
        .iter()
        .filter(|m| code.is_none_or(|k| m.code == k))
        .filter(|m| (c.decode)(&m.mpn).is_some_and(|d| d.thread.as_deref() == Some(want.as_str())))
        .collect();
    let codes: BTreeSet<&str> = ok.iter().map(|m| m.code.as_str()).collect();
    match (ok.first(), codes.len()) {
        (None, _) => Err(Error::new(
            Code::InvalidParam,
            format!("the cache holds no {series} in {size}"),
        )
        .with("reason", "not_on_sale")
        .with("series", series)
        .with("size", size)
        .with("hint", format!("ryucad components sync --series {series}"))),
        (Some(m), 1) if ok.len() == 1 => Ok(m.mpn.clone()),
        _ => Err(Error::new(
            Code::InvalidParam,
            format!(
                "{series} in {size} is sold as {}",
                ok.iter()
                    .map(|m| m.mpn.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
        )
        .with("reason", "choose_product_code")
        .with("codes", json!(codes))
        .with("hint", "give a part number or a product code")),
    }
}

/// What `--nut` (or `--washer`) may give for catalogue series `series`
/// in `size`, each one model: the series when it has one there, else
/// each product code with one there, else each part number.
fn picks_in(
    cache: Option<&Path>,
    c: &crate::components::Connector,
    series: &str,
    size: &str,
) -> Vec<String> {
    let Some(models) = cache
        .and_then(|root| crate::components::cache::read_series(root, c.name, series).ok())
        .flatten()
        .map(|s| s.models)
    else {
        return Vec::new();
    };
    let want = format!("iso_metric:{size}");
    let mut by_code: std::collections::BTreeMap<&str, Vec<&str>> = Default::default();
    for m in &models {
        if (c.decode)(&m.mpn).is_some_and(|d| d.thread.as_deref() == Some(want.as_str())) {
            by_code
                .entry(m.code.as_str())
                .or_default()
                .push(m.mpn.as_str());
        }
    }
    match by_code.values().map(Vec::len).sum::<usize>() {
        0 => Vec::new(),
        1 => vec![series.to_owned()],
        _ => by_code
            .into_iter()
            .flat_map(|(code, mpns)| match mpns.as_slice() {
                [_] => vec![code.to_owned()],
                _ => mpns.into_iter().map(str::to_owned).collect(),
            })
            .collect(),
    }
}

/// `fastener_needs_nut` for joint `joint` of size `size`.
pub fn needs_nut(
    asm: &Id,
    table: Option<&Components>,
    cache: Option<&Path>,
    joint: &str,
    size: &str,
) -> Error {
    let mut series: Vec<String> = table
        .map(|t| {
            t.series
                .iter()
                .filter(|(_, e)| e.family == "hex_nut" && e.sizes.contains_key(size))
                .map(|(k, _)| k.clone())
                .collect()
        })
        .unwrap_or_default();
    for c in &crate::components::CONNECTORS {
        for s in c.decoded {
            if series_family(None, s).as_deref() == Some("hex_nut") {
                series.extend(picks_in(cache, c, s, size));
            }
        }
    }
    Error::new(
        Code::FastenerNeedsNut,
        format!("joint {joint} ends at a nut side: give --nut"),
    )
    .with("assembly", asm)
    .with("joint", joint)
    .with("size", size)
    .with("series", json!(series))
    .with("hint", "give --nut <SERIES|MPN|part>")
}

/// Which end of an `either` joint the head goes at.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum From {
    #[default]
    Head,
    Other,
}

/// What the call asked, beyond the joints.
#[derive(Clone, Debug, Default)]
pub struct Asked {
    pub screw: Option<String>,
    pub length: Option<f64>,
    pub washer: Option<String>,
    pub head_washer: bool,
    pub nut: Option<String>,
    pub from: From,
    pub no_pattern: bool,
}

/// One joint's stack: its joint as placed, its pieces (screw, head
/// washer; then washer and nut past the far end), and the length's source.
#[derive(Clone, Debug)]
pub struct Stack {
    pub joint: Joint,
    pub pieces: Vec<Piece>,
    pub length: f64,
    pub source: &'static str,
}

/// Joint `j`'s stack, chosen.
pub fn stack_for(
    session: &Session,
    asm: &Id,
    table: Option<&Components>,
    cache: Option<&Path>,
    j: &Joint,
    asked: &Asked,
) -> Result<Stack> {
    let sw = screw_for(session, table, j, asked.screw.as_deref())?;
    let nut_side = j.members.last().is_some_and(|m| m.role == Role::NutSide);
    let mut far = Vec::new();
    if nut_side {
        let Some(n) = &asked.nut else {
            return Err(needs_nut(asm, table, cache, &j.id, &sw.size));
        };
        if let Some(w) = &asked.washer {
            far.push(stack_piece(session, table, cache, "washer", w, &sw.size)?);
        }
        far.push(stack_piece(session, table, cache, "nut", n, &sw.size)?);
    }
    let mut near = Vec::new();
    let under_head = asked.head_washer || (!nut_side && asked.washer.is_some());
    if let Some(w) = asked.washer.as_ref().filter(|_| under_head) {
        near.push(stack_piece(
            session,
            table,
            cache,
            "head_washer",
            w,
            &sw.size,
        )?);
    }
    let lengths = j.lengths.as_ref().ok_or_else(|| {
        Error::new(
            Code::FastenerCannotCheck,
            format!("joint {}'s lengths aren't known", j.id),
        )
        .with("assembly", asm)
        .with("joint", &j.id)
    })?;
    // A head washer lifts the seat: the screw must be longer by it, and
    // may reach no further.
    let head_t: f64 = near.iter().map(|p| p.thickness).sum();
    let far_t: f64 = far.iter().map(|p| p.thickness).sum();
    let raised = crate::fasteners::Lengths {
        min: lengths.min + head_t,
        max: lengths.max.map(|m| m + head_t),
        ..lengths.clone()
    };
    let with = |e: Error| e.with("assembly", asm);
    let (screw, length, source) = match &sw.pick {
        Pick::Part(id) => {
            let p = session.project().part(id)?;
            let (_, c) = crate::components::component_of(p).expect("pick_of checked");
            let l = c.si("length").unwrap_or(0.0);
            let one = Sale {
                series: id.to_string(),
                size: sw.size.clone(),
                source: "part",
                lengths: vec![OnSale {
                    length: l,
                    mpn: None,
                    code: None,
                }],
            };
            length_for(&j.id, &one, &raised, far_t, asked.length).map_err(with)?;
            let piece = Piece {
                role: "screw",
                part: id.clone(),
                resolved: None,
                mpn: c.supplier.as_ref().map(|s| s.mpn.clone()),
                made: false,
                thickness: 0.0,
            };
            (piece, l, "part")
        }
        Pick::Mpn(m) => {
            let (_, d) = crate::components::decode(m).expect("pick_of checked");
            let l = d.dimensions.get("length").and_then(metres).unwrap_or(0.0);
            let one = Sale {
                series: d.series.clone(),
                size: sw.size.clone(),
                source: "catalogue",
                lengths: vec![OnSale {
                    length: l,
                    mpn: Some(m.clone()),
                    code: None,
                }],
            };
            let chosen = length_for(&j.id, &one, &raised, far_t, asked.length).map_err(with)?;
            let piece = screw_piece(session, table, m.clone(), &chosen, &d.series, &sw.size)?;
            (piece, l, "catalogue")
        }
        Pick::Series { series, code } => {
            if let Some(e) = table.and_then(|t| t.series.get(series))
                && !e.sizes.contains_key(&sw.size)
            {
                return Err(Error::new(
                    Code::FastenerSizeMismatch,
                    format!(
                        "joint {} is {}; {series} has no {} entry",
                        j.id, sw.size, sw.size
                    ),
                )
                .with("assembly", asm)
                .with("reason", "series")
                .with("joint", &j.id)
                .with("size", &sw.size)
                .with("series", series)
                .with("sizes", json!(e.sizes.keys().collect::<Vec<_>>())));
            }
            let sale = on_sale(cache, table, series, &sw.size, code.as_deref())?.unwrap_or(Sale {
                series: series.clone(),
                size: sw.size.clone(),
                source: if crate::components::connector_of_series(series).is_some() {
                    "catalogue"
                } else {
                    "components.json"
                },
                lengths: Vec::new(),
            });
            let chosen = length_for(&j.id, &sale, &raised, far_t, asked.length).map_err(with)?;
            let source = match &chosen.mpn {
                Some(m) => m.clone(),
                None => format!("{series}:{}", sw.size),
            };
            let piece = screw_piece(session, table, source, &chosen, series, &sw.size)?;
            (piece, chosen.length, sale.source)
        }
    };
    let mut pieces = vec![screw];
    pieces.extend(near);
    pieces.extend(far);
    Ok(Stack {
        joint: j.clone(),
        pieces,
        length,
        source,
    })
}

/// A screw from `source` (an MPN or `SERIES:SIZE`) at `chosen`'s length,
/// resolved as `components place` resolves it.
fn screw_piece(
    session: &Session,
    table: Option<&Components>,
    source: String,
    chosen: &OnSale,
    series: &str,
    size: &str,
) -> Result<Piece> {
    let mut dimensions = serde_json::Map::new();
    if chosen.mpn.is_none() {
        dimensions.insert("length".into(), json!(mm_text(chosen.length)));
    }
    let r = resolve(table, source, dimensions)?;
    let part = screw_part(series, size, chosen)?;
    let made = to_make(session, &part, &r)?;
    Ok(Piece {
        role: "screw",
        part,
        mpn: r.mpn.clone(),
        resolved: Some(r),
        made,
        thickness: 0.0,
    })
}

/// `j` as placed from `from`.
pub(crate) fn oriented(
    j: &Joint,
    from: From,
    o: crate::fasteners::Options,
    obstacles: &[crate::fasteners::Obstacle],
) -> Result<Joint> {
    match (j.direction, from) {
        ("none", _) => Err(Error::new(
            Code::InvalidParam,
            format!("joint {} has no head hole", j.id),
        )
        .with("reason", "no_head")
        .with("joint", &j.id)),
        (_, From::Head) => Ok(j.clone()),
        ("either", From::Other) => Ok(j.reversed(o, obstacles)),
        _ => Err(Error::new(
            Code::InvalidParam,
            format!("joint {} runs one way: from its head", j.id),
        )
        .with("reason", "one_way")
        .with("joint", &j.id)),
    }
}

/// A mate's `a`: an occurrence (`<asm>/<path>`), the offset in its frame,
/// and the frame's pose in the assembly (origin, x, z).
#[derive(Clone, Debug, PartialEq)]
pub struct Anchor {
    pub occurrence: String,
    pub offset: Value,
    pub origin: Point3,
    pub x: Vector3,
    pub z: Vector3,
}

/// How near a turn may be to none, or to over, and be written so.
const SQUARE: f64 = 1e-12;

fn num(x: f64) -> f64 {
    crate::connector::snap_solved(x)
}

/// The anchor at `along` on joint `j`'s axis, on the occurrence at path
/// `path`, the piece's z along `z` (the assembly's frame).
pub fn anchor(
    model: &crate::assembly::Model,
    asm: &Id,
    j: &Joint,
    path: &[Id],
    along: f64,
    z: Vector3,
) -> Anchor {
    let o = model
        .occurrences
        .iter()
        .find(|o| o.path == path)
        .expect("a joint's member is an occurrence");
    let inv = o.pose.inverse();
    let at = j.origin + j.axis * along;
    let p = inv.apply_point(at);
    let d = inv.apply_vector(z);
    let mmq = |x: f64| mm_text(num(x));
    let mut offset = json!({"origin": [mmq(p.x), mmq(p.y), mmq(p.z)]});
    let r = ryukei::math::sqrt(d.x * d.x + d.y * d.y);
    let x_local = if d.z >= 1.0 - SQUARE {
        Vector3::new(1.0, 0.0, 0.0)
    } else if d.z <= -1.0 + SQUARE {
        offset["flip"] = json!(true);
        Vector3::new(1.0, 0.0, 0.0)
    } else {
        // z' = Rz(φ) Ry(θ) z, about the moving axes.
        let phi = ryukei::math::atan2(d.y, d.x).to_degrees();
        let theta = ryukei::math::acos(d.z.clamp(-1.0, 1.0)).to_degrees();
        let deg = |a: f64| format!("{} deg", (num(a) * 1e9).round() / 1e9);
        offset["rotate"] = json!([{"about": "z", "angle": deg(phi)},
                                  {"about": "y", "angle": deg(theta)}]);
        Vector3::new(d.z * d.x / r, d.z * d.y / r, -r)
    };
    Anchor {
        occurrence: crate::fasteners::occurrence(asm, path),
        offset,
        origin: at,
        x: o.pose.apply_vector(x_local),
        z,
    }
}

/// IDs made unique in joint order.
pub struct Ids(BTreeSet<String>);

impl Ids {
    pub fn new(taken: BTreeSet<String>) -> Ids {
        Ids(taken)
    }

    /// `<stem>-<role>`, then `-2`, `-3` and so on.
    pub fn next(&mut self, stem: &str, role: &str) -> String {
        self.with(stem, role, &[])
    }

    /// [`Ids::next`] for an instance: free with its mate's ID
    /// (`<id>-mate`) as well, which is taken too.
    pub fn instance(&mut self, stem: &str, role: &str) -> String {
        self.with(stem, role, &["-mate"])
    }

    fn with(&mut self, stem: &str, role: &str, also: &[&str]) -> String {
        let stem = format!("{stem}-{}", role.replace('_', "-"));
        let id = (1..)
            .map(|n| {
                if n == 1 {
                    stem.clone()
                } else {
                    format!("{stem}-{n}")
                }
            })
            .find(|id| {
                !self.0.contains(id) && also.iter().all(|a| !self.0.contains(&format!("{id}{a}")))
            })
            .expect("some suffix is free");
        for a in also {
            self.0.insert(format!("{id}{a}"));
        }
        self.0.insert(id.clone());
        id
    }
}

/// The head member's placing feature: its row reference's second
/// segment (`h` of `top/h/a`, `row` of a pattern's row).
fn feature_of(j: &Joint) -> String {
    j.members[0]
        .member
        .reference
        .split('/')
        .nth(1)
        .unwrap_or("joint")
        .to_owned()
}

fn op(method: &str, params: Value) -> BatchOp {
    BatchOp {
        method: method.into(),
        params: Some(params),
    }
}

/// The ops that make component part `pid` from `r`, as `components place`
/// makes it: the part, its component feature, and its properties.
pub(crate) fn part_ops(pid: &Id, r: &crate::components::Resolved) -> Vec<BatchOp> {
    let f = &r.fields;
    let mut add = json!({"part": pid, "type": "component", "id": "component"});
    for k in [
        "family",
        "dimensions",
        "thread",
        "ends",
        "supplier",
        "series",
        "catalogue",
        "note",
    ] {
        if let Some(v) = f.get(k).filter(|v| !v.is_null()) {
            add[k] = v.clone();
        }
    }
    let title = crate::components::title(f);
    let description = match (&f["supplier"]["name"], &f["supplier"]["mpn"]) {
        (Value::String(n), Value::String(m)) => format!("{n} {m}"),
        _ => title.clone(),
    };
    vec![
        op("part.create", json!({"part": pid})),
        op("feature.add", add),
        op(
            "props.set",
            json!({"part": pid, "properties": {"make_buy": "buy", "name": title,
                   "description": description}}),
        ),
    ]
}

/// Stack `st`'s ops in assembly `asm`, and its instances' IDs. `made`
/// holds the parts this call already makes.
pub fn ops_of(
    model: &crate::assembly::Model,
    asm: &Id,
    st: &Stack,
    ids: &mut Ids,
    made: &mut BTreeSet<Id>,
) -> (Vec<BatchOp>, Vec<String>) {
    let mut ops = Vec::new();
    for p in &st.pieces {
        if p.made
            && let Some(r) = &p.resolved
            && made.insert(p.part.clone())
        {
            ops.extend(part_ops(&p.part, r));
        }
    }
    let f = feature_of(&st.joint);
    let j = &st.joint;
    let head = j.members[0].member.occurrence.clone();
    let tail = j.members.last().expect("members").member.occurrence.clone();
    let seat = j.seat.unwrap_or(0.0);
    let head_t: f64 = st
        .pieces
        .iter()
        .filter(|p| p.role == "head_washer")
        .map(|p| p.thickness)
        .sum();
    let mut past = j.members.last().expect("members").far;
    let mut instances = Vec::new();
    for p in &st.pieces {
        // Each piece's seat along the axis, its occurrence, and its z: a
        // screw's body runs down its -z, a washer's and a nut's up +z.
        let (path, along, z) = match p.role {
            "screw" => (&head, seat - head_t, j.axis * -1.0),
            "head_washer" => (&head, seat, j.axis * -1.0),
            _ => {
                let a = past;
                past += p.thickness;
                (&tail, a, j.axis)
            }
        };
        let a = anchor(model, asm, j, path, along, z);
        let id = ids.instance(&f, p.role);
        let v3 = |v: Vector3| json!([num(v.x), num(v.y), num(v.z)]);
        let o = a.origin;
        ops.push(op(
            "feature.add",
            json!({"part": asm, "type": "instance", "id": id, "of": p.part, "fixed": false,
                   "placement": {"origin": [mm_text(num(o.x)), mm_text(num(o.y)), mm_text(num(o.z))],
                                 "x": v3(a.x), "z": v3(a.z)}}),
        ));
        ops.push(op(
            "feature.add",
            json!({"part": asm, "type": "mate", "id": format!("{id}-mate"), "form": "fastened",
                   "a": a.occurrence, "b": format!("{asm}/{id}"), "a_offset": a.offset}),
        ));
        instances.push(id);
    }
    (ops, instances)
}

/// Joints placed together: one seed (the first) followed over `follow`
/// (`<asm>/<path>/<feature>`), or one joint alone.
pub struct Group {
    pub joints: Vec<Joint>,
    pub follow: Option<String>,
}

/// How near two joints' spans must be to share a seed.
const SAME_SPAN: f64 = 1e-9;

fn spans(j: &Joint) -> Vec<(Role, i64, i64)> {
    let nm = |x: f64| (x / SAME_SPAN).round() as i64;
    j.members
        .iter()
        .chain(&j.washers)
        .map(|m| (m.role, nm(m.near), nm(m.far)))
        .collect()
}

/// The head's row reference split: `[part, feature, place]` for a
/// hole's own place, `[part, pattern, seed, place, instance]` for a
/// pattern's copy of it.
fn segments(j: &Joint) -> Vec<String> {
    j.members[0]
        .member
        .reference
        .split('/')
        .map(str::to_owned)
        .collect()
}

/// `joints` grouped, in joint order: a hole's places, or a pattern's
/// copies with the hole place they copy, placed once and followed when
/// the plan's Decisions allow; every other joint alone.
pub fn groups(
    model: &crate::assembly::Model,
    asm: &Id,
    joints: Vec<Joint>,
    no_pattern: bool,
) -> Vec<Group> {
    use crate::places::Driver;
    let alone = |js: Vec<Joint>| -> Vec<Group> {
        js.into_iter()
            .map(|j| Group {
                joints: vec![j],
                follow: None,
            })
            .collect()
    };
    if no_pattern {
        return alone(joints);
    }
    // Buckets by (occurrence, placing feature), in first-seen order.
    let mut keys: Vec<(Vec<Id>, String)> = Vec::new();
    let mut by: BTreeMap<(Vec<Id>, String), Vec<Joint>> = BTreeMap::new();
    for j in joints {
        let k = (j.members[0].member.occurrence.clone(), feature_of(&j));
        if !by.contains_key(&k) {
            keys.push(k.clone());
        }
        by.entry(k).or_default().push(j);
    }
    let driver = |path: &[Id], f: &str| -> Option<&Driver> {
        if path.iter().any(|p| p.as_str().contains(':')) {
            return None;
        }
        let o = model.occurrences.iter().find(|o| o.path == path)?;
        o.places.by_feature.get(&Id::parse(f, "feature").ok()?)
    };
    let alike = |js: &[Joint]| js.iter().all(|j| spans(j) == spans(&js[0]));
    let on = |path: &[Id], f: &str| format!("{}/{f}", crate::fasteners::occurrence(asm, path));
    let mut out = Vec::new();
    // Patterns' copies first, so each takes its seed hole's joint before
    // that hole's own bucket is placed.
    let copies = |k: &(Vec<Id>, String)| {
        by.get(k)
            .is_some_and(|js| js.iter().all(|j| segments(j).len() == 5))
    };
    let (first, rest): (Vec<_>, Vec<_>) = keys.iter().cloned().partition(copies);
    for k in first.iter().chain(&rest) {
        let Some(mut js) = by.remove(k) else {
            continue;
        };
        if js.is_empty() {
            continue;
        }
        let (path, f) = (&k.0, k.1.as_str());
        let segs: Vec<Vec<String>> = js.iter().map(segments).collect();
        // A pattern's copies, all of one seed hole's one place.
        if segs.iter().all(|s| s.len() == 5)
            && segs
                .iter()
                .all(|s| s[2] == segs[0][2] && s[3] == segs[0][3])
            && let Some(Driver::Pattern(list)) = driver(path, f)
            && list.iter().all(|(_, m)| m.is_some())
            && list.len() == js.len()
        {
            let hole = (path.clone(), segs[0][2].clone());
            let seed_at = by.get(&hole).and_then(|hs| {
                hs.iter()
                    .position(|h| segments(h).len() == 3 && segments(h)[2] == segs[0][3])
            });
            if let Some(i) = seed_at {
                let seed = by.get_mut(&hole).expect("found").remove(i);
                js.insert(0, seed);
                if alike(&js) {
                    out.push(Group {
                        joints: js,
                        follow: Some(on(path, f)),
                    });
                    continue;
                }
            }
            out.extend(alone(js));
            continue;
        }
        // A hole's places, its first place the seed.
        if let Some(Driver::Hole(points)) = driver(path, f)
            && points.len() >= 2
            && points.len() == js.len()
            && segs.iter().all(|s| s.len() == 3)
            && alike(&js)
            && let Some(i) = segs.iter().position(|s| s[2] == points[0].0.as_str())
        {
            let seed = js.remove(i);
            js.insert(0, seed);
            out.push(Group {
                joints: js,
                follow: Some(on(path, f)),
            });
            continue;
        }
        out.extend(alone(js));
    }
    out
}

/// The patterns carrying a seed's instances over `on`.
pub fn pattern_ops(asm: &Id, seeds: &[String], on: &str, ids: &mut Ids) -> Vec<BatchOp> {
    seeds
        .iter()
        .map(|seed| {
            let id = ids.next(seed, "copies");
            op(
                "feature.add",
                json!({"part": asm, "type": "instance_pattern", "id": id,
                       "instances": [seed], "form": "feature", "on": on}),
            )
        })
        .collect()
}

/// Two stacks with the same parts and length, so one seed may stand for
/// both.
fn same_stack(a: &Stack, b: &Stack) -> bool {
    (a.length - b.length).abs() <= FITS
        && a.pieces
            .iter()
            .map(|p| &p.part)
            .eq(b.pieces.iter().map(|p| &p.part))
}

fn placed_json(st: &Stack, instances: &[String], follow: Option<&str>, count: usize) -> Value {
    json!({
        "joint": st.joint.id, "length_mm": st.length * 1e3, "source": st.source,
        "pieces": st.pieces.iter().zip(instances).map(|(p, i)| json!({
            "role": p.role, "part": p.part, "instance": i, "mpn": p.mpn, "made": p.made,
            "sources": p.resolved.as_ref().map(|r| json!(r.sources))})).collect::<Vec<_>>(),
        "follows": follow, "count": count,
    })
}

/// What `fasteners.place` is given beyond its assembly and joints, as
/// the request writes it.
#[derive(Clone, Debug, Default)]
pub struct Given {
    pub screw: Option<String>,
    pub length: Option<String>,
    pub washer: Option<String>,
    pub head_washer: bool,
    pub nut: Option<String>,
    pub from: Option<String>,
    pub no_pattern: bool,
}

/// `fasteners.place` from its request.
#[allow(clippy::too_many_arguments)]
pub fn request(
    session: &mut Session,
    live: Option<&mut crate::live::Live>,
    me: Option<&str>,
    part: &str,
    joints: &[String],
    all: bool,
    g: Given,
    o: crate::fasteners::Options,
    dry_run: bool,
) -> Result<Value> {
    let length = g
        .length
        .map(|l| {
            Quantity::from_json(&json!(l), Unit::Mm)
                .map(|q| q.meters())
                .map_err(|e| e.with("param", "length"))
        })
        .transpose()?;
    let from = match g.from.as_deref() {
        None | Some("head") => From::Head,
        Some("other") => From::Other,
        Some(v) => {
            return Err(Error::new(
                Code::InvalidParam,
                format!("from is head or other, not {v:?}"),
            )
            .with("param", "from")
            .with("reason", "bad_from"));
        }
    };
    if g.head_washer && g.washer.is_none() {
        return Err(Error::new(
            Code::InvalidParam,
            "head_washer puts the washer given under the head: give washer too",
        )
        .with("param", "head_washer")
        .with("reason", "head_washer_without_washer"));
    }
    let asked = Asked {
        screw: g.screw,
        length,
        washer: g.washer,
        head_washer: g.head_washer,
        nut: g.nut,
        from,
        no_pattern: g.no_pattern,
    };
    run(session, live, me, part, joints, all, asked, o, dry_run)
}

/// `fasteners.place`: the stacks chosen, then written as one batch.
#[allow(clippy::too_many_arguments)]
pub fn run(
    session: &mut Session,
    live: Option<&mut crate::live::Live>,
    me: Option<&str>,
    part: &str,
    joints: &[String],
    all: bool,
    asked: Asked,
    o: crate::fasteners::Options,
    dry_run: bool,
) -> Result<Value> {
    let asm = crate::part::part_id(part)?;
    if all == !joints.is_empty() {
        return Err(Error::new(
            Code::InvalidParam,
            "give --joint <id>… or --all, not both or neither",
        )
        .with("reason", "joints_or_all"));
    }
    let found = crate::fasteners::joints(session, &asm, None, o)?;
    for n in joints {
        if !found.joints.iter().any(|j| j.id == *n) {
            return Err(
                Error::new(Code::NotFound, format!("{asm} has no joint {n}"))
                    .with("joint", n)
                    .with("hint", format!("ryucad fasteners {asm}")),
            );
        }
    }
    let table = crate::components::table(session)?;
    let cache = session.components_root().ok();
    let model = session.model(&asm, &crate::doc::assembly::Rev::Working)?;
    let obstacles = crate::fasteners::obstacles(&model);
    let (mut fresh, mut relength, mut skipped) = (Vec::new(), Vec::new(), Vec::new());
    for j in &found.joints {
        let named = joints.contains(&j.id);
        if !all && !named {
            continue;
        }
        let fastened = !j.screws.is_empty();
        if j.direction == "none" {
            if named {
                oriented(j, asked.from, o, &obstacles)?;
            }
            skipped.push(json!({"joint": j.id, "reason": "no_head"}));
        } else if fastened && asked.length.is_some() && named {
            relength.push(j.clone());
        } else if fastened && named {
            return Err(Error::new(
                Code::InvalidParam,
                format!("joint {} has a screw: give --length to change it", j.id),
            )
            .with("reason", "joint_fastened")
            .with("joint", &j.id));
        } else if fastened {
            skipped.push(json!({"joint": j.id, "reason": "fastened"}));
        } else {
            fresh.push(oriented(j, asked.from, o, &obstacles)?);
        }
    }
    let a = session.project().part(&asm)?;
    let taken: BTreeSet<String> = a.order().iter().map(|f| f.to_string()).collect();
    let mut ids = Ids::new(taken);
    let mut made = BTreeSet::new();
    let (mut ops, mut placed) = (Vec::new(), Vec::new());
    for g in groups(&model, &asm, fresh, asked.no_pattern) {
        let stacks = g
            .joints
            .iter()
            .map(|j| stack_for(session, &asm, table.as_ref(), cache.as_deref(), j, &asked))
            .collect::<Result<Vec<_>>>()?;
        let follow = g
            .follow
            .as_deref()
            .filter(|_| stacks.windows(2).all(|w| same_stack(&w[0], &w[1])));
        let seeds: &[Stack] = if follow.is_some() {
            &stacks[..1]
        } else {
            &stacks
        };
        for st in seeds {
            let (o, instances) = ops_of(&model, &asm, st, &mut ids, &mut made);
            ops.extend(o);
            if let Some(on) = follow {
                ops.extend(pattern_ops(&asm, &instances, on, &mut ids));
            }
            let count = if follow.is_some() { stacks.len() } else { 1 };
            placed.push(placed_json(st, &instances, follow, count));
        }
    }
    ops.extend(relength_ops(
        session,
        &asm,
        &relength,
        table.as_ref(),
        cache.as_deref(),
        &asked,
        &mut made,
        &mut placed,
    )?);
    let answer = json!({"assembly": asm, "placed": placed, "skipped": skipped, "dry_run": dry_run});
    if dry_run || ops.is_empty() {
        return Ok(answer);
    }
    let mut r = crate::batch::run(
        session,
        live,
        me,
        crate::batch::Ask {
            ops,
            expect: None,
            dry_run: false,
            rebuild: false,
            prune: false,
        },
    )?;
    r["assembly"] = answer["assembly"].clone();
    r["placed"] = answer["placed"].clone();
    r["skipped"] = answer["skipped"].clone();
    r["dry_run"] = json!(false);
    Ok(r)
}

/// The series a component screw part was made from: its `series`, else
/// its catalogue's.
pub(crate) fn screw_series(session: &Session, part: &Id) -> Option<String> {
    let p = session.project().part(part).ok()?;
    let (_, c) = crate::components::component_of(p)?;
    c.series
        .as_ref()
        .map(|s| s.name.clone())
        .or_else(|| c.catalogue.as_ref().map(|k| k.series.clone()))
}

/// What screw part `part` is re-lengthed as: the product code of the
/// cached model its MPN is (`EDLA-S1`), so a re-length keeps its material
/// and finish, else its series.
pub(crate) fn screw_pick(session: &Session, cache: Option<&Path>, part: &Id) -> Option<String> {
    let series = screw_series(session, part)?;
    let code = || -> Option<String> {
        let p = session.project().part(part).ok()?;
        let (_, c) = crate::components::component_of(p)?;
        let mpn = &c.supplier.as_ref()?.mpn;
        let connector = crate::components::connector_of_series(&series)?;
        let cached =
            crate::components::cache::read_series(cache?, connector.name, &series).ok()??;
        cached
            .models
            .iter()
            .find(|m| &m.mpn == mpn)
            .map(|m| m.code.clone())
    };
    Some(code().unwrap_or(series))
}

/// Re-lengths: each fastened joint's screw instance edited to the length
/// chosen, its part made the first time.
#[allow(clippy::too_many_arguments)]
fn relength_ops(
    session: &Session,
    asm: &Id,
    joints: &[Joint],
    table: Option<&Components>,
    cache: Option<&Path>,
    asked: &Asked,
    made: &mut BTreeSet<Id>,
    placed: &mut Vec<Value>,
) -> Result<Vec<BatchOp>> {
    let mut ops = Vec::new();
    for j in joints {
        let sc = &j.screws[0];
        let path = &sc.screw.occurrence;
        if path.len() != 1 || path[0].as_str().contains(':') {
            return Err(Error::new(
                Code::InvalidParam,
                format!(
                    "joint {}'s screw {} is a pattern's copy or in a subassembly: re-length its seed",
                    j.id,
                    crate::fasteners::occurrence(asm, path)
                ),
            )
            .with("reason", "in_pattern")
            .with("joint", &j.id));
        }
        let screw = match &asked.screw {
            Some(s) => s.clone(),
            None => screw_pick(session, cache, &sc.screw.part).ok_or_else(|| {
                Error::new(
                    Code::InvalidParam,
                    format!("joint {}'s screw names no series to re-length from", j.id),
                )
                .with("reason", "no_series")
                .with("joint", &j.id)
                .with("hint", "give --screw <SERIES>")
            })?,
        };
        let one = Asked {
            screw: Some(screw),
            nut: asked.nut.clone(),
            washer: None,
            head_washer: false,
            ..asked.clone()
        };
        let st = stack_for(session, asm, table, cache, j, &one)?;
        let p = &st.pieces[0];
        if p.made
            && let Some(r) = &p.resolved
            && made.insert(p.part.clone())
        {
            ops.extend(part_ops(&p.part, r));
        }
        ops.push(op(
            "feature.edit",
            json!({"part": asm, "id": path[0], "of": p.part}),
        ));
        placed.push(
            json!({"joint": j.id, "length_mm": st.length * 1e3, "source": st.source,
                           "relength": path[0], "part": p.part}),
        );
    }
    Ok(ops)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::components::cache::{Model, Series, write_series};

    use crate::fasteners::tests::{frame, place, plate, screw, stacked};
    use crate::testing::{call, fresh};

    fn table(v: Value) -> Components {
        crate::doc::components::from_json(&v).unwrap()
    }

    pub(crate) fn acme() -> Value {
        json!({"format": 2, "kind": "ryucad.components", "series": {
            "ACME": {"family": "socket_head_screw", "sizes": {"M3": {"thread": "iso_metric:M3",
                "lengths": ["6 mm", "8 mm", "10 mm"],
                "head_diameter": "5.5 mm", "head_height": "3 mm",
                "socket_across_flats": "2.5 mm", "socket_depth": "1.3 mm"}}},
            "HN": {"family": "hex_nut", "sizes": {"M3": {"thread": "iso_metric:M3",
                "across_flats": "5.5 mm", "height": "2.4 mm"}}},
            "FW": {"family": "washer", "sizes": {"M3": {"thread": "iso_metric:M3",
                "inner_diameter": "3.2 mm", "outer_diameter": "7 mm",
                "thickness": "0.5 mm"}}}}})
    }

    fn joints_of(s: &mut Session) -> std::sync::Arc<crate::fasteners::Joints> {
        crate::fasteners::joints(s, &frame(), None, Default::default()).unwrap()
    }

    #[test]
    fn a_pick_is_a_part_an_mpn_a_product_code_or_a_series() {
        let (_dir, mut s) = stacked();
        screw(&mut s, "sc", 8.0);
        let t = table(json!({"format": 1, "kind": "ryucad.components",
            "series": {"ACME": {"family": "socket_head_screw", "sizes": {}}}}));
        let p = |s: &Session, v: &str| pick_of(s, Some(&t), v);
        assert_eq!(
            p(&s, "sc").unwrap(),
            Pick::Part(Id::parse("sc", "part").unwrap())
        );
        assert_eq!(
            p(&s, "EDLA-S1-M3-L8").unwrap(),
            Pick::Mpn("EDLA-S1-M3-L8".into())
        );
        assert_eq!(
            p(&s, "EDLA-S1").unwrap(),
            Pick::Series {
                series: "EDLA".into(),
                code: Some("EDLA-S1".into())
            }
        );
        assert_eq!(
            p(&s, "EDLA").unwrap(),
            Pick::Series {
                series: "EDLA".into(),
                code: None
            }
        );
        assert_eq!(
            p(&s, "ACME").unwrap(),
            Pick::Series {
                series: "ACME".into(),
                code: None
            }
        );
        let e = p(&s, "NOPE").unwrap_err();
        assert_eq!(e.details["reason"], "unknown_pick");
    }

    #[test]
    fn with_no_pick_the_head_holes_intent_names_the_series() {
        // stacked()'s top hole is CBORE ISO4762 M3: socket head.
        let (_dir, mut s) = stacked();
        let j = joints_of(&mut s);
        let one = table(json!({"format": 1, "kind": "ryucad.components",
            "series": {"ACME": {"family": "socket_head_screw", "sizes": {}}}}));
        let sw = screw_for(&s, Some(&one), &j.joints[0], None).unwrap();
        assert_eq!(
            sw.pick,
            Pick::Series {
                series: "ACME".into(),
                code: None
            }
        );
        assert_eq!(sw.size, "M3");
        // Two series of the family: refused, naming both.
        let two = table(json!({"format": 1, "kind": "ryucad.components",
            "series": {"ACME": {"family": "socket_head_screw", "sizes": {}},
                       "BOLT": {"family": "socket_head_screw", "sizes": {}}}}));
        let e = screw_for(&s, Some(&two), &j.joints[0], None).unwrap_err();
        assert_eq!(e.details["reason"], "choose_series");
        assert_eq!(e.details["series"], json!(["ACME", "BOLT"]));
        // The wrong size, named: fastener_size_mismatch.
        let e = screw_for(&s, Some(&one), &j.joints[0], Some("EDLA-S1-M4-L8")).unwrap_err();
        assert_eq!(e.code, Code::FastenerSizeMismatch);
        assert_eq!(e.details["reason"], "screw");
    }

    #[test]
    fn a_plain_through_hole_takes_its_size_from_the_screw_picked() {
        let (_dir, mut s) = fresh();
        crate::fasteners::tests::through_pair(&mut s);
        screw(&mut s, "mine", 16.0);
        let j = joints_of(&mut s);
        // A series names no size, and the holes none either.
        let one = table(json!({"format": 1, "kind": "ryucad.components",
            "series": {"ACME": {"family": "socket_head_screw", "sizes": {}}}}));
        let e = screw_for(&s, Some(&one), &j.joints[0], Some("ACME")).unwrap_err();
        assert_eq!(e.details["reason"], "joint_unsized");
        // A part or an MPN does.
        let sw = screw_for(&s, Some(&one), &j.joints[0], Some("mine")).unwrap();
        assert_eq!(sw.size, "M3");
        let sw = screw_for(&s, None, &j.joints[0], Some("EDLA-S1-M4-L8")).unwrap();
        assert_eq!(sw.size, "M4");
    }

    fn lengths(min: f64, max: Option<f64>) -> crate::fasteners::Lengths {
        crate::fasteners::Lengths {
            min,
            max,
            engagement: 0.003,
            plus_nut: false,
        }
    }

    fn sale(mm: &[(f64, &str)]) -> Sale {
        Sale {
            series: "EDLA".into(),
            size: "M3".into(),
            source: "catalogue",
            lengths: mm
                .iter()
                .map(|(l, c)| OnSale {
                    length: l * 1e-3,
                    mpn: Some(format!("{c}-M3-L{l}")),
                    code: Some((*c).into()),
                })
                .collect(),
        }
    }

    #[test]
    fn the_length_is_the_shortest_on_sale_in_range() {
        let s = sale(&[(6.0, "EDLA-S1"), (8.0, "EDLA-S1"), (12.0, "EDLA-S1")]);
        let l = length_for("j", &s, &lengths(0.0065, Some(0.011)), 0.0, None).unwrap();
        assert_eq!((l.length * 1e3).round(), 8.0);
        assert_eq!(l.mpn.as_deref(), Some("EDLA-S1-M3-L8"));
        // A nut side adds the nut's and its washers' height to the minimum.
        let mut n = lengths(0.0065, None);
        n.plus_nut = true;
        let l = length_for("j", &s, &n, 0.0024, None).unwrap();
        assert_eq!((l.length * 1e3).round(), 12.0);
        // --length takes one, in range.
        let l = length_for("j", &s, &lengths(0.0065, Some(0.013)), 0.0, Some(0.012)).unwrap();
        assert_eq!((l.length * 1e3).round(), 12.0);
        let e = length_for("j", &s, &lengths(0.0065, Some(0.011)), 0.0, Some(0.012)).unwrap_err();
        assert_eq!(e.code, Code::FastenerNoLength);
        assert_eq!(
            screw_part(
                "ACME",
                "M3",
                &OnSale {
                    length: 0.008,
                    mpn: None,
                    code: None
                }
            )
            .unwrap()
            .as_str(),
            "acme-m3-l8"
        );
    }

    #[test]
    fn none_in_range_is_no_length_and_two_codes_ask_which() {
        let s = sale(&[(6.0, "EDLA-S1"), (16.0, "EDLA-S1")]);
        let e = length_for("j", &s, &lengths(0.0065, Some(0.011)), 0.0, None).unwrap_err();
        assert_eq!(e.code, Code::FastenerNoLength);
        assert!((e.details["min_mm"].as_f64().unwrap() - 6.5).abs() < 1e-9);
        assert!((e.details["max_mm"].as_f64().unwrap() - 11.0).abs() < 1e-9);
        assert_eq!(e.details["on_sale_mm"].as_array().unwrap().len(), 2);
        assert_eq!(e.details["source"], "catalogue");
        let s = sale(&[(8.0, "EDLA-J2"), (8.0, "EDLA-S1")]);
        let e = length_for("j", &s, &lengths(0.0065, Some(0.011)), 0.0, None).unwrap_err();
        assert_eq!(e.details["reason"], "choose_product_code");
        assert_eq!(e.details["codes"], json!(["EDLA-J2", "EDLA-S1"]));
    }

    #[test]
    fn a_nut_and_a_washer_come_from_components_json_by_the_joints_size() {
        let (_dir, s) = fresh();
        let t = table(acme());
        let n = stack_piece(&s, Some(&t), None, "nut", "HN", "M3").unwrap();
        assert_eq!(n.part.as_str(), "hn-m3");
        assert!((n.thickness - 0.0024).abs() < 1e-12);
        assert_eq!(n.resolved.as_ref().unwrap().fields["family"], "hex_nut");
        assert!(n.made);
        let w = stack_piece(&s, Some(&t), None, "washer", "FW", "M3").unwrap();
        assert!((w.thickness - 0.0005).abs() < 1e-12);
        // A series of another family is refused.
        let e = stack_piece(&s, Some(&t), None, "nut", "FW", "M3").unwrap_err();
        assert_eq!(e.details["reason"], "not_a_nut");
    }

    #[test]
    fn a_nut_side_with_no_nut_names_the_nuts_in_that_size() {
        let e = needs_nut(&frame(), Some(&table(acme())), None, "frame/x/a/h/a", "M3");
        assert_eq!(e.code, Code::FastenerNeedsNut);
        assert_eq!(e.details["series"], json!(["HN"]));
        // A catalogue series sold in two codes in M3 names each code (the
        // series alone would refuse with choose_product_code), and a code
        // with two models there names their part numbers.
        let dir = tempfile::tempdir().unwrap();
        let m = |mpn: &str, code: &str| Model {
            mpn: mpn.into(),
            code: code.into(),
            params: Default::default(),
            prices: Vec::new(),
        };
        write_series(
            dir.path(),
            &Series {
                source: "jlcmc".into(),
                series: "EMLA".into(),
                title: "Hex nut".into(),
                category: "E04".into(),
                url: "https://jlcmc.com/product/s/E04/EMLA/x".into(),
                datasheet: String::new(),
                currency: "USD".into(),
                fetched_at: 0,
                attributes: Default::default(),
                models: vec![
                    m("EMLA-S1W-B1L1-M3", "EMLA-S1W"),
                    m("EMLA-310S-BL1-M3", "EMLA-310S"),
                    m("EMLA-310S-BL2-M3", "EMLA-310S"),
                    m("EMLA-S1W-B1L1-M4", "EMLA-S1W"),
                ],
            },
        )
        .unwrap();
        let e = needs_nut(&frame(), None, Some(dir.path()), "frame/x/a/h/a", "M3");
        assert_eq!(
            e.details["series"],
            json!(["EMLA-310S-BL1-M3", "EMLA-310S-BL2-M3", "EMLA-S1W"])
        );
        let e = needs_nut(&frame(), None, Some(dir.path()), "frame/x/a/h/a", "M4");
        assert_eq!(e.details["series"], json!(["EMLA"]));
    }

    #[test]
    fn a_seat_is_a_point_and_turns_in_its_plates_frame() {
        let (_dir, mut s) = stacked();
        let j = joints_of(&mut s);
        let model = s
            .model(&frame(), &crate::doc::assembly::Rev::Working)
            .unwrap();
        let joint = &j.joints[0];
        let path = joint.members[0].member.occurrence.clone();
        // The screw at the seat on top plate `t`, its z up the joint.
        let a = anchor(
            &model,
            &frame(),
            joint,
            &path,
            joint.seat.unwrap(),
            joint.axis * -1.0,
        );
        assert_eq!(a.occurrence, "frame/t");
        assert_eq!(a.offset["origin"][0], "10 mm");
        assert_eq!(a.offset["origin"][1], "10 mm");
        assert!(
            a.offset.get("rotate").is_none() && a.offset.get("flip").is_none(),
            "{}",
            a.offset
        );
        // Its pose in the assembly: the plate is at z 10, so the seat is
        // 10 + 5 − the counterbore's depth.
        assert!((a.origin.z - (0.015 - joint.seat.unwrap())).abs() < 1e-12);
        // A piece pointing down its plate's -z is the frame turned over.
        let b = anchor(&model, &frame(), joint, &path, 0.0, joint.axis);
        assert_eq!(b.offset["flip"], true);
    }

    #[test]
    fn ids_take_the_head_features_name_and_are_unique_in_joint_order() {
        let mut ids = Ids::new(["h-screw".to_owned()].into_iter().collect());
        assert_eq!(ids.next("h", "screw"), "h-screw-2");
        assert_eq!(ids.next("h", "screw"), "h-screw-3");
        assert_eq!(ids.next("h", "head_washer"), "h-head-washer");
        assert_eq!(ids.next("row", "nut"), "row-nut");
        // An instance's mate is taken with it: a leftover `h-nut-mate`
        // moves the instance on to `-2`, and `-2`'s mate is then taken.
        let mut ids = Ids::new(["h-nut-mate".to_owned()].into_iter().collect());
        assert_eq!(ids.instance("h", "nut"), "h-nut-2");
        assert_eq!(ids.next("h", "nut-2-mate"), "h-nut-2-mate-2");
    }

    #[test]
    fn a_stacks_ops_make_parts_once_then_instances_and_mates() {
        let (_dir, mut s) = stacked();
        let j = joints_of(&mut s);
        let model = s
            .model(&frame(), &crate::doc::assembly::Rev::Working)
            .unwrap();
        let t = table(acme());
        let asked = Asked {
            screw: Some("ACME".into()),
            length: Some(0.006),
            ..Asked::default()
        };
        let stack = stack_for(&s, &frame(), Some(&t), None, &j.joints[0], &asked).unwrap();
        let mut ids = Ids::new(Default::default());
        let (ops, inst) = ops_of(&model, &frame(), &stack, &mut ids, &mut BTreeSet::new());
        let methods: Vec<&str> = ops.iter().map(|o| o.method.as_str()).collect();
        assert_eq!(
            methods,
            [
                "part.create",
                "feature.add",
                "props.set",
                "feature.add",
                "feature.add"
            ]
        );
        assert_eq!(inst, ["h-screw"]);
        let i = ops[3].params.as_ref().unwrap();
        assert_eq!(i["type"], "instance");
        assert_eq!(i["of"], "acme-m3-l6");
        let mate = ops[4].params.as_ref().unwrap();
        assert_eq!(mate["form"], "fastened");
        assert_eq!(mate["a"], "frame/t");
        assert_eq!(mate["b"], "frame/h-screw");
        // The part is made once in one call.
        let mut made = BTreeSet::new();
        made.insert(Id::parse("acme-m3-l6", "part").unwrap());
        let (again, inst) = ops_of(&model, &frame(), &stack, &mut ids, &mut made);
        assert_eq!(
            again.iter().filter(|o| o.method == "part.create").count(),
            0
        );
        assert_eq!(inst, ["h-screw-2"]);
    }

    fn grid(s: &mut Session) {
        // A 20 × 10 × 5 plate `p` with hole `h` (DIA 3.4 THRU) at (5, 5)
        // and a linear pattern `row` of it, 3 places 5 mm apart, on a base
        // tapped M3 under each: three joints headed by `row`.
        plate(s, "p", [20.0, 10.0, 5.0], [5.0, 5.0], "DIA 3.4 THRU");
        plate(
            s,
            "q",
            [20.0, 10.0, 10.0],
            [5.0, 5.0],
            "M3x0.5-6H 6 DEEP, DRILL 8 DEEP 118DEG",
        );
        for part in ["p", "q"] {
            call(
                s,
                "feature.add",
                json!({"part": part, "type": "pattern", "id": "row", "features": ["h"],
                       "direction": "x", "spacing": 5.0, "count": 3}),
            )
            .unwrap();
        }
        call(
            s,
            "part.create",
            json!({"part": "frame", "kind": "assembly"}),
        )
        .unwrap();
        place(s, "b", "q", [0.0, 0.0, 0.0], true);
        place(s, "t", "p", [0.0, 0.0, 10.0], false);
    }

    #[test]
    fn a_patterned_head_places_one_seed_and_a_following_pattern() {
        let (_dir, mut s) = fresh();
        grid(&mut s);
        let j = joints_of(&mut s);
        assert_eq!(j.joints.len(), 3, "{:?}", j.joints);
        let model = s
            .model(&frame(), &crate::doc::assembly::Rev::Working)
            .unwrap();
        let gs = groups(&model, &frame(), j.joints.clone(), false);
        assert_eq!(gs.len(), 1);
        assert_eq!(gs[0].follow.as_deref(), Some("frame/t/row"));
        assert_eq!(gs[0].joints.len(), 3);
        // The seed is the hole's own place; the copies follow it.
        assert_eq!(gs[0].joints[0].members[0].member.reference, "p/h/a");
        // --no-pattern: three groups of one.
        let gs = groups(&model, &frame(), j.joints.clone(), true);
        assert_eq!(gs.len(), 3);
        assert!(gs.iter().all(|g| g.follow.is_none()));
    }

    /// A cache at a temp folder holding EDLA with M3 × 6, 8 (two codes),
    /// 12 and M4 × 8.
    pub(crate) fn cache() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        let m = |mpn: &str, code: &str| Model {
            mpn: mpn.into(),
            code: code.into(),
            params: Default::default(),
            prices: Vec::new(),
        };
        write_series(
            dir.path(),
            &Series {
                source: "jlcmc".into(),
                series: "EDLA".into(),
                title: "Socket head".into(),
                category: "E02".into(),
                url: "https://jlcmc.com/product/s/E02/EDLA/x".into(),
                datasheet: String::new(),
                currency: "USD".into(),
                fetched_at: 0,
                attributes: Default::default(),
                models: vec![
                    m("EDLA-S1-M3-L6", "EDLA-S1"),
                    m("EDLA-S1-M3-L8", "EDLA-S1"),
                    m("EDLA-J2-M3-L8", "EDLA-J2"),
                    m("EDLA-S1-M3-L12", "EDLA-S1"),
                    m("EDLA-S1-M4-L8", "EDLA-S1"),
                ],
            },
        )
        .unwrap();
        dir
    }

    #[test]
    fn lengths_on_sale_come_from_the_cache_by_size_with_their_codes() {
        let dir = cache();
        let s = on_sale(Some(dir.path()), None, "EDLA", "M3", None)
            .unwrap()
            .unwrap();
        assert_eq!(s.source, "catalogue");
        let mm: Vec<f64> = s.lengths.iter().map(|l| (l.length * 1e3).round()).collect();
        assert_eq!(mm, [6.0, 8.0, 8.0, 12.0]);
        assert_eq!(
            s.lengths[1].mpn.as_deref(),
            Some("EDLA-J2-M3-L8"),
            "by length, then MPN"
        );
        // A product code keeps only its own.
        let s = on_sale(Some(dir.path()), None, "EDLA", "M3", Some("EDLA-J2"))
            .unwrap()
            .unwrap();
        assert_eq!(s.lengths.len(), 1);
        // A series the cache hasn't synced has none.
        assert!(
            on_sale(Some(dir.path()), None, "EDLG", "M3", None)
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn lengths_on_sale_come_from_components_json_outside_the_catalogue() {
        let t = crate::doc::components::from_json(&serde_json::json!({
            "format": 2, "kind": "ryucad.components",
            "series": {"ACME": {"family": "socket_head_screw", "sizes": {"M3": {
                "lengths": ["10 mm", "6 mm", 8]}}}}}))
        .unwrap();
        let s = on_sale(None, Some(&t), "ACME", "M3", None)
            .unwrap()
            .unwrap();
        assert_eq!(s.source, "components.json");
        let mm: Vec<f64> = s.lengths.iter().map(|l| (l.length * 1e3).round()).collect();
        assert_eq!(mm, [6.0, 8.0, 10.0], "sorted; a bare number is millimetres");
        assert!(s.lengths.iter().all(|l| l.mpn.is_none()));
        assert_eq!(mm_text(0.008), "8 mm");
        assert_eq!(mm_text(0.0025), "2.5 mm");
    }

    fn write_table(dir: &std::path::Path, v: &Value) {
        std::fs::write(
            dir.join("components.json"),
            serde_json::to_string_pretty(v).unwrap(),
        )
        .unwrap();
    }

    #[test]
    fn fasteners_place_writes_one_stack_and_checks_clean() {
        let (dir, mut s) = stacked();
        write_table(dir.path(), &acme());
        let v = call(
            &mut s,
            "fasteners.place",
            json!({"part": "frame", "all": true, "screw": "ACME"}),
        )
        .unwrap();
        assert_eq!(v["placed"].as_array().unwrap().len(), 1, "{v}");
        let p = &v["placed"][0];
        assert_eq!(p["pieces"][0]["part"], "acme-m3-l6", "{v}");
        assert_eq!(p["pieces"][0]["instance"], "h-screw", "{v}");
        assert!((p["length_mm"].as_f64().unwrap() - 6.0).abs() < 1e-9, "{v}");
        assert_eq!(p["source"], "components.json");
        let c = call(&mut s, "fasteners.check", json!({"part": "frame"})).unwrap();
        assert_eq!(c["findings"], json!([]), "{c}");
        let again = call(
            &mut s,
            "fasteners.place",
            json!({"part": "frame", "all": true, "screw": "ACME"}),
        )
        .unwrap();
        assert_eq!(again["placed"], json!([]), "{again}");
        assert_eq!(again["skipped"][0]["reason"], "fastened", "{again}");
        let id = p["joint"].as_str().unwrap().to_owned();
        let e = call(
            &mut s,
            "fasteners.place",
            json!({"part": "frame", "joints": [id], "screw": "ACME"}),
        )
        .unwrap_err();
        assert_eq!(e.details["reason"], "joint_fastened", "{e:?}");
    }

    #[test]
    fn a_through_joint_takes_a_washer_and_a_nut_and_checks_clean() {
        // A 5 mm plate through ⌀3.4 (x, fixed at z 0) under one
        // counterbored for an ISO 4762 M3 (y): the head's intent sizes it.
        let (dir, mut s) = fresh();
        plate(&mut s, "a", [20.0, 20.0, 5.0], [10.0, 10.0], "DIA 3.4 THRU");
        plate(
            &mut s,
            "c",
            [20.0, 20.0, 5.0],
            [10.0, 10.0],
            "CBORE ISO4762 M3 THRU",
        );
        call(
            &mut s,
            "part.create",
            json!({"part": "frame", "kind": "assembly"}),
        )
        .unwrap();
        place(&mut s, "x", "a", [0.0, 0.0, 0.0], true);
        place(&mut s, "y", "c", [0.0, 0.0, 5.0], false);
        let mut t = acme();
        t["series"]["ACME"]["sizes"]["M3"]["lengths"] =
            json!(["6 mm", "8 mm", "10 mm", "12 mm", "16 mm", "20 mm"]);
        write_table(dir.path(), &t);
        let e = call(
            &mut s,
            "fasteners.place",
            json!({"part": "frame", "all": true, "screw": "ACME"}),
        )
        .unwrap_err();
        assert_eq!(e.code, Code::FastenerNeedsNut, "{e:?}");
        assert_eq!(e.details["series"], json!(["HN"]), "{e:?}");
        let v = call(
            &mut s,
            "fasteners.place",
            json!({"part": "frame", "all": true, "screw": "ACME", "nut": "HN",
                   "washer": "FW"}),
        )
        .unwrap();
        let roles: BTreeSet<&str> = v["placed"][0]["pieces"]
            .as_array()
            .unwrap()
            .iter()
            .map(|p| p["role"].as_str().unwrap())
            .collect();
        assert!(roles.contains("screw") && roles.contains("nut"), "{v}");
        assert_eq!(v["placed"][0]["pieces"].as_array().unwrap().len(), 3, "{v}");
        let c = call(&mut s, "fasteners.check", json!({"part": "frame"})).unwrap();
        assert_eq!(c["findings"], json!([]), "{c}");
        assert_eq!(joints_of(&mut s).joints[0].washers.len(), 1);
    }
}
