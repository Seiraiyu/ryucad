//! Field bodies (ryufield 1.B, design 1480): a `field` feature's tree as
//! `ryufield`'s nodes, compiled over its box when it founds a body, and
//! what the session reads of one (its volume with a certified bound, its
//! mesh), sampled once on first ask and kept with the rebuild's result.
//!
//! A field body is no solid: it isn't in [`crate::solid::Solids`], so no
//! B-rep feature, mate, export or drawing reads it as one, and naming it
//! where a solid goes is `wrong_body_kind` with `got: field`
//! ([`crate::rebuild::not_a_solid`]).

use crate::doc::field::{BlendOp, Cell, FieldFeature, FieldNode, Measured, Side, TpmsKind};
use crate::doc::id::Id;
use crate::doc::project::Part;
use crate::error::{Code, Error, Result};
use crate::rebuild::{Output, Results};
use ryufield::{Aabb, Field, FieldError, Node, Tpms, Volume};
use ryukei::geom::Rigid;
use ryukei::mesh::BodyMesh;
use serde_json::{Value, json};
use std::sync::{Arc, OnceLock};

/// The cells one field body's classification may judge before it is
/// `field_too_large`: the same count on every platform and thread count,
/// so the refusal is too (ryufield 1.B, Task 10).
pub const BUDGET: u64 = 100_000_000;

/// The most nodes a field's tree may hold with every reuse expanded: a
/// reuse copies its field's tree, so reuses that reuse each other could
/// otherwise double it at each step. Far above any lattice written by
/// hand; the tape the compile makes of it is deduplicated anyway.
pub const MAX_NODES: u64 = 100_000;

/// A field feature's result: its tree with every reused field in place,
/// and, when it founds a body, the field compiled over its box.
#[derive(Debug)]
pub struct FieldBuilt {
    pub node: Node,
    /// The field features it reuses, in tree order.
    pub uses: Vec<Id>,
    /// The body it founds: compiled, with its box and resolution.
    pub body: Option<FieldBody>,
    /// BLAKE3 of the compiled tree and the resolution: equal hashes, equal
    /// bodies.
    pub hash: String,
    /// `field_offset_of_boolean`, one for each offset or shell of a
    /// boolean.
    pub warnings: Vec<Value>,
    /// Its tree's nodes and depth with every reuse expanded (a lone node
    /// is 1 node, depth 0): what a reuse of it adds.
    pub nodes: u64,
    pub depth: usize,
    /// The largest error bound of its distance nodes' meshes (ryufield
    /// 1.C): 0 with none.
    pub distance_error: f64,
}

/// A field body: the compiled field, and what sampling it gave, once
/// asked.
#[derive(Debug)]
pub struct FieldBody {
    pub field: Field,
    pub bounds: Aabb,
    pub resolution: f64,
    sampled: OnceLock<std::result::Result<Arc<Sampled>, Error>>,
}

impl FieldBody {
    /// Classifies and meshes it the first time it is asked, keeping the
    /// answer (a refusal too) for every later ask of the same result.
    pub fn sampled(&self, id: &Id, job: &ryu_session::job::Job) -> Result<Arc<Sampled>> {
        if let Some(r) = self.sampled.get() {
            return r.clone();
        }
        let work = crate::work::work(job).with_budget(BUDGET);
        let r: Result<Arc<Sampled>> = (|| {
            let c = self.field.classify(&work).map_err(|e| error(id, e))?;
            let volume = self.field.volume(&c);
            let m = self.field.mesh(&c, &work).map_err(|e| error(id, e))?;
            Ok(Arc::new(Sampled {
                volume,
                uncertain: m.uncertain,
                vertex_error: m.vertex_error,
                spent: c.spent,
                classified: c,
                raw: m,
                display: OnceLock::new(),
                exports: std::sync::Mutex::new(std::collections::BTreeMap::new()),
            }))
        })();
        // A cancel is the request's, not the body's: nothing is kept.
        if let Err(e) = &r
            && e.code == Code::Cancelled
        {
            return r;
        }
        self.sampled.get_or_init(|| r).clone()
    }

    /// Its raw mesh as ryukei's, with normals from the field: what
    /// `mesh.get`, render, measure and mass read, made on first ask.
    pub fn display(&self, id: &Id, job: &ryu_session::job::Job) -> Result<Arc<BodyMesh>> {
        let s = self.sampled(id, job)?;
        Ok(Arc::clone(s.display.get_or_init(|| {
            let normals = self.field.normals(&s.raw, &s.classified);
            Arc::new(s.raw.to_body_mesh(&normals))
        })))
    }

    /// Its mesh simplified to `chord` (an export's, ryufield 1.C), with
    /// normals from the field, kept per chord.
    pub fn exported(
        &self,
        id: &Id,
        chord: f64,
        job: &ryu_session::job::Job,
    ) -> Result<Arc<BodyMesh>> {
        let s = self.sampled(id, job)?;
        let key = chord.to_bits();
        if let Some(m) = s
            .exports
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .get(&key)
        {
            return Ok(Arc::clone(m));
        }
        let work = crate::work::work(job);
        let simple = s
            .raw
            .simplify(&self.field, &s.classified, chord, &work)
            .map_err(|e| error(id, e))?;
        let normals = self.field.normals(&simple, &s.classified);
        let m = Arc::new(simple.to_body_mesh(&normals));
        s.exports
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .insert(key, Arc::clone(&m));
        Ok(m)
    }
}

/// What sampling a field body gives: its volume with its certified
/// bound, its mesh at its resolution as ryukei's (no faces or edges), and
/// what the mesher couldn't resolve.
#[derive(Debug)]
pub struct Sampled {
    pub volume: Volume,
    /// The octree, whose tapes the simplifier and normals read.
    pub classified: ryufield::Classified,
    /// The mesher's raw mesh at the body's resolution.
    pub raw: ryufield::FieldMesh,
    /// [`FieldBody::display`]'s mesh, once asked.
    display: OnceLock<Arc<BodyMesh>>,
    /// [`FieldBody::exported`]'s meshes, by the chord's bits.
    exports: std::sync::Mutex<std::collections::BTreeMap<u64, Arc<BodyMesh>>>,
    /// Leaf cells whose sign the mesher couldn't certify.
    pub uncertain: u64,
    /// The largest certified distance of a vertex from the surface.
    pub vertex_error: f64,
    /// Cells judged.
    pub spent: u64,
}

/// Builds field feature `id` of `part` from the results before it.
pub fn build(
    part: &Part,
    solids: &crate::solid::Solids,
    id: &Id,
    f: &FieldFeature,
    before: &dyn Results,
) -> Result<FieldBuilt> {
    let mut warnings = Vec::new();
    let mut nodes = 0;
    let node = to_node(
        part,
        solids,
        id,
        &f.node,
        ("/node", 0),
        before,
        &mut warnings,
        &mut nodes,
    )?;
    let depth = depth_of(&node);
    let body = match &f.resolution {
        None => None,
        Some(r) => {
            let resolution = r.meters();
            let bounds = node.bounds().map_err(|e| error(id, e))?;
            let field = Field::new(&node, resolution).map_err(|e| error(id, e))?;
            Some(FieldBody {
                field,
                bounds,
                resolution,
                sampled: OnceLock::new(),
            })
        }
    };
    let mut h = blake3::Hasher::new();
    h.update(b"ryucad.field\0");
    match &body {
        Some(b) => {
            h.update(&b.field.tape().bytes());
            h.update(&b.resolution.to_bits().to_le_bytes());
        }
        None => {
            // Checked as Field::new checks a founder's, so no tree reaches
            // the compile unchecked.
            node.check().map_err(|e| error(id, e))?;
            h.update(&ryufield::tape::Tape::compile(&node).bytes());
        }
    }
    let distance_error = distance_error(&node);
    Ok(FieldBuilt {
        distance_error,
        node,
        uses: f.uses().into_iter().cloned().collect(),
        body,
        hash: h.finalize().to_hex()[..32].to_owned(),
        warnings,
        nodes,
        depth,
    })
}

/// How deep `n` is below itself: a leaf is 0.
fn depth_of(n: &Node) -> usize {
    let below = |n: &Node| 1 + depth_of(n);
    match n {
        Node::Tpms { .. }
        | Node::Box { .. }
        | Node::Ball { .. }
        | Node::Cylinder { .. }
        | Node::HalfSpace { .. }
        | Node::Distance { .. } => 0,
        Node::Sheet { of, .. }
        | Node::Solid { of, .. }
        | Node::Offset { of, .. }
        | Node::Shell { of, .. } => below(of),
        Node::Union(of) | Node::Intersect(of) => of.iter().map(below).max().unwrap_or(0),
        Node::Subtract { from, minus } => below(from).max(below(minus)),
        Node::Blend { of, .. } => below(&of[0]).max(below(&of[1])),
    }
}

/// `field_too_large` for the tree of feature `id`, at pointer `at`.
fn too_large(id: &Id, at: &str, what: String) -> Error {
    Error::new(
        Code::FieldTooLarge,
        format!("{id}: its tree at {at} {what}: reuse fewer fields, or reuse them less deeply"),
    )
    .with("feature", id)
    .with("pointer", at)
}

/// `doc`'s tree as ryufield's, at JSON pointer `at` of feature `id`, each
/// `field` node replaced by its feature's tree.
/// `nodes` counts the expanded tree so far, refused past [`MAX_NODES`];
/// `depth` is this node's, refused past ryufield's `MAX_NODE_DEPTH` with
/// its reuses expanded.
#[allow(clippy::too_many_arguments)]
fn to_node(
    part: &Part,
    solids: &crate::solid::Solids,
    id: &Id,
    doc: &FieldNode,
    (at, depth): (&str, usize),
    before: &dyn Results,
    warnings: &mut Vec<Value>,
    nodes: &mut u64,
) -> Result<Node> {
    *nodes += 1;
    if *nodes > MAX_NODES {
        return Err(
            too_large(id, at, format!("holds more than {MAX_NODES} nodes"))
                .with("max_nodes", MAX_NODES),
        );
    }
    let sub = |n: &FieldNode, k: &str, w: &mut Vec<Value>, c: &mut u64| -> Result<Box<Node>> {
        Ok(Box::new(to_node(
            part,
            solids,
            id,
            n,
            (&format!("{at}/{k}"), depth + 1),
            before,
            w,
            c,
        )?))
    };
    let place = |p: &Option<crate::doc::files::Placement>| -> Result<Rigid> {
        p.as_ref()
            .map_or(Ok(Rigid::IDENTITY), crate::rebuild::placement)
            .map_err(|e| {
                e.with("feature", id)
                    .with("pointer", format!("{at}/placement"))
            })
    };
    let m3 = |q: &[crate::units::Quantity; 3]| q.each_ref().map(|q| q.meters());
    Ok(match doc {
        FieldNode::Tpms { kind, cell, phase } => Node::Tpms {
            kind: match kind {
                TpmsKind::Gyroid => Tpms::Gyroid,
                TpmsKind::SchwarzP => Tpms::SchwarzP,
                TpmsKind::Diamond => Tpms::Diamond,
            },
            cell: match cell {
                Cell::One(c) => [c.meters(); 3],
                Cell::Three(c) => m3(c),
            },
            phase: phase.as_ref().map_or([0.0; 3], m3),
        },
        FieldNode::Sheet { of, thickness } => Node::Sheet {
            of: sub(of, "of", warnings, nodes)?,
            thickness: thickness.meters(),
        },
        FieldNode::Solid { of, level } => Node::Solid {
            of: sub(of, "of", warnings, nodes)?,
            level: level.as_ref().map_or(0.0, |l| l.meters()),
        },
        FieldNode::Box { size, placement } => Node::Box {
            place: place(placement)?,
            size: m3(size),
        },
        FieldNode::Ball { radius, placement } => Node::Ball {
            place: place(placement)?,
            radius: radius.meters(),
        },
        FieldNode::Cylinder {
            radius,
            height,
            placement,
        } => Node::Cylinder {
            place: place(placement)?,
            radius: radius.meters(),
            height: height.meters(),
        },
        FieldNode::HalfSpace { placement } => Node::HalfSpace {
            place: place(&Some(placement.clone()))?,
        },
        FieldNode::Distance { to, signed, chord } => {
            let chord = chord
                .as_ref()
                .map_or(crate::doc::field::DISTANCE_CHORD, |c| c.meters());
            let source = match to {
                Measured::Body(b) => {
                    let need = crate::rebuild::Need {
                        role: "body",
                        want: signed.then_some(crate::kind::Want::Solid),
                        changes: false,
                        hint: Some(crate::kind::DISTANCE),
                    };
                    let built = crate::rebuild::body_as(part, solids, id, b, need, before)
                        .map_err(|e| e.with("pointer", format!("{at}/body")))?;
                    source_of(built, None, chord, *signed, id, at)?
                }
                Measured::Faces(refs) => {
                    let roles: Vec<(String, &crate::doc::reference::Reference)> = refs
                        .iter()
                        .enumerate()
                        .map(|(k, r)| (format!("{at}/faces/{k}"), r))
                        .collect();
                    let (_, built, names) = crate::surface::resolve_faces(
                        part,
                        id,
                        "field",
                        crate::reference::Follow::All,
                        &roles,
                        before,
                    )?;
                    source_of(built, Some(&names), chord, false, id, at)?
                }
            };
            Node::Distance {
                source,
                signed: *signed,
            }
        }
        FieldNode::Union(xs) | FieldNode::Intersect(xs) => {
            let of = xs
                .iter()
                .enumerate()
                .map(|(k, x)| sub(x, &format!("of/{k}"), warnings, nodes).map(|b| *b))
                .collect::<Result<Vec<_>>>()?;
            match doc {
                FieldNode::Union(_) => Node::Union(of),
                _ => Node::Intersect(of),
            }
        }
        FieldNode::Subtract { from, minus } => Node::Subtract {
            from: sub(from, "from", warnings, nodes)?,
            minus: sub(minus, "minus", warnings, nodes)?,
        },
        FieldNode::Blend { op, of, radius } => Node::Blend {
            of: [
                sub(&of[0], "of/0", warnings, nodes)?,
                sub(&of[1], "of/1", warnings, nodes)?,
            ],
            radius: radius.meters(),
            op: match op {
                BlendOp::Union => ryufield::BlendOp::Union,
                BlendOp::Intersect => ryufield::BlendOp::Intersect,
                BlendOp::Subtract => ryufield::BlendOp::Subtract,
            },
        },
        FieldNode::Offset { of, by } => {
            let of = sub(of, "of", warnings, nodes)?;
            boolean_warning(id, at, "offset", &of, warnings);
            Node::Offset {
                of,
                by: by.meters(),
            }
        }
        FieldNode::Shell {
            of,
            thickness,
            side,
        } => {
            let of = sub(of, "of", warnings, nodes)?;
            boolean_warning(id, at, "shell", &of, warnings);
            let t = thickness.meters();
            match side {
                Side::Inside => Node::Shell { of, thickness: t },
                // A wall outside: the inside shell of the field grown by
                // its thickness, `max(f - t, -f)`.
                Side::Outside => Node::Shell {
                    of: Box::new(Node::Offset { of, by: t }),
                    thickness: t,
                },
            }
        }
        FieldNode::Field { id: used } => {
            let out = crate::graph::input(part, id, used, before)?;
            match out {
                Output::Field(f) => {
                    // Checked before the copy: a reuse adds its field's
                    // whole expanded tree, less this node.
                    if depth + f.depth > ryufield::node::MAX_NODE_DEPTH {
                        return Err(too_large(
                            id,
                            at,
                            format!(
                                "is {} levels deep with {used} expanded, more than {}",
                                depth + f.depth,
                                ryufield::node::MAX_NODE_DEPTH
                            ),
                        )
                        .with("names", used)
                        .with("depth", depth + f.depth)
                        .with("max_depth", ryufield::node::MAX_NODE_DEPTH));
                    }
                    if *nodes - 1 + f.nodes > MAX_NODES {
                        return Err(too_large(
                            id,
                            at,
                            format!("holds more than {MAX_NODES} nodes with {used} expanded"),
                        )
                        .with("names", used)
                        .with("nodes", *nodes - 1 + f.nodes)
                        .with("max_nodes", MAX_NODES));
                    }
                    *nodes += f.nodes - 1;
                    f.node.clone()
                }
                _ => {
                    let ty = part
                        .features
                        .get(used)
                        .and_then(|f| f.as_ref().ok())
                        .map_or("feature", |f| f.type_name());
                    return Err(Error::new(
                        Code::ReferenceWrongKind,
                        format!("{id}: its node at {at} reuses {used}, a {ty} that is no field"),
                    )
                    .with("feature", id)
                    .with("pointer", format!("{at}/id"))
                    .with("names", used));
                }
            }
        }
    })
}

/// Distance sources by key (the body's hash, the chord and the faces),
/// most recently used last: a field rebuilt after an edit to its own
/// tree measures to meshes already made (ryufield 1.C).
type SourceSlot = Arc<ryufield::distance::Source>;
static SOURCES: std::sync::Mutex<Vec<([u8; 32], SourceSlot)>> = std::sync::Mutex::new(Vec::new());

/// How many sources are kept.
const SOURCES_KEPT: usize = 64;

/// The key a distance's source is kept by: the body's hash, the chord
/// and the face names (sorted), or the whole body.
fn source_key(
    built: &crate::rebuild::Built,
    names: Option<&[ryukei::name::Name]>,
    chord: f64,
) -> [u8; 32] {
    let mut h = blake3::Hasher::new();
    h.update(b"ryucad.field.distance\0");
    h.update(built.hash.as_bytes());
    h.update(&chord.to_bits().to_le_bytes());
    match names {
        None => {
            h.update(b"body");
        }
        Some(n) => {
            let mut n = n.to_vec();
            n.sort();
            n.dedup();
            for x in n {
                h.update(&x.to_u128().to_le_bytes());
            }
        }
    }
    *h.finalize().as_bytes()
}

/// `built`'s mesh at `chord`, every face or the faces `names`, as a
/// distance source: closed for a body with no laminar edge whose mesh
/// left no face out, which a signed distance needs.
fn source_of(
    built: &crate::rebuild::Built,
    names: Option<&[ryukei::name::Name]>,
    chord: f64,
    signed: bool,
    id: &Id,
    at: &str,
) -> Result<SourceSlot> {
    let key = source_key(built, names, chord);
    let not_closed = || {
        Error::new(
            Code::InvalidParam,
            format!(
                "{id}: the distance at {at} is signed, but its body's mesh isn't closed: measure to it \"side\": \"unsigned\""
            ),
        )
        .with("feature", id)
        .with("pointer", at)
        .with("reason", "not_closed")
    };
    let hit = {
        let mut kept = SOURCES.lock().unwrap_or_else(|p| p.into_inner());
        kept.iter().position(|(x, _)| *x == key).map(|k| {
            let hit = kept.remove(k);
            let s = Arc::clone(&hit.1);
            kept.push(hit);
            s
        })
    };
    // A kept source answers as a new one would: an unsigned distance may
    // have kept an open mesh that a signed one must refuse the same way.
    if let Some(s) = hit {
        if signed && !s.closed() {
            return Err(not_closed());
        }
        return Ok(s);
    }
    let params = ryukei::mesh::MeshParams::new(chord, 15f64.to_radians());
    let m = ryukei::mesh::tessellate(&built.body, &params).map_err(|e| {
        Error::new(
            Code::InvalidParam,
            format!(
                "{id}: the body its distance at {at} reads can't be meshed at chord {chord} m: {e}"
            ),
        )
        .with("feature", id)
        .with("pointer", at)
        .with("reason", "not_meshed")
    })?;
    let welded: Vec<[u32; 3]> = m.welded_triangles().collect();
    let mut tris = Vec::new();
    for fm in &m.faces {
        let name = built.body.face(fm.face).expect("a meshed face").name;
        if names.is_none_or(|n| n.contains(&name)) {
            for t in fm.triangles.clone() {
                tris.push(welded[t as usize].map(|i| m.positions[i as usize]));
            }
        }
    }
    let laminar = built.body.edges().any(|e| built.body.is_laminar(e));
    let closed = names.is_none() && !laminar && m.faults.is_empty();
    if signed && !closed {
        return Err(not_closed());
    }
    let error = chord + crate::mass::reference::largest_tolerance(&built.body);
    let source = ryufield::distance::Source::new(tris, closed, error, key)
        .map_err(|e| self::error(id, e).with("pointer", at))?;
    let source = Arc::new(source);
    let mut kept = SOURCES.lock().unwrap_or_else(|p| p.into_inner());
    kept.retain(|(x, _)| *x != key);
    kept.push((key, Arc::clone(&source)));
    while kept.len() > SOURCES_KEPT {
        kept.remove(0);
    }
    Ok(source)
}

#[cfg(test)]
fn sources_kept() -> usize {
    SOURCES.lock().unwrap_or_else(|p| p.into_inner()).len()
}

/// The largest error bound of `n`'s distance nodes: 0 with none.
fn distance_error(n: &Node) -> f64 {
    match n {
        Node::Distance { source, .. } => source.error(),
        Node::Sheet { of, .. }
        | Node::Solid { of, .. }
        | Node::Offset { of, .. }
        | Node::Shell { of, .. } => distance_error(of),
        Node::Union(of) | Node::Intersect(of) => of.iter().map(distance_error).fold(0.0, f64::max),
        Node::Subtract { from, minus } => distance_error(from).max(distance_error(minus)),
        Node::Blend { of, .. } => distance_error(&of[0]).max(distance_error(&of[1])),
        _ => 0.0,
    }
}

/// `field_offset_of_boolean` when `of`, the field an offset or shell at
/// `at` grows, is a boolean: its distance drifts where the operands meet.
fn boolean_warning(id: &Id, at: &str, what: &str, of: &Node, warnings: &mut Vec<Value>) {
    if matches!(
        of,
        Node::Union(_) | Node::Intersect(_) | Node::Subtract { .. } | Node::Blend { .. }
    ) {
        warnings.push(json!({
            "code": "field_offset_of_boolean",
            "feature": id,
            "pointer": at,
            "message": format!(
                "{id}: the {what} at {at} is of a boolean, whose distance is only a bound where its operands meet: offset the operands instead"
            ),
        }));
    }
}

/// ryufield's refusal as ryucad's, for feature `id`.
pub fn error(id: &Id, e: FieldError) -> Error {
    match e {
        FieldError::InvalidNode { path, reason } => Error::new(
            Code::InvalidParam,
            format!("{id}: the node at /node{path} is invalid: {reason}"),
        )
        .with("feature", id)
        .with("pointer", format!("/node{path}"))
        .with("reason", reason),
        FieldError::Unbounded { path } => Error::new(
            Code::FieldUnbounded,
            format!(
                "{id}: the field at /node{path} has no bound, so it founds no body: intersect it with a box, ball or cylinder"
            ),
        )
        .with("feature", id)
        .with("pointer", format!("/node{path}")),
        FieldError::InvalidResolution { resolution } => Error::new(
            Code::InvalidParam,
            format!("{id}: resolution {resolution} m is out of range: give 1 um or more"),
        )
        .with("feature", id)
        .with("pointer", "/body/resolution"),
        FieldError::TooDeep { depth } => Error::new(
            Code::FieldTooLarge,
            format!(
                "{id}: its box needs {depth} octree levels at its resolution, more than {}: coarsen the resolution or shrink the box",
                ryufield::octree::MAX_DEPTH
            ),
        )
        .with("feature", id)
        .with("depth", depth)
        .with("max_depth", ryufield::octree::MAX_DEPTH),
        FieldError::BudgetExceeded { spent, budget } => Error::new(
            Code::FieldTooLarge,
            format!(
                "{id}: sampling it would judge more than {budget} cells: coarsen the resolution or shrink the box"
            ),
        )
        .with("feature", id)
        .with("spent", spent)
        .with("budget", budget),
        FieldError::Cancelled => Error::new(Code::Cancelled, "cancelled while sampling a field"),
    }
}

impl FieldBuilt {
    /// What the rebuild report says of it: its box and resolution when it
    /// founds a body, and the fields it reuses.
    pub fn report(&self) -> Value {
        let mut v = json!({"uses": self.uses});
        if let Some(b) = &self.body {
            v["box"] = json!({"min": b.bounds.min, "max": b.bounds.max});
            v["resolution"] = json!(b.resolution);
        }
        if self.distance_error > 0.0 {
            v["distance_error"] = json!(self.distance_error);
        }
        v
    }
}

/// The field features of `part` that found a field body: those with a
/// resolution.
pub fn founders(part: &Part) -> std::collections::BTreeSet<Id> {
    part.features
        .iter()
        .filter_map(|(id, f)| {
            f.as_ref().ok()?.field()?.resolution.as_ref()?;
            Some(id.clone())
        })
        .collect()
}

/// The field bodies `founders` (see [`founders`]) found in a part's
/// rebuild `result`, in list order: each built one with its result, each
/// failed one with its error.
pub fn bodies<'a>(
    founders: &std::collections::BTreeSet<Id>,
    result: &'a crate::rebuild::PartResult,
) -> Vec<(&'a Id, std::result::Result<&'a Arc<FieldBuilt>, &'a Error>)> {
    result
        .features
        .iter()
        .filter(|(id, _)| founders.contains(id))
        .filter_map(|(id, r)| match r {
            Ok(Output::Field(b)) => Some((id, Ok(b))),
            Ok(_) => None,
            Err(e) => Some((id, Err(e))),
        })
        .collect()
}

/// The field body `reference` names, when it is `<part>/<feature>` of a
/// part (not an assembly) and the feature founds one, or
/// `<part>/<feature>/<name>` with the body's own name (what a pick in the
/// window gives): its part, its founder and its result. `None` for
/// anything else, left to the caller.
pub fn of_ref(
    session: &mut crate::session::Session,
    reference: &str,
) -> Result<Option<(Id, Id, Arc<FieldBuilt>)>> {
    let mut steps = reference.splitn(3, '/');
    let (Some(part), Some(fid)) = (steps.next(), steps.next()) else {
        return Ok(None);
    };
    let name = steps.next();
    let (Ok(pid), Ok(fid)) = (Id::parse(part, "part"), Id::parse(fid, "feature")) else {
        return Ok(None);
    };
    let Ok(p) = session.project().part(&pid) else {
        return Ok(None);
    };
    if !founders(p).contains(&fid) {
        return Ok(None);
    }
    if let Some(n) = name
        && n != ryukei::name::Name::from_u128(crate::rebuild::op_key(&pid, &fid).0).to_string()
    {
        return Ok(None);
    }
    let r = session.rebuilt(&pid)?;
    match r.features.iter().find(|(f, _)| *f == fid).map(|(_, x)| x) {
        Some(Ok(Output::Field(b))) => Ok(Some((pid, fid, Arc::clone(b)))),
        Some(Err(e)) => Err(e.clone()),
        _ => Ok(None),
    }
}

/// A field body's mass properties at `density`: its volume and mass with
/// the octree's certified bound; its centre and inertia from its mesh,
/// which differs from the solid only inside the octree's mixed leaves, so
/// their bounds are those leaves' moments, the centre's never further than
/// the solid reaches (#2456); its area from the mesh, every triangle of which is
/// within a leaf cell's diagonal of the surface
/// (`mass::reference::of_triangles`' bound at that chord).
pub fn mass(
    id: &Id,
    b: &FieldBuilt,
    density: f64,
    job: &ryu_session::job::Job,
) -> Result<ryukei::measure::MassProperties> {
    use ryukei::measure::Value as Measured;
    let body = b
        .body
        .as_ref()
        .ok_or_else(|| Error::new(Code::Internal, format!("{id} founds no field body")))?;
    let s = body.sampled(id, job)?;
    let mesh = body.display(id, job)?;
    let v: Vec<[f64; 3]> = mesh.positions.iter().map(|p| [p.x, p.y, p.z]).collect();
    let chord = body.resolution * 3f64.sqrt();
    let mut m = crate::mass::reference::of_triangles(&v, &mesh.triangles, density, chord, 0.0);
    m.volume = Measured::Bounded {
        value: s.volume.value,
        bound: s.volume.bound,
    };
    m.mass = Measured::Bounded {
        value: density * s.volume.value,
        bound: density * s.volume.bound,
    };
    let doubt = body
        .field
        .doubt(&s.classified, [m.centre.x, m.centre.y, m.centre.z]);
    let (least, most) = (
        s.volume.value - s.volume.bound,
        s.volume.value + s.volume.bound,
    );
    // With `c` the mesh's centre, the solid's is off it by the integral of
    // `x - c` over where they differ, over the solid's volume.
    m.centre_bound = if doubt.first < doubt.reach * least {
        doubt.first / least
    } else {
        doubt.reach
    };
    // Its inertia about `c`, then moved to its own centre.
    let shift = m.centre_bound * m.centre_bound * most;
    m.inertia_bound = density * (doubt.second + shift);
    Ok(m)
}

/// Field body `id` of `part` as a display mesh: its mesh at its
/// resolution, as one face-less mesh, with an empty B-rep body
/// (`kind: field` in `mesh.get`, one face by the body's name), and `field_unresolved` when the mesher
/// left cells it couldn't certify.
pub fn meshed(
    part: &Id,
    id: &Id,
    b: &FieldBuilt,
    job: &ryu_session::job::Job,
) -> Result<crate::mesh::Meshed> {
    let body = b
        .body
        .as_ref()
        .ok_or_else(|| Error::new(Code::Internal, format!("{id} founds no field body")))?;
    let s = body.sampled(id, job)?;
    let warning = (s.uncertain > 0).then(|| {
        json!({
            "code": "field_unresolved",
            "part": part,
            "feature": id,
            "cells": s.uncertain,
            "message": format!(
                "{part}/{id}: {} cells are finer than its resolution and are meshed as best the samples allow",
                s.uncertain
            ),
        })
    });
    Ok(crate::mesh::Meshed {
        body: ryukei::topo::Body::new(),
        hash: b.hash.clone(),
        mesh: Arc::new(crate::mesh::DisplayMesh {
            params: ryukei::mesh::MeshParams::new(
                body.resolution.max(10.0 * ryukei::tol::LINEAR_RESOLUTION),
                core::f64::consts::PI / 12.0,
            ),
            mesh: Ok(body.display(id, job)?),
        }),
        warning,
        shape: None,
        field: Some(ryukei::name::Name::from_u128(
            crate::rebuild::op_key(part, id).0,
        )),
    })
}

#[cfg(test)]
pub(crate) mod tests {
    use crate::error::Code;
    use crate::testing::{call, fresh};
    use serde_json::{Value, json};

    fn block() -> Value {
        json!({"node": "intersect", "of": [
            {"node": "sheet", "thickness": "1 mm",
             "of": {"node": "tpms", "kind": "gyroid", "cell": "8 mm"}},
            {"node": "box", "size": ["16 mm", "16 mm", "8 mm"]},
        ]})
    }

    /// A 30 x 20 x 10 mm block `bracket` and a field `infill` filling it
    /// 1 mm in, at 0.5 mm.
    pub(crate) fn bracket_part() -> (tempfile::TempDir, crate::session::Session) {
        let (dir, mut s) = fresh();
        call(&mut s, "part.create", json!({"part": "p"})).unwrap();
        call(
            &mut s,
            "feature.add",
            json!({"part": "p", "type": "box", "id": "bracket",
            "params": {"x": "30 mm", "y": "20 mm", "z": "10 mm"}}),
        )
        .unwrap();
        call(
            &mut s,
            "feature.add",
            json!({"part": "p", "type": "field", "id": "infill",
            "resolution": "0.5 mm", "node": bracket_infill("8 mm")}),
        )
        .unwrap();
        (dir, s)
    }

    fn bracket_infill(cell: &str) -> Value {
        json!({"node": "intersect", "of": [
            {"node": "sheet", "thickness": "1 mm",
             "of": {"node": "tpms", "kind": "gyroid", "cell": cell}},
            {"node": "offset", "by": "-1 mm",
             "of": {"node": "distance", "body": "bracket", "chord": "0.05 mm"}}]})
    }

    fn field_row(r: &Value) -> Value {
        r["parts"][0]["solids"]
            .as_array()
            .unwrap()
            .iter()
            .find(|x| x["kind"] == json!("field"))
            .unwrap()
            .clone()
    }

    #[test]
    fn a_distance_fills_its_body_and_reports_its_error() {
        let (_dir, mut s) = bracket_part();
        let r = call(&mut s, "rebuild", json!({"part": "p"})).unwrap();
        let f = field_row(&r);
        assert!(
            f["field"]["distance_error"].as_f64().unwrap() >= 5e-5,
            "{f}"
        );
        let m = call(&mut s, "mass", json!({"of": "p/infill"})).unwrap();
        let v = m["volume"]["m3"].as_f64().unwrap();
        // Inside the block's 28 x 18 x 8 mm core.
        assert!(v > 0.0 && v < 28e-3 * 18e-3 * 8e-3, "{m}");
    }

    #[test]
    fn a_distances_source_is_kept_and_its_body_followed() {
        let (_dir, mut s) = bracket_part();
        call(&mut s, "rebuild", json!({"part": "p"})).unwrap();
        let kept = super::sources_kept();
        // An edit to the cell meshes nothing new (other tests share the
        // cache, so it may only have grown by their sources, never this
        // one's twice).
        call(
            &mut s,
            "feature.edit",
            json!({"part": "p", "id": "infill",
            "node": bracket_infill("6 mm")}),
        )
        .unwrap();
        let before = call(&mut s, "rebuild", json!({"part": "p"})).unwrap();
        assert!(super::sources_kept() <= kept.max(1) + 8);
        // An edit to the block changes the field's hash.
        call(
            &mut s,
            "feature.edit",
            json!({"part": "p", "id": "bracket",
            "params": {"x": "32 mm"}}),
        )
        .unwrap();
        let after = call(&mut s, "rebuild", json!({"part": "p"})).unwrap();
        assert_ne!(field_row(&before)["hash"], field_row(&after)["hash"]);
    }

    #[test]
    fn a_distance_to_a_field_body_is_the_wrong_kind() {
        let (_dir, mut s) = bracket_part();
        let e = call(
            &mut s,
            "feature.add",
            json!({"part": "p",
            "type": "field", "id": "again", "resolution": "0.5 mm",
            "node": {"node": "distance", "body": "infill"}}),
        )
        .unwrap_err();
        assert_eq!(e.code, Code::WrongBodyKind, "{e}");
        assert_eq!(e.details["got"], json!("field"), "{e}");
    }

    #[test]
    fn a_distance_to_faces_is_unsigned_and_one_bodys() {
        let (_dir, mut s) = bracket_part();
        let shown = call(&mut s, "inspect", json!({"part": "p"})).unwrap();
        let faces: Vec<Value> = shown["bodies"][0]["faces"]
            .as_array()
            .unwrap()
            .iter()
            .map(|f| json!({"feature": "bracket", "name": f["name"]}))
            .collect();
        assert_eq!(faces.len(), 6);
        call(
            &mut s,
            "feature.add",
            json!({"part": "p", "type": "field", "id": "skin",
            "resolution": "0.5 mm",
            "node": {"node": "offset", "by": "1 mm",
                "of": {"node": "distance", "side": "unsigned", "faces": faces}}}),
        )
        .unwrap();
        let m = call(&mut s, "mass", json!({"of": "p/skin"})).unwrap();
        // The block's surface grown 1 mm both ways (Steiner): the block
        // grown by a 1 mm ball, 8,392.7 mm^3, less its 28 x 18 x 8 core.
        let v = m["volume"]["m3"].as_f64().unwrap();
        assert!(v > 4.0e-6 && v < 4.7e-6, "{m}");
        // Faces have no inside.
        let e = call(
            &mut s,
            "feature.add",
            json!({"part": "p", "type": "field", "id": "no",
            "node": {"node": "distance", "faces": [faces[0]]}}),
        )
        .unwrap_err();
        assert_eq!(e.details["reason"], json!("faces_unsigned"), "{e}");
    }

    #[test]
    fn a_signed_distance_is_refused_for_an_open_source_kept_or_not() {
        // Review of 1.C: a kept source returned before the closed check,
        // so a signed distance to a body whose kept mesh is open (kept by
        // an unsigned one) failed in ryufield, not as `not_closed`: the
        // error depended on what the process had kept.
        let (_dir, mut s) = bracket_part();
        let r = s.rebuilt(&Id::parse("p", "part").unwrap()).unwrap();
        let block = r
            .features
            .iter()
            .find(|(f, _)| f.as_str() == "bracket")
            .unwrap()
            .1
            .as_ref()
            .unwrap()
            .solids()[0]
            .1
            .clone();
        let id = Id::parse("f", "feature").unwrap();
        // A chord no other test measures at: the kept sources are the
        // process's, and tests run side by side.
        let chord = 1.2345e-5;
        // A closed mesh, fresh and kept alike: taken.
        assert!(source_of(&block, None, chord, true, &id, "/node").is_ok());
        assert!(source_of(&block, None, chord, true, &id, "/node").is_ok());
        // The same key holding an open mesh (one triangle), as an unsigned
        // distance to a body that meshes with faults keeps it.
        let key = source_key(&block, None, chord);
        let p = |x: f64, y: f64| ryukei::geom::Point3::new(x, y, 0.0);
        let open = ryufield::distance::Source::new(
            vec![[p(0.0, 0.0), p(0.01, 0.0), p(0.0, 0.01)]],
            false,
            chord,
            key,
        )
        .unwrap();
        {
            let mut kept = SOURCES.lock().unwrap_or_else(|p| p.into_inner());
            kept.retain(|(x, _)| *x != key);
            kept.push((key, Arc::new(open)));
        }
        let e = source_of(&block, None, chord, true, &id, "/node").unwrap_err();
        assert_eq!(e.details["reason"], json!("not_closed"), "{e}");
        assert_eq!(e.details["pointer"], json!("/node"), "{e}");
        // Unsigned, the kept open mesh is what it measures to.
        assert!(
            !source_of(&block, None, chord, false, &id, "/node")
                .unwrap()
                .closed()
        );
        SOURCES
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .retain(|(x, _)| *x != key);
    }

    pub(crate) fn gyroid_part() -> (tempfile::TempDir, crate::session::Session) {
        let (dir, mut s) = fresh();
        call(&mut s, "part.create", json!({"part": "p"})).unwrap();
        call(
            &mut s,
            "feature.add",
            json!({"part": "p", "type": "field", "id": "infill",
                   "node": block(), "resolution": "0.5 mm"}),
        )
        .unwrap();
        (dir, s)
    }

    /// Six parts of one box each, overlapping in a row in the assembly
    /// `plain`, and in the assembly `a` beside [`gyroid_part`]'s, in a
    /// session with a budget too small to hold any part's rebuild.
    pub(crate) fn beside_plain_parts() -> (tempfile::TempDir, crate::session::Session) {
        let (dir, mut s) = gyroid_part();
        let place = |of: &str, x: usize| {
            json!({"type": "instance", "id": format!("i{x}"), "of": of,
                   "placement": {"origin": [x, 0, 0]}})
        };
        let mut adds = Vec::new();
        for asm in ["a", "plain"] {
            call(
                &mut s,
                "part.create",
                json!({"part": asm, "kind": "assembly"}),
            )
            .unwrap();
        }
        for k in 0..6 {
            let part = format!("q{k}");
            call(&mut s, "part.create", json!({"part": part})).unwrap();
            let size = json!({"x": 10, "y": 10, "z": 10 + k});
            adds.push((
                part.clone(),
                json!({"type": "box", "id": "b", "params": size}),
            ));
            adds.push(("a".into(), place(&part, 8 * k)));
            adds.push(("plain".into(), place(&part, 8 * k)));
        }
        adds.push(("a".into(), place("p", 100)));
        for (part, mut feature) in adds {
            feature["part"] = json!(part);
            call(&mut s, "feature.add", feature).unwrap();
        }
        (dir, s.with_budget(1))
    }

    /// What `f` answers, asked twice, checking that the second time, with
    /// every part's rebuild let go, it brings back just `held` of them
    /// (#2371).
    pub(crate) fn brings_back<T: PartialEq + std::fmt::Debug>(
        s: &mut crate::session::Session,
        held: usize,
        f: impl Fn(&mut crate::session::Session) -> T,
    ) -> T {
        let first = f(s);
        s.trim();
        let before = s.budget_status();
        assert_eq!(before["parts_held"], 0, "{before}");
        assert_eq!(f(s), first);
        let after = s.budget_status();
        assert_eq!(after["parts_held"], held, "{after}");
        assert_eq!(after["evictions"], before["evictions"], "{after}");
        s.trim();
        first
    }
    use super::*;
    use crate::doc::files::Obj;
    use crate::expr::Env;
    use crate::units::Unit;
    use std::collections::BTreeMap;

    fn doc(v: Value) -> FieldFeature {
        let mut o = Obj::new(&v, "").unwrap();
        let f = FieldFeature::from_fields(&mut o, Unit::Mm, &Env::default()).unwrap();
        o.finish().unwrap();
        f
    }

    fn fid(s: &str) -> Id {
        Id::parse(s, "feature").unwrap()
    }

    #[test]
    fn mesh_get_answers_a_field_bodys_mesh() {
        let (_d, mut s) = gyroid_part();
        let v = call(&mut s, "mesh.get", json!({"part": "p"})).unwrap();
        let b = &v["bodies"][0];
        assert_eq!(b["feature"], json!("infill"), "{v}");
        assert!(b["triangles"].as_array().unwrap().len() > 100);
    }

    #[test]
    fn a_field_mesh_is_one_face_named_by_its_body() {
        let (_d, mut s) = gyroid_part();
        let v = call(
            &mut s,
            "mesh.get",
            json!({"part": "p", "features": ["infill"]}),
        )
        .unwrap();
        let b = &v["bodies"][0];
        assert_eq!(b["kind"], json!("field"), "{v}");
        let name = ryukei::name::Name::from_u128(
            crate::rebuild::op_key(&Id::parse("p", "part").unwrap(), &fid("infill")).0,
        );
        assert_eq!(
            b["faces"],
            json!([{"name": name.to_string(),
                    "corners": [0, b["corners"].as_array().unwrap().len()],
                    "triangles": [0, b["triangles"].as_array().unwrap().len()]}])
        );
        assert_eq!(b["edges"], json!([]));
        // The binary encoding says the same one face.
        let m = crate::scene::meshes_of(
            &mut s,
            &Id::parse("p", "part").unwrap(),
            None,
            crate::mesh::Quality::Fine,
        )
        .unwrap();
        let bytes = crate::mesh::encode(&m);
        let w = crate::mesh::decode(&bytes).unwrap();
        let faces = &w[0].mesh.as_ref().unwrap().faces;
        assert_eq!(faces.len(), 1);
        assert_eq!(crate::mesh::name_hex(&faces[0].name), name.to_string());
    }

    #[test]
    fn a_pick_on_a_field_body_names_the_body() {
        let (_d, mut s) = gyroid_part();
        let name = ryukei::name::Name::from_u128(
            crate::rebuild::op_key(&Id::parse("p", "part").unwrap(), &fid("infill")).0,
        );
        let whole = of_ref(&mut s, "p/infill").unwrap().unwrap();
        let picked = of_ref(&mut s, &format!("p/infill/{name}"))
            .unwrap()
            .unwrap();
        assert!(Arc::ptr_eq(&whole.2, &picked.2));
        let other = format!("p/infill/{}", "0".repeat(32));
        assert!(of_ref(&mut s, &other).unwrap().is_none());
        assert!(of_ref(&mut s, "p/nothing").unwrap().is_none());
    }

    #[test]
    fn a_field_body_renders() {
        let (dir, mut s) = gyroid_part();
        // The same field with no body: nothing drawn.
        call(&mut s, "part.create", json!({"part": "q"})).unwrap();
        call(
            &mut s,
            "feature.add",
            json!({"part": "q", "type": "field", "id": "infill", "node": block()}),
        )
        .unwrap();
        let r = dir.path();
        let ask = |part: &str| json!({"part": part, "width": 64, "height": 48});
        let empty = crate::testing::render_pixels(r, s, ask("q"));
        let px =
            crate::testing::render_pixels(r, crate::session::Session::open(r).unwrap(), ask("p"));
        let drawn = px.iter().zip(&empty).filter(|(a, b)| a != b).count();
        assert!(drawn > px.len() / 20, "{drawn} of {}", px.len());
    }

    #[test]
    fn measure_gives_a_field_bodys_volume_and_area_with_their_bounds() {
        let (_d, mut s) = gyroid_part();
        let v = call(&mut s, "measure", json!({"entities": ["p/infill"]})).unwrap();
        assert_eq!(
            (&v["kind"], &v["rule"]),
            (&json!("field"), &json!("body")),
            "{v}"
        );
        assert!(v["volume"]["m3"].as_f64().unwrap() > 0.0, "{v}");
        assert!(v["volume"]["bound_m3"].as_f64().unwrap() > 0.0, "{v}");
        assert!(v["area"]["m2"].as_f64().unwrap() > 0.0, "{v}");
        // The window's pick names it too.
        let name = ryukei::name::Name::from_u128(
            crate::rebuild::op_key(&Id::parse("p", "part").unwrap(), &fid("infill")).0,
        );
        let picked = call(
            &mut s,
            "measure",
            json!({"entities": [format!("p/infill/{name}")]}),
        )
        .unwrap();
        assert_eq!(picked["volume"], v["volume"]);
        // No distance to it: it has no faces, edges or vertices.
        let e = call(
            &mut s,
            "measure",
            json!({"entities": ["p/infill", "p/infill"]}),
        )
        .unwrap_err();
        assert_eq!(e.code, Code::InvalidParam);
    }

    #[test]
    fn mass_of_a_field_body_is_bounded() {
        let (_d, mut s) = gyroid_part();
        // Ten cells across its wall, so the octree proves cells full.
        call(
            &mut s,
            "feature.edit",
            json!({"part": "p", "id": "infill", "resolution": "0.1 mm"}),
        )
        .unwrap();
        let v = call(&mut s, "mass", json!({"of": "p/infill"})).unwrap();
        assert_eq!(v["kind"], json!("field"), "{v}");
        let m3 = v["volume"]["m3"].as_f64().unwrap();
        let bound = v["volume"]["bound_m3"].as_f64().unwrap();
        assert!(m3 > 0.0 && bound > 0.0 && bound < 0.5 * m3, "{v}");
        // The gyroid sheet fills about a fifth of its box.
        let boxed = 16e-3 * 16e-3 * 8e-3;
        assert!(m3 > 0.1 * boxed && m3 < 0.4 * boxed, "{m3} of {boxed}");
    }

    #[test]
    fn a_parts_mass_includes_its_field_bodies_and_an_assemblys_warns() {
        let (_d, mut s) = gyroid_part();
        // A part of field bodies alone weighs them.
        let alone = call(&mut s, "mass", json!({"of": "p"})).unwrap();
        assert_eq!(alone["solids"], json!(1), "{alone}");
        call(
            &mut s,
            "feature.add",
            json!({"part": "p", "type": "box", "id": "b",
                   "params": {"x": 10, "y": 10, "z": 10},
                   "placement": {"origin": [50, 0, 0]}}),
        )
        .unwrap();
        let part = call(&mut s, "mass", json!({"of": "p"})).unwrap();
        let field = call(&mut s, "mass", json!({"of": "p/infill"})).unwrap();
        let total = part["volume"]["m3"].as_f64().unwrap();
        let one = field["volume"]["m3"].as_f64().unwrap();
        assert!((total - (1e-6 + one)).abs() < 1e-12, "{total} {one}");
        assert_eq!(part["solids"], json!(2));
        assert!(part["volume"]["bound_m3"].as_f64().unwrap() > 0.0, "{part}");
        // An assembly weighs solids only, for now, and says so.
        call(
            &mut s,
            "part.create",
            json!({"part": "a", "kind": "assembly"}),
        )
        .unwrap();
        call(
            &mut s,
            "feature.add",
            json!({"part": "a", "type": "instance", "id": "one", "of": "p"}),
        )
        .unwrap();
        let asm = call(&mut s, "mass", json!({"of": "a"})).unwrap();
        assert_eq!(asm["solids"], json!(1), "{asm}");
        let codes: Vec<&Value> = asm["warnings"]
            .as_array()
            .unwrap()
            .iter()
            .map(|w| &w["code"])
            .collect();
        // (And material_missing: the test project has no materials.)
        assert_eq!(
            codes.iter().filter(|c| **c == "mass_field_skipped").count(),
            1,
            "{asm}"
        );
        // So does an occurrence of the part.
        let one = call(&mut s, "mass", json!({"of": "a/one"})).unwrap();
        assert_eq!(one["solids"], json!(1), "{one}");
        let skipped: Vec<&Value> = one["warnings"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|w| w["code"] == "mass_field_skipped")
            .collect();
        assert_eq!(skipped.len(), 1, "{one}");
        assert_eq!(skipped[0]["solid"], json!("infill"), "{one}");
    }

    #[test]
    fn reuse_deeper_than_the_cap_is_refused_at_the_reuse() {
        // Each field 60 solids over the one before: the second is 120
        // deep once expanded, past MAX_NODE_DEPTH. Refused cleanly (the
        // body-less path once overflowed the tape compile's stack).
        let (_d, mut s) = crate::testing::fresh();
        call(&mut s, "part.create", json!({"part": "p"})).unwrap();
        let tower = |inner: Value| (0..60).fold(inner, |n, _| json!({"node": "solid", "of": n}));
        let ball = json!({"node": "ball", "radius": "1 mm"});
        call(
            &mut s,
            "feature.add",
            json!({"part": "p", "type": "field", "id": "f0", "node": tower(ball)}),
        )
        .unwrap();
        let e = call(
            &mut s,
            "feature.add",
            json!({"part": "p", "type": "field", "id": "f1",
                   "node": tower(json!({"node": "field", "id": "f0"}))}),
        )
        .unwrap_err();
        assert_eq!(e.code, Code::FieldTooLarge, "{e}");
        assert_eq!(
            e.details["pointer"],
            json!(format!("/node{}", "/of".repeat(60)))
        );
        assert_eq!(
            e.details["max_depth"],
            json!(ryufield::node::MAX_NODE_DEPTH)
        );
    }

    #[test]
    fn reuse_that_doubles_is_refused_past_the_node_cap_before_it_is_copied() {
        // union [prev, prev] doubles the expanded tree each step: refused
        // once past MAX_NODES, before it is copied.
        let (_d, mut s) = crate::testing::fresh();
        call(&mut s, "part.create", json!({"part": "p"})).unwrap();
        call(
            &mut s,
            "feature.add",
            json!({"part": "p", "type": "field", "id": "f0",
                   "node": {"node": "ball", "radius": "1 mm"}}),
        )
        .unwrap();
        let mut refused = None;
        for i in 1..40 {
            let prev = json!({"node": "field", "id": format!("f{}", i - 1)});
            let r = call(
                &mut s,
                "feature.add",
                json!({"part": "p", "type": "field", "id": format!("f{i}"),
                       "node": {"node": "union", "of": [prev, prev]}}),
            );
            if let Err(e) = r {
                refused = Some((i, e));
                break;
            }
        }
        let (i, e) = refused.expect("refused before 40 doublings");
        assert_eq!(e.code, Code::FieldTooLarge, "{e}");
        assert_eq!(e.details["max_nodes"], json!(MAX_NODES), "{e}");
        assert_eq!(e.details["pointer"], json!("/node/of/1"), "{e}");
        // Field i is 2^(i+1) - 1 nodes once expanded: refused at the first
        // past the cap, its first reuse still fitting.
        assert!(
            (1u64 << (i + 1)) - 1 > MAX_NODES && (1u64 << i) <= MAX_NODES,
            "{i}"
        );
        // Refused from the counts, naming the reuse, before its tree is
        // copied: so no more than the cap is ever built, whatever the
        // machine's speed (#2495).
        assert_eq!(e.details["names"], json!(format!("f{}", i - 1)), "{e}");
        assert_eq!(e.details["nodes"], json!((1u64 << (i + 1)) - 1), "{e}");
    }

    #[test]
    fn a_body_is_sampled_once_and_a_cancel_is_not_kept() {
        let p = crate::solid::tests::part(vec![]);
        let before: BTreeMap<Id, Result<Output>> = BTreeMap::new();
        let f = doc(json!({"node": block(), "body": {"resolution": "0.5 mm"}}));
        let b = build(
            &p,
            &crate::solid::Solids::of(&p),
            &fid("infill"),
            &f,
            &before,
        )
        .unwrap();
        let body = b.body.as_ref().unwrap();
        // A cancelled job samples nothing and keeps nothing.
        let flag = Arc::new(std::sync::atomic::AtomicBool::new(true));
        let cancelled = ryu_session::job::Job::new("t", "p", "mesh", flag);
        let e = body.sampled(&fid("infill"), &cancelled).unwrap_err();
        assert_eq!(e.code, Code::Cancelled);
        let job = ryu_session::job::Job::default();
        let a = body.sampled(&fid("infill"), &job).unwrap();
        let again = body.sampled(&fid("infill"), &job).unwrap();
        assert!(Arc::ptr_eq(&a, &again));
        assert!(a.volume.value > 0.0 && a.spent > 0 && !a.raw.triangles.is_empty());
    }

    #[test]
    fn a_tree_compiles_over_its_box_at_its_resolution() {
        let p = crate::solid::tests::part(vec![]);
        let before: BTreeMap<Id, Result<Output>> = BTreeMap::new();
        let f = doc(json!({"node": block(), "body": {"resolution": "0.5 mm"}}));
        let b = build(
            &p,
            &crate::solid::Solids::of(&p),
            &fid("infill"),
            &f,
            &before,
        )
        .unwrap();
        let body = b.body.as_ref().unwrap();
        assert_eq!(body.resolution, 5e-4);
        // The box's half sizes, the sheet clipped to it.
        assert!(
            (body.bounds.max[0] - 8e-3).abs() < 1e-9,
            "{:?}",
            body.bounds
        );
        assert!(
            (body.bounds.max[2] - 4e-3).abs() < 1e-9,
            "{:?}",
            body.bounds
        );
        assert_eq!(b.hash.len(), 32);
        // The same tree, the same hash; another resolution, another.
        let again = build(
            &p,
            &crate::solid::Solids::of(&p),
            &fid("infill"),
            &f,
            &before,
        )
        .unwrap();
        assert_eq!(again.hash, b.hash);
        let finer = doc(json!({"node": block(), "body": {"resolution": "0.25 mm"}}));
        assert_ne!(
            build(
                &p,
                &crate::solid::Solids::of(&p),
                &fid("infill"),
                &finer,
                &before
            )
            .unwrap()
            .hash,
            b.hash
        );
    }

    #[test]
    fn a_founding_tree_with_no_bound_is_field_unbounded() {
        let p = crate::solid::tests::part(vec![]);
        let before: BTreeMap<Id, Result<Output>> = BTreeMap::new();
        let bare = json!({"node": "tpms", "kind": "gyroid", "cell": "8 mm"});
        let e = build(
            &p,
            &crate::solid::Solids::of(&p),
            &fid("g"),
            &doc(json!({"node": bare, "body": {"resolution": "1 mm"}})),
            &before,
        )
        .unwrap_err();
        assert_eq!(e.code, Code::FieldUnbounded);
        assert_eq!(e.details["pointer"], json!("/node"));
        // As a field to reuse, it founds nothing and builds.
        let b = build(
            &p,
            &crate::solid::Solids::of(&p),
            &fid("g"),
            &doc(json!({"node": bare})),
            &before,
        )
        .unwrap();
        assert!(b.body.is_none());
    }

    #[test]
    fn an_offset_of_a_boolean_warns_and_an_outside_shell_grows() {
        let p = crate::solid::tests::part(vec![]);
        let before: BTreeMap<Id, Result<Output>> = BTreeMap::new();
        let ball = json!({"node": "ball", "radius": "5 mm"});
        let f = doc(json!({"node": {"node": "offset", "by": "1 mm",
                                    "of": {"node": "union", "of": [ball, ball]}}}));
        let b = build(&p, &crate::solid::Solids::of(&p), &fid("o"), &f, &before).unwrap();
        assert_eq!(b.warnings[0]["code"], json!("field_offset_of_boolean"));
        assert_eq!(b.warnings[0]["pointer"], json!("/node"));
        let f = doc(
            json!({"node": {"node": "shell", "thickness": "1 mm", "side": "outside", "of": ball},
                           "body": {"resolution": "0.5 mm"}}),
        );
        let b = build(&p, &crate::solid::Solids::of(&p), &fid("s"), &f, &before).unwrap();
        // The wall is outside the ball: its box reaches 6 mm.
        assert!((b.body.unwrap().bounds.max[0] - 6e-3).abs() < 1e-9);
    }

    #[test]
    fn the_constants_agree_with_the_kernel() {
        assert_eq!(
            crate::doc::field::MIN_RESOLUTION,
            ryufield::octree::MIN_RESOLUTION
        );
        assert_eq!(crate::doc::field::MAX_DEPTH, ryufield::node::MAX_NODE_DEPTH);
    }

    #[test]
    fn a_field_output_yields_no_solid() {
        // No B-rep caller can see a field body: `solids()`, `body()` and
        // `solid()` answer nothing for one (ryufield 1.B).
        let p = crate::solid::tests::part(vec![]);
        let before: BTreeMap<Id, Result<Output>> = BTreeMap::new();
        let f = doc(json!({"node": block(), "body": {"resolution": "0.5 mm"}}));
        let o = Output::Field(Arc::new(
            build(
                &p,
                &crate::solid::Solids::of(&p),
                &fid("infill"),
                &f,
                &before,
            )
            .unwrap(),
        ));
        assert!(o.solids().is_empty());
        assert!(o.body().is_none());
        assert!(o.solid(&fid("infill")).is_none());
        assert_eq!(o.hash().len(), 32);
    }

    #[test]
    fn a_bare_tpms_with_a_body_is_unbounded() {
        let (_d, mut s) = fresh();
        call(&mut s, "part.create", json!({"part": "p"})).unwrap();
        let e = call(
            &mut s,
            "feature.add",
            json!({"part": "p", "type": "field", "id": "g",
                   "node": {"node": "tpms", "kind": "gyroid", "cell": "8 mm"},
                   "resolution": "0.5 mm"}),
        )
        .unwrap_err();
        assert_eq!(e.code, Code::FieldUnbounded, "{e}");
        // With no body it is a field to reuse.
        call(
            &mut s,
            "feature.add",
            json!({"part": "p", "type": "field", "id": "g",
                   "node": {"node": "tpms", "kind": "gyroid", "cell": "8 mm"}}),
        )
        .unwrap();
        call(
            &mut s,
            "feature.add",
            json!({"part": "p", "type": "field", "id": "block",
                   "node": {"node": "intersect", "of": [
                       {"node": "sheet", "thickness": "1 mm", "of": {"node": "field", "id": "g"}},
                       {"node": "ball", "radius": "6 mm"}]},
                   "resolution": "0.5 mm"}),
        )
        .unwrap();
    }

    #[test]
    fn a_gyroid_block_rebuilds_as_a_field_body() {
        let (_d, mut s) = gyroid_part();
        let r = call(&mut s, "rebuild", json!({"part": "p"})).unwrap();
        let text = r.to_string();
        assert!(text.contains("\"kind\":\"field\""), "{text}");
    }

    #[test]
    fn the_report_lists_a_field_body_after_the_solids() {
        let (_d, mut s) = gyroid_part();
        call(
            &mut s,
            "feature.add",
            json!({"part": "p", "type": "box", "id": "b",
                                            "params": {"x": 1, "y": 1, "z": 1}}),
        )
        .unwrap();
        let r = call(&mut s, "rebuild", json!({"part": "p"})).unwrap();
        let solids = r["parts"][0]["solids"]
            .as_array()
            .cloned()
            .or_else(|| r["solids"].as_array().cloned())
            .unwrap();
        assert_eq!(solids.len(), 2, "{r}");
        assert_eq!(solids[0]["solid"], json!("b"));
        assert_eq!(solids[1]["solid"], json!("infill"));
        assert_eq!(solids[1]["kind"], json!("field"));
        assert_eq!(solids[1]["field"]["resolution"], json!(5e-4));
    }

    #[test]
    fn a_brep_feature_naming_a_field_body_is_the_wrong_kind() {
        let (_d, mut s) = gyroid_part();
        let e = call(
            &mut s,
            "feature.add",
            json!({"part": "p", "type": "box", "id": "b", "params": {"x": 1, "y": 1, "z": 1},
                   "operation": "cut", "targets": ["infill"]}),
        )
        .unwrap_err();
        assert_eq!(e.code, Code::WrongBodyKind, "{e}");
        assert_eq!(e.details["got"], json!("field"));
    }

    #[test]
    fn every_brep_feature_naming_a_field_body_is_the_wrong_kind() {
        let (_d, mut s) = gyroid_part();
        call(
            &mut s,
            "feature.add",
            json!({"part": "p", "type": "box", "id": "b",
                                            "params": {"x": 1, "y": 1, "z": 1}}),
        )
        .unwrap();
        for req in [
            json!({"type": "boolean", "id": "u", "op": "subtract", "target": "infill", "tools": ["b"]}),
            json!({"type": "boolean", "id": "u", "op": "subtract", "target": "b", "tools": ["infill"]}),
            json!({"type": "shell", "id": "u", "target": "infill", "thickness": "1 mm"}),
            json!({"type": "mirror", "id": "u", "solid": "infill", "plane": "xy"}),
            json!({"type": "sphere", "id": "u", "params": {"radius": 1}, "operation": "join",
                   "targets": ["infill"]}),
        ] {
            let mut r = req.clone();
            r["part"] = json!("p");
            let e = call(&mut s, "feature.add", r).unwrap_err();
            assert_eq!(e.code, Code::WrongBodyKind, "{req}: {e}");
            assert_eq!(e.details["got"], json!("field"), "{req}");
        }
    }
}
