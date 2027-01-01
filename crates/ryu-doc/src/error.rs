//! The one error type. Every error crosses the protocol as
//! `{code, message, details}`, so it is built in that shape from the start.

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::fmt;

pub mod details;

/// A stable error code. Agents branch on these, so a code is never renamed
/// or reused; new failures get new codes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Code {
    /// A file or argument is not valid JSON.
    InvalidJson,
    /// JSON of the wrong shape: a missing or unexpected field, a wrong type.
    InvalidDocument,
    /// A quantity string that doesn't parse, or a non-positive length.
    InvalidQuantity,
    /// A part or feature ID that breaks the naming rules.
    InvalidId,
    /// Axes with no direction, or parallel.
    InvalidPlacement,
    /// A feature `type` this version doesn't know.
    UnknownFeatureType,
    /// A parameter that is missing, unknown, or out of range.
    InvalidParam,
    /// The ID is already taken.
    DuplicateId,
    /// No such part, feature or file.
    NotFound,
    /// The part changed since the agent last saw it.
    Conflict,
    /// The kernel refused a feature.
    RebuildFailed,
    /// `init` in a folder that already holds a project.
    ProjectExists,
    /// No `ryucad.json` here or above.
    ProjectNotFound,
    /// A file written by a newer ryucad.
    FormatTooNew,
    /// Bad command-line arguments.
    Usage,
    /// Reading or writing a file failed.
    Io,
    /// The daemon couldn't be reached or answered badly.
    Daemon,
    /// A bug: a panic or a broken invariant.
    Internal,
    /// A request that needs the daemon's live session, run without one.
    NoLiveSession,
    /// "The human" was meant, but several are attached.
    AmbiguousParticipant,
    /// Nothing of the caller's is left to undo or redo.
    NothingToUndo,
    /// The files an undo would restore have changed since.
    UndoConflict,
    /// A setting no schema knows.
    UnknownSetting,
    /// A setting's value, or scope, is wrong.
    InvalidSetting,
    /// The project isn't in a Git repository (a warning, not a failure).
    NotAGitRepo,
    /// The kernel couldn't mesh a body for display.
    MeshFailed,
    /// A render larger than the limit, or with no pixels, or whose
    /// geometry would pass its share of the session's memory budget (a
    /// quarter of `session.max_memory`, #400).
    RenderTooLarge,
    /// A folder that looks like a project but can't be opened (no
    /// manifest): `ryucad doctor` can repair it.
    ProjectDamaged,
    /// A repair planned against files that have changed since.
    RepairConflict,
    /// `ryucad open` found no desktop app to start (a CLI-only install).
    AppNotInstalled,
    /// `ryueda open` started the desktop app and it exited at once with a
    /// failure: no window came.
    AppFailed,
    /// An expression names a parameter the part doesn't have.
    UnknownParameter,
    /// An expression mixes what can't be mixed (a length plus an angle),
    /// or gives the wrong kind (an angle where a length goes).
    UnitMismatch,
    /// Parameters that read each other in a circle.
    ParameterCycle,
    /// Refused: other features or parameters read what would go.
    HasDependents,
    /// A sketch whose constraints can't all be made to hold.
    SketchUnsolved,
    /// A sketch edit that would leave constraints redundant or in conflict.
    SketchOverconstrained,
    /// A sketch's loops don't make a profile to sweep: they cross, don't
    /// close, or there are none.
    ProfileInvalid,
    /// An extrude's length or a revolve's angle out of range.
    InvalidExtent,
    /// A feature that refers to one after it in the part, or to itself.
    ReferenceForward,
    /// A reference to the wrong kind of thing: a box as a sketch, a circle
    /// as an axis.
    ReferenceWrongKind,
    /// A feature whose input, another feature, failed to rebuild.
    DependencyFailed,
    /// A reference to a face, edge or vertex whose name the referenced
    /// feature's body no longer has.
    ReferenceUnresolved,
    /// A reference whose face or edge a later feature split or merged, in
    /// a role that can't take what it became (design 447): `reason`
    /// (`one_needed`, or `carriers_differ` where the pieces don't all lie
    /// on the old surface or curve), `candidates`, `was`, `removed_by`.
    ReferenceSplit,
    /// A warning: a reference whose face or edge a later feature split or
    /// merged, followed to what it became: `role`, `reference`, `pieces`
    /// and `by`, the feature that split or merged it.
    ReferenceFollowed,
    /// An edge a sketch can't project: neither a line nor a circle parallel
    /// to the sketch, or one that projects to nothing.
    ProjectionUnsupported,
    /// A Git revision (`main`, `HEAD~2`, a hash) the repository doesn't
    /// have.
    RevNotFound,
    /// `ryucad check` found errors; its report is in the details.
    CheckFailed,
    /// A file a merge left with conflicts (a top-level `conflicts` key):
    /// `ryucad merge status` lists them, `ryucad merge resolve` settles them.
    MergeConflict,
    /// A merge request when Git is in no merge, cherry-pick, revert or
    /// rebase step.
    NotMerging,
    /// A merge ryucad can't report on: an octopus merge, of more than two
    /// heads.
    MergeUnsupported,
    /// `merge.resolve` named a conflict the merge doesn't have (now).
    ConflictNotFound,
    /// A part property that is neither one of ryupdm's core properties nor
    /// declared in `ryupdm.json`.
    PropertyUnknown,
    /// A property value of the wrong type, outside its choices or of the
    /// wrong dimension; or a declaration of a core property's name.
    PropertyInvalid,
    /// A part number that doesn't match the project's pattern.
    PartNumberInvalid,
    /// Two parts of one project with the same number.
    PartNumberDuplicate,
    /// A part ID that a release record names, so it can't be used again.
    PartIdRetired,
    /// The revision scheme can't change once any part has been released.
    RevisionSchemeLocked,
    /// A join, cut or intersect that changes nothing of its target: the
    /// tool misses it, or a join lies inside it.
    OperationNoEffect,
    /// A warning (ryucad 36, #816): a join's, cut's, intersect's, hole's
    /// or pattern's tool that changed nothing of its target, skipped. The
    /// feature builds without it, and a target no tool changed passes
    /// through unchanged. `feature`, `target`, `operation`, `tool`, and
    /// `point`, `seed` or `instance` for one of several tools.
    FeatureNoEffect,
    /// A warning (ryucad 52.F, #1715): a bead's square or ramp end after
    /// an arc, built with a straight lead-out along the arc's end tangent
    /// (a sheet's thickness, and a ramp's back besides), so the bead
    /// reaches past the drawn path there. `part`, `feature`, `form`,
    /// `end` (`start` or `end`), `length` and `length_m`.
    BeadEndLedOut,
    /// A cut or intersect that leaves nothing of its target.
    BodyEmptied,
    /// The kernel refused to join, cut or intersect: faces it can't
    /// intersect yet, an uncertain intersection, or a result touching
    /// itself. The faces are in the details.
    BooleanFailed,
    /// A feature acts on, or refers to, a solid that a `boolean` feature
    /// before it used as a tool: it is part of the boolean's target now.
    BodyConsumed,
    /// A part that can't be released as it is: a load, rebuild or property
    /// fault, a missing number or required property (each in `problems`).
    ReleaseNotReady,
    /// The part is already its latest release (or that revision is already
    /// obsolete).
    NothingToRelease,
    /// The part has a proposed record that isn't official yet.
    ReleasePending,
    /// The project's folder can't be part of a Git ref name (a space,
    /// `..`, `~`, `:`, a `.lock` component and so on), so its releases
    /// can't be tagged `ryupdm/<folder>/<part>/<label>`.
    ReleaseFolderUnsafe,
    /// A release's tag can't sit beside a tag already in the repository:
    /// one is a leading path of the other (`ryupdm/cad/1` and
    /// `ryupdm/cad/1/A`, a root project's part `cad` and a project in
    /// folder `cad/`), which Git's ref store can't hold (#844).
    ReleaseTagClash,
    /// `ryucad review` has no GitHub token, or the service refused the one
    /// it has.
    ReviewUnauthenticated,
    /// The clone has no `origin` remote on GitHub, so `ryucad review`
    /// doesn't know which repository to ask about.
    ReviewNoRemote,
    /// The review service can't be reached (network, DNS, TLS, timeout).
    ReviewUnreachable,
    /// The App isn't installed on the repository, or the repository isn't
    /// in the beta.
    ReviewNotInstalled,
    /// The service has no such pull request, thread or artifact.
    ReviewNotFound,
    /// The token can't read the repository, or can't push to the branch a
    /// merge-in would update.
    ReviewForbidden,
    /// The service hasn't finished the work asked about; try again later.
    ReviewPending,
    /// The PR's head moved since the merge was validated.
    ReviewHeadMoved,
    /// The PR's base moved since the merge was validated; it is being
    /// validated again.
    ReviewBaseMoved,
    /// A fork's PR whose head repository the App isn't installed on.
    ReviewForkNotInstalled,
    /// A job passed one of the service's limits (time, memory, disk, size).
    ReviewLimitExceeded,
    /// A comment named an entity reference the service can't read.
    ReviewReferenceInvalid,
    /// The service failed, or answered with a code this build doesn't know
    /// (in the details as `service_code`).
    ReviewFailed,
    /// A fillet or chamfer whose edges belong to more than one solid: one
    /// feature rounds or bevels one solid.
    TargetsMixed,
    /// An edge a fillet or chamfer rounds or bevels in two of its groups,
    /// listed there or reached along a tangent chain.
    EdgeListedTwice,
    /// The kernel refused a fillet or chamfer: a radius too large, a blend
    /// that runs off a face, a corner or surface it can't build yet. Its
    /// reason and the edges and faces involved are in the details.
    BlendFailed,
    /// A feature of a kind its part doesn't hold: an instance in a part,
    /// or a solid, sketch or blend in an assembly.
    WrongPartKind,
    /// An assembly that places itself, through instances at any depth.
    /// The path is in the details.
    AssemblyCycle,
    /// An instance names a release label its part has no record of.
    LabelNotFound,
    /// An instance names a release that isn't official yet, and whose
    /// proposed record doesn't describe the part's files as they are.
    LabelNotOfficial,
    /// An instance a release can't hold: at `working` inside a part read
    /// at a release label, or (releasing an assembly) at `working`, at a
    /// label that isn't official, or at an obsolete one.
    InstanceNotReleased,
    /// A part inserts, through inserts and instances at any depth, itself
    /// (design 521). The details give `part`, `child` and the `path`.
    InsertCycle,
    /// An insert's source shows no solid: nothing to insert.
    InsertSourceEmpty,
    /// A warning: an insert's source part failed to rebuild, so it
    /// inserts each solid as the source shows it (`failing`: the source's
    /// failed features).
    InsertSourceFailed,
    /// A warning: an insert pinned to a label an obsolete record names.
    InsertObsolete,
    /// A warning: a newer official release of an insert's source exists
    /// than the label it is pinned to (`insert`, `rev`, `newest`).
    InsertBehind,
    /// An insert at `working` in a part being released, or read at a
    /// release label, or at a label that isn't official or is obsolete.
    InsertNotReleased,
    /// A feature names a solid a `delete_body` before it deleted
    /// (`solid`, `by`).
    BodyDeleted,
    /// A move of an instance that is fixed where it is.
    InstanceFixed,
    /// A connector on an entity no frame is defined from: a NURBS or
    /// swept face, an ellipse or a spline edge.
    ConnectorUnsupported,
    /// An assembly whose mates can't all hold. The conflicting mates are
    /// in the details.
    AssemblyUnsolved,
    /// A write that would leave an assembly's mates unable to all hold.
    /// The conflicting mates are in the details.
    AssemblyOverconstrained,
    /// A mate's driven angle or distance outside its own limits: refused
    /// when written, and a `check` finding when a parameter moved it
    /// there. The mate, the value and the bound it passed are in the
    /// details.
    MateOutOfLimits,
    /// An import feature names a file under `imports/` that isn't there.
    ImportFileMissing,
    /// An import feature's file isn't the bytes it was written against:
    /// its BLAKE3 differs from the one the feature holds.
    ImportFileChanged,
    /// A file ryustep refuses as a whole: not STEP, a syntax error, a
    /// schema it doesn't read. ryustep's reason is in the details.
    StepUnreadable,
    /// An import feature names a product its file doesn't have. The
    /// file's products are in the details.
    ImportProductMissing,
    /// An import feature names a body its product doesn't have.
    ImportBodyMissing,
    /// An assembly whose products' shapes are in other files that weren't
    /// found (design 448, plan 24.D): every document that didn't resolve
    /// is in the details (`missing`: file, products, referenced_by,
    /// searched, reason `not_found` or `format`). Nothing was written.
    ImportExternalMissing,
    /// An external file that doesn't say which of its roots a referencing
    /// product is: several roots and none alone has its id or name, or no
    /// root that makes anything. The file, the referencing file, the
    /// product and the roots are in the details.
    ImportExternalAmbiguous,
    /// A body of an imported file that can't be read or healed. Its
    /// reason and the STEP instances involved are in the details.
    ImportFailed,
    /// An export of a part or assembly some feature of which fails, at
    /// any depth, or a flat pattern of a solid one is missing from. The
    /// failing features are in the details.
    ExportFailed,
    /// An export of a body STEP can't describe: a face that can't be cut
    /// open along seams. The face is in the details.
    ExportUnrepresentable,
    /// The review service's beta doesn't take this account or repository.
    ReviewNotInBeta,
    /// The review service refused a request as malformed.
    ReviewInvalidRequest,
    /// The review service can't merge the pull request's base in: it is
    /// closed, holds no project, failed, conflicts (settle it locally) or
    /// is up to date. Its reason is in the details (`service.reason`).
    ReviewMergeUnavailable,
    /// The review service couldn't reach GitHub.
    ReviewGithubUnreachable,
    /// An assembly places a part that has no item number (ryucad); or a
    /// ryuplm BOM line names a child item that can't be found: an error
    /// for this catalogue's, a warning for another catalogue's.
    BomItemMissing,
    /// Two parts of one assembly share an item number.
    BomItemDuplicate,
    /// An assembly gives an item number to a part it no longer places.
    BomItemUnused,
    /// A measure ryukei refuses: an entity it doesn't apply to, geometry
    /// it doesn't cover, or a result it can't certify. The reason
    /// (`not_an_entity`, `unsupported`, `uncertain`) and the entities are
    /// in the details.
    MeasureFailed,
    /// A part or assembly has no named view by that ID (`view.delete`,
    /// `view.rename`, `camera.set` and `render` with `view`); the details
    /// name the part and the views it has.
    ViewNotFound,
    /// An appearance entry naming a solid, face or occurrence the model
    /// no longer has (a doctor warning, and a warning of `appearance.get`):
    /// kept, never moved to another, with `removed_by` where the session
    /// knows what took a face away.
    AppearanceUnresolved,
    /// An assembly has no exploded view by that ID (`explode.delete`,
    /// `explode.show`, `render` with `explode`); the details name the
    /// assembly and the explodes it has.
    ExplodeNotFound,
    /// An explode's step names an instance path the assembly no longer
    /// places (a warning: the step moves the rest).
    ExplodeUnresolved,
    /// An assembly has no motion by that ID (`motion.delete`,
    /// `assembly.sweep` with `motion`); the details name the assembly and
    /// the motions it has.
    MotionNotFound,
    /// A motion's drive names a mate or an instance the assembly doesn't
    /// have, or a mate whose form has no such value: `motion.save`
    /// refuses it, and a saved file that comes to it shows it in
    /// `motion.list`, `doctor` and `check` (a warning there).
    MotionUnresolved,
    /// A mate drive's range goes past that mate's own limits (a warning:
    /// the sweep reports those steps blocked).
    MotionPastLimit,
    /// `check`: a saved motion's sweep is blocked at some step (its
    /// mates can't hold there, or a drive is past a stop).
    MotionBlocked,
    /// `check --interference`: a saved motion makes instances collide
    /// that don't at rest; the first collision, refined.
    MotionInterferes,
    /// A ryueda library alias whose path holds no library project: no
    /// project there, not a library, or outside the repository.
    LibraryMissing,
    /// A ryueda library project that names libraries of its own, or one of
    /// its files that names another library: references stay one step.
    LibraryNested,
    /// A symbol's units: a count under 1, a pin or graphic in a unit the
    /// symbol doesn't have, or a unit with no pins.
    LibraryUnitInvalid,
    /// A symbol pin that can't be: a number that can't name it, a negative
    /// length, an alternate repeated.
    LibraryPinInvalid,
    /// A symbol or footprint graphic that can't be drawn: an arc through
    /// three collinear points, a radius or size that isn't positive, too
    /// few points.
    LibraryGraphicInvalid,
    /// A coordinate or size beyond a metre from a library object's origin.
    LibraryOutOfRange,
    /// A footprint pad that can't be made: a size that isn't positive, a
    /// drill outside its pad, a custom shape that crosses itself.
    LibraryPadInvalid,
    /// A footprint layer ryueda doesn't know.
    LibraryLayerUnknown,
    /// A footprint with no courtyard (a warning).
    LibraryCourtyardMissing,
    /// A footprint names a 3D model under `library/models/` that isn't
    /// there.
    ModelFileMissing,
    /// A model file isn't the bytes the footprint was written against: its
    /// BLAKE3 differs.
    ModelFileChanged,
    /// A model file that isn't a STEP exchange structure. The reason is in
    /// the details.
    ModelUnreadable,
    /// A symbol has no pin of that number.
    PinNotFound,
    /// A library component maps a symbol pin to no pad of a footprint.
    PinWithoutPad,
    /// A numbered pad of a library component's footprint that no pin
    /// maps (a warning).
    PadWithoutPin,
    /// A pad that two pins of a library component map.
    PadMappedTwice,
    /// A ryueda block that contains itself, through instances at some
    /// depth. The chain is in the details.
    BlockCycle,
    /// A block has no port of that ID or name.
    PortNotFound,
    /// A block has no net of that ID or name.
    NetNotFound,
    /// ryueda: net text that names more than one net (a name two nets
    /// share); `nets` lists each with its ID (plan 18.B).
    NetAmbiguous,
    /// ryueda: a bus lists one member twice (plan 18.C).
    BusMemberDuplicate,
    /// ryueda: a bus port mapped to a bus of another width: members match by
    /// position, so the widths must agree (plan 18.C).
    BusWidthMismatch,
    /// ryueda: a bus port no parent maps, outside a root's edge (plan 18.C).
    BusPortUnmapped,
    /// ryueda: a bus member net with no pin in its block and no port (plan 18.C).
    BusMemberUnused,
    /// ryueda: a harness type that can't be read: a cycle, a duplicate member,
    /// a member whose `of` names nothing; `pointer` says where (plan 18.C).
    HarnessInvalid,
    /// ryueda: a harness port mapped to a harness of another type (plan 18.C).
    HarnessTypeMismatch,
    /// ryueda: a harness type's leaf member bound to no net of its block (plan 18.C).
    HarnessMemberMissing,
    /// ryueda: a harness binding naming no member of its type (plan 18.C).
    HarnessMemberExtra,
    /// ryueda: a harness port no parent maps, outside a root's edge (plan 18.C).
    HarnessPortUnmapped,
    /// ryueda's schematic lint: a harness's members drawn as separate nets
    /// where a harness line could carry them (plan 18.C).
    SchHarnessUnbundled,
    /// Two nets, or a net and a port, of one block share a name, or a
    /// block's net takes a rail's name.
    NetNameDuplicate,
    /// A net that pins or instances still name can't be deleted.
    NetHasPins,
    /// ERC: two pins on one net whose types conflict by the pin-type
    /// matrix (an output with an output, a power output with an output).
    PinConflict,
    /// ERC: a net with power inputs and nothing to drive them: no power
    /// output, no rail, no power port.
    PowerUndriven,
    /// ERC: a component pin on no net and not marked not connected.
    PinUnconnected,
    /// ERC: a pin of type `no_connect` that is on a net.
    NcConnected,
    /// ERC: a net with one pin.
    NetSinglePin,
    /// ERC: a net of input pins only.
    InputUndriven,
    /// ERC: two component occurrences with one reference designator.
    RefdesDuplicate,
    /// ERC: a component with no reference designator.
    RefdesMissing,
    /// ERC: a component with no footprint to take: its library component
    /// has none, or not the one it names.
    FootprintMissing,
    /// ERC: a differential pair whose nets don't name each other, or
    /// whose polarities match.
    PairUnmatched,
    /// ERC: nets joined through a port or a rail with different voltages.
    IntentConflict,
    /// ERC: a library object a design places that fails its own checks.
    LibraryFault,
    /// ERC: a waiver in `erc.json` whose finding is gone (a warning).
    WaiverUnused,
    /// A KiCad file, or an item in one, that ryueda can't read: an
    /// s-expression that doesn't parse (line and column in the details),
    /// or a symbol or footprint that can't be what ryueda holds.
    KicadUnreadable,
    /// A KiCad file in a legacy format (`.lib`, `.dcm`, a KiCad 5
    /// `module`): open and save it in KiCad 6 or later first.
    KicadLegacyUnsupported,
    /// Import: fields of a KiCad file ryueda has no place for, named once
    /// per file (a warning).
    ImportIgnored,
    /// Import: numbers finer than a nanometre or a millidegree, rounded
    /// half to even (a warning naming them as written).
    ImportRounded,
    /// Import: a KiCad power symbol, skipped: a rail is a net with intent,
    /// not a component (a warning).
    ImportPowerSkipped,
    /// Import: a symbol's De Morgan body style, dropped (a warning).
    ImportDemorganDropped,
    /// Import: a KiCad layer with no ryueda equivalent; what is on it is
    /// left out (a warning).
    ImportLayerUnmapped,
    /// Import: a 3D model that isn't STEP and has no STEP file beside it,
    /// left out (a warning).
    ImportModelSkipped,
    /// Import: a footprint a symbol names, or a model a footprint names,
    /// that isn't where the import was told to look (a warning).
    ImportUnresolved,
    /// Import (a warning): a footprint the import brings under a library
    /// footprint's ID, with other geometry, while components the import
    /// doesn't write use the library's: that one is kept, the new one
    /// imported beside it (`footprint`, `kept_as`, `components`;
    /// ryueda-release 3p2.D, #1737).
    ImportFootprintKept,
    /// Import: a KiCad file in a format newer than KiCad 10's, read as far
    /// as ryueda knows it (a warning).
    ImportVersionNewer,
    /// Import: an import of that name is already recorded (`import
    /// forget` it, or update it).
    ImportExists,
    /// Import: no import of that name is recorded.
    ImportNotFound,
    /// Import: an ID an imported object derives is held by an object not
    /// of this import.
    ImportIdTaken,
    /// Import: a source the design import doesn't read (yet), named.
    ImportUnsupported,
    /// Import: a source object ryueda has no place for, left out (a
    /// warning).
    ImportDropped,
    /// Import: a source rule whose condition or constraint ryueda's rule
    /// set can't say, left out (a warning).
    ImportRuleDropped,
    /// Import: how a board's vias in pads are judged: the via-in-pad rule
    /// its source said, or the vias already in pads waived where the
    /// source's DRC never judged them (a warning; ryueda 23.C, #1709).
    ImportViaInPad,
    /// Import: the board has blind or buried vias, so its preset was made
    /// one that offers them (a warning: the fabricator must; #2394).
    ImportBlindVias,
    /// Import: an embedded symbol or footprint that differs from the one
    /// the library holds under its name, imported under its own ID (a
    /// warning).
    ImportSymbolDiffers,
    /// Import: a simulation model or field, kept nowhere until ryueda
    /// holds simulation data (a warning).
    ImportSimModelDropped,
    /// Import: a part whose source place breaks a hard rule of the
    /// schematic, placed by the engine instead (a warning).
    ImportPartMoved,
    /// Import: a component whose footprint nothing imported or held has
    /// (a warning).
    ImportFootprintMissing,
    /// Import: a hidden power pin joined to the rail its name gives, as
    /// KiCad joins it (a warning).
    ImportImplicitPower,
    /// Import: a name changed to be one ryueda takes (a warning).
    ImportRenamed,
    /// Import: a board with inner layers and no stackup, given an even
    /// one (a warning).
    ImportStackupGuessed,
    /// Import: `import check` found pins on another net than the source
    /// puts them on.
    ImportNetlistDiffers,
    /// Import: a source file ryueda can't read: not the container its
    /// extension says, a broken chain, a record running past its stream,
    /// or text that doesn't decode (details `path`, `stream`, `offset`,
    /// `reason`).
    ImportUnreadable,
    /// Import: text outside ASCII read as Windows-1252, the file saying no
    /// code page (a warning).
    ImportCodepageAssumed,
    /// Import: connectivity the source's own rules don't decide: a
    /// connection point exactly between two grid places, or a placement
    /// the source joins twice (details `source`, `item`, `reason`).
    ImportConnectionAmbiguous,
    /// Import: an Altium project with Automatic net scope whose top
    /// sheets would resolve it differently (one has sheet entries,
    /// another none); the project's first sheet decides (a warning;
    /// details `source`, `item`, `tops`, `resolved`; ryueda 22.B, #1396).
    ImportScopeAmbiguous,
    /// Import: a copper shape taken as a pour of its net (a note; details
    /// `source`, `item`, `net`, `layer`).
    ImportShapeAsPour,
    /// Import: IPC-2581 copper that is neither a pad, a track, a via nor a
    /// pour (a teardrop, text on copper, thieving, a slot), left out and
    /// counted (a warning; details `source`, `item`, `layer`, `reason`,
    /// `count`).
    ImportFeatureDropped,
    /// Import: IPC-2581 vias the file leaves on no net, each given the one
    /// net whose copper (a pad, a track or an area) touches its pad (a
    /// note; details `source`, `item`, `count`; ryueda-release 4, #1520).
    ImportViaNetInferred,
    /// Import: an EDIF design and its IPC-2581 board disagree: a part with
    /// no component of its designator, or a component with no part (a
    /// warning; details `source`, `item`, `side`: `design` or `board`).
    ImportJoinMissing,
    /// A warning: a daemon can't watch its project folder for file events
    /// (a filesystem without them, a watch limit reached), so it checks
    /// every file on every request. Why is in the details.
    WatchUnavailable,
    /// A warning: what a daemon must hold in memory (the bodies its
    /// assemblies show, and display meshes) is more than
    /// `session.max_memory`, so it holds more than its budget.
    MemoryBudgetTooSmall,
    /// An export to a mesh format of a body with faces ryukei can't mesh
    /// to the export's chord and angle. The faces, by reference, and
    /// ryukei's fault for each are in the details.
    ExportMeshFaults,
    /// An export to a mesh format of a body whose mesh would pass
    /// ryukei's triangle budget at the export's chord and angle. The
    /// body and the estimate are in the details.
    ExportTooLarge,
    /// ryudfm: not an ODB++ job: no `matrix/matrix` at the root or under
    /// one top folder, or not a folder, tar, gzipped tar or zip.
    NotABoard,
    /// ryudfm: the job's matrix, `misc/info` or board step couldn't be
    /// read (the file inside the job, line and column in the details).
    OdbUnreadable,
    /// ryudfm: `misc/info` names an ODB++ version other than 7.0, 8.0 or
    /// 8.1.
    OdbVersionUnsupported,
    /// ryudfm: more than one step, or none, could be the board: name one
    /// with `--step` (the candidates in `steps`).
    OdbStepAmbiguous,
    /// ryudfm: the step asked for isn't in the job (its steps in
    /// `steps`).
    OdbStepNotFound,
    /// ryudfm: an archive entry with an absolute path, `..`, a link or a
    /// device, or an archive past a million entries or 8 GiB unpacked.
    ArchiveUnsafe,
    /// ryudfm: a board whose input isn't in the project.
    BoardInputMissing,
    /// ryudfm: a board whose input's BLAKE3 isn't the one `board.json`
    /// names (`expected` and `found`).
    BoardInputChanged,
    /// ryudfm fault: a layer's features file that doesn't parse; the layer
    /// is read with no features.
    OdbLayerUnreadable,
    /// ryudfm fault: a symbol name neither standard nor a user symbol;
    /// the features using it have no shape.
    OdbSymbolUnknown,
    /// ryudfm fault: user symbols that use themselves.
    OdbSymbolCycle,
    /// ryudfm fault: a components file, or a component in it, that
    /// doesn't read.
    OdbComponentInvalid,
    /// ryudfm fault: an `eda/data` file, or a record in it, that doesn't
    /// read.
    OdbEdaInvalid,
    /// ryudfm fault: any other file of a job that doesn't read (a step
    /// header, profile, attribute list, tools file, netlist, font, stackup
    /// or user symbol).
    OdbFileInvalid,
    /// ryudfm: a record kind, file or attribute the reader doesn't take,
    /// left out (a warning).
    OdbIgnored,
    /// ryudfm: numbers finer than a nanometre, rounded half to even (a
    /// warning with the count and the largest change).
    OdbRounded,
    /// ryudfm: an arc whose written end is more than 1 µm off its circle
    /// (a warning).
    OdbArcInconsistent,
    /// ryudfm: characters a text's font lacks, left as gaps (a warning).
    OdbFontMissingChar,
    /// ryudfm: dynamic text (`$$DATE`), kept as written (a warning).
    OdbTextDynamic,
    /// ryudfm: barcodes, kept and left out of shapes (a warning).
    OdbBarcodeSkipped,
    /// ryudfm: no `misc/info`, or one lacking fields: read as ODB++ 7.0 (a
    /// warning).
    OdbInfoMissing,
    /// ryudfm finding (an error): a net of the netlist whose points lie on
    /// two or more islands of copper (each island with its points in the
    /// details).
    NetOpen,
    /// ryudfm finding (an error): an island of copper holding points of two
    /// or more nets (each net with its points, and the touching items whose
    /// claimed nets differ, in the details).
    NetShort,
    /// ryudfm finding (a warning): a netlist point on no copper, or one the
    /// bounds can't place (`uncertain`).
    NetlistPointOffCopper,
    /// ryudfm finding (a warning): items claiming a net none of their
    /// island's points carry, while those points agree.
    NetClaimMismatch,
    /// ryudfm finding (a warning): the job has no CAD netlist, so its
    /// components' pins are the netlist compared.
    NetlistFromPins,
    /// ryudfm finding (a warning): no CAD netlist and no pins with nets: no
    /// open or short is judged.
    NetlistMissing,
    /// ryudfm finding (a warning): copper or drill features with no shape,
    /// left out of the copper, so any open or short near them is in doubt.
    CopperIncomplete,
    /// ryudfm finding (a warning): two pieces of copper the flattening's
    /// bounds can't say touch or not, kept apart.
    CopperContactUncertain,
    /// The remote cache didn't answer, or answered with a server error: a
    /// warning (the local cache serves alone, and the remote is tried again
    /// after a while), or the error of `cache push`.
    CacheRemoteUnreachable,
    /// The remote cache refused the token (401), or a read token may not
    /// write (403): a warning, or the error of `cache push`.
    CacheRemoteRefused,
    /// A note: an entry from the remote cache failed its header, hash or
    /// decoding and was dropped, never used.
    CacheEntryBad,
    /// A path that isn't a worktree of the project's repository holding
    /// the project.
    WorktreeNotFound,
    /// `worktree remove` of a worktree with changes Git would lose,
    /// without `--force`.
    WorktreeDirty,
    /// `branch.switch` while project files differ from `HEAD`, staged or
    /// not (design 447): the files are in the details (`files`). ryucad
    /// never stages, commits or stashes; the person or agent does, in Git.
    CheckoutDirty,
    /// `branch.switch` to a branch another worktree has checked out: the
    /// `branch` and that worktree's project folder (`worktree`) are in
    /// the details.
    BranchInWorktree,
    /// `branch.switch` while Git is in a merge, cherry-pick, revert or
    /// rebase step: the `step`, as `merge.status` names it.
    MergeInProgress,
    /// A Git command ryucad ran to write the working tree failed (`git
    /// switch`): what it ran (`git`) and what Git said (`stderr`) are in
    /// the details.
    GitFailed,
    /// A dependency in `ryucad.json` with a bad name, URL or path.
    DependencyInvalid,
    /// An instance naming a project that is neither a dependency nor one
    /// the lock reaches through one.
    DependencyMissing,
    /// What a dependency's label needs isn't in the machine's dependency
    /// cache: run `ryucad deps fetch` (the dependency and its URL in the
    /// details).
    DependencyNotFetched,
    /// Fetching a dependency failed (its URL and Git's reason in the
    /// details; credentials are never shown).
    DependencyFetchFailed,
    /// A warning: a dependency's or library's address, in a committed
    /// file, holds a password, or a user name that may be a token (#2687).
    DependencyUrlCredential,
    /// A dependency's folder holds no project, or one with another ID, or
    /// a record there names another project.
    DependencyProjectMismatch,
    /// A dependency's release branch no longer makes a locked label
    /// official at its locked commit: its history was rewritten.
    DependencyRewritten,
    /// A foreign label the working files reach that the lock lacks.
    DependencyUnlocked,
    /// An instance of another project's part at `working`: only official
    /// labels may be placed from other projects.
    InstanceForeignWorking,
    /// A warning: an instance at a label older than its part's latest
    /// official, non-obsolete one.
    InstanceOutdated,
    /// `ryucad.lock` that doesn't read.
    LockInvalid,
    /// A warning: a lock entry nothing the working files place reaches.
    LockUnused,
    /// A dependency with the project's own ID, or one project ID listed
    /// under two names.
    ProjectIdDuplicate,
    /// ryueda: a block's layout no longer matches its connectivity (a
    /// file edited by hand, a checkout): laid out again in memory, written
    /// only by `layout` (a warning).
    LayoutStale,
    /// ryueda: a layout file that doesn't read, or breaks a hard rule:
    /// laid out again in memory, never trusted.
    LayoutInvalid,
    /// ryueda: an instruction whose result would break a hard rule of
    /// readability; the rule is in the details.
    LayoutRule,
    /// ryueda: a sheet with no room for what was asked of it; the item
    /// goes on a new sheet meanwhile, and the details list fixes.
    SheetFull,
    /// ryueda: instructions that can't hold together, naming each other.
    InstructionConflict,
    /// ryueda: an instruction whose subject is gone, kept until released
    /// (a warning).
    InstructionUnresolved,
    /// ryueda: a reference designator format that doesn't parse, or does
    /// arithmetic on a property that isn't an integer.
    RefdesFormatInvalid,
    /// ryueda's schematic lint (warnings): wires that cross.
    SchCrossings,
    /// Wires with more bends than they need.
    SchBends,
    /// A wire longer than a sheet's lint threshold.
    SchLongWire,
    /// A pair of labels a short wire would replace.
    SchLabelWhereWire,
    /// ryueda's schematic lint: two labels of one net closer than the
    /// local reach on one wire (plan 18.B).
    SchLabelCrowded,
    /// A wire long or crowded enough that labels would read better.
    SchWireWhereLabel,
    /// A sheet holding more ink than its area reads well with.
    SchDensity,
    /// A signal running right to left with no instruction saying so.
    SchFlowReversed,
    /// A symbol whose pins aren't on the 50 mil grid relative to each
    /// other.
    SchPinOffGrid,
    /// An idiom drawn apart from its canonical shape.
    SchIdiomMissed,
    /// The project has no ID yet (no PDM write has given it one), so
    /// nothing can depend on it or be forked from it.
    ProjectIdMissing,
    /// A long request stopped at a boundary by `request.cancel` or the
    /// CLI's Ctrl+C, with `done` and `total`.
    Cancelled,
    /// `approvals` in `ryupdm.json` that breaks its rules: a rule without
    /// parts, a count past its reviewers, a login GitHub wouldn't take, a
    /// team (teams come later), or a key whose ID isn't its hash.
    ApprovalRuleInvalid,
    /// A part parameter named as a project parameter is: refused when
    /// written, and when a file has one anyway (a merge, an edit by hand)
    /// it and what reads it fail with this, and doctor reports it.
    ParameterShadows,
    /// A warning: parameters nothing reads (design 447), once for the
    /// project's (`scope: project`) and once per part (`part`), with
    /// `parameters: [{name, read_by, error?}]`: `read_by` the unused
    /// parameters that name it, `error` where it doesn't evaluate either.
    ParameterUnused,
    /// A datum its references can't define: collinear points, parallel
    /// planes for an axis, a point on the axis it would turn about, an
    /// axis not parallel to the plane it turns, an axis with no length.
    DatumDegenerate,
    /// A datum point where what it intersects doesn't meet: the two
    /// references are in the details.
    DatumNoIntersection,
    /// A datum point where what it intersects meets more than once: how
    /// often is `count` in the details.
    DatumAmbiguous,
    /// An imported body that would take more than `heal.budget` work
    /// units to heal: it fails alone (the import goes on with the
    /// others), with its STEP instances and the units spent in the
    /// details. Raise `heal.budget` to heal it.
    ImportBudgetExceeded,
    /// A path whose segments don't meet end to end: the two segments and
    /// the gap between their nearest ends are in the details.
    PathDisconnected,
    /// A path whose segments meet at an angle: the two segments and the
    /// angle are in the details (sweeps need tangent joints).
    PathNotTangent,
    /// A path naming one curve twice, directly or through a tangent
    /// chain.
    PathSegmentTwice,
    /// A path's propagated edge whose tangent chain forks.
    PathBranches,
    /// A path the kernel's path checks refuse otherwise: a segment too
    /// short, a whole closed curve among others.
    PathInvalid,
    /// A helix its numbers can't make: a radius that reaches zero, a
    /// pitch or height that isn't positive, too many turns; the field is
    /// in the details.
    HelixInvalid,
    /// ryueda: two sides of a merge changed one area of a block's layout
    /// differently; each conflict's sheets, areas and keys are in the
    /// details, and its repairs (ours, theirs, laid out again).
    LayoutConflict,
    /// ryueda lint: a supply port not pointing up, or ground not pointing
    /// down.
    SchPowerSideways,
    SchGroundSideways,
    /// ryueda lint: a net label or a port reading up or down the page.
    SchLabelVertical,
    /// ryueda lint: a wire stepping aside and going on the way it went.
    SchJog,
    /// ryueda lint: a bypass capacitor not wired on the line from the pin
    /// it serves.
    SchBypassApart,
    /// ryueda lint: a pin's name running past its part's body, or into
    /// another pin's name.
    SchPinNameOutside,
    /// ryueda lint: a port's flag whose wire turns on its way to the pin
    /// it meets.
    SchPortBent,
    /// ryueda lint: a part joined to nothing by a wire, its nets on its
    /// sheet all labels, though one of them has another pin there.
    SchFloating,
    /// ryueda lint: a resistor drawn in the style the project doesn't
    /// prefer (`prefer.resistor` in `lint.json`).
    SchResistorStyle,
    /// ryueda lint: a part in line with no other part on its sheet.
    SchOutOfLine,
    /// ryueda lint: like parts sharing their nets not in one row or column.
    SchBankNotInRow,
    /// ryueda lint: a recognised circuit (a buck converter, an op-amp
    /// stage) drawn out of its standard shape.
    SchTopology,
    /// ryueda lint: a two-pin part standing with its ground end up or its
    /// supply end down.
    SchPartFlipped,
    /// ryueda lint: a wire running round its own part's body to reach it.
    SchWireWraps,
    /// A sweep along a path the kernel refuses: `reason` (its refusal in
    /// snake case: `profile_along_path`, `path_too_curved`,
    /// `frame_undefined`, `not_closing`, `bad_scale`,
    /// `self_intersecting`, `uncertain`), and what it names in ryucad's
    /// terms (`path_segment`, `faces`, `entities`) are in the details.
    SweepFailed,
    /// A loft the kernel refuses, or one whose sections ryucad can't
    /// match: `reason` (`too_few_sections`, `loop_mismatch`,
    /// `segment_count_mismatch`, `bad_section`, `bad_tangent`,
    /// `bad_weights`, `self_intersecting`, `uncertain`), the `section` it
    /// names and what it names in ryucad's terms (`entities`, `faces`)
    /// are in the details.
    LoftFailed,
    /// The kernel refused a shell: a thickness it can't take, a face whose
    /// offset folds, an edge that would vanish, a corner it can't build
    /// yet, or the shell's boolean. Its `reason`, which call refused
    /// (`kernel`: `offset` or `boolean`) and the faces, edges and vertices
    /// it names (`entities`) are in the details.
    ShellFailed,
    /// The kernel refused an offset; its details as `shell_failed`'s.
    OffsetFailed,
    /// The kernel refused a mirror's copy: the reflection leaves the
    /// ±500 m size box. Its `reason` (`outside_size_box`) and the solid
    /// mirrored (`solid`) are in the details. A combined copy's boolean
    /// refuses as `boolean_failed`.
    MirrorFailed,
    /// The kernel refused a face tweak (`move_face`, `replace_face`, and
    /// from ryucad 17.B `draft`): its `reason` (the refusal's variant in
    /// snake case, an unsupported one's `case`), `kernel` (`tweak`), the
    /// kernel's text (`refusal`), the faces, edges and vertices it names
    /// (`entities`, each with its `role`) and, where there is a known way
    /// out, a `hint` are in the details.
    TweakFailed,
    /// A direct edit (ryucad 22: a `delete_face`, or a face tweak with
    /// `topology: change` or `blends: rebuild`) didn't finish within the
    /// `edit.budget` preference's work units: the `feature`, what it had
    /// `spent` and the `budget` are in the details, with a `hint`. Units
    /// are the same on every machine, so it is kept as any refusal is.
    EditBudgetExceeded,
    /// ryueda: an instruction naming a region (`region:<id>`) the layout
    /// no longer has, kept until released (a warning).
    RegionUnresolved,
    /// ryueda: paper fit grew a sheet one size to hold an edit; the sheet
    /// and both sizes are in the details (a warning).
    SheetResized,
    /// ryueda lint: a sheet on paper larger than what holds it, or too
    /// empty for its paper.
    SchPaperFit,
    /// ryueda lint: one function's parts (a recognised circuit, an IC's
    /// satellites, a connector's breakout) in more than one region.
    SchFunctionSplit,
    /// ryueda lint: a region with no title of its own (`Misc`).
    SchRegionUntitled,
    /// A feature was given a sheet where it needs a solid, or a solid
    /// where it needs a sheet (ryucad 18). The details name the
    /// `feature`, the `role` it was given in (`targets`, `tools`,
    /// `solid`, `target`), the body (`solid`, by founder), what it
    /// `wanted` and what it `got` (`solid`, `sheet` or `mixed`).
    WrongBodyKind,
    /// ryueda: a library component's parameter in the part vocabulary
    /// whose value doesn't read as its name's type (`capacitance` that
    /// isn't a capacitance): a warning on the component, with its pointer,
    /// and in ERC once per placed library component. In a search
    /// condition the value is `invalid_quantity` instead.
    ParameterInvalid,
    /// ryueda ERC: a placed component whose library component has no
    /// maker part number (a warning).
    PartUnidentified,
    /// ryueda ERC: a maker part number with no supplier offer, on a
    /// library component's first choice or an alternate (a warning).
    PartUnsourced,
    /// ryueda: a source of part data didn't answer (a connection refused,
    /// a call quiet for 60 s, a server error). Not the agent's fault.
    PartsSourceUnreachable,
    /// ryueda: a source answered what ryueda can't take: an answer shape
    /// it doesn't read (`field` names what), a format it doesn't know (a
    /// catalogue's `version`), or refused keys.
    PartsSourceRefused,
    /// ryueda: no source has the part asked for (`parts show`,
    /// `libcomp create --from`).
    PartsNotFound,
    /// ryueda: a catalogue this machine holds is older than
    /// `parts.max_age`, or missing (`reason`): a warning.
    PartsCacheStale,
    /// ryueda supply: a supplier's record of an offer names another maker
    /// part number than the library component (a warning).
    PartsMismatch,
    /// ryueda supply: fewer in stock than the build takes, at every
    /// offer's source with data (a warning).
    PartOutOfStock,
    /// ryueda supply: an assembly house's Extended part, with that house
    /// the project's assembly house (a warning).
    PartExtended,
    /// ryueda supply: no source holds a record of any of a placed part's
    /// offers (a warning).
    PartNoData,
    /// ryueda: a live source's rate limit is spent (`limit`: `minute` or
    /// `day` as ryueda counts them, `source` where the source said so);
    /// the details say when to try again (`retry_after_s`, `retry_at`).
    /// Not the agent's fault.
    PartsRateLimited,
    /// ryueda supply: a placed part a source says is not recommended for
    /// new designs, at last time buy, or obsolete (a warning).
    PartLifecycle,
    /// ryueda: a record's package maps to several KiCad footprints and
    /// none was chosen (`candidates`; `libcomp create --from … --footprint
    /// kicad:<lib>:<name>` picks one).
    PartsFootprintAmbiguous,
    /// ryueda: a record's package maps to no KiCad footprint (`package`).
    PartsPackageUnmapped,
    /// ryueda: a pin table that doesn't read: a number twice, an unknown
    /// type or side, a unit on some pins only (`pointer`).
    SymbolPinsInvalid,
    /// ryueda: no KiCad library on this machine: no install found and
    /// none synced (`command`: `ryueda parts sync kicad`).
    KicadLibraryMissing,
    /// The kernel refused a sheet metal feature: a body that isn't sheet
    /// metal (recognition's refusal), or an edge flange it can't make.
    /// Its `reason` (the kernel's refusal in snake case), the kernel's
    /// text (`kernel`), the faces, edges, vertices and bends it names
    /// (`entities`) and, where an agent can fix it, a `hint` are in the
    /// details. A flange's boolean refuses as `boolean_failed`.
    SheetMetalFailed,
    /// The kernel refused a fill (ryucad 18): its `reason` (`too_few_sides`,
    /// `not_laminar`, `not_closed` with `gap_m`, `degenerate`,
    /// `angle_too_large` with `angle_deg`, `uncertain`), `kernel` (its
    /// text) and the side it names (`side`: its index in the file,
    /// `piece` within a curve of several, and `source`, as text).
    FillFailed,
    /// The kernel refused an extract: `reason` `no_faces` or
    /// `non_manifold_vertex` (with the vertex's reference).
    ExtractFailed,
    /// A sew left several pieces (`reason: pieces`, each piece's sheets and
    /// laminar edges), left a body open where a solid was asked for
    /// (`reason: open`, its laminar edges), or the kernel refused it
    /// (`reason` the healing refusal in snake case).
    SewFailed,
    /// The kernel refused a thicken: `reason` (the `OffsetError` variant
    /// in snake case, an unsupported one's `case`), `kernel`, `refusal`
    /// and `entities`, as `offset_failed` gives them.
    ThickenFailed,
    /// No annotation by that ID in `annotations/`; the details name the
    /// ID asked for.
    AnnotationNotFound,
    /// An annotation's proposed change no longer applies: a file it
    /// touches isn't the bytes it saw. The details list each file
    /// (`files`: `{path, base, now}`, BLAKE3s or null). Also a warning of
    /// any answer read from a stale `annotation:<id>` revision.
    AnnotationStale,
    /// An annotation someone else has claimed (or, for `edit` and
    /// `delete`, that its author can no longer change): the details name
    /// who (`claimed_by`) and the annotation.
    AnnotationClaimed,
    /// No saved measurement by that ID in `measures/` (ryucad 35.E); the
    /// details name the ID asked for (`measure`).
    MeasureNotFound,
    /// A saved measurement given as an uncertainty mark's evidence that
    /// doesn't pass now (ryucad 35.F): the details name it (`measure`),
    /// its `value`, its `range` and its `status` (`fail`, `failed`,
    /// `measured` without a range, `outdated`).
    MeasureCheckFailed,
    /// A human participant's request its mode doesn't allow: writing the
    /// model outside Direct edit, or annotating in View. The details give
    /// the participant, its `mode` and the mode the request `needs`.
    ParticipantMode,
    /// A feature that would change a reference import's body (a join,
    /// cut or intersect targeting it, a boolean, fillet, chamfer, shell,
    /// offset, split, hole, pattern or mirror acting on it): references
    /// are shown and read, never modelled on. The details carry `feature`,
    /// `solid`, `role` and `hint` (`ryucad import convert <part>/<feature>`).
    ReferenceBody,
    /// Mass of a reference whose shells don't close (laminar edges), or
    /// whose mesh doesn't (faces the mesher left out).
    ReferenceNotSolid,
    /// A warning: faces of a reference the mesher left out (they draw as
    /// holes), by entity reference and STEP instance.
    ReferenceFacesUnmeshed,
    /// A warning: faces of a file a reference couldn't lay out even alone,
    /// left out, by import name and STEP instance.
    ReferenceFacesDropped,
    /// A warning: faces of a piece the layout refused, each laid out as a
    /// lone sheet.
    ReferenceFacesSplit,
    /// A warning: faces whose loops or orientation couldn't be settled,
    /// kept as the file has them.
    ReferenceUnoriented,
    /// A warning: a USD export wrote a reference as meshes alone (a
    /// reference has no BrepArray).
    ExportReferenceMeshOnly,
    /// A warning: a parting-line draft's face whose certified angle from
    /// its pull lies more than a millidegree from the angle asked, or
    /// spreads wider than that (a parting line climbing along the pull
    /// holds the angle in the section square to it instead). The face,
    /// both angles and the angle asked are in the details.
    DraftAngleVaries,
    /// A warning: a cosmetic thread on a face whose diameter isn't the
    /// thread's (an external thread's major diameter, an internal one's
    /// minor or tap drill) within its class's limits widened by 0.1 mm;
    /// the face, its diameter and the range are in the details.
    ThreadSizeMismatch,
    /// A hole's place isn't on the face it names, or on any face of the
    /// hole's targets, or (from two edges) lies outside the face: the
    /// place, and its distance from the face when there is one
    /// (`distance_m`), are in the details (ryucad 28.C).
    HolePlaceOffFace,
    /// A hole's place lies on several faces of its targets and names
    /// none: the faces it lies on are in the details (`faces`).
    HolePlaceAmbiguous,
    /// A warning: a USD export wrote a sheet as its mesh alone, the
    /// BrepArray writer having refused it (`solid`, `face`, `reason`;
    /// until ryucad 24.E every sheet was written so).
    ExportSheetBrepSkipped,
    /// No drawing of that ID in the part (design 417); the details name
    /// the part and the drawings it has (`drawings`).
    DrawingNotFound,
    /// No board document of that ID on the board (ryueda 20.D, design
    /// 1357): the details name the board, the document asked for and the
    /// documents it has.
    BoardDocumentNotFound,
    /// A view the kernel couldn't project (`ViewError::Uncertain` at a
    /// face, an edge whose image couldn't be found): its `reason`, the
    /// kernel's text (`kernel`) and the faces it names as references
    /// (`faces`). The sheet still builds, the view's frame crossed out.
    DrawingViewFailed,
    /// A warning: pieces of a view whose visibility couldn't be certified,
    /// drawn visible; the details count them (`pieces`) and name their
    /// edges and faces (`sources`).
    DrawingViewUncertain,
    /// A drawing's reference whose entity is gone: `role`, `reference`,
    /// and `was`, `removed_by` and `candidates` as references give them.
    DrawingReferenceUnresolved,
    /// A drawing's reference whose entity is no longer in its view
    /// (hidden, or behind a section's cut).
    DrawingReferenceNotShown,
    /// A sheet's template that is neither built in nor in `templates/`;
    /// the details name it (`template`).
    TemplateNotFound,
    /// Drawing lint (ryueda 20.E, design 1357; ryucad's codes of the same
    /// name): two views' boxes overlap on a sheet.
    DwgViewOverlap,
    /// Drawing lint: something drawn past its sheet's drawing area or into
    /// its title block.
    DwgOutside,
    /// Drawing lint: two annotations' texts or tables overlap.
    DwgTextOverlap,
    /// Drawing lint: two dimensions' lines cross.
    DwgDimensionCrossing,
    /// Board drawing lint: a fabrication document whose outline has no
    /// overall dimension in x, or in y.
    DwgOverallUndimensioned,
    /// Board drawing lint: a fabrication document of a drilled board with
    /// no drill table.
    DwgDrillTableMissing,
    /// Board drawing lint: a fabrication document of a board with more
    /// than two layers and no stackup table.
    DwgStackupMissing,
    /// Board drawing lint: an assembly document of a board with parts on
    /// the bottom and no bottom view.
    DwgBottomViewMissing,
    /// Board drawing lint: an assembly document with no BOM table.
    DwgBomMissing,
    /// Board drawing lint: an assembly document whose BOM table has parts
    /// with no part number.
    DwgPartNumberMissing,
    /// Board drawing lint: a note's `{field}` the document doesn't fill.
    DwgFieldMissing,
    /// Board lint (ryueda 16.H, a warning): A decoupling capacitor's loop to the pin it serves past its lint limit.
    PcbDecapFar,
    /// Board lint (ryueda 16.H, a warning): A schematic idiom's part (a pull, a crystal's load capacitor, a series termination) far from the pad it serves.
    PcbIdiomApart,
    /// Board lint (ryueda 16.H, a warning): A passive in a row turned unlike the row's most common rotation.
    PcbRotationMixed,
    /// Board lint (ryueda 16.H, a warning): A part whose pin 1 or polarity pad lies in another quadrant than most parts of its footprint and side.
    PcbPin1Inconsistent,
    /// Board lint (ryueda 16.H, a warning): A placement off the placement grid.
    PcbOffGrid,
    /// Board lint (ryueda 16.H, a warning): A row's part off the row's line by more than the placement grid.
    PcbOutOfLine,
    /// Board lint (ryueda 16.H, a warning): A connector away from the board's edge, or facing in.
    PcbConnectorInward,
    /// Board lint (ryueda 16.H, a warning): A 5 mm cell whose courtyard share is past its limit.
    PcbCrowded,
    /// Board lint (ryueda 16.H, a warning): Another part's courtyard close to a footprint's access keepout.
    PcbAccessBlocked,
    /// Board lint (ryueda 16.H, a warning): A routed connection much longer than the direct distance between its pads.
    PcbDetour,
    /// Board lint (ryueda 16.H, a warning): A track run with more turns than its lint limit.
    PcbBends,
    /// Board lint (ryueda 16.H, a warning): Two opposite turns joined by a short segment: a dogleg.
    PcbJog,
    /// Board lint (ryueda 16.H, a warning): A track turning by a right angle.
    PcbRightAngle,
    /// Board lint (ryueda 16.H, a warning): A track entering an SMD pad off its axis where the entry rule allows it.
    PcbOffaxisEntry,
    /// Board lint (ryueda 16.K, a warning): A via near a surface pad of its own net, where DRC's rules let it be.
    PcbViaNearPad,
    /// Board lint (ryueda 16.H, a warning): A track under a part, from DRC's `drc_under_part`, priced.
    PcbUnderPart,
    /// Board lint (ryueda 16.H, a warning): A net with more vias than its lint limit per connection.
    PcbViasPerNet,
    /// Board lint (ryueda 16.H, a warning): A track crossing a split in its reference, from DRC's `drc_reference_split`, priced.
    PcbSplitCrossing,
    /// Board lint (ryueda 16.H, a warning): A track with no reference plane under it: DRC's `drc_reference_void`, priced, or an outer-layer run over a bare adjacent layer.
    PcbUnreferenced,
    /// Board lint (ryueda 16.H, a warning): A rail's track narrower than IPC-2221's width for the rail's current, with lint's margin.
    PcbWidthForCurrent,
    /// Board lint (ryueda 16.H, a warning): A pour whose fill breaks into pieces or narrows to necks.
    PcbPlaneFragmented,
    /// Board lint (ryueda 16.H, a warning): A pour whose voids take a large share of its drawn area.
    PcbSwissCheese,
    /// Board lint (ryueda 16.H, a warning): Two layers symmetric about the stack's middle with very different copper areas.
    PcbCopperImbalance,
    /// Board lint (ryueda 16.H, a warning): A fast net's layer change with no ground via near, or a ground pour's edge unstitched.
    PcbStitchingSparse,
    /// Board lint (ryueda 16.H, a warning): A designator far from its part's courtyard.
    PcbDesignatorFar,
    /// Board lint (ryueda 16.H, a warning): A designator whose size differs from its side's most common one.
    PcbDesignatorStyle,
    /// Board lint (ryueda 16.H, a warning): A polarised part whose footprint marks no pin 1 or polarity on silk or fab.
    PcbPolarityMarkMissing,
    /// Board lint (ryueda 16.H, a warning): No board name or revision text on silk.
    PcbBoardTextMissing,
    /// `packages.formats` in `ryupdm.json` naming a format a package can't
    /// hold (design 436): the name and its pointer are in the details.
    PackagesFormatUnknown,
    /// A release package that couldn't be built whole: each file that
    /// failed, with its own error, is in `failures`. Never written in part.
    PackageFailed,
    /// A package that doesn't verify: its `clause` (stable name) is in the
    /// details.
    PackageInvalid,
    /// A package of an obsolete release: obsolete releases have none.
    ReleaseObsolete,
    /// ryueda lint: an off-sheet connector on a net that stays on its
    /// sheet, or a region of a net that leaves with none (plan 2.C).
    SchOffSheetLocal,
    /// ryueda lint: four or more members of a bus between the same parts'
    /// sides drawn apart (plan 2.C).
    SchBusUnbundled,
    /// ryueda: a symbol standards file (`library/standards.json`) whose
    /// values its checks refuse; the file's `path` and a JSON `pointer`
    /// are in the details (plan 2.D).
    StandardsInvalid,
    /// ryueda symbol lint: a pin's connection point off the standards'
    /// grid.
    SymPinOffGrid,
    /// ryueda symbol lint: a pin on a side its class's standards don't
    /// put its role on (a power pin off the top, an output on the left).
    SymPinSide,
    /// ryueda symbol lint: a pin pointing into its own body (its end on
    /// the body's side of where it meets the body), which no wire can
    /// leave without crossing the body (ryueda 21.A, #802).
    SymPinInward,
    /// ryueda symbol lint: a function's pins (I2C, SPI, GPIO…) split up,
    /// or a numbered group out of order.
    SymPinGroup,
    /// ryueda symbol lint: a pin longer or shorter than the standards'.
    SymPinLength,
    /// ryueda symbol lint: a resistor drawn to the other standard (the US
    /// zigzag or the IEC box) than its library's (plan 2.D; was
    /// `sch_resistor_style`).
    SymShape,
    /// ryueda symbol lint: a pin's name nearer its body's edge, or
    /// another name, than the standards' margin.
    SymBodyMargin,
    /// ryueda symbol lint: a unit with more pins than its class draws in
    /// one unit.
    SymUnits,
    /// ryueda symbol lint: a pin's name marks active low another way
    /// than the standards' `active_low` says (`PB#`, `nPB` or `PB_N`
    /// where the standard is the overline `~{PB}`, or the reverse;
    /// plan 18.A).
    SymActiveLow,
    /// ryueda: a style file (`style.json`, a project's or an
    /// organisation's) whose values its checks refuse; its `path` and a
    /// JSON `pointer` are in the details (plan 2.E).
    StyleInvalid,
    /// ryueda: a write, or a project's style or lint file, setting what
    /// the organisation's style locks; the `lock` and the organisation's
    /// `path` are in the details.
    StyleLocked,
    /// ryueda: a user rule's finding in `check` (ryueda 18.D):
    /// `details.rule` is its full layered ID, `details.code` its
    /// `user_<id>`.
    LintRule,
    /// ryueda: a mandatory rule's finding, an error no layer below can
    /// lower: a user rule's in `check` (ryueda 18.D), and a built-in board
    /// lint rule's in `board drc` too (ryueda 16.I).
    LintMandatory,
    /// ryueda: a rule file (or a personal rule) whose values its checks
    /// refuse; its `path` and a JSON `pointer` are in the details
    /// (ryueda 18.D).
    RuleInvalid,
    /// ryueda: a note, a rule's derived instruction dropped for an
    /// instruction the agent wrote, or a more specific rule's (ryueda
    /// 18.D).
    RuleOverridden,
    /// ryueda: a title-block template (`library/title_blocks/<id>.json`)
    /// whose values its checks refuse, or an image it names that
    /// doesn't read; its `path` and a JSON `pointer` are in the details
    /// (plan 18.A).
    TitleBlockInvalid,
    /// ryueda import: an image in an Altium sheet template that isn't
    /// PNG or BMP, left out of the template (plan 18.A).
    TitleBlockImageUnsupported,
    /// ryueda style lint: a colour under 3:1 against the paper, a body or
    /// a port's flag it is drawn on, in either theme.
    SchContrast,
    /// ryueda style lint: an override naming an object that is gone.
    SchOverrideUnused,
    /// ryueda's correctness rules (18.E): a logic input on no net, or on a net nothing drives, pulls or marks.
    SchInputFloating,
    /// ryueda's correctness rules (18.E): a supply pin with fewer capacitors to ground near it than its part asks.
    SchDecouplingMissing,
    /// ryueda's correctness rules (18.E): an open-collector net with no pull-up, or a reset, enable or boot input with neither a pull nor a driver.
    SchPullMissing,
    /// ryueda's correctness rules (18.E): an output driving an input whose working voltage is more than 10% away.
    SchLevelMismatch,
    /// ryueda's correctness rules (18.E): a net's level above what an input on it takes.
    SchInputOvervoltage,
    /// ryueda's correctness rules (18.E): a capacitor rated under 1.5 times the voltage across it.
    SchCapRating,
    /// ryueda's correctness rules (18.E): a resistor between two rails dissipating more than half its rating.
    SchResistorPower,
    /// ryueda's correctness rules (18.E): a regulator's input rail above its `max_input_voltage`.
    SchRegulatorInput,
    /// ryueda's correctness rules (18.E): a signal leaving through a connector with no ESD part or series element.
    SchConnectorUnprotected,
    /// ryueda's correctness rules (18.E): a rail, reset or debug net with no test point (off by default).
    SchTestpointMissing,
    /// ryueda's correctness rules (18.E): a net, rail or designator not named as the standards say.
    SchNameConvention,
    /// ryueda's correctness rules (18.E): a part's supply judged while designing: single source, or the kept cache's findings.
    SchPartSourcing,
    /// ryueda: two components locked with one designator, which
    /// `annotate` can't number round; both are in the details (plan 2.F).
    AnnotateConflict,
    /// The project's `.gitattributes` lacks a product's lines (ryueda's
    /// doctor; ryucad's doctor says it by name).
    GitattributesMissing,
    /// Git's config lacks a product's driver entries, or follows renames.
    GitDriversMissing,
    /// A warning of `merge.status`: a merge in which one side moved the
    /// project left files the other side added or changed in the folder it
    /// was in, outside the project, with no conflict (#2894).
    MergeFilesLeft,
    /// A project file not written canonically (edited by hand?).
    NonCanonical,
    /// A file in a project's folders that no file kind holds.
    UnknownFile,
    /// A file under `library/models/` that no footprint names.
    ModelOrphaned,
    /// A project file Git left unmerged in the index.
    UnmergedPath,
    /// A clone's hook doesn't run a product's merge check (ryueda's
    /// doctor; ryucad's says it by name).
    GitHookMissing,
    /// A clone's hook is another tool's and doesn't run the check: left
    /// alone, with the line to add.
    GitHookForeign,
    /// A layout both sides of a merge changed, which `ryueda merge status`
    /// merges once the merged connectivity reads (design 518).
    LayoutPending,
    /// ryueda: a `scene` or a view naming a sheet its block's layout
    /// doesn't have; `details.sheets` lists the block's (plan 3.B).
    SheetNotFound,
    /// ryueda: a selection, highlight, status or `view.show` naming
    /// nothing in the project; `details.ref`, and `details.closest`, the
    /// nearest reference paths (plan 3.B).
    RefUnresolved,
    /// ryueda: a designator two occurrences share in a merge's netlist
    /// that neither side shared (design 518); `merge status`'s kind, with
    /// the repairs `renumber` and `annotate`.
    RefdesClash,
    /// ryueda: two nets, ports or rails of one scope that took one name
    /// on different sides of a merge; `merge status`'s kind, with the
    /// repairs `join` and `rename`.
    NameClash,
    /// ryueda: an error the merged project holds that neither side did
    /// and no other item explains, blamed on a side; `merge status`'s kind.
    MergeFaults,
    /// ryueda: a board finding new in a merge whose objects both sides
    /// changed since the base (design 1035); `merge status`'s kind, with
    /// the repairs `keep_ours`, `keep_theirs` and `unplace`.
    BoardClash,
    /// ryueda: a merged board that can't be checked (its file doesn't
    /// read, or its design doesn't flatten) though each side's could;
    /// `merge status`'s kind, blocking as a record does.
    BoardUnchecked,
    /// ryueda: a block's whole layout from one side, offered beside its
    /// conflicting areas (#995, design 1380); `merge status`'s kind.
    LayoutWhole,
    /// ryueda: copper both sides of a merge added for the same job: two
    /// chains of tracks between the same two items, or vias of one net
    /// crowded together (#1362, design 1380); `merge status`'s kind,
    /// listed under `warnings` with the repairs `drop_ours` and
    /// `drop_theirs`. It never blocks the commit.
    BoardRedundant,
    /// ryueda: the same part both sides of a merge added under their own
    /// IDs (one library component, value and nets; ryueda 22.A, report
    /// 1392); `merge status`'s kind, listed under `warnings` with the
    /// repairs `drop_ours` and `drop_theirs`. It never blocks the commit.
    ComponentRedundant,
    /// ryueda: two library components both sides of a merge added under
    /// their own IDs, one part (equal `libcomp::identity`; ryueda 23.F,
    /// #1616); `merge status`'s kind, listed under `warnings` with the
    /// repairs `keep_ours` and `keep_theirs`, each deleting the other
    /// side's file and pointing its users at the kept ID. It never blocks
    /// the commit.
    SamePart,
    /// ryueda: a design's board has no official release whose content is
    /// its current content (design 1035); a problem of
    /// `release_not_ready`, never a `check` fault.
    BoardNotReleased,
    /// ryueda: a board's DRC error not waived, as a release's problem
    /// (design 1035): the finding in `details.finding`.
    BoardDrcError,
    /// ryueda: a design places another project's library component at
    /// `working`, which a release can't pin (design 629); `ryueda lib pin`
    /// gives it a label. A problem of `release_not_ready`, never a `check`
    /// fault: working from a sibling library is the normal way to develop.
    ComponentNotReleased,
    /// ryueda: a design places another project's component at a label an
    /// obsolete record names (design 629). A warning in `check`; it still
    /// places, and a release refuses it.
    ComponentObsolete,
    /// ryueda: a pinned label older than the component's latest official
    /// one. A warning in `check` and `lib outdated`; never fails.
    ComponentOutdated,
    /// ryueda: a component of a library in another repository at
    /// `working`: only its released labels reach this project (`ryueda
    /// lib pin`).
    LibraryForeignWorking,
    /// ryueda: a populated BOM line whose library component has no maker
    /// part number (design 629): `part_unidentified` as the BOM sees it,
    /// once per line. A warning in `check`'s `bom` section; a problem of
    /// `release_not_ready`.
    BomUnidentified,
    /// No board of that ID or name (ryueda 5).
    BoardNotFound,
    /// A board of that ID or name already exists.
    BoardExists,
    /// A board names a design the project doesn't have.
    BoardDesignNotFound,
    /// A board's outline or a cutout isn't one closed, simple contour, or
    /// a cutout isn't inside the outline or meets another.
    BoardOutlineInvalid,
    /// A board coordinate past ±2^40 nm.
    BoardOutOfRange,
    /// A designator two occurrences of the board's design share.
    BoardRefAmbiguous,
    /// A board reference (`<board>:U1/1`) that names nothing the board
    /// draws.
    BoardReferenceNotFound,
    /// `board swap` on a part the board doesn't place (ryueda 17.A).
    SwapNotPlaced,
    /// `board find-site` found no legal place (ryueda 17.B).
    SiteNone,
    /// `board fanout` had nothing to fan out: no pad named needs a via,
    /// or none could take one (ryueda 17.C).
    FanoutNone,
    /// A placed footprint the board can't build yet: an `edge` graphic
    /// that doesn't close (ryueda 9.A), a pad shape it can't draw.
    BoardFootprintUnsupported,
    /// A footprint's closed `edge` graphic lies wholly outside the board's
    /// outline, so it cuts nothing (a warning; ryueda 9.A).
    BoardEdgeCutOutside,
    /// A PCBA document isn't what `board mcad` would write now (`--check`, ryueda 9.B): `differs` names the keys that differ.
    McadStale,
    /// A footprint's ryucad model names a project folder that isn't a relative path inside the repository, or isn't there (ryueda 9.B).
    ModelProjectMissing,
    /// No ryucad to mesh a footprint's models for the 3D board: none at
    /// `RYUCAD_EXE`, beside ryueda, or on `PATH` (ryueda 19.F).
    MesherNotInstalled,
    /// ryucad couldn't mesh a footprint's model for the 3D board: its own
    /// `error`, or `reason` `timeout` or `spawn` (ryueda 19.F).
    MesherFailed,
    /// A PCBA document that doesn't read: not JSON, not `ryu.pcba`, or a rule refuses it, at its `pointer` (ryueda 9.B).
    PcbaUnreadable,
    /// A PCBA document newer than this build reads (ryueda 9.B).
    PcbaFormatTooNew,
    /// A model file a PCBA document names isn't beside it (ryueda 9.B), or
    /// isn't in the library its footprint came from (`board mcad`, #1477).
    PcbaModelMissing,
    /// A model file beside a PCBA document isn't the bytes the document names (ryueda 9.B).
    PcbaModelChanged,
    /// A footprint's model is scaled, and placements are rigid: its part's instance is left out (a warning; ryueda 9.B).
    PcbaModelScaled,
    /// A PCBA's ryucad model names a part the project or its locked dependency hasn't (ryueda 9.B).
    PcbaPartNotFound,
    /// A model file beside a PCBA document holds no body to import: no part is made of it and its placements get no instance (a warning; ryueda 9.D).
    PcbaModelEmpty,
    /// An envelope's face isn't a plane (ryueda 9.C).
    EnvelopeFaceNotPlanar,
    /// An envelope's keepout sketch isn't parallel to its face (ryueda 9.C).
    EnvelopeSketchNotParallel,
    /// A loop of an envelope's face doesn't close (ryueda 9.C).
    EnvelopeLoopOpen,
    /// A keepout sketch has no closed profile, so it keeps nothing out (a warning; ryueda 9.C).
    EnvelopeKeepoutOpen,
    /// An envelope isn't what `ryucad envelope` would write now (`--check`, ryueda 9.C): `differs` names the keys that differ.
    EnvelopeStale,
    /// An envelope that doesn't read: not JSON, not `ryu.envelope`, or a rule refuses it, at its `pointer` (ryueda 9.C).
    EnvelopeUnreadable,
    /// An envelope newer than this build reads (ryueda 9.C).
    EnvelopeFormatTooNew,
    /// An edit of a board's outline, cutouts, or a hole or keepout an envelope wrote: MCAD owns them until `board envelope detach` (ryueda 9.C).
    McadOwned,
    /// A board isn't what applying an envelope would make it (`board envelope apply --check`, ryueda 9.C): `differs` names the items.
    EnvelopeUnapplied,
    /// An envelope's face has no single thickness behind it (a warning, ryueda 20.A): `reason` `not_prismatic` or `not_one_solid`.
    EnvelopeThicknessUnknown,
    /// A board's stackup isn't as thick as its envelope's plate (a warning, ryueda 20.A, #1380).
    EnvelopeThicknessDiffers,
    /// ryueda DRC finding (an error): a part taller than a height keepout it meets, on the keepout's side (ryueda 9.C).
    DrcKeepoutHeight,
    /// ryueda DRC finding (a warning): a part with no footprint height meets a height keepout (ryueda 9.C).
    KeepoutHeightUnknown,
    /// A character the board's stroke font doesn't draw, left as a gap.
    BoardTextMissingGlyph,
    /// A board's track or via names a net its design doesn't have.
    BoardNetNotFound,
    /// ryueda DRC finding (an error): an occurrence with a footprint and
    /// no placement on the board.
    BoardUnplaced,
    /// ryueda DRC finding (an error): a placement whose occurrence the
    /// design no longer has.
    BoardPlacementOrphan,
    /// ryueda DRC finding (an error): copper of two islands closer than
    /// the preset's clearance on a layer.
    DrcClearance,
    /// ryueda DRC finding (an error): a track closer to another island's
    /// solder mask opening than the preset allows.
    DrcMaskClearance,
    /// ryueda DRC finding (an error): two items of one net closer than the
    /// same-net spacing their kinds ask, and not touching (ryueda 16.A).
    DrcSameNetSpacing,
    /// ryueda DRC finding (an error): a via in a surface pad of its own
    /// net, on a preset that doesn't fill and cap vias in pads (#1475).
    DrcViaInPad,
    /// ryueda DRC finding (an error): solder mask between two openings
    /// narrower than the sliver rule, and wider than nothing (ryueda 16.B).
    DrcMaskSliver,
    /// ryueda DRC finding (a warning): a pad's mask opening smaller than the
    /// pad, so mask lies on its copper (ryueda 16.B).
    DrcMaskOnPad,
    /// ryueda DRC finding (an error): a paste opening on a pad its
    /// footprint says must never take paste (ryueda 16.B).
    DrcPasteForbidden,
    /// ryueda DRC finding (a warning): a paste opening larger than its pad,
    /// so paste lies off the copper (ryueda 16.B).
    DrcPasteOffPad,
    /// ryueda DRC finding (an error): a track narrower than the preset's
    /// minimum.
    DrcTrackWidth,
    /// ryueda DRC finding (an error): a drill outside the preset's range,
    /// or a via's diameter under its minimum.
    DrcDrill,
    /// ryueda DRC finding (an error): a via's or through pad's copper
    /// round its hole under the preset's minimum ring.
    DrcAnnularRing,
    /// ryueda DRC finding (an error): two holes' walls closer than the
    /// preset's minimum.
    DrcHoleSpacing,
    /// ryueda DRC finding (an error): copper or a hole closer to the
    /// outline or a cutout than the preset's minimum, or outside the board.
    DrcEdgeClearance,
    /// ryueda DRC finding (an error): two placements' courtyards touching.
    DrcCourtyardOverlap,
    /// ryueda DRC finding (an error, waivable on `distance_nm`): two parts'
    /// bodies nearer than their component spacing (ryueda 16.E).
    DrcComponentSpacing,
    /// ryueda DRC finding (a warning): a part turned to an angle its rules
    /// don't list, or off its class's one rotation (ryueda 16.E).
    PlacementOrientation,
    /// ryueda DRC finding (an error): a part on a side its rules don't
    /// permit (ryueda 16.E).
    PlacementSide,
    /// ryueda DRC finding (an error): a room's part not wholly inside it
    /// (ryueda 16.E).
    RoomOutside,
    /// ryueda DRC finding (an error): a foreign part in a strict room
    /// (ryueda 16.E).
    RoomIntruder,
    /// ryueda DRC finding (a warning or an error by `under_parts`): a track
    /// or via of a net with no pad on a part, across that part's courtyard
    /// (ryueda 16.E).
    DrcUnderPart,
    /// ryueda DRC finding (an error): an open jumper whose own copper joins
    /// its pads (ryueda 16.E).
    JumperStateMismatch,
    /// ryueda DRC finding (a warning): a courtyard whose graphics don't
    /// close, judged by its box.
    DrcCourtyardOpen,
    /// ryueda DRC finding, no longer raised (ryueda 16.B): `silk_overlap`'s
    /// old name, read as it through the ryueda 0.4 line (#1095's).
    SilkRefOverlap,
    /// A board's stackup doesn't start and end with copper, doesn't
    /// alternate copper and dielectric, has fewer than 2 or more than 32
    /// copper layers, or has a thickness that isn't positive.
    BoardStackupInvalid,
    /// A track or via names a copper layer its board's stackup lacks.
    BoardLayerNotFound,
    /// ryueda DRC finding (an error): a blind or buried via on a board
    /// whose preset makes only through vias.
    DrcViaSpan,
    /// ryueda DRC finding (a warning, ryueda 22.B, question 1962): a track
    /// whose copper touches a via or pad of its net on a layer with none of
    /// its vertices at that via's or pad's centre. ryueda counts it
    /// connected, as Altium does; Allegro connects only at the origin, so
    /// it reads the track as dangling (`details.to`, `details.layer`,
    /// `details.at`, `details.off_nm`).
    DrcConnectOffCentre,
    /// ryueda DRC finding (an error): copper closer to a hole's wall than
    /// the preset allows, on a layer where the hole doesn't join it.
    DrcHoleClearance,
    /// A board's rules name a net class the design doesn't have.
    BoardClassNotFound,
    /// A board room ID that names no room (ryueda 16.E).
    BoardRoomNotFound,
    /// A rule scope's `part_class` that the rules don't define (ryueda 16.E).
    PartClassNotFound,
    /// A rule scope's `via_style` that no rule of the file defines
    /// (ryueda 16.F).
    ViaStyleNotFound,
    /// ryueda library finding (a warning): a library component with a
    /// `jumper` whose category isn't `jumper` (ryueda 16.E).
    LibcompJumperNotJumper,
    /// A board names a preset that is neither built in nor the project's.
    BoardPresetNotFound,
    /// ryueda board edit warning: a board's copper layers aren't its
    /// preset's (#1487); the presets of that count are named.
    PresetLayersMismatch,
    /// A board's stackup is none of the builds its preset offers (ryueda
    /// 19.D): a warning, since a custom stackup is legitimate, but the
    /// fab may not build it.
    BoardStackupUnoffered,
    /// A board's `outlined_texts` isn't what its drawings are (#2331): a
    /// merge left it behind them. Any write to the board sets it right.
    BoardOutlineMarkStale,
    /// A plane copper layer carries tracks of a net that isn't one of its
    /// plane's nets (ryueda 19.D): a warning.
    StackupRole,
    /// A plane net has no pour on its plane layer (ryueda 19.D): a warning.
    StackupPlaneEmpty,
    /// A scoped rule names a room or a pour for a setting that doesn't
    /// honour one yet (#2214): a warning, as the rule may not apply where
    /// it says.
    RuleScopeUnreliable,
    /// A scoped rule names a net, pair, part, footprint or room the board
    /// doesn't have (#2837): a warning, as the rule applies to nothing.
    RuleScopeEmpty,
    /// An export's check from scratch said otherwise than the check the
    /// session kept (ryueda 27.A): a warning, and a fault of ryueda's to
    /// report. The files are written from the one from scratch.
    KeptCheckDiffered,
    /// A board's rule is under its preset's floor.
    RuleBelowPreset,
    /// The detail on a finding that has got worse than its waiver's limit:
    /// it counts as an error again.
    WaiverExceeded,
    /// `board waive` names a finding the board doesn't have.
    FindingNotFound,
    /// `board waive` names a finding that can't be waived (a short, an
    /// unbuildable footprint).
    FindingNotWaivable,
    /// `preset delete` names a preset a board uses.
    PresetInUse,
    /// ryueda DRC finding (an error): a placement's constraint (near a
    /// pad or part, on an edge, on a side) isn't met.
    PlacementConstraintUnmet,
    /// `board place` with a constraint and no `--at` found no place on the
    /// grid within the constraint's reach (`details.blocked_by`).
    PlacementNoRoom,
    /// ryueda DRC finding (an error): an item of a kind a keepout keeps
    /// out meets it on one of its layers.
    DrcKeepout,
    /// A keepout's contour doesn't close, crosses itself, or has no area.
    BoardContourInvalid,
    /// ryueda DRC finding (a warning): a pour whose fill is nothing.
    PourEmpty,
    /// ryueda DRC finding (a warning): a pad a pour reaches by fewer
    /// thermal spokes than its connection wants (`details.spokes`,
    /// `details.wanted`; ryueda 16.C: the resolved count).
    PourThermalStarved,
    /// ryueda DRC finding (a warning): a pour's fill narrower somewhere
    /// than its rule's least neck, so opening it by that width splits it
    /// (ryueda 16.C).
    PourNeck,
    /// ryueda DRC finding (a warning): a track end, or a via, that touches
    /// nothing of its net but its own track: a stub left by an edit
    /// (ryueda 16.D).
    CopperAntenna,
    /// ryueda DRC finding (a warning): two pieces of copper of one net
    /// meeting at an angle below the rule's least, where acid traps
    /// (ryueda 16.D).
    CopperAcuteAngle,
    /// ryueda DRC finding (a warning): a piece of a net's merged copper
    /// narrower than the rule's least sliver (ryueda 16.D).
    CopperSliver,
    /// ryueda DRC finding (an error): a via spanning two layers that the
    /// board's layer pairs don't list (ryueda 16.D).
    DrcLayerPair,
    /// ryueda DRC finding (an error): a track necked down narrower or for
    /// longer than its neck rule allows (ryueda 16.K).
    DrcNeck,
    /// ryueda DRC finding (an error): a track on a copper layer its net's
    /// routing layers don't allow (ryueda 16.F).
    RouteLayer,
    /// ryueda DRC finding (an error): a via matching none of its net's
    /// via styles (ryueda 16.F).
    DrcViaStyle,
    /// ryueda DRC finding (a warning): a net holding more vias than its
    /// rule's `vias_max` (ryueda 16.F).
    RouteViaCount,
    /// ryueda DRC finding (a warning): the nets of a match group or class
    /// held to one via count hold different numbers (ryueda 16.K).
    RouteViaMatch,
    /// ryueda DRC finding (a warning): a track turning in a way its
    /// corners rule doesn't allow (ryueda 16.F).
    RouteCorner,
    /// ryueda DRC finding (a warning): a net whose routing breaks its
    /// topology rule's kind or order (ryueda 16.F).
    RouteTopology,
    /// ryueda DRC finding (a warning): a load hanging off its daisy-chain or
    /// fly-by net's chain by more than its `stub_max_nm` (ryueda 16.F).
    RouteStub,
    /// ryueda DRC finding (a warning): a net running longer on the outer copper
    /// layers than its `exposed_max_nm` (ryueda 16.F).
    RouteExposed,
    /// ryueda DRC finding (a warning): two nets' tracks running side by side,
    /// within a parallel rule's gap, longer than it allows (ryueda 16.F).
    RouteParallel,
    /// ryueda DRC finding (a warning): a via's plated barrel left past the last
    /// layer its net meets it on, longer than its `via_stub_max_nm` (ryueda 16.F).
    ViaStub,
    /// ryueda DRC finding (an error): a net of a class whose length rule bounds
    /// its delay slower, quicker or further from the class's slowest than the
    /// rule allows, or whose delay is uncertain (a dielectric with no εr; ryueda 16.F).
    DrcDelay,
    /// ryueda DRC finding (a warning): a pair whose halves' delays from the start
    /// differ, where both turn, by more than its phase_max_ps (ryueda 16.F).
    DrcPairPhase,
    /// ryueda DRC finding (an error): two nets' copper nearer over an outer layer's
    /// surface, round the board's cut-outs, than their creepage_nm (ryueda 16.F).
    DrcCreepage,
    /// ryueda DRC finding (an error): two nets' copper on two layers nearer
    /// through the board than their layer_clearance_nm (ryueda 16.K, #2383).
    DrcLayerClearance,
    /// ryueda DRC finding (an error): a test point breaking its testpoint
    /// style: its size, side, grid, distance to the edge or another part,
    /// sitting under a part, or two too close (ryueda 16.G).
    TestpointStyle,
    /// ryueda DRC finding (a warning): a net its testpoint_required rule
    /// asks a test point of (or one near each end) without one (ryueda 16.G).
    TestpointMissing,
    /// ryueda DRC finding (a warning): a net holding more test points than
    /// its testpoint_max (ryueda 16.G).
    TestpointExtra,
    /// ryueda DRC finding (a warning): a track leaving an SMD pad that
    /// bends before its straight run is long enough (ryueda 16.D).
    SmdToCorner,
    /// ryueda DRC finding (a warning): a track wider, as a share of its
    /// SMD pad's narrower side, than the neck rule allows (ryueda 16.D).
    SmdNeck,
    /// ryueda DRC finding (a warning): a track entering an SMD pad by a
    /// side, a corner or an angle its entry rule forbids (ryueda 16.D).
    SmdEntry,
    /// ryueda DRC finding (a warning): an SMD pad farther along its copper
    /// from a via into its net's plane than the rule allows (ryueda 16.D).
    SmdToPlane,
    /// `board route` (ryueda 8.A) found no legal path: an obstacle it
    /// can't go round (`details.by`), or DRC's own findings against the
    /// would-be route (`details.findings`).
    RouteBlocked,
    /// `board route` met an obstacle whose two sides are equally short
    /// (`details.by`, `details.sides`): the caller gives a waypoint.
    RouteAmbiguous,
    /// `board route` found no via place on the routing grid within its
    /// search (`details.blocked_by`, `details.searched_nm`).
    RouteNoRoom,
    /// A route's anchor is copper of another net (`details.anchor`).
    RouteNetMismatch,
    /// A route, drag or via move (ryueda 8.B) crosses a track it would
    /// have to shove (`details.by`): there is no side to push it to, and
    /// only another layer or a via resolves it.
    RouteCrosses,
    /// ryueda DRC finding (a warning): a copper layer of the stackup with
    /// nothing on it (`details.layer`).
    BoardLayerEmpty,
    /// ryueda DRC finding (a warning, #1280): board text or a designator
    /// that crosses the board's outline or lies outside it
    /// (`details.layer`, `details.outside`).
    SilkOffBoard,
    /// ryueda DRC finding: silk over, or closer than the rule to, a solder
    /// mask opening; the fabricator clips it (ryueda 16.B). An error,
    /// except a footprint's own art by that footprint's own openings,
    /// which is a warning (`details.own_art`).
    SilkOverPad,
    /// ryueda DRC finding (a warning): silk over a tented via (ryueda 16.B).
    SilkOverVia,
    /// ryueda DRC finding (a warning): silk of two owners touching, or
    /// closer than the rule (ryueda 16.B; `silk_ref_overlap` widened).
    SilkOverlap,
    /// ryueda DRC finding (an error): a designator lower or thinner than
    /// the fabricator prints legibly (ryueda 16.B).
    SilkTextSmall,
    /// ryueda DRC finding (a warning): a designator that doesn't read left
    /// to right or bottom to top from its side (ryueda 16.B).
    DesignatorUnreadable,
    /// ryueda DRC finding (a warning): a designator under another part's
    /// courtyard, hidden once the part is fitted (ryueda 16.B).
    DesignatorUnderPart,
    /// `board pair` (ryueda 8.C): the pair's pads are crossed at the far
    /// end (`details.at`: where one half can change layer to swap).
    PairCrossed,
    /// `board pair` named a net with no `pair` intent in the schematic.
    PairNotFound,
    /// `board tune`: meanders aren't legal where they are asked
    /// (`details.available_nm`: what the segment could give).
    TuneNoRoom,
    /// `board tune`: the segment can't reach the target
    /// (`details.reached_nm`).
    TuneShort,
    /// ryueda DRC finding: a pair's coupled gap is off its rule by more
    /// than the routing grid (`details.gap_nm`).
    DrcPairGap,
    /// ryueda DRC finding: a pair's uncoupled length is over its rule
    /// (`details.uncoupled_nm`).
    DrcPairUncoupled,
    /// ryueda DRC finding: a pair's halves differ in length by more than
    /// its rule (`details.skew_nm`).
    DrcPairSkew,
    /// ryueda DRC finding: a net under or over its class's length, or
    /// shorter than its class's longest by more than the match
    /// (`details.length_nm`).
    DrcLength,
    /// ryueda DRC finding: a controlled track off its impedance target by
    /// more than the tolerance (`details.impedance_mohm`).
    DrcImpedance,
    /// ryueda DRC finding: a controlled track's reference copper doesn't
    /// cover it (`details.reference`).
    DrcReferenceVoid,
    /// ryueda DRC finding: a track whose reference layer's pour changes
    /// under it, so its return current has no path across the split
    /// (ryueda 16.C). An error on a controlled-impedance net, a warning
    /// else, by the `return_path` rule.
    DrcReferenceSplit,
    /// ryueda DRC finding (a warning): no width or gap on a layer meets
    /// a net's impedance target (`details.closest_mohm`).
    ImpedanceUnreachable,
    /// ryueda DRC finding (a warning): a dielectric without `er_ppm`
    /// under a controlled track (`details.entry`).
    ImpedanceNoData,
    /// ryueda DRC finding (a warning): a controlled track's geometry is
    /// outside its model's range (`details.model`, `details.range`).
    ImpedanceOutOfRange,
    /// Footprint lint (ryueda 7.F, a warning): two pads of different
    /// numbers whose copper touches on a layer both are on.
    FootprintPadsOverlap,
    /// Footprint lint (a warning): pads of one number whose copper isn't
    /// one piece; a board joins them only through its own copper.
    FootprintPadNumberRepeated,
    /// Footprint lint (a warning): a courtyard that doesn't close.
    FootprintCourtyardOpen,
    /// Footprint lint (a warning): no reference designator field.
    FootprintNoReference,
    /// A library component maps a pin to a pad its footprint lacks.
    FootprintPadUnmapped,
    /// `board export` refused: the board has DRC errors (its report in
    /// `details.report`); fix them, or export with `--allow-errors`,
    /// which the manifest records.
    DrcFailed,
    /// No item of that ID or part number in the catalogue (ryuplm 0).
    ItemNotFound,
    /// An item's `class` isn't one `ryuplm.json` declares (an error).
    ItemClassUnknown,
    /// ryuplm check finding (a warning): an item's number matches none of
    /// the numbering schemes that apply to it. Legacy numbers are kept as
    /// written; a `legacy` scheme silences it.
    PartNumberUnschemed,
    /// ryuplm check finding (a warning): another catalogue this clone can
    /// see has an item with the same number.
    PartNumberDuplicateElsewhere,
    /// An item links two representations of one product, or links a
    /// representation another item links (an error: a representation's
    /// BOM belongs to one item).
    ItemLinkDuplicate,
    /// ryuplm check finding (a warning): a link's project isn't in any
    /// folder searched, its part isn't in it, or its lines can't be read
    /// (ryueda not installed, a file that doesn't read).
    ItemLinkUnresolved,
    /// ryuplm check finding (a warning): a linked representation's
    /// `number` property isn't its item's number.
    ItemNumberMismatch,
    /// ryuplm check finding (a warning): an item links a ryucad PCBA
    /// assembly imported from one ryueda project and a ryueda design of
    /// another (ryuplm 10.A, #1659).
    ItemPcbaMismatch,
    /// ryucad check finding (a warning): a component part with no
    /// supplier part number (ryucad 46.D), so its BOM row says nothing
    /// to buy by.
    ComponentUnsourced,
    /// `components place` of a part number no decoder reads, with no
    /// `--series`/`--size` or `--family` and dimensions to go by.
    ComponentSeriesUnsupported,
    /// ryucad check finding (a warning): a hole's fastener part's head
    /// isn't the one the hole pinned, or the part is gone.
    FastenerPartChanged,
    /// ryuplm check finding (a warning): a linked ryucad component's
    /// part number is in no entry of its item's AML.
    AmlComponentMissing,
    /// `components sync`: a catalogue's site didn't answer (exit 4); the
    /// URL is named.
    ComponentsSourceUnreachable,
    /// `components sync`: a catalogue's page didn't read as ryucad
    /// expects (the site changed); nothing was kept from it.
    ComponentsSourceRefused,
    /// A warning: a catalogue series asked of the machine's cache isn't
    /// there, or is older than `components.max_age`.
    ComponentsCacheStale,
    /// ryucad fastener check finding (a warning, ryucad 50.A): a joint of
    /// an assembly (aligned holes across two or more occurrences) with no
    /// fastener in it.
    HoleUnfastened,
    /// ryucad fastener check finding (a warning): a screw whose shank
    /// lies in no hole.
    FastenerUnholed,
    /// ryucad fastener check finding (a warning): a screw that engages
    /// its thread less than the rule asks, or has nothing to thread into.
    FastenerShort,
    /// ryucad fastener check finding (a warning): a screw whose tip
    /// passes the joint's free reach (it bottoms or meets material).
    FastenerLong,
    /// ryucad fastener check finding (a warning): a screw whose thread
    /// isn't its joint's, a clearance drill narrower than it, or a head
    /// its counterbore or countersink doesn't take.
    FastenerSizeMismatch,
    /// ryucad fastener check finding (a warning): a joint's bores overlap
    /// but its screw doesn't pass through every one, or doesn't seat.
    FastenerMisaligned,
    /// ryucad fastener check finding (a warning): the material along a
    /// joint couldn't be found for certain, so its reach isn't checked.
    FastenerCannotCheck,
    /// ryucad `fasteners place` refusal (ryucad 50.B): no length on sale
    /// fits the joint: none between the shortest the rule asks and the
    /// longest its free reach allows.
    FastenerNoLength,
    /// ryucad `fasteners place` refusal: a joint through to a nut side,
    /// placed with no `--nut`.
    FastenerNeedsNut,
    /// ryuplm check finding (a warning): lines of an item's
    /// representations name parts no item links; `details.unlinked` lists
    /// them.
    BomUnlinked,
    /// ryuplm check finding (a warning): an item's own line names an item
    /// its representation places too; remove the line.
    BomLineTwice,
    /// ryuplm finding: a file an item's representation is read from can't
    /// be read (`details.path`, with its `format` and the newest one read,
    /// `supported`, when that is why). An error when what it places is
    /// missing from the BOM; a warning when the part it is of is a line
    /// all the same (`child`) (#2550).
    BomUnread,
    /// ryuplm finding (a warning): the copies a pattern places can't be
    /// counted here though its files read, so they are missing from the
    /// BOM: it follows a fill, which ryucad can't do either, or a part at
    /// a release label (#2550).
    BomUncounted,
    /// Items whose BOM lines name each other in a loop (an error).
    BomCycle,
    /// ryuplm check finding (a warning): an item counted in anything but
    /// `each` has no `amount`, so a release refuses it (#1166). ryupdm's
    /// check gives a part the same code.
    BomAmountMissing,
    /// ryuplm import finding (a warning): a mapped field changed both in
    /// the source and in the catalogue since the last import, to different
    /// values. `details` has `item`, `key`, `row`, `field`, `base`,
    /// `catalogue` and `source`; the field is left alone until
    /// `--prefer source|catalogue` or an edit settles it. ryueda's design
    /// import update gives it for a project file changed on both sides
    /// (`path`, `base`, `ours`, `source`, `taken`), the project's kept
    /// unless `--take source`.
    ImportConflict,
    /// ryuplm import finding (a warning): an item or a BOM line an import
    /// made before is no longer in its source. Nothing is deleted.
    ImportMissing,
    /// ryuplm import finding (a warning): under a mapping's
    /// `aml.incomplete: skip`, a row's AML group lacks its manufacturer or
    /// its MPN (or both, beside a status or a declaration), so the row is
    /// imported without that entry. `details` has `row`, `key`, `group`
    /// and `missing` (#1445).
    ImportAmlIncomplete,
    /// An import mapping (`imports/<name>.json`) that doesn't read, names
    /// a column the source hasn't, or a property, class or scheme the
    /// catalogue doesn't declare (an error).
    ImportMappingInvalid,
    /// No document of that ID or number in the catalogue (ryuplm 3).
    DocumentNotFound,
    /// A Git-stored document's bytes aren't at `documents/<ab>/<id>/<name>`
    /// (an error): restore them from Git, or `document replace`. Also a
    /// service-stored document's bytes a command can't reach.
    DocumentBytesMissing,
    /// A document's bytes aren't the length and BLAKE3 its record names (an
    /// error): `details.expected` and `details.actual`; restore them, or
    /// `document replace` to record the new bytes.
    DocumentBytesChanged,
    /// ryuplm check finding (a warning): a file in a document's folder that
    /// isn't its bytes, a folder with no record, or bytes committed for a
    /// document whose record says they are on the service.
    DocumentFileUnknown,
    /// ryuplm check finding (a warning): a Git-stored document over 50 MiB;
    /// a large file that changes often belongs on the service.
    DocumentLarge,
    /// A Git-stored document over 100 MiB, which GitHub refuses (an error).
    DocumentTooLarge,
    /// An item names a document this catalogue hasn't (an error).
    DocumentMissing,
    /// ryuplm check finding (a warning): an item names another catalogue's
    /// document that no catalogue this clone can see holds.
    DocumentUnresolved,
    /// Removing a document items still name (`details.items`); detach it
    /// first, or pass `--detach`.
    DocumentInUse,
    /// Removing a document that has release records: obsolete its releases
    /// instead.
    DocumentReleased,
    /// Releasing an item that names a document with no release record of its
    /// current content (an error of release readiness); release the document
    /// in the same proposal, or first.
    DocumentUnreleased,
    /// A service-stored document's bytes weren't uploaded (a warning): the
    /// service couldn't be asked; `ryuplm document upload` sends them.
    DocumentNotUploaded,
    /// The organization has no Google Drive connection on the service
    /// (ryuplm 3, design 937): an owner connects one on its page.
    DriveNotConnected,
    /// A Drive file the organization's connection can't read: not picked
    /// for the service, deleted, or no longer shared.
    DriveFileUnavailable,
    /// ryuplm check finding (a warning): the label an item's legacy
    /// history carried isn't one of the catalogue's revision scheme, so its
    /// first release takes the scheme's first label (design 935).
    ItemHistoryLabelForeign,
    /// A part number the organization's ledger holds for another
    /// catalogue or item (ryuplm 2, design 936): `details.service.taken`
    /// names each number's holders as the service answers them. Also the
    /// hosted `ryuplm / check`'s finding.
    PartNumberTaken,
    /// The ledger can't be asked (design 936): the service is unreachable,
    /// the organization isn't on it, there is no token or no GitHub
    /// remote, or the catalogue's `part_number.ledger` is off.
    /// `details.why` is the cause's code (`ledger_off` for the last).
    /// `--next` and imports fall back to the local next number with this
    /// as a warning; `ryuplm number` fails with it.
    LedgerUnavailable,
    /// No ECO with the ID or number asked for (ryuplm 4, design 1027).
    EcoNotFound,
    /// ryuplm check finding: a change to a part with an official release
    /// at the base that no ECO in the change covers. An error when the
    /// base's `ryupdm.json` has `eco.required`; `details.changes` says what
    /// changed (`file`, `bom`, `release`, `obsolete`, `deleted`).
    EcoUncovered,
    /// An ECO lists an item or document this catalogue hasn't (an error).
    EcoAffectedMissing,
    /// ryuplm check finding (a warning): an ECO in the change lists a part
    /// with no controlled change and no release proposed in it.
    EcoAffectedUnchanged,
    /// An ECO's item entry without its three dispositions or its
    /// effectivity (an error).
    EcoDispositionMissing,
    /// ryuplm check finding (a warning): an ECO's row override names a BOM
    /// row the item's diff from the base doesn't have.
    EcoRowUnknown,
    /// Two ECO files with one number (an error).
    EcoNumberDuplicate,
    /// An ECO on the release branch changed or deleted: implemented ECOs
    /// don't change; a later ECO supersedes one.
    EcoImplementedChanged,
    /// An item or AML entry declares compliance with a regulation the
    /// catalogue's ryuplm.json doesn't declare (ryuplm 7, design 1028).
    ComplianceRegulationUnknown,
    /// Removing a regulation that declarations still name
    /// (`details.items`).
    ComplianceRegulationInUse,
    /// ryuplm check finding (a warning): an item's own declaration claims
    /// compliance, but its BOM or AML is known to be worse.
    ComplianceConflict,
    /// ryuplm check finding (a warning) and release problem: under a
    /// required regulation, an item in scope whose effective status is
    /// unknown.
    ComplianceUndeclared,
    /// ryuplm check finding (a warning): every dated document a
    /// declaration names as evidence had expired by the day judged.
    ComplianceEvidenceExpired,
    /// ryuplm check finding (a warning): a declaration's evidence expires
    /// within the catalogue's `warn_days`.
    ComplianceEvidenceExpiring,
    /// ryuplm check finding (a warning): the regulation asks for evidence
    /// and the declaration names none.
    ComplianceEvidenceMissing,
    /// A recorded cost names no currency and the catalogue's ryuplm.json
    /// gives none (ryuplm 7.B, design 1028); or removing the catalogue's
    /// currency while costs rely on it (`details.items`).
    CostCurrencyMissing,
    /// ryuplm check finding (ryuplm 4.B): an implemented ECO whose
    /// attestation verifies and says it became official without the
    /// approvals its rules need.
    EcoUnapproved,
    /// ryuplm check finding: an implemented ECO's tag doesn't verify or
    /// doesn't match what this clone reads; `details.clause` says why.
    EcoAttestationInvalid,
    /// ryuplm check finding (a warning): an implemented ECO under rules
    /// with no tag here: not fetched, or not signed yet.
    EcoAttestationMissing,
    /// ryuplm check finding (a warning): the ECO's attestation is signed
    /// by a revoked key.
    EcoAttestationRevoked,
    /// ryuplm check finding (a warning): the ECO's attestation is a format
    /// newer than this build reads.
    EcoAttestationUnknown,
    /// The review service refused a self-approval: only the pull
    /// request's author approves as proposer.
    ReviewEcoNotAuthor,
    /// The review service refused a self-approval: `approvals.self` is off
    /// at the base.
    ReviewSelfNotAllowed,
    /// An undo or redo that would change or delete a release record that
    /// is official (ryuplm, #1165): records never change once official,
    /// so obsolete the release instead. `details.files` names them and
    /// `details.official` the commit each became official at.
    UndoReleased,
    /// `ryuplm request template --write` found a different file at
    /// `.github/ISSUE_TEMPLATE/change-request.yml`; `--force` replaces it.
    RequestTemplateDiffers,
    /// ryueda DRC finding (an error, #1388): tracks and vias of a net on an
    /// island holding none of its pads, while the net's pads lie elsewhere
    /// (`details.net`, `details.at`, `details.layers`, `details.connections`).
    CopperDangling,
    /// A simulation binding names a SPICE file that isn't in its library's
    /// `library/spice/`, or a model or subcircuit no file it reaches
    /// defines (ryueda 12.A). `details.file`, `details.name`.
    SimModelNotFound,
    /// The name a binding names is defined more than once among the files
    /// it reaches (`details.defined`).
    SimModelAmbiguous,
    /// A binding's file or an include in one that isn't a plain name in
    /// `library/spice/`: a folder, `..` or an absolute path.
    SimModelPath,
    /// A binding reaches an encrypted model (`details.file`,
    /// `details.line`); ryueda never decrypts one.
    SimModelEncrypted,
    /// A model ryueda's engine doesn't simulate (a warning):
    /// `details.kind`.
    SimModelUnsupported,
    /// A binding's pins don't map the model's nodes: a pin the symbol
    /// lacks, a pin twice, or the wrong count (`details.expected`).
    SimPinMap,
    /// A built-in model's value doesn't read in its unit
    /// (`details.value`, `details.unit`).
    SimValueInvalid,
    /// A line of a testbench's circuit, or of a model file it includes,
    /// that doesn't read (ryueda 12.C): `details.line`, `details.file`.
    SimParse,
    /// A name nothing defines in a testbench's circuit: a model, a
    /// subcircuit, a parameter, a file (`details.what`, `details.name`,
    /// `details.line`, `details.file`).
    SimUndefined,
    /// Newton didn't converge after every continuation tried
    /// (`details.analysis`, `details.node`, `details.device`,
    /// `details.time`).
    SimNoConvergence,
    /// A transient's time step fell below its floor (`details.time`,
    /// `details.step`, `details.device`).
    SimTimestepTooSmall,
    /// A testbench's circuit has no usable pivot for an unknown: a
    /// floating net, a loop of voltage sources (`details.unknown`,
    /// `details.net`).
    SimSingular,
    /// A run passed one of its caps (`details.cap`, `details.limit`).
    SimCapExceeded,
    /// ryueda finding (an error, waivable): a testbench's measure outside
    /// its limits (`details.value`, `details.min`, `details.max`,
    /// `details.unit`, `details.analysis`).
    SimMeasure,
    /// ryueda finding (an error): a testbench whose run was refused
    /// (`details.cause`, the refusal's code, and `details.error`).
    SimFailed,
    /// ryueda finding (a warning): a placed part a testbench reaches has
    /// no simulation binding and isn't an R, C or L that can be inferred,
    /// so it was left out of the circuit (`details.component`,
    /// `details.refdes`).
    SimModelMissing,
    /// A testbench's net reference names no net of its design
    /// (`details.net`, `details.sim`).
    SimNetNotFound,
    /// ryueda warning (22.E): a net with no DC path to ground that a
    /// part left out of a testbench's circuit touched, tied to ground
    /// through a large resistor so the run has a solution
    /// (`details.net`, `details.left_out`, `details.ohms`).
    SimNetTied,
    /// ryueda warning (22.E): a transient with an automatic stop that
    /// reached its `max` before its probes settled and its measures had
    /// values (`details.analysis`, `details.max`).
    SimUnsettled,
    /// A Touchstone file that doesn't read (ryueda 12.D): `details.line`,
    /// `details.file`.
    SiTouchstoneParse,
    /// A Touchstone keyword or option ryueda doesn't read: G and H
    /// parameters, mixed-mode data, version 2.1's keywords
    /// (`details.line`, `details.what`, `details.file`).
    SiTouchstoneUnsupported,
    /// A network or a channel that can't be built: grids that differ, a
    /// port out of range, a band that isn't one (`details.channel`,
    /// `details.reason`).
    SiNetworkInvalid,
    /// A channel's connection with no solution at a frequency
    /// (`details.channel`, `details.freq_hz`).
    SiSingular,
    /// A channel's run passed one of its caps (`details.cap`,
    /// `details.limit`).
    SiCapExceeded,
    /// A library component's `si` binding that doesn't fit its Touchstone
    /// file or its symbol: a port count, a pin, a side
    /// (`details.pointer`, `details.file`, `details.ports`).
    SiPortMap,
    /// ryueda finding (an error, waivable): a stretch of a channel's TDR
    /// off its target by more than the tolerance and longer than the
    /// rise time resolves (`details.channel`, `details.at_nm`,
    /// `details.length_nm`, `details.ohms`, `details.target_ohms`).
    SiImpedance,
    /// ryueda finding (an error, waivable): a channel's return loss under
    /// its limit at a frequency (`details.channel`, `details.freq_hz`,
    /// `details.db`, `details.limit_db`).
    SiReturnLoss,
    /// ryueda finding (an error, waivable): a channel's insertion loss
    /// past its limit at a frequency (`details.channel`,
    /// `details.freq_hz`, `details.db`, `details.limit_db`).
    SiInsertionLoss,
    /// ryueda finding (an error, waivable): a stub whose quarter-wave
    /// resonance lies in a channel's band (`details.channel`,
    /// `details.resonance_hz`, `details.length_nm`).
    SiStub,
    /// ryueda finding (an error, waivable): a pair's TDT skew past its
    /// rule (`details.channel`, `details.skew_ps`, `details.max_ps`).
    SiSkew,
    /// ryueda finding (an error, waivable; ryueda 16.G): a driven
    /// channel's far end peaks over its settled top by more than its
    /// limit, millionths of the settled step (`details.channel`,
    /// `details.measured`, `details.limit`, `details.unit`).
    SiOvershoot,
    /// ryueda finding (an error, waivable): a driven channel's far end
    /// rings back under its top after the peak by more than its limit,
    /// millionths of the settled step (`details.channel`,
    /// `details.measured`, `details.limit`, `details.unit`).
    SiUndershoot,
    /// ryueda finding (an error, waivable): a driven channel's far end
    /// settles under its top limit, millionths of the drive's swing
    /// (`details.channel`, `details.measured`, `details.limit`,
    /// `details.unit`).
    SiSignalTop,
    /// ryueda finding (an error, waivable): a driven channel's far end
    /// settles over its base limit, millionths of the drive's swing
    /// (`details.channel`, `details.measured`, `details.limit`,
    /// `details.unit`).
    SiSignalBase,
    /// ryueda finding (an error, waivable): a driven channel's far end
    /// crosses half its step later than its flight limit after the
    /// driver's, or never (`details.channel`, `details.measured`,
    /// `details.limit`, `details.unit`, `details.reason`).
    SiFlightTime,
    /// ryueda finding (an error, waivable): a driven channel's far end
    /// rises 10 to 90 % slower than its slope limit, or never
    /// (`details.channel`, `details.measured`, `details.limit`,
    /// `details.unit`, `details.reason`).
    SiSlope,
    /// ryueda finding (an error): a channel's net not routed from end to
    /// end, so it isn't simulated (`details.channel`, `details.net`).
    SiOpen,
    /// ryueda finding (a warning): a segment outside its model's stated
    /// range; the channel ran with it flagged (`details.channel`,
    /// `details.segment`, `details.model`, `details.range`).
    SiOutOfRange,
    /// ryueda finding (a warning): a Touchstone file whose largest
    /// singular value passes 1 (`details.file`, `details.freq_hz`,
    /// `details.value`).
    SiNotPassive,
    /// ryueda finding (a warning): a Touchstone file whose Kramers-Kronig
    /// residual passes its tolerance (`details.file`, `details.freq_hz`,
    /// `details.residual`, `details.entry`).
    SiNotCausal,
    /// ryueda finding (an error, waivable): a load pin of a rail below the
    /// rail's voltage less its allowed drop (`details.rail`, `details.pad`,
    /// `details.volts`, `details.drop_mv`, `details.limit_mv`).
    PiIrDrop,
    /// ryueda finding (a warning, waivable): a track or via carrying more
    /// than its capacity for the rule's temperature rise (`details.rail`,
    /// `details.item`, `details.amps`, `details.capacity_amps`).
    PiCurrentDensity,
    /// ryueda finding (a warning, waivable): a decoupling capacitor whose
    /// loop to the power pin it serves is longer than the rule
    /// (`details.capacitor`, `details.pin`, `details.loop_nm`,
    /// `details.limit_nm`).
    PiDecouplingFar,
    /// ryueda finding (a warning): a rail that can't be solved: no
    /// voltage, no source on it, no load or no current (`details.rail`,
    /// `details.reason`).
    PiNoData,
    /// ryueda finding (an error): a rail's solve that didn't settle under
    /// its caps (`details.rail`, `details.reason`).
    PiUnconverged,
    /// ryueda checklist finding (design 1144, ryueda 12.F): an I²C line with no
    /// pull-up to a rail, or with two (`details.net`, `details.reason`,
    /// `details.pullups`).
    ReviewBusPullup,
    /// ryueda checklist finding: a reset or enable input with no defined
    /// state: nothing drives it and nothing pulls it to a rail
    /// (`details.pin`, `details.net`).
    ReviewResetFloating,
    /// ryueda checklist finding: a regulator's input or output with no
    /// capacitor to ground (`details.regulator`, `details.side`,
    /// `details.pin`).
    ReviewRegulatorCaps,
    /// ryueda checklist finding: a crystal's load capacitors, in series with
    /// the stated stray, off its load capacitance (`details.crystal`,
    /// `details.load_pf`, `details.required_pf`).
    ReviewCrystalLoad,
    /// ryueda checklist finding: a USB-C CC pin without its 5.1 kΩ pull-down
    /// (`details.connector`, `details.pin`, `details.reason`).
    ReviewUsbCCc,
    /// ryueda checklist finding: an external connector's signal with no
    /// protection diode on its net (`details.connector`, `details.pin`,
    /// `details.net`).
    ReviewConnectorEsd,
    /// ryueda checklist finding: an IC's input pin left open
    /// (`details.pin`).
    ReviewUnusedInput,
    /// ryueda checklist finding: an LED's current from its resistor and rail
    /// past its rating (`details.led`, `details.amps`,
    /// `details.rating_amps`).
    ReviewLedCurrent,
    /// ryueda checklist finding: a feedback divider whose set voltage is off
    /// its rail's intent (`details.regulator`, `details.set_volts`,
    /// `details.rail_volts`).
    ReviewDividerRatio,
    /// ryueda checklist finding: a check of a checklist file that doesn't
    /// hold (`details.checklist`, `details.check`).
    ReviewChecklist,
    /// A recorded review finding of a reviewer's own (ryueda 12.F), not a
    /// checklist's (`details.review`).
    ReviewNote,
    /// ryueda `check` warning: a recorded review finding whose references
    /// no longer resolve (`details.review`, `details.finding`,
    /// `details.refs`).
    ReviewStale,
    /// ryueda `check` error: the design's newest review verdict says
    /// not_ready (ryueda 22.F, `details.review`, `details.summary`,
    /// `details.stale`); a new verdict clears it.
    ReviewNotReady,
    /// A recorded review or finding that doesn't exist (ryueda 12.F,
    /// `details.review`, `details.finding`).
    ReviewRecordNotFound,
    /// No comment by that ID in `comments/` (ryueda 19.A,
    /// `details.comment`).
    CommentNotFound,
    /// A comment the request can't act on in its state: resolved or
    /// rejected where it must be open, claimed by someone else, or (for
    /// `edit` and `delete`) no longer its author's to change
    /// (`details.comment`, `details.status`, `details.claimed_by`).
    CommentNotOpen,
    /// A request's suggested write that no longer applies: a revision it
    /// was made at has moved (`details.comment`, `details.revisions`:
    /// `{scope: {was, now}}`).
    CommentStale,
    /// ryueda `check` warning: an open comment whose pin no longer
    /// resolves (`details.comment`, `details.pins`).
    CommentOutdated,
    /// ryueda `check` warning: an open assumption, a value marked
    /// unconfirmed (`details.comment`, `details.pins`, `details.confirm`).
    AssumptionOpen,
    /// A query (ryueda 19.C, `ryueda query`, `select --query`) that
    /// doesn't read: an unknown key, kind or operator, an empty pattern,
    /// a term a canvas can't answer (`details.term`, `details.keys`,
    /// `details.kinds`, `details.at`).
    QueryInvalid,
    /// ryucad: a field feature that founds a body has a tree with no
    /// bound (a bare TPMS, a half-space): the node is in the details, to
    /// intersect with something bounded (ryufield 1.B).
    FieldUnbounded,
    /// ryucad: a field body too large to sample: its box needs more
    /// octree levels than ryufield's deepest at its resolution, or
    /// sampling it would pass the cell budget (ryufield 1.B).
    FieldTooLarge,
    /// ryucad: an export to a format that can't hold a field body (STEP,
    /// USD; in ryufield 1.B every format) of a part that has one. The
    /// field bodies are in the details.
    ExportFieldUnsupported,
    /// ryucad: a `part.ensure` given no features for a part that has
    /// some, which would delete them all (#1639); `empty: true` says it is
    /// meant.
    EnsureEmptiesPart,
    /// ryueda: a layout note longer than a note may be (`limit`), with
    /// its `length` (ryueda-release 3p2.C, #1476).
    NoteTooLong,
    /// ryueda `check` and `output` (a warning; an error where the
    /// organisation locks the field): a title-block field a style sets
    /// names a `{property}` nothing sets, so it would print blank
    /// (`field`, `property`, `layer`; ryueda-release 3p2.C, #1468).
    TitleBlockPropertyUnset,
    /// ryueda and ryuplm releases (a warning): the release branch the
    /// PDM settings name isn't in the repository, so no record becomes
    /// official (`release_branch`, `current`, `branches`; #1167, #1473).
    ReleaseBranchMissing,
    /// ryucad: a `query:` reference that matches no face or edge of the
    /// part as the features before it leave it (#1636): `query`,
    /// `pointer`.
    ReferenceQueryEmpty,
    /// ryucad: a `query:` reference that matches more than one face or
    /// edge where the field takes one (#1636): `query`, `pointer`, and
    /// `matches`, every reference it matched. Never guessed.
    ReferenceQueryAmbiguous,
    /// ryucad `manufacture package` refusal (ryucad 50.C): a sheet metal
    /// process asked of a part the sheet recognizer doesn't read as one;
    /// `reason` is `sheet.get`'s.
    ManufactureNotSheet,
    /// ryucad `manufacture package` warning: a CNC part with tapped holes
    /// or fits and no drawing, since a shop quotes threads and tolerances
    /// from the drawing.
    ManufactureNeedsDrawing,
    /// ryucad `manufacture package` warning: built from the working files,
    /// not a release.
    ManufactureUnreleased,
    /// ryucad `manufacture package` warning: neither `manufacture.json`
    /// nor the part's PDM properties name a material.
    ManufactureNoMaterial,
    /// ryucad `manufacture package` warning: occurrences of the part in
    /// `--in` carry different inserts; the summary takes the first's.
    ManufactureInsertsDiffer,
    /// ryucad: a volume, an area, a mass, a centre or an inertia whose
    /// bound is as large as it is, so it says nothing (#2424): a warning
    /// of `mass` and `measure`, and `manufacture package`'s refusal, a
    /// shop never being given such a number.
    MassUncertain,
    /// ryucad: a text's font that isn't there: a bundled name or ID ryucad
    /// doesn't know, or a project font file that doesn't exist. The IDs
    /// that exist are in the details, and the hint says to copy the file
    /// into the project's `fonts/` and name its path (ryucad 55.B).
    FontMissing,
    /// ryucad: a project font file whose BLAKE3 differs from the one its
    /// text recorded (`details.recorded`, `details.found`): it changed
    /// behind the text. `sketch edit` `set font` or `doctor --repair`
    /// records it again (ryucad 55.B).
    FontMismatch,
    /// ryucad: a font ryucad can't lay out: a collection, CFF2, bitmap
    /// only, unreadable, or with no cap height (`details.reason`, ryucad
    /// 55.B).
    FontUnsupported,
    /// ryucad: characters of a text its font has no glyph for, every one
    /// in order of first use (`details.chars`, ryucad 55.B).
    GlyphMissing,
    /// ryucad: a cut whose profile holds text left more lumps of a target
    /// than it had: the letters' counters are islands. A warning, never an
    /// error: the cut builds as asked (ryucad 55.B, Q2331).
    TextIslands,
    /// ryueda and ryuplm: a reference that names more than one object
    /// (ryueda 15.D, design 1366), such as a number two items share; `details.given`, and `details.candidates`, each in
    /// the form the command reads.
    AmbiguousRef,
    /// ryueda warning: a reference read in another spelling than the
    /// object's own (a net's ID in another case, ryueda 15.D);
    /// `details.given` and `details.canonical`.
    RefSpelling,
    /// Another process was writing to the project for as long as a write
    /// waits for it (#2553): nothing was written. `details.pid` and
    /// `details.method`.
    Busy,
}

impl Code {
    /// Every code, in the order `Code` declares them: for clients that
    /// mirror the codes (the Python package's generated `_codes.py`,
    /// ryucad plan 32.A). `tests::all_lists_every_code_in_order` reads
    /// this file's enum, so a variant can't be left out.
    pub const ALL: &'static [Code] = &[
        Code::InvalidJson,
        Code::InvalidDocument,
        Code::InvalidQuantity,
        Code::InvalidId,
        Code::InvalidPlacement,
        Code::UnknownFeatureType,
        Code::InvalidParam,
        Code::DuplicateId,
        Code::NotFound,
        Code::Conflict,
        Code::RebuildFailed,
        Code::ProjectExists,
        Code::ProjectNotFound,
        Code::FormatTooNew,
        Code::Usage,
        Code::Io,
        Code::Daemon,
        Code::Internal,
        Code::NoLiveSession,
        Code::AmbiguousParticipant,
        Code::NothingToUndo,
        Code::UndoConflict,
        Code::UnknownSetting,
        Code::InvalidSetting,
        Code::NotAGitRepo,
        Code::MeshFailed,
        Code::RenderTooLarge,
        Code::ProjectDamaged,
        Code::RepairConflict,
        Code::AppNotInstalled,
        Code::AppFailed,
        Code::UnknownParameter,
        Code::UnitMismatch,
        Code::ParameterCycle,
        Code::HasDependents,
        Code::SketchUnsolved,
        Code::SketchOverconstrained,
        Code::ProfileInvalid,
        Code::InvalidExtent,
        Code::ReferenceForward,
        Code::ReferenceWrongKind,
        Code::DependencyFailed,
        Code::ReferenceUnresolved,
        Code::ReferenceSplit,
        Code::ReferenceFollowed,
        Code::ProjectionUnsupported,
        Code::RevNotFound,
        Code::CheckFailed,
        Code::MergeConflict,
        Code::NotMerging,
        Code::MergeUnsupported,
        Code::ConflictNotFound,
        Code::PropertyUnknown,
        Code::PropertyInvalid,
        Code::PartNumberInvalid,
        Code::PartNumberDuplicate,
        Code::PartIdRetired,
        Code::RevisionSchemeLocked,
        Code::OperationNoEffect,
        Code::FeatureNoEffect,
        Code::BeadEndLedOut,
        Code::BodyEmptied,
        Code::BooleanFailed,
        Code::BodyConsumed,
        Code::ReleaseNotReady,
        Code::NothingToRelease,
        Code::ReleasePending,
        Code::ReleaseFolderUnsafe,
        Code::ReleaseTagClash,
        Code::ReviewUnauthenticated,
        Code::ReviewNoRemote,
        Code::ReviewUnreachable,
        Code::ReviewNotInstalled,
        Code::ReviewNotFound,
        Code::ReviewForbidden,
        Code::ReviewPending,
        Code::ReviewHeadMoved,
        Code::ReviewBaseMoved,
        Code::ReviewForkNotInstalled,
        Code::ReviewLimitExceeded,
        Code::ReviewReferenceInvalid,
        Code::ReviewFailed,
        Code::TargetsMixed,
        Code::EdgeListedTwice,
        Code::BlendFailed,
        Code::WrongPartKind,
        Code::AssemblyCycle,
        Code::LabelNotFound,
        Code::LabelNotOfficial,
        Code::InstanceNotReleased,
        Code::InsertCycle,
        Code::InsertSourceEmpty,
        Code::InsertSourceFailed,
        Code::InsertObsolete,
        Code::InsertBehind,
        Code::InsertNotReleased,
        Code::BodyDeleted,
        Code::InstanceFixed,
        Code::ConnectorUnsupported,
        Code::AssemblyUnsolved,
        Code::AssemblyOverconstrained,
        Code::MateOutOfLimits,
        Code::ImportFileMissing,
        Code::ImportFileChanged,
        Code::StepUnreadable,
        Code::ImportProductMissing,
        Code::ImportBodyMissing,
        Code::ImportExternalMissing,
        Code::ImportExternalAmbiguous,
        Code::ImportFailed,
        Code::ExportFailed,
        Code::ExportUnrepresentable,
        Code::ReviewNotInBeta,
        Code::ReviewInvalidRequest,
        Code::ReviewMergeUnavailable,
        Code::ReviewGithubUnreachable,
        Code::BomItemMissing,
        Code::BomItemDuplicate,
        Code::BomItemUnused,
        Code::MeasureFailed,
        Code::ViewNotFound,
        Code::AppearanceUnresolved,
        Code::ExplodeNotFound,
        Code::ExplodeUnresolved,
        Code::MotionNotFound,
        Code::MotionUnresolved,
        Code::MotionPastLimit,
        Code::MotionBlocked,
        Code::MotionInterferes,
        Code::LibraryMissing,
        Code::LibraryNested,
        Code::LibraryUnitInvalid,
        Code::LibraryPinInvalid,
        Code::LibraryGraphicInvalid,
        Code::LibraryOutOfRange,
        Code::LibraryPadInvalid,
        Code::LibraryLayerUnknown,
        Code::LibraryCourtyardMissing,
        Code::ModelFileMissing,
        Code::ModelFileChanged,
        Code::ModelUnreadable,
        Code::PinNotFound,
        Code::PinWithoutPad,
        Code::PadWithoutPin,
        Code::PadMappedTwice,
        Code::BlockCycle,
        Code::PortNotFound,
        Code::NetNotFound,
        Code::NetAmbiguous,
        Code::BusMemberDuplicate,
        Code::BusWidthMismatch,
        Code::BusPortUnmapped,
        Code::BusMemberUnused,
        Code::HarnessInvalid,
        Code::HarnessTypeMismatch,
        Code::HarnessMemberMissing,
        Code::HarnessMemberExtra,
        Code::HarnessPortUnmapped,
        Code::SchHarnessUnbundled,
        Code::NetNameDuplicate,
        Code::NetHasPins,
        Code::PinConflict,
        Code::PowerUndriven,
        Code::PinUnconnected,
        Code::NcConnected,
        Code::NetSinglePin,
        Code::InputUndriven,
        Code::RefdesDuplicate,
        Code::RefdesMissing,
        Code::FootprintMissing,
        Code::PairUnmatched,
        Code::IntentConflict,
        Code::LibraryFault,
        Code::WaiverUnused,
        Code::KicadUnreadable,
        Code::KicadLegacyUnsupported,
        Code::ImportIgnored,
        Code::ImportRounded,
        Code::ImportPowerSkipped,
        Code::ImportDemorganDropped,
        Code::ImportLayerUnmapped,
        Code::ImportModelSkipped,
        Code::ImportUnresolved,
        Code::ImportFootprintKept,
        Code::ImportVersionNewer,
        Code::ImportExists,
        Code::ImportNotFound,
        Code::ImportIdTaken,
        Code::ImportUnsupported,
        Code::ImportDropped,
        Code::ImportRuleDropped,
        Code::ImportViaInPad,
        Code::ImportBlindVias,
        Code::ImportSymbolDiffers,
        Code::ImportSimModelDropped,
        Code::ImportPartMoved,
        Code::ImportFootprintMissing,
        Code::ImportImplicitPower,
        Code::ImportRenamed,
        Code::ImportStackupGuessed,
        Code::ImportNetlistDiffers,
        Code::ImportUnreadable,
        Code::ImportCodepageAssumed,
        Code::ImportConnectionAmbiguous,
        Code::ImportScopeAmbiguous,
        Code::ImportShapeAsPour,
        Code::ImportFeatureDropped,
        Code::ImportViaNetInferred,
        Code::ImportJoinMissing,
        Code::WatchUnavailable,
        Code::MemoryBudgetTooSmall,
        Code::ExportMeshFaults,
        Code::ExportTooLarge,
        Code::NotABoard,
        Code::OdbUnreadable,
        Code::OdbVersionUnsupported,
        Code::OdbStepAmbiguous,
        Code::OdbStepNotFound,
        Code::ArchiveUnsafe,
        Code::BoardInputMissing,
        Code::BoardInputChanged,
        Code::OdbLayerUnreadable,
        Code::OdbSymbolUnknown,
        Code::OdbSymbolCycle,
        Code::OdbComponentInvalid,
        Code::OdbEdaInvalid,
        Code::OdbFileInvalid,
        Code::OdbIgnored,
        Code::OdbRounded,
        Code::OdbArcInconsistent,
        Code::OdbFontMissingChar,
        Code::OdbTextDynamic,
        Code::OdbBarcodeSkipped,
        Code::OdbInfoMissing,
        Code::NetOpen,
        Code::NetShort,
        Code::NetlistPointOffCopper,
        Code::NetClaimMismatch,
        Code::NetlistFromPins,
        Code::NetlistMissing,
        Code::CopperIncomplete,
        Code::CopperContactUncertain,
        Code::CacheRemoteUnreachable,
        Code::CacheRemoteRefused,
        Code::CacheEntryBad,
        Code::WorktreeNotFound,
        Code::WorktreeDirty,
        Code::CheckoutDirty,
        Code::BranchInWorktree,
        Code::MergeInProgress,
        Code::GitFailed,
        Code::DependencyInvalid,
        Code::DependencyMissing,
        Code::DependencyNotFetched,
        Code::DependencyFetchFailed,
        Code::DependencyUrlCredential,
        Code::DependencyProjectMismatch,
        Code::DependencyRewritten,
        Code::DependencyUnlocked,
        Code::InstanceForeignWorking,
        Code::InstanceOutdated,
        Code::LockInvalid,
        Code::LockUnused,
        Code::ProjectIdDuplicate,
        Code::LayoutStale,
        Code::LayoutInvalid,
        Code::LayoutRule,
        Code::SheetFull,
        Code::InstructionConflict,
        Code::InstructionUnresolved,
        Code::RefdesFormatInvalid,
        Code::SchCrossings,
        Code::SchBends,
        Code::SchLongWire,
        Code::SchLabelWhereWire,
        Code::SchLabelCrowded,
        Code::SchWireWhereLabel,
        Code::SchDensity,
        Code::SchFlowReversed,
        Code::SchPinOffGrid,
        Code::SchIdiomMissed,
        Code::ProjectIdMissing,
        Code::Cancelled,
        Code::ApprovalRuleInvalid,
        Code::ParameterShadows,
        Code::ParameterUnused,
        Code::DatumDegenerate,
        Code::DatumNoIntersection,
        Code::DatumAmbiguous,
        Code::ImportBudgetExceeded,
        Code::PathDisconnected,
        Code::PathNotTangent,
        Code::PathSegmentTwice,
        Code::PathBranches,
        Code::PathInvalid,
        Code::HelixInvalid,
        Code::LayoutConflict,
        Code::SchPowerSideways,
        Code::SchGroundSideways,
        Code::SchLabelVertical,
        Code::SchJog,
        Code::SchBypassApart,
        Code::SchPinNameOutside,
        Code::SchPortBent,
        Code::SchFloating,
        Code::SchResistorStyle,
        Code::SchOutOfLine,
        Code::SchBankNotInRow,
        Code::SchTopology,
        Code::SchPartFlipped,
        Code::SchWireWraps,
        Code::SweepFailed,
        Code::LoftFailed,
        Code::ShellFailed,
        Code::OffsetFailed,
        Code::MirrorFailed,
        Code::TweakFailed,
        Code::EditBudgetExceeded,
        Code::RegionUnresolved,
        Code::SheetResized,
        Code::SchPaperFit,
        Code::SchFunctionSplit,
        Code::SchRegionUntitled,
        Code::WrongBodyKind,
        Code::ParameterInvalid,
        Code::PartUnidentified,
        Code::PartUnsourced,
        Code::PartsSourceUnreachable,
        Code::PartsSourceRefused,
        Code::PartsNotFound,
        Code::PartsCacheStale,
        Code::PartsMismatch,
        Code::PartOutOfStock,
        Code::PartExtended,
        Code::PartNoData,
        Code::PartsRateLimited,
        Code::PartLifecycle,
        Code::PartsFootprintAmbiguous,
        Code::PartsPackageUnmapped,
        Code::SymbolPinsInvalid,
        Code::KicadLibraryMissing,
        Code::SheetMetalFailed,
        Code::FillFailed,
        Code::ExtractFailed,
        Code::SewFailed,
        Code::ThickenFailed,
        Code::AnnotationNotFound,
        Code::AnnotationStale,
        Code::AnnotationClaimed,
        Code::MeasureNotFound,
        Code::MeasureCheckFailed,
        Code::ParticipantMode,
        Code::ReferenceBody,
        Code::ReferenceNotSolid,
        Code::ReferenceFacesUnmeshed,
        Code::ReferenceFacesDropped,
        Code::ReferenceFacesSplit,
        Code::ReferenceUnoriented,
        Code::ExportReferenceMeshOnly,
        Code::DraftAngleVaries,
        Code::ThreadSizeMismatch,
        Code::HolePlaceOffFace,
        Code::HolePlaceAmbiguous,
        Code::ExportSheetBrepSkipped,
        Code::DrawingNotFound,
        Code::BoardDocumentNotFound,
        Code::DrawingViewFailed,
        Code::DrawingViewUncertain,
        Code::DrawingReferenceUnresolved,
        Code::DrawingReferenceNotShown,
        Code::TemplateNotFound,
        Code::DwgViewOverlap,
        Code::DwgOutside,
        Code::DwgTextOverlap,
        Code::DwgDimensionCrossing,
        Code::DwgOverallUndimensioned,
        Code::DwgDrillTableMissing,
        Code::DwgStackupMissing,
        Code::DwgBottomViewMissing,
        Code::DwgBomMissing,
        Code::DwgPartNumberMissing,
        Code::DwgFieldMissing,
        Code::PcbDecapFar,
        Code::PcbIdiomApart,
        Code::PcbRotationMixed,
        Code::PcbPin1Inconsistent,
        Code::PcbOffGrid,
        Code::PcbOutOfLine,
        Code::PcbConnectorInward,
        Code::PcbCrowded,
        Code::PcbAccessBlocked,
        Code::PcbDetour,
        Code::PcbBends,
        Code::PcbJog,
        Code::PcbRightAngle,
        Code::PcbOffaxisEntry,
        Code::PcbViaNearPad,
        Code::PcbUnderPart,
        Code::PcbViasPerNet,
        Code::PcbSplitCrossing,
        Code::PcbUnreferenced,
        Code::PcbWidthForCurrent,
        Code::PcbPlaneFragmented,
        Code::PcbSwissCheese,
        Code::PcbCopperImbalance,
        Code::PcbStitchingSparse,
        Code::PcbDesignatorFar,
        Code::PcbDesignatorStyle,
        Code::PcbPolarityMarkMissing,
        Code::PcbBoardTextMissing,
        Code::PackagesFormatUnknown,
        Code::PackageFailed,
        Code::PackageInvalid,
        Code::ReleaseObsolete,
        Code::SchOffSheetLocal,
        Code::SchBusUnbundled,
        Code::StandardsInvalid,
        Code::SymPinOffGrid,
        Code::SymPinSide,
        Code::SymPinInward,
        Code::SymPinGroup,
        Code::SymPinLength,
        Code::SymShape,
        Code::SymBodyMargin,
        Code::SymUnits,
        Code::SymActiveLow,
        Code::StyleInvalid,
        Code::StyleLocked,
        Code::LintRule,
        Code::LintMandatory,
        Code::RuleInvalid,
        Code::RuleOverridden,
        Code::TitleBlockInvalid,
        Code::TitleBlockImageUnsupported,
        Code::SchContrast,
        Code::SchOverrideUnused,
        Code::SchInputFloating,
        Code::SchDecouplingMissing,
        Code::SchPullMissing,
        Code::SchLevelMismatch,
        Code::SchInputOvervoltage,
        Code::SchCapRating,
        Code::SchResistorPower,
        Code::SchRegulatorInput,
        Code::SchConnectorUnprotected,
        Code::SchTestpointMissing,
        Code::SchNameConvention,
        Code::SchPartSourcing,
        Code::AnnotateConflict,
        Code::GitattributesMissing,
        Code::GitDriversMissing,
        Code::MergeFilesLeft,
        Code::NonCanonical,
        Code::UnknownFile,
        Code::ModelOrphaned,
        Code::UnmergedPath,
        Code::GitHookMissing,
        Code::GitHookForeign,
        Code::LayoutPending,
        Code::SheetNotFound,
        Code::RefUnresolved,
        Code::RefdesClash,
        Code::NameClash,
        Code::MergeFaults,
        Code::BoardClash,
        Code::BoardUnchecked,
        Code::LayoutWhole,
        Code::BoardRedundant,
        Code::ComponentRedundant,
        Code::SamePart,
        Code::BoardNotReleased,
        Code::BoardDrcError,
        Code::ComponentNotReleased,
        Code::ComponentObsolete,
        Code::ComponentOutdated,
        Code::LibraryForeignWorking,
        Code::BomUnidentified,
        Code::BoardNotFound,
        Code::BoardExists,
        Code::BoardDesignNotFound,
        Code::BoardOutlineInvalid,
        Code::BoardOutOfRange,
        Code::BoardRefAmbiguous,
        Code::BoardReferenceNotFound,
        Code::SwapNotPlaced,
        Code::SiteNone,
        Code::FanoutNone,
        Code::BoardFootprintUnsupported,
        Code::BoardEdgeCutOutside,
        Code::McadStale,
        Code::ModelProjectMissing,
        Code::MesherNotInstalled,
        Code::MesherFailed,
        Code::PcbaUnreadable,
        Code::PcbaFormatTooNew,
        Code::PcbaModelMissing,
        Code::PcbaModelChanged,
        Code::PcbaModelScaled,
        Code::PcbaPartNotFound,
        Code::PcbaModelEmpty,
        Code::EnvelopeFaceNotPlanar,
        Code::EnvelopeSketchNotParallel,
        Code::EnvelopeLoopOpen,
        Code::EnvelopeKeepoutOpen,
        Code::EnvelopeStale,
        Code::EnvelopeUnreadable,
        Code::EnvelopeFormatTooNew,
        Code::McadOwned,
        Code::EnvelopeUnapplied,
        Code::EnvelopeThicknessUnknown,
        Code::EnvelopeThicknessDiffers,
        Code::DrcKeepoutHeight,
        Code::KeepoutHeightUnknown,
        Code::BoardTextMissingGlyph,
        Code::BoardNetNotFound,
        Code::BoardUnplaced,
        Code::BoardPlacementOrphan,
        Code::DrcClearance,
        Code::DrcMaskClearance,
        Code::DrcSameNetSpacing,
        Code::DrcViaInPad,
        Code::DrcMaskSliver,
        Code::DrcMaskOnPad,
        Code::DrcPasteForbidden,
        Code::DrcPasteOffPad,
        Code::DrcTrackWidth,
        Code::DrcDrill,
        Code::DrcAnnularRing,
        Code::DrcHoleSpacing,
        Code::DrcEdgeClearance,
        Code::DrcCourtyardOverlap,
        Code::DrcComponentSpacing,
        Code::PlacementOrientation,
        Code::PlacementSide,
        Code::RoomOutside,
        Code::RoomIntruder,
        Code::DrcUnderPart,
        Code::JumperStateMismatch,
        Code::DrcCourtyardOpen,
        Code::SilkRefOverlap,
        Code::BoardStackupInvalid,
        Code::BoardLayerNotFound,
        Code::DrcViaSpan,
        Code::DrcConnectOffCentre,
        Code::DrcHoleClearance,
        Code::BoardClassNotFound,
        Code::BoardRoomNotFound,
        Code::PartClassNotFound,
        Code::ViaStyleNotFound,
        Code::LibcompJumperNotJumper,
        Code::BoardPresetNotFound,
        Code::PresetLayersMismatch,
        Code::BoardStackupUnoffered,
        Code::BoardOutlineMarkStale,
        Code::StackupRole,
        Code::StackupPlaneEmpty,
        Code::RuleScopeUnreliable,
        Code::RuleScopeEmpty,
        Code::KeptCheckDiffered,
        Code::RuleBelowPreset,
        Code::WaiverExceeded,
        Code::FindingNotFound,
        Code::FindingNotWaivable,
        Code::PresetInUse,
        Code::PlacementConstraintUnmet,
        Code::PlacementNoRoom,
        Code::DrcKeepout,
        Code::BoardContourInvalid,
        Code::PourEmpty,
        Code::PourThermalStarved,
        Code::PourNeck,
        Code::CopperAntenna,
        Code::CopperAcuteAngle,
        Code::CopperSliver,
        Code::DrcLayerPair,
        Code::DrcNeck,
        Code::RouteLayer,
        Code::DrcViaStyle,
        Code::RouteViaCount,
        Code::RouteViaMatch,
        Code::RouteCorner,
        Code::RouteTopology,
        Code::RouteStub,
        Code::RouteExposed,
        Code::RouteParallel,
        Code::ViaStub,
        Code::DrcDelay,
        Code::DrcPairPhase,
        Code::DrcCreepage,
        Code::DrcLayerClearance,
        Code::TestpointStyle,
        Code::TestpointMissing,
        Code::TestpointExtra,
        Code::SmdToCorner,
        Code::SmdNeck,
        Code::SmdEntry,
        Code::SmdToPlane,
        Code::RouteBlocked,
        Code::RouteAmbiguous,
        Code::RouteNoRoom,
        Code::RouteNetMismatch,
        Code::RouteCrosses,
        Code::BoardLayerEmpty,
        Code::SilkOffBoard,
        Code::SilkOverPad,
        Code::SilkOverVia,
        Code::SilkOverlap,
        Code::SilkTextSmall,
        Code::DesignatorUnreadable,
        Code::DesignatorUnderPart,
        Code::PairCrossed,
        Code::PairNotFound,
        Code::TuneNoRoom,
        Code::TuneShort,
        Code::DrcPairGap,
        Code::DrcPairUncoupled,
        Code::DrcPairSkew,
        Code::DrcLength,
        Code::DrcImpedance,
        Code::DrcReferenceVoid,
        Code::DrcReferenceSplit,
        Code::ImpedanceUnreachable,
        Code::ImpedanceNoData,
        Code::ImpedanceOutOfRange,
        Code::FootprintPadsOverlap,
        Code::FootprintPadNumberRepeated,
        Code::FootprintCourtyardOpen,
        Code::FootprintNoReference,
        Code::FootprintPadUnmapped,
        Code::DrcFailed,
        Code::ItemNotFound,
        Code::ItemClassUnknown,
        Code::PartNumberUnschemed,
        Code::PartNumberDuplicateElsewhere,
        Code::ItemLinkDuplicate,
        Code::ItemLinkUnresolved,
        Code::ItemNumberMismatch,
        Code::ItemPcbaMismatch,
        Code::ComponentUnsourced,
        Code::ComponentSeriesUnsupported,
        Code::FastenerPartChanged,
        Code::AmlComponentMissing,
        Code::ComponentsSourceUnreachable,
        Code::ComponentsSourceRefused,
        Code::ComponentsCacheStale,
        Code::HoleUnfastened,
        Code::FastenerUnholed,
        Code::FastenerShort,
        Code::FastenerLong,
        Code::FastenerSizeMismatch,
        Code::FastenerMisaligned,
        Code::FastenerCannotCheck,
        Code::FastenerNoLength,
        Code::FastenerNeedsNut,
        Code::BomUnlinked,
        Code::BomLineTwice,
        Code::BomUnread,
        Code::BomUncounted,
        Code::BomCycle,
        Code::BomAmountMissing,
        Code::ImportConflict,
        Code::ImportMissing,
        Code::ImportAmlIncomplete,
        Code::ImportMappingInvalid,
        Code::DocumentNotFound,
        Code::DocumentBytesMissing,
        Code::DocumentBytesChanged,
        Code::DocumentFileUnknown,
        Code::DocumentLarge,
        Code::DocumentTooLarge,
        Code::DocumentMissing,
        Code::DocumentUnresolved,
        Code::DocumentInUse,
        Code::DocumentReleased,
        Code::DocumentUnreleased,
        Code::DocumentNotUploaded,
        Code::DriveNotConnected,
        Code::DriveFileUnavailable,
        Code::ItemHistoryLabelForeign,
        Code::PartNumberTaken,
        Code::LedgerUnavailable,
        Code::EcoNotFound,
        Code::EcoUncovered,
        Code::EcoAffectedMissing,
        Code::EcoAffectedUnchanged,
        Code::EcoDispositionMissing,
        Code::EcoRowUnknown,
        Code::EcoNumberDuplicate,
        Code::EcoImplementedChanged,
        Code::ComplianceRegulationUnknown,
        Code::ComplianceRegulationInUse,
        Code::ComplianceConflict,
        Code::ComplianceUndeclared,
        Code::ComplianceEvidenceExpired,
        Code::ComplianceEvidenceExpiring,
        Code::ComplianceEvidenceMissing,
        Code::CostCurrencyMissing,
        Code::EcoUnapproved,
        Code::EcoAttestationInvalid,
        Code::EcoAttestationMissing,
        Code::EcoAttestationRevoked,
        Code::EcoAttestationUnknown,
        Code::ReviewEcoNotAuthor,
        Code::ReviewSelfNotAllowed,
        Code::UndoReleased,
        Code::RequestTemplateDiffers,
        Code::CopperDangling,
        Code::SimModelNotFound,
        Code::SimModelAmbiguous,
        Code::SimModelPath,
        Code::SimModelEncrypted,
        Code::SimModelUnsupported,
        Code::SimPinMap,
        Code::SimValueInvalid,
        Code::SimParse,
        Code::SimUndefined,
        Code::SimNoConvergence,
        Code::SimTimestepTooSmall,
        Code::SimSingular,
        Code::SimCapExceeded,
        Code::SimMeasure,
        Code::SimFailed,
        Code::SimModelMissing,
        Code::SimNetNotFound,
        Code::SimNetTied,
        Code::SimUnsettled,
        Code::SiTouchstoneParse,
        Code::SiTouchstoneUnsupported,
        Code::SiNetworkInvalid,
        Code::SiSingular,
        Code::SiCapExceeded,
        Code::SiPortMap,
        Code::SiImpedance,
        Code::SiReturnLoss,
        Code::SiInsertionLoss,
        Code::SiStub,
        Code::SiSkew,
        Code::SiOvershoot,
        Code::SiUndershoot,
        Code::SiSignalTop,
        Code::SiSignalBase,
        Code::SiFlightTime,
        Code::SiSlope,
        Code::SiOpen,
        Code::SiOutOfRange,
        Code::SiNotPassive,
        Code::SiNotCausal,
        Code::PiIrDrop,
        Code::PiCurrentDensity,
        Code::PiDecouplingFar,
        Code::PiNoData,
        Code::PiUnconverged,
        Code::ReviewBusPullup,
        Code::ReviewResetFloating,
        Code::ReviewRegulatorCaps,
        Code::ReviewCrystalLoad,
        Code::ReviewUsbCCc,
        Code::ReviewConnectorEsd,
        Code::ReviewUnusedInput,
        Code::ReviewLedCurrent,
        Code::ReviewDividerRatio,
        Code::ReviewChecklist,
        Code::ReviewNote,
        Code::ReviewStale,
        Code::ReviewNotReady,
        Code::ReviewRecordNotFound,
        Code::CommentNotFound,
        Code::CommentNotOpen,
        Code::CommentStale,
        Code::CommentOutdated,
        Code::AssumptionOpen,
        Code::QueryInvalid,
        Code::FieldUnbounded,
        Code::FieldTooLarge,
        Code::ExportFieldUnsupported,
        Code::EnsureEmptiesPart,
        Code::NoteTooLong,
        Code::TitleBlockPropertyUnset,
        Code::ReleaseBranchMissing,
        Code::ReferenceQueryEmpty,
        Code::ReferenceQueryAmbiguous,
        Code::ManufactureNotSheet,
        Code::ManufactureNeedsDrawing,
        Code::ManufactureUnreleased,
        Code::ManufactureNoMaterial,
        Code::ManufactureInsertsDiffer,
        Code::MassUncertain,
        Code::FontMissing,
        Code::FontMismatch,
        Code::FontUnsupported,
        Code::GlyphMissing,
        Code::TextIslands,
        Code::AmbiguousRef,
        Code::RefSpelling,
        Code::Busy,
    ];

    /// The CLI's exit code: 1 the agent can fix it, 2 usage, 3 not a
    /// usable project, 4 not the agent's fault.
    pub fn exit_code(self) -> u8 {
        match self {
            Code::Usage => 2,
            Code::ProjectNotFound | Code::FormatTooNew | Code::ProjectDamaged => 3,
            Code::Io
            | Code::Daemon
            | Code::Busy
            | Code::Internal
            | Code::AppNotInstalled
            | Code::AppFailed
            | Code::MesherNotInstalled
            | Code::ReviewUnreachable
            | Code::ReviewGithubUnreachable
            | Code::ReviewFailed
            | Code::CacheRemoteUnreachable
            | Code::DependencyFetchFailed
            | Code::PartsSourceUnreachable
            | Code::ComponentsSourceUnreachable
            | Code::PartsRateLimited
            | Code::Cancelled
            | Code::LedgerUnavailable
            | Code::DriveNotConnected => 4,
            _ => 1,
        }
    }

    /// The keys this code's details declare, beside the common ones
    /// ([`details::COMMON`]); `None` while it is undeclared (design 698).
    pub fn keys(self) -> Option<&'static [details::Key]> {
        details::keys(self)
    }
}

/// An error with a stable code, a message for people, and structured
/// details for agents.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Error {
    pub code: Code,
    pub message: String,
    #[serde(default, skip_serializing_if = "Value::is_null")]
    pub details: Value,
}

impl Error {
    pub fn new(code: Code, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            details: Value::Null,
        }
    }

    /// Adds `key: value` to the details object. When `key` is an older
    /// spelling this code declares as an alias (`ref` of `reference`), the
    /// declared key gets the same value too, unless it is already there.
    ///
    /// A debug build panics here on a key `code` doesn't declare, or a
    /// value of another kind (#2848), so a test that only makes the error
    /// finds it; a release build checks nothing ([`details::check_key`]).
    #[cfg_attr(debug_assertions, track_caller)]
    pub fn with(mut self, key: &str, value: impl Serialize) -> Self {
        if !self.details.is_object() {
            self.details = json!({});
        }
        let value = serde_json::to_value(value).unwrap_or(Value::Null);
        details::check_key(self.code, key, &value);
        if let Some(of) = details::alias_of(self.code, key)
            && self.details.get(of).is_none()
        {
            self.details[of] = value.clone();
        }
        self.details[key] = value;
        self
    }

    pub fn io(path: &std::path::Path, e: &std::io::Error) -> Self {
        Self::new(Code::Io, format!("{}: {e}", path.display())).with("path", path)
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.message)
    }
}

impl std::error::Error for Error {}

pub type Result<T, E = Error> = core::result::Result<T, E>;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_ensure_that_would_empty_a_part_exits_one() {
        let c = Code::EnsureEmptiesPart;
        assert_eq!(json!(c), json!("ensure_empties_part"));
        assert_eq!(c.exit_code(), 1);
        assert!(Code::ALL.contains(&c));
    }

    #[test]
    fn a_reference_query_that_fails_exits_one() {
        for (c, name) in [
            (Code::ReferenceQueryEmpty, "reference_query_empty"),
            (Code::ReferenceQueryAmbiguous, "reference_query_ambiguous"),
        ] {
            assert_eq!(json!(c), json!(name));
            assert_eq!(c.exit_code(), 1);
            assert!(Code::ALL.contains(&c));
        }
    }

    #[test]
    fn a_pcbas_mismatch_is_a_code() {
        // ryuplm 10.A (#1659).
        let c: Code = serde_json::from_value(serde_json::json!("item_pcba_mismatch")).unwrap();
        assert!(Code::ALL.contains(&c));
        assert_eq!(c.exit_code(), 1);
    }

    #[test]
    fn field_codes_are_declared() {
        for (c, name) in [
            (Code::FieldUnbounded, "field_unbounded"),
            (Code::FieldTooLarge, "field_too_large"),
            (Code::ExportFieldUnsupported, "export_field_unsupported"),
        ] {
            assert_eq!(json!(c), json!(name));
            assert_eq!(c.exit_code(), 1);
            assert!(Code::ALL.contains(&c));
        }
    }

    #[test]
    fn font_codes_are_declared() {
        for (c, name) in [
            (Code::FontMissing, "font_missing"),
            (Code::FontMismatch, "font_mismatch"),
            (Code::FontUnsupported, "font_unsupported"),
            (Code::GlyphMissing, "glyph_missing"),
            (Code::TextIslands, "text_islands"),
        ] {
            assert_eq!(json!(c), json!(name));
            assert_eq!(c.exit_code(), 1);
            assert!(Code::ALL.contains(&c));
            assert!(c.keys().is_some(), "{name} declares its details");
        }
    }

    #[test]
    fn fastener_placing_codes_are_declared() {
        for (c, name) in [
            (Code::FastenerNoLength, "fastener_no_length"),
            (Code::FastenerNeedsNut, "fastener_needs_nut"),
        ] {
            assert_eq!(json!(c), json!(name));
            assert_eq!(c.exit_code(), 1);
            assert!(Code::ALL.contains(&c));
            assert!(c.keys().is_some(), "{name} declares its details");
        }
    }

    #[test]
    fn manufacture_codes_are_declared() {
        for (c, name) in [
            (Code::ManufactureNotSheet, "manufacture_not_sheet"),
            (Code::ManufactureNeedsDrawing, "manufacture_needs_drawing"),
            (Code::ManufactureUnreleased, "manufacture_unreleased"),
            (Code::ManufactureNoMaterial, "manufacture_no_material"),
            (Code::ManufactureInsertsDiffer, "manufacture_inserts_differ"),
            (Code::MassUncertain, "mass_uncertain"),
        ] {
            assert_eq!(json!(c), json!(name));
            assert_eq!(c.exit_code(), 1);
            assert!(Code::ALL.contains(&c));
            assert!(c.keys().is_some(), "{name} declares its details");
        }
    }

    #[test]
    fn fastener_check_codes_are_declared() {
        for (c, name) in [
            (Code::HoleUnfastened, "hole_unfastened"),
            (Code::FastenerUnholed, "fastener_unholed"),
            (Code::FastenerShort, "fastener_short"),
            (Code::FastenerLong, "fastener_long"),
            (Code::FastenerSizeMismatch, "fastener_size_mismatch"),
            (Code::FastenerMisaligned, "fastener_misaligned"),
            (Code::FastenerCannotCheck, "fastener_cannot_check"),
        ] {
            assert_eq!(json!(c), json!(name));
            assert_eq!(c.exit_code(), 1);
            assert!(Code::ALL.contains(&c));
            assert!(c.keys().is_some(), "{name} declares its details");
        }
    }

    #[test]
    fn component_parts_codes_are_declared() {
        for (c, name) in [
            (Code::ComponentUnsourced, "component_unsourced"),
            (
                Code::ComponentSeriesUnsupported,
                "component_series_unsupported",
            ),
            (Code::FastenerPartChanged, "fastener_part_changed"),
            (Code::AmlComponentMissing, "aml_component_missing"),
        ] {
            assert_eq!(json!(c), json!(name));
            assert_eq!(c.exit_code(), 1);
            assert!(c.keys().is_some(), "{name} declares its details");
        }
    }

    #[test]
    fn catalogue_connector_codes_are_declared() {
        for (c, name, exit) in [
            (
                Code::ComponentsSourceUnreachable,
                "components_source_unreachable",
                4,
            ),
            (
                Code::ComponentsSourceRefused,
                "components_source_refused",
                1,
            ),
            (Code::ComponentsCacheStale, "components_cache_stale", 1),
        ] {
            assert_eq!(json!(c), json!(name));
            assert_eq!(c.exit_code(), exit, "{name}");
            assert!(Code::ALL.contains(&c), "{name} in ALL");
            assert!(c.keys().is_some(), "{name} declares its details");
        }
        // needs_component_data names the series' catalogue PDF, and an
        // unsupported part number the series it read and those decoded.
        let keys =
            |c: Code| -> Vec<&'static str> { c.keys().unwrap().iter().map(|k| k.name).collect() };
        assert!(keys(Code::InvalidParam).contains(&"datasheet"));
        let s = keys(Code::ComponentSeriesUnsupported);
        assert!(s.contains(&"series") && s.contains(&"decoded"), "{s:?}");
    }

    #[test]
    fn board_codes() {
        for (c, s) in [
            (Code::BoardNotFound, "board_not_found"),
            (Code::BoardExists, "board_exists"),
            (Code::BoardDesignNotFound, "board_design_not_found"),
            (Code::BoardOutlineInvalid, "board_outline_invalid"),
            (Code::BoardOutOfRange, "board_out_of_range"),
            (Code::BoardRefAmbiguous, "board_ref_ambiguous"),
            (Code::BoardReferenceNotFound, "board_reference_not_found"),
            (Code::SwapNotPlaced, "swap_not_placed"),
            (Code::SiteNone, "site_none"),
            (Code::FanoutNone, "fanout_none"),
            (
                Code::BoardFootprintUnsupported,
                "board_footprint_unsupported",
            ),
            (Code::BoardTextMissingGlyph, "board_text_missing_glyph"),
            (Code::BoardEdgeCutOutside, "board_edge_cut_outside"),
            (Code::McadStale, "mcad_stale"),
            (Code::ModelProjectMissing, "model_project_missing"),
            (Code::MesherFailed, "mesher_failed"),
            (Code::PcbaUnreadable, "pcba_unreadable"),
            (Code::PcbaFormatTooNew, "pcba_format_too_new"),
            (Code::PcbaModelMissing, "pcba_model_missing"),
            (Code::PcbaModelChanged, "pcba_model_changed"),
            (Code::PcbaModelScaled, "pcba_model_scaled"),
            (Code::PcbaPartNotFound, "pcba_part_not_found"),
            (Code::PcbaModelEmpty, "pcba_model_empty"),
            (Code::EnvelopeFaceNotPlanar, "envelope_face_not_planar"),
            (
                Code::EnvelopeSketchNotParallel,
                "envelope_sketch_not_parallel",
            ),
            (Code::EnvelopeLoopOpen, "envelope_loop_open"),
            (Code::EnvelopeKeepoutOpen, "envelope_keepout_open"),
            (Code::EnvelopeStale, "envelope_stale"),
            (Code::EnvelopeUnreadable, "envelope_unreadable"),
            (Code::EnvelopeFormatTooNew, "envelope_format_too_new"),
            (Code::McadOwned, "mcad_owned"),
            (Code::EnvelopeUnapplied, "envelope_unapplied"),
            (Code::EnvelopeThicknessUnknown, "envelope_thickness_unknown"),
            (Code::EnvelopeThicknessDiffers, "envelope_thickness_differs"),
            (Code::DrcKeepoutHeight, "drc_keepout_height"),
            (Code::KeepoutHeightUnknown, "keepout_height_unknown"),
        ] {
            assert_eq!(json!(c), json!(s));
            assert_eq!(c.exit_code(), 1);
        }
        // No ryucad to mesh with is this machine's, not the agent's.
        assert_eq!(
            json!(Code::MesherNotInstalled),
            json!("mesher_not_installed")
        );
        assert_eq!(Code::MesherNotInstalled.exit_code(), 4);
    }

    #[test]
    fn ledger_codes() {
        assert_eq!(json!(Code::PartNumberTaken), json!("part_number_taken"));
        assert_eq!(json!(Code::LedgerUnavailable), json!("ledger_unavailable"));
        assert_eq!(Code::PartNumberTaken.exit_code(), 1);
        assert_eq!(Code::LedgerUnavailable.exit_code(), 4);
        let at = Code::ALL
            .iter()
            .position(|c| *c == Code::PartNumberTaken)
            .unwrap();
        assert_eq!(
            &Code::ALL[at..at + 2],
            &[Code::PartNumberTaken, Code::LedgerUnavailable]
        );
    }

    #[test]
    fn undo_codes() {
        assert_eq!(json!(Code::UndoReleased), json!("undo_released"));
        assert_eq!(Code::UndoReleased.exit_code(), 1);
        assert!(Code::ALL.contains(&Code::UndoReleased));
    }

    #[test]
    fn store_and_drive_codes() {
        for (c, s, exit) in [
            (Code::DocumentNotUploaded, "document_not_uploaded", 1),
            (Code::DriveNotConnected, "drive_not_connected", 4),
            (Code::DriveFileUnavailable, "drive_file_unavailable", 1),
        ] {
            assert_eq!(json!(c), json!(s));
            assert_eq!(c.exit_code(), exit);
            assert!(Code::ALL.contains(&c), "{c:?} in ALL");
        }
    }

    #[test]
    fn eco_codes() {
        for (c, s) in [
            (Code::EcoNotFound, "eco_not_found"),
            (Code::EcoUncovered, "eco_uncovered"),
            (Code::EcoAffectedMissing, "eco_affected_missing"),
            (Code::EcoAffectedUnchanged, "eco_affected_unchanged"),
            (Code::EcoDispositionMissing, "eco_disposition_missing"),
            (Code::EcoRowUnknown, "eco_row_unknown"),
            (Code::EcoNumberDuplicate, "eco_number_duplicate"),
            (Code::EcoImplementedChanged, "eco_implemented_changed"),
        ] {
            assert_eq!(json!(c), json!(s));
            assert_eq!(c.exit_code(), 1);
            assert!(Code::ALL.contains(&c), "{c:?} in ALL");
            assert!(crate::error::details::keys(c).is_some(), "{c:?} declared");
        }
    }

    #[test]
    fn eco_approval_codes() {
        for (c, s) in [
            (Code::EcoUnapproved, "eco_unapproved"),
            (Code::EcoAttestationInvalid, "eco_attestation_invalid"),
            (Code::EcoAttestationMissing, "eco_attestation_missing"),
            (Code::EcoAttestationRevoked, "eco_attestation_revoked"),
            (Code::EcoAttestationUnknown, "eco_attestation_unknown"),
            (Code::ReviewEcoNotAuthor, "review_eco_not_author"),
            (Code::ReviewSelfNotAllowed, "review_self_not_allowed"),
        ] {
            assert_eq!(json!(c), json!(s));
            assert_eq!(c.exit_code(), 1);
            assert!(Code::ALL.contains(&c), "{c:?} in ALL");
            assert!(c.keys().is_some(), "{c:?} declares its details");
        }
    }

    #[test]
    fn request_codes() {
        let c = Code::RequestTemplateDiffers;
        assert_eq!(json!(c), json!("request_template_differs"));
        assert_eq!(c.exit_code(), 1);
        assert!(Code::ALL.contains(&c), "{c:?} in ALL");
        assert!(c.keys().is_some(), "{c:?} declares its details");
    }

    #[test]
    fn copper_dangling_code() {
        let c = Code::CopperDangling;
        assert_eq!(json!(c), json!("copper_dangling"));
        assert_eq!(c.exit_code(), 1);
        assert!(Code::ALL.contains(&c), "{c:?} in ALL");
        assert!(c.keys().is_some(), "{c:?} declares its details");
    }

    #[test]
    fn ryueda_3p2d_codes() {
        let c = Code::ImportFootprintKept;
        assert_eq!(json!(c), json!("import_footprint_kept"));
        assert_eq!(c.exit_code(), 1);
        assert!(Code::ALL.contains(&c), "{c:?} in ALL");
        assert!(c.keys().is_some(), "{c:?} declares its details");
    }

    #[test]
    fn ryueda_3p2c_codes() {
        for (c, s) in [
            (Code::NetAmbiguous, "net_ambiguous"),
            (Code::NoteTooLong, "note_too_long"),
            (Code::TitleBlockPropertyUnset, "title_block_property_unset"),
            (Code::ReleaseBranchMissing, "release_branch_missing"),
        ] {
            assert_eq!(json!(c), json!(s));
            assert_eq!(c.exit_code(), 1);
            assert!(Code::ALL.contains(&c), "{c:?} in ALL");
            assert!(c.keys().is_some(), "{c:?} declares its details");
        }
    }

    #[test]
    fn compliance_codes() {
        for (c, s) in [
            (
                Code::ComplianceRegulationUnknown,
                "compliance_regulation_unknown",
            ),
            (
                Code::ComplianceRegulationInUse,
                "compliance_regulation_in_use",
            ),
            (Code::ComplianceConflict, "compliance_conflict"),
            (Code::ComplianceUndeclared, "compliance_undeclared"),
            (
                Code::ComplianceEvidenceExpired,
                "compliance_evidence_expired",
            ),
            (
                Code::ComplianceEvidenceExpiring,
                "compliance_evidence_expiring",
            ),
            (
                Code::ComplianceEvidenceMissing,
                "compliance_evidence_missing",
            ),
        ] {
            assert_eq!(json!(c), json!(s));
            assert_eq!(c.exit_code(), 1);
            assert!(Code::ALL.contains(&c), "{c:?} in ALL");
            assert!(c.keys().is_some(), "{c:?} declares its details");
        }
    }

    #[test]
    fn cost_codes() {
        let c = Code::CostCurrencyMissing;
        assert_eq!(json!(c), json!("cost_currency_missing"));
        assert_eq!(c.exit_code(), 1);
        assert!(Code::ALL.contains(&c), "in ALL");
        assert!(c.keys().is_some(), "declares its details");
    }

    #[test]
    fn document_codes() {
        for (c, s) in [
            (Code::DocumentNotFound, "document_not_found"),
            (Code::DocumentBytesMissing, "document_bytes_missing"),
            (Code::DocumentBytesChanged, "document_bytes_changed"),
            (Code::DocumentFileUnknown, "document_file_unknown"),
            (Code::DocumentLarge, "document_large"),
            (Code::DocumentTooLarge, "document_too_large"),
            (Code::DocumentMissing, "document_missing"),
            (Code::DocumentUnresolved, "document_unresolved"),
            (Code::DocumentInUse, "document_in_use"),
            (Code::DocumentReleased, "document_released"),
            (Code::DocumentUnreleased, "document_unreleased"),
        ] {
            assert_eq!(json!(c), json!(s));
            assert_eq!(c.exit_code(), 1);
            assert!(Code::ALL.contains(&c), "{c:?} in ALL");
        }
    }

    #[test]
    fn catalogue_codes() {
        for (c, s) in [
            (Code::ItemNotFound, "item_not_found"),
            (Code::ItemClassUnknown, "item_class_unknown"),
            (Code::PartNumberUnschemed, "part_number_unschemed"),
            (
                Code::PartNumberDuplicateElsewhere,
                "part_number_duplicate_elsewhere",
            ),
            (Code::ItemLinkDuplicate, "item_link_duplicate"),
            (Code::ItemLinkUnresolved, "item_link_unresolved"),
            (Code::ItemNumberMismatch, "item_number_mismatch"),
            (Code::ItemPcbaMismatch, "item_pcba_mismatch"),
            (Code::ComponentUnsourced, "component_unsourced"),
            (
                Code::ComponentSeriesUnsupported,
                "component_series_unsupported",
            ),
            (Code::FastenerPartChanged, "fastener_part_changed"),
            (Code::AmlComponentMissing, "aml_component_missing"),
            (Code::BomUnlinked, "bom_unlinked"),
            (Code::BomLineTwice, "bom_line_twice"),
            (Code::BomUnread, "bom_unread"),
            (Code::BomUncounted, "bom_uncounted"),
            (Code::BomCycle, "bom_cycle"),
            (Code::BomAmountMissing, "bom_amount_missing"),
            (Code::ImportConflict, "import_conflict"),
            (Code::ImportMissing, "import_missing"),
            (Code::ImportAmlIncomplete, "import_aml_incomplete"),
            (Code::ImportMappingInvalid, "import_mapping_invalid"),
            (Code::ItemHistoryLabelForeign, "item_history_label_foreign"),
            (Code::BomItemMissing, "bom_item_missing"),
        ] {
            assert_eq!(json!(c), json!(s));
            assert_eq!(c.exit_code(), 1);
            assert!(Code::ALL.contains(&c), "{c:?} in ALL");
        }
    }

    #[test]
    fn route_and_drc_codes() {
        for (c, s) in [
            (Code::BoardNetNotFound, "board_net_not_found"),
            (Code::BoardUnplaced, "board_unplaced"),
            (Code::BoardPlacementOrphan, "board_placement_orphan"),
            (Code::DrcClearance, "drc_clearance"),
            (Code::DrcMaskClearance, "drc_mask_clearance"),
            (Code::DrcSameNetSpacing, "drc_same_net_spacing"),
            (Code::DrcViaInPad, "drc_via_in_pad"),
            (Code::DrcTrackWidth, "drc_track_width"),
            (Code::DrcDrill, "drc_drill"),
            (Code::DrcAnnularRing, "drc_annular_ring"),
            (Code::DrcHoleSpacing, "drc_hole_spacing"),
            (Code::DrcEdgeClearance, "drc_edge_clearance"),
            (Code::DrcCourtyardOverlap, "drc_courtyard_overlap"),
            (Code::DrcCourtyardOpen, "drc_courtyard_open"),
            (Code::SilkRefOverlap, "silk_ref_overlap"),
            (Code::DrcMaskSliver, "drc_mask_sliver"),
            (Code::DrcMaskOnPad, "drc_mask_on_pad"),
            (Code::DrcPasteForbidden, "drc_paste_forbidden"),
            (Code::DrcPasteOffPad, "drc_paste_off_pad"),
            (Code::SilkOverPad, "silk_over_pad"),
            (Code::SilkOverVia, "silk_over_via"),
            (Code::SilkOverlap, "silk_overlap"),
            (Code::SilkTextSmall, "silk_text_small"),
            (Code::DesignatorUnreadable, "designator_unreadable"),
            (Code::DesignatorUnderPart, "designator_under_part"),
        ] {
            assert_eq!(json!(c), json!(s));
            assert_eq!(c.exit_code(), 1);
            assert!(Code::ALL.contains(&c), "{c:?} in ALL");
        }
    }

    #[test]
    fn stackup_and_hole_codes() {
        for (c, s) in [
            (Code::BoardStackupInvalid, "board_stackup_invalid"),
            (Code::BoardLayerNotFound, "board_layer_not_found"),
            (Code::DrcViaSpan, "drc_via_span"),
            (Code::DrcConnectOffCentre, "drc_connect_off_centre"),
            (Code::DrcHoleClearance, "drc_hole_clearance"),
        ] {
            assert_eq!(json!(c), json!(s));
            assert_eq!(c.exit_code(), 1);
            assert!(Code::ALL.contains(&c), "{c:?} in ALL");
        }
    }

    #[test]
    fn rules_and_waiver_codes() {
        for (c, s) in [
            (Code::BoardClassNotFound, "board_class_not_found"),
            (Code::BoardPresetNotFound, "board_preset_not_found"),
            (Code::PresetLayersMismatch, "preset_layers_mismatch"),
            (Code::RuleBelowPreset, "rule_below_preset"),
            (Code::WaiverExceeded, "waiver_exceeded"),
            (Code::FindingNotFound, "finding_not_found"),
            (Code::FindingNotWaivable, "finding_not_waivable"),
            (Code::PresetInUse, "preset_in_use"),
        ] {
            assert_eq!(json!(c), json!(s));
            assert_eq!(c.exit_code(), 1);
            assert!(Code::ALL.contains(&c), "{c:?} in ALL");
        }
    }

    #[test]
    fn footprint_lint_codes() {
        for (c, s) in [
            (Code::FootprintPadsOverlap, "footprint_pads_overlap"),
            (
                Code::FootprintPadNumberRepeated,
                "footprint_pad_number_repeated",
            ),
            (Code::FootprintCourtyardOpen, "footprint_courtyard_open"),
            (Code::FootprintNoReference, "footprint_no_reference"),
            (Code::FootprintPadUnmapped, "footprint_pad_unmapped"),
        ] {
            assert_eq!(json!(c), json!(s));
            assert_eq!(c.exit_code(), 1);
            assert!(Code::ALL.contains(&c), "{c:?} in ALL");
            assert!(c.keys().is_some(), "{c:?} declares its details");
        }
    }

    #[test]
    fn pour_codes() {
        for (c, s) in [
            (Code::PourEmpty, "pour_empty"),
            (Code::PourThermalStarved, "pour_thermal_starved"),
            (Code::PourNeck, "pour_neck"),
        ] {
            assert_eq!(json!(c), json!(s));
            assert_eq!(c.exit_code(), 1);
            assert!(Code::ALL.contains(&c), "{c:?} in ALL");
        }
    }

    fn copper_codes() -> Vec<(Code, &'static str)> {
        vec![
            (Code::CopperAntenna, "copper_antenna"),
            (Code::CopperAcuteAngle, "copper_acute_angle"),
            (Code::CopperSliver, "copper_sliver"),
            (Code::DrcLayerPair, "drc_layer_pair"),
            (Code::DrcNeck, "drc_neck"),
            (Code::RouteLayer, "route_layer"),
            (Code::DrcViaStyle, "drc_via_style"),
            (Code::RouteViaCount, "route_via_count"),
            (Code::RouteViaMatch, "route_via_match"),
            (Code::RouteCorner, "route_corner"),
            (Code::RouteTopology, "route_topology"),
            (Code::RouteStub, "route_stub"),
            (Code::RouteExposed, "route_exposed"),
            (Code::RouteParallel, "route_parallel"),
            (Code::ViaStub, "via_stub"),
            (Code::DrcDelay, "drc_delay"),
            (Code::DrcPairPhase, "drc_pair_phase"),
            (Code::DrcCreepage, "drc_creepage"),
            (Code::DrcLayerClearance, "drc_layer_clearance"),
            (Code::TestpointStyle, "testpoint_style"),
            (Code::TestpointMissing, "testpoint_missing"),
            (Code::TestpointExtra, "testpoint_extra"),
            (Code::SmdToCorner, "smd_to_corner"),
            (Code::SmdNeck, "smd_neck"),
            (Code::SmdEntry, "smd_entry"),
            (Code::SmdToPlane, "smd_to_plane"),
        ]
    }

    #[test]
    fn copper_and_smt_codes_are_named_findings_with_details() {
        for (c, name) in copper_codes() {
            assert_eq!(serde_json::to_value(c).unwrap(), serde_json::json!(name));
            assert_eq!(c.exit_code(), 1, "{name}");
            assert!(Code::ALL.contains(&c), "{name}");
            assert!(c.keys().is_some(), "{name} declares its details");
        }
    }

    #[test]
    fn route_codes() {
        for (c, s) in [
            (Code::RouteBlocked, "route_blocked"),
            (Code::RouteAmbiguous, "route_ambiguous"),
            (Code::RouteNoRoom, "route_no_room"),
            (Code::RouteNetMismatch, "route_net_mismatch"),
            (Code::RouteCrosses, "route_crosses"),
            (Code::BoardLayerEmpty, "board_layer_empty"),
            (Code::SilkOffBoard, "silk_off_board"),
        ] {
            assert_eq!(json!(c), json!(s));
            assert_eq!(c.exit_code(), 1);
            assert!(Code::ALL.contains(&c), "{c:?} in ALL");
            assert!(c.keys().is_some(), "{c:?} declares its details");
        }
        let keys = Code::RouteBlocked.keys().unwrap();
        assert!(
            keys.iter().any(|k| k.name == "chain"),
            "route_blocked names its chain"
        );
    }

    #[test]
    fn simulation_model_codes() {
        for (c, s) in [
            (Code::SimModelNotFound, "sim_model_not_found"),
            (Code::SimModelAmbiguous, "sim_model_ambiguous"),
            (Code::SimModelPath, "sim_model_path"),
            (Code::SimModelEncrypted, "sim_model_encrypted"),
            (Code::SimModelUnsupported, "sim_model_unsupported"),
            (Code::SimPinMap, "sim_pin_map"),
            (Code::SimValueInvalid, "sim_value_invalid"),
            (Code::ImportSimModelDropped, "import_sim_model_dropped"),
        ] {
            assert_eq!(json!(c), json!(s));
            assert_eq!(c.exit_code(), 1);
            assert!(Code::ALL.contains(&c), "{c:?} in ALL");
            assert!(c.keys().is_some(), "{c:?} declares its details");
        }
    }

    #[test]
    fn design_review_codes() {
        for (c, s) in [
            (Code::ReviewBusPullup, "review_bus_pullup"),
            (Code::ReviewResetFloating, "review_reset_floating"),
            (Code::ReviewRegulatorCaps, "review_regulator_caps"),
            (Code::ReviewCrystalLoad, "review_crystal_load"),
            (Code::ReviewUsbCCc, "review_usb_c_cc"),
            (Code::ReviewConnectorEsd, "review_connector_esd"),
            (Code::ReviewUnusedInput, "review_unused_input"),
            (Code::ReviewLedCurrent, "review_led_current"),
            (Code::ReviewDividerRatio, "review_divider_ratio"),
            (Code::ReviewChecklist, "review_checklist"),
            (Code::ReviewNote, "review_note"),
            (Code::ReviewStale, "review_stale"),
            (Code::ReviewNotReady, "review_not_ready"),
            (Code::ReviewRecordNotFound, "review_record_not_found"),
        ] {
            assert_eq!(json!(c), json!(s));
            assert_eq!(c.exit_code(), 1);
            assert!(Code::ALL.contains(&c), "{c:?} in ALL");
            assert!(c.keys().is_some(), "{c:?} declares its details");
        }
    }

    #[test]
    fn stackup_codes() {
        for (c, s) in [
            (Code::BoardStackupUnoffered, "board_stackup_unoffered"),
            (Code::StackupRole, "stackup_role"),
            (Code::StackupPlaneEmpty, "stackup_plane_empty"),
            (Code::RuleScopeUnreliable, "rule_scope_unreliable"),
            (Code::RuleScopeEmpty, "rule_scope_empty"),
            (Code::KeptCheckDiffered, "kept_check_differed"),
        ] {
            assert_eq!(json!(c), json!(s));
            assert_eq!(c.exit_code(), 1);
            assert!(Code::ALL.contains(&c), "{c:?} in ALL");
            assert!(c.keys().is_some(), "{c:?} declares its details");
        }
    }

    #[test]
    fn query_codes() {
        let c = Code::QueryInvalid;
        assert_eq!(json!(c), json!("query_invalid"));
        assert_eq!(c.exit_code(), 1);
        assert!(Code::ALL.contains(&c), "in ALL");
        assert!(c.keys().is_some(), "declares its details");
    }

    #[test]
    fn comment_codes() {
        for (c, s) in [
            (Code::CommentNotFound, "comment_not_found"),
            (Code::CommentNotOpen, "comment_not_open"),
            (Code::CommentStale, "comment_stale"),
            (Code::CommentOutdated, "comment_outdated"),
            (Code::AssumptionOpen, "assumption_open"),
        ] {
            assert_eq!(json!(c), json!(s));
            assert_eq!(c.exit_code(), 1);
            assert!(Code::ALL.contains(&c), "{c:?} in ALL");
            assert!(c.keys().is_some(), "{c:?} declares its details");
        }
    }

    #[test]
    fn power_integrity_codes() {
        for (c, s) in [
            (Code::PiIrDrop, "pi_ir_drop"),
            (Code::PiCurrentDensity, "pi_current_density"),
            (Code::PiDecouplingFar, "pi_decoupling_far"),
            (Code::PiNoData, "pi_no_data"),
            (Code::PiUnconverged, "pi_unconverged"),
        ] {
            assert_eq!(json!(c), json!(s));
            assert_eq!(c.exit_code(), 1);
            assert!(Code::ALL.contains(&c), "{c:?} in ALL");
            assert!(c.keys().is_some(), "{c:?} declares its details");
        }
        let has = |c: Code, k: &str| c.keys().unwrap().iter().any(|x| x.name == k);
        for c in [
            Code::PiIrDrop,
            Code::PiCurrentDensity,
            Code::PiNoData,
            Code::PiUnconverged,
        ] {
            assert!(has(c, "rail"), "{c:?} names its rail");
        }
    }

    #[test]
    fn signal_integrity_codes() {
        for (c, s) in [
            (Code::SiTouchstoneParse, "si_touchstone_parse"),
            (Code::SiTouchstoneUnsupported, "si_touchstone_unsupported"),
            (Code::SiNetworkInvalid, "si_network_invalid"),
            (Code::SiSingular, "si_singular"),
            (Code::SiCapExceeded, "si_cap_exceeded"),
            (Code::SiPortMap, "si_port_map"),
            (Code::SiImpedance, "si_impedance"),
            (Code::SiReturnLoss, "si_return_loss"),
            (Code::SiInsertionLoss, "si_insertion_loss"),
            (Code::SiStub, "si_stub"),
            (Code::SiSkew, "si_skew"),
            (Code::SiOvershoot, "si_overshoot"),
            (Code::SiUndershoot, "si_undershoot"),
            (Code::SiSignalTop, "si_signal_top"),
            (Code::SiSignalBase, "si_signal_base"),
            (Code::SiFlightTime, "si_flight_time"),
            (Code::SiSlope, "si_slope"),
            (Code::SiOpen, "si_open"),
            (Code::SiOutOfRange, "si_out_of_range"),
            (Code::SiNotPassive, "si_not_passive"),
            (Code::SiNotCausal, "si_not_causal"),
        ] {
            assert_eq!(json!(c), json!(s));
            assert_eq!(c.exit_code(), 1);
            assert!(Code::ALL.contains(&c), "{c:?} in ALL");
            assert!(c.keys().is_some(), "{c:?} declares its details");
        }
        let has = |c: Code, k: &str| c.keys().unwrap().iter().any(|x| x.name == k);
        for c in [
            Code::SiImpedance,
            Code::SiReturnLoss,
            Code::SiInsertionLoss,
            Code::SiStub,
            Code::SiSkew,
            Code::SiOpen,
            Code::SiOutOfRange,
            Code::SiOvershoot,
            Code::SiUndershoot,
            Code::SiSignalTop,
            Code::SiSignalBase,
            Code::SiFlightTime,
            Code::SiSlope,
        ] {
            assert!(has(c, "channel"), "{c:?} names its channel");
        }
        for c in [
            Code::SiOvershoot,
            Code::SiUndershoot,
            Code::SiSignalTop,
            Code::SiSignalBase,
            Code::SiFlightTime,
            Code::SiSlope,
        ] {
            for k in ["measured", "limit", "unit"] {
                assert!(has(c, k), "{c:?} names its {k}");
            }
        }
        for c in [
            Code::SiTouchstoneParse,
            Code::SiNotPassive,
            Code::SiNotCausal,
        ] {
            assert!(has(c, "file"), "{c:?} names its file");
        }
    }

    #[test]
    fn simulation_run_codes() {
        for (c, s) in [
            (Code::SimParse, "sim_parse"),
            (Code::SimUndefined, "sim_undefined"),
            (Code::SimNoConvergence, "sim_no_convergence"),
            (Code::SimTimestepTooSmall, "sim_timestep_too_small"),
            (Code::SimSingular, "sim_singular"),
            (Code::SimCapExceeded, "sim_cap_exceeded"),
            (Code::SimMeasure, "sim_measure"),
            (Code::SimFailed, "sim_failed"),
            (Code::SimModelMissing, "sim_model_missing"),
            (Code::SimNetNotFound, "sim_net_not_found"),
            (Code::SimNetTied, "sim_net_tied"),
            (Code::SimUnsettled, "sim_unsettled"),
        ] {
            assert_eq!(json!(c), json!(s));
            assert_eq!(c.exit_code(), 1);
            assert!(Code::ALL.contains(&c), "{c:?} in ALL");
            assert!(c.keys().is_some(), "{c:?} declares its details");
        }
        let has = |c: Code, k: &str| c.keys().unwrap().iter().any(|x| x.name == k);
        for k in [
            "value", "min", "max", "unit", "analysis", "sim", "measure", "reason",
        ] {
            assert!(has(Code::SimMeasure, k), "sim_measure declares {k}");
        }
        for k in ["cause", "error", "sim"] {
            assert!(has(Code::SimFailed, k), "sim_failed declares {k}");
        }
        for k in ["component", "refdes", "sim"] {
            assert!(
                has(Code::SimModelMissing, k),
                "sim_model_missing declares {k}"
            );
        }
        assert!(has(Code::SimNetNotFound, "net"));
        assert!(has(Code::SimNetNotFound, "closest"));
        assert!(has(Code::SimNetNotFound, "forms"));
        for k in ["net", "left_out", "ohms", "sim"] {
            assert!(has(Code::SimNetTied, k), "sim_net_tied declares {k}");
        }
        for k in ["analysis", "max", "sim"] {
            assert!(has(Code::SimUnsettled, k), "sim_unsettled declares {k}");
        }
        // A refusal inside an included model file names it.
        for c in [
            Code::SimParse,
            Code::SimUndefined,
            Code::SimModelUnsupported,
        ] {
            assert!(has(c, "file") && has(c, "line"), "{c:?} names its file");
        }
    }

    #[test]
    fn pair_length_and_impedance_codes() {
        for (c, s) in [
            (Code::PairCrossed, "pair_crossed"),
            (Code::PairNotFound, "pair_not_found"),
            (Code::TuneNoRoom, "tune_no_room"),
            (Code::TuneShort, "tune_short"),
            (Code::DrcPairGap, "drc_pair_gap"),
            (Code::DrcPairUncoupled, "drc_pair_uncoupled"),
            (Code::DrcPairSkew, "drc_pair_skew"),
            (Code::DrcLength, "drc_length"),
            (Code::DrcImpedance, "drc_impedance"),
            (Code::DrcReferenceVoid, "drc_reference_void"),
            (Code::DrcReferenceSplit, "drc_reference_split"),
            (Code::ImpedanceUnreachable, "impedance_unreachable"),
            (Code::ImpedanceNoData, "impedance_no_data"),
            (Code::ImpedanceOutOfRange, "impedance_out_of_range"),
        ] {
            assert_eq!(json!(c), json!(s));
            assert_eq!(c.exit_code(), 1);
            assert!(Code::ALL.contains(&c), "{c:?} in ALL");
            assert!(c.keys().is_some(), "{c:?} declares its details");
        }
        let has = |c: Code, k: &str| c.keys().unwrap().iter().any(|x| x.name == k);
        assert!(has(Code::DrcPairGap, "gap_nm"));
        assert!(has(Code::DrcPairUncoupled, "uncoupled_nm"));
        assert!(has(Code::DrcPairSkew, "skew_nm"));
        assert!(has(Code::DrcLength, "length_nm"));
        assert!(has(Code::DrcImpedance, "impedance_mohm"));
        assert!(has(Code::RouteBlocked, "at"));
        assert!(has(Code::RouteBlocked, "shortfall"));
        assert!(has(Code::RouteBlocked, "vias"));
        assert!(has(Code::RouteAmbiguous, "at"));
    }

    #[test]
    fn placement_and_keepout_codes() {
        for (c, s) in [
            (Code::PlacementConstraintUnmet, "placement_constraint_unmet"),
            (Code::PlacementNoRoom, "placement_no_room"),
            (Code::DrcKeepout, "drc_keepout"),
            (Code::BoardContourInvalid, "board_contour_invalid"),
            (Code::DrcComponentSpacing, "drc_component_spacing"),
            (Code::PlacementOrientation, "placement_orientation"),
            (Code::PlacementSide, "placement_side"),
            (Code::RoomOutside, "room_outside"),
            (Code::RoomIntruder, "room_intruder"),
            (Code::DrcUnderPart, "drc_under_part"),
            (Code::JumperStateMismatch, "jumper_state_mismatch"),
            (Code::BoardRoomNotFound, "board_room_not_found"),
            (Code::PartClassNotFound, "part_class_not_found"),
            (Code::ViaStyleNotFound, "via_style_not_found"),
            (Code::LibcompJumperNotJumper, "libcomp_jumper_not_jumper"),
        ] {
            assert_eq!(json!(c), json!(s));
            assert_eq!(c.exit_code(), 1);
            assert!(Code::ALL.contains(&c), "{c:?} in ALL");
        }
    }

    #[test]
    fn export_codes() {
        assert_eq!(json!(Code::DrcFailed), json!("drc_failed"));
        assert_eq!(Code::DrcFailed.exit_code(), 1);
        assert!(Code::ALL.contains(&Code::DrcFailed));
    }

    #[test]
    fn external_reference_codes() {
        for (c, name) in [
            (Code::ImportExternalMissing, "import_external_missing"),
            (Code::ImportExternalAmbiguous, "import_external_ambiguous"),
        ] {
            assert_eq!(json!(c), json!(name));
            assert_eq!(c.exit_code(), 1, "{name}");
        }
    }

    #[test]
    fn part_data_codes() {
        assert_eq!(json!(Code::ParameterInvalid), json!("parameter_invalid"));
        assert_eq!(json!(Code::PartUnidentified), json!("part_unidentified"));
        assert_eq!(json!(Code::PartUnsourced), json!("part_unsourced"));
        assert_eq!(Code::ParameterInvalid.exit_code(), 1);
        assert_eq!(Code::PartUnsourced.exit_code(), 1);
        for (code, name, exit) in [
            (Code::PartsSourceUnreachable, "parts_source_unreachable", 4),
            (Code::PartsSourceRefused, "parts_source_refused", 1),
            (Code::PartsNotFound, "parts_not_found", 1),
            (Code::PartsCacheStale, "parts_cache_stale", 1),
            (Code::PartsMismatch, "parts_mismatch", 1),
            (Code::PartOutOfStock, "part_out_of_stock", 1),
            (Code::PartExtended, "part_extended", 1),
            (Code::PartNoData, "part_no_data", 1),
            (Code::PartsRateLimited, "parts_rate_limited", 4),
            (Code::PartLifecycle, "part_lifecycle", 1),
            (
                Code::PartsFootprintAmbiguous,
                "parts_footprint_ambiguous",
                1,
            ),
            (Code::PartsPackageUnmapped, "parts_package_unmapped", 1),
            (Code::SymbolPinsInvalid, "symbol_pins_invalid", 1),
            (Code::KicadLibraryMissing, "kicad_library_missing", 1),
        ] {
            assert_eq!(json!(code), json!(name));
            assert_eq!(code.exit_code(), exit, "{name}");
        }
    }

    #[test]
    fn measure_codes() {
        for (code, name) in [
            (Code::MeasureNotFound, "measure_not_found"),
            (Code::MeasureCheckFailed, "measure_check_failed"),
        ] {
            assert_eq!(serde_json::to_value(code).unwrap(), name);
            assert!(Code::ALL.contains(&code));
            assert_eq!(code.exit_code(), 1);
        }
        // Declared: the measurement, its value, its range and its status.
        for key in ["measure", "value", "range", "status"] {
            assert!(
                details::find(Code::MeasureCheckFailed, key).is_some(),
                "{key}"
            );
        }
    }

    #[test]
    fn annotation_codes_are_the_agents_to_fix() {
        assert_eq!(
            json!(Code::AnnotationNotFound),
            json!("annotation_not_found")
        );
        assert_eq!(json!(Code::AnnotationStale), json!("annotation_stale"));
        assert_eq!(json!(Code::AnnotationClaimed), json!("annotation_claimed"));
        assert_eq!(json!(Code::ParticipantMode), json!("participant_mode"));
        for c in [
            Code::AnnotationNotFound,
            Code::AnnotationStale,
            Code::AnnotationClaimed,
            Code::ParticipantMode,
        ] {
            assert_eq!(c.exit_code(), 1, "{c:?}");
        }
    }

    #[test]
    fn drawing_lint_codes() {
        for (c, name) in [
            (Code::DwgViewOverlap, "dwg_view_overlap"),
            (Code::DwgOutside, "dwg_outside"),
            (Code::DwgTextOverlap, "dwg_text_overlap"),
            (Code::DwgDimensionCrossing, "dwg_dimension_crossing"),
            (Code::DwgOverallUndimensioned, "dwg_overall_undimensioned"),
            (Code::DwgDrillTableMissing, "dwg_drill_table_missing"),
            (Code::DwgStackupMissing, "dwg_stackup_missing"),
            (Code::DwgBottomViewMissing, "dwg_bottom_view_missing"),
            (Code::DwgBomMissing, "dwg_bom_missing"),
            (Code::DwgPartNumberMissing, "dwg_part_number_missing"),
            (Code::DwgFieldMissing, "dwg_field_missing"),
        ] {
            assert_eq!(json!(c), json!(name));
            assert!(Code::ALL.contains(&c), "{name}");
            assert_eq!(c.exit_code(), 1, "{name}");
            assert!(c.keys().is_some(), "{name} declares its details");
        }
    }

    #[test]
    fn board_lint_codes() {
        for (c, name) in [
            (Code::PcbDecapFar, "pcb_decap_far"),
            (Code::PcbIdiomApart, "pcb_idiom_apart"),
            (Code::PcbRotationMixed, "pcb_rotation_mixed"),
            (Code::PcbPin1Inconsistent, "pcb_pin1_inconsistent"),
            (Code::PcbOffGrid, "pcb_off_grid"),
            (Code::PcbOutOfLine, "pcb_out_of_line"),
            (Code::PcbConnectorInward, "pcb_connector_inward"),
            (Code::PcbCrowded, "pcb_crowded"),
            (Code::PcbAccessBlocked, "pcb_access_blocked"),
            (Code::PcbDetour, "pcb_detour"),
            (Code::PcbBends, "pcb_bends"),
            (Code::PcbJog, "pcb_jog"),
            (Code::PcbRightAngle, "pcb_right_angle"),
            (Code::PcbOffaxisEntry, "pcb_offaxis_entry"),
            (Code::PcbViaNearPad, "pcb_via_near_pad"),
            (Code::PcbUnderPart, "pcb_under_part"),
            (Code::PcbViasPerNet, "pcb_vias_per_net"),
            (Code::PcbSplitCrossing, "pcb_split_crossing"),
            (Code::PcbUnreferenced, "pcb_unreferenced"),
            (Code::PcbWidthForCurrent, "pcb_width_for_current"),
            (Code::PcbPlaneFragmented, "pcb_plane_fragmented"),
            (Code::PcbSwissCheese, "pcb_swiss_cheese"),
            (Code::PcbCopperImbalance, "pcb_copper_imbalance"),
            (Code::PcbStitchingSparse, "pcb_stitching_sparse"),
            (Code::PcbDesignatorFar, "pcb_designator_far"),
            (Code::PcbDesignatorStyle, "pcb_designator_style"),
            (Code::PcbPolarityMarkMissing, "pcb_polarity_mark_missing"),
            (Code::PcbBoardTextMissing, "pcb_board_text_missing"),
        ] {
            assert_eq!(json!(c), json!(name));
            assert!(Code::ALL.contains(&c), "{name}");
            assert_eq!(c.exit_code(), 1, "{name}");
            assert!(c.keys().is_some(), "{name} declares its details");
        }
    }

    #[test]
    fn drawing_codes_are_the_agents_to_fix() {
        for (c, name) in [
            (Code::DrawingNotFound, "drawing_not_found"),
            (Code::BoardDocumentNotFound, "board_document_not_found"),
            (Code::DrawingViewFailed, "drawing_view_failed"),
            (Code::DrawingViewUncertain, "drawing_view_uncertain"),
            (
                Code::DrawingReferenceUnresolved,
                "drawing_reference_unresolved",
            ),
            (
                Code::DrawingReferenceNotShown,
                "drawing_reference_not_shown",
            ),
            (Code::TemplateNotFound, "template_not_found"),
        ] {
            assert_eq!(json!(c), json!(name));
            assert_eq!(c.exit_code(), 1, "{name}");
        }
    }

    #[test]
    fn package_codes_are_the_agents_to_fix() {
        for (c, name) in [
            (Code::PackagesFormatUnknown, "packages_format_unknown"),
            (Code::PackageFailed, "package_failed"),
            (Code::PackageInvalid, "package_invalid"),
            (Code::ReleaseObsolete, "release_obsolete"),
        ] {
            assert_eq!(json!(c), json!(name));
            assert_eq!(c.exit_code(), 1, "{name}");
        }
    }

    #[test]
    fn branch_codes_are_the_agents_to_fix() {
        for (c, name) in [
            (Code::CheckoutDirty, "checkout_dirty"),
            (Code::BranchInWorktree, "branch_in_worktree"),
            (Code::MergeInProgress, "merge_in_progress"),
            (Code::GitFailed, "git_failed"),
        ] {
            assert_eq!(json!(c), json!(name));
            assert_eq!(c.exit_code(), 1, "{name}");
        }
    }

    #[test]
    fn insert_codes() {
        for (c, name) in [
            (Code::InsertCycle, "insert_cycle"),
            (Code::InsertSourceEmpty, "insert_source_empty"),
            (Code::InsertSourceFailed, "insert_source_failed"),
            (Code::InsertObsolete, "insert_obsolete"),
            (Code::InsertBehind, "insert_behind"),
            (Code::InsertNotReleased, "insert_not_released"),
            (Code::BodyDeleted, "body_deleted"),
        ] {
            assert_eq!(json!(c), json!(name));
            assert_eq!(c.exit_code(), 1, "{name}");
        }
    }

    #[test]
    fn feature_no_effect_is_a_declared_warning_code() {
        // ryucad 36 (#816): a tool that changed nothing is a warning of
        // its own; `operation_no_effect` stays the error it was.
        assert_eq!(json!(Code::FeatureNoEffect), json!("feature_no_effect"));
        assert_eq!(Code::FeatureNoEffect.exit_code(), 1);
        let keys: Vec<&str> = Code::FeatureNoEffect
            .keys()
            .expect("declared")
            .iter()
            .map(|k| k.name)
            .collect();
        for k in [
            "feature",
            "target",
            "operation",
            "tool",
            "point",
            "seed",
            "instance",
        ] {
            assert!(keys.contains(&k), "{k}");
        }
    }

    #[test]
    fn reference_codes() {
        for (c, name) in [
            (Code::ReferenceSplit, "reference_split"),
            (Code::ReferenceFollowed, "reference_followed"),
            (Code::ReferenceBody, "reference_body"),
            (Code::ReferenceNotSolid, "reference_not_solid"),
            (Code::ReferenceFacesUnmeshed, "reference_faces_unmeshed"),
            (Code::ReferenceFacesDropped, "reference_faces_dropped"),
            (Code::ReferenceFacesSplit, "reference_faces_split"),
            (Code::ReferenceUnoriented, "reference_unoriented"),
            (Code::ExportReferenceMeshOnly, "export_reference_mesh_only"),
            (Code::ExportSheetBrepSkipped, "export_sheet_brep_skipped"),
        ] {
            assert_eq!(json!(c), json!(name));
            assert_eq!(c.exit_code(), 1, "{name}");
        }
    }

    #[test]
    fn shell_and_offset_codes() {
        assert_eq!(json!(Code::ShellFailed), json!("shell_failed"));
        assert_eq!(json!(Code::OffsetFailed), json!("offset_failed"));
        assert_eq!(Code::ShellFailed.exit_code(), 1);
        assert_eq!(Code::OffsetFailed.exit_code(), 1);
    }

    #[test]
    fn draft_angle_varies_code() {
        assert_eq!(json!(Code::DraftAngleVaries), json!("draft_angle_varies"));
        assert_eq!(Code::DraftAngleVaries.exit_code(), 1);
        assert_eq!(
            json!(Code::ThreadSizeMismatch),
            json!("thread_size_mismatch")
        );
        assert_eq!(Code::ThreadSizeMismatch.exit_code(), 1);
        assert_eq!(json!(Code::HolePlaceOffFace), json!("hole_place_off_face"));
        assert_eq!(
            json!(Code::HolePlaceAmbiguous),
            json!("hole_place_ambiguous")
        );
        assert_eq!(
            Code::HolePlaceOffFace.exit_code(),
            Code::ReferenceWrongKind.exit_code()
        );
        assert_eq!(
            Code::HolePlaceAmbiguous.exit_code(),
            Code::ReferenceWrongKind.exit_code()
        );
    }

    #[test]
    fn edit_budget_code() {
        assert_eq!(
            json!(Code::EditBudgetExceeded),
            json!("edit_budget_exceeded")
        );
        assert_eq!(Code::EditBudgetExceeded.exit_code(), 1);
    }

    #[test]
    fn mirror_code() {
        assert_eq!(json!(Code::MirrorFailed), json!("mirror_failed"));
        assert_eq!(Code::MirrorFailed.exit_code(), 1);
        assert_eq!(json!(Code::TweakFailed), json!("tweak_failed"));
        assert_eq!(Code::TweakFailed.exit_code(), 1);
    }

    #[test]
    fn wrong_body_kind_code() {
        assert_eq!(json!(Code::WrongBodyKind), json!("wrong_body_kind"));
        assert_eq!(Code::WrongBodyKind.exit_code(), 1);
    }

    #[test]
    fn bead_end_led_out_is_a_declared_warning_code() {
        // ryucad 52.F (#1715): a bead end led out past an arc.
        assert_eq!(json!(Code::BeadEndLedOut), json!("bead_end_led_out"));
        assert_eq!(Code::BeadEndLedOut.exit_code(), 1);
        let keys: Vec<&str> = Code::BeadEndLedOut
            .keys()
            .expect("declared")
            .iter()
            .map(|k| k.name)
            .collect();
        for k in ["part", "feature", "end", "length"] {
            assert!(keys.contains(&k), "{k}");
        }
    }

    #[test]
    fn sheet_metal_code() {
        assert_eq!(json!(Code::SheetMetalFailed), json!("sheet_metal_failed"));
        assert_eq!(Code::SheetMetalFailed.exit_code(), 1);
    }

    #[test]
    fn surface_codes() {
        for (code, name) in [
            (Code::FillFailed, "fill_failed"),
            (Code::ExtractFailed, "extract_failed"),
            (Code::SewFailed, "sew_failed"),
            (Code::ThickenFailed, "thicken_failed"),
        ] {
            assert_eq!(json!(code), json!(name));
            assert_eq!(code.exit_code(), 1, "{name}");
        }
    }

    #[test]
    fn a_budget_exceeded_is_the_agents_to_fix() {
        assert_eq!(Code::ImportBudgetExceeded.exit_code(), 1);
        assert_eq!(
            serde_json::to_value(Code::ImportBudgetExceeded).unwrap(),
            "import_budget_exceeded"
        );
    }

    #[test]
    fn codes_serialize_as_snake_case() {
        assert_eq!(json!(Code::FormatTooNew), json!("format_too_new"));
        assert_eq!(json!(Code::InvalidJson), json!("invalid_json"));
        assert_eq!(json!(Code::ExportFailed), json!("export_failed"));
        assert_eq!(
            json!(Code::ExportUnrepresentable),
            json!("export_unrepresentable")
        );
        assert_eq!(json!(Code::BomItemMissing), json!("bom_item_missing"));
        assert_eq!(json!(Code::BomItemDuplicate), json!("bom_item_duplicate"));
        assert_eq!(json!(Code::BomItemUnused), json!("bom_item_unused"));
        assert_eq!(json!(Code::MeasureFailed), json!("measure_failed"));
        assert_eq!(json!(Code::ViewNotFound), json!("view_not_found"));
        assert_eq!(
            json!(Code::AppearanceUnresolved),
            json!("appearance_unresolved")
        );
        assert_eq!(json!(Code::ExplodeNotFound), json!("explode_not_found"));
        assert_eq!(json!(Code::ExplodeUnresolved), json!("explode_unresolved"));
        assert_eq!(json!(Code::MotionNotFound), json!("motion_not_found"));
        assert_eq!(json!(Code::MotionUnresolved), json!("motion_unresolved"));
        assert_eq!(json!(Code::MotionPastLimit), json!("motion_past_limit"));
        assert_eq!(json!(Code::MotionBlocked), json!("motion_blocked"));
        assert_eq!(json!(Code::MotionInterferes), json!("motion_interferes"));
        assert_eq!(json!(Code::LibraryMissing), json!("library_missing"));
        assert_eq!(
            json!(Code::LibraryCourtyardMissing),
            json!("library_courtyard_missing")
        );
        assert_eq!(json!(Code::ModelFileChanged), json!("model_file_changed"));
        assert_eq!(json!(Code::PadMappedTwice), json!("pad_mapped_twice"));
        assert_eq!(json!(Code::BlockCycle), json!("block_cycle"));
        assert_eq!(json!(Code::NetNameDuplicate), json!("net_name_duplicate"));
        assert_eq!(json!(Code::NcConnected), json!("nc_connected"));
        assert_eq!(json!(Code::WaiverUnused), json!("waiver_unused"));
        assert_eq!(json!(Code::KicadUnreadable), json!("kicad_unreadable"));
        assert_eq!(
            json!(Code::KicadLegacyUnsupported),
            json!("kicad_legacy_unsupported")
        );
        assert_eq!(
            json!(Code::ImportDemorganDropped),
            json!("import_demorgan_dropped")
        );
        assert_eq!(json!(Code::ImportUnresolved), json!("import_unresolved"));
        assert_eq!(Code::KicadUnreadable.exit_code(), 1);
        assert_eq!(Code::PinConflict.exit_code(), 1);
        assert_eq!(Code::LibraryNested.exit_code(), 1);
        assert_eq!(Code::PinWithoutPad.exit_code(), 1);
        assert_eq!(json!(Code::WatchUnavailable), json!("watch_unavailable"));
        assert_eq!(
            json!(Code::MemoryBudgetTooSmall),
            json!("memory_budget_too_small")
        );
        assert_eq!(json!(Code::ExportMeshFaults), json!("export_mesh_faults"));
        assert_eq!(json!(Code::ExportTooLarge), json!("export_too_large"));
        assert_eq!(json!(Code::NotABoard), json!("not_a_board"));
        assert_eq!(json!(Code::OdbUnreadable), json!("odb_unreadable"));
        assert_eq!(json!(Code::BoardInputChanged), json!("board_input_changed"));
        assert_eq!(
            json!(Code::OdbFontMissingChar),
            json!("odb_font_missing_char")
        );
        assert_eq!(json!(Code::OdbInfoMissing), json!("odb_info_missing"));
        for (c, name) in [
            (Code::NetOpen, "net_open"),
            (Code::NetShort, "net_short"),
            (Code::NetlistPointOffCopper, "netlist_point_off_copper"),
            (Code::NetClaimMismatch, "net_claim_mismatch"),
            (Code::NetlistFromPins, "netlist_from_pins"),
            (Code::NetlistMissing, "netlist_missing"),
            (Code::CopperIncomplete, "copper_incomplete"),
            (Code::CopperContactUncertain, "copper_contact_uncertain"),
        ] {
            assert_eq!(json!(c), json!(name));
            assert_eq!(c.exit_code(), 1);
        }
        assert_eq!(json!(Code::LayoutStale), json!("layout_stale"));
        assert_eq!(json!(Code::RegionUnresolved), json!("region_unresolved"));
        assert_eq!(json!(Code::SheetResized), json!("sheet_resized"));
        assert_eq!(json!(Code::SchPaperFit), json!("sch_paper_fit"));
        assert_eq!(json!(Code::SchOffSheetLocal), json!("sch_off_sheet_local"));
        assert_eq!(json!(Code::SchBusUnbundled), json!("sch_bus_unbundled"));
        assert_eq!(json!(Code::StandardsInvalid), json!("standards_invalid"));
        assert_eq!(json!(Code::SymPinOffGrid), json!("sym_pin_off_grid"));
        assert_eq!(json!(Code::SymPinSide), json!("sym_pin_side"));
        assert_eq!(json!(Code::SymPinInward), json!("sym_pin_inward"));
        assert_eq!(json!(Code::SymPinGroup), json!("sym_pin_group"));
        assert_eq!(json!(Code::SymPinLength), json!("sym_pin_length"));
        assert_eq!(json!(Code::SymShape), json!("sym_shape"));
        assert_eq!(json!(Code::SymBodyMargin), json!("sym_body_margin"));
        assert_eq!(json!(Code::SymUnits), json!("sym_units"));
        assert_eq!(json!(Code::StyleInvalid), json!("style_invalid"));
        assert_eq!(json!(Code::StyleLocked), json!("style_locked"));
        assert_eq!(json!(Code::SchContrast), json!("sch_contrast"));
        assert_eq!(json!(Code::SchOverrideUnused), json!("sch_override_unused"));
        assert_eq!(json!(Code::AnnotateConflict), json!("annotate_conflict"));
        assert_eq!(Code::AnnotateConflict.exit_code(), 1);
        for c in [Code::StyleInvalid, Code::StyleLocked, Code::SchContrast] {
            assert_eq!(c.exit_code(), 1);
        }
        for c in [Code::StandardsInvalid, Code::SymShape, Code::SymUnits] {
            assert_eq!(c.exit_code(), 1);
        }
        assert_eq!(json!(Code::SchFunctionSplit), json!("sch_function_split"));
        assert_eq!(json!(Code::SchRegionUntitled), json!("sch_region_untitled"));
        assert_eq!(json!(Code::LayoutConflict), json!("layout_conflict"));
        assert_eq!(json!(Code::SchBypassApart), json!("sch_bypass_apart"));
        assert_eq!(json!(Code::SchJog), json!("sch_jog"));
        assert_eq!(
            json!(Code::RefdesFormatInvalid),
            json!("refdes_format_invalid")
        );
        assert_eq!(
            json!(Code::SchLabelWhereWire),
            json!("sch_label_where_wire")
        );
        assert_eq!(Code::InstructionConflict.exit_code(), 1);
        assert_eq!(Code::ArchiveUnsafe.exit_code(), 1);
        assert_eq!(
            json!(Code::DependencyNotFetched),
            json!("dependency_not_fetched")
        );
        assert_eq!(
            json!(Code::InstanceForeignWorking),
            json!("instance_foreign_working")
        );
        assert_eq!(
            json!(Code::ProjectIdDuplicate),
            json!("project_id_duplicate"),
        );
        assert_eq!(json!(Code::ProjectIdMissing), json!("project_id_missing"));
        assert_eq!(json!(Code::LockUnused), json!("lock_unused"));
        assert_eq!(
            json!(Code::ApprovalRuleInvalid),
            json!("approval_rule_invalid")
        );
        assert_eq!(Code::ApprovalRuleInvalid.exit_code(), 1);
        assert_eq!(json!(Code::ParameterShadows), json!("parameter_shadows"));
        assert_eq!(Code::ParameterShadows.exit_code(), 1);
        assert_eq!(json!(Code::ParameterUnused), json!("parameter_unused"));
        assert_eq!(Code::ParameterUnused.exit_code(), 1);
        assert_eq!(Code::DependencyFetchFailed.exit_code(), 4);
        assert_eq!(Code::DependencyNotFetched.exit_code(), 1);
        assert_eq!(Code::DependencyRewritten.exit_code(), 1);
        assert_eq!(Code::BoardInputMissing.exit_code(), 1);
        assert_eq!(
            json!(Code::CacheRemoteUnreachable),
            json!("cache_remote_unreachable")
        );
        assert_eq!(
            json!(Code::CacheRemoteRefused),
            json!("cache_remote_refused")
        );
        assert_eq!(json!(Code::CacheEntryBad), json!("cache_entry_bad"));
        assert_eq!(Code::CacheRemoteUnreachable.exit_code(), 4);
        assert_eq!(Code::CacheRemoteRefused.exit_code(), 1);
        assert_eq!(json!(Code::WorktreeNotFound), json!("worktree_not_found"));
        assert_eq!(json!(Code::WorktreeDirty), json!("worktree_dirty"));
        assert_eq!(Code::WorktreeNotFound.exit_code(), 1);
        assert_eq!(Code::WorktreeDirty.exit_code(), 1);
        assert_eq!(json!(Code::DatumDegenerate), json!("datum_degenerate"));
        assert_eq!(
            json!(Code::DatumNoIntersection),
            json!("datum_no_intersection")
        );
        assert_eq!(json!(Code::DatumAmbiguous), json!("datum_ambiguous"));
        assert_eq!(Code::DatumAmbiguous.exit_code(), 1);
        assert_eq!(json!(Code::PathDisconnected), json!("path_disconnected"));
        assert_eq!(json!(Code::PathNotTangent), json!("path_not_tangent"));
        assert_eq!(json!(Code::PathSegmentTwice), json!("path_segment_twice"));
        assert_eq!(json!(Code::PathBranches), json!("path_branches"));
        assert_eq!(json!(Code::PathInvalid), json!("path_invalid"));
        assert_eq!(json!(Code::HelixInvalid), json!("helix_invalid"));
        assert_eq!(Code::PathNotTangent.exit_code(), 1);
        assert_eq!(Code::HelixInvalid.exit_code(), 1);
        assert_eq!(json!(Code::SweepFailed), json!("sweep_failed"));
        assert_eq!(Code::SweepFailed.exit_code(), 1);
        assert_eq!(json!(Code::LoftFailed), json!("loft_failed"));
        assert_eq!(Code::LoftFailed.exit_code(), 1);
    }

    #[test]
    fn ryuedas_bus_and_harness_codes_read_as_snake_case() {
        for (c, s) in [
            (Code::BusMemberDuplicate, "bus_member_duplicate"),
            (Code::BusWidthMismatch, "bus_width_mismatch"),
            (Code::BusPortUnmapped, "bus_port_unmapped"),
            (Code::BusMemberUnused, "bus_member_unused"),
            (Code::HarnessInvalid, "harness_invalid"),
            (Code::HarnessTypeMismatch, "harness_type_mismatch"),
            (Code::HarnessMemberMissing, "harness_member_missing"),
            (Code::HarnessMemberExtra, "harness_member_extra"),
            (Code::HarnessPortUnmapped, "harness_port_unmapped"),
            (Code::SchHarnessUnbundled, "sch_harness_unbundled"),
        ] {
            assert_eq!(json!(c), json!(s));
            assert!(Code::ALL.contains(&c), "{c:?} isn't in Code::ALL");
            assert_eq!(c.exit_code(), 1);
        }
    }

    #[test]
    fn ryuedas_rule_codes_read_as_snake_case() {
        for (c, s) in [
            (Code::LintRule, "lint_rule"),
            (Code::LintMandatory, "lint_mandatory"),
            (Code::RuleInvalid, "rule_invalid"),
            (Code::RuleOverridden, "rule_overridden"),
            (Code::AmbiguousRef, "ambiguous_ref"),
            (Code::RefSpelling, "ref_spelling"),
        ] {
            assert_eq!(json!(c), json!(s));
            assert!(Code::ALL.contains(&c), "{c:?} isn't in Code::ALL");
            assert_eq!(c.exit_code(), 1);
        }
    }

    #[test]
    fn a_busy_project_exits_as_an_unreachable_daemon_does() {
        assert_eq!(json!(Code::Busy), json!("busy"));
        assert!(Code::ALL.contains(&Code::Busy));
        assert_eq!(Code::Busy.exit_code(), Code::Daemon.exit_code());
    }

    #[test]
    fn ryuedas_net_name_and_label_codes_read_as_snake_case() {
        assert_eq!(json!(Code::NetAmbiguous), json!("net_ambiguous"));
        assert_eq!(json!(Code::SchLabelCrowded), json!("sch_label_crowded"));
        for c in [Code::NetAmbiguous, Code::SchLabelCrowded] {
            assert!(Code::ALL.contains(&c), "{c:?} isn't in Code::ALL");
            assert_eq!(c.exit_code(), 1);
        }
    }

    #[test]
    fn ryuedas_paper_and_name_codes_read_as_snake_case() {
        assert_eq!(json!(Code::TitleBlockInvalid), json!("title_block_invalid"));
        assert_eq!(
            json!(Code::TitleBlockImageUnsupported),
            json!("title_block_image_unsupported")
        );
        assert_eq!(json!(Code::SymActiveLow), json!("sym_active_low"));
        for c in [
            Code::TitleBlockInvalid,
            Code::TitleBlockImageUnsupported,
            Code::SymActiveLow,
        ] {
            assert!(Code::ALL.contains(&c), "{c:?} isn't in Code::ALL");
        }
    }

    #[test]
    fn eda_doctor_codes() {
        for (c, s) in [
            (Code::GitattributesMissing, "gitattributes_missing"),
            (Code::GitDriversMissing, "git_drivers_missing"),
            (Code::MergeFilesLeft, "merge_files_left"),
            (Code::NonCanonical, "non_canonical"),
            (Code::UnknownFile, "unknown_file"),
            (Code::ModelOrphaned, "model_orphaned"),
            (Code::UnmergedPath, "unmerged_path"),
            (Code::GitHookMissing, "git_hook_missing"),
            (Code::GitHookForeign, "git_hook_foreign"),
            (Code::LayoutPending, "layout_pending"),
        ] {
            assert_eq!(json!(c), json!(s));
            assert_eq!(c.exit_code(), 1);
        }
    }

    #[test]
    fn eda_board_pdm_codes() {
        for (c, s) in [
            (Code::BoardNotReleased, "board_not_released"),
            (Code::BoardDrcError, "board_drc_error"),
        ] {
            assert_eq!(json!(c), json!(s));
            assert_eq!(c.exit_code(), 1);
            assert!(Code::ALL.contains(&c), "{c:?} in ALL");
            assert!(c.keys().is_some(), "{c:?} declares its details");
        }
    }

    #[test]
    fn eda_merge_codes() {
        for (c, s) in [
            (Code::RefdesClash, "refdes_clash"),
            (Code::NameClash, "name_clash"),
            (Code::MergeFaults, "merge_faults"),
            (Code::BoardClash, "board_clash"),
            (Code::BoardUnchecked, "board_unchecked"),
            (Code::LayoutWhole, "layout_whole"),
            (Code::BoardRedundant, "board_redundant"),
            (Code::ComponentRedundant, "component_redundant"),
            (Code::SamePart, "same_part"),
        ] {
            assert_eq!(json!(c), json!(s));
            assert_eq!(c.exit_code(), 1);
        }
    }

    #[test]
    fn eda_pdm_codes() {
        assert_eq!(
            serde_json::to_value(Code::ComponentNotReleased).unwrap(),
            "component_not_released"
        );
        assert_eq!(Code::ComponentNotReleased.exit_code(), 1);
        for (c, name) in [
            (Code::ComponentObsolete, "component_obsolete"),
            (Code::ComponentOutdated, "component_outdated"),
            (Code::LibraryForeignWorking, "library_foreign_working"),
            (Code::BomUnidentified, "bom_unidentified"),
        ] {
            assert_eq!(serde_json::to_value(c).unwrap(), name);
            assert_eq!(c.exit_code(), 1);
        }
    }

    #[test]
    fn eda_live_codes() {
        for (c, s) in [
            (Code::SheetNotFound, "sheet_not_found"),
            (Code::RefUnresolved, "ref_unresolved"),
        ] {
            assert_eq!(json!(c), json!(s));
            assert_eq!(c.exit_code(), 1);
        }
    }

    #[test]
    fn design_import_codes_are_known() {
        for (c, text) in [
            (Code::ImportExists, "import_exists"),
            (Code::ImportNotFound, "import_not_found"),
            (Code::ImportIdTaken, "import_id_taken"),
            (Code::ImportUnsupported, "import_unsupported"),
            (Code::ImportDropped, "import_dropped"),
            (Code::ImportRuleDropped, "import_rule_dropped"),
            (Code::ImportViaInPad, "import_via_in_pad"),
            (Code::ImportBlindVias, "import_blind_vias"),
            (Code::ImportSymbolDiffers, "import_symbol_differs"),
            (Code::ImportSimModelDropped, "import_sim_model_dropped"),
            (Code::ImportPartMoved, "import_part_moved"),
            (Code::ImportFootprintMissing, "import_footprint_missing"),
            (Code::ImportImplicitPower, "import_implicit_power"),
            (Code::ImportRenamed, "import_renamed"),
            (Code::ImportStackupGuessed, "import_stackup_guessed"),
            (Code::ImportNetlistDiffers, "import_netlist_differs"),
            (Code::ImportUnreadable, "import_unreadable"),
            (Code::ImportCodepageAssumed, "import_codepage_assumed"),
            (
                Code::ImportConnectionAmbiguous,
                "import_connection_ambiguous",
            ),
            (Code::ImportShapeAsPour, "import_shape_as_pour"),
            (Code::ImportFeatureDropped, "import_feature_dropped"),
            (Code::ImportViaNetInferred, "import_via_net_inferred"),
            (Code::ImportJoinMissing, "import_join_missing"),
            (Code::ImportScopeAmbiguous, "import_scope_ambiguous"),
        ] {
            assert_eq!(serde_json::to_value(c).unwrap(), text);
            // The agent can act on each: forget, rename, or accept.
            assert_eq!(c.exit_code(), 1, "{text}");
            assert!(Code::ALL.contains(&c), "{text}");
        }
        let keys: Vec<&str> = Code::ImportSimModelDropped
            .keys()
            .unwrap()
            .iter()
            .map(|k| k.name)
            .collect();
        for k in ["source", "item", "field", "reason"] {
            assert!(keys.contains(&k), "{k}");
        }
    }

    #[test]
    fn ryuedas_correctness_codes_read_as_snake_case() {
        let all = [
            (Code::SchInputFloating, "sch_input_floating"),
            (Code::SchDecouplingMissing, "sch_decoupling_missing"),
            (Code::SchPullMissing, "sch_pull_missing"),
            (Code::SchLevelMismatch, "sch_level_mismatch"),
            (Code::SchInputOvervoltage, "sch_input_overvoltage"),
            (Code::SchCapRating, "sch_cap_rating"),
            (Code::SchResistorPower, "sch_resistor_power"),
            (Code::SchRegulatorInput, "sch_regulator_input"),
            (Code::SchConnectorUnprotected, "sch_connector_unprotected"),
            (Code::SchTestpointMissing, "sch_testpoint_missing"),
            (Code::SchNameConvention, "sch_name_convention"),
            (Code::SchPartSourcing, "sch_part_sourcing"),
        ];
        for (c, name) in all {
            assert_eq!(json!(c), json!(name));
            assert_eq!(c.exit_code(), 1, "{name}");
            assert!(c.keys().is_some(), "{name} declares its details");
        }
    }

    #[test]
    fn exit_codes() {
        assert_eq!(Code::InvalidParam.exit_code(), 1);
        assert_eq!(Code::ExportFailed.exit_code(), 1);
        assert_eq!(Code::ExportUnrepresentable.exit_code(), 1);
        assert_eq!(Code::MeasureFailed.exit_code(), 1);
        assert_eq!(Code::ViewNotFound.exit_code(), 1);
        assert_eq!(Code::AppearanceUnresolved.exit_code(), 1);
        assert_eq!(Code::ExplodeNotFound.exit_code(), 1);
        assert_eq!(Code::ExplodeUnresolved.exit_code(), 1);
        for c in [
            Code::MotionNotFound,
            Code::MotionUnresolved,
            Code::MotionPastLimit,
            Code::MotionBlocked,
            Code::MotionInterferes,
        ] {
            assert_eq!(c.exit_code(), 1, "{c:?}");
        }
        assert_eq!(Code::ExportMeshFaults.exit_code(), 1);
        assert_eq!(Code::ExportTooLarge.exit_code(), 1);
        assert_eq!(Code::Conflict.exit_code(), 1);
        assert_eq!(Code::Usage.exit_code(), 2);
        assert_eq!(Code::ProjectNotFound.exit_code(), 3);
        assert_eq!(Code::FormatTooNew.exit_code(), 3);
        assert_eq!(Code::Internal.exit_code(), 4);
        assert_eq!(Code::NoLiveSession.exit_code(), 1);
        assert_eq!(Code::AmbiguousParticipant.exit_code(), 1);
        assert_eq!(Code::AppNotInstalled.exit_code(), 4);
        assert_eq!(Code::AppFailed.exit_code(), 4);
        assert_eq!(Code::ProjectDamaged.exit_code(), 3);
        assert_eq!(Code::UnknownParameter.exit_code(), 1);
        assert_eq!(Code::UnitMismatch.exit_code(), 1);
        assert_eq!(Code::ParameterCycle.exit_code(), 1);
        assert_eq!(Code::HasDependents.exit_code(), 1);
        assert_eq!(Code::MergeConflict.exit_code(), 1);
        assert_eq!(Code::NotMerging.exit_code(), 1);
        assert_eq!(Code::MergeUnsupported.exit_code(), 1);
        assert_eq!(Code::ConflictNotFound.exit_code(), 1);
        assert_eq!(Code::PropertyUnknown.exit_code(), 1);
        assert_eq!(Code::PartNumberDuplicate.exit_code(), 1);
        assert_eq!(Code::PartIdRetired.exit_code(), 1);
        assert_eq!(Code::RevisionSchemeLocked.exit_code(), 1);
        assert_eq!(Code::ReleaseNotReady.exit_code(), 1);
        assert_eq!(Code::NothingToRelease.exit_code(), 1);
        assert_eq!(Code::ReleasePending.exit_code(), 1);
        assert_eq!(Code::ReleaseFolderUnsafe.exit_code(), 1);
        assert_eq!(Code::ReviewUnauthenticated.exit_code(), 1);
        assert_eq!(Code::ReviewNoRemote.exit_code(), 1);
        assert_eq!(Code::ReviewHeadMoved.exit_code(), 1);
        assert_eq!(Code::ReviewUnreachable.exit_code(), 4);
        assert_eq!(Code::ReviewFailed.exit_code(), 4);
        assert_eq!(Code::ReviewGithubUnreachable.exit_code(), 4);
        assert_eq!(Code::ReviewMergeUnavailable.exit_code(), 1);
        assert_eq!(Code::ReviewNotInBeta.exit_code(), 1);
        assert_eq!(Code::ReviewInvalidRequest.exit_code(), 1);
        assert_eq!(
            json!(Code::ReviewGithubUnreachable),
            json!("review_github_unreachable")
        );
        assert_eq!(
            json!(Code::ReviewForkNotInstalled),
            json!("review_fork_not_installed")
        );
        assert_eq!(Code::TargetsMixed.exit_code(), 1);
        assert_eq!(Code::EdgeListedTwice.exit_code(), 1);
        assert_eq!(Code::BlendFailed.exit_code(), 1);
        assert_eq!(Code::WrongPartKind.exit_code(), 1);
        assert_eq!(json!(Code::AssemblyCycle), json!("assembly_cycle"));
        assert_eq!(Code::LabelNotOfficial.exit_code(), 1);
        assert_eq!(
            json!(Code::InstanceNotReleased),
            json!("instance_not_released")
        );
        assert_eq!(
            json!(Code::ConnectorUnsupported),
            json!("connector_unsupported")
        );
        assert_eq!(Code::AssemblyUnsolved.exit_code(), 1);
        assert_eq!(
            json!(Code::AssemblyOverconstrained),
            json!("assembly_overconstrained")
        );
        assert_eq!(json!(Code::MateOutOfLimits), json!("mate_out_of_limits"));
        assert_eq!(Code::MateOutOfLimits.exit_code(), 1);
    }

    /// `Code::ALL` is every variant `Code` declares, in order, each with
    /// its own name: a new code without its line in `ALL` fails here
    /// (the Python package's `_codes.py` is made from it, ryucad 32.A).
    #[test]
    fn all_lists_every_code_in_order() {
        let src = include_str!("error.rs");
        let body = src
            .split("pub enum Code {")
            .nth(1)
            .and_then(|rest| rest.split("\n}").next())
            .expect("error.rs declares `pub enum Code {`");
        let declared: Vec<&str> = body
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty() && !l.starts_with("///") && !l.starts_with("#["))
            .map(|l| {
                l.strip_suffix(',')
                    .unwrap_or_else(|| panic!("not a unit variant: {l}"))
            })
            .collect();
        let listed: Vec<String> = Code::ALL.iter().map(|c| format!("{c:?}")).collect();
        assert_eq!(listed, declared);
        let names: std::collections::BTreeSet<String> = Code::ALL
            .iter()
            .map(|c| json!(c).as_str().unwrap().to_owned())
            .collect();
        assert_eq!(names.len(), Code::ALL.len(), "two codes share a name");
    }

    #[test]
    fn details_accumulate() {
        let e = Error::new(Code::NotFound, "no part")
            .with("part", "a")
            .with("index", 2);
        assert_eq!(e.details, json!({"part": "a", "index": 2}));
        assert_eq!(
            serde_json::to_value(&e).unwrap(),
            json!({"code": "not_found", "message": "no part", "details": {"part": "a", "index": 2}})
        );
        let bare = serde_json::to_value(Error::new(Code::Internal, "x")).unwrap();
        assert_eq!(bare, json!({"code": "internal", "message": "x"}));
    }

    /// An older spelling brings its declared key with the same value
    /// (design 698, question 1015); the call sites don't change.
    #[test]
    fn an_alias_brings_its_declared_key() {
        let e = Error::new(Code::InvalidParam, "x").with("field", "radius");
        assert_eq!(e.details, json!({"field": "radius", "param": "radius"}));
        let e = Error::new(Code::NotFound, "x").with("ref", "p/f1");
        assert_eq!(e.details, json!({"ref": "p/f1", "reference": "p/f1"}));
        let e = Error::new(Code::Internal, "x").with("file", "a.step");
        assert_eq!(e.details, json!({"file": "a.step", "path": "a.step"}));
        // A declared key already there is kept.
        let e = Error::new(Code::InvalidParam, "x")
            .with("param", "a")
            .with("parameter", "b");
        assert_eq!(e.details, json!({"param": "a", "parameter": "b"}));
        // An undeclared code gets only what it was given.
        let e = Error::new(Code::Conflict, "x").with("expected", "r1");
        assert_eq!(e.details, json!({"expected": "r1"}));
        assert!(Code::InvalidParam.keys().is_some());
        assert!(Code::Conflict.keys().is_none());
    }
}
