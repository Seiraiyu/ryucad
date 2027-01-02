//! Stable names for faces, edges and vertices, and the journal that
//! reports how they change.
//!
//! A [`Name`] is derived, never counted: it is the hash of the caller's
//! [`OpKey`], the entity's [`Role`] in that operation and the names of its
//! parents. Running the same operations with the same keys gives the same
//! names, however the body's arrays happen to be laid out.

mod hash;
mod journal;
pub(crate) mod neutral;
pub mod record;

pub use journal::{Event, Journal};

use core::fmt;
use hash::{NAME_KEY, siphash128};

/// A stable 128-bit name, compared only by value. This is `ryu-name`'s
/// type, so files that store names need no kernel (ryucad 48). The kernel
/// derives names through [`Derive`].
pub use ryu_name::Name;

/// The caller's key for one operation. ryucad passes its feature ID; the
/// kernel never invents one. Reusing a key for two operations on the same
/// entities gives them the same names, which the checker reports.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct OpKey(pub u128);

/// The caller's key for one tool of a boolean, unique within the call.
/// A tool's entities are renamed from the boolean's key and this one, so
/// copies of one body placed as several tools get distinct names.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ToolKey(pub u128);

impl OpKey {
    /// The key for an operation identified by `bytes`: SipHash-2-4-128 of
    /// them under an all-zero key. ryucad derives a feature's key this way
    /// from its part and feature IDs, so the key never depends on order.
    pub fn from_bytes(bytes: &[u8]) -> OpKey {
        let k = OpKey(siphash128(&[0; 16], bytes));
        record::key(k, bytes);
        k
    }
}

/// What an entity is to the operation that named it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Role {
    /// Made by an Euler operator.
    NewVertex,
    NewEdge,
    NewFace,
    /// One of the two pieces of a split, in the operator's documented
    /// order.
    Part(u8),
    /// The result of merging two entities.
    Merged,
    /// A primitive's face.
    Face(FaceRole),
    /// A primitive's edge or vertex; its parents are the faces around it.
    Edge,
    Vertex,
    /// An entity of an extrude or a revolve.
    Sweep(SweepRole),
    /// An entity of a boolean.
    Boolean(BooleanRole),
    /// An entity of a blend.
    Blend(BlendRole),
    /// An entity of an imported body; its parents are the hash of its
    /// geometry and an ordinal (see [`crate::heal`]).
    Import(ImportRole),
    /// An entity of an offset body (see [`crate::offset`]).
    Offset(OffsetRole),
    /// An entity of a bounded surface (see [`crate::sheet`]).
    Sheet(SheetRole),
    /// An entity of a sheet-metal operation (see [`crate::sheet_metal`]).
    SheetMetal(SheetMetalRole),
    /// An entity of a thickened sheet (see [`crate::offset::thicken`]).
    Thicken(ThickenRole),
    /// An entity of a fill (see [`crate::fill`]).
    Fill(FillRole),
    /// An entity a direct edit made (see [`crate::tweak`], design 399).
    Edit(EditRole),
}

/// The faces of the primitives.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FaceRole {
    PlusX,
    MinusX,
    PlusY,
    MinusY,
    PlusZ,
    MinusZ,
    Side,
    Top,
    Bottom,
}

/// The entities of a sweep. Profile segments and loops have names of
/// their own, made from the caller's keys, that only ever serve as
/// parents.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SweepRole {
    /// Stand-ins for a caller's segment and loop keys.
    Segment,
    Loop,
    /// The face a segment sweeps; its parent is the segment.
    Side,
    /// The caps a sweep starts and ends on; the parent is the lump's outer
    /// loop.
    StartCap,
    EndCap,
    /// The edge a profile vertex sweeps; its parents are the segments
    /// before and after the vertex.
    Lateral,
    /// A segment's edge on a cap; its parents are the cap and the side.
    CapEdge,
    /// The edge of a segment that lies on a revolve's axis.
    AxisEdge,
    /// A profile vertex on the start cap, on the end cap, on both (a
    /// revolve's axis) or on neither (a full revolve), or an apex where a
    /// side meets the axis at an angle. The parents are the segments
    /// before and after the profile vertex.
    StartVertex,
    EndVertex,
    Vertex,
    Apex,
    /// A stand-in for a path segment's key (see [`crate::sweep::along`]).
    PathSegment,
    /// The edge where a profile segment's sides along two path segments
    /// meet; its parents are the two sides, in path order.
    Section,
    /// A profile vertex where two path segments meet; its parents are the
    /// segments before and after the profile vertex, then the path
    /// segments before and after the joint.
    JointVertex,
    /// A stand-in for an open chain's start or end, where a loop would
    /// have the segment before or after; its parents are the chain's
    /// stand-in and `0` (the start) or `1` (the end). See
    /// [`crate::sweep::ValidProfile::surface`].
    ChainEnd,
    /// A piece of a segment a union of overlapping loops cut
    /// ([`crate::sweep::unite_loops`]); its parents are the segment's
    /// stand-in and the piece's place along it.
    UnitedPiece,
    /// A loop a union made that is no input loop; its parent is its least
    /// segment's key.
    UnitedLoop,
}

/// The entities of a bounded surface (see [`crate::sheet::from_surface`]).
/// A side runs along the parameter line it is named for: `SideU0` is
/// `u = u0`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SheetRole {
    /// The face; it has no parents.
    Face,
    /// The sides; each one's parent is the face.
    SideU0,
    SideU1,
    SideV0,
    SideV1,
    /// A vertex; its parents are the sides it ends, in loop order, or the
    /// face for an apex.
    Corner,
}

/// The entities of a thickened sheet (see [`crate::offset::thicken`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ThickenRole {
    /// A face, edge or vertex on the sheet's front, moved along its
    /// normal: its parent is the sheet's entity it comes from. Also the
    /// stand-in key the front's offset names the rest under.
    Front,
    /// Likewise on the back, moved against the normal.
    Back,
    /// A wall along laminar edges: its parents are their names, sorted.
    Wall,
    /// An edge of the walls along a laminar vertex's normal: its parent is
    /// the vertex.
    Normal,
}

/// The entities of a fill (see [`crate::fill::fill`]). Ordinals are
/// parents as [`Name::from_u128`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FillRole {
    /// A stand-in for side `i`: its parents are `i` and the boundary
    /// edge's name where the side is one. A side that is one laminar
    /// edge has this name.
    Side,
    /// A half of a side split at its middle: its parents are the side's
    /// stand-in and 0 (the first half) or 1.
    Half,
    /// A face: its parents are the corner it holds (as an ordinal), none
    /// for a fill of one face.
    Patch,
    /// An inner edge from a side's middle to the centre: its parent is the
    /// side's stand-in.
    Inner,
    /// A corner: its parents are the stand-ins of the sides arriving and
    /// leaving.
    Corner,
    /// A side's middle: its parent is the side's stand-in.
    Middle,
    /// The centre; it has no parents.
    Centre,
}

/// The entities a direct edit makes where faces meet anew.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum EditRole {
    /// An edge: its parents are its two faces' names, sorted, and an
    /// ordinal only where names would still collide.
    Edge,
    /// A vertex: its parents are its edges' names, sorted.
    Vertex,
    /// A stand-in for the key a blend made again cuts or adds a feature
    /// standing in its strip with (plan 13.C): its parent is the step, 1
    /// to 4, as [`Name::from_u128`].
    Feature,
}

/// The entities of the sheet-metal operations (see [`crate::sheet_metal`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SheetMetalRole {
    /// A stand-in for the key refolding cuts a flat at one of a bend's
    /// lines with: its parents are the bend's name and the line, 0 at the
    /// near flange and 1 at the far one. What the cut splits and makes is
    /// named under that key by the Euler operators.
    Imprint,
    /// A stand-in for the key of an edge flange's bend (the revolve of its
    /// section): its parent is the edge's name, under the flange call's
    /// key. The same value keys the bend's tool.
    Bend,
    /// Likewise for its flange (the extrude of the bend's end section).
    Flange,
    /// Likewise for its cut: the base trimmed back for its position, with
    /// its reliefs. With no parent, the key of the boolean that cuts.
    Cut,
    /// A form's piece (ryucad 42.B): its section revolved or extruded. A
    /// piece is keyed by the form's own key, which the caller gives; this
    /// role marks names derived for it.
    Form,
    /// A stand-in for the key of a form's cut (its footprint through the
    /// sheet), derived from the form's own key; with no parent, the key
    /// of the boolean that cuts every footprint.
    FormCut,
}

/// The entities of a boolean (see [`crate::boolean`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum BooleanRole {
    /// A stand-in for a tool's key; the parent of its placed entities.
    Tool,
    /// A tool's entity, renamed: its parents are the tool and its own
    /// name.
    Placed,
    /// A piece of a face split into several kept pieces.
    Piece,
    /// A piece of an edge cut into several kept pieces.
    Cut,
    /// An edge where two faces meet.
    IntersectionEdge,
    /// A vertex where faces meet.
    IntersectionVertex,
    /// Faces, edges or vertices merged after the boolean.
    Merged,
    /// A stand-in for a tool on the front side of a division (plan
    /// 12.D): its parent is the tool's name, and it is the parent of the
    /// tool's entities placed in the front's bodies.
    Front,
    /// Likewise on the back side.
    Back,
    /// A stand-in key for a flat piece split off a spline face before a
    /// boolean or self-union (design 551, #585): its parents are the face
    /// and the operand's index. The pieces themselves are MEF's.
    FlatPiece,
}

/// The entities of a blend: fillets and chamfers.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum BlendRole {
    /// A blend face; its parents are the blended edges it replaces,
    /// sorted.
    Face,
    /// An edge where a blend face meets a face it rolls on or is set back
    /// on; its parents are the blend face and that face.
    Rail,
    /// An edge where a blend face is cut off by a face across its end;
    /// its parents are the blend face, that face and the vertex the blend
    /// took away there.
    End,
    /// An edge between two blend faces where a chain changes surface or
    /// two blends meet, or between a blend face and a corner face; its
    /// parents are the two faces, sorted.
    Section,
    /// A vertex of a blend; its parents are the edges meeting there,
    /// sorted.
    Vertex,
    /// A face closing a corner where blends meet; its parents are the
    /// vertex the corner took away and the faces it touches, sorted.
    Corner,
    /// A laminar edge where a sheet's blend face ends at the sheet's
    /// boundary; its parents are the blend face and the vertex the blend
    /// took away there.
    Open,
}

/// The entities an offset body adds (see [`crate::offset`]): faces filling
/// what opens where faces move apart, and the edges and vertices where
/// faces meet anew. Faces keep their names, as do edges and vertices that
/// are still one edge or one vertex.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum OffsetRole {
    /// A face rolled about an edge; its parent is the edge.
    Edge,
    /// A sphere about a vertex; its parent is the vertex.
    Vertex,
    /// An edge where an edge's fill meets a face's offset; its parents are
    /// the fill and the face.
    Rail,
    /// An edge between two fills at a vertex; its parents are the two
    /// fills, sorted, and the vertex.
    Section,
    /// An edge where an edge's fill ends on a face's offset across its
    /// end; its parents are the fill, the face and the vertex.
    End,
    /// A vertex that isn't one of the body's moved; its parents are the
    /// edges meeting there, sorted.
    Point,
    /// A part of a face split along its offset's fold, or the fold's edge
    /// (ryukei 31.D); a part's parents are the face and its ordinal, an
    /// edge's the parts on either side, sorted.
    Fold,
}

/// The entities of an imported body (see [`crate::heal`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ImportRole {
    Vertex,
    Edge,
    Face,
    /// The key healing repairs a solid under (design 299), from the
    /// import's key alone.
    Repair,
}

impl Role {
    /// The role's fixed two-byte encoding inside a name.
    fn code(self) -> [u8; 2] {
        match self {
            Self::NewVertex => [1, 0],
            Self::NewEdge => [2, 0],
            Self::NewFace => [3, 0],
            Self::Part(i) => [4, i],
            Self::Merged => [5, 0],
            Self::Face(f) => [6, f as u8],
            Self::Edge => [7, 0],
            Self::Vertex => [8, 0],
            Self::Sweep(r) => [9, r as u8],
            Self::Boolean(r) => [10, r as u8],
            Self::Blend(r) => [11, r as u8],
            Self::Import(r) => [12, r as u8],
            Self::Offset(r) => [13, r as u8],
            Self::Sheet(r) => [14, r as u8],
            Self::SheetMetal(r) => [15, r as u8],
            Self::Thicken(r) => [16, r as u8],
            Self::Fill(r) => [17, r as u8],
            Self::Edit(r) => [18, r as u8],
        }
    }
}

impl fmt::Display for Role {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NewVertex => f.write_str("new-vertex"),
            Self::NewEdge => f.write_str("new-edge"),
            Self::NewFace => f.write_str("new-face"),
            Self::Part(i) => write!(f, "part{i}"),
            Self::Merged => f.write_str("merged"),
            Self::Face(face) => f.write_str(match face {
                FaceRole::PlusX => "+X",
                FaceRole::MinusX => "-X",
                FaceRole::PlusY => "+Y",
                FaceRole::MinusY => "-Y",
                FaceRole::PlusZ => "+Z",
                FaceRole::MinusZ => "-Z",
                FaceRole::Side => "side",
                FaceRole::Top => "top",
                FaceRole::Bottom => "bottom",
            }),
            Self::Edge => f.write_str("edge"),
            Self::Vertex => f.write_str("vertex"),
            Self::Sweep(r) => f.write_str(match r {
                SweepRole::Segment => "segment",
                SweepRole::Loop => "loop",
                SweepRole::Side => "side",
                SweepRole::StartCap => "start-cap",
                SweepRole::EndCap => "end-cap",
                SweepRole::Lateral => "lateral",
                SweepRole::CapEdge => "cap-edge",
                SweepRole::AxisEdge => "axis-edge",
                SweepRole::StartVertex => "start-vertex",
                SweepRole::EndVertex => "end-vertex",
                SweepRole::Vertex => "sweep-vertex",
                SweepRole::Apex => "apex",
                SweepRole::PathSegment => "path-segment",
                SweepRole::Section => "section",
                SweepRole::JointVertex => "joint-vertex",
                SweepRole::ChainEnd => "chain-end",
                SweepRole::UnitedPiece => "united-piece",
                SweepRole::UnitedLoop => "united-loop",
            }),
            Self::Boolean(r) => f.write_str(match r {
                BooleanRole::Tool => "tool",
                BooleanRole::Placed => "placed",
                BooleanRole::Piece => "piece",
                BooleanRole::Cut => "cut",
                BooleanRole::IntersectionEdge => "intersection-edge",
                BooleanRole::IntersectionVertex => "intersection-vertex",
                BooleanRole::Merged => "boolean-merged",
                BooleanRole::Front => "front",
                BooleanRole::Back => "back",
                BooleanRole::FlatPiece => "flat-piece",
            }),
            Self::Blend(r) => f.write_str(match r {
                BlendRole::Face => "blend-face",
                BlendRole::Rail => "rail",
                BlendRole::End => "blend-end",
                BlendRole::Section => "section",
                BlendRole::Vertex => "blend-vertex",
                BlendRole::Corner => "blend-corner",
                BlendRole::Open => "blend-open",
            }),
            Self::Import(r) => f.write_str(match r {
                ImportRole::Vertex => "import-vertex",
                ImportRole::Edge => "import-edge",
                ImportRole::Face => "import-face",
                ImportRole::Repair => "import-repair",
            }),
            Self::Offset(r) => f.write_str(match r {
                OffsetRole::Edge => "offset-edge-fill",
                OffsetRole::Vertex => "offset-vertex-fill",
                OffsetRole::Rail => "offset-rail",
                OffsetRole::Section => "offset-section",
                OffsetRole::End => "offset-end",
                OffsetRole::Point => "offset-point",
                OffsetRole::Fold => "offset-fold",
            }),
            Self::Sheet(r) => f.write_str(match r {
                SheetRole::Face => "sheet-face",
                SheetRole::SideU0 => "side-u0",
                SheetRole::SideU1 => "side-u1",
                SheetRole::SideV0 => "side-v0",
                SheetRole::SideV1 => "side-v1",
                SheetRole::Corner => "corner",
            }),
            Self::SheetMetal(r) => f.write_str(match r {
                SheetMetalRole::Imprint => "imprint",
                SheetMetalRole::Bend => "flange-bend",
                SheetMetalRole::Flange => "flange",
                SheetMetalRole::Cut => "flange-cut",
                SheetMetalRole::Form => "form",
                SheetMetalRole::FormCut => "form-cut",
            }),
            Self::Thicken(r) => f.write_str(match r {
                ThickenRole::Front => "thicken-front",
                ThickenRole::Back => "thicken-back",
                ThickenRole::Wall => "thicken-wall",
                ThickenRole::Normal => "thicken-normal",
            }),
            Self::Fill(r) => f.write_str(match r {
                FillRole::Side => "fill-side",
                FillRole::Half => "fill-half",
                FillRole::Patch => "fill-patch",
                FillRole::Inner => "fill-inner",
                FillRole::Corner => "fill-corner",
                FillRole::Middle => "fill-middle",
                FillRole::Centre => "fill-centre",
            }),
            Self::Edit(r) => f.write_str(match r {
                EditRole::Edge => "edit-edge",
                EditRole::Vertex => "edit-vertex",
                EditRole::Feature => "edit-feature",
            }),
        }
    }
}

/// How the kernel names an entity. This is a trait because [`Name`] is
/// `ryu-name`'s type. Call it as before, `Name::derive(key, role,
/// &parents)`, with this trait in scope.
pub trait Derive {
    /// The name of the entity playing `role` in operation `key`, made from
    /// `parents` in the given order. Callers sort parents whose order means
    /// nothing.
    ///
    /// The hash input is `"RKN1"`, the key (16 bytes, little-endian), the
    /// role code (2 bytes), the parent count (4 bytes, little-endian) and
    /// each parent (16 bytes, little-endian).
    fn derive(key: OpKey, role: Role, parents: &[Name]) -> Name;
}

impl Derive for Name {
    fn derive(key: OpKey, role: Role, parents: &[Name]) -> Name {
        derived(key, role, parents, None)
    }
}

/// [`Derive::derive`], where the caller sorted `parents[sorted]` by
/// value (plan 25.C). It gives the same name, and a recording notes the
/// stretch, so a name derived again under another key sorts it again
/// there.
pub(crate) fn derive_sorted(
    key: OpKey,
    role: Role,
    parents: &[Name],
    sorted: std::ops::Range<usize>,
) -> Name {
    debug_assert!(parents[sorted.clone()].windows(2).all(|w| w[0] <= w[1]));
    derived(key, role, parents, Some(sorted))
}

fn derived(
    key: OpKey,
    role: Role,
    parents: &[Name],
    sorted: Option<std::ops::Range<usize>>,
) -> Name {
    let mut bytes = Vec::with_capacity(26 + 16 * parents.len());
    bytes.extend_from_slice(b"RKN1");
    bytes.extend_from_slice(&key.0.to_le_bytes());
    bytes.extend_from_slice(&role.code());
    bytes.extend_from_slice(&(parents.len() as u32).to_le_bytes());
    for p in parents {
        bytes.extend_from_slice(&p.to_u128().to_le_bytes());
    }
    let name = Name::from_u128(siphash128(&NAME_KEY, &bytes));
    record::name(name, key, role, parents, sorted);
    zz_derived(name, parents);
    name
}

/// The readable recipe of a derived name, e.g. `box#2a/+Z` or
/// `mef#31(box#2a/+Z)/part1`. For debugging only; names compare by hash.
pub(crate) fn recipe(kind: &str, key: OpKey, role: Role, parents: &[&str]) -> String {
    if parents.is_empty() {
        format!("{kind}#{:x}/{role}", key.0)
    } else {
        format!("{kind}#{:x}({})/{role}", key.0, parents.join(","))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_ryu_names() {
        let n: ryu_name::Name = Name::derive(OpKey(0x2a), Role::Face(FaceRole::PlusZ), &[]);
        let m = <Name as Derive>::derive(OpKey(7), Role::Part(1), &[n]);
        assert_eq!(format!("{m:?}"), "Name(230a95de0113977e565e67b9356eeaf5)");
    }

    #[test]
    fn edit_roles_read_well_and_collide_with_nothing() {
        assert_eq!(Role::Edit(EditRole::Edge).to_string(), "edit-edge");
        assert_eq!(Role::Edit(EditRole::Vertex).to_string(), "edit-vertex");
        let a = Name::derive(OpKey(1), Role::Edit(EditRole::Edge), &[]);
        let b = Name::derive(OpKey(1), Role::Boolean(BooleanRole::IntersectionEdge), &[]);
        assert_ne!(a, b);
    }

    #[test]
    fn op_key_from_bytes_is_fixed() {
        // Pins the encoding: changing it renames every feature's entities.
        assert_eq!(
            format!("{:032x}", OpKey::from_bytes(b"ryucad.feature\0p\0f").0),
            "02a896e2b8aa1b02abfba56f8c8e1046"
        );
        assert_ne!(OpKey::from_bytes(b"a"), OpKey::from_bytes(b"b"));
    }

    #[test]
    fn derive_is_fixed() {
        // Pins the encoding: changing it renames every entity everywhere.
        let n = Name::derive(OpKey(0x2a), Role::Face(FaceRole::PlusZ), &[]);
        assert_eq!(format!("{n}"), "57796150f72b59a1a8966c739eed89b2");
        let m = Name::derive(OpKey(7), Role::Part(1), &[n]);
        assert_eq!(format!("{m:?}"), "Name(230a95de0113977e565e67b9356eeaf5)");
        let b = Name::derive(OpKey(7), Role::Boolean(BooleanRole::Piece), &[n]);
        assert_eq!(format!("{b}"), "38fb7cdc49fe3ca21b443fcf995d25c0");
        let f = Name::derive(OpKey(7), Role::Blend(BlendRole::Face), &[n]);
        assert_eq!(format!("{f}"), "11fb0733562aa4cf3f72bf7a85100dbe");
    }

    #[test]
    fn a_callers_key_is_a_name() {
        let k = 0x0123_4567_89ab_cdef_0011_2233_4455_6677_u128;
        assert_eq!(Name::from_u128(k).to_u128(), k);
        assert_eq!(
            format!("{}", Name::from_u128(k)),
            "0123456789abcdef0011223344556677"
        );
    }

    #[test]
    fn every_input_changes_the_name() {
        let base = Name::derive(OpKey(1), Role::NewEdge, &[]);
        let p = Name::derive(OpKey(9), Role::NewFace, &[]);
        let q = Name::derive(OpKey(9), Role::NewVertex, &[]);
        let all = [
            base,
            Name::derive(OpKey(2), Role::NewEdge, &[]),
            Name::derive(OpKey(1), Role::NewVertex, &[]),
            Name::derive(OpKey(1), Role::NewEdge, &[p]),
            Name::derive(OpKey(1), Role::NewEdge, &[p, q]),
            Name::derive(OpKey(1), Role::NewEdge, &[q, p]),
            Name::derive(OpKey(1), Role::Part(0), &[]),
            Name::derive(OpKey(1), Role::Part(1), &[]),
            Name::derive(OpKey(1), Role::Face(FaceRole::Top), &[]),
            Name::derive(OpKey(1), Role::Face(FaceRole::Bottom), &[]),
        ];
        for (i, a) in all.iter().enumerate() {
            for b in &all[i + 1..] {
                assert_ne!(a, b);
            }
        }
        assert_eq!(base, Name::derive(OpKey(1), Role::NewEdge, &[]));
    }

    #[test]
    fn role_codes_are_distinct() {
        let mut roles = vec![
            Role::NewVertex,
            Role::NewEdge,
            Role::NewFace,
            Role::Part(0),
            Role::Part(1),
            Role::Merged,
            Role::Edge,
            Role::Vertex,
        ];
        for f in [
            FaceRole::PlusX,
            FaceRole::MinusX,
            FaceRole::PlusY,
            FaceRole::MinusY,
            FaceRole::PlusZ,
            FaceRole::MinusZ,
            FaceRole::Side,
            FaceRole::Top,
            FaceRole::Bottom,
        ] {
            roles.push(Role::Face(f));
        }
        for r in [
            SweepRole::Segment,
            SweepRole::Loop,
            SweepRole::Side,
            SweepRole::StartCap,
            SweepRole::EndCap,
            SweepRole::Lateral,
            SweepRole::CapEdge,
            SweepRole::AxisEdge,
            SweepRole::StartVertex,
            SweepRole::EndVertex,
            SweepRole::Vertex,
            SweepRole::Apex,
            SweepRole::PathSegment,
            SweepRole::Section,
            SweepRole::JointVertex,
            SweepRole::ChainEnd,
            SweepRole::UnitedPiece,
            SweepRole::UnitedLoop,
        ] {
            roles.push(Role::Sweep(r));
        }
        for r in [
            BooleanRole::Tool,
            BooleanRole::Placed,
            BooleanRole::Piece,
            BooleanRole::Cut,
            BooleanRole::IntersectionEdge,
            BooleanRole::IntersectionVertex,
            BooleanRole::Merged,
            BooleanRole::Front,
            BooleanRole::Back,
            BooleanRole::FlatPiece,
        ] {
            roles.push(Role::Boolean(r));
        }
        for r in [
            BlendRole::Face,
            BlendRole::Rail,
            BlendRole::End,
            BlendRole::Section,
            BlendRole::Vertex,
            BlendRole::Corner,
            BlendRole::Open,
        ] {
            roles.push(Role::Blend(r));
        }
        for r in [
            ImportRole::Vertex,
            ImportRole::Edge,
            ImportRole::Face,
            ImportRole::Repair,
        ] {
            roles.push(Role::Import(r));
        }
        for r in [
            OffsetRole::Edge,
            OffsetRole::Vertex,
            OffsetRole::Rail,
            OffsetRole::Section,
            OffsetRole::End,
            OffsetRole::Point,
            OffsetRole::Fold,
        ] {
            roles.push(Role::Offset(r));
        }
        for r in [
            SheetRole::Face,
            SheetRole::SideU0,
            SheetRole::SideU1,
            SheetRole::SideV0,
            SheetRole::SideV1,
            SheetRole::Corner,
        ] {
            roles.push(Role::Sheet(r));
        }
        for r in [
            SheetMetalRole::Imprint,
            SheetMetalRole::Bend,
            SheetMetalRole::Flange,
            SheetMetalRole::Cut,
            SheetMetalRole::Form,
            SheetMetalRole::FormCut,
        ] {
            roles.push(Role::SheetMetal(r));
        }
        for r in [
            FillRole::Side,
            FillRole::Half,
            FillRole::Patch,
            FillRole::Inner,
            FillRole::Corner,
            FillRole::Middle,
            FillRole::Centre,
        ] {
            roles.push(Role::Fill(r));
        }
        for r in [EditRole::Edge, EditRole::Vertex, EditRole::Feature] {
            roles.push(Role::Edit(r));
        }
        let mut codes: Vec<[u8; 2]> = roles.iter().map(|r| r.code()).collect();
        codes.sort_unstable();
        codes.dedup();
        assert_eq!(codes.len(), roles.len());
    }

    #[test]
    fn recipes_read_well() {
        assert_eq!(
            recipe("box", OpKey(0x2a), Role::Face(FaceRole::PlusZ), &[]),
            "box#2a/+Z"
        );
        assert_eq!(
            recipe("mef", OpKey(0x31), Role::Part(1), &["box#2a/+Z"]),
            "mef#31(box#2a/+Z)/part1"
        );
        assert_eq!(
            recipe("blend", OpKey(5), Role::Blend(BlendRole::Rail), &["a", "b"]),
            "blend#5(a,b)/rail"
        );
    }

    #[test]
    fn form_roles_follow_the_flange_roles() {
        assert_eq!(Role::SheetMetal(SheetMetalRole::Form).code(), [15, 4]);
        assert_eq!(Role::SheetMetal(SheetMetalRole::FormCut).code(), [15, 5]);
        assert_eq!(Role::SheetMetal(SheetMetalRole::Form).to_string(), "form");
        assert_eq!(
            Role::SheetMetal(SheetMetalRole::FormCut).to_string(),
            "form-cut"
        );
    }
}

/// Prototype only: what each name's own group needed to be told apart.
pub static ZZ: std::sync::Mutex<std::collections::BTreeMap<Name, (char, u8, u8, usize)>> =
    std::sync::Mutex::new(std::collections::BTreeMap::new());
/// (kind, own level, inherited level, group size)
pub fn zz_get(n: Name) -> Option<(char, u8, u8, usize)> {
    ZZ.lock().unwrap().get(&n).copied()
}
pub(crate) fn zz_mark(n: Name, kind: char, level: u8, size: usize) {
    let mut z = ZZ.lock().unwrap();
    let e = z.entry(n).or_insert((kind, 0, 0, size));
    e.0 = kind;
    e.1 = e.1.max(level);
    e.3 = e.3.max(size);
}
fn zz_derived(n: Name, parents: &[Name]) {
    let mut z = ZZ.lock().unwrap();
    let t = parents.iter().filter_map(|p| z.get(p)).map(|e| e.1.max(e.2)).max().unwrap_or(0);
    let side = parents.iter().filter_map(|p| z.get(p)).any(|e| e.3 >= 1000);
    if t > 0 || side {
        let e = z.entry(n).or_insert(('d', 0, 0, 0));
        e.2 = e.2.max(t);
        if side { e.3 = e.3.max(1000); }
    }
}

/// Names of closed edges with no side.
pub static ZZRING: std::sync::Mutex<std::collections::BTreeMap<Name, String>> = std::sync::Mutex::new(std::collections::BTreeMap::new());
