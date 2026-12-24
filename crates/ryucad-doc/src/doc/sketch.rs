//! Sketch features: points, lines, arcs, circles and texts on a plane, the
//! constraints and dimensions between them, and their solved positions.
//!
//! Entities and constraints are keyed by ID, never held in arrays, so two
//! people's edits to different entities merge line by line. Positions are
//! solver state, plain f64 meters written in shortest round-trip form;
//! dimensions are where intent lives, as expressions.

use super::files::{Obj, Placement, invalid, number};
use super::geometry::GeomRef;
use super::id::Id;
use super::reference::Reference;
use crate::error::{Code, Error, Result};
use crate::expr::Env;
use crate::units::{Field, Quantity, Unit};
use ryu_math::tol::SIZE_BOX_HALF;
use serde_json::{Map, Value, json};
use std::collections::BTreeMap;

/// One of the part's origin planes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum OriginPlane {
    Xy,
    Yz,
    Zx,
}

impl OriginPlane {
    pub const ALL: [OriginPlane; 3] = [OriginPlane::Xy, OriginPlane::Yz, OriginPlane::Zx];

    pub fn as_str(self) -> &'static str {
        match self {
            OriginPlane::Xy => "xy",
            OriginPlane::Yz => "yz",
            OriginPlane::Zx => "zx",
        }
    }

    pub fn parse(s: &str) -> Result<OriginPlane> {
        OriginPlane::ALL
            .into_iter()
            .find(|p| p.as_str() == s)
            .ok_or_else(|| {
                Error::new(
                    Code::InvalidParam,
                    format!("unknown plane {s:?}; use xy, yz or zx"),
                )
                .with("plane", s)
            })
    }

    /// The plane's normal and its `x` direction (along its first axis).
    pub fn axes(self) -> ([f64; 3], [f64; 3]) {
        match self {
            OriginPlane::Xy => ([0.0, 0.0, 1.0], [1.0, 0.0, 0.0]),
            OriginPlane::Yz => ([1.0, 0.0, 0.0], [0.0, 1.0, 0.0]),
            OriginPlane::Zx => ([0.0, 1.0, 0.0], [0.0, 0.0, 1.0]),
        }
    }
}

/// Where a sketch lies: an origin plane, an explicit frame whose `xy`
/// plane it is, a planar face of an earlier feature, or an earlier datum
/// plane or sketch (`{"feature"}`, its frame as it has it).
#[derive(Clone, Debug, PartialEq)]
pub enum Plane {
    Origin(OriginPlane),
    Placement(Placement),
    Face(OnFace),
    Datum(GeomRef),
}

/// A sketch on a planar face: its normal is the face's outward normal, its
/// origin the part origin projected onto the face's plane, a vertex, or the
/// centre of the face's box (`"origin": "centre"`, ryucad 54.B), its
/// `x` the part's `x` projected (the part's `y` when `x` is along the
/// normal) or a straight edge, from its start.
#[derive(Clone, Debug, PartialEq)]
pub struct OnFace {
    pub face: Reference,
    /// Any point (a vertex, a datum point), projected onto the face.
    pub origin: Option<GeomRef>,
    /// The origin at the centre of the face's tight box, projected onto
    /// its plane: the centre query terms read. Never with `origin`.
    pub centre: bool,
    /// Any axis (a straight edge, a datum axis), projected onto the face.
    pub x: Option<GeomRef>,
}

/// How a file and a request name a face's centre as a sketch's origin.
pub const CENTRE: &str = "centre";

/// Whether a face origin names the face's centre: `centre`, or `center`.
pub fn is_centre(v: &Value) -> bool {
    matches!(v.as_str(), Some("centre" | "center"))
}

impl Plane {
    /// As a placement: an origin plane's frame sits at the part origin.
    /// `None` on a face, whose frame only rebuild can tell.
    pub fn placement(&self, unit: Unit) -> Option<Placement> {
        match self {
            Plane::Origin(o) => {
                let (z, x) = o.axes();
                let mut p = Placement::identity(unit);
                p.z = z;
                p.x = x;
                Some(p)
            }
            Plane::Placement(p) => Some(p.clone()),
            Plane::Face(_) | Plane::Datum(_) => None,
        }
    }

    /// Its references to faces, edges and vertices, each with its role:
    /// `plane` (the face), `origin` and `x`.
    pub fn references(&self) -> Vec<(String, &Reference)> {
        let Plane::Face(on) = self else {
            return Vec::new();
        };
        let mut out = vec![("plane".to_owned(), &on.face)];
        out.extend(
            on.origin
                .iter()
                .filter_map(|g| Some(("origin".to_owned(), g.reference()?))),
        );
        out.extend(
            on.x.iter()
                .filter_map(|g| Some(("x".to_owned(), g.reference()?))),
        );
        out
    }

    /// The geometric references it reads, each with its role: `plane` (a
    /// datum or sketch), `origin` and `x`. The face is a [`Reference`].
    pub fn geometry(&self) -> Vec<(String, &GeomRef)> {
        match self {
            Plane::Datum(g) => vec![("plane".to_owned(), g)],
            Plane::Face(on) => {
                let mut out = Vec::new();
                out.extend(on.origin.iter().map(|g| ("origin".to_owned(), g)));
                out.extend(on.x.iter().map(|g| ("x".to_owned(), g)));
                out
            }
            Plane::Origin(_) | Plane::Placement(_) => Vec::new(),
        }
    }
}

/// A sketch entity's geometry. Lines, arcs and circles are built on point
/// entities, which constraints may share.
#[derive(Clone, Debug, PartialEq)]
pub enum Geometry {
    /// A point at `m` (meters, in the sketch's frame).
    Point {
        m: [f64; 2],
    },
    Line {
        start: Id,
        end: Id,
    },
    /// Counterclockwise from `start` to `end` about `center`.
    Arc {
        center: Id,
        start: Id,
        end: Id,
    },
    /// A full circle of radius `r_m` meters about `center`.
    Circle {
        center: Id,
        r_m: f64,
    },
    /// Lettering anchored at a point (ryucad 55.B). Boxed: it is far
    /// larger than the curves.
    Text(Box<Text>),
}

impl Geometry {
    pub fn type_name(&self) -> &'static str {
        match self {
            Geometry::Point { .. } => "point",
            Geometry::Line { .. } => "line",
            Geometry::Arc { .. } => "arc",
            Geometry::Circle { .. } => "circle",
            Geometry::Text(_) => "text",
        }
    }

    /// The points it is built on, by field name.
    pub fn points(&self) -> Vec<(&'static str, &Id)> {
        match self {
            Geometry::Point { .. } => vec![],
            Geometry::Line { start, end } => vec![("start", start), ("end", end)],
            Geometry::Arc { center, start, end } => {
                vec![("center", center), ("start", start), ("end", end)]
            }
            Geometry::Circle { center, .. } => vec![("center", center)],
            Geometry::Text(t) => vec![("at", &t.at)],
        }
    }
}

/// An entity: its geometry, whether it is construction geometry, which
/// profiles leave out, and whether it is projected from an earlier
/// feature's vertex or edge. A projected point, and the points a projected
/// curve is built on, are fixed where the projection puts them, as is a
/// projected circle's radius.
#[derive(Clone, Debug, PartialEq)]
pub struct Entity {
    pub geometry: Geometry,
    pub construction: bool,
    /// What it is projected from: a vertex or an edge, or for a point any
    /// point the model gives (a datum point).
    pub projected: Option<GeomRef>,
}

/// What a constraint requires.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConstraintType {
    Coincident,
    Horizontal,
    Vertical,
    Parallel,
    Perpendicular,
    Tangent,
    Equal,
    Symmetric,
    Midpoint,
    On,
    Concentric,
    Fix,
    Distance,
    DistanceX,
    DistanceY,
    Length,
    Angle,
    Radius,
    Diameter,
}

/// The fields that name a constraint's entities, in order.
pub const ENTITY_FIELDS: [&str; 3] = ["a", "b", "about"];

/// The longest dimension a sketch may hold (metres): the width of the size
/// box, as the solver takes it (`ryusketch::MAX_LENGTH`).
const MAX_LENGTH: f64 = 2.0 * SIZE_BOX_HALF;

/// The font a text uses when it names none: Inter 4.1 Regular, the
/// drawings' face (design 1529).
pub const DEFAULT_FONT: &str = "inter-4.1-regular";

/// The feature format that holds a sketch's text (ryucad 55.B). Every
/// sketch without one stays at 2. Taken in the order stages merge: if
/// another stage holds a number when this merges, move this to the next free
/// number; nothing else names it.
pub const TEXT_FORMAT: u64 = 39;

/// A text's font: a bundled face by its versioned ID, or a font file in
/// the project's `fonts/` folder with the BLAKE3 recorded when it was
/// named (ryucad 55.B). Whether the ID is known, and whether the file is
/// there with that hash, is ryucad's to check, since it holds the faces.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FontRef {
    Bundled(String),
    File { path: String, blake3: String },
}

impl FontRef {
    /// Its JSON: `{"bundled": id}` or `{"file": path, "blake3": hex}`.
    pub fn to_json(&self) -> Value {
        match self {
            FontRef::Bundled(id) => json!({"bundled": id}),
            FontRef::File { path, blake3 } => json!({"file": path, "blake3": blake3}),
        }
    }

    /// Reads one, at `at`. A file is `fonts/<name>.ttf` or `.otf`, directly
    /// in `fonts/` ([`super::project::is_font_path`]), and its hash is 64
    /// lowercase hex digits.
    pub fn from_json(v: &Value, at: &str) -> Result<FontRef> {
        let bad =
            |why: &str| Error::new(Code::InvalidParam, format!("{at}: {why}")).with("pointer", at);
        let Some(o) = v.as_object() else {
            return Err(bad(
                "font is {\"bundled\": id} or {\"file\": \"fonts/<name>.ttf\", \"blake3\": hex}",
            ));
        };
        match (o.get("bundled"), o.get("file"), o.get("blake3"), o.len()) {
            (Some(Value::String(id)), None, None, 1) if !id.is_empty() => {
                Ok(FontRef::Bundled(id.clone()))
            }
            (None, Some(Value::String(path)), Some(Value::String(hash)), 2) => {
                // The one rule for a project font's path, as the project
                // loads fonts (#1972's review).
                if !super::project::is_font_path(path) {
                    return Err(bad(
                        "a project font is fonts/<name>.ttf or fonts/<name>.otf, directly in fonts/",
                    ));
                }
                if hash.len() != 64
                    || !hash
                        .bytes()
                        .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
                {
                    return Err(bad("blake3 is 64 lowercase hex digits"));
                }
                Ok(FontRef::File {
                    path: path.clone(),
                    blake3: hash.clone(),
                })
            }
            _ => Err(bad(
                "font is {\"bundled\": id} or {\"file\": \"fonts/<name>.ttf\", \"blake3\": hex}",
            )),
        }
    }
}

/// Where each line's advance box sits along its baseline, about the
/// anchor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextAlign {
    Start,
    Center,
    End,
}

/// Which line height the anchor is at: the first line's baseline, halfway
/// between the first line's cap top and the last line's baseline, the
/// first line's cap top, or the last line's baseline.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextVAlign {
    Baseline,
    Middle,
    Top,
    Bottom,
}

impl TextAlign {
    pub const ALL: [TextAlign; 3] = [TextAlign::Start, TextAlign::Center, TextAlign::End];
    pub fn as_str(self) -> &'static str {
        match self {
            TextAlign::Start => "start",
            TextAlign::Center => "center",
            TextAlign::End => "end",
        }
    }
}

impl TextVAlign {
    pub const ALL: [TextVAlign; 4] = [
        TextVAlign::Baseline,
        TextVAlign::Middle,
        TextVAlign::Top,
        TextVAlign::Bottom,
    ];
    pub fn as_str(self) -> &'static str {
        match self {
            TextVAlign::Baseline => "baseline",
            TextVAlign::Middle => "middle",
            TextVAlign::Top => "top",
            TextVAlign::Bottom => "bottom",
        }
    }
}

/// A text entity (design 1529): lettering hung rigidly on the point `at`,
/// its glyphs closed loops a profile takes. Not solver geometry: only its
/// anchor is.
#[derive(Clone, Debug, PartialEq)]
pub struct Text {
    /// One or more characters; `\n` separates lines.
    pub text: String,
    pub font: FontRef,
    /// The cap height, a length. A text has this, `width`, or both.
    pub height: Option<Quantity>,
    /// The anchor: a point of this sketch.
    pub at: Id,
    pub align: TextAlign,
    pub valign: TextVAlign,
    /// Counterclockwise from the sketch's x axis; none is 0.
    pub angle: Option<Quantity>,
    /// Extra tracking after every glyph but a line's last; none is 0.
    pub spacing: Option<Quantity>,
    /// Baseline to baseline; none is the font's line height, scaled.
    pub line_spacing: Option<Quantity>,
    /// The widest line's advance: the text scales to it, or, with a
    /// height too, shrinks until it fits.
    pub width: Option<Quantity>,
}

/// A text's quantity fields, in the order they're read and written, and
/// whether each is a length (else an angle).
pub const TEXT_QUANTITIES: [(&str, bool); 5] = [
    ("height", true),
    ("angle", false),
    ("spacing", true),
    ("line_spacing", true),
    ("width", true),
];

impl Text {
    /// Its quantity fields by name, as [`TEXT_QUANTITIES`] orders them.
    pub fn quantities(&self) -> [(&'static str, Option<&Quantity>); 5] {
        [
            ("height", self.height.as_ref()),
            ("angle", self.angle.as_ref()),
            ("spacing", self.spacing.as_ref()),
            ("line_spacing", self.line_spacing.as_ref()),
            ("width", self.width.as_ref()),
        ]
    }
}

impl ConstraintType {
    pub const ALL: [ConstraintType; 19] = [
        ConstraintType::Coincident,
        ConstraintType::Horizontal,
        ConstraintType::Vertical,
        ConstraintType::Parallel,
        ConstraintType::Perpendicular,
        ConstraintType::Tangent,
        ConstraintType::Equal,
        ConstraintType::Symmetric,
        ConstraintType::Midpoint,
        ConstraintType::On,
        ConstraintType::Concentric,
        ConstraintType::Fix,
        ConstraintType::Distance,
        ConstraintType::DistanceX,
        ConstraintType::DistanceY,
        ConstraintType::Length,
        ConstraintType::Angle,
        ConstraintType::Radius,
        ConstraintType::Diameter,
    ];

    pub fn as_str(self) -> &'static str {
        use ConstraintType as C;
        match self {
            C::Coincident => "coincident",
            C::Horizontal => "horizontal",
            C::Vertical => "vertical",
            C::Parallel => "parallel",
            C::Perpendicular => "perpendicular",
            C::Tangent => "tangent",
            C::Equal => "equal",
            C::Symmetric => "symmetric",
            C::Midpoint => "midpoint",
            C::On => "on",
            C::Concentric => "concentric",
            C::Fix => "fix",
            C::Distance => "distance",
            C::DistanceX => "distance_x",
            C::DistanceY => "distance_y",
            C::Length => "length",
            C::Angle => "angle",
            C::Radius => "radius",
            C::Diameter => "diameter",
        }
    }

    pub fn parse(s: &str) -> Result<ConstraintType> {
        ConstraintType::ALL
            .into_iter()
            .find(|t| t.as_str() == s)
            .ok_or_else(|| {
                let known: Vec<&str> = ConstraintType::ALL.iter().map(|t| t.as_str()).collect();
                Error::new(
                    Code::InvalidParam,
                    format!("unknown constraint type {s:?}; known: {}", known.join(", ")),
                )
                .with("type", s)
            })
    }

    /// How many entities it names (`a`, then `b`, then `about`).
    pub fn arity(self) -> usize {
        use ConstraintType as C;
        match self {
            C::Horizontal | C::Vertical | C::Fix | C::Length | C::Radius | C::Diameter => 1,
            C::Symmetric => 3,
            _ => 2,
        }
    }

    /// For a dimension, what its value is: a length or an angle.
    pub fn value(self) -> Option<Field> {
        use ConstraintType as C;
        match self {
            C::Distance | C::DistanceX | C::DistanceY | C::Length | C::Radius | C::Diameter => {
                Some(Field::Length(Unit::M))
            }
            C::Angle => Some(Field::Angle),
            _ => None,
        }
    }
}

/// A constraint or a dimension: the entities it names and, for a
/// dimension, its value.
#[derive(Clone, Debug, PartialEq)]
pub struct Constraint {
    pub ty: ConstraintType,
    pub entities: Vec<Id>,
    pub value: Option<Quantity>,
}

/// A sketch feature.
#[derive(Clone, Debug, PartialEq)]
pub struct Sketch {
    pub plane: Plane,
    pub entities: BTreeMap<Id, Entity>,
    pub constraints: BTreeMap<Id, Constraint>,
}

/// The solver's `u32` IDs for a sketch's entities and constraints: their
/// positions in ID order.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Index {
    pub entities: Vec<Id>,
    pub constraints: Vec<Id>,
}

impl Index {
    pub fn of(s: &Sketch) -> Index {
        Index {
            entities: s.entities.keys().cloned().collect(),
            constraints: s.constraints.keys().cloned().collect(),
        }
    }

    pub fn entity(&self, id: &Id) -> Option<u32> {
        self.entities.binary_search(id).ok().map(|i| i as u32)
    }

    pub fn constraint(&self, id: &Id) -> Option<u32> {
        self.constraints.binary_search(id).ok().map(|i| i as u32)
    }
}

/// The value a position takes in memory and in the file: `-0` is `0`,
/// which is what canonical JSON writes, so a write and a read give the
/// same bits.
pub fn clean(x: f64) -> f64 {
    if x == 0.0 { 0.0 } else { x }
}

/// The fault of an ID a sketch names that isn't one of its entities, at
/// the field `at` that names it.
pub fn no_entity(id: &Id, at: String) -> Error {
    Error::new(
        Code::InvalidDocument,
        format!("no entity {id} in the sketch"),
    )
    .with("entity", id)
    .with("pointer", at)
}

/// The fault of entity `id`, `why` being one of the sketch rules' reasons.
pub fn entity_fault(id: &Id, why: &str) -> Error {
    Error::new(Code::InvalidDocument, format!("entity {id}: {why}"))
        .with("entity", id)
        .with("pointer", format!("/entities/{id}"))
}

/// The fault of text `id`'s `field`, `why` being one of the text rules'
/// reasons: `invalid_param` at the field (ryucad 55.B).
pub fn text_fault(id: &Id, field: &str, why: &str) -> Error {
    Error::new(Code::InvalidParam, format!("entity {id}: {why}"))
        .with("entity", id)
        .with("pointer", format!("/entities/{id}/{field}"))
}

/// The fault of constraint `id`. It is about its value (`invalid_param` at
/// `/value`) when the reason speaks of a value or of a negative number, and
/// about the constraint otherwise.
pub fn constraint_fault(id: &Id, why: &str) -> Error {
    let value = why.contains("value") || why.contains("negative");
    let (code, at) = if value {
        (Code::InvalidParam, format!("/constraints/{id}/value"))
    } else {
        (Code::InvalidDocument, format!("/constraints/{id}"))
    };
    Error::new(code, format!("constraint {id}: {why}"))
        .with("constraint", id)
        .with("pointer", at)
}

impl Sketch {
    /// An empty sketch on `plane`.
    pub fn new(plane: Plane) -> Sketch {
        Sketch {
            plane,
            entities: BTreeMap::new(),
            constraints: BTreeMap::new(),
        }
    }

    /// Sketches are new in feature format 2.
    pub fn format(&self) -> u64 {
        2
    }

    /// Its fields in a feature file, besides the header.
    pub fn fields(&self) -> Value {
        let entities: Map<String, Value> = self
            .entities
            .iter()
            .map(|(id, e)| (id.to_string(), entity_json(e)))
            .collect();
        let constraints: Map<String, Value> = self
            .constraints
            .iter()
            .map(|(id, c)| (id.to_string(), constraint_json(c)))
            .collect();
        let mut v = json!({"constraints": constraints, "entities": entities});
        match &self.plane {
            Plane::Origin(o) => v["plane"] = json!(o.as_str()),
            Plane::Datum(g) => v["plane"] = g.to_json(),
            Plane::Placement(p) => v["placement"] = p.to_json(),
            Plane::Face(on) => {
                v["face"] = on.face.to_json();
                if let Some(r) = &on.origin {
                    v["origin"] = r.to_json();
                }
                if on.centre {
                    v["origin"] = json!(CENTRE);
                }
                if let Some(r) = &on.x {
                    v["x"] = r.to_json();
                }
            }
        }
        v
    }

    /// Reads a sketch's fields, its dimensions' expressions reading `env`.
    /// Bare numbers in lengths take `default`, in angles degrees.
    pub(crate) fn from_fields(o: &mut Obj, default: Unit, env: &Env) -> Result<Sketch> {
        let (origin, x) = (o.take_opt("origin"), o.take_opt("x"));
        let plane = match (
            o.take_opt("plane"),
            o.take_opt("placement"),
            o.take_opt("face"),
        ) {
            (Some(p @ Value::Object(_)), None, None) => match GeomRef::from_json(&p, "/plane")? {
                g @ GeomRef::Feature(_) => Plane::Datum(g),
                _ => {
                    return Err(invalid(
                        "/plane",
                        "plane is xy, yz or zx, or {feature}: a datum plane or a sketch; a face goes in face",
                    ));
                }
            },
            (Some(p), None, None) => {
                let s = p
                    .as_str()
                    .ok_or_else(|| invalid("/plane", "plane must be xy, yz or zx"))?;
                Plane::Origin(OriginPlane::parse(s).map_err(|e| e.with("pointer", "/plane"))?)
            }
            (None, Some(p), None) => {
                Plane::Placement(Placement::from_json(&p, default, "/placement", env)?)
            }
            (None, None, Some(f)) => Plane::Face(OnFace {
                face: Reference::from_json(&f, "/face")?,
                centre: origin.as_ref().is_some_and(is_centre),
                origin: origin
                    .as_ref()
                    .filter(|v| !is_centre(v))
                    .map(|v| GeomRef::from_json(v, "/origin"))
                    .transpose()?,
                x: x.as_ref()
                    .map(|v| GeomRef::from_json(v, "/x"))
                    .transpose()?,
            }),
            _ => {
                return Err(invalid(
                    "/plane",
                    "a sketch has exactly one of plane, placement and face",
                ));
            }
        };
        if !matches!(plane, Plane::Face(_)) {
            for (k, v) in [("origin", &origin), ("x", &x)] {
                if v.is_some() {
                    return Err(invalid(
                        &format!("/{k}"),
                        &format!("{k} goes with face: a vertex or edge of a sketch's face"),
                    ));
                }
            }
        }
        let entities = o.take("entities")?;
        let entities = entities
            .as_object()
            .ok_or_else(|| invalid("/entities", "entities must be an object"))?;
        let constraints = o.take("constraints")?;
        let constraints = constraints
            .as_object()
            .ok_or_else(|| invalid("/constraints", "constraints must be an object"))?;
        let mut s = Sketch::new(plane);
        for (k, v) in entities {
            let at = format!("/entities/{k}");
            let id = Id::parse(k, "entity").map_err(|e| e.with("pointer", &at))?;
            s.entities
                .insert(id, entity_from_json(v, &at, default, env)?);
        }
        for (k, v) in constraints {
            let at = format!("/constraints/{k}");
            let id = Id::parse(k, "constraint").map_err(|e| e.with("pointer", &at))?;
            if s.entities.contains_key(&id) {
                return Err(Error::new(
                    Code::DuplicateId,
                    format!("{id} names both an entity and a constraint"),
                )
                .with("id", &id)
                .with("pointer", &at));
            }
            s.constraints
                .insert(id, constraint_from_json(v, &at, default, env)?);
        }
        s.validate()?;
        Ok(s)
    }

    /// Its references to other features, each with its role: the plane's,
    /// then each projected entity's (`entities.<id>`), in ID order.
    pub fn references(&self) -> Vec<(String, &Reference)> {
        let mut out = self.plane.references();
        for (id, e) in &self.entities {
            if let Some(r) = e.projected.as_ref().and_then(GeomRef::reference) {
                out.push((format!("entities.{id}"), r));
            }
        }
        out
    }

    /// Whether it reads another feature: a face, a datum or a sketch it
    /// lies on, or something it projects.
    pub fn reads_others(&self) -> bool {
        !self.references().is_empty() || !self.geometry().is_empty()
    }

    /// Every geometric reference it reads, with its role: the plane's
    /// (see [`Plane::geometry`]), then each projected entity's
    /// (`entities.<id>`), in ID order. The face it lies on is in
    /// [`Sketch::references`] alone.
    pub fn geometry(&self) -> Vec<(String, &GeomRef)> {
        let mut out = self.plane.geometry();
        for (id, e) in &self.entities {
            if let Some(g) = &e.projected {
                out.push((format!("entities.{id}"), g));
            }
        }
        out
    }

    /// Checks that every ID it names is an entity of the kind its role
    /// takes, and that every number is in range. These are the rules
    /// `ryusketch::Sketch::validate` applies, with the errors ryucad has
    /// always given, in the same order: every ID first (entities, then
    /// constraints), then each entity, then each constraint, then each
    /// text ([`Sketch::check_texts`], which the solver never sees and the
    /// bridge calls after it). They are
    /// checked here on the file's own types, so readers of projects need
    /// no solver (ryucad 48). ryucad's `sketch::Bridge` checks again
    /// through the solver, and a seeded test there holds the two to the
    /// same answers.
    pub fn validate(&self) -> Result<()> {
        for (id, e) in &self.entities {
            for (f, p) in e.geometry.points() {
                if !self.entities.contains_key(p) {
                    return Err(no_entity(p, format!("/entities/{id}/{f}")));
                }
            }
        }
        for (id, c) in &self.constraints {
            for (e, f) in c.entities.iter().zip(ENTITY_FIELDS) {
                if !self.entities.contains_key(e) {
                    return Err(no_entity(e, format!("/constraints/{id}/{f}")));
                }
                self.on_text(id, e, f)?;
            }
        }
        for (id, e) in &self.entities {
            self.check_entity(e).map_err(|why| entity_fault(id, why))?;
        }
        for (id, c) in &self.constraints {
            self.check_constraint(c)
                .map_err(|why| constraint_fault(id, why))?;
        }
        self.check_texts()?;
        Ok(())
    }

    /// Whether `id` is an entity of one of `kinds` (`Geometry::type_name`).
    fn is(&self, id: &Id, kinds: &[&str]) -> bool {
        self.entities
            .get(id)
            .is_some_and(|e| kinds.contains(&e.geometry.type_name()))
    }

    fn check_entity(&self, e: &Entity) -> std::result::Result<(), &'static str> {
        if matches!(e.geometry, Geometry::Text(_)) {
            return Ok(()); // the solver never sees it: see check_texts
        }
        let pts: Vec<&Id> = e.geometry.points().into_iter().map(|(_, p)| p).collect();
        if pts.iter().any(|p| !self.is(p, &["point"])) {
            return Err("refers to an entity that isn't a point");
        }
        for (i, p) in pts.iter().enumerate() {
            if pts[..i].contains(p) {
                return Err("uses one point twice");
            }
        }
        match e.geometry {
            Geometry::Point { m } if !m.iter().all(|x| x.is_finite()) => {
                Err("position is not finite")
            }
            Geometry::Point { m } if m.iter().any(|x| x.abs() > SIZE_BOX_HALF) => {
                Err("position is outside the size box (±500 m)")
            }
            Geometry::Circle { r_m, .. } if !r_m.is_finite() || r_m < 0.0 => {
                Err("radius must be finite and not negative")
            }
            Geometry::Circle { r_m, .. } if r_m > SIZE_BOX_HALF => {
                Err("radius is larger than the size box allows (500 m)")
            }
            _ => Ok(()),
        }
    }

    fn check_constraint(&self, c: &Constraint) -> std::result::Result<(), &'static str> {
        use ConstraintType as T;
        let e = &c.entities;
        let is = |i: usize, kinds: &[&str]| self.is(&e[i], kinds);
        let (point, line) = (&["point"][..], &["line"][..]);
        let round = &["arc", "circle"][..];
        let curve = &["line", "arc", "circle"][..];
        let point_or_line = &["point", "line"][..];
        let ok = match c.ty {
            T::Coincident | T::DistanceX | T::DistanceY => {
                is(0, point) && is(1, point) && e[0] != e[1]
            }
            T::Horizontal | T::Vertical | T::Length => is(0, line),
            T::Parallel | T::Perpendicular | T::Angle => is(0, line) && is(1, line) && e[0] != e[1],
            T::Tangent => {
                e[0] != e[1]
                    && ((is(0, line) && is(1, round))
                        || (is(0, round) && is(1, line))
                        || (is(0, round) && is(1, round)))
            }
            T::Equal => {
                e[0] != e[1] && ((is(0, line) && is(1, line)) || (is(0, round) && is(1, round)))
            }
            T::Symmetric => is(0, point) && is(1, point) && e[0] != e[1] && is(2, line),
            T::Midpoint => is(0, point) && is(1, line),
            T::On => is(0, point) && is(1, curve),
            T::Concentric => e[0] != e[1] && is(0, round) && is(1, round),
            T::Fix => self.entities.contains_key(&e[0]),
            T::Distance => e[0] != e[1] && (is(0, point) || is(0, line)) && is(1, point_or_line),
            T::Radius | T::Diameter => is(0, round),
        };
        if !ok {
            return Err("refers to entities of the wrong kind, or missing ones");
        }
        if c.ty.value().is_none() {
            return Ok(());
        }
        let v = c.value.as_ref().map_or(0.0, si);
        if !v.is_finite() {
            return Err("value is not finite");
        }
        match c.ty {
            T::Distance | T::Length | T::Radius | T::Diameter if v < 0.0 => {
                Err("a distance, length or radius can't be negative")
            }
            T::Angle => Ok(()),
            _ if v.abs() > MAX_LENGTH => Err("value is longer than the size box allows (1000 m)"),
            _ => Ok(()),
        }
    }

    /// Refuses constraint `cid`'s field `f` naming `e` when `e` is a text:
    /// only its anchor is solver geometry. Checked where an ID is, by the
    /// file and the solver bridge alike.
    pub fn on_text(&self, cid: &Id, e: &Id, f: &str) -> Result<()> {
        let Some(Entity {
            geometry: Geometry::Text(t),
            ..
        }) = self.entities.get(e)
        else {
            return Ok(());
        };
        Err(Error::new(
            Code::InvalidParam,
            format!("constraint {cid}: names a text; constrain its anchor point instead"),
        )
        .with("constraint", cid)
        .with("entity", e)
        .with("pointer", format!("/constraints/{cid}/{f}"))
        .with("hint", format!("constrain {e}'s anchor point {}", t.at)))
    }

    /// Each text's rules, in ID order: its anchor a point, not projected,
    /// characters and no control character but `\n`, a height or a width,
    /// and its lengths in range. Last of the file's checks, and the
    /// bridge's after the solver's own (ryucad 55.B).
    pub fn check_texts(&self) -> Result<()> {
        for (id, e) in &self.entities {
            let Geometry::Text(t) = &e.geometry else {
                continue;
            };
            let fault = |f: &str, why: &str| Err(text_fault(id, f, why));
            if !self.is(&t.at, &["point"]) {
                return fault("at", "refers to an entity that isn't a point");
            }
            if e.projected.is_some() {
                return fault("projected", "text can't be projected");
            }
            if t.text.trim().is_empty() {
                return fault("text", "text is empty or only spaces");
            }
            if t.text.chars().any(|c| c.is_control() && c != '\n') {
                return fault(
                    "text",
                    "text holds a control character other than a line break",
                );
            }
            if t.height.is_none() && t.width.is_none() {
                return fault("height", "text needs a height or a width");
            }
            let positive = |q: &Option<Quantity>| {
                q.as_ref().is_none_or(|q| {
                    let v = si(q);
                    v.is_finite() && v > 0.0 && v <= MAX_LENGTH
                })
            };
            for (f, name, q) in [
                ("height", "height", &t.height),
                ("width", "width", &t.width),
                ("line_spacing", "line spacing", &t.line_spacing),
            ] {
                if !positive(q) {
                    return Err(text_fault(
                        id,
                        f,
                        &format!("{name} must be positive and within the size box (1000 m)"),
                    ));
                }
            }
            if t.spacing
                .as_ref()
                .is_some_and(|q| !si(q).is_finite() || si(q).abs() > MAX_LENGTH)
            {
                return fault(
                    "spacing",
                    "spacing is longer than the size box allows (1000 m)",
                );
            }
            if t.angle.as_ref().is_some_and(|q| !si(q).is_finite()) {
                return fault("angle", "angle is not finite");
            }
        }
        Ok(())
    }

    /// The expression strings of its dimensions, from a feature file's
    /// `constraints` object.
    pub(crate) fn expression_strings(constraints: &mut Value) -> Vec<&mut String> {
        let Value::Object(cs) = constraints else {
            return Vec::new();
        };
        cs.values_mut()
            .filter_map(|c| match c.get_mut("value") {
                Some(Value::String(s)) => Some(s),
                _ => None,
            })
            .collect()
    }
}

/// A dimension's SI value.
pub fn si(q: &Quantity) -> f64 {
    match q.dim() {
        d if d == crate::units::Dim::ANGLE => q.radians(),
        _ => q.meters(),
    }
}

fn entity_json(e: &Entity) -> Value {
    let mut v = match &e.geometry {
        Geometry::Point { m } => json!({"m": m.map(number)}),
        Geometry::Line { start, end } => json!({"start": start, "end": end}),
        Geometry::Arc { center, start, end } => {
            json!({"center": center, "start": start, "end": end})
        }
        Geometry::Circle { center, r_m } => json!({"center": center, "r_m": number(*r_m)}),
        Geometry::Text(t) => {
            let mut v = json!({"text": t.text, "at": t.at});
            if t.font != FontRef::Bundled(DEFAULT_FONT.to_owned()) {
                v["font"] = t.font.to_json();
            }
            if t.align != TextAlign::Start {
                v["align"] = json!(t.align.as_str());
            }
            if t.valign != TextVAlign::Baseline {
                v["valign"] = json!(t.valign.as_str());
            }
            for (k, q) in t.quantities() {
                if let Some(q) = q {
                    v[k] = json!(q.text());
                }
            }
            v
        }
    };
    v["type"] = json!(e.geometry.type_name());
    if e.construction {
        v["construction"] = json!(true);
    }
    if let Some(r) = &e.projected {
        v["projected"] = r.to_json();
    }
    v
}

fn constraint_json(c: &Constraint) -> Value {
    let mut v = json!({"type": c.ty.as_str()});
    for (id, f) in c.entities.iter().zip(ENTITY_FIELDS) {
        v[f] = json!(id);
    }
    if let Some(q) = &c.value {
        v["value"] = json!(q.text());
    }
    v
}

fn entity_from_json(v: &Value, at: &str, default: Unit, env: &Env) -> Result<Entity> {
    let mut o = Obj::new(v, at)?;
    let ty = o.take("type")?;
    let point = |o: &mut Obj, f: &str| -> Result<Id> {
        let v = o.take(f)?;
        let s = v
            .as_str()
            .ok_or_else(|| invalid(&format!("{at}/{f}"), "expected a point's ID"))?;
        Id::parse(s, "entity").map_err(|e| e.with("pointer", format!("{at}/{f}")))
    };
    let number_at = |v: &Value, f: &str| -> Result<f64> {
        v.as_f64()
            .ok_or_else(|| invalid(&format!("{at}/{f}"), "expected a number"))
    };
    let geometry = match ty.as_str() {
        Some("point") => {
            let m = o.take("m")?;
            let a = m
                .as_array()
                .filter(|a| a.len() == 2)
                .ok_or_else(|| invalid(&format!("{at}/m"), "expected two numbers"))?;
            Geometry::Point {
                m: [
                    clean(number_at(&a[0], "m/0")?),
                    clean(number_at(&a[1], "m/1")?),
                ],
            }
        }
        Some("line") => Geometry::Line {
            start: point(&mut o, "start")?,
            end: point(&mut o, "end")?,
        },
        Some("arc") => Geometry::Arc {
            center: point(&mut o, "center")?,
            start: point(&mut o, "start")?,
            end: point(&mut o, "end")?,
        },
        Some("circle") => Geometry::Circle {
            center: point(&mut o, "center")?,
            r_m: clean(number_at(&o.take("r_m")?, "r_m")?),
        },
        Some("text") => {
            let text = o.take("text")?;
            let text = text
                .as_str()
                .ok_or_else(|| {
                    Error::new(Code::InvalidParam, format!("{at}/text: text is a string"))
                        .with("pointer", format!("{at}/text"))
                })?
                .to_owned();
            let font = match o.take_opt("font") {
                Some(f) => FontRef::from_json(&f, &format!("{at}/font"))?,
                None => FontRef::Bundled(DEFAULT_FONT.to_owned()),
            };
            let anchor = point(&mut o, "at")?;
            let word =
                |o: &mut Obj, f: &str, known: &[&'static str]| -> Result<Option<&'static str>> {
                    let Some(v) = o.take_opt(f) else {
                        return Ok(None);
                    };
                    v.as_str()
                        .and_then(|s| known.iter().find(|k| **k == s).copied())
                        .map(Some)
                        .ok_or_else(|| {
                            Error::new(
                                Code::InvalidParam,
                                format!("{at}/{f}: {f} is one of {}", known.join(", ")),
                            )
                            .with("pointer", format!("{at}/{f}"))
                            .with("known", known)
                        })
                };
            let aligns = TextAlign::ALL.map(TextAlign::as_str);
            let align = match word(&mut o, "align", &aligns)? {
                Some(w) => TextAlign::ALL[aligns.iter().position(|a| *a == w).expect("listed")],
                None => TextAlign::Start,
            };
            let valigns = TextVAlign::ALL.map(TextVAlign::as_str);
            let valign = match word(&mut o, "valign", &valigns)? {
                Some(w) => TextVAlign::ALL[valigns.iter().position(|a| *a == w).expect("listed")],
                None => TextVAlign::Baseline,
            };
            let q = |o: &mut Obj, f: &str, length: bool| -> Result<Option<Quantity>> {
                let Some(v) = o.take_opt(f) else {
                    return Ok(None);
                };
                let field = if length {
                    Field::Length(default)
                } else {
                    Field::Angle
                };
                Quantity::from_json_as(&v, field, &|n| env.get(n))
                    .map(Some)
                    .map_err(|e| e.with("pointer", format!("{at}/{f}")))
            };
            // A zero angle or spacing written literally is the default.
            let zero = |q: Option<Quantity>| q.filter(|q| !(q.is_literal() && q.si() == 0.0));
            let height = q(&mut o, "height", true)?;
            let angle = zero(q(&mut o, "angle", false)?);
            let spacing = zero(q(&mut o, "spacing", true)?);
            let line_spacing = q(&mut o, "line_spacing", true)?;
            let width = q(&mut o, "width", true)?;
            Geometry::Text(Box::new(Text {
                text,
                font,
                height,
                at: anchor,
                align,
                valign,
                angle,
                spacing,
                line_spacing,
                width,
            }))
        }
        _ => {
            return Err(Error::new(
                Code::InvalidParam,
                format!("unknown entity type {ty}; known: point, line, arc, circle, text"),
            )
            .with("pointer", format!("{at}/type")));
        }
    };
    let construction = match o.take_opt("construction") {
        None => false,
        Some(Value::Bool(b)) if !matches!(geometry, Geometry::Point { .. }) => b,
        Some(_) => {
            return Err(invalid(
                &format!("{at}/construction"),
                "construction is true or false, on a line, arc or circle",
            ));
        }
    };
    let projected = o
        .take_opt("projected")
        .map(|v| GeomRef::from_json(&v, &format!("{at}/projected")))
        .transpose()?;
    o.finish()?;
    Ok(Entity {
        geometry,
        construction,
        projected,
    })
}

/// One constraint from its JSON, for a sketch edit.
#[doc(hidden)]
pub fn constraint_from_json(v: &Value, at: &str, default: Unit, env: &Env) -> Result<Constraint> {
    let mut o = Obj::new(v, at)?;
    let ty = o.take("type")?;
    let ty = ConstraintType::parse(
        ty.as_str()
            .ok_or_else(|| invalid(&format!("{at}/type"), "type must be a string"))?,
    )
    .map_err(|e| e.with("pointer", format!("{at}/type")))?;
    let mut entities = Vec::new();
    for f in &ENTITY_FIELDS[..ty.arity()] {
        let v = o.take(f)?;
        let s = v
            .as_str()
            .ok_or_else(|| invalid(&format!("{at}/{f}"), "expected an entity's ID"))?;
        entities.push(Id::parse(s, "entity").map_err(|e| e.with("pointer", format!("{at}/{f}")))?);
    }
    let value = match ty.value() {
        Some(field) => {
            let field = match field {
                Field::Length(_) => Field::Length(default),
                f => f,
            };
            let v = o.take("value")?;
            Some(
                Quantity::from_json_as(&v, field, &|n| env.get(n))
                    .map_err(|e| e.with("pointer", format!("{at}/value")))?,
            )
        }
        None => None,
    };
    o.finish()?;
    Ok(Constraint {
        ty,
        entities,
        value,
    })
}

/// The order points are taken in: by the text before an ID's trailing
/// digits, then by their number, so `p2` comes before `p10`.
pub fn natural(id: &Id) -> (&str, usize, &str, &str) {
    let s = id.as_str();
    let stem = s.trim_end_matches(|c: char| c.is_ascii_digit());
    let digits = s[stem.len()..].trim_start_matches('0');
    (stem, digits.len(), digits, s)
}

impl Sketch {
    /// Its points no curve uses, in [`natural`] order: where a hole drills
    /// and a points pattern places copies when they list none.
    pub fn free_points(&self) -> Vec<&Id> {
        let used: std::collections::BTreeSet<&Id> = self
            .entities
            .values()
            .flat_map(|e| match &e.geometry {
                Geometry::Point { .. } => Vec::new(),
                Geometry::Line { start, end } => vec![start, end],
                Geometry::Arc { center, start, end } => vec![center, start, end],
                Geometry::Circle { center, .. } => vec![center],
                Geometry::Text(t) => vec![&t.at],
            })
            .collect();
        let mut free: Vec<&Id> = self
            .entities
            .iter()
            .filter(|(p, e)| matches!(e.geometry, Geometry::Point { .. }) && !used.contains(p))
            .map(|(p, _)| p)
            .collect();
        free.sort_by(|a, b| natural(a).cmp(&natural(b)));
        free
    }

    /// Its texts, in ID order.
    pub fn texts(&self) -> impl Iterator<Item = (&Id, &Text)> {
        self.entities
            .iter()
            .filter_map(|(id, e)| match &e.geometry {
                Geometry::Text(t) => Some((id, &**t)),
                _ => None,
            })
    }

    /// Whether it holds a text: what makes it format 39 (`TEXT_FORMAT`).
    pub fn has_text(&self) -> bool {
        self.texts().next().is_some()
    }

    /// The expression strings of its texts' quantities, from a feature
    /// file's `entities` object: what a parameter's rename rewrites.
    pub(crate) fn text_expression_strings(entities: &mut Value) -> Vec<&mut String> {
        let Value::Object(es) = entities else {
            return Vec::new();
        };
        es.values_mut()
            .filter(|e| e.get("type").and_then(Value::as_str) == Some("text"))
            .filter_map(Value::as_object_mut)
            .flat_map(|o| {
                o.iter_mut()
                    .filter(|(k, _)| TEXT_QUANTITIES.iter().any(|(q, _)| q == k))
                    .filter_map(|(_, v)| match v {
                        Value::String(s) => Some(s),
                        _ => None,
                    })
            })
            .collect()
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::doc::canonical;
    use crate::doc::files::Feature;
    use crate::doc::fixtures::rectangle;

    #[test]
    fn free_points_are_those_no_curve_uses_in_natural_order() {
        let mut v = rectangle();
        v["entities"]["p10"] = json!({"m": [0.05, 0], "type": "point"});
        v["entities"]["p9"] = json!({"m": [0.04, 0], "type": "point"});
        v["entities"]["k1"] = json!({"center": "p9", "r_m": 0.001, "type": "circle"});
        v["entities"]["p11"] = json!({"m": [0.06, 0], "type": "point"});
        let s = read(&v).unwrap();
        let free: Vec<&str> = s.free_points().into_iter().map(Id::as_str).collect();
        // p1 to p4 are the rectangle's corners, p9 a circle's centre.
        assert_eq!(free, ["p10", "p11"]);
        let mut ids = [
            Id::parse("p10", "id").unwrap(),
            Id::parse("p2", "id").unwrap(),
        ];
        ids.sort_by(|a, b| natural(a).cmp(&natural(b)));
        assert_eq!(ids[0].as_str(), "p2");
    }

    fn width() -> Env {
        let p = [(
            "width".to_owned(),
            crate::expr::Expr::parse("20 mm").unwrap(),
        )]
        .into();
        Env::new(&p)
    }

    fn read(v: &Value) -> Result<Sketch> {
        match Feature::from_json(v, Unit::Mm, &width())? {
            Feature::Sketch(s) => Ok(s),
            f => panic!("not a sketch: {f:?}"),
        }
    }

    /// The rectangle with a text `t1` anchored at `p1`.
    fn with_text(text: Value) -> Value {
        let mut v = rectangle();
        v["entities"]["t1"] = text;
        v
    }

    #[test]
    fn a_texts_rules_are_checked_at_its_fields() {
        let fault = |t: Value| {
            let e = read(&with_text(t)).unwrap_err();
            (
                e.code,
                e.details["pointer"].as_str().unwrap_or("").to_owned(),
                e.message,
            )
        };
        let ok = json!({"type": "text", "text": "A", "at": "p1", "height": "5 mm"});
        assert!(read(&with_text(ok.clone())).is_ok());
        let with = |k: &str, v: Value| {
            let mut t = ok.clone();
            t[k] = v;
            t
        };
        let cases = [
            (
                with("text", json!("")),
                "/entities/t1/text",
                "text is empty or only spaces",
            ),
            (
                with("text", json!(" \n ")),
                "/entities/t1/text",
                "text is empty or only spaces",
            ),
            (
                with("text", json!("A\tB")),
                "/entities/t1/text",
                "text holds a control character other than a line break",
            ),
            (
                with("at", json!("l1")),
                "/entities/t1/at",
                "refers to an entity that isn't a point",
            ),
            (
                with("height", json!("0 mm")),
                "/entities/t1/height",
                "height must be positive and within the size box (1000 m)",
            ),
            (
                with("height", json!("-2 mm")),
                "/entities/t1/height",
                "height must be positive and within the size box (1000 m)",
            ),
            (
                with("height", json!("2000 m")),
                "/entities/t1/height",
                "height must be positive and within the size box (1000 m)",
            ),
            (
                with("width", json!("0 mm")),
                "/entities/t1/width",
                "width must be positive and within the size box (1000 m)",
            ),
            (
                with("line_spacing", json!("-1 mm")),
                "/entities/t1/line_spacing",
                "line spacing must be positive and within the size box (1000 m)",
            ),
            (
                with("spacing", json!("2000 m")),
                "/entities/t1/spacing",
                "spacing is longer than the size box allows (1000 m)",
            ),
            (
                with(
                    "projected",
                    json!({"feature": "box1", "name": "0123456789abcdef0123456789abcdef"}),
                ),
                "/entities/t1/projected",
                "text can't be projected",
            ),
        ];
        for (t, pointer, why) in cases {
            let (code, at, msg) = fault(t.clone());
            assert_eq!((code, at.as_str()), (Code::InvalidParam, pointer), "{t}");
            assert_eq!(msg, format!("entity t1: {why}"), "{t}");
        }
        // A height or a width: either will do, and one is needed.
        let mut t = ok.clone();
        t.as_object_mut().unwrap().remove("height");
        assert_eq!(
            fault(t.clone()).2,
            "entity t1: text needs a height or a width"
        );
        assert_eq!(fault(t.clone()).1, "/entities/t1/height");
        t["width"] = json!("90 mm");
        assert!(read(&with_text(t)).is_ok());
        // A missing anchor is no_entity, as any missing point is.
        let e = read(&with_text(with("at", json!("p9")))).unwrap_err();
        assert_eq!(
            (e.code, e.details["pointer"].as_str()),
            (Code::InvalidDocument, Some("/entities/t1/at"))
        );
    }

    #[test]
    fn a_constraint_naming_a_text_says_to_constrain_its_anchor() {
        let mut v = with_text(json!({"type": "text", "text": "A", "at": "p4", "height": "5 mm"}));
        for (ty, extra) in [
            ("fix", json!({})),
            ("coincident", json!({"b": "p1"})),
            ("horizontal", json!({})),
        ] {
            let mut c = json!({"type": ty, "a": "t1"});
            for (k, x) in extra.as_object().unwrap() {
                c[k] = x.clone();
            }
            v["constraints"]["c9"] = c;
            let e = read(&v).unwrap_err();
            assert_eq!(e.code, Code::InvalidParam, "{ty}");
            assert_eq!(e.details["pointer"], "/constraints/c9/a", "{ty}");
            assert_eq!(e.details["entity"], "t1");
            assert_eq!(
                e.message,
                "constraint c9: names a text; constrain its anchor point instead"
            );
            assert_eq!(e.details["hint"], "constrain t1's anchor point p4");
        }
    }

    #[test]
    fn a_texts_anchor_isnt_a_free_point() {
        let mut v = with_text(json!({"type": "text", "text": "A", "at": "p9", "height": "5 mm"}));
        v["entities"]["p9"] = json!({"m": [0.04, 0], "type": "point"});
        v["entities"]["p10"] = json!({"m": [0.05, 0], "type": "point"});
        let s = read(&v).unwrap();
        let free: Vec<&str> = s.free_points().into_iter().map(Id::as_str).collect();
        assert_eq!(free, ["p10"]);
    }

    #[test]
    fn a_text_round_trips_with_its_defaults_left_out() {
        let v = with_text(json!({"type": "text", "text": "MERRY\nCHRISTMAS",
                                 "at": "p1", "height": "7 mm"}));
        let s = read(&v).unwrap();
        let t1 = Id::parse("t1", "entity").unwrap();
        let Geometry::Text(t) = &s.entities[&t1].geometry else {
            panic!("not a text: {:?}", s.entities[&t1]);
        };
        assert_eq!(t.text, "MERRY\nCHRISTMAS");
        assert_eq!(t.font, FontRef::Bundled(DEFAULT_FONT.to_owned()));
        assert_eq!(t.at.as_str(), "p1");
        assert_eq!(t.height.as_ref().unwrap().meters(), 0.007);
        assert_eq!(
            (t.align, t.valign),
            (TextAlign::Start, TextVAlign::Baseline)
        );
        assert!(t.angle.is_none() && t.spacing.is_none() && t.width.is_none());
        assert!(s.has_text());
        assert_eq!(
            s.texts().map(|(id, _)| id.as_str()).collect::<Vec<_>>(),
            ["t1"]
        );
        let out = Feature::Sketch(s.clone()).to_json();
        // Defaults aren't written.
        assert_eq!(
            out["entities"]["t1"],
            json!({"type": "text", "text": "MERRY\nCHRISTMAS", "at": "p1", "height": "7 mm"})
        );
        let text = canonical::to_string(&out);
        let back = read(&canonical::parse(&text).unwrap()).unwrap();
        assert_eq!(back, s);
    }

    #[test]
    fn every_text_field_is_read_and_written_as_given() {
        let blake = "ab".repeat(32);
        let v = with_text(json!({"type": "text", "text": "A", "at": "p1",
            "font": {"file": "fonts/Stencil.otf", "blake3": blake},
            "height": "width / 4", "align": "center", "valign": "middle",
            "angle": "30 deg", "spacing": "-0.5 mm", "line_spacing": "10 mm",
            "width": "90 mm", "construction": true}));
        let s = read(&v).unwrap();
        let (_, t) = s.texts().next().unwrap();
        assert_eq!(
            t.font,
            FontRef::File {
                path: "fonts/Stencil.otf".into(),
                blake3: "ab".repeat(32)
            }
        );
        // An expression reads the part's parameters: width is 20 mm.
        assert_eq!(t.height.as_ref().unwrap().meters(), 0.005);
        assert_eq!(t.angle.as_ref().unwrap().text(), "30 deg");
        assert_eq!((t.align, t.valign), (TextAlign::Center, TextVAlign::Middle));
        let out = Feature::Sketch(s).to_json();
        let e = &out["entities"]["t1"];
        assert_eq!(
            e["font"],
            json!({"file": "fonts/Stencil.otf", "blake3": "ab".repeat(32)})
        );
        assert_eq!(e["height"], "width / 4");
        assert_eq!(e["spacing"], "-0.5 mm");
        assert_eq!(e["construction"], true);
        // A bundled font other than the default is written.
        let v = with_text(
            json!({"type": "text", "text": "A", "at": "p1", "height": "5 mm",
                                 "font": {"bundled": "inter-4.1-semibold"}}),
        );
        let out = Feature::Sketch(read(&v).unwrap()).to_json();
        assert_eq!(
            out["entities"]["t1"]["font"],
            json!({"bundled": "inter-4.1-semibold"})
        );
        // A zero angle or spacing is the default, so it isn't written.
        let v = with_text(
            json!({"type": "text", "text": "A", "at": "p1", "height": "5 mm",
                                 "angle": "0 deg", "spacing": "0 mm"}),
        );
        let out = Feature::Sketch(read(&v).unwrap()).to_json();
        assert!(out["entities"]["t1"].get("angle").is_none());
        assert!(out["entities"]["t1"].get("spacing").is_none());
    }

    #[test]
    fn a_texts_fields_are_refused_at_their_pointers() {
        let bad = |extra: Value| {
            let mut t = json!({"type": "text", "text": "A", "at": "p1", "height": "5 mm"});
            for (k, x) in extra.as_object().unwrap() {
                t[k] = x.clone();
            }
            let e = read(&with_text(t)).unwrap_err();
            (
                e.code,
                e.details["pointer"].as_str().unwrap_or("").to_owned(),
            )
        };
        assert_eq!(bad(json!({"align": "left"})).1, "/entities/t1/align");
        assert_eq!(bad(json!({"valign": "up"})).1, "/entities/t1/valign");
        assert_eq!(bad(json!({"height": "5 deg"})).1, "/entities/t1/height");
        assert_eq!(bad(json!({"angle": "5 mm"})).1, "/entities/t1/angle");
        assert_eq!(bad(json!({"text": 5})).1, "/entities/t1/text");
        assert_eq!(bad(json!({"font": "Inter"})).1, "/entities/t1/font");
        assert_eq!(
            bad(json!({"font": {"file": "../x.ttf", "blake3": "ab".repeat(32)}})).1,
            "/entities/t1/font"
        );
        assert_eq!(
            bad(json!({"font": {"file": "fonts/x.woff", "blake3": "ab".repeat(32)}})).1,
            "/entities/t1/font"
        );
        assert_eq!(
            bad(json!({"font": {"file": "fonts/x.ttf", "blake3": "AB"}})).1,
            "/entities/t1/font"
        );
        assert_eq!(bad(json!({"size": "5 mm"})).0, Code::InvalidDocument);
        // An unknown type names text among the kinds.
        let e = read(&with_text(json!({"type": "spline"}))).unwrap_err();
        assert!(
            e.message.contains("point, line, arc, circle, text"),
            "{}",
            e.message
        );
    }

    #[test]
    fn renaming_a_parameter_rewrites_a_texts_quantities() {
        use crate::doc::files::{feature_names, rename_in_feature};
        let mut v = with_text(json!({"type": "text", "text": "A", "at": "p1",
                                     "height": "width / 4", "width": "width"}));
        assert!(feature_names(&v).contains("width"));
        assert!(rename_in_feature(&mut v, "width", "w"));
        assert_eq!(v["entities"]["t1"]["height"], "w / 4");
        assert_eq!(v["entities"]["t1"]["width"], "w");
    }

    #[test]
    fn a_sketch_round_trips() {
        let s = read(&rectangle()).unwrap();
        assert_eq!(s.plane, Plane::Origin(OriginPlane::Xy));
        assert_eq!(s.entities.len(), 9);
        let d1 = &s.constraints[&Id::parse("d1", "constraint").unwrap()];
        assert_eq!(d1.value.as_ref().unwrap().meters(), 0.02);
        let d2 = &s.constraints[&Id::parse("d2", "constraint").unwrap()];
        assert_eq!(d2.value.as_ref().unwrap().text(), "22.360679774997898 mm");
        let f = Feature::Sketch(s.clone());
        let v = f.to_json();
        assert_eq!(v["format"], 2);
        assert_eq!(v["entities"]["l5"]["construction"], true);
        assert!(v["entities"]["l1"].get("construction").is_none());
        let text = canonical::to_string(&v);
        let back = read(&canonical::parse(&text).unwrap()).unwrap();
        assert_eq!(back, s);
        assert_eq!(canonical::to_string(&Feature::Sketch(back).to_json()), text);
    }

    #[test]
    fn placements_and_origin_planes() {
        let mut v = rectangle();
        v["plane"] = json!("zx");
        let s = read(&v).unwrap();
        assert_eq!(s.plane.placement(Unit::Mm).unwrap().z, [0.0, 1.0, 0.0]);
        assert_eq!(s.plane.placement(Unit::Mm).unwrap().x, [0.0, 0.0, 1.0]);
        v.as_object_mut().unwrap().remove("plane");
        v["placement"] = json!({"origin": ["0", "0", "width"], "x": [1, 0, 0], "z": [0, 0, 1]});
        let s = read(&v).unwrap();
        let Plane::Placement(p) = &s.plane else {
            panic!()
        };
        assert_eq!(p.origin[2].meters(), 0.02);
        v["plane"] = json!("xy");
        assert_eq!(read(&v).unwrap_err().details["pointer"], "/plane");
        v.as_object_mut().unwrap().remove("placement");
        v["plane"] = json!("xz");
        let e = read(&v).unwrap_err();
        assert_eq!(
            (e.code, e.details["pointer"].as_str()),
            (Code::InvalidParam, Some("/plane"))
        );
    }

    #[test]
    fn sketches_on_faces() {
        const N: &str = "0123456789abcdef0123456789abcdef";
        let mut v = rectangle();
        v.as_object_mut().unwrap().remove("plane");
        v["face"] = json!({"feature": "b", "name": N});
        v["x"] = json!({"feature": "b", "name": N});
        let s = read(&v).unwrap();
        let Plane::Face(on) = &s.plane else { panic!() };
        assert_eq!((on.face.feature.as_str(), on.origin.is_none()), ("b", true));
        assert_eq!(
            s.plane
                .references()
                .iter()
                .map(|(r, _)| r.as_str())
                .collect::<Vec<_>>(),
            ["plane", "x"]
        );
        let f = Feature::Sketch(s.clone());
        assert_eq!(f.to_json()["x"], v["x"]);
        assert_eq!(read(&f.to_json()).unwrap(), s);
        assert!(s.plane.placement(Unit::Mm).is_none());
        // origin and x go only with a face; a face goes alone.
        let mut w = rectangle();
        w["origin"] = json!({"feature": "b", "name": N});
        assert_eq!(read(&w).unwrap_err().details["pointer"], "/origin");
        v["plane"] = json!("xy");
        assert_eq!(read(&v).unwrap_err().details["pointer"], "/plane");
    }

    #[test]
    fn projected_entities() {
        const N: &str = "0123456789abcdef0123456789abcdef";
        let mut v = rectangle();
        v["entities"]["l1"]["projected"] = json!({"feature": "b", "name": N});
        v["entities"]["p3"]["projected"] = json!({"feature": "b", "name": N});
        let s = read(&v).unwrap();
        assert_eq!(
            s.references()
                .iter()
                .map(|(r, _)| r.as_str())
                .collect::<Vec<_>>(),
            ["entities.l1", "entities.p3"]
        );
        assert_eq!(read(&Feature::Sketch(s.clone()).to_json()).unwrap(), s);
        v["entities"]["l1"]["projected"] = json!("b");
        assert_eq!(
            read(&v).unwrap_err().details["pointer"],
            "/entities/l1/projected"
        );
    }

    /// Every rule a sketch is checked against, by its exact error. The
    /// solver's checks wrote these errors before ryucad 48, and the
    /// file's own checks write them after it.
    #[test]
    fn each_rule_has_its_error() {
        let cases: [(&str, Value, Code, &str, &str); 9] = [
            (
                "/entities/l1/end",
                json!("p1"),
                Code::InvalidDocument,
                "/entities/l1",
                "entity l1: uses one point twice",
            ),
            (
                "/entities/p1/m",
                json!([600, 0]),
                Code::InvalidDocument,
                "/entities/p1",
                "entity p1: position is outside the size box (±500 m)",
            ),
            (
                "/entities/k1",
                json!({"center": "p1", "r_m": 600, "type": "circle"}),
                Code::InvalidDocument,
                "/entities/k1",
                "entity k1: radius is larger than the size box allows (500 m)",
            ),
            (
                "/entities/k1",
                json!({"center": "l1", "r_m": 1, "type": "circle"}),
                Code::InvalidDocument,
                "/entities/k1",
                "entity k1: refers to an entity that isn't a point",
            ),
            (
                "/constraints/c1",
                json!({"a": "p1", "type": "horizontal"}),
                Code::InvalidDocument,
                "/constraints/c1",
                "constraint c1: refers to entities of the wrong kind, or missing ones",
            ),
            (
                "/constraints/c1",
                json!({"a": "p1", "b": "p1", "type": "coincident"}),
                Code::InvalidDocument,
                "/constraints/c1",
                "constraint c1: refers to entities of the wrong kind, or missing ones",
            ),
            (
                "/constraints/d1/value",
                json!("2000 m"),
                Code::InvalidParam,
                "/constraints/d1/value",
                "constraint d1: value is longer than the size box allows (1000 m)",
            ),
            (
                "/constraints/d1/value",
                json!("-1 mm"),
                Code::InvalidParam,
                "/constraints/d1/value",
                "constraint d1: a distance, length or radius can't be negative",
            ),
            (
                "/constraints/c9",
                json!({"a": "p1", "b": "p9", "type": "coincident"}),
                Code::InvalidDocument,
                "/constraints/c9/b",
                "no entity p9 in the sketch",
            ),
        ];
        for (path, value, code, pointer, message) in cases {
            let mut v = rectangle();
            let (parent, key) = path.rsplit_once('/').unwrap();
            v.pointer_mut(parent).unwrap()[key] = value;
            let e = read(&v).unwrap_err();
            assert_eq!(
                (e.code, e.details["pointer"].as_str()),
                (code, Some(pointer)),
                "{path}: {e}"
            );
            assert_eq!(e.message, message, "{path}");
        }
        // An angle of any size is a value the solver takes.
        let mut v = rectangle();
        v["constraints"]["c2"] = json!({"a": "l1", "b": "l2", "type": "angle", "value": "400 deg"});
        assert!(read(&v).is_ok());
    }

    #[test]
    fn faults_point_at_the_field() {
        let cases: [(&str, Value, Code, &str); 11] = [
            (
                "/entities/l1/end",
                json!("p9"),
                Code::InvalidDocument,
                "/entities/l1/end",
            ),
            (
                "/entities/l1/end",
                json!("l2"),
                Code::InvalidDocument,
                "/entities/l1",
            ),
            (
                "/entities/l1/type",
                json!("spline"),
                Code::InvalidParam,
                "/entities/l1/type",
            ),
            (
                "/entities/p1/m",
                json!([0]),
                Code::InvalidDocument,
                "/entities/p1/m",
            ),
            (
                "/entities/p1/construction",
                json!(true),
                Code::InvalidDocument,
                "/entities/p1/construction",
            ),
            (
                "/entities/Bad",
                json!({"m": [0, 0], "type": "point"}),
                Code::InvalidId,
                "/entities/Bad",
            ),
            (
                "/constraints/c1/a",
                json!("p1"),
                Code::InvalidDocument,
                "/constraints/c1",
            ),
            (
                "/constraints/c1/type",
                json!("glue"),
                Code::InvalidParam,
                "/constraints/c1/type",
            ),
            (
                "/constraints/d1/value",
                json!("-1 mm"),
                Code::InvalidParam,
                "/constraints/d1/value",
            ),
            (
                "/constraints/d1/value",
                json!("15 deg"),
                Code::UnitMismatch,
                "/constraints/d1/value",
            ),
            (
                "/constraints/p1",
                json!({"a": "l1", "type": "horizontal"}),
                Code::DuplicateId,
                "/constraints/p1",
            ),
        ];
        for (path, value, code, pointer) in cases {
            let mut v = rectangle();
            let (parent, key) = path.rsplit_once('/').unwrap();
            v.pointer_mut(parent).unwrap()[key] = value;
            let e = read(&v).unwrap_err();
            assert_eq!(e.code, code, "{path}: {e}");
            assert_eq!(e.details["pointer"], pointer, "{path}");
        }
        let mut v = rectangle();
        v["constraints"]["c1"].as_object_mut().unwrap().remove("a");
        assert_eq!(
            read(&v).unwrap_err().details["pointer"],
            "/constraints/c1/a"
        );
        v = rectangle();
        v["constraints"]["d1"]["value"] = json!("gap");
        assert_eq!(read(&v).unwrap_err().code, Code::UnknownParameter);
    }

    #[test]
    fn angles_and_negative_zero() {
        let mut v = rectangle();
        v["constraints"]["d3"] = json!({"a": "l1", "b": "l5", "type": "angle", "value": 30});
        v["entities"]["p1"]["m"] = json!([-0.0, 0]);
        let s = read(&v).unwrap();
        let d3 = &s.constraints[&Id::parse("d3", "constraint").unwrap()];
        assert_eq!(d3.value.as_ref().unwrap().text(), "30 deg");
        let Geometry::Point { m } = s.entities[&Id::parse("p1", "entity").unwrap()].geometry else {
            panic!()
        };
        assert!(m[0].is_sign_positive());
        assert_eq!(clean(-0.0).to_bits(), 0.0f64.to_bits());
    }

    #[test]
    fn dimensions_name_parameters() {
        use crate::doc::files::{feature_names, rename_in_feature};
        let mut v = rectangle();
        assert_eq!(feature_names(&v).into_iter().collect::<Vec<_>>(), ["width"]);
        assert!(rename_in_feature(&mut v, "width", "w"));
        assert_eq!(v["constraints"]["d1"]["value"], "w");
    }
}
