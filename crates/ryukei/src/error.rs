use crate::geom::Point3;
use crate::name::{Name, ToolKey};
use crate::sweep::{ChainKey, LoopKey, SegmentKey};
use crate::topo::{EdgeId, FaceId};
use core::fmt;

/// Errors from fallible kernel constructors and operations.
#[derive(Clone, Debug, PartialEq)]
pub enum Error {
    /// Geometry outside the size box (see [`crate::tol::SIZE_BOX_HALF`]).
    OutsideSizeBox,
    /// A zero-length direction, a singular transform, or a tolerance below
    /// resolution.
    Degenerate,
    /// A NaN or infinity reached a constructor.
    NonFinite,
    /// A topological operator's precondition does not hold. The body is
    /// unchanged.
    Topology(TopologyError),
    /// A knot vector, control net or weight a NURBS cannot be built from.
    InvalidNurbs(NurbsError),
    /// Mesh parameters out of range: see [`crate::mesh::MeshParams`].
    InvalidMeshParams,
    /// A mesh would have more triangles than its budget allows: the
    /// estimate, or the count when meshing stopped.
    MeshTooLarge { triangles: u64 },
    /// A sweep profile that is not a valid planar region: see
    /// [`crate::sweep::ValidProfile::new`].
    InvalidProfile(ProfileError),
    /// Extrude or revolve parameters that don't fit the profile, or a path
    /// a profile can't be swept along.
    InvalidSweep(SweepError),
    /// Sections that can't be lofted: see [`crate::sweep::loft`].
    InvalidLoft(LoftError),
    /// An edge with no exact pcurve on a face it bounds: see
    /// [`crate::pcurve::exact`].
    NoPcurve { edge: EdgeId, face: FaceId },
    /// A boolean that can't be done: see [`crate::boolean::boolean`].
    InvalidBoolean(BooleanError),
    /// A blend that can't be done: see `crate::blend::blend`.
    InvalidBlend(BlendError),
    /// A shape that can't be healed into a body: see
    /// [`crate::heal::heal`].
    InvalidHeal(HealError),
    /// Bytes [`crate::codec`] can't decode: another format or version,
    /// cut short, corrupted, or describing a body that breaks the
    /// structural checks. `what` says which.
    InvalidEncoding { what: &'static str },
    /// A measure that can't be taken: see [`crate::measure`].
    InvalidMeasure(MeasureError),
    /// An offset or a shell that can't be made: see [`crate::offset`].
    InvalidOffset(OffsetError),
    /// The call's [`crate::work::Work`] flag was set: it stopped at its
    /// next charge, and built nothing.
    Cancelled,
    /// The call would spend more than its [`crate::work::Work`] budget:
    /// `spent` is what it had spent when it stopped (deterministic: the
    /// same on every platform and thread count), and it built nothing.
    BudgetExceeded { spent: u64, budget: u64 },
    /// A body that isn't sheet metal, or a sheet-metal operation that
    /// can't be done: see [`crate::sheet_metal`].
    InvalidSheetMetal(SheetMetalError),
    /// An operation that needs a solid was given a sheet (design 295):
    /// `op` names it.
    NotASolid { op: &'static str },
    /// An operation that needs sheets was given a solid (design 295):
    /// `op` names it.
    NotASheet { op: &'static str },
    /// Faces that can't be made into a sheet: see [`crate::sheet`].
    InvalidSheet(SheetError),
    /// A view or a silhouette that can't be made: see [`crate::project`].
    InvalidView(ViewError),
    /// A body whose faces cross or overlap that couldn't be made valid:
    /// see [`crate::repair`].
    InvalidRepair(RepairError),
    /// A boundary that can't be filled: see [`crate::fill`].
    InvalidFill(FillError),
    /// A face tweak that can't be made: see [`crate::tweak`].
    InvalidTweak(TweakError),
}

/// Why a body isn't sheet metal, or why it can't be unfolded, naming the
/// faces, edges and bends at fault. Refused before anything is built.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SheetMetalError {
    /// A tolerance that isn't finite.
    BadTolerance,
    /// A face recognition can't place: a cylinder pair whose bend joins
    /// fewer than two flanges, or faces that make no flange.
    NotSheet { face: Name },
    /// Two faces that disagree about the thickness: two bends' cylinder
    /// pairs, or a flange's two sides, sorted.
    MixedThickness { faces: [Name; 2] },
    /// A face of a flange that isn't certified inside the slab between
    /// its two sides: a form standing out of the sheet.
    OutOfSlab { face: Name },
    /// A face meeting a bend that isn't made of lines from its inner
    /// cylinder to its outer one along radii, or that reaches past it.
    NotRadial { face: Name },
    /// Two flanges meeting at a corner with no radius.
    SharpBend { edge: Name },
    /// A bend between coaxial cones.
    ConicalBend { face: Name },
    /// Material beside a bend, other than across its end faces: a bend
    /// over part of a flange's width with no relief. `bend` is the bend's
    /// name (the least face over all its pieces), `face` the side meeting
    /// it, or, from an unfold, the wall that faces back into the bend's
    /// end: what a chamfer or a shallow notch leaves there (#2243).
    BendBlocked { bend: Name, face: Name },
    /// Flanges and bends that don't all join up.
    Disconnected,
    /// Flanges and bends joined in a loop, or a tube rolled on itself:
    /// the loop's bends, sorted, and the faces of the bend that closes it.
    BendLoop { bends: Vec<Name>, faces: Vec<Name> },
    /// No bend of the body has this name.
    NoSuchBend { name: Name },
    /// No side face of a flange has this name.
    NoSuchFace { name: Name },
    /// An allowance out of range for the bend: a K-factor outside
    /// `[0, 1]`, or a length that isn't positive and finite.
    BadAllowance { bend: Name },
    /// Two faces of the flat solid that cross or overlap, sorted.
    FlatOverlaps { faces: [Name; 2] },
    /// Two faces of a refolded body that cross or overlap, sorted: flanges
    /// that fold into each other.
    FoldCollides { faces: [Name; 2] },
    /// A decision a certified test couldn't make at the face, edge or
    /// vertex named: refused rather than guessed.
    Uncertain { at: Name },
    /// No edge of the body has this name.
    NoSuchEdge { name: Name },
    /// An edge no flange can be made on: not straight, not between a
    /// flange's side and a planar wall square to it, or `side` naming a
    /// face that isn't one of its own flange sides.
    NotAFlangeEdge { edge: Name },
    /// Two flanges on one edge.
    DuplicateFlange { edge: Name },
    /// Two flanges whose bends, flanges, cuts or reliefs would overlap:
    /// the vertex their edges share, else the least of their vertices.
    FlangesMeet { vertex: Name },
    /// A size out of range for the flange on `edge`.
    BadSize { what: FlangeSize, edge: Name },
    /// A flange set back from the vertex at an end of its edge, cutting
    /// into the base there, with no relief.
    ReliefNeeded { edge: Name, vertex: Name },
    /// An end of the flange on `edge` lies on a line of `bend`, and its
    /// relief would reach that bend: `setback_nm` is the least end setback
    /// (in nanometres, rounded up) that clears it. Also the refusal where
    /// the bend-end notch can't be cut: the wall the edge bounds isn't
    /// square to that bend's axis (`setback_nm` then leaves room for a
    /// relief `t` wide).
    ReliefOnBend {
        edge: Name,
        vertex: Name,
        bend: Name,
        setback_nm: u64,
    },
    /// The flanged body isn't the sheet metal planned: recognition's
    /// refusal, or `NoSuchBend` naming a planned bend's inner face where
    /// no bend has it.
    NotSheetAfter { fault: Box<SheetMetalError> },
    /// A form whose faces border a face that isn't one flange's: a bend,
    /// a wall, or two flanges.
    FormOnBend { form: Name, face: Name },
    /// A form whose footprint isn't inside one flange's side: `face` is a
    /// face of the body its cut reaches other than that flange's sides.
    FormOffFlange { form: Name, face: Name },
    /// Two forms whose footprints overlap, or come within the resolution,
    /// sorted.
    FormsMeet { forms: [Name; 2] },
    /// A size out of range for the form named.
    BadFormSize { what: FormSize, form: Name },
}

/// Which of a form's sizes is out of range (ryucad 42.B).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FormSize {
    Length,
    Width,
    Height,
    Ramp,
    Kerf,
    Diameter,
    Depth,
    Angle,
    Hole,
    Radius,
}

impl FormSize {
    /// The size's name in snake case.
    pub fn as_str(self) -> &'static str {
        match self {
            FormSize::Length => "length",
            FormSize::Width => "width",
            FormSize::Height => "height",
            FormSize::Ramp => "ramp",
            FormSize::Kerf => "kerf",
            FormSize::Diameter => "diameter",
            FormSize::Depth => "depth",
            FormSize::Angle => "angle",
            FormSize::Hole => "hole",
            FormSize::Radius => "radius",
        }
    }
}

/// Which size of an edge flange is out of range.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FlangeSize {
    /// Not in `(0, π]`.
    Angle,
    /// Not finite, or leaving a straight flange under `10 ×
    /// LINEAR_RESOLUTION`; or measured to a mould line at a half turn.
    Length,
    /// Not finite or under `10 × LINEAR_RESOLUTION`.
    Radius,
    /// Negative or not finite, or leaving under `10 × LINEAR_RESOLUTION`
    /// of the edge between them.
    Setback,
    /// A width under `10 × LINEAR_RESOLUTION`, a depth that is negative
    /// (under half the width for an obround), or not finite.
    Relief,
}

/// Why an offset body or a shell was refused, naming what it can't make.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum OffsetError {
    /// A distance or a thickness that isn't finite, a face's distance
    /// under `10 × LINEAR_RESOLUTION` that isn't zero, every distance
    /// zero, or a body with no faces.
    BadDistance,
    /// No face of the body has this name, or it is named twice.
    NoSuchFace { face: Name },
    /// The face's offset would fold or turn inside out: the surface bends
    /// too tightly for the distance (a cylinder offset inwards past its
    /// axis), or a sphere or torus would collapse.
    FaceCollapses { face: Name },
    /// Where the edge's faces close up, their offsets don't meet between
    /// the places its vertices move to: the edge would vanish.
    EdgeVanishes { edge: Name },
    /// Two faces of the result meet away from the edges they share.
    SelfIntersecting { faces: [Name; 2] },
    /// What offsets don't build yet, at the face, edge or vertex named.
    Unsupported { at: Name, case: OffsetCase },
    /// A decision rounding left uncertain at the face, edge or vertex
    /// named: refused rather than guessed.
    Uncertain { at: Name },
    /// Nothing is left: every face moves further than the body is thick
    /// (a shell whose walls fill it, a body shrunk away).
    Empty,
    /// The result would hold a tolerance past the cap (`1e-4` m) at the
    /// entity named: `needed` is what it would take.
    ToleranceTooLarge { at: Name, needed: f64 },
}

/// The kinds of geometry [`OffsetError::Unsupported`] refuses.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OffsetCase {
    /// An edge whose faces are tangent in some places and not others, or
    /// that bends both ways.
    PartlySmooth,
    /// A vertex where edges the offset opens (filled by rolling a ball)
    /// meet edges it closes, other than three edges of three faces with
    /// none smooth.
    MixedVertex,
    /// A vertex where only closing and smooth edges meet, of more than
    /// three faces: their offsets need not meet at one point.
    ClosingVertex,
    /// A vertex where opening edges would fill it with a sphere but two of
    /// them end on the same arc of it (a closed opening edge whose vertex
    /// other edges meet, among others).
    SharedSection,
    /// An edge the offset opens whose fill can't be made: a circle no
    /// larger than the distance (the torus would not be a ring), or a
    /// pipe about the edge that folds.
    Fill,
    /// A face with a loop that is a lone vertex.
    LoneVertex,
    /// A vertex of a sheet's boundary (where laminar edges meet) that
    /// thickening or offsetting a sheet doesn't cover: other than a fan
    /// whose edges all keep or move smoothly, or two faces across one
    /// sharp edge whose laminar edges' walls lie on one plane.
    LaminarVertex,
}

/// Why a measure was refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MeasureError {
    /// The entity isn't a live vertex, edge or face of the body, or the
    /// measure doesn't apply to it (an angle of a point, an axis of a
    /// plane).
    NotAnEntity,
    /// Geometry no measure covers: a pair with no closed form and no
    /// mesh.
    Unsupported,
    /// The mesh the measure reads would be past the triangle limit:
    /// `triangles` is the mesher's estimate, which errs high (#2459).
    MeshTooLarge { triangles: u64 },
    /// `face` doesn't mesh as finely as the measure needs.
    FaceUnmeshed {
        face: crate::name::Name,
        kind: crate::mesh::MeshFaultKind,
    },
    /// An intersection or a bound that stayed uncertain: refused rather
    /// than guessed.
    Uncertain,
}

/// Why a shape couldn't be healed into a body. Entities are named by
/// their import names (see [`crate::heal`]); nothing is built when one
/// is refused.
#[derive(Clone, Debug, PartialEq)]
pub enum HealError {
    /// The shape refers to an entity it doesn't have, or breaks its own
    /// rules in a way no file can mean: `what` says how.
    Malformed { what: &'static str },
    /// A shell's faces leave these edges used once: it doesn't close.
    OpenShell { free_edges: Vec<Name> },
    /// An edge used by more than two faces, or a vertex where faces meet
    /// in more than one fan: `at` is the edge or vertex.
    NonManifold { at: Name },
    /// The two uses of an edge run the same way along it, or a face or
    /// shell faces inwards: `at` is the edge or face.
    Misoriented { at: Name },
    /// Two shells that cross each other, each partly inside the other,
    /// so neither encloses the other: named by a face of each, sorted.
    ShellsCross { a: Name, b: Name },
    /// Two faces on one surface that overlap in an area, sorted.
    FacesOverlap { a: Name, b: Name },
    /// An edge one face uses twice that isn't a seam: a whole parameter
    /// line where the face's surface wraps.
    BadSeam { face: Name },
    /// A face whose loops don't bound a region of its surface ryukei can
    /// hold: no loops on a surface that doesn't close up, or loops that
    /// wind the wrong way.
    BadDomain { face: Name },
    /// An edge that gets no pcurve on a face it bounds: none exact, the
    /// file's off the edge, and none could be fitted.
    NoPcurve { edge: Name, face: Name },
    /// A face whose loops run the wrong way where they cross each other,
    /// or one crosses itself, so no direction for them can be read.
    SelfCrossingLoop { face: Name },
    /// A face whose one loop is two edges between the same vertices,
    /// narrower than the cap but wider than their tolerances, on the
    /// surface of a face beside it: collapsing it would move the shape by
    /// more than a tolerance.
    SliverTooWide { face: Name },
    /// An edge, vertex or face farther from the geometry it should lie
    /// on than its tolerance allows: `gap` is the distance found.
    GapTooLarge { entity: Name, gap: f64 },
    /// A decision rounding left uncertain: refused rather than guessed.
    Uncertain { at: Name },
    /// A shape healed with [`crate::heal::Open::Sheet`] whose pieces are
    /// of both kinds, solids and sheets: it would be a general body.
    /// Named by the least face of a solid piece and of a sheet piece.
    MixedShape { solid: Name, sheet: Name },
    /// Faces of one of the file's solids overlap in an area, or its
    /// shells cross (`a` and `b`, as [`Self::FacesOverlap`] and
    /// [`Self::ShellsCross`] name them): pieces glued face to face. The
    /// repair that would unite them is refused because the pieces touch
    /// along a line or at a point at `at`, where `faces` meet, which no
    /// manifold body holds (#434, #208).
    PiecesTouch {
        a: Name,
        b: Name,
        at: Point3,
        faces: Vec<Name>,
    },
}

/// Why a boolean was refused. Entities are named by their stable names,
/// a tool's after it is placed (see [`crate::boolean`]).
#[derive(Clone, Debug, PartialEq)]
pub enum BooleanError {
    /// Two tools share a key.
    DuplicateToolKey { key: ToolKey },
    /// A placed tool leaves the size box.
    OutsideSizeBox { tool: ToolKey },
    /// Two faces that may meet on surfaces no intersector takes.
    Unsupported { a: Name, b: Name },
    /// The result would have an edge with more than two faces, or a
    /// vertex where faces meet in more than one fan: bodies touching along
    /// an edge or at a point.
    NonManifold { at: Point3, faces: Vec<Name> },
    /// An intersection, an ordering or a classification that stayed
    /// uncertain: refused rather than guessed.
    Uncertain { a: Name, b: Name },
    /// `other` cuts the cone's face `cone` through the cone's tip, at
    /// `at`, and what it leaves of that face can't be meshed: the cut's
    /// ends don't reach the tip closely enough (#2311). Moving the cut
    /// off the tip avoids it.
    AtConeTip { cone: Name, other: Name, at: Point3 },
    /// The result would hold an edge or vertex whose tolerance is past
    /// [`crate::tol::TOLERANCE_CAP`] (design 299): `at` the entity with the
    /// largest, `needed` its tolerance.
    ToleranceTooLarge { at: Name, needed: f64 },
    /// A division whose tools don't divide (plan 12.D): a cut ends inside
    /// `face` (the target's face a cut stops in, or the tool's face whose
    /// open edge lies inside a solid target).
    ToolDoesNotDivide { face: Name },
}

/// Why a blend was refused. Entities are named by their stable names in
/// the body given to the blend; nothing is changed when it is refused.
#[derive(Clone, Debug, PartialEq)]
pub enum BlendError {
    /// No edge of the body has this name.
    NoSuchEdge { edge: Name },
    /// The edge is named twice.
    DuplicateEdge { edge: Name },
    /// A size that is not finite or under `10 × LINEAR_RESOLUTION`, or a
    /// chamfer angle outside `(0, π/2]`.
    BadSize { edge: Name },
    /// A chamfer names a face the edge does not bound.
    NotAFace { edge: Name, face: Name },
    /// The edge's faces meet tangentially somewhere along it: there is
    /// nothing to round.
    SmoothEdge { edge: Name },
    /// The edge is convex in one place and concave in another.
    ConvexityChanges { edge: Name },
    /// A blended edge meets an edge that is not blended tangentially:
    /// the blend would have to stop where nothing ends it. Blend the
    /// whole chain (see `crate::blend::tangent_chain`).
    OpenTangentChain { blended: Name, open: Name },
    /// Two edges that meet tangentially are blended with different kinds
    /// or sizes.
    SizeChangeAlongChain { a: Name, b: Name },
    /// A blend would run off `face`, a face it lies on, or cross another
    /// blend there.
    Overflow { edge: Name, face: Name },
    /// The radius or distance is too large for the curvature of the
    /// faces or the edge.
    RadiusTooLarge { edge: Name },
    /// A face, a vertex or an edge the blend can't handle yet: a surface
    /// it can't offset or intersect, or a kind of vertex it doesn't build.
    Unsupported { at: Name },
    /// A decision rounding left uncertain: refused rather than guessed.
    Uncertain { at: Name },
    /// Blends that would meet only at an edge or a point.
    NonManifold { at: Name },
}

/// Why a sweep profile was refused. Each names the caller's keys, so the
/// caller can point at its sketch.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProfileError {
    /// The profile has no loops.
    Empty,
    /// A loop has no segments.
    EmptyLoop { loop_: LoopKey },
    /// A segment key or a loop key is used twice. Segment keys are unique
    /// across the whole profile.
    DuplicateKey,
    /// `t0` or `t1` is not finite, `t0 == t1`, the range leaves a clamped
    /// curve's domain, or it is longer than a period.
    BadRange { segment: SegmentKey },
    /// The segment is shorter than [`crate::tol::LINEAR_RESOLUTION`]: nine
    /// evenly spaced parameters all give points within resolution of its
    /// start.
    ShortSegment { segment: SegmentKey },
    /// A segment spanning a whole period shares its loop with others.
    ClosedSegmentNotAlone { segment: SegmentKey },
    /// A loop's only segment is not a whole period of a periodic curve:
    /// its ends would meet at a seam. Split it into two segments.
    SeamLoop { segment: SegmentKey },
    /// Segment `after` ends farther than resolution from the start of the
    /// next segment in its loop (cyclically).
    NotClosed { loop_: LoopKey, after: SegmentKey },
    /// Two segments cross, overlap, come closer than resolution, or could
    /// not be certified apart; `a == b` for a segment that touches itself.
    Touching { a: SegmentKey, b: SegmentKey },
    /// A loop's orientation or nesting could not be certified: its area is
    /// too small to sign.
    Degenerate { loop_: LoopKey },
    /// The profile's image in model space leaves the size box.
    OutsideSizeBox,
    /// An open chain has no segments.
    EmptyChain { chain: ChainKey },
    /// Segment `after` ends farther than resolution from the start of the
    /// next segment in its chain.
    ChainBroken { chain: ChainKey, after: SegmentKey },
    /// A chain ends within resolution of its start, or holds a whole
    /// period of a periodic curve: it closes, so it is a loop.
    ChainCloses { chain: ChainKey },
}

/// Why a NURBS constructor refused its input.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NurbsError {
    /// A degree outside `1..=MAX_DEGREE`.
    Degree,
    /// Knots that do not strictly increase.
    KnotOrder,
    /// Multiplicities that don't fit the degree and kind (clamped ends at
    /// `degree + 1`, everything else at most `degree`, periodic ends
    /// equal), or a count that doesn't match the knots.
    KnotMultiplicity,
    /// The wrong number of control points or weights for the knots.
    ControlCount,
    /// A weight that is not positive.
    Weight,
    /// A domain shorter than [`crate::tol::LINEAR_RESOLUTION`].
    ShortDomain,
}

/// Why a topological operator refused to run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TopologyError {
    /// An ID that is not a live entity of this body.
    DeadEntity,
    /// A vertex or fin is not where the operator needs it.
    NotInLoop,
    /// The entities are in different loops where the operator needs one
    /// loop, or in one loop where it needs two.
    WrongLoop,
    /// The same for faces.
    WrongFace,
    /// The same for shells.
    WrongShell,
    /// The region is the void around the body, where the operator needs a
    /// solid one.
    WrongRegion,
    /// The loop is not a lone-vertex loop.
    NotLone,
    /// The edge does not have exactly two fins.
    NotManifold,
    /// The entity is not in the shape the operator removes, such as a
    /// vertex with more edges than the operator kills.
    NotRemovable,
    /// The operation would split a shell in two.
    WouldDisconnect,
    /// The shell has laminar edges where the operator needs a closed one.
    OpenShell,
    /// The shell is a solid's where the operator needs a sheet's.
    SolidShell,
    /// The operation would leave a sheet's faces meeting at a vertex in
    /// more than one fan.
    NonManifoldVertex,
    /// The fin's edge isn't laminar: it has more than one fin.
    NotLaminar,
    /// An operation built a body that fails `check_topology`: a kernel
    /// bug, reported rather than handed on.
    Inconsistent,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::OutsideSizeBox => f.write_str("geometry lies outside the size box"),
            Self::Degenerate => f.write_str("degenerate geometry"),
            Self::NonFinite => f.write_str("non-finite coordinate"),
            Self::Topology(t) => write!(f, "topology: {t}"),
            Self::InvalidNurbs(n) => write!(f, "invalid NURBS: {n}"),
            Self::InvalidMeshParams => f.write_str("mesh parameters out of range"),
            Self::MeshTooLarge { triangles } => {
                write!(f, "mesh too large: {triangles} triangles over budget")
            }
            Self::InvalidProfile(p) => write!(f, "invalid profile: {p}"),
            Self::InvalidSweep(e) => write!(f, "invalid sweep: {e}"),
            Self::InvalidLoft(e) => write!(f, "invalid loft: {e}"),
            Self::NoPcurve { edge, face } => write!(
                f,
                "edge {} has no exact pcurve on face {}",
                edge.index(),
                face.index()
            ),
            Self::InvalidBoolean(b) => write!(f, "invalid boolean: {b}"),
            Self::InvalidBlend(b) => write!(f, "invalid blend: {b}"),
            Self::InvalidHeal(h) => write!(f, "can't heal: {h}"),
            Self::InvalidEncoding { what } => write!(f, "invalid encoding: {what}"),
            Self::InvalidMeasure(m) => write!(f, "can't measure: {m}"),
            Self::InvalidOffset(o) => write!(f, "can't offset: {o}"),
            Self::Cancelled => f.write_str("cancelled"),
            Self::BudgetExceeded { spent, budget } => write!(
                f,
                "work budget exceeded: {spent} units spent of a budget of {budget}"
            ),
            Self::NotASolid { op } => write!(f, "{op} needs a solid, and this body is a sheet"),
            Self::NotASheet { op } => write!(f, "{op} needs sheets, and this body is a solid"),
            Self::InvalidSheet(e) => write!(f, "can't make a sheet: {e}"),
            Self::InvalidSheetMetal(e) => write!(f, "sheet metal: {e}"),
            Self::InvalidView(e) => write!(f, "invalid view: {e}"),
            Self::InvalidRepair(e) => write!(f, "can't repair: {e}"),
            Self::InvalidFill(e) => write!(f, "can't fill: {e}"),
            Self::InvalidTweak(e) => write!(f, "can't tweak: {e}"),
        }
    }
}

impl fmt::Display for OffsetError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::BadDistance => {
                f.write_str("a distance that is not finite, too small or all zero")
            }
            Self::NoSuchFace { face } => write!(f, "no face {face}, or it is named twice"),
            Self::FaceCollapses { face } => write!(f, "face {face}'s offset folds or collapses"),
            Self::EdgeVanishes { edge } => write!(f, "edge {edge} vanishes"),
            Self::SelfIntersecting { faces } => {
                write!(f, "faces {} and {} would intersect", faces[0], faces[1])
            }
            Self::Unsupported { at, case } => write!(f, "{case:?} at {at} is not supported yet"),
            Self::Empty => f.write_str("nothing is left of the body"),
            Self::ToleranceTooLarge { at, needed } => {
                write!(f, "{at} would need a tolerance of {needed} m, past the cap")
            }
            Self::Uncertain { at } => write!(f, "uncertain at {at}"),
        }
    }
}

/// Why faces couldn't be made into a sheet (design 295), naming them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SheetError {
    /// No faces to make a sheet of.
    NoFaces,
    /// A name that isn't a face of the body.
    NoSuchFace { name: Name },
    /// The faces would meet at this vertex in more than one fan: sheets
    /// touching at a point.
    NonManifoldVertex { vertex: Name },
    /// A parameter box that isn't finite and increasing both ways, leaves
    /// a bounded direction's domain, runs past a period, or bounds no face
    /// (a whole surface that doesn't close up).
    BadRect,
    /// A side along a parameter line couldn't be fitted to the surface
    /// within a certified bound.
    Uncertain,
    /// A planar face needs closed loops: the profile has open chains, or
    /// no loops at all.
    OpenProfile,
}

impl fmt::Display for SheetError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoFaces => f.write_str("no faces to make a sheet of"),
            Self::NoSuchFace { name } => write!(f, "{name} is not a face of the body"),
            Self::NonManifoldVertex { vertex } => {
                write!(f, "the faces meet at vertex {vertex} in more than one fan")
            }
            Self::BadRect => f.write_str("the parameter box bounds no face of the surface"),
            Self::Uncertain => f.write_str("a side couldn't be fitted to the surface"),
            Self::OpenProfile => f.write_str("a planar face needs closed loops and no chains"),
        }
    }
}

/// Why a fill was refused (design 295, plan 12.G). Sides are numbered as
/// the boundary lists them, from 0. Nothing is built when it is refused.
#[derive(Clone, Debug, PartialEq)]
pub enum FillError {
    /// Fewer than three sides.
    TooFewSides,
    /// A tolerance outside `[LINEAR_RESOLUTION, TOLERANCE_CAP]`, or an
    /// angle outside `(0, π/2)`.
    BadOptions,
    /// A side's edge isn't an edge of its body.
    NoSuchEdge { side: usize },
    /// A side asked to meet its face tangentially, but its edge has two
    /// faces (it isn't laminar), so which face is meant is unknown.
    NotLaminar { side: usize },
    /// The side's start is `gap` from the end of the side before it (side
    /// 0: from the last side's end), more than the tolerance.
    NotClosed { side: usize, gap: f64 },
    /// A side of no length, or (`side` the one starting there) two sides
    /// meeting at a cusp or tangentially at a corner; `None` for a loop
    /// that encloses nothing or a patch whose weights reach zero.
    Degenerate { side: Option<usize> },
    /// A tangent side, or (`side` `None`) the patches' inner edges, whose
    /// certified angle can't be brought within the limit: `angle` is the
    /// largest sampled angle, in radians.
    AngleTooLarge { side: Option<usize>, angle: f64 },
    /// An angle that samples keep within the limit but no bound could
    /// certify.
    Uncertain { side: Option<usize> },
}

impl fmt::Display for FillError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let which = |side: &Option<usize>| match side {
            Some(s) => format!("side {s}"),
            None => "the inner edges".to_owned(),
        };
        match self {
            Self::TooFewSides => f.write_str("a fill needs at least three sides"),
            Self::BadOptions => f.write_str("the tolerance or the angle is out of range"),
            Self::NoSuchEdge { side } => write!(f, "side {side}'s edge isn't in its body"),
            Self::NotLaminar { side } => {
                write!(f, "side {side} is tangent but its edge has two faces")
            }
            Self::NotClosed { side, gap } => {
                write!(
                    f,
                    "side {side} starts {gap} m from the end of the side before it"
                )
            }
            Self::Degenerate { side: Some(s) } => {
                write!(
                    f,
                    "side {s} has no length or meets the side before it at a cusp or tangentially"
                )
            }
            Self::Degenerate { side: None } => f.write_str("the boundary encloses nothing"),
            Self::AngleTooLarge { side, angle } => {
                write!(
                    f,
                    "{} can't be met within the angle: {angle} rad",
                    which(side)
                )
            }
            Self::Uncertain { side } => write!(f, "{}'s angle couldn't be certified", which(side)),
        }
    }
}

/// Why a self-union was refused (design 299), naming faces of the body
/// it was given. Nothing is built when it is refused.
#[derive(Clone, Debug, PartialEq)]
pub enum RepairError {
    /// Faces whose meeting, splitting or classification stayed uncertain,
    /// or that the self-intersection check couldn't check: refused rather
    /// than guessed. Sorted.
    Uncertain { faces: Vec<Name> },
    /// The region of winding number one or more would be bounded by faces
    /// meeting at an edge or a point only.
    NonManifold { at: Point3, faces: Vec<Name> },
    /// No point has winding number one or more: a body inside out, or
    /// nothing but cavities.
    Empty,
    /// The result would hold an edge or vertex whose tolerance is past
    /// [`crate::tol::TOLERANCE_CAP`]: `at` the entity with the largest,
    /// `needed` its tolerance.
    ToleranceTooLarge { at: Name, needed: f64 },
}

impl fmt::Display for RepairError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Uncertain { faces } => {
                f.write_str("uncertain at faces")?;
                for n in faces {
                    write!(f, " {n}")?;
                }
                Ok(())
            }
            Self::NonManifold { at, .. } => write!(
                f,
                "the region would meet itself at an edge or a point near ({}, {}, {})",
                at.x, at.y, at.z
            ),
            Self::Empty => f.write_str("no point has winding number one or more"),
            Self::ToleranceTooLarge { at, needed } => {
                write!(f, "{at} would need a tolerance of {needed} m, past the cap")
            }
        }
    }
}

impl From<RepairError> for Error {
    fn from(e: RepairError) -> Self {
        Self::InvalidRepair(e)
    }
}

impl From<FillError> for Error {
    fn from(e: FillError) -> Self {
        Self::InvalidFill(e)
    }
}

/// Why a face tweak was refused (design 384), naming faces, edges and
/// vertices by name. Nothing is built when one is refused. Tweaks keep
/// the body's topology: whatever would need a face, edge or vertex made
/// or taken away is refused here (ryukei 13 makes those).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum TweakError {
    /// The spec names no face.
    NoFaces,
    /// No face of the body has this name.
    NoSuchFace { face: Name },
    /// The face is named twice.
    DuplicateFace { face: Name },
    /// A motion, distance or surface that isn't finite.
    NotFinite,
    /// An offset under `10 × LINEAR_RESOLUTION` that isn't zero.
    BadDistance,
    /// The edge's faces are tangent along it, and the tweak would leave
    /// them meeting at an angle: a blend beside a moved face can't stay a
    /// blend. `tangent: true` brings tangent neighbours into the set.
    TangencyBroken { edge: Name },
    /// The edge's new faces don't meet between where its vertices go, or
    /// its vertices come in the wrong order or within ten resolutions.
    EdgeVanishes { edge: Name },
    /// The vertex's edges' new curves don't pass through one point: it
    /// would split into several.
    VertexSplits { vertex: Name },
    /// The face's new surface folds, or its loops would turn over.
    FaceCollapses { face: Name },
    /// An unchanged face whose surface would have to be carried past its
    /// domain to meet its moved neighbours, and can't be.
    ExtensionUnsupported { face: Name },
    /// A replacement surface whose normal is within a hundredth of a
    /// radian of square to the face's at its middle: which side is out is
    /// unclear.
    Ambiguous { face: Name },
    /// A replacement of a face with a laminar edge (a sheet's boundary):
    /// where the boundary goes on the new surface is undefined.
    LaminarFace { face: Name },
    /// A draft angle that isn't finite, or whose size lies outside
    /// `[ANGULAR_RESOLUTION, π/2 - 0.01]`.
    BadAngle,
    /// The neutral plane doesn't cross the face.
    NoHinge { face: Name },
    /// The neutral plane crosses the face's box in more than one branch.
    HingeAmbiguous { face: Name },
    /// The face has none of the parting line's edges on its boundary, or
    /// they aren't one chain.
    HingeNotOnFace { face: Name },
    /// The face's hinge, or its normal, runs within a hundredth of a
    /// radian of the pull somewhere: the draft has no direction there.
    HingeAlongPull { face: Name },
    /// The re-trim's frontier walk didn't close at the face named: a piece
    /// of it has an edge no other face's piece takes the other way (or,
    /// from 13.B, a deleted set leaves nothing to close its gap).
    GapNotHealed { face: Name },
    /// A piece of the face named would need one of two partners with
    /// nothing to choose between them, or would be a third user of an
    /// edge.
    HealAmbiguous { face: Name },
    /// A kept piece of the face named still reaches its working face's
    /// side with the region at its largest.
    RegionTooSmall { face: Name },
    /// `Heal::Cap` for a deleted set some edge round which lies on no hole
    /// of one surviving face: the set's least face.
    CapNotOnFace { face: Name },
    /// `Heal::Grow` for a deleted set a cap would close: the set's least
    /// face.
    GrowWouldCap { face: Name },
    /// No set of faces holding the face named, at most half the body's,
    /// is closed by a cap.
    NoFeature { face: Name },
    /// The face named is no recognised blend's or corner's (or, for a
    /// chamfer's size, no support of its blend).
    NotABlend { face: Name },
    /// The blend holding the face named couldn't be made again after its
    /// edit: why, in a word.
    BlendLost { face: Name, reason: BlendLoss },
    /// A recognition tolerance that isn't finite or lies outside
    /// `[LINEAR_RESOLUTION, TOLERANCE_CAP]`.
    BadTolerance,
    /// Two faces of the result meet away from the edges they share.
    SelfIntersecting { faces: [Name; 2] },
    /// A decision rounding left uncertain at the entity named.
    Uncertain { at: Name },
    /// The result would hold a tolerance past the cap at the entity
    /// named: `needed` is what it would take.
    ToleranceTooLarge { at: Name, needed: f64 },
    /// What tweaks don't build yet, at the entity named.
    Unsupported { at: Name, case: TweakCase },
}

/// Why a blend made again was lost ([`TweakError::BlendLost`]): the
/// blend's own refusal, in a word (it names edges the caller never had).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BlendLoss {
    /// The edit left no edge between the blend's supports.
    NoEdge,
    /// The blend would run off a face it lies on, or into another feature
    /// there (`BlendError::Overflow`).
    Overflow,
    /// Too large for the faces' or the edge's curvature now.
    RadiusTooLarge,
    /// The supports now meet tangentially: nothing to round.
    SmoothEdge,
    /// A face or a vertex the blend can't build.
    Unsupported,
    /// Blends that would meet only at an edge or a point.
    NonManifold,
    /// Rounding left a decision open.
    Uncertain,
}

impl fmt::Display for BlendLoss {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::NoEdge => "no edge is left between its supports",
            Self::Overflow => "it would run off a face it lies on",
            Self::RadiusTooLarge => "it is too large for the faces now",
            Self::SmoothEdge => "its supports now meet tangentially",
            Self::Unsupported => "a face or vertex the blend can't build",
            Self::NonManifold => "blends would meet only at an edge or a point",
            Self::Uncertain => "rounding left it uncertain",
        })
    }
}

/// The kinds of geometry [`TweakError::Unsupported`] refuses.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TweakCase {
    /// An edge whose faces are tangent in some places and not others.
    PartlySmooth,
    /// A face with a loop that is a lone vertex (a cone's apex).
    LoneVertex,
    /// An edge whose curve would have to be carried past its ends and
    /// can't be (an ellipse or a periodic spline past a turn, a curve of
    /// another kind).
    CarriedCurve,
    /// A parting line whose edges on one face lie on different curves
    /// (a chain turning a corner): divide the face there first.
    HingeChain,
}

impl fmt::Display for TweakCase {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::PartlySmooth => "faces tangent in places only",
            Self::LoneVertex => "a lone vertex",
            Self::CarriedCurve => "a curve that can't be carried past its ends",
            Self::HingeChain => "a parting line turning a corner on one face",
        })
    }
}

impl fmt::Display for TweakError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoFaces => f.write_str("no faces are named"),
            Self::NoSuchFace { face } => write!(f, "no face {face}"),
            Self::DuplicateFace { face } => write!(f, "face {face} is named twice"),
            Self::NotFinite => f.write_str("a motion, distance or surface isn't finite"),
            Self::BadDistance => f.write_str("a distance is under ten resolutions but not zero"),
            Self::TangencyBroken { edge } => {
                write!(f, "the faces tangent along edge {edge} would no longer be")
            }
            Self::EdgeVanishes { edge } => write!(f, "edge {edge} would vanish"),
            Self::VertexSplits { vertex } => write!(f, "vertex {vertex} would split"),
            Self::FaceCollapses { face } => write!(f, "face {face} would collapse"),
            Self::ExtensionUnsupported { face } => {
                write!(f, "face {face} can't be carried past its domain")
            }
            Self::Ambiguous { face } => {
                write!(f, "the new surface of face {face} is square to it")
            }
            Self::LaminarFace { face } => write!(f, "face {face} has a laminar edge"),
            Self::BadAngle => f.write_str(
                "a draft angle isn't finite, or lies outside a resolution to a right angle less 0.01",
            ),
            Self::NoHinge { face } => write!(f, "the neutral plane doesn't cross face {face}"),
            Self::HingeAmbiguous { face } => {
                write!(f, "the neutral plane crosses face {face} more than once")
            }
            Self::HingeNotOnFace { face } => {
                write!(f, "the parting line isn't one chain on face {face}")
            }
            Self::HingeAlongPull { face } => {
                write!(f, "the hinge of face {face} runs along the pull")
            }
            Self::GapNotHealed { face } => write!(f, "the gap at face {face} doesn't close"),
            Self::CapNotOnFace { face } => {
                write!(f, "the gap at face {face} doesn't lie on a hole of one face to cap")
            }
            Self::GrowWouldCap { face } => {
                write!(f, "the gap at face {face} is closed by a cap, not by growth")
            }
            Self::NoFeature { face } => write!(f, "face {face} is part of no feature a cap closes"),
            Self::NotABlend { face } => write!(f, "face {face} is no recognised blend's"),
            Self::BlendLost { face, reason } => {
                write!(f, "the blend at face {face} can't be made again: {reason}")
            }
            Self::BadTolerance => write!(f, "the recognition tolerance is out of range"),
            Self::HealAmbiguous { face } => {
                write!(f, "which side of face {face} is kept can't be decided")
            }
            Self::RegionTooSmall { face } => {
                write!(f, "face {face} reaches past the region its re-trim works in")
            }
            Self::SelfIntersecting { faces } => {
                write!(f, "faces {} and {} would cross", faces[0], faces[1])
            }
            Self::Uncertain { at } => write!(f, "uncertain at {at}"),
            Self::ToleranceTooLarge { at, needed } => {
                write!(f, "{at} would need a tolerance of {needed} m, past the cap")
            }
            Self::Unsupported { at, case } => write!(f, "{case} at {at}"),
        }
    }
}

impl From<TweakError> for Error {
    fn from(e: TweakError) -> Self {
        Self::InvalidTweak(e)
    }
}

impl From<SheetError> for Error {
    fn from(e: SheetError) -> Self {
        Self::InvalidSheet(e)
    }
}

/// Why a view or a silhouette can't be made (design 326). Refused before
/// anything is returned: a silhouette is never partial.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ViewError {
    /// A direction or `up` that isn't finite or has no length, or `up`
    /// within [`crate::tol::ANGULAR_RESOLUTION`] of the direction either
    /// way.
    BadView,
    /// A face whose silhouette couldn't be traced, fitted or trimmed with
    /// a certificate.
    Uncertain { at: Name },
    /// An edge whose image couldn't be certified: a spline stretch running
    /// along the view that, halved to a millionth of a piece, is neither
    /// a point nor one to one.
    Image { at: Name },
}

impl fmt::Display for ViewError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::BadView => f.write_str(
                "a direction or up that isn't finite, has no length, or lies along the other",
            ),
            Self::Uncertain { at } => {
                write!(f, "the silhouette of face {at} couldn't be certified")
            }
            Self::Image { at } => {
                write!(f, "the image of edge {at} couldn't be certified")
            }
        }
    }
}

impl From<ViewError> for Error {
    fn from(e: ViewError) -> Self {
        Self::InvalidView(e)
    }
}

impl fmt::Display for ProfileError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Empty => f.write_str("no loops"),
            Self::EmptyLoop { loop_ } => write!(f, "loop {:#x} has no segments", loop_.0),
            Self::DuplicateKey => f.write_str("a segment or loop key is used twice"),
            Self::BadRange { segment } => {
                write!(f, "segment {:#x} has a bad parameter range", segment.0)
            }
            Self::ShortSegment { segment } => {
                write!(f, "segment {:#x} is shorter than resolution", segment.0)
            }
            Self::ClosedSegmentNotAlone { segment } => write!(
                f,
                "closed segment {:#x} is not alone in its loop",
                segment.0
            ),
            Self::SeamLoop { segment } => write!(
                f,
                "segment {:#x} closes its loop at a seam; split it in two",
                segment.0
            ),
            Self::NotClosed { loop_, after } => write!(
                f,
                "loop {:#x} is open after segment {:#x}",
                loop_.0, after.0
            ),
            Self::Touching { a, b } if a == b => write!(f, "segment {:#x} touches itself", a.0),
            Self::Touching { a, b } => {
                write!(f, "segments {:#x} and {:#x} touch", a.0, b.0)
            }
            Self::Degenerate { loop_ } => {
                write!(f, "loop {:#x} is too small to orient", loop_.0)
            }
            Self::OutsideSizeBox => f.write_str("profile lies outside the size box"),
            Self::EmptyChain { chain } => write!(f, "chain {:#x} has no segments", chain.0),
            Self::ChainBroken { chain, after } => write!(
                f,
                "chain {:#x} is broken after segment {:#x}",
                chain.0, after.0
            ),
            Self::ChainCloses { chain } => {
                write!(f, "chain {:#x} closes: make it a loop", chain.0)
            }
        }
    }
}

/// Why an extrude, a revolve or a sweep along a path refused its
/// parameters. Segments and loops are named by the caller's keys (a
/// path's segments by theirs), faces by their names.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SweepError {
    /// An extrude direction within [`crate::tol::ANGULAR_RESOLUTION`] of
    /// the profile's plane.
    DirectionInPlane,
    /// An extrude thinner than `10 × LINEAR_RESOLUTION` along the
    /// profile's normal, or a revolve whose farthest point moves less.
    ShortSpan,
    /// A revolve axis that does not lie in the profile's plane.
    AxisNotInPlane,
    /// Revolve angles whose span is not in `(0, 2π]`.
    BadAngle,
    /// A segment that crosses a revolve's axis.
    CrossesAxis { segment: SegmentKey },
    /// A segment that touches a revolve's axis other than at its ends.
    TouchesAxisInside { segment: SegmentKey },
    /// A full revolve of a profile that touches the axis at a lone vertex,
    /// the start of `segment`: the solid would meet itself in a point.
    PinchedOnAxis { segment: SegmentKey },
    /// The swept solid would leave the size box.
    OutsideSizeBox,
    /// A sweep along a path with no segments.
    EmptyPath,
    /// A path segment that can't be swept along: its range is empty or
    /// runs backwards, leaves a clamped curve's domain or is longer than
    /// a period; it is shorter than resolution; its key is the key of an
    /// earlier one; it is a whole period in a path of more than one
    /// segment; or it is a closed path's one clamped curve, which can't
    /// be made periodic.
    BadPathSegment { segment: SegmentKey },
    /// The joint before `at` (or, at the first segment, a closed path's
    /// last) where segments don't meet within resolution, or meet at an
    /// angle more than [`crate::tol::ANGULAR_RESOLUTION`].
    PathNotG1 { at: SegmentKey },
    /// A profile whose plane is within
    /// [`crate::tol::ANGULAR_RESOLUTION`] of the path's start tangent.
    ProfileAlongPath,
    /// A frame law undefined somewhere along `segment`: a binormal
    /// direction the path's tangent runs along.
    FrameUndefined { segment: SegmentKey },
    /// The profile can't be swept along `segment` without folding: it
    /// reaches past the path's centre of curvature, or the sweep can't be
    /// certified regular.
    PathTooCurved { segment: SegmentKey },
    /// A scale that isn't a positive number.
    BadScale,
    /// A twist that isn't a whole number of turns, or a scale other than
    /// 1, on a closed path: the profile wouldn't come back to itself.
    NotClosing,
    /// Two faces of the swept body that meet away from their shared
    /// edges: the path brings the body back into itself.
    SelfIntersecting { faces: [Name; 2] },
    /// Two faces of the swept body whose meeting can't be certified, so
    /// the body can't be checked: refused rather than guessed.
    Uncertain { faces: [Name; 2] },
    /// A chain segment lying along a revolve's axis: it would sweep an
    /// edge with no face, which no sheet holds.
    ChainOnAxis { segment: SegmentKey },
}

/// Why sections couldn't be lofted. Sections are numbered from 0, loops
/// and segments named by the caller's keys (a segment by the first
/// section's), faces by their names.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LoftError {
    /// Fewer than two sections, or than three round a closed loft.
    TooFewSections,
    /// A section whose lumps and loops don't match the first's: a loop
    /// the first has that it lacks, or one in another lump or role.
    LoopMismatch { section: usize, loop_: LoopKey },
    /// A section whose loop has another number of segments than the
    /// first's.
    SegmentCountMismatch { section: usize, loop_: LoopKey },
    /// A section in the plane of the one before it, or facing the other
    /// way from it.
    BadSection { section: usize },
    /// An end tangent that isn't finite and positive, points along its
    /// section's plane, or is given for a closed loft.
    BadTangent,
    /// The skin's weights would fall to zero or below between sections.
    BadWeights { loop_: LoopKey, segment: SegmentKey },
    /// Two faces of the lofted body that meet away from their shared
    /// edges.
    SelfIntersecting { faces: [Name; 2] },
    /// Two faces of the lofted body whose meeting can't be certified.
    Uncertain { faces: [Name; 2] },
}

impl fmt::Display for LoftError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::TooFewSections => f.write_str("too few sections"),
            Self::LoopMismatch { section, loop_ } => {
                write!(f, "section {section} doesn't match loop {:#x}", loop_.0)
            }
            Self::SegmentCountMismatch { section, loop_ } => write!(
                f,
                "section {section} has another number of segments in loop {:#x}",
                loop_.0
            ),
            Self::BadSection { section } => {
                write!(
                    f,
                    "section {section} lies in the plane before or faces back"
                )
            }
            Self::BadTangent => f.write_str("an end tangent can't be used"),
            Self::BadWeights { loop_, segment } => write!(
                f,
                "the skin's weights fall to zero along segment {:#x} of loop {:#x}",
                segment.0, loop_.0
            ),
            Self::SelfIntersecting { faces: [a, b] } => {
                write!(f, "faces {a} and {b} of the loft meet")
            }
            Self::Uncertain { faces: [a, b] } => {
                write!(
                    f,
                    "where faces {a} and {b} of the loft meet could not be certified"
                )
            }
        }
    }
}

impl From<LoftError> for Error {
    fn from(e: LoftError) -> Self {
        Self::InvalidLoft(e)
    }
}

impl fmt::Display for SweepError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::DirectionInPlane => f.write_str("extrude direction lies in the profile's plane"),
            Self::ShortSpan => f.write_str("sweep shorter than resolution"),
            Self::AxisNotInPlane => f.write_str("revolve axis is not in the profile's plane"),
            Self::BadAngle => f.write_str("revolve angle not in (0, 2π]"),
            Self::CrossesAxis { segment } => write!(f, "segment {:#x} crosses the axis", segment.0),
            Self::TouchesAxisInside { segment } => {
                write!(
                    f,
                    "segment {:#x} touches the axis between its ends",
                    segment.0
                )
            }
            Self::PinchedOnAxis { segment } => {
                write!(
                    f,
                    "the profile touches the axis at the start of segment {:#x}",
                    segment.0
                )
            }
            Self::OutsideSizeBox => f.write_str("the sweep leaves the size box"),
            Self::EmptyPath => f.write_str("the path has no segments"),
            Self::BadPathSegment { segment } => {
                write!(f, "path segment {:#x} can't be swept along", segment.0)
            }
            Self::PathNotG1 { at } => {
                write!(f, "the path isn't smooth at the joint before {:#x}", at.0)
            }
            Self::ProfileAlongPath => f.write_str("the profile's plane runs along the path"),
            Self::FrameUndefined { segment } => {
                write!(f, "the frame law is undefined along {:#x}", segment.0)
            }
            Self::PathTooCurved { segment } => {
                write!(f, "the profile would fold along {:#x}", segment.0)
            }
            Self::BadScale => f.write_str("the scale isn't positive"),
            Self::NotClosing => {
                f.write_str("the twist or scale doesn't bring the profile round a closed path")
            }
            Self::SelfIntersecting { faces: [a, b] } => {
                write!(f, "faces {a} and {b} of the sweep meet")
            }
            Self::Uncertain { faces: [a, b] } => {
                write!(
                    f,
                    "where faces {a} and {b} of the sweep meet could not be certified"
                )
            }
            Self::ChainOnAxis { segment } => {
                write!(f, "chain segment {:#x} lies along the axis", segment.0)
            }
        }
    }
}

impl fmt::Display for BooleanError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::DuplicateToolKey { key } => write!(f, "tool key {:#x} is used twice", key.0),
            Self::OutsideSizeBox { tool } => {
                write!(f, "tool {:#x} leaves the size box", tool.0)
            }
            Self::Unsupported { a, b } => write!(
                f,
                "faces {a} and {b} may meet on surfaces no intersector takes"
            ),
            Self::NonManifold { at, faces } => write!(
                f,
                "the result would be non-manifold at ({}, {}, {}), between {} faces",
                at.x,
                at.y,
                at.z,
                faces.len()
            ),
            Self::Uncertain { a, b } => {
                write!(f, "where faces {a} and {b} meet could not be certified")
            }
            Self::AtConeTip { cone, other, at } => write!(
                f,
                "face {other} cuts cone {cone} through its tip at ({}, {}, {}), and what is left of the cone can't be meshed",
                at.x, at.y, at.z
            ),
            Self::ToleranceTooLarge { at, needed } => write!(
                f,
                "the result's {at} would need a tolerance of {needed} m, past the cap"
            ),
            Self::ToolDoesNotDivide { face } => {
                write!(f, "a cut ends inside {face}: the tools don't divide it")
            }
        }
    }
}

impl fmt::Display for BlendError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoSuchEdge { edge } => write!(f, "no edge is named {edge}"),
            Self::DuplicateEdge { edge } => write!(f, "edge {edge} is named twice"),
            Self::BadSize { edge } => write!(f, "edge {edge} has a bad size"),
            Self::NotAFace { edge, face } => write!(f, "edge {edge} does not bound face {face}"),
            Self::SmoothEdge { edge } => write!(f, "the faces of edge {edge} are tangent"),
            Self::ConvexityChanges { edge } => {
                write!(f, "edge {edge} is convex in places and concave in others")
            }
            Self::OpenTangentChain { blended, open } => write!(
                f,
                "blended edge {blended} meets edge {open} tangentially and it is not blended"
            ),
            Self::SizeChangeAlongChain { a, b } => {
                write!(f, "tangent edges {a} and {b} are blended differently")
            }
            Self::Overflow { edge, face } => {
                write!(f, "the blend of edge {edge} runs off face {face}")
            }
            Self::RadiusTooLarge { edge } => write!(f, "the blend of edge {edge} is too large"),
            Self::Unsupported { at } => write!(f, "blending at {at} is not supported"),
            Self::Uncertain { at } => write!(f, "blending at {at} could not be certified"),
            Self::NonManifold { at } => {
                write!(f, "blends would meet in an edge or a point at {at}")
            }
        }
    }
}

impl fmt::Display for HealError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Malformed { what } => write!(f, "malformed shape: {what}"),
            Self::OpenShell { free_edges } => {
                write!(f, "a shell is open at {} edges", free_edges.len())?;
                if let Some(e) = free_edges.first() {
                    write!(f, ", the first {e}")?;
                }
                Ok(())
            }
            Self::NonManifold { at } => write!(f, "faces meet in more than one fan at {at}"),
            Self::Misoriented { at } => write!(f, "{at} is oriented against its neighbours"),
            Self::ShellsCross { a, b } => write!(f, "the shells of {a} and {b} cross"),
            Self::FacesOverlap { a, b } => write!(f, "faces {a} and {b} overlap"),
            Self::BadSeam { face } => write!(f, "face {face} uses an edge twice off a seam"),
            Self::BadDomain { face } => write!(f, "the loops of face {face} bound no region"),
            Self::NoPcurve { edge, face } => write!(f, "edge {edge} has no pcurve on face {face}"),
            Self::SelfCrossingLoop { face } => write!(f, "the loops of face {face} cross"),
            Self::SliverTooWide { face } => {
                write!(f, "face {face} is a sliver wider than its tolerance")
            }
            Self::GapTooLarge { entity, gap } => {
                write!(f, "{entity} is {gap:e} m from where it should be")
            }
            Self::Uncertain { at } => write!(f, "healing at {at} could not be certified"),
            Self::MixedShape { solid, sheet } => write!(
                f,
                "the shape holds a solid (face {solid}) and a sheet (face {sheet})"
            ),
            Self::PiecesTouch { a, b, at, faces } => {
                write!(
                    f,
                    "faces {a} and {b} overlap, and the pieces they glue touch along a line or at a \
                     point at ({}, {}, {}), which no manifold body holds: faces",
                    at.x, at.y, at.z
                )?;
                for n in faces {
                    write!(f, " {n}")?;
                }
                Ok(())
            }
        }
    }
}

impl fmt::Display for MeasureError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::NotAnEntity => "not an entity this measure applies to",
            Self::Unsupported => "geometry no measure covers",
            Self::MeshTooLarge { triangles } => {
                return write!(
                    f,
                    "the mesh it needs is estimated at {triangles} triangles, past the limit"
                );
            }
            Self::FaceUnmeshed { face, kind } => {
                use crate::mesh::MeshFaultKind as K;
                let why = match kind {
                    K::EdgeOffSurface { .. } => "an edge of it lies off its surface",
                    K::BadDomain => "its edges don't bound a region: they may cross",
                    K::RefinementStalled | K::BoundaryNotResolved { .. } => {
                        "refining it doesn't converge"
                    }
                };
                return write!(f, "face {face} doesn't mesh finely enough: {why}");
            }
            Self::Uncertain => "the result could not be certified",
        })
    }
}

impl From<MeasureError> for Error {
    fn from(m: MeasureError) -> Self {
        Self::InvalidMeasure(m)
    }
}

impl From<HealError> for Error {
    fn from(h: HealError) -> Self {
        Self::InvalidHeal(h)
    }
}

impl fmt::Display for SheetMetalError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let list = |ns: &[Name]| {
            ns.iter()
                .map(Name::to_string)
                .collect::<Vec<_>>()
                .join(", ")
        };
        match self {
            Self::BadTolerance => f.write_str("a tolerance that isn't finite"),
            Self::NotSheet { face } => write!(f, "face {face} isn't part of a flange or a bend"),
            Self::MixedThickness { faces } => write!(
                f,
                "faces {} and {} give different thicknesses",
                faces[0], faces[1]
            ),
            Self::OutOfSlab { face } => write!(f, "face {face} stands out of its flange"),
            Self::NotRadial { face } => write!(f, "face {face} isn't radial in its bend"),
            Self::SharpBend { edge } => write!(f, "edge {edge} is a corner with no radius"),
            Self::ConicalBend { face } => write!(f, "face {face} is a conical bend"),
            Self::BendBlocked { bend, face } => {
                write!(f, "bend {bend} is blocked by face {face}")
            }
            Self::Disconnected => f.write_str("the flanges and bends don't all join up"),
            Self::BendLoop { bends, faces } => write!(
                f,
                "bends {} join in a loop, closing at faces {}",
                list(bends),
                list(faces)
            ),
            Self::NoSuchBend { name } => write!(f, "no bend {name}"),
            Self::NoSuchFace { name } => write!(f, "no flange side face {name}"),
            Self::BadAllowance { bend } => write!(f, "an allowance out of range for bend {bend}"),
            Self::FlatOverlaps { faces } => {
                write!(f, "faces {} and {} overlap in the flat", faces[0], faces[1])
            }
            Self::FoldCollides { faces } => {
                write!(f, "faces {} and {} collide when folded", faces[0], faces[1])
            }
            Self::Uncertain { at } => write!(f, "uncertain at {at}"),
            Self::NoSuchEdge { name } => write!(f, "no edge {name}"),
            Self::NotAFlangeEdge { edge } => {
                write!(f, "edge {edge} isn't a straight edge of a flange's side")
            }
            Self::DuplicateFlange { edge } => write!(f, "two flanges on edge {edge}"),
            Self::FlangesMeet { vertex } => write!(f, "flanges meet at vertex {vertex}"),
            Self::BadSize { what, edge } => {
                let what = match what {
                    FlangeSize::Angle => "angle",
                    FlangeSize::Length => "length",
                    FlangeSize::Radius => "radius",
                    FlangeSize::Setback => "setback",
                    FlangeSize::Relief => "relief",
                };
                write!(f, "the flange on edge {edge} has a {what} out of range")
            }
            Self::ReliefNeeded { edge, vertex } => write!(
                f,
                "the flange on edge {edge} needs a relief at vertex {vertex}"
            ),
            Self::ReliefOnBend {
                edge,
                vertex,
                bend,
                setback_nm,
            } => write!(
                f,
                "the flange on edge {edge} has a relief at vertex {vertex} reaching bend {bend}: set that end back at least {setback_nm} nm"
            ),
            Self::FormOnBend { form, face } => {
                write!(
                    f,
                    "form {form} borders face {face}, which isn't its flange's"
                )
            }
            Self::FormOffFlange { form, face } => write!(
                f,
                "form {form}'s footprint reaches face {face}: it must lie inside one flange's side"
            ),
            Self::FormsMeet { forms: [a, b] } => write!(f, "forms {a} and {b} meet"),
            Self::BadFormSize { what, form } => {
                write!(f, "form {form} has a {} out of range", what.as_str())
            }
            Self::NotSheetAfter { fault } => {
                write!(f, "the flanged body isn't sheet metal: {fault}")
            }
        }
    }
}

impl From<SheetMetalError> for Error {
    fn from(e: SheetMetalError) -> Self {
        Self::InvalidSheetMetal(e)
    }
}

impl From<OffsetError> for Error {
    fn from(o: OffsetError) -> Self {
        Self::InvalidOffset(o)
    }
}

impl From<BlendError> for Error {
    fn from(b: BlendError) -> Self {
        Self::InvalidBlend(b)
    }
}

impl From<BooleanError> for Error {
    fn from(b: BooleanError) -> Self {
        Self::InvalidBoolean(b)
    }
}

impl From<ProfileError> for Error {
    fn from(p: ProfileError) -> Self {
        Self::InvalidProfile(p)
    }
}

impl From<SweepError> for Error {
    fn from(e: SweepError) -> Self {
        Self::InvalidSweep(e)
    }
}

impl fmt::Display for NurbsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Degree => "degree outside 1 to 25",
            Self::KnotOrder => "knots are not strictly increasing",
            Self::KnotMultiplicity => "knot multiplicities do not fit the degree",
            Self::ControlCount => "wrong number of control points or weights",
            Self::Weight => "weights must be positive",
            Self::ShortDomain => "domain shorter than resolution",
        })
    }
}

impl From<NurbsError> for Error {
    fn from(n: NurbsError) -> Self {
        Self::InvalidNurbs(n)
    }
}

impl fmt::Display for TopologyError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::DeadEntity => "not a live entity of this body",
            Self::NotInLoop => "not in the required loop",
            Self::WrongLoop => "wrong loop",
            Self::WrongFace => "wrong face",
            Self::WrongShell => "wrong shell",
            Self::NotLone => "not a lone-vertex loop",
            Self::NotManifold => "edge does not have exactly two fins",
            Self::NotRemovable => "not in the shape this operator removes",
            Self::WouldDisconnect => "would split the shell",
            Self::OpenShell => "the shell is open: it has laminar edges",
            Self::SolidShell => "the shell is a solid's, not a sheet's",
            Self::NonManifoldVertex => "would leave faces meeting at a vertex in more than one fan",
            Self::NotLaminar => "the edge is not laminar",
            Self::WrongRegion => "not a solid region",
            Self::Inconsistent => "the result fails the topology check",
        })
    }
}

impl From<TopologyError> for Error {
    fn from(t: TopologyError) -> Self {
        Self::Topology(t)
    }
}

impl std::error::Error for Error {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn offset_refusals_say_what_is_left() {
        assert_eq!(
            OffsetError::Empty.to_string(),
            "nothing is left of the body"
        );
        let at = Name::from_u128(7);
        assert_eq!(
            OffsetError::ToleranceTooLarge { at, needed: 2e-4 }.to_string(),
            format!("{at} would need a tolerance of 0.0002 m, past the cap")
        );
    }

    #[test]
    fn sheet_metal_errors_name_what_they_refuse() {
        let n = Name::from_u128(1);
        let m = Name::from_u128(2);
        assert_eq!(
            Error::from(SheetMetalError::NotRadial { face: n }).to_string(),
            format!("sheet metal: face {n} isn't radial in its bend")
        );
        assert_eq!(
            Error::from(SheetMetalError::BendLoop {
                bends: vec![n, m],
                faces: vec![m]
            })
            .to_string(),
            format!("sheet metal: bends {n}, {m} join in a loop, closing at faces {m}")
        );
        assert_eq!(
            SheetMetalError::FlatOverlaps { faces: [n, m] }.to_string(),
            format!("faces {n} and {m} overlap in the flat")
        );
        assert_eq!(
            SheetMetalError::FoldCollides { faces: [n, m] }.to_string(),
            format!("faces {n} and {m} collide when folded")
        );
    }

    #[test]
    fn flange_errors_name_what_they_refuse() {
        let n = Name::from_u128(1);
        let m = Name::from_u128(2);
        assert_eq!(
            SheetMetalError::BadSize {
                what: FlangeSize::Setback,
                edge: n
            }
            .to_string(),
            format!("the flange on edge {n} has a setback out of range")
        );
        assert_eq!(
            SheetMetalError::ReliefNeeded { edge: n, vertex: m }.to_string(),
            format!("the flange on edge {n} needs a relief at vertex {m}")
        );
        assert_eq!(
            SheetMetalError::ReliefOnBend {
                edge: n,
                vertex: m,
                bend: n,
                setback_nm: 1_000_100,
            }
            .to_string(),
            format!(
                "the flange on edge {n} has a relief at vertex {m} reaching bend {n}: set that end back at least 1000100 nm"
            )
        );
        assert_eq!(
            Error::from(SheetMetalError::NotSheetAfter {
                fault: Box::new(SheetMetalError::BendBlocked { bend: n, face: m })
            })
            .to_string(),
            format!(
                "sheet metal: the flanged body isn't sheet metal: bend {n} is blocked by face {m}"
            )
        );
        assert_eq!(
            SheetMetalError::FlangesMeet { vertex: m }.to_string(),
            format!("flanges meet at vertex {m}")
        );
        assert_eq!(
            SheetMetalError::FormOnBend { form: n, face: m }.to_string(),
            format!("form {n} borders face {m}, which isn't its flange's")
        );
        assert_eq!(
            SheetMetalError::FormOffFlange { form: n, face: m }.to_string(),
            format!("form {n}'s footprint reaches face {m}: it must lie inside one flange's side")
        );
        assert_eq!(
            SheetMetalError::FormsMeet { forms: [n, m] }.to_string(),
            format!("forms {n} and {m} meet")
        );
        assert_eq!(
            SheetMetalError::BadFormSize {
                what: FormSize::Height,
                form: n
            }
            .to_string(),
            format!("form {n} has a height out of range")
        );
    }

    #[test]
    fn repair_errors_display() {
        let n = Name::from_u128(1);
        assert_eq!(
            Error::from(RepairError::Empty).to_string(),
            "can't repair: no point has winding number one or more"
        );
        assert_eq!(
            RepairError::Uncertain { faces: vec![n] }.to_string(),
            format!("uncertain at faces {n}")
        );
        assert_eq!(
            RepairError::ToleranceTooLarge {
                at: n,
                needed: 2e-4
            }
            .to_string(),
            format!("{n} would need a tolerance of 0.0002 m, past the cap")
        );
    }

    #[test]
    fn nurbs_errors_display() {
        assert_eq!(
            Error::from(NurbsError::KnotOrder).to_string(),
            "invalid NURBS: knots are not strictly increasing"
        );
    }

    #[test]
    fn offset_errors_display() {
        let n = crate::name::Name::from_u128(0x2a);
        assert_eq!(
            Error::from(OffsetError::EdgeVanishes { edge: n }).to_string(),
            "can't offset: edge 0000000000000000000000000000002a vanishes"
        );
        assert_eq!(
            OffsetError::Unsupported {
                at: n,
                case: OffsetCase::MixedVertex
            }
            .to_string(),
            "MixedVertex at 0000000000000000000000000000002a is not supported yet"
        );
    }

    #[test]
    fn displays() {
        assert_eq!(Error::NonFinite.to_string(), "non-finite coordinate");
        assert_eq!(
            Error::MeshTooLarge { triangles: 7 }.to_string(),
            "mesh too large: 7 triangles over budget"
        );
        let e: Box<dyn std::error::Error> = Box::new(Error::Degenerate);
        assert_eq!(e.to_string(), "degenerate geometry");
        assert_eq!(
            Error::from(TopologyError::WouldDisconnect).to_string(),
            "topology: would split the shell"
        );
        assert_eq!(
            Error::from(ProfileError::Touching {
                a: SegmentKey(1),
                b: SegmentKey(0x2a),
            })
            .to_string(),
            "invalid profile: segments 0x1 and 0x2a touch"
        );
        assert_eq!(
            ProfileError::Touching {
                a: SegmentKey(3),
                b: SegmentKey(3),
            }
            .to_string(),
            "segment 0x3 touches itself"
        );
        assert_eq!(
            Error::from(SweepError::CrossesAxis {
                segment: SegmentKey(0x2a)
            })
            .to_string(),
            "invalid sweep: segment 0x2a crosses the axis"
        );
        assert_eq!(
            Error::NoPcurve {
                edge: crate::topo::Id::from_index(3),
                face: crate::topo::Id::from_index(1)
            }
            .to_string(),
            "edge 3 has no exact pcurve on face 1"
        );
        assert_eq!(
            Error::from(TopologyError::WrongRegion).to_string(),
            "topology: not a solid region"
        );
        assert_eq!(
            Error::from(TopologyError::Inconsistent).to_string(),
            "topology: the result fails the topology check"
        );
        let n = Name::from_u128(0x2a);
        assert_eq!(
            Error::from(BlendError::Overflow { edge: n, face: n }).to_string(),
            "invalid blend: the blend of edge 0000000000000000000000000000002a runs off face \
             0000000000000000000000000000002a"
        );
    }
}

#[cfg(test)]
mod view_tests {
    use super::*;

    #[test]
    fn view_errors_say_what_failed() {
        let bad: Error = ViewError::BadView.into();
        assert_eq!(bad, Error::InvalidView(ViewError::BadView));
        assert_eq!(
            bad.to_string(),
            "invalid view: a direction or up that isn't finite, has no length, or lies along the other"
        );
        let at = Name::from_u128(7);
        let e = Error::InvalidView(ViewError::Uncertain { at });
        assert_eq!(
            e.to_string(),
            format!("invalid view: the silhouette of face {at} couldn't be certified")
        );
    }

    #[test]
    fn an_edge_whose_image_cant_be_certified_is_named() {
        let at = Name::from_u128(9);
        let e: Error = ViewError::Image { at }.into();
        assert_eq!(
            e.to_string(),
            format!("invalid view: the image of edge {at} couldn't be certified")
        );
    }
}

#[cfg(test)]
mod tweak_error_tests {
    use super::*;

    #[test]
    fn re_trim_refusals_name_their_face() {
        let n = Name::from_u128(9);
        for e in [
            TweakError::GapNotHealed { face: n },
            TweakError::HealAmbiguous { face: n },
            TweakError::RegionTooSmall { face: n },
            TweakError::CapNotOnFace { face: n },
            TweakError::GrowWouldCap { face: n },
            TweakError::NoFeature { face: n },
        ] {
            let text = Error::from(e).to_string();
            assert!(text.starts_with("can't tweak: "), "{text}");
            assert!(text.contains(&n.to_string()), "{text}");
        }
    }

    #[test]
    fn draft_refusals_name_their_face() {
        let n = Name::from_u128(9);
        for e in [
            TweakError::NoHinge { face: n },
            TweakError::HingeAmbiguous { face: n },
            TweakError::HingeNotOnFace { face: n },
            TweakError::HingeAlongPull { face: n },
        ] {
            let s = Error::from(e).to_string();
            assert!(s.starts_with("can't tweak: "), "{s}");
            assert!(s.contains(&n.to_string()), "{s}");
        }
        assert!(TweakError::BadAngle.to_string().contains("angle"));
        let u = TweakError::Unsupported {
            at: n,
            case: TweakCase::HingeChain,
        };
        assert!(u.to_string().contains("parting line"), "{u}");
    }

    #[test]
    fn tweak_errors_say_what_and_where() {
        let n = Name::from_u128(7);
        let e: Error = TweakError::VertexSplits { vertex: n }.into();
        assert_eq!(
            e,
            Error::InvalidTweak(TweakError::VertexSplits { vertex: n })
        );
        assert!(e.to_string().starts_with("can't tweak: "), "{e}");
        assert!(e.to_string().contains(&n.to_string()), "{e}");
        let u = TweakError::Unsupported {
            at: n,
            case: TweakCase::CarriedCurve,
        };
        assert!(u.to_string().contains("carried"), "{u}");
        let t = TweakError::ToleranceTooLarge {
            at: n,
            needed: 2e-4,
        };
        assert_ne!(
            t,
            TweakError::ToleranceTooLarge {
                at: n,
                needed: 3e-4
            }
        );
    }
}

impl Error {
    /// This error with every name a heal's, a re-trim's, a blend's or a
    /// boolean's refusal holds renamed by `f` (plans 25.C and 31.C: a
    /// refusal made under neutral names answers in the caller's), a pair
    /// of faces a heal or a tweak sorted sorted again. Every other error
    /// is as it is.
    pub(crate) fn renamed(self, f: &dyn Fn(Name) -> Name) -> Error {
        match self {
            Error::InvalidTweak(t) => Error::InvalidTweak(t.renamed(f)),
            Error::InvalidHeal(h) => Error::InvalidHeal(h.renamed(f)),
            Error::InvalidBlend(b) => Error::InvalidBlend(b.renamed(f)),
            Error::InvalidBoolean(b) => Error::InvalidBoolean(b.renamed(f)),
            e => e,
        }
    }
}

impl BlendError {
    fn renamed(self, f: &dyn Fn(Name) -> Name) -> BlendError {
        use BlendError as B;
        match self {
            B::NoSuchEdge { edge } => B::NoSuchEdge { edge: f(edge) },
            B::DuplicateEdge { edge } => B::DuplicateEdge { edge: f(edge) },
            B::BadSize { edge } => B::BadSize { edge: f(edge) },
            B::NotAFace { edge, face } => B::NotAFace {
                edge: f(edge),
                face: f(face),
            },
            B::SmoothEdge { edge } => B::SmoothEdge { edge: f(edge) },
            B::ConvexityChanges { edge } => B::ConvexityChanges { edge: f(edge) },
            B::OpenTangentChain { blended, open } => B::OpenTangentChain {
                blended: f(blended),
                open: f(open),
            },
            B::SizeChangeAlongChain { a, b } => B::SizeChangeAlongChain { a: f(a), b: f(b) },
            B::Overflow { edge, face } => B::Overflow {
                edge: f(edge),
                face: f(face),
            },
            B::RadiusTooLarge { edge } => B::RadiusTooLarge { edge: f(edge) },
            B::Unsupported { at } => B::Unsupported { at: f(at) },
            B::Uncertain { at } => B::Uncertain { at: f(at) },
            B::NonManifold { at } => B::NonManifold { at: f(at) },
        }
    }
}

impl BooleanError {
    fn renamed(self, f: &dyn Fn(Name) -> Name) -> BooleanError {
        use BooleanError as B;
        match self {
            B::Unsupported { a, b } => B::Unsupported { a: f(a), b: f(b) },
            B::NonManifold { at, faces } => B::NonManifold {
                at,
                faces: faces.into_iter().map(f).collect(),
            },
            B::Uncertain { a, b } => B::Uncertain { a: f(a), b: f(b) },
            B::AtConeTip { cone, other, at } => B::AtConeTip {
                cone: f(cone),
                other: f(other),
                at,
            },
            B::ToleranceTooLarge { at, needed } => B::ToleranceTooLarge { at: f(at), needed },
            B::ToolDoesNotDivide { face } => B::ToolDoesNotDivide { face: f(face) },
            e => e,
        }
    }
}

impl TweakError {
    fn renamed(self, f: &dyn Fn(Name) -> Name) -> TweakError {
        use TweakError as T;
        match self {
            T::NoFaces => T::NoFaces,
            T::NoSuchFace { face } => T::NoSuchFace { face: f(face) },
            T::DuplicateFace { face } => T::DuplicateFace { face: f(face) },
            T::NotFinite => T::NotFinite,
            T::BadDistance => T::BadDistance,
            T::TangencyBroken { edge } => T::TangencyBroken { edge: f(edge) },
            T::EdgeVanishes { edge } => T::EdgeVanishes { edge: f(edge) },
            T::VertexSplits { vertex } => T::VertexSplits { vertex: f(vertex) },
            T::FaceCollapses { face } => T::FaceCollapses { face: f(face) },
            T::ExtensionUnsupported { face } => T::ExtensionUnsupported { face: f(face) },
            T::Ambiguous { face } => T::Ambiguous { face: f(face) },
            T::LaminarFace { face } => T::LaminarFace { face: f(face) },
            T::BadAngle => T::BadAngle,
            T::NoHinge { face } => T::NoHinge { face: f(face) },
            T::HingeAmbiguous { face } => T::HingeAmbiguous { face: f(face) },
            T::HingeNotOnFace { face } => T::HingeNotOnFace { face: f(face) },
            T::HingeAlongPull { face } => T::HingeAlongPull { face: f(face) },
            T::GapNotHealed { face } => T::GapNotHealed { face: f(face) },
            T::HealAmbiguous { face } => T::HealAmbiguous { face: f(face) },
            T::RegionTooSmall { face } => T::RegionTooSmall { face: f(face) },
            T::CapNotOnFace { face } => T::CapNotOnFace { face: f(face) },
            T::GrowWouldCap { face } => T::GrowWouldCap { face: f(face) },
            T::NoFeature { face } => T::NoFeature { face: f(face) },
            T::NotABlend { face } => T::NotABlend { face: f(face) },
            T::BlendLost { face, reason } => T::BlendLost {
                face: f(face),
                reason,
            },
            T::BadTolerance => T::BadTolerance,
            T::SelfIntersecting { faces } => {
                let mut faces = faces.map(f);
                faces.sort();
                T::SelfIntersecting { faces }
            }
            T::Uncertain { at } => T::Uncertain { at: f(at) },
            T::ToleranceTooLarge { at, needed } => T::ToleranceTooLarge { at: f(at), needed },
            T::Unsupported { at, case } => T::Unsupported { at: f(at), case },
        }
    }
}

impl HealError {
    fn renamed(self, f: &dyn Fn(Name) -> Name) -> HealError {
        use HealError as H;
        match self {
            H::Malformed { what } => H::Malformed { what },
            H::OpenShell { free_edges } => {
                let mut free_edges: Vec<Name> = free_edges.into_iter().map(f).collect();
                free_edges.sort();
                H::OpenShell { free_edges }
            }
            H::NonManifold { at } => H::NonManifold { at: f(at) },
            H::Misoriented { at } => H::Misoriented { at: f(at) },
            H::ShellsCross { a, b } => H::ShellsCross { a: f(a), b: f(b) },
            H::FacesOverlap { a, b } => H::FacesOverlap { a: f(a), b: f(b) },
            H::BadSeam { face } => H::BadSeam { face: f(face) },
            H::BadDomain { face } => H::BadDomain { face: f(face) },
            H::NoPcurve { edge, face } => H::NoPcurve {
                edge: f(edge),
                face: f(face),
            },
            H::SelfCrossingLoop { face } => H::SelfCrossingLoop { face: f(face) },
            H::SliverTooWide { face } => H::SliverTooWide { face: f(face) },
            H::GapTooLarge { entity, gap } => H::GapTooLarge {
                entity: f(entity),
                gap,
            },
            H::Uncertain { at } => H::Uncertain { at: f(at) },
            H::MixedShape { solid, sheet } => H::MixedShape {
                solid: f(solid),
                sheet: f(sheet),
            },
            H::PiecesTouch { a, b, at, faces } => {
                let mut faces: Vec<Name> = faces.into_iter().map(f).collect();
                faces.sort();
                H::PiecesTouch {
                    a: f(a),
                    b: f(b),
                    at,
                    faces,
                }
            }
        }
    }
}

#[cfg(test)]
mod renamed_tests {
    use super::*;

    /// Plan 25.C: a heal's and a re-trim's refusals answer in the caller's
    /// names; a pair and a list are sorted again; other errors are as they
    /// are.
    #[test]
    fn a_refusals_names_are_renamed() {
        let (a, b, c) = (Name::from_u128(1), Name::from_u128(2), Name::from_u128(3));
        // Neutral to caller: 1 -> 30, 2 -> 20, others as they are.
        let f = |n: Name| match n.to_u128() {
            1 => Name::from_u128(30),
            2 => Name::from_u128(20),
            _ => n,
        };
        let tweak = |t: TweakError| Error::InvalidTweak(t).renamed(&f);
        assert_eq!(
            tweak(TweakError::HealAmbiguous { face: a }),
            Error::InvalidTweak(TweakError::HealAmbiguous {
                face: Name::from_u128(30)
            })
        );
        assert_eq!(
            tweak(TweakError::SelfIntersecting { faces: [a, b] }),
            Error::InvalidTweak(TweakError::SelfIntersecting {
                faces: [Name::from_u128(20), Name::from_u128(30)]
            })
        );
        assert_eq!(
            Error::InvalidHeal(HealError::OpenShell {
                free_edges: vec![a, c]
            })
            .renamed(&f),
            Error::InvalidHeal(HealError::OpenShell {
                free_edges: vec![c, Name::from_u128(30)]
            })
        );
        assert_eq!(Error::Cancelled.renamed(&f), Error::Cancelled);
    }

    /// ryukei 31.C: a blend's and a boolean's refusals answer in the
    /// caller's names too, a pair in its own order.
    #[test]
    fn blend_and_boolean_refusals_are_renamed() {
        let (a, b) = (Name::from_u128(1), Name::from_u128(2));
        let f = |n: Name| Name::from_u128(n.to_u128() * 10);
        let (fa, fb) = (Name::from_u128(10), Name::from_u128(20));
        assert_eq!(
            Error::InvalidBlend(BlendError::Overflow { edge: a, face: b }).renamed(&f),
            Error::InvalidBlend(BlendError::Overflow { edge: fa, face: fb })
        );
        assert_eq!(
            Error::InvalidBlend(BlendError::OpenTangentChain {
                blended: b,
                open: a
            })
            .renamed(&f),
            Error::InvalidBlend(BlendError::OpenTangentChain {
                blended: fb,
                open: fa
            })
        );
        assert_eq!(
            Error::InvalidBoolean(BooleanError::ToleranceTooLarge {
                at: a,
                needed: 1e-3
            })
            .renamed(&f),
            Error::InvalidBoolean(BooleanError::ToleranceTooLarge {
                at: fa,
                needed: 1e-3
            })
        );
        assert_eq!(
            Error::InvalidBoolean(BooleanError::Uncertain { a: b, b: a }).renamed(&f),
            Error::InvalidBoolean(BooleanError::Uncertain { a: fb, b: fa })
        );
        let at = crate::geom::Point3::new(0.0, 0.0, 0.0);
        assert_eq!(
            Error::InvalidBoolean(BooleanError::AtConeTip {
                cone: a,
                other: b,
                at
            })
            .renamed(&f),
            Error::InvalidBoolean(BooleanError::AtConeTip {
                cone: fa,
                other: fb,
                at
            })
        );
        assert_eq!(
            Error::InvalidBoolean(BooleanError::NonManifold {
                at,
                faces: vec![a, b]
            })
            .renamed(&f),
            Error::InvalidBoolean(BooleanError::NonManifold {
                at,
                faces: vec![fa, fb]
            })
        );
    }
}
