//! Patterns of joins, cuts and holes (ryucad 27.C).

use super::Given;
use super::{BodyUse, Check, FeatureKind, Place, Write};
use crate::doc::files::Feature;
use crate::doc::id::Id;
use crate::doc::project::Part;
use crate::doc::solid::Operation;
use crate::error::{Code, Error, Result};
use crate::expr::Env;
use crate::geometry::geom_json;
use crate::rebuild::{
    Applied, Built, Made, Results, ToolBody, apply_all, finish, instance_json, read,
};
use crate::solid::Solids;
use crate::units::Unit;
use ryukei::boolean::BooleanOp;
use ryukei::geom::Rigid;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::sync::Arc;

/// A pattern as output reports it: its file's fields, every spacing,
/// count and angle as written and as a value, every reference as
/// `<part>/<feature>/<name>`.
fn pattern_report(part: &Id, x: &crate::doc::pattern::Pattern) -> Value {
    use crate::doc::pattern::Kind;
    let mut v = x.fields();
    match &x.kind {
        Kind::Linear { first, second } => {
            v["spacing"] = first.spacing.report();
            v["count"] = first.count.report();
            if let Some(r) = second {
                v["spacing2"] = r.spacing.report();
                v["count2"] = r.count.report();
            }
        }
        Kind::Circular { count, angle, .. } => {
            v["count"] = count.report();
            v["angle"] = angle.report();
        }
        Kind::Mirror { .. } => {}
        // A fill's spacings and margin (ryucad 28.C); its face and
        // direction are references, below.
        Kind::Fill {
            spacing,
            spacing2,
            margin,
            ..
        } => {
            v["spacing"] = spacing.report();
            if let Some(s) = spacing2 {
                v["spacing2"] = s.report();
            }
            if let Some(m) = margin {
                v["margin"] = m.report();
            }
        }
    }
    for (role, r) in x.geometry() {
        v[role] = json!(r.text(part));
    }
    v
}

pub(crate) const PATTERN: [&str; 17] = [
    "form",
    "features",
    "direction",
    "spacing",
    "count",
    "direction2",
    "spacing2",
    "count2",
    "reverse",
    "reverse2",
    "axis",
    "angle",
    "plane",
    "skip",
    "targets",
    "face",
    "margin",
];

/// A pattern from `current`'s fields (none for a new one, whose form,
/// left out, is what its fields say: a mirror with a plane, circular with
/// an axis, a fill with a face, else linear) with what was given laid
/// over them. A new form
/// keeps only the fields it takes; references (a direction, an axis, a
/// plane) are given as text and kept as a file holds them; `direction2`
/// `""` drops the second direction, and no skips, or false, is the
/// default.
pub(crate) fn pattern_from(
    current: Option<&crate::doc::pattern::Pattern>,
    given: &Given,
    part: &Id,
    unit: Unit,
    env: &Env,
) -> Result<Feature> {
    use crate::doc::pattern::Pattern;
    let f = &given.fields;
    let fresh = || {
        let form = match (&f.plane, &f.axis) {
            _ if f.face.is_some() => "fill",
            (Some(_), _) => "mirror",
            (None, Some(_)) => "circular",
            _ => "linear",
        };
        json!({ "form": form })
    };
    let mut v = current.map_or_else(fresh, Pattern::fields);
    let o = v.as_object_mut().expect("an object");
    const SECOND: [&str; 4] = ["direction2", "spacing2", "count2", "reverse2"];
    if let Some(form) = &f.form {
        let takes: &[&str] = match form.as_str() {
            "linear" => &[
                "direction",
                "spacing",
                "count",
                "reverse",
                "direction2",
                "spacing2",
                "count2",
                "reverse2",
                "skip",
            ],
            "circular" => &["axis", "count", "angle", "skip"],
            "fill" => &["face", "direction", "spacing", "spacing2", "margin", "skip"],
            _ => &[],
        };
        o.retain(|k, _| {
            takes.contains(&k.as_str()) || ["features", "targets"].contains(&k.as_str())
        });
        o.insert("form".into(), json!(form));
    }
    // A geometric reference given as text, kept as a file holds it.
    let entity = |t: &str, at: &str| geom_json(t, part, at);
    if f.direction2.as_deref() == Some("") {
        o.retain(|k, _| !SECOND.contains(&k.as_str()));
    }
    for (k, x) in [
        ("direction", &f.direction),
        ("direction2", &f.direction2),
        ("axis", &f.axis),
        ("plane", &f.plane),
        ("face", &f.face),
    ] {
        if let Some(t) = x.as_deref().filter(|t| !t.is_empty()) {
            o.insert(k.into(), entity(t, &format!("/{k}"))?);
        }
    }
    for (k, x) in [
        ("spacing", &f.spacing),
        ("count", &f.count),
        ("spacing2", &f.spacing2),
        ("count2", &f.count2),
        ("angle", &f.angle),
    ] {
        if let Some(x) = x {
            o.insert(k.into(), x.clone());
        }
    }
    match &f.margin {
        Some(Value::String(s)) if s.is_empty() => {
            o.remove("margin");
        }
        Some(x) => {
            o.insert("margin".into(), x.clone());
        }
        None => {}
    }
    for (k, x) in [("reverse", f.reverse), ("reverse2", f.reverse2)] {
        match x {
            Some(true) => {
                o.insert(k.into(), json!(true));
            }
            Some(false) => {
                o.remove(k);
            }
            None => {}
        }
    }
    match &f.skip {
        Some(x) if x == &json!([]) => {
            o.remove("skip");
        }
        Some(x) => {
            o.insert("skip".into(), x.clone());
        }
        None => {}
    }
    if let Some(x) = &f.features {
        o.insert("features".into(), json!(x));
    }
    if let Some(t) = &f.targets {
        o.insert("targets".into(), json!(t));
    }
    // What the form needs and nothing gave it.
    let needs: &[(&str, &str)] = match o.get("form").and_then(Value::as_str) {
        Some("linear") => &[
            (
                "direction",
                "an origin axis, a straight edge or a planar face",
            ),
            ("spacing", "the distance between instances"),
            ("count", "how many instances, the seed's included"),
        ],
        Some("circular") => &[
            (
                "axis",
                "an origin axis, a straight or circular edge, or a cylindrical or conical face",
            ),
            ("count", "how many instances, the seed's included"),
            (
                "angle",
                "the span: 360 deg spaces the count evenly round a whole turn, less spans first to last",
            ),
        ],
        Some("mirror") => &[("plane", "an origin plane or a planar face")],
        Some("fill") => &[
            ("face", "the planar face the lattice fills"),
            ("spacing", "the distance between rows"),
        ],
        _ => &[],
    };
    let form = o.get("form").and_then(Value::as_str).unwrap_or_default();
    if let Some((k, what)) = needs.iter().find(|(k, _)| !o.contains_key(*k)) {
        return Err(Error::new(
            Code::InvalidParam,
            format!("a {form} pattern needs {k}: {what}"),
        )
        .with("param", *k)
        .with("pointer", format!("/{k}")));
    }
    let mut o = crate::doc::files::Obj::new(&v, "")?;
    let p = Pattern::from_fields(&mut o, unit, env)?;
    o.finish()?;
    Ok(Feature::Pattern(p))
}

/// Patterns of joins, cuts and holes.
pub(crate) struct Patterns;

impl FeatureKind for Patterns {
    fn types(&self) -> &'static [&'static str] {
        &["pattern"]
    }

    fn fields(&self, _ty: &str) -> &'static [&'static str] {
        &PATTERN
    }

    fn body(&self, _ty: &str) -> BodyUse {
        BodyUse::NONE
    }

    // A pattern with no targets acts on its first seed's.
    fn before_targets(&self, _ty: &str, cx: &mut Write<'_>) -> Result<()> {
        if cx.given.fields.targets.is_some() {
            return Ok(());
        }
        let Place::New { id, .. } = cx.place else {
            return Ok(());
        };
        let pid = cx.part;
        let p = cx.session.project().part(pid)?;
        let seed = cx.given.fields.features.as_ref().and_then(|s| s.first());
        let theirs = seed
            .and_then(|s| Id::parse(s, "feature").ok())
            .and_then(|s| p.features.get(&s).cloned())
            .and_then(|f| f.ok());
        match (seed, theirs) {
            (_, Some(f)) if !f.targets().is_empty() => {
                cx.given.fields.targets = Some(f.targets().iter().map(|t| t.to_string()).collect());
            }
            // Its seed's own fault says what's wrong with it.
            (Some(seed), Some(f)) => {
                return Err(Error::new(
                    Code::ReferenceWrongKind,
                    format!(
                        "{}its seed {seed} is a {} that joins or cuts nothing; a pattern repeats joins, cuts and holes",
                        id.map(|i| format!("pattern {i}: ")).unwrap_or_default(),
                        f.type_name()
                    ),
                )
                .with("seed", seed)
                .with("pointer", "/features/0"));
            }
            (Some(seed), None)
                if Id::parse(seed, "feature").is_ok_and(|s| !p.features.contains_key(&s)) =>
            {
                return Err(Error::new(
                    Code::NotFound,
                    format!("a pattern's seed {seed} isn't a feature of part {pid}"),
                )
                .with("seed", seed)
                .with("pointer", "/features/0"));
            }
            _ => {}
        }
        Ok(())
    }

    fn from_given(
        &self,
        _ty: &str,
        current: Option<&Feature>,
        cx: &mut Write<'_>,
    ) -> Result<Feature> {
        pattern_from(
            current.and_then(Feature::pattern),
            &cx.given,
            cx.part,
            cx.unit,
            cx.env,
        )
    }

    fn report(&self, part: &Part, _unit: crate::units::Unit, f: &Feature) -> Value {
        pattern_report(&part.id, f.pattern().expect("a pattern"))
    }

    // What its directions, axis and plane are; where the instances land
    // only rebuild can tell.
    fn check(&self, cx: &Check<'_>, f: &Feature) -> Result<()> {
        let x = f.pattern().expect("a pattern");
        crate::pattern::motions(&cx.proposed(f), cx.id, x, cx.results).map(|_| ())
    }

    fn rebuild(&self, cx: &super::RebuildCx<'_>, f: &Feature) -> super::Outcome {
        let Feature::Pattern(p) = f else {
            unreachable!("a pattern")
        };
        // A pattern of forms presses its instances in one kernel call.
        let first = p.features.first().and_then(|s| cx.part.features.get(s));
        if let Some(Ok(Feature::Form(_))) = first {
            return super::made(crate::form::build_pattern(
                cx.part, cx.solids, cx.id, p, cx.before, cx.run,
            ));
        }
        super::made(build_pattern(
            cx.part, cx.solids, cx.id, f, p, cx.before, cx.run,
        ))
    }

    fn reads<'f>(&self, f: &'f Feature) -> Vec<crate::kind::Read<'f>> {
        crate::kind::targets(f, "targets", None, None)
    }
}

/// A pattern: its targets as it sees them, with every instance of every
/// seed's own body, moved, in one kernel call per target. An instance
/// that changes nothing, or that alone the kernel refuses, is named.
pub(crate) fn build_pattern(
    part: &Part,
    solids: &Solids,
    id: &Id,
    f: &Feature,
    p: &crate::doc::pattern::Pattern,
    before: &dyn Results,
    run: &crate::rebuild::Run,
) -> Result<Made> {
    use crate::pattern::{Motion, instance_key};
    let targets: Vec<(&Id, &Built)> = p
        .targets
        .iter()
        .map(|t| Ok((t, read(part, solids, id, f, "targets", t, before)?)))
        .collect::<Result<_>>()?;
    let (operation, seeds) = crate::pattern::seeds(part, id, p, before)?;
    let motions = crate::pattern::motions(part, id, p, before)?;
    if motions.is_empty() {
        return Err(Error::new(
            Code::OperationNoEffect,
            format!("pattern {id} has no instance but its seeds: every other one is skipped"),
        )
        .with("feature", id)
        .with("pointer", "/skip"));
    }
    // A hole seed whose tool depends on its exit (a far side,
    // through_next): its sizes and sketch read again, and its tools by
    // exit, shared by every instance with the same exit.
    let target_bodies: Vec<&Built> = targets.iter().map(|(_, b)| *b).collect();
    let work = crate::work::work(run.job);
    let mut inputs: BTreeMap<
        &Id,
        (
            crate::hole::derive::Sizes,
            Option<&crate::sketch::Solved>,
            &crate::doc::hole::Hole,
        ),
    > = BTreeMap::new();
    for (seed, _) in &seeds {
        if let Some(Ok(Feature::Hole(h))) = part.features.get(*seed)
            && crate::hole::needs_exits(h)
        {
            let sizes = crate::hole::derive::derive(h, part.hole_standards.as_deref())
                .map_err(crate::hole::derive::at_rebuild)?;
            let solved = match &h.sketch {
                Some(sk) => Some(crate::rebuild::sketch_input(part, seed, sk, before)?),
                None => None,
            };
            inputs.insert(*seed, (sizes, solved, h));
        }
    }
    let mut exit_tools: BTreeMap<&Id, crate::hole::ExitTools> = BTreeMap::new();
    for (seed, (sizes, solved, h)) in &inputs {
        let t = match solved {
            Some(solved) => crate::hole::ExitTools::new(
                part,
                seed,
                h,
                sizes,
                crate::hole::Drill::of_sketch(solved, h.reverse)?,
                &target_bodies,
                before,
            )?,
            None => crate::hole::ExitTools::at_places(part, seed, h, sizes, &target_bodies),
        };
        exit_tools.insert(*seed, t);
    }
    // Each instance's own tool where its exit gives it one, in the order
    // of motions, seeds and places: measured where the instance puts the
    // seed's axis (a mirror's along the reflected axis).
    // Instances whose axis meets none of the targets: skipped (#816), by
    // their index in `by_exit`, with what to warn of.
    let mut missed_at: std::collections::BTreeSet<usize> = std::collections::BTreeSet::new();
    let mut missed: Vec<Error> = Vec::new();
    let mut by_exit: Vec<Option<Arc<Built>>> = Vec::new();
    for ([i, j], m) in &motions {
        let instance = instance_json(p, [*i, *j]);
        for (seed, a) in &seeds {
            for (point, place) in &a.places {
                let Some(t) = exit_tools.get_mut(*seed) else {
                    by_exit.push(None);
                    continue;
                };
                let (at, axis) = match m {
                    Motion::Rigid(r) => {
                        let full = r.then_after(place);
                        (full.apply_point(t.origin()), full.apply_vector(t.down()))
                    }
                    Motion::Mirror(plane) => {
                        let mirror = ryukei::geom::Mirror::in_plane_of(plane.frame());
                        (
                            mirror.apply_point(place.apply_point(t.origin())),
                            mirror.apply_vector(place.apply_vector(t.down())),
                        )
                    }
                };
                let label = format!("{id}[{instance}]");
                match t.exit(id, &label, at, axis, &work) {
                    Ok(e) => {
                        let k = t.tool(e)?;
                        by_exit.push(Some(Arc::clone(&t.tools[k].1)));
                    }
                    Err(e) if e.code == Code::OperationNoEffect => {
                        let mut e = Error::new(
                            Code::OperationNoEffect,
                            format!(
                                "pattern {id}: the axis of {seed} at instance {instance} meets none of its targets"
                            ),
                        )
                        .with("feature", id)
                        .with("tool", id)
                        .with("seed", *seed)
                        .with("instance", &instance);
                        if let Some(pt) = point {
                            e = e.with("point", pt);
                        }
                        missed_at.insert(by_exit.len());
                        missed.push(e);
                        by_exit.push(None);
                    }
                    Err(e) => return Err(e),
                }
            }
        }
    }
    // A seed's tool at its place `k`, or the instance's own by its exit.
    let tool_of = |n: usize, a: &'_ Applied, k: usize| -> Arc<Built> {
        by_exit[n]
            .clone()
            .unwrap_or_else(|| Arc::clone(a.body_at(k)))
    };
    // A mirror image is a body of its own: each seed's, at each place,
    // reflected.
    let mut mirrored: Vec<Built> = Vec::new();
    let mut n = 0;
    for (_, m) in &motions {
        let Motion::Mirror(plane) = m else {
            n += seeds.iter().map(|(_, a)| a.places.len()).sum::<usize>();
            continue;
        };
        for (seed, a) in &seeds {
            for (k, (_, place)) in a.places.iter().enumerate() {
                if missed_at.contains(&n) {
                    n += 1;
                    continue;
                }
                let own = tool_of(n, a, k);
                n += 1;
                let body = own
                    .body
                    .transformed(place)
                    .and_then(|b| b.mirrored(plane))
                    .map_err(|e| {
                        Error::new(
                            Code::RebuildFailed,
                            format!("pattern {id}: the mirror image of {seed} leaves the size box"),
                        )
                        .with("feature", id)
                        .with("seed", *seed)
                        .with("kernel", format!("{e:?}"))
                    })?;
                let journal = own.journal.clone();
                let origins = (*own.origins).clone();
                mirrored.push(finish(id, "pattern", (body, journal), origins)?);
            }
        }
    }
    let mut images = mirrored.iter();
    let mut tools: Vec<ToolBody> = Vec::new();
    let mut n = 0;
    for ([i, j], m) in &motions {
        let instance = instance_json(p, [*i, *j]);
        for (seed, a) in &seeds {
            for (k, (point, place)) in a.places.iter().enumerate() {
                if missed_at.contains(&n) {
                    n += 1;
                    continue;
                }
                let mut label = json!({"feature": id, "seed": seed, "instance": instance});
                if let Some(pt) = point {
                    label["point"] = json!(pt);
                }
                let own: &Built = match &by_exit[n] {
                    Some(b) => b.as_ref(),
                    None => a.body_at(k).as_ref(),
                };
                n += 1;
                let (built, place) = match m {
                    Motion::Rigid(r) => (own, r.then_after(place)),
                    Motion::Mirror(_) => {
                        (images.next().expect("an image per place"), Rigid::IDENTITY)
                    }
                };
                tools.push(ToolBody {
                    key: instance_key(&part.id, id, seed, point.as_ref(), [*i, *j]),
                    built,
                    place,
                    name: id,
                    label: Some(label),
                });
            }
        }
    }
    let mut warnings: Vec<Value> = missed
        .iter()
        .map(|e| crate::rebuild::no_effect_warning(&part.id, e))
        .collect();
    if tools.is_empty() {
        // Every instance missed: each target passes through.
        let solids = targets
            .iter()
            .map(|(t, b)| ((*t).clone(), crate::rebuild::passed_through(b)))
            .collect();
        return Ok(Made {
            warnings,
            ..Made::new(solids)
        });
    }
    let kop = match operation {
        Operation::Join => BooleanOp::Unite,
        _ => BooleanOp::Subtract,
    };
    let (solids, applied) = apply_all(
        part,
        id,
        "pattern",
        (kop, operation.as_str()),
        &targets,
        &tools,
        run,
    )?;
    warnings.extend(applied);
    Ok(Made {
        warnings,
        ..Made::new(solids)
    })
}
