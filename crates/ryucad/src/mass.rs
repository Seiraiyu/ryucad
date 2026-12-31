//! `mass`: a solid's, a part's or an assembly's mass properties, from
//! ryukei's [`ryukei::measure::mass`], each solid at its part's material's
//! density.
//!
//! A part's density is its PDM `material` property's entry in the
//! project's material library (`materials.json`), else the library's
//! default. A part with neither still gives its volume, area and centre;
//! mass and inertia are left out and the answer warns `material_missing`.
//! An assembly adds up every occurrence at its pose, each part at its own
//! density: masses and volumes add, centres average by mass (by volume
//! where a density is missing), and inertias move to the common centre by
//! the parallel axis theorem.

use crate::doc::files::PartKind;
use crate::doc::id::Id;
use crate::error::{Code, Error, Result};
use crate::measure::{Kind, Located, failed, locate, number, point, value};
use crate::session::Session;
use ryukei::geom::{Point3, Vector3};
use ryukei::measure::{self as kernel, Entity, MassOptions, MassProperties, Value as Measured};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::sync::Arc;

pub(crate) mod reference;

/// Mass properties already worked out, by body hash, density and
/// tolerance.
#[derive(Clone, Debug, Default)]
pub struct Cache {
    found: BTreeMap<String, Weighed>,
}

/// One body's mass properties, and the diagonal of its box, which says
/// whether they say anything: kept together, so a body placed a thousand
/// times is boxed once, and not again when it is asked for again.
#[derive(Clone, Debug)]
struct Weighed {
    props: Arc<MassProperties>,
    size: Option<f64>,
}

/// The diagonal of `body`'s box, and the furthest a point of it is from
/// `p`.
fn size_of(body: &ryukei::topo::Body, p: Point3) -> Option<(f64, f64)> {
    let (lo, hi) = crate::inspect::body_extent(body)?;
    let size = Vector3::new(hi[0] - lo[0], hi[1] - lo[1], hi[2] - lo[2]).length();
    let at = [p.x, p.y, p.z];
    let far = |k: usize| (lo[k] - at[k]).abs().max((hi[k] - at[k]).abs());
    Some((size, Vector3::new(far(0), far(1), far(2)).length()))
}

impl Cache {
    pub fn len(&self) -> usize {
        self.found.len()
    }

    pub fn is_empty(&self) -> bool {
        self.found.is_empty()
    }
}

fn key(hash: &str, density: f64, tolerance: f64) -> String {
    format!(
        "{hash} {:016x} {:016x}",
        density.to_bits(),
        tolerance.to_bits()
    )
}

/// The tolerance `mass` uses when none is given.
pub const DEFAULT_TOLERANCE: f64 = 1e-9;

/// Whether a volume, an area or a mass says nothing: its bound reaches
/// zero, so it is off by as much as it is, or more (#2424).
pub(crate) fn meaningless(v: Measured) -> bool {
    // `!` of the good case, so a value that is no number says nothing.
    !(v.value() > v.bound() && v.value().is_finite())
}

/// The words of `what` as a list: `volume, mass and centre`.
fn listed(what: &[&str]) -> String {
    match what {
        [] => String::new(),
        [one] => (*one).to_owned(),
        [first @ .., last] => format!("{} and {last}", first.join(", ")),
    }
}

/// `mass_uncertain`: `what` of `of` (a volume, an area, a mass, a centre,
/// an inertia) may be off by as much as it is. A `field` body's cells are
/// too coarse for it, which its author can mend.
pub(crate) fn uncertain(of: &str, what: &[&str], field: bool) -> Value {
    let mend = if field {
        "; give the field a finer resolution, at most half its thinnest wall"
    } else {
        ""
    };
    json!({
        "code": Code::MassUncertain,
        "of": of,
        "uncertain": what,
        "message": format!(
            "{of}: don't use its {}: ryucad can't vouch for a single digit, the error may be as large as the value or larger{mend}",
            listed(what)
        ),
    })
}

/// The part whose own import founded `l`, a reference's solid, as the
/// working files have it: an inserted solid's is its source part's, however
/// deep. `None` where `ryucad import convert` can't reach it from here: a
/// part placed or inserted at a label, or from another project.
fn imported_in(project: &crate::doc::project::Project, l: &Located) -> Option<Id> {
    use crate::doc::assembly::Rev;
    use crate::doc::files::Feature;
    let (mut part, mut rev, mut solid) = (&l.part, &l.rev, l.solid.as_str());
    loop {
        if *rev != Rev::Working {
            return None;
        }
        let (feature, rest) = match solid.split_once('/') {
            Some((f, rest)) => (f, Some(rest)),
            None => (solid, None),
        };
        let features = &project.part(part).ok()?.features;
        let (_, f) = features.iter().find(|(id, _)| id.as_str() == feature)?;
        match (f.as_ref().ok()?, rest) {
            (Feature::Import(_), None) => return Some(part.clone()),
            (Feature::Insert(i), Some(rest)) => {
                (part, rev, solid) = (&i.part, &i.rev, rest);
            }
            _ => return None,
        }
    }
}

/// `mass_estimated`: the solids of `parts` that are reference imports were
/// weighed from their display meshes, so `of`'s numbers are off by up to
/// their bounds, whatever `tolerance` was asked for (#1940). `sources` are
/// the parts whose imports to heal for the exact ones, and `fixed` whether
/// some can't be healed from here ([`imported_in`]): no command is given
/// for those.
fn estimated(
    of: &str,
    parts: &std::collections::BTreeSet<&Id>,
    solids: usize,
    tolerance: Option<f64>,
    sources: &std::collections::BTreeSet<Id>,
    fixed: bool,
) -> Value {
    const NAMED: usize = 3;
    let mut commands: Vec<String> = sources
        .iter()
        .take(NAMED)
        .map(|p| format!("ryucad import convert {p}"))
        .collect();
    if sources.len() > NAMED {
        commands.push(format!("and {} more", sources.len() - NAMED));
    }
    let commands = commands.join("; ");
    let elsewhere = "at a fixed revision or from another project";
    let mend = match (sources.len(), fixed) {
        (0, _) => format!("it is {elsewhere}, so it can't be healed from here"),
        (1, false) => format!("for the exact numbers heal it first ({commands})"),
        (_, false) => format!("for the exact numbers heal each first ({commands})"),
        (_, true) => format!(
            "heal what is imported here ({commands}); the rest is {elsewhere}, so it stays an estimate"
        ),
    };
    let first = parts.first().expect("a reference");
    let whose = match parts.len() {
        1 => format!("{first}'s"),
        n => format!("{n} parts' ({first} the first)"),
    };
    let asked = match tolerance {
        Some(_) => ", and the tolerance given doesn't apply to it",
        None => "",
    };
    json!({
        "code": "mass_estimated",
        "of": of,
        "parts": parts.len(),
        "solids": solids,
        "message": format!(
            "{of}: an estimate, off by up to its bound: {whose} imported reference is weighed from its display mesh{asked}; {mend}"
        ),
    })
}

/// One solid's share: its part, its properties at the density (1 where
/// it has none), and where it is.
struct Share<'a> {
    part: Id,
    solid: &'a Id,
    /// The diagonal of the solid's box. A field body has none: the bounds
    /// of its centre and inertia take every cell its skin crosses as wholly
    /// wrong, far wider than their errors (#2456), so they aren't judged.
    size: Option<f64>,
    density: Option<f64>,
    props: Arc<MassProperties>,
    pose: ryukei::geom::Rigid,
}

impl Share<'_> {
    /// Which of its numbers say nothing (#2424).
    fn uncertain(&self) -> Vec<&'static str> {
        let p = &self.props;
        let dense = self.density.is_some();
        let mut out = Vec::new();
        if meaningless(p.volume) {
            out.push("volume");
            if dense {
                out.push("mass");
            }
        }
        if meaningless(p.area) {
            out.push("area");
        }
        let Some(size) = self.size else {
            return out;
        };
        // A centre anywhere in the solid's box is no centre.
        if !p.centre_bound.is_finite() || p.centre_bound >= size {
            out.push("centre");
        }
        let [least, _, most] = p.principal_moments;
        if dense && !(least > 0.0 && most > p.inertia_bound) {
            out.push("inertia");
        }
        out
    }
}

/// Each part's material by name, and its density where the library has
/// it.
type Densities = BTreeMap<Id, (Option<String>, Option<f64>)>;

/// Each part's density: its material's in the library, if any.
fn densities(session: &Session, parts: impl IntoIterator<Item = Id>) -> Result<Densities> {
    let lib = crate::materials::library(session)?;
    Ok(parts
        .into_iter()
        .map(|p| {
            let named = crate::materials::material_of(session, &p);
            let found = lib.of(named.as_deref());
            let material = found.map(|(n, _)| n.to_owned()).or(named);
            let density = found.map(|(_, m)| m.density.si());
            (p, (material, density))
        })
        .collect())
}

fn mat3(r: &ryukei::geom::Rigid) -> [[f64; 3]; 3] {
    r.rotation_matrix()
}

/// `R I Rᵀ`.
fn rotated(i: &[[f64; 3]; 3], r: &[[f64; 3]; 3]) -> [[f64; 3]; 3] {
    let mut out = [[0.0; 3]; 3];
    for (a, row) in out.iter_mut().enumerate() {
        for (b, x) in row.iter_mut().enumerate() {
            let mut s = 0.0;
            for k in 0..3 {
                for l in 0..3 {
                    s += r[a][k] * i[k][l] * r[b][l];
                }
            }
            *x = s;
        }
    }
    out
}

/// Weighs each of `wanted` (its key, itself, its density) `cache` doesn't
/// hold, each body once. One that can't be weighed fails the whole answer,
/// named, but costs none of the others their answers (#2458): they are
/// kept, so asking again weighs only what was refused.
fn weigh(cache: &mut Cache, wanted: &[(String, &Located, f64)], opts: &MassOptions) -> Result<()> {
    use rayon::prelude::*;
    let mut missing: Vec<&(String, &Located, f64)> = wanted
        .iter()
        .filter(|(k, _, _)| !cache.found.contains_key(k))
        .collect();
    missing.sort_by(|a, b| a.0.cmp(&b.0));
    missing.dedup_by(|a, b| a.0 == b.0);
    let made: Vec<(&String, Result<Weighed>)> = missing
        .par_iter()
        .map(|(k, l, d)| {
            let solid = format!("{}/{}", l.part, l.solid);
            // A reference is weighed from its mesh, when it closes.
            let mut m = if l.built.reference {
                reference::weigh(&l.built, *d, &solid)
            } else {
                kernel::mass(&l.built.body, *d, opts).map_err(|e| failed(e, &[&solid]))
            };
            let mut size = None;
            // The solid's centre is in its box, so none is further off than
            // the box reaches; one the box's length off still says nothing
            // (#2456).
            if let Ok(m) = &mut m
                && let Some((s, reach)) = size_of(&l.built.body, m.centre)
            {
                m.centre_bound = m.centre_bound.min(s.max(reach));
                size = Some(s);
            }
            let props = m.map(Arc::new);
            (k, props.map(|props| Weighed { props, size }))
        })
        .collect();
    let mut refused = Ok(());
    for (k, m) in made {
        match m {
            Ok(m) => {
                cache.found.insert(k.clone(), m);
            }
            Err(e) if refused.is_ok() => refused = Err(e),
            Err(_) => {}
        }
    }
    refused
}

/// `mass` itself: `of` is a part or assembly ID, a solid
/// (`<part>/<solid>`) or an occurrence (`<asm>/<path>`).
pub fn run(
    session: &mut Session,
    of: &str,
    tolerance: Option<f64>,
    rev: Option<&str>,
) -> Result<Value> {
    let asked = tolerance;
    let tolerance = tolerance.unwrap_or(DEFAULT_TOLERANCE);
    if !(tolerance > 0.0 && tolerance < 1e-2) {
        return Err(Error::new(
            Code::InvalidParam,
            format!(
                "tolerance {tolerance} is out of range: give a relative tolerance in (0, 0.01)"
            ),
        )
        .with("tolerance", tolerance));
    }
    let (commit, s) = session.at(rev)?;
    let unit = s.project().manifest.default_unit;
    // A field body alone (ryufield 1.B).
    if let Some((pid, fid, b)) = crate::field::of_ref(s, of)? {
        let dens = densities(s, [pid.clone()])?;
        let job = s.job().clone();
        let props = crate::field::mass(&fid, &b, dens[&pid].1.unwrap_or(1.0), &job)?;
        let share = Share {
            part: pid.clone(),
            solid: &fid,
            size: None,
            density: dens[&pid].1,
            props: Arc::new(props),
            pose: ryukei::geom::Rigid::IDENTITY,
        };
        let unsure = share.uncertain();
        let mut v = combine(&[share], unit);
        v["of"] = json!(of);
        if !unsure.is_empty() {
            v["warnings"] = json!([uncertain(of, &unsure, true)]);
        }
        v["kind"] = json!("field");
        v["solids"] = json!(1);
        if let Some(c) = commit {
            v["commit"] = json!(c);
        }
        v["unit"] = json!(unit.as_str());
        return Ok(v);
    }
    // A part's field bodies, weighed beside its solids; an assembly's
    // placed parts' field bodies, left out with a warning (ryufield 1.B).
    let mut fields: Vec<(Id, Id, Arc<crate::field::FieldBuilt>)> = Vec::new();
    let mut skipped: Vec<Value> = Vec::new();
    let (kind, located): (&str, Vec<Located>) = if of.contains('/') {
        let l = locate(s, of)?;
        if l.iter().any(|l| l.entity != Entity::Body) {
            return Err(Error::new(
                Code::InvalidParam,
                format!("{of} is a face, edge or vertex: mass properties are a solid's, a part's or an assembly's"),
            )
            .with("of", of));
        }
        // An occurrence's parts' field bodies are left out, as an
        // assembly's are.
        if l[0].kind == "occurrence" {
            let r = crate::entity::EntityRef::parse(of)?.in_assembly();
            let model = s.model(&r.part, &crate::doc::assembly::Rev::Working)?;
            let placed: Vec<(Id, crate::doc::assembly::Rev)> = model
                .occurrences
                .iter()
                .filter(|o| o.path.starts_with(&r.path))
                .map(|o| (o.part.clone(), o.rev.clone()))
                .collect();
            skipped = field_skips(s, placed)?;
        }
        (l[0].kind, l)
    } else {
        let id = crate::part::part_id(of)?;
        let p = s.project().part(&id)?;
        let kind = match crate::part::part_kind(p) {
            PartKind::Assembly => "assembly",
            _ => "part",
        };
        let model = s.model(&id, &crate::doc::assembly::Rev::Working)?;
        let l: Vec<Located> = model
            .occurrences
            .iter()
            .flat_map(|o| {
                o.solids.iter().map(|sd| Located {
                    part: o.part.clone(),
                    rev: o.rev.clone(),
                    solid: sd.founder.clone(),
                    built: sd.built.clone(),
                    entity: Entity::Body,
                    pose: o.pose,
                    kind: "solid",
                })
            })
            .collect();
        if kind == "part" {
            let p = s.project().part(&id)?.clone();
            let founders = crate::field::founders(&p);
            if !founders.is_empty() {
                let r = s.rebuilt(&id)?;
                for (fid, b) in crate::field::bodies(&founders, r) {
                    fields.push((
                        id.clone(),
                        fid.clone(),
                        Arc::clone(b.map_err(Clone::clone)?),
                    ));
                }
            }
        } else {
            let placed: Vec<(Id, crate::doc::assembly::Rev)> = model
                .occurrences
                .iter()
                .map(|o| (o.part.clone(), o.rev.clone()))
                .collect();
            skipped = field_skips(s, placed)?;
        }
        if l.is_empty() && fields.is_empty() {
            return Err(Error::new(Code::NotFound, format!("{of} shows no solid")).with("of", of));
        }
        (kind, l)
    };
    // A sheet holds no volume: left out, said once each. Asked of sheets
    // alone, the answer is no mass at all. A reference import is weighed
    // from its mesh (or refused as one that doesn't close), whatever its
    // body's kind.
    let (located, sheets): (Vec<Located>, Vec<Located>) = located
        .into_iter()
        .partition(|l| l.built.reference || l.built.body.kind() != ryukei::topo::BodyKind::Sheet);
    if located.is_empty() && fields.is_empty() {
        let l = &sheets[0];
        return Err(crate::kind::wrong(
            &l.solid,
            "of",
            &l.solid,
            "sheet",
            crate::kind::Want::Solid,
            Some("measure gives a sheet's area"),
        )
        .with("of", of));
    }
    let dens = densities(
        s,
        located
            .iter()
            .map(|l| l.part.clone())
            .chain(fields.iter().map(|(p, ..)| p.clone())),
    )?;
    // Work out what the cache lacks in parallel, each body once.
    let wanted: Vec<(String, &Located, f64)> = located
        .iter()
        .map(|l| {
            let d = dens[&l.part].1.unwrap_or(1.0);
            (key(&l.built.hash, d, tolerance), l, d)
        })
        .collect();
    let opts = MassOptions {
        tolerance,
        ..MassOptions::default()
    };
    weigh(s.caches_mut().mass_mut(), &wanted, &opts).map_err(|e| e.with("of", of))?;
    let references: std::collections::BTreeSet<&Id> = located
        .iter()
        .filter(|l| l.built.reference)
        .map(|l| &l.part)
        .collect();
    let mut shares: Vec<Share> = wanted
        .iter()
        .map(|(k, l, _)| {
            let Weighed { props, size } = s.caches_mut().mass_mut().found[k].clone();
            Share {
                part: l.part.clone(),
                solid: &l.solid,
                size,
                density: dens[&l.part].1,
                props,
                pose: l.pose,
            }
        })
        .collect();
    let job = s.job().clone();
    for (part, fid, b) in &fields {
        let d = dens[part].1;
        shares.push(Share {
            part: part.clone(),
            solid: fid,
            size: None,
            density: d,
            props: Arc::new(crate::field::mass(fid, b, d.unwrap_or(1.0), &job)?),
            pose: ryukei::geom::Rigid::IDENTITY,
        });
    }
    let mut v = combine(&shares, unit);
    v["of"] = json!(of);
    v["kind"] = json!(kind);
    v["solids"] = json!(shares.len());
    if !references.is_empty() {
        v["reference"] = json!(true);
    }
    // Per part, in ID order.
    let mut rows: BTreeMap<&Id, (usize, Measured, Measured)> = BTreeMap::new();
    for sh in &shares {
        let e = rows
            .entry(&sh.part)
            .or_insert((0, Measured::Exact(0.0), Measured::Exact(0.0)));
        e.0 += 1;
        e.1 = add(e.1, sh.props.volume);
        e.2 = add(e.2, sh.props.mass);
    }
    let mut warnings = skipped;
    if !references.is_empty() {
        let solids = located.iter().filter(|l| l.built.reference).count();
        // At another revision nothing healed now changes the answer.
        let sources: Vec<Option<Id>> = located
            .iter()
            .filter(|l| l.built.reference)
            .map(|l| match commit {
                Some(_) => None,
                None => imported_in(s.project(), l),
            })
            .collect();
        let fixed = sources.iter().any(Option::is_none);
        let sources = sources.into_iter().flatten().collect();
        warnings.push(estimated(of, &references, solids, asked, &sources, fixed));
    }
    for l in &sheets {
        warnings.push(json!({
            "code": "mass_sheet_skipped",
            "part": l.part,
            "solid": l.solid,
            "message": format!("{}/{} is a sheet: it holds no volume, so it adds nothing", l.part, l.solid),
        }));
    }
    // Each solid whose numbers say nothing, once however often placed.
    let unsure: BTreeMap<String, (Vec<&str>, bool)> = shares
        .iter()
        .map(|sh| (sh, sh.uncertain()))
        .filter(|(_, what)| !what.is_empty())
        .map(|(sh, what)| {
            (
                format!("{}/{}", sh.part, sh.solid),
                (what, sh.size.is_none()),
            )
        })
        .collect();
    warnings.extend(
        unsure
            .iter()
            .map(|(of, (what, field))| uncertain(of, what, *field)),
    );
    v["parts"] = rows
        .into_iter()
        .map(|(p, (n, vol, m))| {
            let (material, density) = &dens[p];
            let mut row = json!({"part": p, "solids": n, "volume": value(vol, Kind::Volume, unit)});
            if references.contains(p) {
                row["reference"] = json!(true);
            }
            if let Some(name) = material {
                row["material"] = json!(name);
            }
            match density {
                Some(d) => {
                    row["density"] = json!({"kg_m3": d});
                    row["mass"] = value(m, Kind::Mass, unit);
                }
                None => warnings.push(json!({
                    "code": "material_missing",
                    "part": p,
                    "message": match material {
                        Some(name) => format!("part {p}'s material {name:?} isn't in materials.json: no mass or inertia for it"),
                        None => format!("part {p} has no material and materials.json no default: no mass or inertia for it"),
                    },
                })),
            }
            row
        })
        .collect();
    // A part is weighed as far as it built, and says so (#1950).
    warnings.extend(crate::missing::warnings(
        crate::missing::of_reference(s, of)?,
        |p| format!("so {p} is weighed as the last shape that built"),
    ));
    if !warnings.is_empty() {
        v["warnings"] = json!(warnings);
    }
    if let Some(c) = commit {
        v["commit"] = json!(c);
    }
    v["unit"] = json!(unit.as_str());
    Ok(v)
}

/// `mass_field_skipped`, once for each field body of each part at its
/// revision in `placed` (ryufield 1.B): assemblies weigh solids only.
fn field_skips(
    s: &mut Session,
    placed: impl IntoIterator<Item = (Id, crate::doc::assembly::Rev)>,
) -> Result<Vec<Value>> {
    let placed: std::collections::BTreeSet<_> = placed.into_iter().collect();
    let placed: Vec<_> = placed.into_iter().collect();
    let mut out = Vec::new();
    for ((part, _), founders) in s.field_founders(&placed)? {
        for fid in founders {
            out.push(json!({
                "code": "mass_field_skipped",
                "part": part,
                "solid": fid,
                "message": format!("{part}/{fid} is a field body: assemblies weigh solids only, for now"),
            }));
        }
    }
    Ok(out)
}

fn add(a: Measured, b: Measured) -> Measured {
    match (a, b) {
        (Measured::Exact(x), Measured::Exact(y)) => Measured::Exact(x + y),
        _ => Measured::Bounded {
            value: a.value() + b.value(),
            bound: a.bound() + b.bound(),
        },
    }
}

/// The shares added up in the frame of what was asked for.
fn combine(shares: &[Share], unit: crate::units::Unit) -> Value {
    let all_dense = shares.iter().all(|s| s.density.is_some());
    let weight = |s: &Share| {
        if all_dense {
            s.props.mass.value()
        } else {
            s.props.volume.value()
        }
    };
    let (mut volume, mut area, mut mass) = (
        Measured::Exact(0.0),
        Measured::Exact(0.0),
        Measured::Exact(0.0),
    );
    let mut total = 0.0;
    let mut moment = Vector3::ZERO;
    let centres: Vec<Point3> = shares
        .iter()
        .map(|s| s.pose.apply_point(s.props.centre))
        .collect();
    for (s, c) in shares.iter().zip(&centres) {
        volume = add(volume, s.props.volume);
        area = add(area, s.props.area);
        mass = add(mass, s.props.mass);
        total += weight(s);
        moment += c.to_vector() * weight(s);
    }
    let centre = Point3::ORIGIN + moment * (1.0 / total);
    let mut centre_bound = 0.0;
    let mut inertia = [[0.0; 3]; 3];
    let mut inertia_bound = 0.0;
    for (s, c) in shares.iter().zip(&centres) {
        let w = weight(s);
        let r = *c - centre;
        let wb = if all_dense {
            s.props.mass.bound()
        } else {
            s.props.volume.bound()
        };
        centre_bound += (w * s.props.centre_bound + wb * r.length()) / total;
        let i = rotated(&s.props.inertia, &mat3(&s.pose));
        let rr = [r.x, r.y, r.z];
        let m = s.props.mass.value();
        for a in 0..3 {
            for b in 0..3 {
                let delta = if a == b { r.length_squared() } else { 0.0 };
                inertia[a][b] += i[a][b] + m * (delta - rr[a] * rr[b]);
            }
        }
        inertia_bound += s.props.inertia_bound
            + s.props.mass.bound() * r.length_squared()
            + 2.0 * m * r.length() * s.props.centre_bound;
    }
    let mut v = json!({
        "volume": value(volume, Kind::Volume, unit),
        "area": value(area, Kind::Area, unit),
        "centre": point(centre, unit),
        "centre_bound_m": centre_bound,
    });
    if all_dense {
        v["mass"] = value(mass, Kind::Mass, unit);
        let (moments, axes) = kernel::principal(&inertia);
        let f = unit.factor() * unit.factor();
        v["inertia"] = json!({
            "kg_m2": inertia,
            "bound_kg_m2": inertia_bound,
            "value": inertia.map(|row| row.map(|x| number(x / f))),
            "unit": format!("kg {}^2", unit.as_str()),
            "about": "centre",
            "principal": moments
                .iter()
                .zip(axes)
                .map(|(m, a)| json!({
                    "moment": value(Measured::Bounded { value: *m, bound: inertia_bound }, Kind::Inertia, unit),
                    "axis": [a.get().x, a.get().y, a.get().z],
                }))
                .collect::<Vec<_>>(),
        });
    }
    v
}

#[cfg(test)]
mod tests {
    use crate::assembly::tests::{place_in, project};
    use crate::error::Code;
    use crate::testing::call;
    use serde_json::json;

    fn steel(s: &mut crate::session::Session) {
        call(
            s,
            "materials.set",
            json!({"name": "steel", "density": "7850 kg/m^3", "default": true}),
        )
        .unwrap();
    }

    /// #2453: a body's size is worked out once, with its mass, however
    /// often it is placed and asked for: an assembly of 3,000 copies
    /// answers a second time from what the first kept.
    #[test]
    fn a_bodys_size_is_kept_with_its_mass() {
        let (dir, mut s) = project();
        steel(&mut s);
        for (at, x) in [("one", 0.0), ("two", 1.0)] {
            let at_x = [x, 0.0, 0.0];
            place_in(dir.path(), "frame", at, "plate", json!("working"), at_x);
        }
        s.reload().unwrap();
        let ask = |s: &mut _| call(s, "mass", json!({"of": "frame"})).unwrap();
        assert!(ask(&mut s).get("warnings").is_none());
        // A size only the cache could give: were any body boxed again,
        // its centre would be sure.
        let kept = &mut s.caches_mut().mass_mut().found;
        assert_eq!(kept.len(), 1);
        for w in kept.values_mut() {
            assert!(w.size.unwrap() > 0.0);
            w.size = Some(0.0);
        }
        let v = ask(&mut s);
        let warned = v["warnings"].as_array().unwrap();
        assert_eq!(warned.len(), 1, "{v}");
        assert_eq!(warned[0]["of"], "plate/slab", "{v}");
        assert_eq!(warned[0]["uncertain"], json!(["centre"]), "{v}");
    }

    /// #2371: which parts have a field body is read from their files: no
    /// part's rebuild the budget let go comes back to say it.
    #[test]
    fn the_field_bodies_an_assembly_doesnt_weigh_bring_back_no_part() {
        let (_d, mut s) = crate::field::tests::beside_plain_parts();
        for (asm, skipped) in [("plain", 0), ("a", 1)] {
            let asm = super::Id::parse(asm, "part").unwrap();
            let out = crate::field::tests::brings_back(&mut s, 0, |s| {
                let model = s.model(&asm, &crate::doc::assembly::Rev::Working).unwrap();
                let placed = model.occurrences.iter();
                super::field_skips(s, placed.map(|o| (o.part.clone(), o.rev.clone()))).unwrap()
            });
            assert_eq!(out.len(), skipped, "{out:?}");
        }
    }

    /// #2458: a body that can't be weighed is named, and the ones after it
    /// are kept.
    #[test]
    fn a_body_that_cant_be_weighed_is_named_and_the_others_are_kept() {
        let (_dir, mut s) = project();
        let sketch = json!({"part": "plate", "type": "sketch", "id": "s", "plane": "xy"});
        call(&mut s, "feature.add", sketch).unwrap();
        let ops = crate::sketch::tests::rectangle_ops();
        let edit = json!({"part": "plate", "sketch": "s", "ops": ops});
        call(&mut s, "sketch.edit", edit).unwrap();
        let sheet = json!({"part": "plate", "type": "planar", "id": "w", "sketch": "s"});
        call(&mut s, "feature.add", sheet).unwrap();
        let (sheet, slab) = (
            crate::measure::locate(&mut s, "plate/w").unwrap(),
            crate::measure::locate(&mut s, "plate/slab").unwrap(),
        );
        // The kernel weighs no sheet, and `run` never asks it to.
        let wanted = [
            ("a".to_owned(), &sheet[0], 1.0),
            ("b".to_owned(), &slab[0], 1.0),
        ];
        let mut cache = super::Cache::default();
        let e = super::weigh(&mut cache, &wanted, &Default::default()).unwrap_err();
        assert_eq!(e.code, Code::MeasureFailed);
        assert_eq!(e.details["entities"], json!(["plate/w"]), "{e:?}");
        assert!(cache.found.contains_key("b"), "the slab's is kept");
        assert_eq!(cache.len(), 1);
    }

    /// #1950: a part with a failing feature is weighed as the last shape
    /// that built, and the answer says so once, for the part, a solid of
    /// it, and an assembly placing it twice.
    #[test]
    fn a_part_that_doesnt_all_build_is_weighed_and_says_so() {
        let (dir, mut s) = project();
        steel(&mut s);
        for (at, x) in [("one", 0.0), ("two", 1.0)] {
            place_in(
                dir.path(),
                "frame",
                at,
                "plate",
                json!("working"),
                [x, 0.0, 0.0],
            );
        }
        s.reload().unwrap();
        let asked = ["plate", "plate/slab", "frame", "frame/one"];
        let whole: Vec<_> = asked
            .map(|of| {
                let v = call(&mut s, "mass", json!({"of": of})).unwrap();
                assert!(v.get("warnings").is_none(), "{of}: {v}");
                v["volume"].clone()
            })
            .into();
        // Cuts the whole plate away, then two more read what it left.
        for (id, size) in [("gone", 500), ("c1", 1), ("c2", 1)] {
            let f = json!({"part": "plate", "type": "box", "id": id, "operation": "cut",
                           "targets": ["slab"], "params": {"x": size, "y": size, "z": size},
                           "placement": {"origin": [-1, -1, -1]}, "allow_no_effect": true});
            call(&mut s, "feature.add", f).unwrap();
        }
        for (of, whole) in asked.iter().zip(whole) {
            let v = call(&mut s, "mass", json!({"of": of})).unwrap();
            assert_eq!(v["volume"], whole, "{of}");
            let w = v["warnings"].as_array().unwrap();
            assert_eq!(w.len(), 1, "{of}: {w:?}");
            assert_eq!(w[0]["code"], "feature_failed", "{of}");
            assert_eq!(
                (&w[0]["part"], &w[0]["feature"]),
                (&json!("plate"), &json!("gone"))
            );
            assert_eq!(w[0]["dependents"]["count"], 2, "{of}: {w:?}");
            let text = w[0]["message"].as_str().unwrap();
            assert!(
                text.contains("so plate is weighed as the last shape that built"),
                "{text}"
            );
        }
        // Another part is weighed whole.
        let v = call(&mut s, "mass", json!({"of": "bolt"})).unwrap();
        assert!(v.get("warnings").is_none(), "{v}");
    }

    /// A placed part whose own file can't be read holds nothing: what shows
    /// or weighs the assembly names it once, and an export refuses.
    #[test]
    fn a_placed_part_that_cant_be_read_is_named() {
        let (dir, mut s) = project();
        steel(&mut s);
        for (at, part) in [("one", "plate"), ("two", "plate"), ("pin", "bolt")] {
            place_in(
                dir.path(),
                "frame",
                at,
                part,
                json!("working"),
                [0.0, 0.0, 0.0],
            );
        }
        let file = dir.path().join("parts/plate/part.json");
        let good = std::fs::read(&file).unwrap();
        let bolt = call(&mut s, "mass", json!({"of": "bolt"})).unwrap()["volume"].clone();
        for bad in [Some("{"), Some("{}"), None] {
            match bad {
                Some(text) => std::fs::write(&file, text).unwrap(),
                None => std::fs::remove_file(&file).unwrap(),
            }
            s.reload().unwrap();
            let v = call(&mut s, "mass", json!({"of": "frame"})).unwrap();
            assert_eq!(v["volume"], bolt, "{v}");
            let shown = call(&mut s, "inspect", json!({"part": "frame"})).unwrap();
            let own = call(&mut s, "inspect", json!({"part": "plate"})).unwrap();
            let one = call(
                &mut s,
                "inspect",
                json!({"part": "frame", "feature": "one"}),
            )
            .unwrap();
            for v in [v, shown, own, one] {
                let w = v["warnings"].as_array().unwrap();
                assert_eq!(w.len(), 1, "{bad:?}: {w:?}");
                assert_eq!(
                    (&w[0]["code"], &w[0]["part"]),
                    (&json!("part_failed"), &json!("plate")),
                    "{w:?}"
                );
                assert!(w[0]["error"]["code"].is_string(), "{w:?}");
            }
            let mut out = json!({"part": "frame"});
            let e = call(&mut s, "export", out.clone()).unwrap_err();
            assert_eq!(e.code, Code::ExportFailed, "{e:?}");
            assert!(e.message.contains(": 1 part can't be read ("), "{e}");
            assert_eq!(e.details["failing"][0]["part"], "plate");
            out["skip_failing"] = json!(true);
            let v = call(&mut s, "export", out).unwrap();
            assert_eq!(v["skipped"][0]["part"], "plate", "{v}");
            let said = v["warnings"][0]["message"].as_str().unwrap();
            assert!(said.starts_with("part plate can't be read ("), "{said}");
            let omitted = v["transfer"]["omitted"].as_array().unwrap();
            let left = omitted.iter().find(|o| o["what"] == "features").unwrap();
            assert!(
                left["summary"]
                    .as_str()
                    .unwrap()
                    .starts_with("1 part(s) that can't be read left out"),
                "{left}"
            );
        }
        std::fs::write(&file, good).unwrap();
        s.reload().unwrap();
        let v = call(&mut s, "mass", json!({"of": "frame"})).unwrap();
        assert!(v.get("warnings").is_none(), "{v}");
    }

    #[test]
    fn a_plate_weighs_its_volume_times_its_density() {
        let (_dir, mut s) = project();
        let v = call(&mut s, "mass", json!({"of": "plate"})).unwrap();
        // No library: geometry only, and a warning.
        assert!(v.get("mass").is_none() && v.get("inertia").is_none(), "{v}");
        assert_eq!(v["warnings"][0]["code"], "material_missing");
        assert_eq!(v["volume"]["value"], "25000 mm^3");
        steel(&mut s);
        let v = call(&mut s, "mass", json!({"of": "plate"})).unwrap();
        let kg = 7850.0 * 25e-6;
        assert!(
            (v["mass"]["kg"].as_f64().unwrap() - kg).abs() < 1e-12,
            "{v}"
        );
        assert!(v.get("warnings").is_none(), "{v}");
        let c = &v["centre"]["m"];
        assert!((c[0].as_f64().unwrap() - 0.05).abs() < 1e-12, "{v}");
        // About its centre: m (b² + c²) / 12 about x.
        let ixx = kg * (0.05f64 * 0.05 + 0.005 * 0.005) / 12.0;
        let got = v["inertia"]["kg_m2"][0][0].as_f64().unwrap();
        assert!(
            (got - ixx).abs() < 1e-12 * ixx.max(1.0),
            "{got} against {ixx}"
        );
        assert_eq!(v["parts"][0]["material"], "steel");
        // The same again comes from the cache.
        let n = s.caches().mass().len();
        assert_eq!(
            call(&mut s, "mass", json!({"of": "plate/slab"})).unwrap()["mass"],
            v["mass"]
        );
        assert_eq!(s.caches().mass().len(), n);
    }

    #[test]
    fn an_assembly_adds_its_occurrences_where_they_are() {
        let (dir, mut s) = project();
        steel(&mut s);
        place_in(
            dir.path(),
            "frame",
            "p1",
            "plate",
            json!("working"),
            [0.0, 0.0, 0.0],
        );
        place_in(
            dir.path(),
            "frame",
            "p2",
            "plate",
            json!("working"),
            [0.0, 0.0, 0.1],
        );
        s.refresh().unwrap();
        let one = call(&mut s, "mass", json!({"of": "plate"})).unwrap();
        let both = call(&mut s, "mass", json!({"of": "frame"})).unwrap();
        let kg = one["mass"]["kg"].as_f64().unwrap();
        assert!((both["mass"]["kg"].as_f64().unwrap() - 2.0 * kg).abs() < 1e-12);
        let z = both["centre"]["m"][2].as_f64().unwrap();
        assert!((z - (0.0025 + 0.05)).abs() < 1e-12, "{both}");
        // Two plates 100 mm apart: each 50 mm from the centre.
        let ixx = 2.0 * one["inertia"]["kg_m2"][0][0].as_f64().unwrap() + 2.0 * kg * 0.05 * 0.05;
        let got = both["inertia"]["kg_m2"][0][0].as_f64().unwrap();
        assert!((got - ixx).abs() < 1e-12, "{got} against {ixx}");
        assert_eq!(both["parts"][0]["solids"], 2);
        assert_eq!(both["kind"], "assembly");
        let occ = call(&mut s, "mass", json!({"of": "frame/p2"})).unwrap();
        assert_eq!(occ["kind"], "occurrence");
    }

    #[test]
    fn refusals() {
        let (_dir, mut s) = project();
        let body = call(&mut s, "inspect", json!({"part": "plate"})).unwrap()["bodies"][0].clone();
        let face = format!("plate/slab/{}", body["faces"][0]["name"].as_str().unwrap());
        assert_eq!(
            call(&mut s, "mass", json!({"of": face})).unwrap_err().code,
            Code::InvalidParam
        );
        assert_eq!(
            call(&mut s, "mass", json!({"of": "plate", "tolerance": 0.5}))
                .unwrap_err()
                .code,
            Code::InvalidParam
        );
        assert_eq!(
            call(&mut s, "mass", json!({"of": "nope"}))
                .unwrap_err()
                .code,
            Code::NotFound
        );
        assert_eq!(
            call(&mut s, "mass", json!({"of": "frame"}))
                .unwrap_err()
                .code,
            Code::NotFound
        );
    }
}
