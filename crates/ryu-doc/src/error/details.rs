//! What each error code's `details` may hold (design 698, #771): the keys
//! a code declares, the keys every code may carry, and the check every
//! error passes as it leaves a product in a debug build. A code with an
//! entry in the table is declared; one without is not yet, and every code
//! added from now on must be (`tests/golden/undeclared.txt` only shrinks).

use super::Code;
use serde_json::Value;
use std::fmt;

/// What a key's values are. `null` is every kind: a key with no value.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Str,
    Num,
    Bool,
    Arr,
    Obj,
    Any,
}

impl Kind {
    pub fn name(self) -> &'static str {
        match self {
            Kind::Str => "str",
            Kind::Num => "num",
            Kind::Bool => "bool",
            Kind::Arr => "arr",
            Kind::Obj => "obj",
            Kind::Any => "any",
        }
    }

    /// Whether `v` is of this kind.
    pub fn admits(self, v: &Value) -> bool {
        matches!(
            (self, v),
            (_, Value::Null)
                | (Kind::Any, _)
                | (Kind::Str, Value::String(_))
                | (Kind::Num, Value::Number(_))
                | (Kind::Bool, Value::Bool(_))
                | (Kind::Arr, Value::Array(_))
                | (Kind::Obj, Value::Object(_))
        )
    }

    /// The kind of `v` (`any` for `null`).
    pub fn of(v: &Value) -> Kind {
        match v {
            Value::Null => Kind::Any,
            Value::String(_) => Kind::Str,
            Value::Number(_) => Kind::Num,
            Value::Bool(_) => Kind::Bool,
            Value::Array(_) => Kind::Arr,
            Value::Object(_) => Kind::Obj,
        }
    }
}

/// One key a code's details may hold.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Key {
    pub name: &'static str,
    /// An alias's is its declared key's ([`kind`]).
    pub kind: Kind,
    /// What it holds, for agents (empty for an alias: [`about`]).
    pub about: &'static str,
    /// The declared key this older spelling is carried beside: an error
    /// that holds it holds the declared key too (`Error::with`).
    pub alias_of: Option<&'static str>,
}

/// A declared key.
pub const fn key(name: &'static str, kind: Kind, about: &'static str) -> Key {
    Key {
        name,
        kind,
        about,
        alias_of: None,
    }
}

/// An older spelling of the declared key `of`, still declared, so nothing
/// an agent reads today disappears.
pub const fn alias(name: &'static str, of: &'static str) -> Key {
    Key {
        name,
        kind: Kind::Any,
        about: "",
        alias_of: Some(of),
    }
}

/// The keys every code may carry, declared or not. A code may declare one
/// again, of the same kind (or any, where the common one is [`Kind::Any`]),
/// to say what it holds there ([`find`] reads the
/// code's own first).
pub const COMMON: &[Key] = &[
    key(
        "hint",
        Kind::Str,
        "What to do about it: a command to run or a sentence.",
    ),
    key("commit", Kind::Str, "The commit the request read or wrote."),
    key(
        "pointer",
        Kind::Str,
        "A JSON pointer to the value at fault, in the request or the file.",
    ),
    key("path", Kind::Str, "The file or folder at fault."),
    key(
        "op",
        Kind::Num,
        "In a batch, the index of the op that failed.",
    ),
    key(
        "method",
        Kind::Str,
        "The method at fault: in a batch, the failed op's; for a param read from the wire, its request's (ryueda 15.C).",
    ),
    key(
        "faults",
        Arr,
        "The faults found; a write refused for the faults it would leave has them under the first one's code.",
    ),
    key(
        "kept",
        Arr,
        "The files edited here and kept that a refused import update's faults are in; `hint` says the way past them (ryueda 25.C).",
    ),
    key(
        "net_name",
        Kind::Str,
        "The flattened name of the net `net` names by its ID (ryueda 18.B).",
    ),
    key(
        "net_names",
        Arr,
        "The flattened names of the nets `nets` names by ID, in its order (ryueda 18.B).",
    ),
    key(
        "tied",
        Arr,
        "The names of the nets a bridged jumper ties into the one judged (ryueda 16.E).",
    ),
    key(
        "design",
        Kind::Str,
        "The design the request read: a design's refusal, whatever its code, names it.",
    ),
    key(
        "block",
        Kind::Str,
        "The block the request read: a block's refusal, whatever its code, names it.",
    ),
    key(
        "rail",
        Kind::Str,
        "The rail the request read: a rail's refusal, whatever its code, names it.",
    ),
    key(
        "class",
        Kind::Str,
        "The net class the request read: a class's refusal, whatever its code, names it.",
    ),
    key(
        "alias",
        Kind::Str,
        "The library alias the request read through: a library's refusal, whatever its code, names it.",
    ),
    key(
        "component",
        Kind::Str,
        "The library component the request read: a pinned component's refusal, whatever its code, names it.",
    ),
    key(
        "feature",
        Kind::Str,
        "The feature the request read or built: a feature's refusal, whatever its code, names it.",
    ),
    key(
        "sketch",
        Kind::Str,
        "The sketch the request read: a sketch's refusal, whatever its code, names it.",
    ),
    key(
        "param",
        Kind::Str,
        "The request parameter that named what was refused, whatever the refusal's code.",
    ),
    key(
        "reference",
        Kind::Str,
        "The reference the request read, as text: its refusal, whatever its code, names it.",
    ),
    key(
        "transfer",
        Kind::Obj,
        "What was read of an imported STEP file before it was refused: its transfer report.",
    ),
    key(
        "parameters",
        Kind::Any,
        "The parameters file whose fault stopped what reads it; or the parameters concerned.",
    ),
    key(
        "sheet",
        Kind::Str,
        "The sheet the finding is on, or the request read.",
    ),
    key("refs", Arr, "What the finding is about, by reference."),
    key(
        "review",
        Kind::Str,
        "The design review that holds the finding, when `check` repeats one.",
    ),
    key(
        "finding",
        Kind::Any,
        "The ID of the finding concerned: a review's, when `check` repeats one.",
    ),
];

use Kind::{Any, Arr, Bool, Num, Obj, Str};

/// The table: each declared code and its own keys, beside [`COMMON`].
macro_rules! details {
    ($($code:ident => [$($key:expr),* $(,)?],)*) => {
        /// The keys `code` declares, beside [`COMMON`]; `None` while it is
        /// undeclared.
        pub fn keys(code: Code) -> Option<&'static [Key]> {
            match code {
                $(Code::$code => {
                    const KEYS: &[Key] = &[$($key),*];
                    Some(KEYS)
                })*
                _ => None,
            }
        }

        /// Every declared code, in the table's order.
        pub const DECLARED: &[Code] = &[$(Code::$code),*];
    };
}

details! {
    MeasureNotFound => [
        key("measure", Str, "The saved measurement's ID asked for."),
    ],
    MeasureCheckFailed => [
        key("measure", Str, "The saved measurement given as evidence."),
        key("value", Any, "Its checked value now, as its listing gives it (null when it doesn't measure)."),
        key("range", Any, "Its range as written (null without one)."),
        key("status", Str, "Its status now: fail, failed, measured or outdated."),
    ],
    InvalidParam => [
        key("param", Str, "The parameter at fault, by its name in the request or the file."),
        key("from", Str, "The check finding's ID a review was asked to adopt, which no check reports now (ryueda 22.F)."),
        key("family", Str, "A component's family."),
        key("series", Any, "A component series in components.json."),
        key("datasheet", Str, "A component series' catalogue PDF, where the numbers it needs are."),
        alias("parameter", "param"),
        alias("field", "param"),
        key("value", Any, "The value given."),
        key("reason", Str, "Why, as a word agents branch on (`not_drawn`, `thread_from_needed`)."),
        key("wanted", Any, "What would have been accepted."),
        alias("expected", "wanted"),
        key("known", Arr, "The names accepted."),
        alias("accepts", "known"),
        key("terms", Arr, "The query terms a scope or a board rule may ask of its subject (ryueda 16.I)."),
        key("blocks", Arr, "The other blocks that use it (`rail delete --reassign` onto a net, ryueda 15.B)."),
        key("feature", Str, "The feature at fault."),
        key("part", Str, "The part at fault."),
        key("solid", Str, "The solid at fault."),
        key("solids", Any, "The solids there were to choose from."),
        key("entity", Str, "The entity reference at fault."),
        key("reference", Str, "A reference at fault, as text."),
        alias("ref", "reference"),
        alias("file", "path"),
        key("first", Str, "Where the clashing value was first given."),
        key("rev", Any, "The revision asked for: as text, or as an object with its `label` and, for another project's, its `project`."),
        key("annotation", Str, "The annotation at fault."),
        key("measure", Str, "The saved measurement at fault."),
        key("participant", Str, "The participant at fault."),
        key("role", Str, "The role the value plays in its feature (`axis`, `on`)."),
        key("seed", Any, "The reference's seed."),
        key("fraction", Num, "The fraction given."),
        key("face", Str, "The face at fault."),
        key("flag", Str, "The command-line flag at fault."),
        key("rule", Str, "The rule that refused it, by its source (`rule:<id>`, `class:<id>`, `board`; `board place --side`, ryueda 16.E)."),
        key("rules", Arr, "The rule codes accepted."),
        key("codes", Arr, "The codes accepted."),
        key("classes", Arr, "The classes accepted."),
        key("templates", Arr, "The templates accepted."),
        key("catalogues", Arr, "The catalogues accepted."),
        key("distributors", Arr, "The distributors accepted."),
        key("sources", Any, "The sources accepted."),
        key("keys", Arr, "The keys there are."),
        key("boards", Arr, "The boards there are."),
        key("designs", Any, "The designs it could mean."),
        key("pins", Any, "The pins it could mean."),
        key("products", Arr, "The products there are."),
        key("roots", Arr, "The root assemblies there are."),
        key("bends", Arr, "The bends there are."),
        key("fields", Any, "The fields at fault."),
        key("columns", Any, "The columns read."),
        key("areas", Any, "The areas there are."),
        key("pulls", Any, "The pull requests it could mean."),
        key("loops", Any, "The loops at fault."),
        key("expected_revisions", Any, "The revisions given to expect."),
        key("key", Str, "The key at fault."),
        key("kind", Str, "The kind at fault."),
        key("type", Str, "The type at fault."),
        key("name", Str, "The name given."),
        key("layer", Str, "The layer at fault."),
        key("board", Str, "The board at fault."),
        key("choice", Any, "The choice at fault."),
        key("conflict", Any, "The conflict the choice is for."),
        key("latest", Str, "The latest label."),
        key("token", Any, "The token at fault, as given."),
        key("topic", Str, "The topic at fault."),
        key("source", Str, "The source at fault."),
        key("library", Str, "The library at fault."),
        key("condition", Str, "The condition at fault."),
        key("instruction", Str, "The instruction at fault."),
        key("form", Str, "The form at fault."),
        key("index", Num, "The index at fault."),
        key("text", Str, "The text at fault."),
        key("move", Num, "The move at fault, by its index."),
        key("pattern", Str, "The pattern at fault."),
        key("colour", Str, "The colour at fault."),
        key("plane", Str, "The plane at fault."),
        key("progress", Any, "The progress value given."),
        key("explode", Str, "The exploded view at fault."),
        key("motion", Str, "The motion at fault."),
        key("planes", Num, "How many planes there are."),
        key("origin_m", Arr, "The origin, in metres."),
        key("on", Str, "The feature it is on."),
        key("length_m", Num, "The length, in metres."),
        key("instance", Any, "The instance at fault."),
        key("tolerance", Any, "The tolerance given."),
        key("of", Str, "What it is of."),
        key("frames", Num, "How many frames."),
        key("below", Any, "The limit it is below."),
        key("status", Any, "The status at fault."),
        key("by", Any, "Who or what it is by."),
        key("repair", Str, "The repair at fault."),
        key("opacity", Num, "The opacity given."),
        key("unset", Any, "What was unset."),
        key("git", Any, "The Git command that failed."),
        key("stderr", Str, "What the command printed."),
        key("view", Str, "The view at fault."),
        key("fit", Any, "The fit at fault."),
        key("bend", Str, "The bend at fault."),
        key("place", Str, "The place at fault."),
        key("depth", Num, "The greatest depth allowed."),
        key("position", Any, "The position at fault."),
        key("standard", Str, "The standard at fault."),
        key("size", Any, "The size at fault."),
        key("missing", Any, "What is missing."),
        key("entry", Any, "The entry at fault."),
        key("listed", Arr, "The values the standard lists."),
        key("why", Str, "Why the value isn't built in, as a code (`paid_standard`)."),
        key("built_in", Arr, "The common-practice fastener standards built in, with their sizes."),
        key("todo", Arr, "What is left to fix before it can be saved."),
        key("constraint", Str, "The sketch constraint at fault."),
        key("allowed", Arr, "The values the parameter takes."),
        key("findings", Arr, "The symbol lint findings a part made in one call would add (`libcomp create --from`, #1593)."),
        key("needs_review", Arr, "What a part made in one call leaves for a person to check, each with its `reason`."),
        key("net", Str, "The net at fault (`board lanes`, ryueda 24.B)."),
        key("nets", Arr, "The two neighbouring lanes' nets that need more pitch (ryueda 24.B)."),
        key("at", Arr, "The corner a band can't turn, [x, y] nm (ryueda 24.B)."),
        key("axis", Arr, "The axis given, [x, y, z]."),
        key("comment", Str, "The review comment at fault, by ID."),
        key("document", Str, "The document at fault, by ID."),
        key("effectivity", Str, "The effectivity given."),
        key("entities", Arr, "The sketch entities at fault (a form's path), or the entity types accepted (`sketch edit`)."),
        key("constraints", Arr, "The constraint types accepted (`sketch edit`)."),
        key("frame", Str, "The measuring frame given."),
        key("harness", Str, "The harness name already taken."),
        key("import", Str, "The import mapping read."),
        key("item", Str, "The item at fault, by ID or as given."),
        key("joint", Str, "The screw joint at fault, by ID."),
        key("libraries", Arr, "The part libraries accepted, beside `catalogues`."),
        key("media_type", Str, "The media type given."),
        key("model", Str, "The 3D model's path in its library."),
        key("number", Str, "The part number given."),
        key("onto", Any, "What to measure onto, as given."),
        key("pick", Any, "The pick at fault, as given."),
        key("places", Arr, "The made parts the assembly places, to check one at a time."),
        key("precision", Num, "The decimals asked for."),
        key("scheme", Str, "The numbering scheme named."),
        key("spec", Any, "The saved measurement's spec, as written."),
        key("storage", Str, "The storage given."),
        key("with", Arr, "The conflicts settled together with `conflict`, by one choice."),
        key("copy", Any, "The pattern copy at fault: its index, or its two."),
        key("eco", Str, "The ECO at fault, as given."),
        key("issue", Str, "The change request given."),
        key("refold", Str, "The feature that already folds it back."),
        key("row", Str, "The BOM row at fault, by its key."),
        key("sheet", Str, "The workbook's sheet at fault (`bom` as XLSX)."),
        key("sheets", Arr, "The sheets there are."),
        key("cell", Str, "The workbook's cell at fault."),
        key("char", Str, "The character a cell can't hold, as U+XXXX."),
        key("length", Num, "The cell's length, in characters."),
        key("max", Num, "The most characters a cell holds."),
        key("unplaced", Str, "What the mate names that couldn't be placed."),
        key("suggested", Str, "A value that would do (a tapped hole's depth)."),
    ],
    NotFound => [
        key("near", Arr, "The names nearest the one asked for (KiCad's symbols and libraries), nearest first."),
        key("part", Str, "The part asked for."),
        key("pad", Str, "The footprint pad asked for, by ID."),
        key("feature", Str, "The feature asked for."),
        key("solid", Str, "The solid asked for."),
        key("solids", Any, "The solids there are."),
        key("reference", Str, "The reference that resolved to nothing, as text."),
        alias("ref", "reference"),
        key("closest", Arr, "The reference paths nearest it, nearest first (ryueda 15.D)."),
        key("forms", Str, "The forms the argument takes (ryueda 15.D)."),
        key("entity", Str, "The entity reference asked for."),
        key("param", Str, "The parameter asked for, or the request parameter that named it."),
        alias("parameter", "param"),
        key("sketch", Str, "The sketch asked for."),
        key("block", Str, "The block asked for."),
        key("topic", Str, "The docs topic asked for (`ryucad docs`)."),
        key("sheet", Str, "The sheet asked for."),
        key("sheets", Arr, "The sheets there are."),
        key("net", Str, "The net asked for."),
        key("layer", Str, "The layer asked for."),
        key("layers", Arr, "The layers there are."),
        key("board", Str, "The board asked for."),
        key("boards", Arr, "The boards there are."),
        key("rule", Str, "The user rule asked for, by its full layered ID (ryueda 18.D)."),
        key("rules", Arr, "The user rules in effect, by full ID."),
        key("after", Str, "The feature to insert after."),
        key("before", Str, "The feature to insert before."),
        key("finding", Str, "The finding asked for."),
        key("mpn", Str, "The manufacturer part number asked for."),
        key("index", Num, "The index asked for."),
        key("property", Str, "The property asked for."),
        key("folder", Str, "The folder asked for."),
        key("project", Str, "The project asked for."),
        key("dependency", Str, "The dependency asked for."),
        key("dependencies", Arr, "The dependencies there are."),
        key("instance", Str, "The instance asked for."),
        key("occurrence", Any, "The occurrence asked for."),
        key("role", Str, "The role the reference plays."),
        key("graphic", Str, "The graphic asked for."),
        key("regions", Any, "The regions there are."),
        key("footprint", Str, "The footprint asked for."),
        key("codes", Arr, "The codes there are."),
        key("text", Str, "The text asked for."),
        key("point", Str, "The point asked for."),
        key("track", Any, "The track asked for."),
        key("via", Str, "The via asked for."),
        key("anchor", Str, "The route anchor that named nothing."),
        key("connection", Str, "The ratsnest connection asked for."),
        key("extends", Str, "The template it extends."),
        key("entry", Any, "The activity entry asked for."),
        key("participant", Str, "The participant asked for."),
        key("island", Str, "The island asked for."),
        key("step", Any, "The step asked for."),
        key("steps", Arr, "The steps there are."),
        key("standard", Str, "The standard asked for."),
        key("rev", Any, "The revision asked for: as text, or as an object with its `label` and, for another project's, its `project`."),
        key("material", Str, "The material asked for."),
        key("input", Str, "The input asked for."),
        key("of", Str, "What it was looked for in."),
        key("removed_by", Str, "The feature that took it away."),
        key("insert", Str, "The insert asked for."),
        key("id", Str, "The ID asked for."),
        key("file", Str, "The file it was looked for in."),
        key("size", Any, "The size asked for."),
        key("why", Str, "Why the value isn't built in, as a code (`paid_standard`)."),
        key("built_in", Arr, "The common-practice fastener standards built in, with their sizes."),
        key("import", Str, "The mapping asked for."),
        key("imports", Arr, "The mappings there are."),
        key("move", Num, "The index of the schematic move that named it."),
        key("drawing", Str, "The drawing asked for."),
        key("group", Str, "The group asked for."),
        key("keepout", Str, "The keepout asked for."),
        key("unresolved", Any, "What didn't resolve."),
        key("errors", Any, "Why each place looked failed."),
        key("hole", Str, "The hole asked for."),
        key("places", Arr, "The places there are: a hole's place keys."),
        key("reason", Str, "Why, as a word agents branch on (`no_hole`)."),
        key("seed", Any, "The reference's seed."),
        key("axis", Any, "The axis asked for."),
        key("known", Arr, "The names there are, for one that matched nothing: a guide's topics."),
        key("candidates", Arr, "The names it could mean, when it named several."),
        key("bus", Str, "The bus asked for."),
        key("channel", Str, "The signal integrity channel asked for."),
        key("eco", Str, "The ECO searched, by ID."),
        key("for", Str, "The pad asked for, by its board reference."),
        key("harness", Str, "The harness, or harness type, asked for."),
        key("joint", Str, "The screw joint asked for."),
        key("line", Str, "The BOM line asked for, by ID."),
        key("member", Str, "The harness type's member asked for."),
        key("name", Str, "The import asked for, by name."),
        key("pour", Str, "The pour asked for."),
        key("series", Str, "The component series searched."),
        key("root", Str, "The project searched, by its folder."),
        key("annotation", Str, "The annotation asked for."),
        key("a", Str, "The first thing to measure, as given (ryudfm)."),
        key("b", Str, "The second thing to measure, as given (ryudfm)."),
        key("connector", Str, "The connector whose parts aren't there, as text."),
        key("entities", Arr, "The sketch entities there are."),
        key("kind", Str, "The kind of the part named, when it can't hold what was asked for (`assembly`)."),
        key("pin", Str, "The pin asked for."),
    ],
    InvalidDocument => [
        key("entity", Str, "The entity at fault."),
        key("reason", Str, "Why, as a word agents branch on (`shadows_builtin`)."),
        key("known", Arr, "The names accepted."),
        key("wanted", Any, "What would have been accepted, for a request's param read from the wire (ryueda 15.C)."),
        alias("expected", "wanted"),
        key("line", Num, "The line at fault, from 1 (a batch file's JSON lines, ryueda 15.B)."),
        key("eco", Str, "The ECO whose file is at fault."),
        key("design", Str, "The design whose file is at fault."),
        key("block", Str, "The block whose file is at fault (ryueda: a block laid out or drawn)."),
        key("import", Str, "The import mapping read."),
        key("refusals", Arr, "The rows refused: `{row, column?, place?, message}` each."),
        key("row", Num, "The row at fault (0 for the file as a whole)."),
        key("column", Str, "The column at fault."),
        key("place", Str, "The row's place in a tree file."),
        key("file", Str, "The file read."),
        key("constraint", Str, "The sketch constraint at fault."),
        key("document", Str, "The document whose file is at fault (ryuplm)."),
        key("item", Str, "The item whose file is at fault (ryuplm)."),
        key("names", Arr, "The dimensions missing."),
        key("part", Str, "The part whose file is at fault."),
        key("pin", Str, "The pin at fault."),
        key("terms", Arr, "The query terms a rule may ask of its subject."),
        key(
            "unreadable",
            Arr,
            "Every file of a board that can't be read, each as its own error, where nothing is made from it (ryueda).",
        ),
        key("instance", Str, "The instance that places the release being read."),
        key("insert", Str, "The insert that takes the release being read."),
        key("rev", Any, "The revision being read, as an object with its `label` and `project`."),
    ],
    ReferenceWrongKind => [
        key("feature", Str, "The feature whose reference it is."),
        key("role", Str, "The role the reference plays (`axis`, `on`)."),
        key("reference", Str, "The reference, as text."),
        key("entity", Str, "The entity it resolved to."),
        key("wanted", Arr, "The kinds the role takes."),
        key("got", Str, "The kind it is."),
        key("kind", Str, "The kind of entity it resolved to."),
        key("seed", Any, "The reference's seed."),
        key("sketch", Str, "The sketch it is in."),
        key("part", Str, "The part it is in."),
        key("param", Str, "The parameter that holds it."),
        key("names", Any, "The names it could take."),
        key("axis", Any, "The axis given."),
        key("connector", Str, "The connector, as text."),
        key("rev", Any, "The revision of the part it is in: `working`, or an object with the `label` and, for another project's, its `project`."),
        key("solids", Arr, "The solids founded there, to name instead."),
    ],
    DuplicateId => [
        key("id", Str, "The ID already taken."),
        key("part", Str, "The part it is in, or the part ID taken."),
        key("feature", Str, "The feature ID taken."),
        key("param", Str, "The parameter name taken, or the request parameter."),
        alias("parameter", "param"),
        key("reference", Str, "The reference already taken."),
        key("pin", Str, "The pin taken."),
        key("drawing", Str, "The drawing ID taken."),
        key("board", Str, "The board taken."),
        key("dependency", Str, "The dependency taken."),
        key("rule", Str, "The user rule's full layered ID taken (ryueda 18.D)."),
        key("project", Str, "The project ID taken."),
        key("view", Str, "The view taken."),
        key("from", Str, "The check finding's ID a review already adopted, under `id` (ryueda 22.F)."),
        key("mpn", Str, "The manufacturer part number already in the library."),
    ],
    Internal => [
        key("kernel", Str, "What ryukei said, as text."),
        key("feature", Str, "The feature being built."),
        key("panic", Str, "The panic's message."),
        key("written", Arr, "The project's files already written or removed when a panic stopped a write partway."),
        key("unwritten", Arr, "The files that write hadn't reached, where it said which it meant to write."),
        key("part", Str, "The part being built."),
        key("tag", Str, "The tag at fault."),
        key("created", Any, "What was created."),
        key("moved", Any, "What was moved."),
        key("layer", Str, "The layer at fault."),
        alias("file", "path"),
        key("key", Str, "The import model's key no block declares."),
        key("kind", Str, "The kind of that key."),
        key("code", Str, "The code another ryu tool gave that this build doesn't know."),
    ],
    DependencyFailed => [
        key("feature", Str, "The feature that couldn't be built."),
        key("dependency", Str, "What it depends on that failed."),
        key("cause", Str, "The failed dependency's own code."),
        key("entity", Str, "The entity it reads."),
        key("solid", Str, "The solid it reads."),
        key("view", Str, "The view it reads."),
        key("role", Str, "The role that holds the reference, when a reference reads it."),
        key("reference", Str, "The reference, as <part>/<feature>/<name>."),
        key("connector", Str, "The connector that reads it, as text."),
    ],
    RebuildFailed => [
        key("feature", Str, "The feature that failed."),
        key("kernel", Str, "What ryukei said, as text."),
        key("point", Str, "The point at fault."),
        key("place", Str, "The place at fault."),
        key("seed", Any, "The seed at fault."),
        key("instance", Any, "The instance at fault."),
        key("parts", Arr, "Every part's report, failures and all: `rebuild`'s answer."),
        key("placed", Arr, "The assemblies' placed parts that failed."),
        key("warnings", Arr, "The rebuild's warnings."),
    ],
    InvalidExtent => [
        key("feature", Str, "The feature whose extent it is."),
        key("place", Str, "The hole's place that drills away from its targets."),
        key("role", Str, "The role at fault (`axis`)."),
        key("reference", Str, "The reference it extends to."),
        key("kernel", Str, "What ryukei said, as text."),
        key("length", Num, "How far the reference is along the sweep, in metres: not past the sketch's plane."),
    ],
    DependencyProjectMismatch => [
        key("project", Str, "The project ID locked or expected."),
        key("got", Str, "The project ID found there."),
        alias("found", "got"),
        key("url", Str, "The dependency's URL."),
        key("part", Str, "The part whose release was being read."),
        key("instance", Str, "The instance that places the release being read."),
        key("insert", Str, "The insert that takes the release being read."),
        key("rev", Any, "The revision being read, as an object with its `label` and `project`."),
    ],
    PropertyInvalid => [
        key("property", Str, "The property at fault."),
        key("part", Str, "The part it is on."),
        key("value", Any, "The value given."),
        key("missing", Any, "What is missing."),
        key("parts", Arr, "The parts still setting it, when its declaration can't be removed."),
        key("item", Str, "The item it is on."),
    ],
    ProfileInvalid => [
        key("entities", Arr, "The sketch entities at fault."),
        key("reason", Str, "Why, as a word agents branch on (`branches`, `open_profile`)."),
        key("kernel", Str, "What ryukei said, as text."),
        key("feature", Str, "The feature whose profile it is."),
        key("points", Any, "The points at fault."),
        key("role", Str, "The role the profile plays."),
        key("face", Str, "The face used as the profile."),
        key("chars", Arr, "The characters at fault, by index in the text (a text's glyphs, ryucad 55.B)."),
    ],
    WrongPartKind => [
        key("part", Str, "The part of the wrong kind."),
        key("feature", Str, "The feature that needs another kind."),
        key("kind", Str, "The kind it is (`assembly`)."),
        key("type", Str, "The feature type that needs another kind."),
    ],
    OperationNoEffect => [
        key("part", Str, "The part of the feature that would change nothing."),
        key("feature", Str, "The feature that would change nothing."),
        key(
            "skipped",
            Arr,
            "Each tool's feature_no_effect warning, as the rebuild gives it (#1944).",
        ),
        key("tool", Str, "The tool that touches nothing."),
        key("target", Str, "The target left unchanged."),
        key("side", Str, "The side kept."),
        key("point", Str, "The point at fault."),
        key("annotation", Str, "The annotation that would change nothing."),
        key("seed", Str, "The pattern seed that applied nothing."),
        key("instance", Any, "The pattern instance whose axis misses."),
        key("operation", Str, "What the feature does to its target (`cut`)."),
        key("rev", Any, "The revision of the part it is in: `working`, or an object with the `label` and, for another project's, its `project`."),
    ],
    FeatureNoEffect => [
        key("part", Str, "The part."),
        key("feature", Str, "The feature whose tool changed nothing."),
        key("target", Str, "The solid that tool left unchanged."),
        key("operation", Str, "The operation (`join`, `cut`, `intersect`)."),
        key("tool", Str, "The tool that touched nothing."),
        key("point", Str, "A hole's point or place whose tool it was."),
        key("seed", Str, "A pattern's seed whose instance it was."),
        key("instance", Any, "A pattern's instance (`[i]` or `[i, j]`)."),
    ],
    BeadEndLedOut => [
        key("part", Str, "The part."),
        key("feature", Str, "The feature whose bead was led out."),
        key("end", Str, "Which end of the path: `start` or `end`."),
        key("length", Str, "The lead-out's length, in the project's unit."),
        key("seed", Str, "A pattern's seed whose instance it was."),
        key("instance", Any, "A pattern's instance (`[i]` or `[i, j]`)."),
    ],
    LabelNotFound => [
        key("part", Str, "The part whose label is missing."),
        key("label", Str, "The label asked for."),
        key("project", Str, "The project ID the label was looked for in."),
        key("param", Str, "The request parameter that named the label."),
        key("item", Str, "The item whose label is missing (ryuplm)."),
        key("document", Str, "The document whose label is missing (ryuplm)."),
        key("rev", Any, "The revision asked for: as written, or as an object with its `label` and `project`."),
        key("instance", Str, "The instance that places it."),
        key("insert", Str, "The insert that takes it."),
    ],
    DrcFailed => [
        key("report", Obj, "The board's DRC report: `board`, `findings` and `drc`."),
    ],
    ItemNotFound => [
        key("item", Str, "The item ID or part number asked for."),
        key("cause", Str, "What the search for it as a document said."),
        key("document_path", Str, "The document file looked for too."),
    ],
    ItemClassUnknown => [
        key("item", Str, "The item whose class it is."),
    ],
    PartNumberUnschemed => [
        key("item", Str, "The item whose number matches no scheme."),
        key("value", Str, "The number."),
        key("document", Str, "The document whose number matches no scheme."),
        key("eco", Str, "The ECO whose number matches no scheme."),
        key("kind", Str, "What is numbered: `document` or `eco` (absent for an item)."),
        key("schemes", Arr, "The names of the schemes of its kind."),
    ],
    PartNumberDuplicateElsewhere => [
        key("item", Str, "The item whose number is taken elsewhere."),
        key("value", Str, "The number."),
        key("elsewhere", Obj, "Who has the number: `{catalogue, item, path}`."),
    ],
    ItemLinkDuplicate => [
        key("item", Str, "The item whose link it is."),
        key("product", Str, "The product the link is to (`ryucad`, `ryueda`)."),
        key("other", Str, "The item that already links the representation."),
    ],
    ItemLinkUnresolved => [
        key("item", Str, "The item whose link it is."),
        key("product", Str, "The product the link is to."),
        key("project", Str, "The project ID the link names."),
        key("part", Str, "The part the link names."),
        key("searched", Arr, "The folders searched for the project."),
        key("folder", Str, "The folder that holds the project."),
        key("exe", Str, "The program that couldn't be run."),
        key("cause", Obj, "The reader's error: its code, message and details."),
        key("ryueda", Obj, "ryueda's error, as it gave it."),
    ],
    ItemNumberMismatch => [
        key("item", Str, "The item whose number it is."),
        key("product", Str, "The product of the representation."),
        key("project", Str, "The project ID of the representation."),
        key("part", Str, "The representation's part."),
        key("number", Str, "The number the representation says."),
    ],
    ItemPcbaMismatch => [
        key("item", Str, "The item whose links disagree."),
        key("pcba", Str, "The ryueda project the PCBA document came from."),
        key("project", Str, "The ryueda project the item's design link names."),
        key("part", Str, "The ryucad PCBA assembly the item links."),
    ],
    ComponentUnsourced => [
        key("part", Str, "The component part."),
        key("feature", Str, "Its component feature."),
    ],
    ComponentSeriesUnsupported => [
        key("mpn", Str, "The part number given."),
        key("known", Arr, "The families a component can be."),
        key("series", Str, "The series the part number's first part names."),
        key("decoded", Arr, "The series whose part numbers ryucad reads."),
    ],
    ComponentsSourceUnreachable => [
        key("source", Str, "The catalogue (`jlcmc`)."),
        key("url", Str, "The address that didn't answer."),
        key("status", Num, "The HTTP status it answered with, where it answered."),
    ],
    ComponentsSourceRefused => [
        key("source", Str, "The catalogue (`jlcmc`)."),
        key("series", Str, "The series whose page didn't read."),
        key("url", Str, "The page."),
        key("reason", Str, "`not_found`, `no_state` or `shape`."),
    ],
    ComponentsCacheStale => [
        key("source", Str, "The catalogue (`jlcmc`)."),
        key("reason", Str, "`missing` (never synced here) or `stale`."),
        key("series", Arr, "The series concerned."),
        key("age_days", Num, "How many days old the oldest is."),
        key("command", Str, "The sync to run."),
    ],
    FastenerPartChanged => [
        key("part", Str, "The part holding the hole."),
        key("feature", Str, "The hole."),
        key("fastener_part", Str, "The component part its fastener names."),
        key("pinned", Any, "The head the hole pinned."),
        key("now", Any, "The head the part has now, or null when it is gone."),
    ],
    HoleUnfastened => [
        key("assembly", Str, "The assembly."),
        key("joint", Str, "The joint: its head hole's reference under its occurrence."),
        key("members", Arr, "Each member's reference and role."),
        key("lengths", Any, "The screw lengths that fit, or null when the thread is unknown."),
    ],
    FastenerUnholed => [
        key("assembly", Str, "The assembly."),
        key("fastener", Str, "The screw's occurrence."),
        key("part", Str, "Its component part."),
    ],
    FastenerShort => [
        key("assembly", Str, "The assembly."),
        key("joint", Str, "The joint."),
        key("fastener", Str, "The screw's occurrence."),
        key("reason", Str, "`engagement` or `no_thread`."),
        key("length_mm", Num, "The screw's length."),
        key("engaged_mm", Num, "How far it engages its thread."),
        key("needed_mm", Num, "How far the rule asks."),
        key("lengths", Any, "The lengths that fit."),
    ],
    FastenerLong => [
        key("assembly", Str, "The assembly."),
        key("joint", Str, "The joint."),
        key("fastener", Str, "The screw's occurrence."),
        key("length_mm", Num, "The screw's length."),
        key("max_mm", Num, "The longest that fits."),
        key("lengths", Any, "The lengths that fit."),
    ],
    FastenerSizeMismatch => [
        key("assembly", Str, "The assembly."),
        key("joint", Str, "The joint."),
        key("fastener", Str, "The screw's occurrence."),
        key("reason", Str, "`thread`, `clearance` or `head` (a check finding), or `screw` or `series` (a placing refusal: the screw named isn't the joint's size, or its series has no entry of that size)."),
        key("member", Str, "The member that doesn't take it, where one does."),
        key("size", Str, "A placing refusal's: the joint's size."),
        key("screw", Any, "The screw's size."),
        key("hole", Any, "The member's size."),
        key("series", Str, "A `series` refusal's: the series named."),
        key("sizes", Arr, "A `series` refusal's: the sizes the series has."),
    ],
    FastenerMisaligned => [
        key("assembly", Str, "The assembly."),
        key("joint", Str, "The joint."),
        key("fastener", Str, "The screw's occurrence, or null for a joint with none."),
        key("reason", Str, "`clearance`, `thread` or `not_seated`."),
        key("member", Str, "The member it doesn't pass, where one."),
        key("offset_mm", Num, "How far the axis is off."),
        key("room_mm", Num, "How far it may be off."),
    ],
    FastenerCannotCheck => [
        key("assembly", Str, "The assembly."),
        key("joint", Str, "The joint."),
    ],
    FastenerNoLength => [
        key("assembly", Str, "The assembly."),
        key("joint", Str, "The joint."),
        key("series", Str, "The screw series whose lengths were looked at."),
        key("size", Str, "Its size."),
        key("min_mm", Num, "The shortest screw the rule asks, with its washers and nut."),
        key("max_mm", Any, "The longest the free reach allows, or null when nothing limits it."),
        key("on_sale_mm", Arr, "The lengths on sale in that size."),
        key("source", Str, "`catalogue`, `components.json` or `part`, where they were read."),
    ],
    FastenerNeedsNut => [
        key("assembly", Str, "The assembly."),
        key("joint", Str, "The joint."),
        key("size", Str, "The thread a nut must take."),
        key("series", Arr, "The hex nut series components.json or the cache holds in that size."),
    ],
    ManufactureNotSheet => [
        key("part", Str, "The part."),
        key("process", Str, "The process asked: `sheet_metal`."),
        key("reason", Str, "Why `sheet.get` reads no sheet (`not_sheet` and the rest)."),
    ],
    ManufactureNeedsDrawing => [
        key("part", Str, "The part."),
        key("threads", Num, "Its tapped holes."),
        key("fits", Num, "Its holes with a fit."),
    ],
    ManufactureUnreleased => [
        key("part", Str, "The part."),
        key("state", Str, "Its release state (`in_work`, `released`, `modified`, `obsolete`)."),
    ],
    ManufactureNoMaterial => [
        key("part", Str, "The part."),
    ],
    ManufactureInsertsDiffer => [
        key("part", Str, "The part."),
        key("assembly", Str, "The assembly `--in` named."),
        key("occurrences", Arr, "Each occurrence (`<asm>/<path>`) and its inserts, `{occurrence, inserts: [{mpn, part, count}]}`."),
    ],
    MassUncertain => [
        key("part", Str, "The part."),
        key("solids", Arr, "Its solids whose volume can't be vouched for (`<part>/<solid>`)."),
        key("volume_m3", Num, "The volume as measured."),
        key("bound_m3", Num, "How far off it may be."),
    ],
    AmlComponentMissing => [
        key("item", Str, "The item whose AML lacks it."),
        key("product", Str, "The product the link is to."),
        key("project", Str, "The project ID the link names."),
        key("part", Str, "The component part the link names."),
        key("manufacturer", Str, "The component's supplier."),
        key("mpn", Str, "The component's part number."),
    ],
    BomUnlinked => [
        key("item", Str, "The item whose BOM it is."),
        key("unlinked", Arr, "The representation's lines no item links."),
    ],
    BomLineTwice => [
        key("item", Str, "The item whose BOM it is."),
        key("line", Str, "The line that names the child."),
        key("child", Str, "The item its representation places too."),
        key("first", Str, "Two own lines alike: the earlier line (#1164)."),
    ],
    BomUnread => [
        key("item", Str, "The item whose BOM it is."),
        key("product", Str, "The product of the representation."),
        key("project", Str, "The project ID of the representation."),
        key("part", Str, "The representation's part: the assembly or design read."),
        key("path", Str, "The file that can't be read, in the representation's project."),
        key("format", Num, "The file's format, when it is newer than what is read."),
        key("supported", Num, "The newest format read, when the file's is newer."),
        key("feature", Str, "The assembly's feature the file is."),
        key("child", Str, "The placed part the file is of, when it is a line all the same."),
        key("rev", Str, "What it was read at: `working` or a commit."),
        key("cause", Obj, "The reader's own error."),
    ],
    BomUncounted => [
        key("item", Str, "The item whose BOM it is."),
        key("product", Str, "The product of the representation."),
        key("project", Str, "The project ID of the representation."),
        key("part", Str, "The representation's part: the assembly read."),
        key("path", Str, "The pattern's file, in the representation's project."),
        key("feature", Str, "The pattern."),
        key("rev", Str, "What it was read at: `working` or a commit."),
        key("cause", Obj, "Why its copies can't be counted, the reader's own error."),
    ],
    BomCycle => [
        key("item", Str, "The first item of the cycle."),
        key("cycle", Arr, "The items of the cycle, in order."),
    ],
    BomAmountMissing => [
        key("item", Str, "The item counted in a unit that isn't each."),
        key("unit", Str, "The unit the item is counted in."),
    ],
    BoardStackupInvalid => [],
    DwgViewOverlap => [
        key("board", Str, "The board the document is of."),
        key("document", Str, "The board document."),
        key("sheet", Str, "The sheet, by key."),
        key("views", Arr, "The two views, by key."),
        key("lint", Bool, "Always true: a drawing lint finding."),
        key("points", Num, "What the finding takes from its sheet's score."),
        key("fixes", Arr, "Op batches for `board document edit` that each fix it."),
    ],
    DwgOutside => [
        key("board", Str, "The board the document is of."),
        key("document", Str, "The board document."),
        key("sheet", Str, "The sheet, by key."),
        key("annotation", Str, "The annotation or view past the drawing area, by key."),
        key("lint", Bool, "Always true: a drawing lint finding."),
        key("points", Num, "What the finding takes from its sheet's score."),
        key("fixes", Arr, "Op batches for `board document edit` that each fix it."),
    ],
    DwgTextOverlap => [
        key("board", Str, "The board the document is of."),
        key("document", Str, "The board document."),
        key("sheet", Str, "The sheet, by key."),
        key("annotations", Arr, "The two annotations, by key."),
        key("lint", Bool, "Always true: a drawing lint finding."),
        key("points", Num, "What the finding takes from its sheet's score."),
        key("fixes", Arr, "Op batches for `board document edit` that each fix it."),
    ],
    DwgDimensionCrossing => [
        key("board", Str, "The board the document is of."),
        key("document", Str, "The board document."),
        key("sheet", Str, "The sheet, by key."),
        key("annotations", Arr, "The two dimensions, by key."),
        key("lint", Bool, "Always true: a drawing lint finding."),
        key("points", Num, "What the finding takes from its sheet's score."),
        key("fixes", Arr, "Op batches for `board document edit` that each fix it."),
    ],
    DwgOverallUndimensioned => [
        key("board", Str, "The board the document is of."),
        key("document", Str, "The board document."),
        key("sheet", Str, "The sheet, by key."),
        key("extent", Str, "The extent with no dimension: x or y."),
        key("lint", Bool, "Always true: a drawing lint finding."),
        key("points", Num, "What the finding takes from its sheet's score."),
        key("fixes", Arr, "Op batches for `board document edit` that each fix it."),
    ],
    DwgDrillTableMissing => [
        key("board", Str, "The board the document is of."),
        key("document", Str, "The board document."),
        key("sheet", Str, "The sheet, by key."),
        key("lint", Bool, "Always true: a drawing lint finding."),
        key("points", Num, "What the finding takes from its sheet's score."),
        key("fixes", Arr, "Op batches for `board document edit` that each fix it."),
    ],
    DwgStackupMissing => [
        key("board", Str, "The board the document is of."),
        key("document", Str, "The board document."),
        key("sheet", Str, "The sheet, by key."),
        key("layers", Num, "The board's copper layers."),
        key("lint", Bool, "Always true: a drawing lint finding."),
        key("points", Num, "What the finding takes from its sheet's score."),
        key("fixes", Arr, "Op batches for `board document edit` that each fix it."),
    ],
    DwgBottomViewMissing => [
        key("board", Str, "The board the document is of."),
        key("document", Str, "The board document."),
        key("sheet", Str, "The sheet, by key."),
        key("parts", Num, "The parts placed on the bottom."),
        key("lint", Bool, "Always true: a drawing lint finding."),
        key("points", Num, "What the finding takes from its sheet's score."),
        key("fixes", Arr, "Op batches for `board document edit` that each fix it."),
    ],
    DwgBomMissing => [
        key("board", Str, "The board the document is of."),
        key("document", Str, "The board document."),
        key("sheet", Str, "The sheet, by key."),
        key("lint", Bool, "Always true: a drawing lint finding."),
        key("points", Num, "What the finding takes from its sheet's score."),
        key("fixes", Arr, "Op batches for `board document edit` that each fix it."),
    ],
    DwgPartNumberMissing => [
        key("board", Str, "The board the document is of."),
        key("document", Str, "The board document."),
        key("sheet", Str, "The sheet, by key."),
        key("parts", Arr, "Every fitted part with no part number, by designator."),
        key("lint", Bool, "Always true: a drawing lint finding."),
        key("points", Num, "What the finding takes from its sheet's score."),
        key("fixes", Arr, "Empty: only the designer knows the number."),
    ],
    DwgFieldMissing => [
        key("board", Str, "The board the document is of."),
        key("document", Str, "The board document."),
        key("sheet", Str, "The sheet, by key."),
        key("field", Str, "The field a note asks for."),
        key("annotation", Str, "The note, by key."),
        key("lint", Bool, "Always true: a drawing lint finding."),
        key("points", Num, "What the finding takes from its sheet's score."),
        key("fixes", Arr, "Op batches for `board document edit` that each fix it."),
    ],
    PcbDecapFar => [
        key("board", Str, "The board."),
        key("lint", Bool, "Always true: a board lint finding."),
        key("points", Num, "What it takes from the board's score: weight times units."),
        key("units", Num, "How many of its rule's units it is."),
        key("measured", Num, "What was measured, in `unit`."),
        key("limit", Num, "The parameter it was judged against, in `unit`."),
        key("unit", Str, "`nm`, `per_mille`, `mdeg` or `count`."),
        key("params", Obj, "The parameters that judged it, each with its value and source (`default`, `lint.json`, `project` or `org`, or one scoped preference's, `[<layer>:]scoped:<id>`)."),
        key("capacitor", Str, "The capacitor, by designator."),
        key("pin", Str, "The pin it serves, `<refdes>/<pin>`."),
        key("loop_nm", Num, "The loop: the supply half plus the return half, in nanometres."),
        key("supply_nm", Num, "From the served pin to the capacitor, along the copper."),
        key("return_nm", Num, "From the capacitor's other pad to its nearest via on that net."),
        key("at", Arr, "The served pin's pad: `[x, y]`, nanometres."),
        key(
            "reach_nm",
            Num,
            "How far from `at` the loop was measured, in nanometres: an edit nearer judges it again.",
        ),
    ],
    PcbIdiomApart => [
        key("board", Str, "The board."),
        key("lint", Bool, "Always true: a board lint finding."),
        key("points", Num, "What it takes from the board's score: weight times units."),
        key("units", Num, "How many of its rule's units it is."),
        key("measured", Num, "What was measured, in `unit`."),
        key("limit", Num, "The parameter it was judged against, in `unit`."),
        key("unit", Str, "`nm`, `per_mille`, `mdeg` or `count`."),
        key("params", Obj, "The parameters that judged it, each with its value and source (`default`, `lint.json`, `project` or `org`, or one scoped preference's, `[<layer>:]scoped:<id>`)."),
        key("part", Str, "The idiom's part, by designator."),
        key("kind", Str, "The idiom: `pull_up`, `pull_down`, `series_termination` or `crystal`."),
        key("serves", Str, "The pad it serves."),
        key("distance_nm", Num, "From its nearest pad to the served pad."),
    ],
    PcbRotationMixed => [
        key("board", Str, "The board."),
        key("lint", Bool, "Always true: a board lint finding."),
        key("points", Num, "What it takes from the board's score: weight times units."),
        key("units", Num, "How many of its rule's units it is."),
        key("measured", Num, "What was measured, in `unit`."),
        key("limit", Num, "The parameter it was judged against, in `unit`."),
        key("unit", Str, "`nm`, `per_mille`, `mdeg` or `count`."),
        key("params", Obj, "The parameters that judged it, each with its value and source (`default`, `lint.json`, `project` or `org`, or one scoped preference's, `[<layer>:]scoped:<id>`)."),
        key("row", Arr, "The row's parts, by designator."),
        key("rotation_mdeg", Num, "This part's rotation."),
        key("most_mdeg", Num, "The row's most common rotation."),
    ],
    PcbPin1Inconsistent => [
        key("board", Str, "The board."),
        key("lint", Bool, "Always true: a board lint finding."),
        key("points", Num, "What it takes from the board's score: weight times units."),
        key("units", Num, "How many of its rule's units it is."),
        key("measured", Num, "What was measured, in `unit`."),
        key("limit", Num, "The parameter it was judged against, in `unit`."),
        key("unit", Str, "`nm`, `per_mille`, `mdeg` or `count`."),
        key("params", Obj, "The parameters that judged it, each with its value and source (`default`, `lint.json`, `project` or `org`, or one scoped preference's, `[<layer>:]scoped:<id>`)."),
        key("footprint", Str, "The footprint."),
        key("quadrant", Str, "Where its marked pad lies in the part frame."),
        key("most", Str, "Where most parts of the footprint have theirs."),
    ],
    PcbOffGrid => [
        key("board", Str, "The board."),
        key("lint", Bool, "Always true: a board lint finding."),
        key("points", Num, "What it takes from the board's score: weight times units."),
        key("units", Num, "How many of its rule's units it is."),
        key("measured", Num, "What was measured, in `unit`."),
        key("limit", Num, "The parameter it was judged against, in `unit`."),
        key("unit", Str, "`nm`, `per_mille`, `mdeg` or `count`."),
        key("params", Obj, "The parameters that judged it, each with its value and source (`default`, `lint.json`, `project` or `org`, or one scoped preference's, `[<layer>:]scoped:<id>`)."),
        key("at", Arr, "The placement, in nanometres."),
        key("grid_nm", Num, "The placement grid."),
        key("off_nm", Num, "How far off the grid, the larger axis."),
    ],
    PcbOutOfLine => [
        key("board", Str, "The board."),
        key("lint", Bool, "Always true: a board lint finding."),
        key("points", Num, "What it takes from the board's score: weight times units."),
        key("units", Num, "How many of its rule's units it is."),
        key("measured", Num, "What was measured, in `unit`."),
        key("limit", Num, "The parameter it was judged against, in `unit`."),
        key("unit", Str, "`nm`, `per_mille`, `mdeg` or `count`."),
        key("params", Obj, "The parameters that judged it, each with its value and source (`default`, `lint.json`, `project` or `org`, or one scoped preference's, `[<layer>:]scoped:<id>`)."),
        key("row", Arr, "The row's parts, by designator."),
        key("off_nm", Num, "How far off the row's median line."),
        key("grid_nm", Num, "The placement grid."),
    ],
    PcbConnectorInward => [
        key("board", Str, "The board."),
        key("lint", Bool, "Always true: a board lint finding."),
        key("points", Num, "What it takes from the board's score: weight times units."),
        key("units", Num, "How many of its rule's units it is."),
        key("measured", Num, "What was measured, in `unit`."),
        key("limit", Num, "The parameter it was judged against, in `unit`."),
        key("unit", Str, "`nm`, `per_mille`, `mdeg` or `count`."),
        key("params", Obj, "The parameters that judged it, each with its value and source (`default`, `lint.json`, `project` or `org`, or one scoped preference's, `[<layer>:]scoped:<id>`)."),
        key("edge_nm", Num, "From its courtyard to the nearest edge."),
        key("facing", Str, "`out`, `in` or `none` (no mating side)."),
    ],
    PcbCrowded => [
        key("board", Str, "The board."),
        key("lint", Bool, "Always true: a board lint finding."),
        key("points", Num, "What it takes from the board's score: weight times units."),
        key("units", Num, "How many of its rule's units it is."),
        key("measured", Num, "What was measured, in `unit`."),
        key("limit", Num, "The parameter it was judged against, in `unit`."),
        key("unit", Str, "`nm`, `per_mille`, `mdeg` or `count`."),
        key("params", Obj, "The parameters that judged it, each with its value and source (`default`, `lint.json`, `project` or `org`, or one scoped preference's, `[<layer>:]scoped:<id>`)."),
        key("cell", Arr, "The cell's box, in nanometres."),
        key("side", Str, "`top` or `bottom`."),
        key("per_mille", Num, "The courtyards' share of the cell."),
        key("parts", Arr, "The parts in it, by designator."),
    ],
    PcbAccessBlocked => [
        key("board", Str, "The board."),
        key("lint", Bool, "Always true: a board lint finding."),
        key("points", Num, "What it takes from the board's score: weight times units."),
        key("units", Num, "How many of its rule's units it is."),
        key("measured", Num, "What was measured, in `unit`."),
        key("limit", Num, "The parameter it was judged against, in `unit`."),
        key("unit", Str, "`nm`, `per_mille`, `mdeg` or `count`."),
        key("params", Obj, "The parameters that judged it, each with its value and source (`default`, `lint.json`, `project` or `org`, or one scoped preference's, `[<layer>:]scoped:<id>`)."),
        key("part", Str, "The part whose access keepout it is."),
        key("keepout", Str, "The keepout."),
        key("by", Str, "The other part."),
        key("gap_nm", Num, "The gap between them."),
    ],
    PcbDetour => [
        key("board", Str, "The board."),
        key("lint", Bool, "Always true: a board lint finding."),
        key("points", Num, "What it takes from the board's score: weight times units."),
        key("units", Num, "How many of its rule's units it is."),
        key("measured", Num, "What was measured, in `unit`."),
        key("limit", Num, "The parameter it was judged against, in `unit`."),
        key("unit", Str, "`nm`, `per_mille`, `mdeg` or `count`."),
        key("params", Obj, "The parameters that judged it, each with its value and source (`default`, `lint.json`, `project` or `org`, or one scoped preference's, `[<layer>:]scoped:<id>`)."),
        key("net", Str, "The net."),
        key("from", Str, "One pad."),
        key("to", Str, "The other pad."),
        key("routed_nm", Num, "Its routed length."),
        key("direct_nm", Num, "The straight line between the pads."),
        key("ratio_per_mille", Num, "Routed over direct."),
    ],
    PcbBends => [
        key("board", Str, "The board."),
        key("lint", Bool, "Always true: a board lint finding."),
        key("points", Num, "What it takes from the board's score: weight times units."),
        key("units", Num, "How many of its rule's units it is."),
        key("measured", Num, "What was measured, in `unit`."),
        key("limit", Num, "The parameter it was judged against, in `unit`."),
        key("unit", Str, "`nm`, `per_mille`, `mdeg` or `count`."),
        key("params", Obj, "The parameters that judged it, each with its value and source (`default`, `lint.json`, `project` or `org`, or one scoped preference's, `[<layer>:]scoped:<id>`)."),
        key("net", Str, "The net."),
        key("turns", Num, "Its turns."),
        key("bends_max", Num, "The most lint allows without points."),
    ],
    PcbJog => [
        key("board", Str, "The board."),
        key("lint", Bool, "Always true: a board lint finding."),
        key("points", Num, "What it takes from the board's score: weight times units."),
        key("units", Num, "How many of its rule's units it is."),
        key("measured", Num, "What was measured, in `unit`."),
        key("limit", Num, "The parameter it was judged against, in `unit`."),
        key("unit", Str, "`nm`, `per_mille`, `mdeg` or `count`."),
        key("params", Obj, "The parameters that judged it, each with its value and source (`default`, `lint.json`, `project` or `org`, or one scoped preference's, `[<layer>:]scoped:<id>`)."),
        key("net", Str, "The net."),
        key("at", Arr, "The short segment's middle."),
        key("length_nm", Num, "The short segment's length."),
    ],
    PcbRightAngle => [
        key("board", Str, "The board."),
        key("lint", Bool, "Always true: a board lint finding."),
        key("points", Num, "What it takes from the board's score: weight times units."),
        key("units", Num, "How many of its rule's units it is."),
        key("measured", Num, "What was measured, in `unit`."),
        key("limit", Num, "The parameter it was judged against, in `unit`."),
        key("unit", Str, "`nm`, `per_mille`, `mdeg` or `count`."),
        key("params", Obj, "The parameters that judged it, each with its value and source (`default`, `lint.json`, `project` or `org`, or one scoped preference's, `[<layer>:]scoped:<id>`)."),
        key("net", Str, "The net."),
        key("at", Arr, "The first corner."),
    ],
    PcbOffaxisEntry => [
        key("board", Str, "The board."),
        key("lint", Bool, "Always true: a board lint finding."),
        key("points", Num, "What it takes from the board's score: weight times units."),
        key("units", Num, "How many of its rule's units it is."),
        key("measured", Num, "What was measured, in `unit`."),
        key("limit", Num, "The parameter it was judged against, in `unit`."),
        key("unit", Str, "`nm`, `per_mille`, `mdeg` or `count`."),
        key("params", Obj, "The parameters that judged it, each with its value and source (`default`, `lint.json`, `project` or `org`, or one scoped preference's, `[<layer>:]scoped:<id>`)."),
        key("net", Str, "The net."),
        key("pad", Str, "The pad."),
        key("side", Str, "The side it enters by."),
        key("off_mdeg", Num, "The angle off the pad's outward normal."),
    ],
    PcbViaNearPad => [
        key("board", Str, "The board."),
        key("lint", Bool, "Always true: a board lint finding."),
        key("points", Num, "What it takes from the board's score: weight times units."),
        key("units", Num, "How many of its rule's units it is."),
        key("measured", Num, "What was measured, in `unit`."),
        key("limit", Num, "The parameter it was judged against, in `unit`."),
        key("unit", Str, "`nm`, `per_mille`, `mdeg` or `count`."),
        key("params", Obj, "The parameters that judged it, each with its value and source (`default`, `lint.json`, `project` or `org`, or one scoped preference's, `[<layer>:]scoped:<id>`)."),
        key("net", Str, "The net."),
        key("pad", Str, "The pad."),
        key("via", Str, "The via's ID."),
        key("distance_nm", Num, "The gap between their copper."),
    ],
    PcbUnderPart => [
        key("board", Str, "The board."),
        key("lint", Bool, "Always true: a board lint finding."),
        key("points", Num, "What it takes from the board's score: weight times units."),
        key("units", Num, "How many of its rule's units it is."),
        key("measured", Num, "What was measured, in `unit`."),
        key("limit", Num, "The parameter it was judged against, in `unit`."),
        key("unit", Str, "`nm`, `per_mille`, `mdeg` or `count`."),
        key("params", Obj, "The parameters that judged it, each with its value and source (`default`, `lint.json`, `project` or `org`, or one scoped preference's, `[<layer>:]scoped:<id>`)."),
        key("drc", Str, "The DRC finding's ID."),
        key("drc_details", Obj, "The DRC finding's details."),
    ],
    PcbViasPerNet => [
        key("board", Str, "The board."),
        key("lint", Bool, "Always true: a board lint finding."),
        key("points", Num, "What it takes from the board's score: weight times units."),
        key("units", Num, "How many of its rule's units it is."),
        key("measured", Num, "What was measured, in `unit`."),
        key("limit", Num, "The parameter it was judged against, in `unit`."),
        key("unit", Str, "`nm`, `per_mille`, `mdeg` or `count`."),
        key("params", Obj, "The parameters that judged it, each with its value and source (`default`, `lint.json`, `project` or `org`, or one scoped preference's, `[<layer>:]scoped:<id>`)."),
        key("net", Str, "The net."),
        key("vias", Num, "Its vias."),
        key("allowed", Num, "What lint allows without points."),
    ],
    PcbSplitCrossing => [
        key("board", Str, "The board."),
        key("lint", Bool, "Always true: a board lint finding."),
        key("points", Num, "What it takes from the board's score: weight times units."),
        key("units", Num, "How many of its rule's units it is."),
        key("measured", Num, "What was measured, in `unit`."),
        key("limit", Num, "The parameter it was judged against, in `unit`."),
        key("unit", Str, "`nm`, `per_mille`, `mdeg` or `count`."),
        key("params", Obj, "The parameters that judged it, each with its value and source (`default`, `lint.json`, `project` or `org`, or one scoped preference's, `[<layer>:]scoped:<id>`)."),
        key("drc", Str, "The DRC finding's ID."),
        key("drc_details", Obj, "The DRC finding's details."),
    ],
    PcbUnreferenced => [
        key("board", Str, "The board."),
        key("lint", Bool, "Always true: a board lint finding."),
        key("points", Num, "What it takes from the board's score: weight times units."),
        key("units", Num, "How many of its rule's units it is."),
        key("measured", Num, "What was measured, in `unit`."),
        key("limit", Num, "The parameter it was judged against, in `unit`."),
        key("unit", Str, "`nm`, `per_mille`, `mdeg` or `count`."),
        key("params", Obj, "The parameters that judged it, each with its value and source (`default`, `lint.json`, `project` or `org`, or one scoped preference's, `[<layer>:]scoped:<id>`)."),
        key("drc", Str, "The DRC finding's ID, when priced from one."),
        key("drc_details", Obj, "The DRC finding's details, when priced from one."),
        key("net", Str, "The net."),
        key("layer", Str, "The track's layer."),
        key("run_nm", Num, "How long it runs with nothing under it."),
    ],
    PcbWidthForCurrent => [
        key("board", Str, "The board."),
        key("lint", Bool, "Always true: a board lint finding."),
        key("points", Num, "What it takes from the board's score: weight times units."),
        key("units", Num, "How many of its rule's units it is."),
        key("measured", Num, "What was measured, in `unit`."),
        key("limit", Num, "The parameter it was judged against, in `unit`."),
        key("unit", Str, "`nm`, `per_mille`, `mdeg` or `count`."),
        key("params", Obj, "The parameters that judged it, each with its value and source (`default`, `lint.json`, `project` or `org`, or one scoped preference's, `[<layer>:]scoped:<id>`)."),
        key("net", Str, "The rail's net."),
        key("width_nm", Num, "The track's width."),
        key("needed_nm", Num, "IPC-2221's width, with the margin."),
        key("current_ma", Num, "The current of the loads the track alone feeds, in milliamperes."),
    ],
    PcbPlaneFragmented => [
        key("board", Str, "The board."),
        key("lint", Bool, "Always true: a board lint finding."),
        key("points", Num, "What it takes from the board's score: weight times units."),
        key("units", Num, "How many of its rule's units it is."),
        key("measured", Num, "What was measured, in `unit`."),
        key("limit", Num, "The parameter it was judged against, in `unit`."),
        key("unit", Str, "`nm`, `per_mille`, `mdeg` or `count`."),
        key("params", Obj, "The parameters that judged it, each with its value and source (`default`, `lint.json`, `project` or `org`, or one scoped preference's, `[<layer>:]scoped:<id>`)."),
        key("pour", Str, "The pour."),
        key("layer", Str, "Its layer."),
        key("fragments", Num, "Its fill's pieces past the first."),
        key("necks", Arr, "Its necks' places."),
    ],
    PcbSwissCheese => [
        key("board", Str, "The board."),
        key("lint", Bool, "Always true: a board lint finding."),
        key("points", Num, "What it takes from the board's score: weight times units."),
        key("units", Num, "How many of its rule's units it is."),
        key("measured", Num, "What was measured, in `unit`."),
        key("limit", Num, "The parameter it was judged against, in `unit`."),
        key("unit", Str, "`nm`, `per_mille`, `mdeg` or `count`."),
        key("params", Obj, "The parameters that judged it, each with its value and source (`default`, `lint.json`, `project` or `org`, or one scoped preference's, `[<layer>:]scoped:<id>`)."),
        key("pour", Str, "The pour."),
        key("layer", Str, "Its layer."),
        key("void_per_mille", Num, "Its voids' share of its drawn area."),
    ],
    PcbCopperImbalance => [
        key("board", Str, "The board."),
        key("lint", Bool, "Always true: a board lint finding."),
        key("points", Num, "What it takes from the board's score: weight times units."),
        key("units", Num, "How many of its rule's units it is."),
        key("measured", Num, "What was measured, in `unit`."),
        key("limit", Num, "The parameter it was judged against, in `unit`."),
        key("unit", Str, "`nm`, `per_mille`, `mdeg` or `count`."),
        key("params", Obj, "The parameters that judged it, each with its value and source (`default`, `lint.json`, `project` or `org`, or one scoped preference's, `[<layer>:]scoped:<id>`)."),
        key("layers", Arr, "The two layers."),
        key("area_nm2", Arr, "Each layer's copper area, estimated."),
        key("ratio_per_mille", Num, "The larger over the smaller."),
        key("estimate", Str, "How the areas were estimated."),
    ],
    PcbStitchingSparse => [
        key("board", Str, "The board."),
        key("lint", Bool, "Always true: a board lint finding."),
        key("points", Num, "What it takes from the board's score: weight times units."),
        key("units", Num, "How many of its rule's units it is."),
        key("measured", Num, "What was measured, in `unit`."),
        key("limit", Num, "The parameter it was judged against, in `unit`."),
        key("unit", Str, "`nm`, `per_mille`, `mdeg` or `count`."),
        key("params", Obj, "The parameters that judged it, each with its value and source (`default`, `lint.json`, `project` or `org`, or one scoped preference's, `[<layer>:]scoped:<id>`)."),
        key("via", Str, "The fast net's via, when that's the finding."),
        key("pour", Str, "The ground pour, when its edge is."),
        key("gap_nm", Num, "The distance to a ground via, or the gap along the edge."),
    ],
    PcbDesignatorFar => [
        key("board", Str, "The board."),
        key("lint", Bool, "Always true: a board lint finding."),
        key("points", Num, "What it takes from the board's score: weight times units."),
        key("units", Num, "How many of its rule's units it is."),
        key("measured", Num, "What was measured, in `unit`."),
        key("limit", Num, "The parameter it was judged against, in `unit`."),
        key("unit", Str, "`nm`, `per_mille`, `mdeg` or `count`."),
        key("params", Obj, "The parameters that judged it, each with its value and source (`default`, `lint.json`, `project` or `org`, or one scoped preference's, `[<layer>:]scoped:<id>`)."),
        key("refdes", Str, "The designator."),
        key("gap_nm", Num, "From its text to its part's courtyard."),
    ],
    PcbDesignatorStyle => [
        key("board", Str, "The board."),
        key("lint", Bool, "Always true: a board lint finding."),
        key("points", Num, "What it takes from the board's score: weight times units."),
        key("units", Num, "How many of its rule's units it is."),
        key("measured", Num, "What was measured, in `unit`."),
        key("limit", Num, "The parameter it was judged against, in `unit`."),
        key("unit", Str, "`nm`, `per_mille`, `mdeg` or `count`."),
        key("params", Obj, "The parameters that judged it, each with its value and source (`default`, `lint.json`, `project` or `org`, or one scoped preference's, `[<layer>:]scoped:<id>`)."),
        key("refdes", Str, "The designator."),
        key("height_nm", Num, "Its text height."),
        key("most_nm", Num, "Its side's most common height."),
    ],
    PcbPolarityMarkMissing => [
        key("board", Str, "The board."),
        key("lint", Bool, "Always true: a board lint finding."),
        key("points", Num, "What it takes from the board's score: weight times units."),
        key("units", Num, "How many of its rule's units it is."),
        key("measured", Num, "What was measured, in `unit`."),
        key("limit", Num, "The parameter it was judged against, in `unit`."),
        key("unit", Str, "`nm`, `per_mille`, `mdeg` or `count`."),
        key("params", Obj, "The parameters that judged it, each with its value and source (`default`, `lint.json`, `project` or `org`, or one scoped preference's, `[<layer>:]scoped:<id>`)."),
        key("footprint", Str, "The footprint."),
        key("mark", Str, "What it needs: `pin1`, `cathode` or `plus`."),
        key("pad", Str, "The pad to mark."),
    ],
    PcbBoardTextMissing => [
        key("board", Str, "The board."),
        key("lint", Bool, "Always true: a board lint finding."),
        key("points", Num, "What it takes from the board's score: weight times units."),
        key("units", Num, "How many of its rule's units it is."),
        key("measured", Num, "What was measured, in `unit`."),
        key("limit", Num, "The parameter it was judged against, in `unit`."),
        key("unit", Str, "`nm`, `per_mille`, `mdeg` or `count`."),
        key("params", Obj, "The parameters that judged it, each with its value and source (`default`, `lint.json`, `project` or `org`, or one scoped preference's, `[<layer>:]scoped:<id>`)."),
        key("missing", Str, "`name` or `revision`."),
    ],
    BoardDocumentNotFound => [
        key("board", Str, "The board the document was asked of."),
        key("document", Str, "The document ID asked for."),
        key("documents", Arr, "The documents the board has, by ID."),
    ],
    BoardLayerNotFound => [
        key("layer", Str, "The layer named, which the board's stackup doesn't have."),
    ],
    DrcViaSpan => [
        key("from", Str, "The copper layer the via starts on."),
        key("to", Str, "The copper layer the via ends on."),
    ],
    DrcConnectOffCentre => [
        key("to", Str, "The via or pad the track touches."),
        key("layer", Str, "The copper layer they touch on."),
        key("at", Arr, "The via's or pad's centre, its connect point, in nanometres."),
        key("off_nm", Num, "The distance from the centre to the track's nearest vertex, in nanometres."),
    ],
    DrcSameNetSpacing => [
        key("layer", Str, "The copper layer of the closest gap."),
        key("distance_nm", Num, "The copper distance, in nanometres."),
        key("distance_pm", Num, "The distance in picometres, only where `distance_nm` rounds to `rule_nm` or more (#2791)."),
        key("rule_nm", Num, "The same-net spacing the pair's kinds need, in nanometres."),
        key("kinds", Str, "The pair's kinds, the lesser first (`smd_pad/via`)."),
        key("rule", Str, "Where the spacing came from: `rule:<id>`, `class:<id>`, `board` or `preset:<name>`."),
        key("rule_kind", Str, "The rule's catalogue key: `same_net`."),
        key("uncertain", Bool, "Whether a bound kept the verdict from being exact."),
    ],
    DrcHoleSpacing => [
        key("distance_nm", Num, "The gap between the holes' walls, in nanometres: 0 when they overlap."),
        key("distance_pm", Num, "The distance in picometres, only where `distance_nm` rounds to `rule_nm` or more (#2791)."),
        key("rule_nm", Num, "The hole spacing asked for, in nanometres."),
        key("uncertain", Bool, "Whether a bound kept the verdict from being exact."),
        key("overlapping", Num, "How many holes overlap, when it is three or more."),
        key("at", Arr, "The gap's two ends, in nanometres, in the references' order; for overlapping holes, where two of them do."),
    ],
    DrcHoleClearance => [
        key("layer", Str, "The copper layer the gap was measured on."),
        key("layers", Arr, "The copper layers the item is on."),
        key("distance_nm", Num, "The gap to the hole wall, in nanometres."),
        key("distance_pm", Num, "The distance in picometres, only where `distance_nm` rounds to `rule_nm` or more (#2791)."),
        key("exact", Bool, "Whether the distance is exact."),
        key("bound_nm", Any, "The distance's bound, in nanometres, when it isn't exact."),
        key("uncertain", Bool, "Whether the verdict is uncertain."),
        key("plated", Bool, "Whether the hole is plated."),
        key("rule_nm", Num, "The hole clearance asked for, in nanometres."),
    ],
    DrcViaInPad => [
        key("layer", Str, "The outer copper layer the via meets the pad on."),
        key("uncertain", Bool, "Whether the verdict is uncertain."),
        key("placement", Str, "`in` (the via's disc wholly within the pad's copper) or `across` (touching or straddling its edge)."),
        key("allowed", Str, "What the rules let a via do in that pad: `forbidden`, `filled` or `allowed`."),
        key("rule", Str, "Where that came from: `rule:<id>`, `class:<id>`, `board` or `preset:<name>`."),
        key("rule_kind", Str, "`via_in_pad`."),
        key("fix", Str, "How to clear it."),
    ],
    DrcMaskSliver => [
        key("layer", Str, "The mask layer (`mask.top`, `mask.bottom`)."),
        key("width_nm", Num, "The mask web between the openings, in nanometres."),
        key("rule_nm", Num, "The least web the rule asks, in nanometres."),
        key("rule", Str, "Where that came from: `rule:<id>`, `class:<id>`, `board` or `preset:<name>`."),
        key("rule_kind", Str, "`mask_sliver_min`."),
        key("at", Arr, "The web's narrowest point's two ends, in nanometres."),
        key("uncertain", Bool, "Whether the verdict is uncertain."),
    ],
    DrcMaskOnPad => [
        key("layer", Str, "The mask layer."),
        key("change_nm", Num, "The opening's change from the pad on each side (negative: smaller), in nanometres."),
        key("rule", Str, "Where the change came from: `pad`, `footprint`, `rule:<id>`, `class:<id>`, `board` or `preset:<name>`."),
        key("rule_kind", Str, "`mask.expansion`."),
    ],
    DrcPasteForbidden => [
        key("layer", Str, "The paste layer."),
        key("fix", Str, "How to clear it."),
        key("jumper", Str, "Set when the paste bridges an open jumper's gap: the jumper, as `<board>:<designator>` (ryueda 16.E)."),
        key("pads", Arr, "With `jumper`: the pads its paste joins."),
    ],
    DrcPasteOffPad => [
        key("layer", Str, "The paste layer."),
        key("change_nm", Num, "The paste opening's change from the pad on each side, in nanometres."),
        key("rule", Str, "Where the change came from, as `drc_mask_on_pad`'s."),
        key("rule_kind", Str, "`paste.margin`."),
    ],
    ImportConflict => [
        key("item", Str, "The item whose field changed on both sides."),
        key("key", Str, "The item's key in the source."),
        key("row", Num, "The source's row."),
        key("field", Str, "The field that changed."),
        key("base", Any, "The value the last import wrote (ryueda: the file's BLAKE3 the record held)."),
        key("catalogue", Any, "The value in the catalogue."),
        key("source", Any, "The value in the source (ryueda: the BLAKE3 of the source's version; null when it dropped the file)."),
        key("ours", Any, "ryueda: the BLAKE3 of the project's file now; null when it was deleted."),
        key("taken", Bool, "ryueda: whether `--take source` took the source's version."),
        key("layer", Str, "ryueda: the layer of copper areas the source has and the import never wrote."),
        key("reason", Str, "ryueda: why, as a word agents branch on."),
        key("count", Num, "ryueda: how many copper areas the source has that the import never wrote."),
        key("paths", Arr, "ryueda: those areas' files."),
    ],
    ImportMissing => [
        key("item", Str, "The item the source no longer has, or whose line it lost."),
        key("key", Str, "The item's key in the source."),
        key("revision", Str, "The revision label the source no longer has."),
        key("line", Str, "The BOM line the source no longer has."),
        key("child", Str, "The child item of that line."),
    ],
    ImportAmlIncomplete => [
        key("row", Num, "The source's row."),
        key("key", Str, "The row's key in the source."),
        key("group", Num, "The AML group, the n of aml.<n>."),
        key("missing", Str, "What the group lacks: manufacturer, mpn, or manufacturer and mpn."),
    ],
    ImportMappingInvalid => [
        key("import", Str, "The mapping's name."),
        key("missing", Arr, "The columns the mapping names that the source hasn't."),
        key("columns", Arr, "The columns the source has."),
    ],
    ItemHistoryLabelForeign => [
        key("item", Str, "The item whose history it is."),
        key("label", Str, "The revision label outside the scheme."),
        key("scheme", Str, "The catalogue's revision scheme."),
    ],
    PartNumberTaken => [
        key("status", Num, "The HTTP status the ledger answered."),
        key("service_code", Str, "The ledger's own code."),
        key("service", Any, "The ledger's details: who holds each number."),
    ],
    LedgerUnavailable => [
        key("why", Str, "Why the ledger can't be asked, as a code (`ledger_off`, `review_unreachable`)."),
        key("cause", Obj, "The error asking it gave."),
    ],
    // A warning's code only (`ryuplm::docstore::not_uploaded_warning`):
    // no error carries it, so it has no keys (#1074).
    DocumentNotUploaded => [],
    // The service's Drive answers (ryuplm 3, design 937), mapped by
    // ryu-review's `refusal` as the ledger's are (#1074).
    DriveNotConnected => [
        key("status", Num, "The HTTP status the service answered."),
        key("service_code", Str, "The service's own code."),
        key("service", Any, "The service's details."),
    ],
    DriveFileUnavailable => [
        key("status", Num, "The HTTP status the service answered."),
        key("service_code", Str, "The service's own code."),
        key("service", Any, "The service's details: which file, and why."),
    ],
    ReleaseTagClash => [
        key("tag", Str, "The tag that couldn't be written."),
        key("clashes", Str, "The tag Git already holds that it clashes with."),
        key("created", Any, "The tags written before it, which are kept."),
        key("moved", Any, "The tags moved before it, which are kept."),
    ],
    BoardClassNotFound => [
    ],
    BoardPresetNotFound => [
        key("preset", Str, "The preset asked for."),
    ],
    PresetLayersMismatch => [
        key("preset", Str, "The board's preset."),
        key("preset_layers", Num, "Its copper layers."),
        key("layers", Num, "The board's copper layers."),
        key("presets", Arr, "The presets with the board's count: `board edit --preset` takes one."),
    ],
    BoardStackupUnoffered => [
        key("preset", Str, "The board's preset."),
        key("offered", Arr, "The builds it offers: `board edit --stackup template:<id>` takes one."),
    ],
    BoardOutlineMarkStale => [
        key("board", Str, "The board, by its ID."),
        key("outlined_texts", Bool, "What its `board.json` should say: whether a drawing of it holds a text's own outline."),
    ],
    StackupRole => [
        key("layer", Str, "The plane layer."),
        key("nets", Arr, "Its plane's nets."),
        key("net", Str, "The net whose tracks it carries."),
        key("tracks", Num, "How many of that net's tracks it carries."),
    ],
    StackupPlaneEmpty => [
        key("layer", Str, "The plane layer."),
        key("net", Str, "The plane net with no pour on it."),
    ],
    RuleScopeUnreliable => [
        key("rule", Str, "The scoped rule's ID."),
        key("settings", Arr, "Its settings that may not be applied where it says, as `board rules add` names them."),
        key("scopes", Arr, "The scope keys they don't honour yet: region, touching, in_pour."),
    ],
    RuleScopeEmpty => [
        key("applies", Bool, "Whether the rule still applies to something."),
        key("rule", Str, "The scoped rule's ID."),
        key("terms", Arr, "Its scope's terms that match nothing on the board, each `{key, value}`, with `nets` where the value is a net's name: the IDs to write instead."),
    ],
    KeptCheckDiffered => [
        key("board", Str, "The board, by its ID."),
        key("codes", Arr, "The codes whose findings differed."),
        key("refs", Arr, "What those findings name, the first twenty."),
    ],
    RuleBelowPreset => [
        key("floor_nm", Num, "The preset's floor, in nanometres."),
        key("max_nm", Num, "The preset's greatest drill, in nanometres."),
    ],
    WaiverExceeded => [
        key("reason", Str, "Why the finding was waived."),
        key("by", Str, "Who waived it."),
        key("limit", Num, "The waiver's limit, which the finding now passes."),
    ],
    FindingNotFound => [
        key("finding", Str, "The finding asked for."),
        key("import", Str, "The import asked for."),
    ],
    FindingNotWaivable => [
        key("finding", Str, "The finding asked for."),
    ],
    PresetInUse => [
        key("boards", Arr, "The boards that use the preset."),
    ],
    PlacementConstraintUnmet => [
        key("constraint", Any, "The placement constraint that isn't met."),
        key("distance_nm", Num, "How far the part is from its target, in nanometres."),
        key("within_nm", Num, "How near the constraint asks it to be, in nanometres."),
        key("uncertain", Bool, "Whether the verdict is uncertain."),
        key("missing", Bool, "Whether the constraint's target is missing."),
    ],
    DrcComponentSpacing => [
        key("parts", Arr, "The two parts, as `<board>:<designator>`."),
        key("facing", Str, "`side`, `end` or `side_end`: how the two bodies face."),
        key("distance_nm", Num, "The bodies' distance, in nanometres."),
        key("distance_pm", Num, "The distance in picometres, only where `distance_nm` rounds to `rule_nm` or more (#2791)."),
        key("rule_nm", Num, "The spacing the rule asks for this facing, in nanometres."),
        key("vertical_nm", Num, "The height gap the rule asks, when it sets one."),
        key("rule", Str, "The rule's source (`rule:<id>`, `class:<id>`, `board`)."),
        key("rule_kind", Str, "`component_spacing`."),
    ],
    PlacementOrientation => [
        key("rotation_mdeg", Num, "The part's rotation, in millidegrees."),
        key("allowed", Arr, "The rotations the rule allows, in millidegrees."),
        key("polarised_same", Bool, "Set when the part is off its class's one rotation."),
        key("rule", Str, "The rule's source."),
    ],
    PlacementSide => [
        key("side", Str, "The side the part is on."),
        key("allowed", Arr, "The sides the rule permits."),
        key("rule", Str, "The rule's source."),
    ],
    RoomOutside => [
        key("room", Str, "The room's reference."),
        key("part", Str, "The part, as `<board>:<designator>`."),
    ],
    RoomIntruder => [
        key("room", Str, "The room's reference."),
        key("part", Str, "The foreign part, as `<board>:<designator>`."),
    ],
    DrcUnderPart => [
        key("part", Str, "The part crossed, as `<board>:<designator>`."),
        key("net", Str, "The crossing net's name."),
        key("length_nm", Num, "The track's centreline length inside the courtyard (0 for a via)."),
        key("via", Bool, "Set when the crossing item is a via."),
        key("rule", Str, "The rule's source."),
    ],
    JumperStateMismatch => [
        key("part", Str, "The jumper, as `<board>:<designator>`."),
        key("state", Str, "Its fabricated state (`open`)."),
        key("pads", Arr, "The pads its own copper joins."),
    ],
    BoardRoomNotFound => [
        key("room", Str, "The room asked for."),
    ],
    PartClassNotFound => [
        key("part_class", Str, "The part class the scope names."),
    ],
    ViaStyleNotFound => [
        key("via_style", Str, "The via style the scope names (ryueda 16.F)."),
    ],
    LibcompJumperNotJumper => [
        key("category", Str, "The library component's category."),
    ],
    PlacementNoRoom => [
        key("blocked_by", Str, "What blocked the nearest point that held the constraints."),
        key("searched_nm", Num, "How far from the target was searched, in nanometres."),
    ],
    DrcKeepout => [
        key("uncertain", Bool, "Whether the verdict is uncertain."),
        key("keeps", Arr, "What the keepout keeps out."),
    ],
    SilkRefOverlap => [
        key("layer", Str, "The silk layer the two designators overlap on."),
        key("uncertain", Bool, "Whether the verdict is uncertain."),
    ],
    SilkOffBoard => [
        key("layer", Str, "The silk layer it's on."),
        key(
            "outside",
            Bool,
            "Whether it lies wholly outside the outline, rather than across it.",
        ),
        key("uncertain", Bool, "Whether the verdict is uncertain."),
        key("rule_nm", Num, "The silk to edge clearance asked, in nanometres (ryueda 16.B)."),
        key("rule", Str, "Where that came from."),
        key("rule_kind", Str, "`silk_to_edge`."),
        key("fixes", Arr, "Up to three `board place … --ref-at … --ref-rotation …` commands that land the designator clean, in the part's frame (#1488), each with `ref_at`, `ref_rotation_mdeg` and `board_at`."),
        key("fixes_none", Str, "Why there are no fixes: `no_room` (no site within 3 mm clears the silk rules)."),
    ],
    SilkOverPad => [
        key("layer", Str, "The silk layer."),
        key("distance_nm", Num, "The silk's distance from the opening, 0 where it touches or overlaps, in nanometres."),
        key("distance_pm", Num, "The distance in picometres, only where `distance_nm` rounds to `rule_nm` or more (#2791)."),
        key("rule_nm", Num, "The silk to mask clearance asked, in nanometres."),
        key("rule", Str, "Where that came from."),
        key("rule_kind", Str, "`silk_to_mask`."),
        key("designator", Bool, "Whether the silk is the part's designator."),
        key("uncertain", Bool, "Whether the verdict is uncertain."),
        key("fixes", Arr, "Up to three `board place … --ref-at … --ref-rotation …` commands that land the designator clean, in the part's frame (#1488), each with `ref_at`, `ref_rotation_mdeg` and `board_at`."),
        key("fixes_none", Str, "Why there are no fixes: `no_room` (no site within 3 mm clears the silk rules)."),
    ],
    SilkOverVia => [
        key("layer", Str, "The silk layer."),
        key("distance_nm", Num, "The silk's distance from the via's disc, 0 where it touches, in nanometres."),
        key("distance_pm", Num, "The distance in picometres, only where `distance_nm` rounds to `rule_nm` or more (#2791)."),
        key("rule_nm", Num, "The silk to via clearance asked, in nanometres."),
        key("rule", Str, "Where that came from."),
        key("rule_kind", Str, "`silk_to_via`."),
        key("designator", Bool, "Whether the silk is the part's designator."),
        key("uncertain", Bool, "Whether the verdict is uncertain."),
        key("fixes", Arr, "Up to three `board place … --ref-at … --ref-rotation …` commands that land the designator clean, in the part's frame (#1488), each with `ref_at`, `ref_rotation_mdeg` and `board_at`."),
        key("fixes_none", Str, "Why there are no fixes: `no_room` (no site within 3 mm clears the silk rules)."),
    ],
    SilkOverlap => [
        key("layer", Str, "The silk layer."),
        key("distance_nm", Num, "The two silks' distance, 0 where they touch, in nanometres."),
        key("distance_pm", Num, "The distance in picometres, only where `distance_nm` rounds to `rule_nm` or more (#2791)."),
        key("rule_nm", Num, "The silk to silk clearance asked, in nanometres."),
        key("rule", Str, "Where that came from."),
        key("rule_kind", Str, "`silk_to_silk`."),
        key("designators", Arr, "Whether each of the two (in `refs` order) is a designator."),
        key("own_part", Bool, "True when the two are one part's designator and the rest of its silk (ryueda 16.K); `refs` then names that part alone."),
        key("uncertain", Bool, "Whether the verdict is uncertain."),
        key("fixes", Arr, "Up to three `board place … --ref-at … --ref-rotation …` commands that land the designator clean, in the part's frame (#1488), each with `ref_at`, `ref_rotation_mdeg` and `board_at`."),
        key("fixes_none", Str, "Why there are no fixes: `no_room` (no site within 3 mm clears the silk rules)."),
        key("moved", Str, "The designator the advice moves, by its reference (#1488)."),
        key("ref_at_nm", Arr, "Its field's offset from its part, in the part's frame (`--ref-at`), in nanometres."),
        key("part_at_nm", Arr, "Its part's place on the board, in nanometres."),
        key("part_rotation_mdeg", Num, "Its part's rotation, in millidegrees: what `--ref-at` turns with."),
        key("bottom", Bool, "Whether its part is on the bottom, so `--ref-at` is mirrored."),
    ],
    PartUnidentified => [
        key("libcomp", Str, "The library component with no maker part number, by its reference."),
        key("category", Str, "Its category, or the one its designator prefix implies."),
        key("fix", Str, "What to do: give it a part number, or leave its parts off the board (#2786)."),
    ],
    SilkTextSmall => [
        key("layer", Str, "The silk layer."),
        key("height_nm", Num, "The designator's height, in nanometres."),
        key("stroke_nm", Num, "Its stroke, in nanometres."),
        key("height_min_nm", Any, "The least height asked, in nanometres; null when none is."),
        key("stroke_min_nm", Any, "The least stroke asked, in nanometres; null when none is."),
        key("rule", Any, "Where the rule it misses came from."),
        key("rule_kind", Str, "`silk_text`."),
    ],
    DesignatorUnreadable => [
        key("layer", Str, "The silk layer."),
        key("reading_mdeg", Num, "The designator's angle as read from its side, millidegrees."),
        key("field_mdeg", Num, "Its field's rotation in the part's frame, millidegrees."),
        key("orientation", Str, "What the rule allows: `two` or `four`."),
        key("rule", Str, "Where that came from."),
        key("rule_kind", Str, "`designator_orientation`."),
        key("fixes", Arr, "Up to three `board place … --ref-at … --ref-rotation …` commands that land the designator clean, in the part's frame (#1488), each with `ref_at`, `ref_rotation_mdeg` and `board_at`."),
        key("fixes_none", Str, "Why there are no fixes: `no_room` (no site within 3 mm clears the silk rules)."),
    ],
    DesignatorUnderPart => [
        key("layer", Str, "The silk layer."),
        key("under", Str, "The part whose courtyard covers it, as `<board>:<designator>`."),
        key("uncertain", Bool, "Whether the verdict is uncertain."),
        key("fixes", Arr, "Up to three `board place … --ref-at … --ref-rotation …` commands that land the designator clean, in the part's frame (#1488), each with `ref_at`, `ref_rotation_mdeg` and `board_at`."),
        key("fixes_none", Str, "Why there are no fixes: `no_room` (no site within 3 mm clears the silk rules)."),
    ],
    BoardContourInvalid => [],
    BoardEdgeCutOutside => [
        key("occurrence", Str, "The part whose edge cut lies outside, as `<board>:<designator>`."),
    ],
    McadStale => [
        key("differs", Arr, "The JSON pointers that differ, at most 16."),
    ],
    ModelProjectMissing => [
        key("occurrence", Str, "The placed part whose model it is (`board mcad`)."),
        key("project", Str, "The project path the model names."),
        key("reason", Str, "`absolute`, `outside` or `missing`."),
    ],
    AppFailed => [
        key("path", Str, "The app that was started."),
        key("exit_code", Num, "What it exited with; absent when a signal ended it."),
    ],
    MesherNotInstalled => [
        key("model", Str, "The model's BLAKE3 (a STEP file) or `<project>/<part>@<rev>` (a ryucad part)."),
    ],
    MesherFailed => [
        key("model", Str, "The model's BLAKE3 (a STEP file) or `<project>/<part>@<rev>` (a ryucad part)."),
        key("error", Obj, "ryucad's own error, when it gave one."),
        key("reason", Str, "`timeout` (killed past its cap), `spawn` (couldn't be started) or `output` (answered nothing readable), when ryucad gave no error; `too_old` when the ryucad found doesn't know the command (then no `model`)."),
        key("cause", Str, "What went wrong behind `spawn` or `output`: the system's error, or what couldn't be read of the answer and how ryucad ended."),
        key("tries", Num, "How many times it was tried, when more than once: a failure that may pass is tried again."),
        key("version", Str, "The ryucad found, when it is `too_old` and says its version."),
        key("needed", Str, "The first ryucad release that will do, when it is `too_old`."),
    ],
    PcbaUnreadable => [
        key("reason", Str, "Why."),
    ],
    PcbaFormatTooNew => [
        key("format", Num, "The document's format."),
    ],
    PcbaModelMissing => [
        key("occurrence", Str, "The part whose model it is."),
        key("file", Str, "The file the document names."),
        key("footprint", Str, "The footprint whose model it is, as the design names it (ryueda's `board mcad`)."),
        key("model", Str, "The model's path in its library (ryueda's `board mcad`)."),
    ],
    PcbaModelChanged => [
        key("occurrence", Str, "The part whose model it is."),
        key("file", Str, "The file the document names."),
        key("expected", Str, "The BLAKE3 the document names."),
        key("found", Str, "The file's BLAKE3."),
    ],
    PcbaModelScaled => [
        key("occurrence", Str, "The part whose model is scaled."),
        key("footprint", Str, "Its footprint."),
    ],
    PcbaPartNotFound => [
        key("occurrence", Str, "The part whose model it is."),
        key("project", Str, "The ryucad project the model names."),
        key("part", Str, "The part it names."),
    ],
    PcbaModelEmpty => [
        key("blake3", Str, "The model file's BLAKE3, as the document names it."),
        key("occurrences", Arr, "The parts whose model it is."),
    ],
    EnvelopeFaceNotPlanar => [
        key("face", Str, "The face's reference."),
        key("surface", Str, "The face's surface kind."),
    ],
    EnvelopeSketchNotParallel => [
        key("sketch", Str, "The sketch."),
        key("angle_deg", Num, "The angle between the sketch and the face, in degrees."),
    ],
    EnvelopeLoopOpen => [
        key("face", Str, "The face's reference."),
        key("loop", Num, "Which of the face's loops, from 0."),
    ],
    EnvelopeKeepoutOpen => [
        key("sketch", Str, "The sketch."),
        key("entities", Arr, "The open chain's entities."),
    ],
    EnvelopeStale => [
        key("differs", Arr, "The JSON pointers that differ, at most 16."),
    ],
    EnvelopeUnreadable => [
        key("reason", Str, "Why."),
    ],
    EnvelopeFormatTooNew => [
        key("format", Num, "The document's format."),
    ],
    McadOwned => [
        key("board", Str, "The board's ID."),
        key("envelope", Str, "The envelope's file name."),
        key("item", Str, "The envelope item, or `outline` or `cutouts`."),
    ],
    EnvelopeUnapplied => [
        key("differs", Arr, "The envelope items that would change, at most 16."),
        key("warnings", Arr, "Warnings applying would give (`envelope_thickness_differs`), when any."),
    ],
    EnvelopeThicknessUnknown => [
        key("face", Str, "The face's reference."),
        key("reason", Str, "`not_prismatic` (a face is neither the board's, a parallel bottom nor a wall along the normal) or `not_one_solid`."),
    ],
    EnvelopeThicknessDiffers => [
        key("board", Str, "The board's ID."),
        key("envelope_nm", Num, "The envelope's plate thickness."),
        key("board_nm", Num, "The board's stackup thickness."),
        key("difference_nm", Num, "The board's less the envelope's: positive presses, negative floats."),
        key("fix", Str, "The `ryueda board edit` that fits the stackup to the plate."),
    ],
    PartsFootprintAmbiguous => [
        key("package", Str, "The record's package, as it gives it."),
        key("candidates", Arr, "The KiCad footprints it maps to, `kicad:<lib>:<name>`, sorted."),
        key("others", Arr, "Other makers' names for the same exposed-pad package, `kicad:<lib>:<name>`, sorted."),
        key("needs_review", Arr, "What else the part lacks, each with its `reason`: `no_pin_source` where KiCad has no symbol for it."),
        key("fix", Str, "The flags to give, with no candidate named: only the datasheet's land pattern tells them apart."),
    ],
    PartsPackageUnmapped => [
        key("package", Str, "The record's package, as it gives it."),
        key("category", Str, "The record's category."),
    ],
    SymbolPinsInvalid => [
        key("line", Num, "A CSV table's line, from 1, when it is one (`pointer` is `/pins/<i>/<field>`, a CSV row's index counting from the first row after the header)."),
    ],
    KicadLibraryMissing => [
        key("command", Str, "`ryueda parts sync kicad`."),
        key("looked", Arr, "The folders looked in, install and cache."),
    ],
    DrcKeepoutHeight => [
        key("keepout", Str, "The keepout's reference."),
        key("occurrence", Str, "The part, as `<board>:<designator>`."),
        key("height_nm", Num, "The part's footprint height."),
        key("max_height_nm", Num, "The keepout's height."),
    ],
    KeepoutHeightUnknown => [
        key("keepout", Str, "The keepout's reference."),
        key("occurrence", Str, "The part, as `<board>:<designator>`."),
    ],
    BoardReferenceNotFound => [
        key("board", Str, "The board's ID."),
        key("reference", Str, "The reference, which nothing on the board answers to."),
    ],
    SwapNotPlaced => [
        key("board", Str, "The board's ID."),
        key("ref", Str, "The part asked, as given."),
    ],
    SiteNone => [
        key("searched_nm", Num, "How far round its target the search went."),
        key("tried", Num, "How many candidate places it turned down."),
        key("blocked", Arr, "What stopped them, most frequent first: {code, count, refs}, each place counted once, with up to three references."),
        key("blocked_by", Arr, "The references in `blocked`, in its order."),
    ],
    FanoutNone => [
        key("considered", Num, "How many pads the request named, before those already on a via or track were set aside."),
        key("left", Arr, "Each pad that could take no via: {pad, code, blocked_by}."),
    ],
    PourEmpty => [
        key("net", Str, "The pour's net."),
        key("islands_removed", Num, "How many islands its net's copper doesn't reach were dropped."),
    ],
    SymPinInward => [
        key("at", Arr, "The pin's connection point, [x, y] nm in the symbol's frame."),
        key("side", Str, "The side it points to now, back across its body."),
        key("wanted", Str, "The side that points it away from its body."),
    ],
    NetAmbiguous => [
        key("reference", Str, "The net as written."),
        key("nets", Arr, "Each net it names: `{id, name}`, by ID."),
        key("design", Str, "The design whose nets were searched, for a design's net."),
        key("block", Str, "The block whose nets were searched, for a block's net."),
    ],
    BusMemberDuplicate => [
        key("block", Str, "The block holding the bus."),
        key("bus", Str, "The bus, by its name."),
        key("member", Str, "The member listed twice."),
    ],
    BusWidthMismatch => [
        key("instance", Str, "The instance whose port is mapped."),
        key("port", Str, "The bus port, by its name."),
        key("port_width", Num, "How many members the port's bus has."),
        key("bus", Str, "The parent's bus it is mapped to, by its name."),
        key("bus_width", Num, "How many members that bus has."),
        key("param", Str, "The request parameter that mapped it, for a write refused."),
    ],
    BusPortUnmapped => [
        key("block", Str, "The block whose bus port it is."),
        key("port", Str, "The bus port, by its name."),
        key("instances", Arr, "The instances that leave it unmapped."),
    ],
    BusMemberUnused => [
        key("block", Str, "The block holding the bus."),
        key("bus", Str, "The bus, by its name."),
        key("net", Str, "The member net no pin or port uses, by its name."),
    ],
    LintRule => [
        key("rule", Str, "The rule's full layered ID (`org:active_low_n`, `lib/parts:vdd_decoupling`, `project:led_left`)."),
        key("layer", Str, "The rule's layer: `org`, `lib/<alias>` or `project`."),
        key("code", Str, "The finding's lint code, `user_<id>`."),
        key("refs", Arr, "What the finding names, by key."),
        key("block", Str, "The block it was judged in, for a schematic's rule."),
        key("sheet", Str, "The sheet it is bound to, for a schematic's rule."),
        key("board", Str, "The board, for a board's rule (ryueda 16.I)."),
        key("lint", Bool, "Always true: a board lint finding."),
        key("points", Num, "What it takes from the board's score: the rule's weight."),
        key("units", Num, "Always 1: a user rule costs its weight once a subject."),
        key("measured", Num, "What was measured, in `unit`."),
        key("limit", Num, "The rule's limit, in `unit`."),
        key("unit", Str, "`nm`, `per_mille`, `mdeg` or `count`."),
        key("least", Bool, "True when `limit` is the least allowed, not the most."),
        key("selects_nothing", Str, "The requirement's own selector that nothing on the board is."),
        key("allowed_mdeg", Arr, "The rotations allowed."),
        key("side", Str, "The side it is on."),
        key("wanted", Str, "The side it should be on."),
        key("nearest", Any, "What it was measured from; null where they share no layer."),
        key("uncertain", Bool, "True when the limit falls within the measure's own error."),
        key("edge", Any, "The board edge measured to; null for the nearest."),
        key("layers", Arr, "The layers it is on that aren't allowed."),
        key("allowed", Arr, "The layers allowed."),
        key("net", Str, "The net."),
        key("from", Str, "The pad its longest connection leaves."),
        key("to", Str, "The pad that connection reaches."),
        key("routed_nm", Num, "That connection's routed length."),
        key("direct_nm", Num, "The straight distance it joins."),
        key("at", Arr, "Where its run with the most bends is."),
        key("reads", Any, "What the text may read from: `across`, or the sides."),
    ],
    LintMandatory => [
        key("rule", Str, "The rule's full layered ID; a built-in board rule's code (ryueda 16.I)."),
        key("layer", Str, "The layer that makes it mandatory: `org`, `lib/<alias>` or `project`."),
        key("code", Str, "The finding's lint code: `user_<id>`, or the built-in board rule's (`pcb_decap_far`)."),
        key("refs", Arr, "What the finding names, by key."),
        key("block", Str, "The block it was judged in, for a schematic's rule."),
        key("sheet", Str, "The sheet it is bound to, for a schematic's rule."),
        key("measured", Num, "What a built-in board rule measured, in `unit`."),
        key("limit", Num, "The threshold it was judged by, in `unit`."),
        key("unit", Str, "`nm`, `per_mille`, `mdeg`, `count` or `celsius`."),
        key("finding", Obj, "The board lint finding's own details."),
    ],
    RuleInvalid => [
        key("rule", Str, "The rule's full layered ID, when its file names one."),
        key("layer", Str, "The rule layer whose file it is in (`org`, `lib`, `project`, `me`)."),
    ],
    AmbiguousRef => [
        key("given", Str, "The reference as given."),
        key("candidates", Arr, "Each object it names, in the form the command reads."),
        key("param", Str, "The parameter it was given for, when one: `board` for a value that names a board and an item."),
    ],
    DependencyUrlCredential => [
        key("param", Str, "The parameter that holds the address, when it is being added: `url`."),
        key("project", Str, "The dependency's project ID."),
        key("alias", Str, "The library's alias."),
        key("path", Str, "The file that holds the address."),
        key("pointer", Str, "The address's JSON pointer in the project's file."),
    ],
    Busy => [
        key("pid", Num, "The process writing to the project."),
        key("method", Str, "The request it is answering, such as `import.design`."),
    ],
    RefSpelling => [
        key("given", Str, "The reference as given."),
        key("canonical", Str, "The object's own spelling, which it was read as."),
    ],
    RuleOverridden => [
        key("rule", Str, "The rule whose derived instruction gave way."),
        key("instruction", Str, "That instruction, in the agent's words."),
        key("by", Any, "The instruction it gave way to, by ID; null where it couldn't hold at all."),
        key("set", Num, "For a set rule the solve gave way: the value set, in nanometres."),
        key("used", Num, "The value used instead, in nanometres."),
        key("source", Str, "What the used value came from, such as `impedance:coupled-coated-microstrip`."),
        key("pour", Str, "The pour whose clearance or least width is used: `<board>:pour/<id>`."),
        key("net", Str, "The net it was solved for."),
        key("layer", Str, "The copper layer it was solved on."),
    ],
    HarnessInvalid => [
        key("harness", Str, "The harness type, by its reference."),
        key("cycle", Arr, "For a cycle, the types it passes through, the first again last."),
    ],
    HarnessTypeMismatch => [
        key("instance", Str, "The instance whose port is mapped."),
        key("port", Str, "The harness port, by its name."),
        key("port_type", Str, "The port's harness type, by its reference."),
        key("harness", Str, "The parent's harness it is mapped to, by its name."),
        key("harness_type", Str, "That harness's type, by its reference."),
        key("param", Str, "The request parameter that mapped it, for a write refused."),
    ],
    HarnessMemberMissing => [
        key("block", Str, "The block holding the harness."),
        key("harness", Str, "The harness, by its name."),
        key("member", Str, "The leaf member bound to no net (`SPI.SCK`)."),
    ],
    HarnessMemberExtra => [
        key("block", Str, "The block holding the harness."),
        key("harness", Str, "The harness, by its name."),
        key("binding", Str, "The binding naming no member of the type."),
    ],
    HarnessPortUnmapped => [
        key("block", Str, "The block whose harness port it is."),
        key("port", Str, "The harness port, by its name."),
        key("instances", Arr, "The instances that leave it unmapped."),
    ],
    SchHarnessUnbundled => [
        key("sheet", Str, "The sheet, by its block."),
        key("harness", Str, "The harness, by its name."),
        key("members", Arr, "Its members drawn as separate nets."),
    ],
    // ryueda's correctness rules (18.E): `refs` name the part and its pins
    // by block key; `occurrence` and `block` name where it is flattened.
    SchInputFloating => [
        key("occurrence", Str, "The occurrence the finding is about, by its flattened reference."),
        key("block", Str, "The block that draws it."),
        key("no_net", Bool, "Whether the input is on no net (lint only: ERC's pin_unconnected says it in check)."),
    ],
    SchDecouplingMissing => [
        key("occurrence", Str, "The occurrence the finding is about, by its flattened reference."),
        key("block", Str, "The block that draws it."),
        key("want", Str, "What the part's decoupling asks for (`2x100nF+1x4.7uF`)."),
        key("found", Str, "The capacitors to ground found near the pin."),
    ],
    SchPullMissing => [
        key("occurrence", Str, "The occurrence the finding is about, by its flattened reference."),
        key("block", Str, "The block that draws it."),
        key("net", Str, "The net, by its flattened name."),
    ],
    SchLevelMismatch => [
        key("occurrence", Str, "The occurrence the finding is about, by its flattened reference."),
        key("block", Str, "The block that draws it."),
        key("driver", Str, "Where the driver's level comes from (its domain rail)."),
        key("driver_level", Str, "The driver's level (`3.3 V`)."),
        key("input_level", Str, "The input's working voltage (`5 V`)."),
    ],
    SchInputOvervoltage => [
        key("occurrence", Str, "The occurrence the finding is about, by its flattened reference."),
        key("block", Str, "The block that draws it."),
        key("level", Str, "The net's level."),
        key("limit", Str, "The most the input takes."),
        key("limit_from", Str, "Where the limit comes from: its pin data's tolerance, or its working voltage plus 0.3 V."),
    ],
    SchCapRating => [
        key("occurrence", Str, "The occurrence the finding is about, by its flattened reference."),
        key("block", Str, "The block that draws it."),
        key("rating", Str, "The capacitor's voltage_rating."),
        key("across", Str, "The voltage across it."),
        key("factor", Num, "The margin asked for, times the voltage across it."),
    ],
    SchResistorPower => [
        key("occurrence", Str, "The occurrence the finding is about, by its flattened reference."),
        key("block", Str, "The block that draws it."),
        key("dissipates", Str, "What it dissipates between its two rails."),
        key("rating", Str, "Its power_rating."),
        key("factor", Num, "The share of its rating it may dissipate."),
    ],
    SchRegulatorInput => [
        key("occurrence", Str, "The occurrence the finding is about, by its flattened reference."),
        key("block", Str, "The block that draws it."),
        key("level", Str, "The input rail's level."),
        key("max", Str, "The regulator's max_input_voltage."),
    ],
    SchConnectorUnprotected => [
        key("occurrence", Str, "The occurrence the finding is about, by its flattened reference."),
        key("block", Str, "The block that draws it."),
        key("connector", Str, "The connector, by designator."),
        key("pin", Str, "The connector's pin the net leaves by."),
        key("net", Str, "The net, by its flattened name."),
    ],
    SchTestpointMissing => [
        key("occurrence", Str, "The occurrence the finding is about, by its flattened reference."),
        key("block", Str, "The block that draws it."),
        key("net", Str, "The net, by its flattened name."),
    ],
    SchNameConvention => [
        key("occurrence", Str, "The occurrence the finding is about, by its flattened reference."),
        key("block", Str, "The block that draws it."),
        key("kind", Str, "Which convention: `active_low`, `rail` or `prefix`."),
        key("name", Str, "The name as written."),
        key("want", Str, "What the standards ask for."),
    ],
    SchPartSourcing => [
        key("occurrence", Str, "The occurrence the finding is about, by its flattened reference."),
        key("block", Str, "The block that draws it."),
        key("libcomp", Str, "The library component, by its reference."),
        key("kind", Str, "`single_source`, or the supply code carried."),
        key("mpn", Str, "Its manufacturer part number."),
        key("supply_code", Str, "The supply finding's code, when one is carried."),
    ],
    SchLabelCrowded => [
        key("distance_nm", Num, "How far apart the two labels stand."),
        key("threshold_nm", Num, "The reach under which two labels of one wire crowd it."),
    ],
    SymActiveLow => [
        key("symbol", Str, "The symbol, by its library reference."),
        key("pins", Arr, "The pin whose name is written another way, by number."),
        key("name", Str, "The pin's name as written."),
        key("want", Str, "The name in the standards' active-low form."),
        key("fixes", Arr, "The ops that rename the pin so."),
    ],
    // `pointer` and `path` (common keys) name the value at fault in the
    // template file: a variant's image whose file is missing or not a PNG.
    TitleBlockInvalid => [],
    TitleBlockImageUnsupported => [
        key("source", Str, "The source file, as the import names it."),
        key("item", Str, "The source item left out of the title block."),
    ],
    RouteBlocked => [
        key("by", Str, "What blocked the route, by its board reference."),
        key("board", Str, "The board a write is refused on, when the request guard refused it (ryueda 15.A)."),
        key("findings", Arr, "DRC's findings against the would-be route, when DRC refused it."),
        key("entries", Arr, "The entries of a refused `--ops` list the findings name, `[{index, reference}]`, `index` from 0 and `reference` as the findings have it (#2679)."),
        key("chain", Arr, "The shoves that led to the blocker, from the first item pushed, by board reference."),
        key("at", Arr, "Where the route can't be made, [x, y] nm."),
        key("fix", Str, "What would let the route through."),
        key("searched", Obj, "When the search ran and found nothing: how far, `{tried, expanded, windows, repairs, layers, pitch_nm}`, with `best` (`{steps, blocked_by, shortfall?}`, the refused guide that got nearest) when it tried guides, else `enclosed` (`{at, layer, distance_nm, blocked_by}`, where it got nearest the end) (ryueda 24.A)."),
        key("shortfall", Obj, "The narrowest gap the route couldn't use (ryueda 23.D): `{between: [A, B], had_nm, needed_nm, width_nm, clearances_nm: [a, b], short_nm}`, A and B by board reference, a drill as its owner's `#hole`. Beside one obstacle (ryueda 27.D): `{between: [\"the route\", A], had_nm, needed_nm, width_nm, short_nm, layer, what, clearance}`, `needed_nm` the clearance it asks, `what` its `hole`, `copper`, `edge`, `keepout` or `courtyard`, and `clearance` where that comes from."),
        key("vias", Arr, "The write's own vias that void another net's reference, when that refused it (ryueda 23.D), by board reference."),
        key("width", Obj, "When `--width` is under what the net's rules ask on every layer (ryueda 16.K): `{given_nm, least_nm, rule}`, `rule` the level that sets the least (`board pair.width`, `class:usb`)."),
        key("net", Str, "The lane's net, when `board lanes` was refused (ryueda 24.B)."),
        key("part", Str, "Which part of that lane: `entry`, `band` or `exit` (ryueda 24.B)."),
        key("band", Obj, "When `board lanes`' band was refused (ryueda 16.K): `{width_nm, pitch_nm, lanes: [{net, width_nm, rule}]}`, `width_nm` the whole band's, `rule` what sets each lane's width (`board pair.width`, `preset:jlc-4l`, `--width`)."),
        key("joins", Str, "The item of its own net the fanout would join, by board reference."),
    ],
    RouteAmbiguous => [
        key("by", Str, "The obstacle, by its board reference."),
        key("sides", Arr, "The two equally short ways round it, as point lists."),
        key("at", Arr, "Where the choice is, [x, y] nm."),
        key("fix", Str, "What settles it."),
        key("net", Str, "The lane's net, when `board lanes` was refused (ryueda 24.B)."),
        key("part", Str, "Which part of that lane: `entry`, `band` or `exit` (ryueda 24.B)."),
        key("band", Obj, "When `board lanes`' band was refused (ryueda 16.K): `{width_nm, pitch_nm, lanes: [{net, width_nm, rule}]}`, `width_nm` the whole band's, `rule` what sets each lane's width (`board pair.width`, `preset:jlc-4l`, `--width`)."),
    ],
    RouteNoRoom => [
        key("blocked_by", Str, "What blocked the nearest candidate."),
        key("searched_nm", Num, "How far from the target was searched, in nanometres."),
        key("rule", Str, "The routing-layers rule that leaves the end out, by its source (ryueda 16.F)."),
        key("allowed", Arr, "The layers that rule routes the net on (ryueda 16.F)."),
        key("net", Str, "The lane's net, when `board lanes` was refused (ryueda 24.B)."),
        key("part", Str, "Which part of that lane: `entry`, `band` or `exit` (ryueda 24.B)."),
        key("band", Obj, "When `board lanes`' band was refused (ryueda 16.K): `{width_nm, pitch_nm, lanes: [{net, width_nm, rule}]}`, `width_nm` the whole band's, `rule` what sets each lane's width (`board pair.width`, `preset:jlc-4l`, `--width`)."),
    ],
    RouteCrosses => [
        key("by", Str, "The track the new copper crosses, by its board reference."),
        key("fix", Str, "What would resolve it."),
        key("net", Str, "The lane's net, when `board lanes` was refused (ryueda 24.B)."),
        key("part", Str, "Which part of that lane: `entry`, `band` or `exit` (ryueda 24.B)."),
        key("band", Obj, "When `board lanes`' band was refused (ryueda 16.K): `{width_nm, pitch_nm, lanes: [{net, width_nm, rule}]}`, `width_nm` the whole band's, `rule` what sets each lane's width (`board pair.width`, `preset:jlc-4l`, `--width`)."),
        key("pairs", Arr, "The nets whose lanes would cross, two by two (`board lanes`, ryueda 24.B)."),
    ],
    RouteNetMismatch => [
        key("anchor", Str, "The anchor."),
        key("net", Str, "The route's net."),
        key("anchor_net", Str, "The anchor's net."),
    ],
    BoardLayerEmpty => [
        key("layer", Str, "The empty copper layer."),
    ],
    BoardClash => [
        key("board", Str, "The board, by ID."),
        key("finding", Obj, "The merged board's DRC finding neither side had."),
        key("objects", Arr, "Each object file a side changed since the base: `file` and `side`."),
    ],
    BoardUnchecked => [
        key("board", Str, "The board, by ID."),
        key("error", Obj, "Why the merged board can't be checked."),
    ],
    LayoutWhole => [
        key("block", Str, "The block, by ID."),
        key("with", Arr, "The block's area items it settles in place of."),
    ],
    BoardRedundant => [
        key("board", Str, "The board, by ID."),
        key("sides", Obj, "Each side's files the finding names: `ours` and `theirs`."),
        key("added", Obj, "How many each side added: `ours`, `theirs` and `unit` (`tracks` or `vias`)."),
    ],
    ComponentRedundant => [
        key("block", Str, "The block, by ID."),
        key("sides", Obj, "Each side's component file: `ours` and `theirs`."),
        key("components", Obj, "Each side's component, by reference: `ours` and `theirs`."),
    ],
    SamePart => [
        key("sides", Obj, "Each side's library component file: `ours` and `theirs`."),
        key("components", Obj, "Each side's library component, by ID: `ours` and `theirs`."),
    ],
    BoardNotReleased => [
        key("board", Str, "The board, by ID."),
        key("status", Str, "The board's release status now: in_work, modified, obsolete or unknown."),
    ],
    BoardDrcError => [
        key("board", Str, "The board, by ID."),
        key("finding", Obj, "The DRC finding, as `board drc` lists it."),
    ],
    PairCrossed => [
        key("nets", Arr, "The pair's two nets."),
        key("at", Arr, "Where one half can change layer to swap sides, [x, y] nm."),
        key("fix", Str, "What would resolve it."),
    ],
    PairNotFound => [
        key("net", Str, "The net named."),
        key("fix", Str, "How to declare the pair."),
    ],
    TuneNoRoom => [
        key("track", Str, "The track, by its board reference."),
        key("segment", Num, "The segment's index."),
        key("available_nm", Num, "The length the legal meanders could add."),
        key("by", Str, "What blocked the next meander, by its board reference."),
        key(
            "fits",
            Arr,
            "What would fit instead, `[{side, amplitude_nm}]`: per side, the largest of eight amplitudes from the one asked down, none below the track's width (ryueda 15.E).",
        ),
    ],
    TuneShort => [
        key("track", Str, "The track, by its board reference."),
        key("segment", Num, "The segment's index."),
        key("target_nm", Num, "The length asked for."),
        key("reached_nm", Num, "The longest the segment reaches."),
    ],
    DrcPairGap => [
        key("nets", Arr, "The pair's two nets."),
        key("layer", Str, "The layer."),
        key("gap_nm", Num, "The coupled gap found."),
        key("rule_nm", Num, "The gap the rules ask."),
        key("wide", Bool, "Whether the gap is wider than the rule (else narrower)."),
        key("rule", Str, "The rule's source."),
        key("neck_nm", Num, "With a pair neck rule: how far the pair runs at its neck gap in all (ryueda 16.F)."),
    ],
    DrcPairUncoupled => [
        key("nets", Arr, "The pair's two nets."),
        key("uncoupled_nm", Num, "The longer half's uncoupled length."),
        key("rule_nm", Num, "The most the rules allow."),
        key("rule", Str, "The rule's source."),
    ],
    DrcPairSkew => [
        key("nets", Arr, "The pair's two nets."),
        key("skew_nm", Num, "The difference of their routed lengths."),
        key("rule_nm", Num, "The most the rules allow."),
        key("rule", Str, "The rule's source."),
    ],
    DrcLength => [
        key("net", Str, "The net."),
        key("length_nm", Num, "Its routed length."),
        key("bound", Str, "min, max or match: the bound it breaks."),
        key("target_nm", Num, "The bound's length (for match, the class's longest less match_nm)."),
        key("gap_nm", Num, "How far it is from the bound."),
        key("rule", Str, "The rule's source: `class:<id>`, or `group:<id>` for a match group."),
        key("group", Str, "The match group, when one judged it (ryueda 16.F)."),
    ],
    DrcImpedance => [
        key("net", Str, "The net."),
        key("layer", Str, "The layer."),
        key("segment", Num, "The worst segment's index."),
        key("impedance_mohm", Num, "The worst segment's impedance, milliohms."),
        key("target_mohm", Num, "The target, milliohms."),
        key("tolerance_ppm", Num, "The tolerance, millionths."),
        key("high", Bool, "Whether it is over the target (else under)."),
        key("model", Str, "The line model."),
        key("necks_excused", Arr, "The track's segments not judged: necks into its own pads within the neck rule (#1997), which judges them instead."),
    ],
    DrcReferenceVoid => [
        key("net", Str, "The net."),
        key("layer", Str, "The track's layer."),
        key("reference", Str, "The reference layer that doesn't cover it."),
        key("uncertain", Bool, "Whether the cover is within the fill's error bound."),
        key("by", Arr, "The other nets' vias whose holes made the void, by board reference (ryueda 17.D)."),
    ],
    DrcReferenceSplit => [
        key("track", Str, "The track, by ID."),
        key("net", Str, "The track's net."),
        key("layer", Str, "The track's copper layer."),
        key("reference", Str, "The reference layer the split is on."),
        key(
            "pours",
            Arr,
            "The pours it lies over, by ID, in the order the track meets them: the first of each net, two or more.",
        ),
        key(
            "nets",
            Arr,
            "The nets the reference changes between, one per pour in `pours`.",
        ),
        key(
            "at",
            Arr,
            "The last sample over the first pour before the next: `[x, y]`, nanometres.",
        ),
        key(
            "rule",
            Str,
            "Where the severity came from: `rule:<id>`, `class:<id>`, `board`, or `ryueda`.",
        ),
        key("rule_kind", Str, "`return_path`."),
    ],
    ImpedanceUnreachable => [
        key("net", Str, "The net."),
        key("layer", Str, "The layer."),
        key("target_mohm", Num, "The target, milliohms."),
        key("closest_mohm", Num, "The closest the floor allows, milliohms."),
        key("at_nm", Num, "The width or gap that gives it."),
        key("solved", Str, "What the solve searched: width or gap."),
        key(
            "held",
            Str,
            "A pair's other quantity, held while it searched: width or gap.",
        ),
        key("held_nm", Num, "The held quantity's value."),
        key(
            "held_source",
            Str,
            "Where the held value comes from (preset:<name>, class:<id>, board).",
        ),
    ],
    ImpedanceNoData => [
        key("net", Str, "The net."),
        key("layer", Str, "The layer."),
        key("entry", Num, "The stackup entry without er_ppm, by index."),
    ],
    ImpedanceOutOfRange => [
        key("net", Str, "The net."),
        key("layer", Str, "The layer."),
        key("model", Str, "The line model."),
        key("range", Str, "The model's published range, as text."),
    ],
    PourThermalStarved => [
        key("spokes", Num, "The thermal spokes that reach the pad."),
        key(
            "wanted",
            Num,
            "The spokes wanted: the connection's resolved count, else 2 (ryueda 16.C).",
        ),
        key(
            "rule",
            Str,
            "Where the wanted count came from: `pad`, `rule:<id>`, `pour`, `class:<id>`, `board` or `ryueda`.",
        ),
        key("gap_nm", Num, "The connection's thermal gap (ryueda 15.E)."),
        key("spoke_nm", Num, "The connection's spoke width (ryueda 15.E)."),
        key("gap_asked_nm", Num, "The gap asked, when the pour's clearance raised it."),
        key("gap_held_by", Str, "Where that clearance came from, as `rule`'s."),
        key("spoke_asked_nm", Num, "The spoke width asked, when the pour's least width raised it."),
        key("spoke_held_by", Str, "Where that least width came from, as `rule`'s."),
    ],
    PourNeck => [
        key("net", Str, "The pour's net."),
        key("layer", Str, "The copper layer."),
        key("at", Arr, "Where the neck is: `[x, y]`, nanometres."),
        key("width_nm", Num, "The fill's narrowest neck there, to 1 µm below."),
        key("rule_nm", Num, "The least neck the rule asks, in nanometres."),
        key(
            "rule",
            Str,
            "Where that came from: `rule:<id>`, `class:<id>` or `board`.",
        ),
        key("rule_kind", Str, "`plane_neck_min`."),
    ],
    CopperAntenna => [
        key("net", Str, "The net."),
        key("layer", Str, "The copper layer."),
        key("at", Arr, "The open end: `[x, y]`, nanometres."),
        key("length_nm", Num, "The stub's length from its last junction, in nanometres."),
        key("via", Str, "The via, by ID, when the antenna is a via."),
        key(
            "reach_nm",
            Num,
            "How far from `at` the finding looks, in nanometres: an edit nearer judges it again.",
        ),
    ],
    CopperAcuteAngle => [
        key("net", Str, "The net."),
        key("layer", Str, "The copper layer."),
        key("at", Arr, "The angle's corner: `[x, y]`, nanometres."),
        key("angle_mdeg", Num, "The angle, in millidegrees."),
        key("rule_mdeg", Num, "The least angle the rule asks, in millidegrees."),
        key(
            "rule",
            Str,
            "Where that came from: `rule:<id>`, `class:<id>` or `board`.",
        ),
        key("rule_kind", Str, "`acute_angle_min`."),
        key("with", Str, "What the track meets there: `track`, `pad` or `pour`."),
    ],
    CopperSliver => [
        key("net", Str, "The net."),
        key("layer", Str, "The copper layer."),
        key("at", Arr, "Where the sliver is: `[x, y]`, nanometres."),
        key("width_nm", Num, "The sliver's width, to 1 µm below."),
        key("rule_nm", Num, "The least width the rule asks, in nanometres."),
        key(
            "rule",
            Str,
            "Where that came from: `rule:<id>`, `class:<id>` or `board`.",
        ),
        key("rule_kind", Str, "`copper_sliver_min`."),
        key(
            "reach_nm",
            Num,
            "How far from `at` the finding looks, in nanometres: an edit nearer judges it again.",
        ),
    ],
    RouteTopology => [
        key("net", Str, "The net."),
        key("kind", Str, "The topology: `shortest`, `daisy_chain`, `daisy_mid_driven`, `star` or `fly_by`."),
        key("why", Str, "How it breaks it: `out of order`, `driven from an end`, `two loads on one branch`, `no terminator last` or `longer than the shortest tree`."),
        key("expected", Arr, "The pads in the order wanted (for `shortest`, the shortest tree's length in nanometres)."),
        key("found", Arr, "The pads in the order routed (for `shortest`, the routed length)."),
        key("rule", Str, "Where the rule came from: `rule:<id>`, `class:<id>` or `board`."),
        key("rule_kind", Str, "`topology`."),
    ],
    RouteCorner => [
        key("net", Str, "The track's net."),
        key("layer", Str, "The track's layer."),
        key("at", Arr, "The corner, or the short chamfer's or small arc's start, [x, y] nm."),
        key("angle_mdeg", Num, "How far the track turns there, in millidegrees (0 for a short chamfer or a small arc)."),
        key("style", Str, "The rule's style: `45`, `90` or `arc`."),
        key("why", Str, "`turn`, `off_axis`, `setback` or `radius`."),
        key("setback_nm", Num, "A short chamfer's length, in nanometres."),
        key("setback_min_nm", Num, "The rule's least chamfer, in nanometres."),
        key("radius_nm", Num, "A small arc's radius, in nanometres."),
        key("radius_min_nm", Num, "The rule's least radius, in nanometres."),
        key("rule", Str, "Where the rule came from: `rule:<id>`, `class:<id>` or `board`."),
        key("rule_kind", Str, "`corners`."),
    ],
    RouteStub => [
        key("net", Str, "The net."),
        key("pad", Str, "The load's pad."),
        key("length_nm", Num, "Its branch off the chain, along the copper, in nanometres."),
        key("max_nm", Num, "The longest its rule allows."),
        key("rule", Str, "Where that came from: `rule:<id>`, `class:<id>` or `board`."),
        key("rule_kind", Str, "`stub_max_nm`."),
    ],
    RouteExposed => [
        key("net", Str, "The net."),
        key("length_nm", Num, "Its tracks on the top and bottom layers, summed, in nanometres."),
        key("max_nm", Num, "The most its rule allows."),
        key("rule", Str, "Where that came from: `rule:<id>`, `class:<id>` or `board`."),
        key("rule_kind", Str, "`exposed_max_nm`."),
    ],
    RouteParallel => [
        key("nets", Arr, "The two nets."),
        key("layer", Str, "The longest stretch's layer, or `a+b` across adjacent layers."),
        key("gap_nm", Num, "The failing entry's gap, in nanometres."),
        key("length_nm", Num, "Their stretches within it, summed, in nanometres."),
        key("max_nm", Num, "The most the entry allows."),
        key("rule", Str, "Where that came from: `rule:<id>`, `class:<id>` or `board`."),
        key("rule_kind", Str, "`parallel`."),
    ],
    TestpointMissing => [
        key("net", Str, "The net."),
        key("required", Str, "What its rule asks: `one` or `each_end`."),
        key("count", Num, "How many test points it holds."),
        key("end", Str, "For `each_end`: the end pad without a test point nearer it than the other end."),
        key("routed", Bool, "For `each_end`: whether the net's ends could be found by its routing; when not, it was judged by its count alone."),
        key("rule", Str, "Where that came from: `rule:<id>`, `class:<id>` or `board`."),
        key("rule_kind", Str, "`testpoint_required`."),
    ],
    TestpointExtra => [
        key("net", Str, "The net."),
        key("count", Num, "How many test points it holds."),
        key("max", Num, "The most its rule allows."),
        key("rule", Str, "Where that came from: `rule:<id>`, `class:<id>` or `board`."),
        key("rule_kind", Str, "`testpoint_max`."),
    ],
    TestpointStyle => [
        key("fact", Str, "What it breaks: `size`, `side`, `grid`, `to_edge`, `to_part`, `under_part` or `spacing`."),
        key("testpoint", Str, "Why it is a test point: `footprint`, `pad`, `category`, `rule:<id>`, `class:<id>` or `board`."),
        key("measured_nm", Num, "Its size, distance or spacing, or how far off the grid, in nanometres (size, grid, to_edge, to_part, spacing)."),
        key("limit_nm", Num, "What its rule asks, in nanometres (size, grid, to_edge, to_part, spacing)."),
        key("sides", Arr, "The sides it is probed from (side, to_part, under_part, spacing)."),
        key("allowed", Arr, "The sides its rule allows (side)."),
        key("part", Str, "The other part, by designator (to_part, under_part)."),
        key("uncertain", Bool, "A distance the exact test couldn't settle (to_edge, to_part)."),
        key("rule", Str, "Where its rule came from: `rule:<id>`, `class:<id>` or `board`."),
        key("rule_kind", Str, "`testpoint`."),
    ],
    ViaStub => [
        key("via", Str, "The via."),
        key("layer", Str, "The stub's far end: the last layer its barrel still plates that way."),
        key("length_nm", Num, "The stub, centre to centre of the copper, in nanometres."),
        key("max_nm", Num, "The longest its rule allows."),
        key("rule", Str, "Where that came from: `rule:<id>`, `class:<id>` or `board`."),
        key("rule_kind", Str, "`via_stub_max_nm`."),
    ],
    DrcDelay => [
        key("net", Str, "The net."),
        key("delay_ps", Num, "Its longest pad-to-pad delay, picoseconds (to the femtosecond)."),
        key("bound", Str, "min, max or match: the bound it breaks."),
        key("min_ps", Num, "The rule's delay_min_ps, for min."),
        key("max_ps", Num, "The rule's delay_max_ps, for max."),
        key("match_ps", Num, "The rule's delay_match_ps, for match."),
        key("uncertain", Bool, "True when its copper crosses a layer or dielectric with no εr: no delay is guessed."),
        key("at", Str, "Where, when uncertain: the copper layer or the pair of layers a barrel joins."),
        key("rule", Str, "The rule's source: `class:<id>`, or `group:<id>` for a match group."),
        key("group", Str, "The match group, when one judged it."),
    ],
    DrcPairPhase => [
        key("pair", Str, "The pair, P/N."),
        key("nets", Arr, "The pair's two nets."),
        key("phase_ps", Num, "The worst difference of the halves' delays from the start, picoseconds (to the femtosecond)."),
        key("max_ps", Num, "The most its rule allows."),
        key("at", Arr, "Where, on the P half, [x, y] nm."),
        key("rule", Str, "The rule's source."),
    ],
    DrcCreepage => [
        key("nets", Arr, "The two nets."),
        key("layer", Str, "The outer layer."),
        key("distance_nm", Num, "The shortest path over the surface, nanometres."),
        key("min_nm", Num, "The least its rule allows."),
        key("points", Arr, "The path's points, [[x, y], …] nm."),
        key("rule", Str, "Where that came from."),
    ],
    DrcLayerClearance => [
        key("nets", Arr, "The two nets."),
        key("layers", Arr, "The two layers, the first net's first."),
        key("distance_nm", Num, "The least distance between their copper through the board, nanometres."),
        key("distance_pm", Num, "The distance in picometres, only where `distance_nm` rounds to `min_nm` or more (#2791)."),
        key("height_nm", Num, "How much of it is between the layers: everything between the two copper faces in the stackup."),
        key("gap_nm", Num, "How much of it is across the board."),
        key("min_nm", Num, "The least its rule allows."),
        key("points", Arr, "The nearest points, one on each net's copper, [[x, y], [x, y]] nm."),
        key("items", Arr, "The two pieces of copper nearest each other there."),
        key("places", Num, "How many pairs of tracks, pads, vias and pours of the two nets on these layers are under it."),
        key("uncertain", Bool, "True when the distance can't be settled."),
        key("stackup_imported", Bool, "True on an imported board: its layers' heights are the import's, which may have had to assume them."),
        key("rule", Str, "Where that came from."),
    ],
    PinUnconnected => [
        key("pin", Str, "The schematic pin's number."),
        key("pad", Str, "On a board: the footprint pad that pin lands on (ryueda 16.F)."),
        key("part", Str, "On a board: its part, by designator (ryueda 16.F)."),
        key("board", Str, "On a board: the board's ID (ryueda 16.F)."),
    ],
    RouteViaCount => [
        key("net", Str, "The net."),
        key("count", Num, "How many vias it holds."),
        key("max", Num, "The most its rule allows."),
        key("rule", Str, "Where that came from: `rule:<id>`, `class:<id>` or `board`."),
        key("rule_kind", Str, "`vias_max`."),
    ],
    RouteViaMatch => [
        key("vias", Obj, "Each routed net of the group or class, and how many vias it holds."),
        key("rule", Str, "Where that came from: `group:<id>` or `class:<id>`."),
        key("rule_kind", Str, "`vias_match`."),
    ],
    DrcViaStyle => [
        key("drill_nm", Num, "The via's drill, in nanometres."),
        key("diameter_nm", Num, "The via's diameter, in nanometres."),
        key("span", Arr, "The via's first and last copper layers."),
        key("styles", Arr, "The style IDs its net may use."),
        key("rule", Str, "Where they came from: `rule:<id>`, `class:<id>` or `board`."),
        key("rule_kind", Str, "`via_styles`."),
    ],
    RouteLayer => [
        key("layer", Str, "The track's layer."),
        key("allowed", Arr, "The layers its net may be routed on."),
        key("rule", Str, "Where that came from: `rule:<id>`, `class:<id>` or `board`."),
        key("rule_kind", Str, "`layers_allowed`."),
    ],
    DrcLayerPair => [
        key("from", Str, "The via's first layer."),
        key("to", Str, "Its last layer."),
        key("allowed", Arr, "The layer pairs the rule allows, as `[from, to]` names."),
        key(
            "rule",
            Str,
            "Where that came from: `rule:<id>`, `class:<id>` or `board`.",
        ),
        key("rule_kind", Str, "`layer_pairs`."),
    ],
    DrcNeck => [
        key("net", Str, "The net."),
        key("layer", Str, "The copper layer."),
        key("width_nm", Num, "The run's least width against its rule."),
        key("width_min_nm", Num, "The least a neck may be."),
        key("length_nm", Num, "The run's length outside pads."),
        key("length_max_nm", Num, "The longest a neck may run."),
        key("broke", Arr, "Which limits it breaks: `width`, `length`."),
        key("rule", Str, "Where the first came from: `rule:<id>`, `class:<id>` or `board`."),
        key("rule_kind", Str, "`neck`."),
    ],
    SmdToCorner => [
        key("net", Str, "The net."),
        key("layer", Str, "The copper layer."),
        key("at", Arr, "The bend: `[x, y]`, nanometres."),
        key("length_nm", Num, "The straight run from the pad's edge to the bend."),
        key("rule_nm", Num, "The least straight run the rule asks, in nanometres."),
        key(
            "rule",
            Str,
            "Where that came from: `rule:<id>`, `class:<id>` or `board`.",
        ),
        key("rule_kind", Str, "`smd_to_corner`."),
    ],
    SmdNeck => [
        key("net", Str, "The net."),
        key("width_nm", Num, "The track's width, in nanometres."),
        key("pad_nm", Num, "The pad's narrower side, in nanometres."),
        key("share_ppm", Num, "The track's width as a share of that side, in parts per million."),
        key("rule_ppm", Num, "The largest share the rule allows, in parts per million."),
        key(
            "rule",
            Str,
            "Where that came from: `rule:<id>`, `class:<id>` or `board`.",
        ),
        key("rule_kind", Str, "`smd_neck`."),
    ],
    SmdEntry => [
        key("net", Str, "The net."),
        key("side", Str, "Where the track enters: `end`, `side` or `round`."),
        key("corner", Bool, "Whether it enters at a corner."),
        key("angle_mdeg", Num, "Its angle off the edge's normal, in millidegrees."),
        key("at", Arr, "Where it enters: `[x, y]`, nanometres."),
        key("wanted", Obj, "The rule's `sides`, `corners` and `angle`."),
        key("broken", Arr, "Which of them the entry breaks: `sides`, `corner`, `angle`."),
        key(
            "rule",
            Str,
            "Where that came from: `rule:<id>`, `class:<id>` or `board`.",
        ),
        key("rule_kind", Str, "`smd_entry`."),
    ],
    SmdToPlane => [
        key("net", Str, "The net."),
        key("length_nm", Num, "The copper path from the pad to the plane's via, or null when none reaches."),
        key("reached", Bool, "Whether any via into the plane was reached."),
        key("via", Str, "The nearest via into the plane, by ID, or null."),
        key("rule_nm", Num, "The longest path the rule allows, in nanometres."),
        key(
            "rule",
            Str,
            "Where that came from: `rule:<id>`, `class:<id>` or `board`.",
        ),
        key("rule_kind", Str, "`smd_to_plane_max`."),
    ],
    FootprintPadsOverlap => [
        key("pads", Arr, "The two pads, by ID."),
        key("numbers", Arr, "Their numbers."),
        key("uncertain", Bool, "Whether the verdict is uncertain."),
    ],
    FootprintPadNumberRepeated => [
        key("number", Str, "The pad number."),
        key("pads", Arr, "Its pads, by ID, one list per separate piece of copper."),
    ],
    FootprintCourtyardOpen => [
        key("side", Str, "The courtyard's side: top or bottom."),
    ],
    FootprintNoReference => [],
    FootprintPadUnmapped => [
        key("pin", Str, "The symbol pin."),
        key("pad", Str, "The pad number the footprint lacks."),
    ],
    DocumentNotFound => [
        key("document", Str, "The document asked for, by ID or number."),
    ],
    DocumentBytesMissing => [
        key("document", Str, "The document at fault."),
        key("blake3", Str, "The bytes' BLAKE3 hash."),
        key("size", Num, "The bytes' size."),
        key("storage", Str, "Where the record says they are stored (`service`)."),
        key("missing", Arr, "The documents whose bytes nobody holds: `{id, number, blake3}` each."),
        key("uploaded", Arr, "The BLAKE3 hashes uploaded all the same."),
    ],
    DocumentBytesChanged => [
        key("document", Str, "The document at fault."),
        key("expected", Obj, "The size and BLAKE3 hash its record names."),
        key("actual", Obj, "The size and BLAKE3 hash of the bytes there."),
    ],
    DocumentFileUnknown => [
        key("document", Str, "The document at fault."),
    ],
    DocumentLarge => [
        key("document", Str, "The document at fault."),
        key("size", Num, "The file's size, in bytes."),
    ],
    DocumentTooLarge => [
        key("document", Str, "The document at fault."),
        key("file", Str, "The file given."),
        key("size", Num, "The file's size, in bytes."),
        key("blake3", Str, "The bytes' BLAKE3 hash."),
        key("service", Obj, "The service's refusal: its code, message and details."),
    ],
    DocumentMissing => [
        key("item", Str, "The item whose record names the document."),
        key("document", Str, "The document named, which the catalogue doesn't have."),
        key("eco", Str, "The ECO whose file names the document."),
    ],
    DocumentUnresolved => [
        key("item", Str, "The item whose record names the document."),
        key("document", Str, "The document named, as text."),
        key("searched", Arr, "The catalogues searched."),
    ],
    DocumentInUse => [
        key("document", Str, "The document at fault."),
        key("items", Arr, "The items whose records name it."),
        key("evidence_for", Arr, "The compliance declarations it is evidence for: `{item, number, regulation, aml?}` each."),
    ],
    DocumentReleased => [
        key("document", Str, "The document at fault."),
    ],
    DocumentUnreleased => [
        key("item", Str, "The item whose record names the document."),
        key("document", Str, "The document with no release of its current content."),
    ],
    EcoNotFound => [
        key("eco", Str, "The ECO asked for, by ID or number."),
    ],
    EcoUncovered => [
        key("item", Str, "The item changed, when it is an item."),
        key("document", Str, "The document changed, when it is a document."),
        key("number", Str, "The part's number now, or at the base when it is gone."),
        key("changes", Arr, "What changed: file, bom, release, obsolete, deleted."),
        key("rows", Arr, "The BOM rows changed, by key."),
        key("base", Str, "The base commit coverage was judged against."),
    ],
    EcoAffectedMissing => [
        key("eco", Str, "The ECO at fault."),
        key("part", Str, "The item or document it names."),
    ],
    EcoAffectedUnchanged => [
        key("eco", Str, "The ECO at fault."),
        key("part", Str, "The item or document it names."),
    ],
    EcoDispositionMissing => [
        key("eco", Str, "The ECO at fault."),
        key("item", Str, "The item whose entry is incomplete."),
        key("missing", Arr, "What it lacks: stock, wip, field, effectivity."),
    ],
    EcoRowUnknown => [
        key("eco", Str, "The ECO at fault."),
        key("item", Str, "The item whose entry names the row."),
        key("row", Str, "The row key named."),
    ],
    EcoNumberDuplicate => [
        key("eco", Str, "The ECO at fault."),
        key("value", Str, "The number."),
        key("others", Arr, "The other ECOs with it."),
    ],
    EcoImplementedChanged => [
        key("eco", Str, "The ECO at fault."),
        key("tip", Str, "The release branch's tip, which holds it."),
        key("deleted", Bool, "Whether it was deleted rather than changed."),
    ],
    ComplianceRegulationUnknown => [
        key("item", Str, "The item whose file declares it."),
        key("regulation", Str, "The regulation named, which ryuplm.json doesn't declare."),
    ],
    ComplianceRegulationInUse => [
        key("regulation", Str, "The regulation being removed."),
        key("items", Arr, "The items whose declarations name it (the first 100)."),
        key("count", Num, "How many items name it."),
    ],
    ComplianceConflict => [
        key("item", Str, "The item whose own declaration is the claim."),
        key("regulation", Str, "The regulation."),
        key("own", Str, "The item's own status."),
        key("rolled", Str, "Its status from its BOM, when it has lines."),
        key("supplied", Str, "Its status from its AML, when it has entries."),
        key("source", Str, "Always `compliance`: the check source."),
    ],
    ComplianceUndeclared => [
        key("item", Str, "The item in scope with no known status."),
        key("regulation", Str, "The required regulation."),
        key("causes", Arr, "Why: each child or entry and its reason (`undeclared`, `unlinked`, `unresolved`, `unreadable`, `cycle`), the first 10."),
        key("more", Num, "Causes beyond those listed."),
        key("source", Str, "Always `compliance`: the check source."),
    ],
    ComplianceEvidenceExpired => [
        key("item", Str, "The item whose declaration it is."),
        key("regulation", Str, "The regulation."),
        key("documents", Arr, "The evidence documents with their validity."),
        key("as_of", Str, "The day judged."),
        key("source", Str, "Always `compliance`: the check source."),
    ],
    ComplianceEvidenceExpiring => [
        key("item", Str, "The item whose declaration it is."),
        key("regulation", Str, "The regulation."),
        key("documents", Arr, "The evidence documents with their validity."),
        key("as_of", Str, "The day judged."),
        key("until", Str, "The last day any of its evidence is valid."),
        key("source", Str, "Always `compliance`: the check source."),
    ],
    ComplianceEvidenceMissing => [
        key("item", Str, "The item whose declaration it is."),
        key("regulation", Str, "The regulation, which asks for evidence."),
        key("source", Str, "Always `compliance`: the check source."),
    ],
    CostCurrencyMissing => [
        key("item", Str, "The item whose cost names no currency."),
        key("items", Arr, "Removing the currency: the items relying on it (the first 100)."),
        key("count", Num, "Removing the currency: how many items rely on it."),
    ],
    EcoUnapproved => [
        key("eco", Str, "The ECO, by ID."),
        key("number", Str, "Its number."),
        key("tag", Str, "Its attestation's tag."),
        key("official", Str, "The commit at which it arrived on the release branch."),
        key("key", Str, "The key that signed it."),
        key("approvers", Arr, "Who approved, by login."),
        key("missing", Arr, "Each rule not met, with how many more it needed."),
        key("rules", Arr, "The rules that applied."),
        key("rules_at", Str, "The commit the rules were read at."),
    ],
    EcoAttestationInvalid => [
        key("eco", Str, "The ECO, by ID."),
        key("number", Str, "Its number."),
        key("tag", Str, "Its attestation's tag."),
        key("official", Str, "The commit at which it arrived on the release branch."),
        key("clause", Str, "Why it doesn't hold."),
        key("rules", Arr, "The rules that applied."),
        key("rules_at", Str, "The commit the rules were read at."),
    ],
    EcoAttestationMissing => [
        key("eco", Str, "The ECO, by ID."),
        key("number", Str, "Its number."),
        key("tag", Str, "The tag looked for."),
        key("official", Str, "The commit at which it arrived on the release branch."),
        key("fetch", Str, "The command that fetches ryupdm's tags."),
        key("rules", Arr, "The rules that applied."),
        key("rules_at", Str, "The commit the rules were read at."),
    ],
    EcoAttestationRevoked => [
        key("eco", Str, "The ECO, by ID."),
        key("number", Str, "Its number."),
        key("tag", Str, "Its attestation's tag."),
        key("official", Str, "The commit at which it arrived on the release branch."),
        key("key", Str, "The revoked key."),
        key("revoked", Str, "The day it was revoked."),
        key("rules", Arr, "The rules that applied."),
        key("rules_at", Str, "The commit the rules were read at."),
    ],
    EcoAttestationUnknown => [
        key("eco", Str, "The ECO, by ID."),
        key("number", Str, "Its number."),
        key("tag", Str, "Its attestation's tag."),
        key("official", Str, "The commit at which it arrived on the release branch."),
        key("key", Str, "The key that signed it."),
        key("format", Num, "Its format."),
        key("rules", Arr, "The rules that applied."),
        key("rules_at", Str, "The commit the rules were read at."),
    ],
    // The service's self-approval refusals (ryuplm 4.B), mapped by
    // ryu-review's `refusal`.
    ReviewEcoNotAuthor => [
        key("status", Num, "The HTTP status the service answered."),
        key("service_code", Str, "The service's own code."),
        key("service", Any, "The service's details."),
    ],
    ReviewSelfNotAllowed => [
        key("status", Num, "The HTTP status the service answered."),
        key("service_code", Str, "The service's own code."),
        key("service", Any, "The service's details."),
    ],
    UndoReleased => [
        key("files", Arr, "The official release records the entry would change or delete."),
        key("official", Arr, "Each record's path and the commit it became official at."),
    ],
    // ryuplm's change requests (design 1063).
    // `path` (a common key) names the form's file.
    RequestTemplateDiffers => [],
    // ryueda DRC (#1388): copper reaching none of its net's pads.
    CopperDangling => [
        key("net", Str, "The net the copper claims."),
        key("at", Arr, "Where it lies, [x, y] nm: a via's centre, else a track's first point."),
        key("layers", Arr, "The copper layers it lies on."),
        key("connections", Arr, "The connections that would join it to its net's pads: `a`, `b`, their layers and points, and `distance_nm`."),
    ],
    // ryueda-release 3p2.D.
    ImportFootprintKept => [
        key("footprint", Str, "The library's footprint, kept as it was."),
        key("kept_as", Str, "The imported footprint, under its free ID."),
        key("components", Arr, "The library components that use the kept one."),
    ],
    // ryueda-release 3p2.C.
    NoteTooLong => [
        key("limit", Num, "The most characters a note holds."),
        key("length", Num, "The note's characters."),
        key("instruction", Str, "The instruction as written."),
    ],
    TitleBlockPropertyUnset => [
        key("field", Str, "The title-block field: `title`, `number`, `revision`, `date` or `organisation`."),
        key("property", Str, "The `{property}` its template names that nothing sets."),
        key("layer", Str, "The style that set the field: `project` or `organisation`."),
        key("template", Str, "The field's template as the style writes it."),
    ],
    ReleaseBranchMissing => [
        key("release_branch", Str, "The release branch the PDM settings name."),
        key("current", Str, "The branch checked out, if any."),
        key("branches", Arr, "The local and remote branches the repository has."),
    ],
    // ryueda's design import (design 1145). Shared with ryueda 12, which
    // raises it for library fields it can't map: whichever lands second
    // reuses it.
    ImportExists => [
        key("name", Str, "The import's name, as `imports/<name>.json` records it."),
    ],
    ImportNotFound => [
        key("name", Str, "The import's name asked for."),
        key("known", Arr, "The project's imports."),
    ],
    ImportIdTaken => [
        key("id", Str, "The ID derived."),
        key("kind", Str, "The kind of object it would name (`net`, `component`)."),
        key("key", Str, "The source item's own identity the ID derives from."),
    ],
    ImportUnsupported => [
        key("format", Str, "The source format asked for or found."),
        key("extension", Str, "The file's extension."),
        key("item", Str, "The source item at fault, when one is."),
        key("files", Arr, "The source files concerned."),
        key("reason", Str, "What ryueda can't hold yet, when the item says it: `square_hole`, `slot_rotation`, `pad_shape`, `pad_layer`, `pad_hole` (an Altium footprint); `not_ipc2581` (an `.xml` file whose root isn't IPC-2581), `copper_count` (an IPC-2581 board of more than 32 copper layers)."),
        key("count", Num, "The most ryueda imports of what `reason` names."),
        key("name", Str, "The import asked for."),
        key("value", Any, "The source's value ryueda doesn't know."),
    ],
    ImportDropped => [
        key("source", Str, "The source file, as the import names it."),
        key("item", Str, "The source item left out."),
        key("reason", Str, "Why, as a word agents branch on."),
        key("member", Num, "`bus_member_out_of_range`: the member's index (ryueda 22.C)."),
        key("size", Num, "`bus_member_out_of_range`: how many members the array has."),
        key("port", Str, "`bus_member_out_of_range`: the array port's name."),
        key("entry", Str, "`bus_range`: the harness entry not joined, a range (ryueda 25.C)."),
        key("label", Str, "`bus_range`: the label of the bus it sits on."),
        key("count", Num, "How many were left out, when counted."),
        key("layer", Str, "Its layer, as the source names it."),
        key("nets", Arr, "The nets concerned, as the source names them."),
        key("pins", Arr, "The stacked pins merged."),
        key("at", Arr, "Where, [x, y] nm."),
    ],
    ImportRuleDropped => [
        key("source", Str, "The source file, as the import names it."),
        key("item", Str, "The rule's name."),
        key("condition", Str, "Its condition as written, when that is what ryueda can't say."),
        key("constraint", Any, "Its constraint, when that is what ryueda can't say."),
        key("name", Str, "The rule's name, as the source gives it."),
        key("kind", Str, "The rule's kind in the source (`Width`, `directive`)."),
        key("reason", Str, "Why, as a word agents branch on (`under_rule`, `drawn_gap`, `not_in_source`)."),
        key("expression", Str, "Its scope as written."),
        key("clause", Str, "The clause of its condition ryueda's queries can't say."),
        key("severity", Str, "Its own severity, which ryueda sets by check."),
        key("entries", Arr, "The entries of its table ryueda can't say."),
        key("settings", Arr, "The settings left out of it."),
        key("by", Any, "What overrides it: the rules, or the one."),
        key("left", Any, "What of it was left out."),
        key("layer", Str, "The layer it was for."),
        key("nets", Arr, "The nets it was for."),
        key("parts", Arr, "The parts it was for."),
        key("track", Str, "The source's ID of the track that decided the value."),
        key("value_nm", Num, "Its value, in nanometres."),
        key("altium_nm", Num, "Altium's value, in nanometres."),
        key("kicad_nm", Num, "KiCad's value, in nanometres."),
        key("drawn_nm", Num, "The value as drawn, in nanometres."),
        key("taken_nm", Num, "The value ryueda took instead, in nanometres."),
        key("impedance_nets", Num, "How many nets its impedance was for."),
    ],
    ImportViaInPad => [
        key("source", Str, "The source file, as the import names it."),
        key("item", Str, "`via_in_pad`."),
        key("board", Str, "The board's ID."),
        key("rule", Str, "The rule carried (`forbidden`, `filled`, `allowed`), when the source said one."),
        key("from", Str, "What in the source said it: a rule's name, or the vias' protection."),
        key("why", Str, "Why the source never judged vias in pads, when it didn't."),
        key("waived", Num, "How many vias already in pads were waived, when the source never judged them."),
    ],
    ImportBlindVias => [
        key("source", Str, "The source file, as the import names it."),
        key("item", Str, "`blind_vias`, the preset's field."),
        key("count", Num, "How many of the board's vias are blind or buried."),
    ],
    ImportSymbolDiffers => [
        key("source", Str, "The source file, as the import names it."),
        key("item", Str, "The library item, as `<library> <name>`."),
        key("id", Str, "The ID it was imported under."),
        key("kind", Str, "What differs: `symbol`, `footprint` or `drill`."),
        key("symbol", Str, "The symbol it was compared with."),
    ],
    ImportPartMoved => [
        key("source", Str, "The source file, as the import names it."),
        key("item", Str, "The part's designator (with its unit)."),
        key("rule", Str, "The hard rule its source place breaks."),
        key("parts", Arr, "The designators of the parts the rule names, its own among them."),
    ],
    ImportFootprintMissing => [
        key("source", Str, "The source file, as the import names it."),
        key("item", Str, "The component's designator."),
        key("footprint", Str, "The footprint it names."),
    ],
    ImportImplicitPower => [
        key("source", Str, "The source file, as the import names it."),
        key("item", Str, "The pin, as `<designator>.<number>`."),
    ],
    ImportRenamed => [
        key("source", Str, "The source file, as the import names it."),
        key("item", Str, "What was renamed, as the source names it."),
        key("to", Str, "The name ryueda writes."),
        key("names", Arr, "Every name the source gives it, when it gives several."),
        key("count", Num, "How many were renamed, when counted."),
        key("reason", Str, "Why, as a word agents branch on (`designator_reused`)."),
    ],
    ImportStackupGuessed => [
        key("source", Str, "The source file, as the import names it."),
        key("copper", Num, "Its copper layers."),
        key("item", Str, "What was guessed (`stackup`)."),
        key("reason", Str, "Why, as a word agents branch on (`legacy_dielectrics`)."),
    ],
    ImportNetlistDiffers => [
        key("pins", Arr, "The pins (`<designator>.<pin>`) on another net than the source's."),
        key("source", Any, "The source's net they were on: its pins."),
        key("now", Arr, "The project's net the first of them is on now: its pins; null when it is on none."),
        key("item", Str, "The board's net, as the source names it."),
    ],
    ImportUnreadable => [
        key("stream", Str, "The stream inside a compound file (`Comp/Data`); empty for the file itself."),
        key("offset", Num, "Where in the stream, or the file, the fault is, in bytes."),
        key("reason", Str, "What is wrong: `not_compound`, `corrupt`, `record`, `text`, `inflate`; an IPC-2581 file's `not_xml`, `not_ipc2581`, `too_large`, `missing`, `number`, `reference`."),
        key("line", Num, "The line at fault, from 1."),
        key("column", Num, "The column at fault."),
        key("item", Str, "The source item at fault (a sheet symbol)."),
    ],
    ImportCodepageAssumed => [
        key("count", Num, "How many values held bytes outside ASCII."),
        key("source", Str, "The source file, as the import names it."),
        key("item", Str, "What was read in it (`text`)."),
    ],
    ImportConnectionAmbiguous => [
        key("source", Str, "The source file, as the import names it."),
        key("item", Str, "The record or object (`record 412`, `R7`)."),
        key("reason", Str, "Why, as a word agents branch on (`half_grid`, `placed_twice`, `no_top`)."),
    ],
    ImportScopeAmbiguous => [
        key("source", Str, "The project file, as the import names it."),
        key("item", Str, "`HierarchyMode`."),
        key("tops", Arr, "The sheets no sheet symbol places, in the project's order."),
        key("resolved", Str, "The scope the first of them gave: `hierarchical`, `flat` or `global`."),
    ],
    ImportShapeAsPour => [
        key("source", Str, "The source file, as the import names it."),
        key("item", Str, "The shape (`Fills6 3`, `Regions6 12`)."),
        key("net", Str, "The net the pour takes (an IPC-2581 layer's note: its first)."),
        key("layer", Str, "Its copper layer (`top`, `in2`)."),
        key("count", Num, "An IPC-2581 layer's note: how many nets' shapes on it became pours."),
    ],
    ImportFeatureDropped => [
        key("source", Str, "The source file, as the import names it."),
        key("item", Str, "The feature (`set 12`), or the kind when counted (`teardrops`)."),
        key("layer", Str, "Its layer, as the source names it."),
        key("reason", Str, "Why, as a word agents branch on (`teardrop`, `text`, `thieving`, `primitive`, `slot`)."),
        key("count", Num, "How many of the kind were left out."),
        key("texts", Arr, "The texts concerned: `{text, layer, why, drawing?}` each."),
    ],
    ImportViaNetInferred => [
        key("source", Str, "The source file, as the import names it."),
        key("item", Str, "The kind counted (`vias`)."),
        key("count", Num, "How many vias of no net took the one net their copper touches."),
    ],
    ImportJoinMissing => [
        key("source", Str, "The source file, as the import names it."),
        key("item", Str, "The designator."),
        key("side", Str, "Where it is missing from: `design` or `board`."),
    ],
    ImportSimModelDropped => [
        key("source", Str, "The source file, as the import names it."),
        key("item", Str, "The source item the model or field belongs to."),
        key("field", Str, "The field or model dropped (`Sim.Device`)."),
        key("reason", Str, "Why, as a word agents branch on: `no_model_file` (Altium's, kept in a model file the project doesn't list), or a KiCad import's `spice6`, `no_device`, `kicad_builtin`, `unreadable`, `waveform`, `pin_map`, `no_library`, `unsupported`, `not_defined`, `kind_mismatch`, `extension`, `name_taken`."),
        key("model", Str, "An Altium design import's: the models' names, `, `-joined (ryueda 22.C)."),
        key("models", Arr, "An Altium library import's: each component with its models' names (ryueda 22.C)."),
    ],
    // Simulation models (ryueda 12.A, design 1144). `path` and `pointer`
    // (common keys) name the component's file and the binding's field.
    SimModelNotFound => [
        key("file", Str, "The SPICE file, as the binding or an include names it."),
        key("name", Str, "The model or subcircuit looked for."),
        key("included_by", Str, "The file whose include names a missing file."),
        key("searched", Arr, "The files searched, in the order reached."),
    ],
    SimModelAmbiguous => [
        key("name", Str, "The name defined more than once."),
        key("defined", Arr, "Each definition as file:line."),
    ],
    SimModelPath => [
        key("file", Str, "The path as written."),
        key("included_by", Str, "The file whose include wrote it, if any."),
        key("line", Num, "That include's line."),
        key("name", Str, "The model or subcircuit looked for."),
    ],
    SimModelEncrypted => [
        key("file", Str, "The encrypted file."),
        key("line", Num, "Where its encrypted block starts."),
        key("sim", Str, "The testbench whose run reached it (12.C)."),
    ],
    SimModelUnsupported => [
        key("file", Str, "The file defining it."),
        key("name", Str, "The model's name."),
        key("kind", Str, "Its type, as SPICE names it."),
        key("line", Num, "The line of the file, or of the testbench's circuit, at fault."),
        key("what", Str, "What isn't taken, as the engine names it (`MOSFET level 4`, `.control`)."),
        key("params", Arr, "Model parameters the engine doesn't read, which a run ignores."),
        key("sim", Str, "The testbench whose run reached it (12.C)."),
    ],
    SimPinMap => [
        key("pin", Str, "The pin at fault, if one is."),
        key("pins", Arr, "The binding's pins."),
        key("expected", Arr, "The node counts the model takes."),
        key("nodes", Arr, "The model's node names in order."),
    ],
    SimValueInvalid => [
        key("value", Str, "The text read."),
        key("builtin", Str, "The built-in model."),
        key("unit", Str, "The unit it must be in."),
        key("element", Str, "The circuit's element at fault, as the engine names it (`r1`, `x2.c1`)."),
        key("component", Str, "The placed part it stands for, as a flat reference (`board:s1/u1`)."),
        key("sim", Str, "The testbench whose run reached it (12.C)."),
    ],
    // Testbenches (ryueda 12.C, design 1144). The engine's refusals name
    // the circuit's line, element or unknown; ryueda maps them back to
    // the model file, the placed part and the net.
    SimParse => [
        key("line", Num, "The line at fault: of `file` when given, else of the testbench's circuit (`sim netlist`)."),
        key("file", Str, "The included model file the line is in, as a project path."),
        key("sim", Str, "The testbench."),
    ],
    SimUndefined => [
        key("what", Str, "What is missing: `model`, `subckt`, `param`, `source`, `inductor`, `node`, `file` or `lib section`."),
        key("name", Str, "The name nothing defines."),
        key("line", Num, "The line naming it: of `file` when given, else of the testbench's circuit."),
        key("file", Str, "The included model file the line is in, as a project path."),
        key("sim", Str, "The testbench."),
    ],
    SimNoConvergence => [
        key("analysis", Str, "The analysis (`op`, `dc`, `ac`, `tran`)."),
        key("node", Str, "The unknown with the largest change, as the engine names it (`v(n3)`)."),
        key("net", Str, "That unknown's net, as a flat reference, when it is a net's voltage."),
        key("device", Str, "The device last unconverged, as the engine names it."),
        key("component", Str, "The placed part that device stands for."),
        key("iterations", Num, "Newton iterations at the last attempt."),
        key("continuations", Arr, "The continuations tried (`gmin`, `source`)."),
        key("time", Num, "The transient's time, in seconds, if a transient."),
        key("sim", Str, "The testbench."),
    ],
    SimTimestepTooSmall => [
        key("time", Num, "The transient's time, in seconds."),
        key("step", Num, "The step that was too small, in seconds."),
        key("device", Str, "The device that cut the step, as the engine names it."),
        key("component", Str, "The placed part that device stands for."),
        key("sim", Str, "The testbench."),
    ],
    SimSingular => [
        key("unknown", Str, "The unknown with no pivot, as the engine names it (`v(n3)`, `i(v1)`)."),
        key("net", Str, "That unknown's net, as a flat reference, when it is a net's voltage."),
        key("component", Str, "The placed part or source whose branch it is, when it is a current."),
        key("left_out", Arr, "The parts left out of the circuit that touch that net, each `{component, refdes, how}` (`how`: `excluded` or `missing`): the net may have lost its only DC path with them."),
        key("sim", Str, "The testbench."),
    ],
    SimCapExceeded => [
        key("cap", Str, "The cap passed: `time_points`, `newton`, `freq_points`, `sweep_points` or `elements`."),
        key("limit", Num, "Its value."),
        key("sim", Str, "The testbench."),
    ],
    SimMeasure => [
        key("sim", Str, "The testbench."),
        key("measure", Str, "The measure's ID."),
        key("analysis", Str, "The analysis it reads."),
        key("what", Str, "What it measures (`rise_time`, `gain_at`)."),
        key("of", Str, "The probe it reads."),
        key("value", Num, "The value, rounded once to its unit's grid."),
        key("unit", Str, "The unit of `value`, `min` and `max`."),
        key("min", Num, "The lower limit, if any."),
        key("max", Num, "The upper limit, if any."),
        key("reason", Str, "Why it has no value, when it has none (`no_crossing`, `outside_run`)."),
    ],
    SimFailed => [
        key("sim", Str, "The testbench."),
        key("analysis", Str, "The analysis refused, if one was."),
        key("cause", Str, "The refusal's code (`sim_no_convergence`)."),
        key("error", Obj, "The refusal: `{code, message, details}`."),
    ],
    SimModelMissing => [
        key("sim", Str, "The testbench that reached it."),
        key("component", Str, "The placed part, as a flat reference (`board:s1/u1`)."),
        key("refdes", Str, "Its reference designator."),
        key("libcomp", Str, "Its library component (`lib/<alias>/libcomp/<id>`)."),
    ],
    SimNetNotFound => [
        key("net", Str, "The reference as written."),
        key("sim", Str, "The testbench."),
        key("design", Str, "The design it was looked for in."),
        key("closest", Arr, "Up to three of the design's nets nearest it by edit distance, as a testbench writes them (22.E)."),
        key("forms", Arr, "For a `node:` reference, the testbench's own nodes (`node:drv`)."),
    ],
    SimNetTied => [
        key("sim", Str, "The testbench."),
        key("net", Str, "The net tied, as a testbench writes it (`rail:vin`)."),
        key("left_out", Arr, "The parts left out that touched it: `{component, refdes, how}`."),
        key("ohms", Num, "The tie's resistance to ground."),
    ],
    SimUnsettled => [
        key("sim", Str, "The testbench."),
        key("analysis", Str, "The transient."),
        key("max", Num, "Where it stopped, its `max`, in seconds."),
    ],
    // Signal integrity (ryueda 12.D, design 1144): Touchstone files,
    // channels from the routed board, and their findings.
    SiTouchstoneParse => [
        key("line", Num, "The line at fault."),
        key("file", Str, "The Touchstone file, as a project path."),
        key("message", Str, "What doesn't read."),
    ],
    SiTouchstoneUnsupported => [
        key("line", Num, "The line at fault."),
        key("what", Str, "What isn't read (`H parameters`, `[Begin Model]`)."),
        key("file", Str, "The Touchstone file, as a project path."),
    ],
    SiNetworkInvalid => [
        key("channel", Str, "The channel, as a board reference (`pico:channel/usb`)."),
        key("reason", Str, "Why it can't be built."),
        key("file", Str, "The Touchstone file involved, if one is."),
    ],
    SiSingular => [
        key("channel", Str, "The channel."),
        key("freq_hz", Num, "The frequency with no solution."),
    ],
    SiCapExceeded => [
        key("cap", Str, "The cap passed: `points` or `ports`."),
        key("limit", Num, "Its value."),
        key("channel", Str, "The channel, if one ran."),
    ],
    SiPortMap => [
        key("file", Str, "The Touchstone file it names."),
        key("ports", Num, "How many ports the file has."),
        key("pin", Str, "The pin at fault, if one is."),
    ],
    SiImpedance => [
        key("channel", Str, "The channel."),
        key("at_nm", Num, "Where the stretch starts, along the path from its first end."),
        key("length_nm", Num, "How long it is."),
        key("ohms", Num, "Its impedance furthest from the target, rounded to the milliohm."),
        key("target_ohms", Num, "The target."),
        key("tolerance_ppm", Num, "The tolerance, millionths."),
        key("segment", Str, "The segment there: a track, a via or a part (`track/t3`, `via/v1`, `J2`)."),
    ],
    SiReturnLoss => [
        key("channel", Str, "The channel."),
        key("freq_hz", Num, "The worst frequency."),
        key("db", Num, "The return loss there, dB, rounded to the hundredth."),
        key("limit_db", Num, "The limit."),
        key("to_hz", Num, "The limit's top frequency."),
    ],
    SiInsertionLoss => [
        key("channel", Str, "The channel."),
        key("freq_hz", Num, "The worst frequency."),
        key("db", Num, "The insertion loss there, dB, rounded to the hundredth."),
        key("limit_db", Num, "The limit."),
        key("to_hz", Num, "The limit's top frequency."),
    ],
    SiStub => [
        key("channel", Str, "The channel."),
        key("resonance_hz", Num, "The stub's quarter-wave resonance."),
        key("length_nm", Num, "The stub's length."),
        key("segment", Str, "The stub: a branch's first track, or a via."),
        key("to_hz", Num, "The top of the channel's band."),
    ],
    SiSkew => [
        key("channel", Str, "The channel."),
        key("skew_ps", Num, "The halves' TDT delays apart, picoseconds."),
        key("max_ps", Num, "The rule's skew, converted at the line's velocity."),
        key("max_nm", Num, "The rule's skew as written."),
        key("reason", Str, "Why the skew has no value, when it has none (`no_delay`: a half's TDT never reaches half its final value)."),
    ],
    SiOvershoot => [
        key("channel", Str, "The channel."),
        key("measured", Num, "The far end's peak over its settled top, millionths of the settled step."),
        key("limit", Num, "The channel's `overshoot_max_ppm`."),
        key("unit", Str, "`ppm`."),
    ],
    SiUndershoot => [
        key("channel", Str, "The channel."),
        key("measured", Num, "How far it rings back under its top after the peak, millionths of the settled step."),
        key("limit", Num, "The channel's `undershoot_max_ppm`."),
        key("unit", Str, "`ppm`."),
    ],
    SiSignalTop => [
        key("channel", Str, "The channel."),
        key("measured", Num, "The far end's settled top, millionths of the drive's swing."),
        key("limit", Num, "The channel's `top_min_ppm`."),
        key("unit", Str, "`ppm`."),
    ],
    SiSignalBase => [
        key("channel", Str, "The channel."),
        key("measured", Num, "The far end's settled base, millionths of the drive's swing."),
        key("limit", Num, "The channel's `base_max_ppm`."),
        key("unit", Str, "`ppm`."),
    ],
    SiFlightTime => [
        key("channel", Str, "The channel."),
        key("measured", Num, "The far end's 50 % crossing after the driver's, picoseconds; absent without one."),
        key("limit", Num, "The channel's `flight_max`, picoseconds."),
        key("unit", Str, "`ps`."),
        key("reason", Str, "Why there is no measure, when there is none (`no_edge`: the far end never reaches half its settled step)."),
    ],
    SiSlope => [
        key("channel", Str, "The channel."),
        key("measured", Num, "The far end's 10 to 90 % slope, volts a nanosecond to the thousandth; absent without one."),
        key("limit", Num, "The channel's `slope_min_v_per_ns`."),
        key("unit", Str, "`V/ns`."),
        key("reason", Str, "Why there is no measure, when there is none (`no_edge`: the far end never reaches half its settled step)."),
    ],
    SiOpen => [
        key("channel", Str, "The channel."),
        key("net", Str, "The net not routed from end to end."),
        key("from", Str, "The end it starts at."),
        key("to", Str, "The end it doesn't reach."),
    ],
    SiOutOfRange => [
        key("channel", Str, "The channel."),
        key("segment", Str, "The segment outside its range."),
        key("model", Str, "Its model (`via`, `microstrip`)."),
        key("range", Str, "The stated range, as text."),
    ],
    SiNotPassive => [
        key("file", Str, "The Touchstone file."),
        key("freq_hz", Num, "The worst frequency."),
        key("value", Num, "Its largest singular value there."),
    ],
    SiNotCausal => [
        key("file", Str, "The Touchstone file."),
        key("freq_hz", Num, "The worst frequency."),
        key("residual", Num, "The residual there, a fraction of the entry's largest magnitude."),
        key("entry", Str, "The entry (`S21`)."),
    ],
    // Power integrity (ryueda 12.E, design 1144): a rail's copper solved
    // for its DC voltages, its items' currents, and decoupling loops.
    PiIrDrop => [
        key("rail", Str, "The rail's name (`+3V3`); the finding's refs name its net (`net:rail:v3v3`)."),
        key("pad", Str, "The load's pad (`J4/2`)."),
        key("volts", Num, "Its voltage, rounded to the microvolt; absent when no source reaches it."),
        key("drop_mv", Num, "The rail's voltage less it, millivolts, rounded to the microvolt."),
        key("limit_mv", Num, "The drop allowed, millivolts."),
        key("amps", Num, "The current it draws."),
        key("shared", Bool, "Whether its current is the rail's shared among its loads."),
        key("reason", Str, "`not_reached` when no source reaches it."),
    ],
    PiCurrentDensity => [
        key("rail", Str, "The rail."),
        key("item", Str, "The track or via (`track/t3`, `via/v1`)."),
        key("amps", Num, "Its largest current, amperes, rounded to the microampere."),
        key("capacity_amps", Num, "Its capacity for the rule's temperature rise."),
        key("rise_c", Num, "The temperature rise allowed, °C."),
        key("area_mil2", Num, "Its cross-section, square mils."),
    ],
    PiDecouplingFar => [
        key("capacitor", Str, "The capacitor (`C1`)."),
        key("pin", Str, "The power pin it serves (`U1/2`)."),
        key("rail", Str, "The rail."),
        key("loop_nm", Num, "The loop's length through the copper: `supply_nm` plus `return_nm`."),
        key("limit_nm", Num, "The rule's length."),
        key("supply_nm", Num, "From the pin's pad to the capacitor's, along the rail's copper."),
        key("return_nm", Num, "From the capacitor's other pad to its ground return."),
        key("reason", Str, "When it has no loop: `no_supply` (no way through the supply's copper from the pin's pad to the capacitor's) or `no_return` (none from its other pad to a via on its other net)."),
    ],
    PiNoData => [
        key("rail", Str, "The rail."),
        key("reason", Str, "Why it isn't solved: `no_voltage`, `no_source`, `no_load`, `no_current`."),
        key("setup", Bool, "Always true: the board's setup lacks it, not its copper (ryueda 22.F)."),
    ],
    PiUnconverged => [
        key("rail", Str, "The rail."),
        key("reason", Str, "Why: `iterations` (the solve's), `cells` (the mesh's cap), `refinement` (halving the cells moved a load past the bound)."),
        key("refinement_mv", Num, "How far the finest refinement moved a load, millivolts."),
        key("iterations", Num, "The solve's iterations."),
    ],
    ReviewBusPullup => [
        key("net", Str, "The line's net (`SDA`)."),
        key("reason", Str, "`missing` (no pull-up to a rail) or `two_sets` (more than one)."),
        key("pullups", Arr, "The pull-up resistors found."),
    ],
    ReviewResetFloating => [
        key("pin", Str, "The input (`U3/26`, named `RUN`)."),
        key("net", Str, "Its net, when it has one."),
    ],
    ReviewRegulatorCaps => [
        key("regulator", Str, "The regulator (`U2`)."),
        key("side", Str, "`input` or `output`."),
        key("pin", Str, "The pin with no capacitor to ground."),
        key("net", Str, "Its net."),
    ],
    ReviewCrystalLoad => [
        key("crystal", Str, "The crystal (`Y1`)."),
        key("load_pf", Num, "Its load: the two capacitors in series plus the stray, picofarads."),
        key("required_pf", Num, "Its `load_capacitance`, picofarads."),
        key("stray_pf", Num, "The stray assumed, picofarads."),
        key("capacitors", Arr, "The two load capacitors."),
    ],
    ReviewUsbCCc => [
        key("connector", Str, "The USB-C connector."),
        key("pin", Str, "The CC pin."),
        key("net", Str, "Its net, when it has one."),
        key("reason", Str, "`missing` (no resistor to ground) or `value` (one not 5.1 kΩ)."),
        key("ohms", Num, "The resistor's value, when it has one."),
    ],
    ReviewConnectorEsd => [
        key("connector", Str, "The external connector."),
        key("pin", Str, "The signal's pin."),
        key("net", Str, "Its net."),
    ],
    ReviewUnusedInput => [
        key("pin", Str, "The input left open."),
    ],
    ReviewLedCurrent => [
        key("led", Str, "The LED."),
        key("resistor", Str, "Its series resistor."),
        key("amps", Num, "Its current: the rail's voltage less its forward voltage, over the resistor."),
        key("rating_amps", Num, "Its `current_rating`."),
    ],
    ReviewDividerRatio => [
        key("regulator", Str, "The regulator."),
        key("pin", Str, "Its feedback pin."),
        key("set_volts", Num, "What the divider sets: its `reference_voltage` times one plus top over bottom."),
        key("rail", Str, "The rail it regulates."),
        key("rail_volts", Num, "The rail's voltage intent."),
        key("top", Str, "The divider's top resistor."),
        key("bottom", Str, "Its bottom resistor."),
    ],
    ReviewChecklist => [
        key("checklist", Str, "The checklist file's ID."),
        key("check", Str, "The check's ID in it."),
    ],
    ReviewNote => [
        key("review", Str, "The review that records it."),
    ],
    ReviewStale => [
        key("review", Str, "The review."),
        key("finding", Str, "The finding."),
        key("refs", Arr, "Its references that no longer resolve."),
    ],
    MergeFilesLeft => [
        key("files", Arr, "The files left, by path from the project (`../cad/parts/p/part.json`)."),
    ],
    ReviewNotReady => [
        key("review", Str, "The review whose verdict it is."),
        key("summary", Str, "The verdict's summary."),
        key("stale", Bool, "Whether the files moved since the verdict was given."),
    ],
    ReviewRecordNotFound => [
        key("review", Str, "The review asked for."),
        key("finding", Str, "The finding asked for, when one was."),
    ],
    CommentNotFound => [
        key("comment", Str, "The comment asked for."),
    ],
    CommentNotOpen => [
        key("comment", Str, "The comment."),
        key("status", Str, "Its status: open, claimed, resolved or rejected."),
        key("claimed_by", Str, "Who claimed it, when someone has."),
        key("author", Str, "Its author, when only they may change it."),
    ],
    CommentStale => [
        key("comment", Str, "The comment whose suggestion no longer applies."),
        key("revisions", Obj, "Each moved scope's revision then (`was`) and now (`now`)."),
    ],
    CommentOutdated => [
        key("comment", Str, "The comment."),
        key("pins", Arr, "Its pins that no longer resolve, each with why."),
    ],
    AssumptionOpen => [
        key("comment", Str, "The assumption."),
        key("pins", Arr, "What it marks."),
        key("confirm", Str, "What would confirm it."),
    ],
    QueryInvalid => [
        key("term", Str, "The term that doesn't read, as written."),
        key("at", Num, "Its byte offset in the text form, when it was text."),
        key("keys", Arr, "The keys a query takes, when the key was unknown."),
        key("kinds", Arr, "The kinds `kind` takes, when the kind was unknown."),
        key("query", Str, "ryucad: the whole query, as given (#1636)."),
    ],
    FieldUnbounded => [
        key("feature", Str, "The field feature; `pointer` is the node with no bound."),
    ],
    FieldTooLarge => [
        key("feature", Str, "The field feature."),
        key("depth", Num, "The octree levels its box needs, when that is why."),
        key("max_depth", Num, "The most ryufield takes."),
        key("spent", Num, "The cells judged before the level that would pass the budget."),
        key("budget", Num, "The cells a field body's sampling may judge."),
        key("names", Str, "The reused field whose expansion passes the limit."),
        key("nodes", Num, "The nodes there would be with it expanded."),
        key("max_nodes", Num, "The most nodes a field may hold."),
    ],
    ExportFieldUnsupported => [
        key("part", Str, "The part exported."),
        key("format", Str, "The format asked for."),
        key("fields", Arr, "Each field body, with its part and feature."),
    ],
    EnsureEmptiesPart => [
        key("part", Str, "The part the ensure names."),
        key("features", Num, "How many features it holds, which the ensure would delete."),
    ],
    ReferenceQueryEmpty => [
        key("query", Str, "The query, after `query:`; `pointer` is the field that held it."),
    ],
    ReferenceQueryAmbiguous => [
        key("query", Str, "The query, after `query:`; `pointer` is the field that held it."),
        key("matches", Arr, "Every reference it matched, sorted."),
    ],
    FontMissing => [
        key("font", Str, "The font asked for: a bundled name or ID, or a project file's path."),
        key("bundled", Arr, "The bundled font IDs there are."),
        key("entity", Str, "The text that names it."),
        key("feature", Str, "The sketch that holds the text."),
    ],
    FontMismatch => [
        key("font", Str, "The project font file's path."),
        key("recorded", Str, "The BLAKE3 its text recorded."),
        key("found", Str, "The BLAKE3 of the file as it is."),
        key("entity", Str, "The text that names it."),
        key("feature", Str, "The sketch that holds the text."),
    ],
    FontUnsupported => [
        key("font", Str, "The font: a bundled ID or a project file's path."),
        key("reason", Str, "Why, as a word agents branch on (`collection`, `cff2`, `no_outlines`, `no_cap_height`, `unreadable`)."),
        key("entity", Str, "The text that names it."),
        key("feature", Str, "The sketch that holds the text."),
    ],
    GlyphMissing => [
        key("font", Str, "The font: a bundled ID or a project file's path."),
        key("chars", Arr, "The characters it has no glyph for, in order of first use."),
        key("entity", Str, "The text at fault."),
        key("feature", Str, "The sketch that holds the text."),
    ],
    TextIslands => [
        key("part", Str, "The part."),
        key("feature", Str, "The cut."),
        key("target", Str, "The solid it cut."),
        key("entities", Arr, "The text entities in its profile."),
        key("lumps_before", Num, "The target's lumps before the cut."),
        key("lumps_after", Num, "Its lumps after it."),
    ],
}

/// Words written their own way in titles.
const WORDS: &[(&str, &str)] = &[
    ("json", "JSON"),
    ("id", "ID"),
    ("ids", "IDs"),
    ("bom", "BOM"),
    ("aml", "AML"),
    ("pdm", "PDM"),
    ("odb", "ODB++"),
    ("kicad", "KiCad"),
    ("eda", "EDA"),
    ("eco", "ECO"),
    ("step", "STEP"),
    ("git", "Git"),
    ("github", "GitHub"),
    ("erc", "ERC"),
    ("drc", "DRC"),
    ("nc", "No-connect"),
    ("refdes", "Reference designator"),
    ("demorgan", "De Morgan"),
    ("io", "I/O"),
];

/// Titles that read better than their codes' words.
const TITLES: &[(Code, &str)] = &[
    (Code::Io, "Couldn't read or write a file"),
    (Code::Usage, "Bad arguments"),
    (Code::Daemon, "The daemon didn't answer"),
    (Code::Internal, "Internal error"),
    (Code::NotFound, "Not found"),
    (Code::Conflict, "Changed since you read it"),
    (Code::NotAGitRepo, "Not a Git repository"),
    (Code::NothingToUndo, "Nothing to undo"),
    (Code::UndoConflict, "Can't undo: the files changed since"),
    (Code::Cancelled, "Cancelled"),
    (Code::CheckFailed, "Check failed"),
    (Code::RebuildFailed, "Rebuild failed"),
    (Code::BlendFailed, "Fillet or chamfer failed"),
    (Code::BooleanFailed, "Boolean failed"),
    (Code::ReferenceUnresolved, "A reference no longer resolves"),
    (Code::ReferenceForward, "A reference to a later feature"),
    (Code::ReferenceBody, "A reference import can't be changed"),
    (
        Code::ReferenceNotSolid,
        "An open reference import has no mass",
    ),
    (Code::FormatTooNew, "Written by a newer ryucad"),
    (Code::AppNotInstalled, "The app isn't installed"),
    (Code::AppFailed, "The app didn't open its window"),
    (Code::CopperAntenna, "Track end touching nothing"),
    (Code::CopperAcuteAngle, "Acute copper angle"),
    (Code::CopperSliver, "Copper sliver"),
    (Code::DrcLayerPair, "Via span outside the layer pairs"),
    (Code::DrcNeck, "Track neck past its rule"),
    (Code::RouteLayer, "Track off its routing layers"),
    (Code::DrcViaStyle, "Via of no allowed style"),
    (Code::RouteViaCount, "Net over its via count"),
    (
        Code::RouteViaMatch,
        "Matched nets with different via counts",
    ),
    (Code::RouteCorner, "Track corner off its style"),
    (Code::RouteTopology, "Net off its topology"),
    (Code::RouteStub, "Stub off its chain too long"),
    (Code::RouteExposed, "Net too long on the outer layers"),
    (Code::RouteParallel, "Nets side by side too long"),
    (Code::ViaStub, "Via stub too long"),
    (Code::DrcDelay, "Net delay out of its bounds"),
    (Code::DrcPairPhase, "Pair out of phase"),
    (Code::DrcCreepage, "Creepage too short"),
    (Code::DrcLayerClearance, "Layers' copper too near"),
    (Code::TestpointStyle, "Test point off its style"),
    (Code::TestpointMissing, "Net without its test point"),
    (Code::TestpointExtra, "Net over its test points"),
    (Code::SiOvershoot, "Far end overshoots"),
    (Code::SiUndershoot, "Far end rings back"),
    (Code::SiSignalTop, "Far end's top too low"),
    (Code::SiSignalBase, "Far end's base too high"),
    (Code::SiFlightTime, "Flight time too long"),
    (Code::SiSlope, "Far end's edge too slow"),
    (Code::SmdToCorner, "Pad exit shorter than its straight run"),
    (Code::SmdNeck, "Track wider than its pad allows"),
    (Code::SmdEntry, "Track entering a pad where it shouldn't"),
    (Code::SmdToPlane, "Pad far from its plane's via"),
    (Code::PcbDecapFar, "Decoupling capacitor far from its pin"),
    (Code::PcbIdiomApart, "Idiom part far from its pin"),
    (Code::PcbRotationMixed, "Row turned unevenly"),
    (Code::PcbPin1Inconsistent, "Pin 1 turned unlike its kind"),
    (Code::PcbOffGrid, "Part off the placement grid"),
    (Code::PcbOutOfLine, "Part out of its row's line"),
    (
        Code::PcbConnectorInward,
        "Connector not at the edge facing out",
    ),
    (Code::PcbCrowded, "Crowded cell"),
    (Code::PcbAccessBlocked, "Access keepout crowded"),
    (Code::PcbDetour, "Connection detours"),
    (Code::PcbBends, "Track run bends too often"),
    (Code::PcbJog, "Track jogs"),
    (Code::PcbRightAngle, "Track turns a right angle"),
    (Code::PcbOffaxisEntry, "Track enters a pad off-axis"),
    (Code::PcbViaNearPad, "Via near its net's pad"),
    (Code::PcbUnderPart, "Track under a part"),
    (Code::PcbViasPerNet, "Net with many vias"),
    (Code::PcbSplitCrossing, "Track crosses a split"),
    (Code::PcbUnreferenced, "Track without a reference"),
    (Code::PcbWidthForCurrent, "Track narrow for its current"),
    (Code::PcbPlaneFragmented, "Plane in pieces"),
    (Code::PcbSwissCheese, "Plane full of holes"),
    (Code::PcbCopperImbalance, "Copper unbalanced"),
    (Code::PcbStitchingSparse, "Sparse stitching"),
    (Code::PcbDesignatorFar, "Designator far from its part"),
    (Code::PcbDesignatorStyle, "Designator size unlike the rest"),
    (Code::PcbPolarityMarkMissing, "Polarity mark missing"),
    (Code::PcbBoardTextMissing, "Board text missing"),
];

/// A short title for `code`: its own from [`TITLES`], else its words
/// (`unit_mismatch` is `Unit mismatch`), names written as they are
/// (`invalid_json` is `Invalid JSON`).
pub fn title(code: Code) -> String {
    if let Some((_, t)) = TITLES.iter().find(|(c, _)| *c == code) {
        return (*t).to_owned();
    }
    let name = serde_json::to_value(code)
        .ok()
        .and_then(|v| v.as_str().map(str::to_owned))
        .unwrap_or_default();
    let words: Vec<String> = name
        .split('_')
        .map(|w| match WORDS.iter().find(|(from, _)| *from == w) {
            Some((_, to)) => (*to).to_owned(),
            None => w.to_owned(),
        })
        .collect();
    let mut s = words.join(" ");
    if let Some(first) = s.get(..1) {
        s = first.to_uppercase() + &s[1..];
    }
    s
}

/// `code` as agents see it: `not_found`.
pub fn name(code: Code) -> String {
    serde_json::to_value(code)
        .ok()
        .and_then(|v| v.as_str().map(str::to_owned))
        .unwrap_or_default()
}

/// The key `name` that `code` declares, common keys included; `None` when
/// `code` is undeclared or doesn't declare it.
pub fn find(code: Code, name: &str) -> Option<&'static Key> {
    keys(code)?.iter().chain(COMMON).find(|k| k.name == name)
}

/// The declared key that `name` is an older spelling of, in `code`.
pub fn alias_of(code: Code, name: &str) -> Option<&'static str> {
    find(code, name)?.alias_of
}

/// The kind of `key`'s values in `code`: an alias's is its declared key's.
pub fn kind(code: Code, key: &Key) -> Kind {
    match key.alias_of {
        Some(of) => find(code, of).map_or(Kind::Any, |k| k.kind),
        None => key.kind,
    }
}

/// What a key's words are: an alias says what it is beside.
pub fn about(key: &Key) -> String {
    match key.alias_of {
        Some(of) => format!("An older spelling of `{of}`, carried beside it."),
        None => key.about.to_owned(),
    }
}

/// One way an error's details break its code's declaration.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Problem {
    /// The key, empty when the details aren't an object.
    pub key: String,
    /// The kind of value it holds.
    pub got: Kind,
    /// The kind declared, `None` when the key isn't declared.
    pub declared: Option<Kind>,
}

impl fmt::Display for Problem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let got = self.got.name();
        match self.declared {
            _ if self.key.is_empty() => write!(f, "details are {got}, not an object"),
            None => write!(f, "`{}` ({got}) isn't declared", self.key),
            Some(k) => write!(f, "`{}` is {got}, declared {}", self.key, k.name()),
        }
    }
}

/// How `details` break `code`'s declaration: a key it doesn't declare, or
/// a value of another kind. Nothing for an undeclared code, and missing
/// keys are never a problem (one code is raised from many places).
pub fn problems(code: Code, details: &Value) -> Vec<Problem> {
    if keys(code).is_none() {
        return Vec::new();
    }
    let map = match details {
        Value::Null => return Vec::new(),
        Value::Object(m) => m,
        other => {
            return vec![Problem {
                key: String::new(),
                got: Kind::of(other),
                declared: Some(Kind::Obj),
            }];
        }
    };
    map.iter()
        .filter_map(|(k, v)| problem(code, k, v))
        .collect()
}

/// How key `k` holding `v` breaks the declared `code`'s declaration.
fn problem(code: Code, k: &str, v: &Value) -> Option<Problem> {
    let declared = match find(code, k) {
        None => None,
        Some(key) => {
            let want = kind(code, key);
            if want.admits(v) {
                return None;
            }
            Some(want)
        }
    };
    Some(Problem {
        key: k.to_owned(),
        got: Kind::of(v),
        declared,
    })
}

/// Set to a file, the check appends what it finds there (one
/// `code<TAB>key<TAB>kind<TAB>declared` line a problem) instead of
/// panicking: the record run of plan 33.E, and of whoever declares the
/// next codes.
pub const RECORD: &str = "RYU_DETAILS_RECORD";

/// Checks `e` against its code's declaration as it leaves a product. A
/// debug build panics on a key the code doesn't declare or a value of
/// another kind (see [`RECORD`]); a release build does nothing.
pub fn check(e: &super::Error) {
    check_value(e.code, &e.details);
}

/// [`check`] for a refusal whose details are already JSON text
/// (`ryu_session::rpc::Raw::Error`: a failed rebuild's report).
pub fn check_raw(code: Code, details: &str) {
    if !cfg!(debug_assertions) || keys(code).is_none() || details == "null" {
        return;
    }
    let v: Value = serde_json::from_str(details)
        .unwrap_or_else(|e| panic!("error `{}`: its details aren't JSON: {e}", name(code)));
    check_value(code, &v);
}

/// Checks one key as [`super::Error::with`] adds it (#2848): a debug build
/// panics where the error is made, so a test needn't bring it all the way
/// to an answer. A release build does nothing, nor does a fuzz build, whose
/// debug assertions are on: fuzzing looks for other faults, and its
/// targets call [`check`] on what they answer.
#[cfg_attr(debug_assertions, track_caller)]
pub fn check_key(code: Code, key: &str, value: &Value) {
    if !cfg!(debug_assertions) || cfg!(fuzzing) || keys(code).is_none() {
        return;
    }
    if let Some(p) = problem(code, key, value) {
        report(code, &[p]);
    }
}

#[cfg_attr(debug_assertions, track_caller)]
fn check_value(code: Code, details: &Value) {
    if !cfg!(debug_assertions) {
        return;
    }
    let found = problems(code, details);
    if !found.is_empty() {
        report(code, &found);
    }
}

/// Records `found` under [`RECORD`], else panics naming each.
#[cfg_attr(debug_assertions, track_caller)]
fn report(code: Code, found: &[Problem]) {
    if let Some(file) = std::env::var_os(RECORD) {
        record(std::path::Path::new(&file), code, found);
        return;
    }
    let list: Vec<String> = found.iter().map(ToString::to_string).collect();
    panic!(
        "error `{}`: {}; declare it in crates/ryu-doc/src/error/details.rs or fix the call (design 698, #771)",
        name(code),
        list.join("; ")
    );
}

/// Appends `found` to `file`, in one write so parallel tests' lines don't
/// interleave.
fn record(file: &std::path::Path, code: Code, found: &[Problem]) {
    use std::io::Write;
    let code = name(code);
    let mut text = String::new();
    for p in found {
        let declared = p.declared.map_or("-", Kind::name);
        text.push_str(&format!(
            "{code}\t{}\t{}\t{declared}\n",
            p.key,
            p.got.name()
        ));
    }
    let mut f = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(file)
        .unwrap_or_else(|e| panic!("{RECORD}={}: {e}", file.display()));
    let _ = f.write_all(text.as_bytes());
}

fn key_json(code: Option<Code>, k: &Key) -> Value {
    let kind = code.map_or(k.kind, |c| kind(c, k));
    let mut v = serde_json::json!({"name": k.name, "kind": kind.name(), "about": about(k)});
    if let Some(of) = k.alias_of {
        v["alias_of"] = serde_json::json!(of);
    }
    v
}

/// One code as `errors` lists it.
fn code_json(code: Code) -> Value {
    let keys: Vec<Value> = keys(code)
        .unwrap_or_default()
        .iter()
        .map(|k| key_json(Some(code), k))
        .collect();
    serde_json::json!({
        "code": name(code),
        "exit": code.exit_code(),
        "title": title(code),
        "declared": code.keys().is_some(),
        "keys": keys,
    })
}

/// What `ryucad errors`, `ryueda errors` and `ryudfm errors` answer:
/// `{codes: [{code, exit, title, declared, keys}], common: [key]}`, every
/// code in `Code::ALL`'s order or just `code`. In process, from this
/// table: no project, daemon or protocol.
pub fn listing(code: Option<&str>) -> super::Result<Value> {
    let codes: Vec<Code> = match code {
        None => Code::ALL.to_vec(),
        Some(text) => {
            let c = serde_json::from_value(serde_json::json!(text)).map_err(|_| {
                super::Error::new(
                    Code::InvalidParam,
                    format!("no error code {text:?}: `errors` alone lists them"),
                )
                .with("param", "code")
                .with("value", text)
            })?;
            vec![c]
        }
    };
    let common: Vec<Value> = COMMON.iter().map(|k| key_json(None, k)).collect();
    Ok(serde_json::json!({
        "codes": codes.into_iter().map(code_json).collect::<Vec<_>>(),
        "common": common,
    }))
}

/// The table as `tests/golden/details.txt` holds it: the common keys, then
/// each declared code in `Code::ALL`'s order with its exit code and title,
/// and its keys one a line (`name kind about`).
pub fn golden() -> String {
    let mut out = String::from("common\n");
    for k in COMMON {
        out.push_str(&format!("  {} {} {}\n", k.name, k.kind.name(), about(k)));
    }
    for &code in Code::ALL {
        let Some(own) = keys(code) else { continue };
        out.push_str(&format!(
            "\n{} exit {} \"{}\"\n",
            name(code),
            code.exit_code(),
            title(code)
        ));
        for k in own {
            out.push_str(&format!(
                "  {} {} {}\n",
                k.name,
                kind(code, k).name(),
                about(k)
            ));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_wire_fault_declares_what_it_wanted() {
        assert_eq!(alias_of(Code::InvalidDocument, "expected"), Some("wanted"));
        let keys: Vec<&str> = keys(Code::InvalidDocument)
            .unwrap()
            .iter()
            .map(|k| k.name)
            .collect();
        assert!(
            keys.contains(&"wanted") && keys.contains(&"known"),
            "{keys:?}"
        );
        // `method` is common: a batch's op and a wire request's params alike.
        assert!(find(Code::InvalidDocument, "method").is_some());
    }

    #[test]
    fn each_kind_admits_its_values() {
        let values = [
            json!("a"),
            json!(1.5),
            json!(true),
            json!([1]),
            json!({"a": 1}),
        ];
        let kinds = [Kind::Str, Kind::Num, Kind::Bool, Kind::Arr, Kind::Obj];
        for (i, k) in kinds.iter().enumerate() {
            for (j, v) in values.iter().enumerate() {
                assert_eq!(k.admits(v), i == j, "{k:?} {v}");
            }
            assert!(k.admits(&Value::Null), "null is every kind");
            assert_eq!(Kind::of(&values[i]), *k);
        }
        assert!(values.iter().all(|v| Kind::Any.admits(v)));
    }

    #[test]
    fn problems_name_undeclared_keys_and_wrong_kinds() {
        let d = json!({"part": "p", "label": 3, "colour": "red", "hint": "x", "op": 1});
        let mut found: Vec<String> = problems(Code::LabelNotFound, &d)
            .iter()
            .map(ToString::to_string)
            .collect();
        found.sort();
        assert_eq!(
            found,
            [
                "`colour` (str) isn't declared",
                "`label` is num, declared str"
            ]
        );
        assert!(problems(Code::LabelNotFound, &json!({"label": null})).is_empty());
    }

    /// An unreadable design file's error names the design it is (ryueda's
    /// `netlist::design_root`, 21.B): the eda fuzz target's crash in
    /// fuzz.yml run 50252032024 (#1499), fixed in ryueda 16.B.
    #[test]
    fn an_unreadable_designs_error_may_name_it() {
        let d = json!({"design": "d", "entity": "designs/d.json"});
        assert!(problems(Code::InvalidDocument, &d).is_empty());
    }

    #[test]
    fn undeclared_codes_and_absent_details_have_no_problems() {
        assert!(problems(Code::Conflict, &json!({"anything": 1})).is_empty());
        assert!(problems(Code::LabelNotFound, &Value::Null).is_empty());
        assert_eq!(
            problems(Code::LabelNotFound, &json!("text"))[0].to_string(),
            "details are str, not an object"
        );
    }

    /// The table's own rules: no code declared twice, no key twice in a
    /// code or beside a common key, every alias resolving to a declared
    /// key that isn't itself an alias, and every declared key explained.
    #[test]
    fn the_table_is_well_formed() {
        let mut seen = std::collections::HashSet::new();
        for &code in DECLARED {
            assert!(seen.insert(code), "{code:?} declared twice");
            let own = keys(code).expect("declared");
            let mut names = std::collections::HashSet::new();
            for k in own {
                assert!(names.insert(k.name), "{code:?}: `{}` twice", k.name);
                // A common key declared again refines it: the same kind.
                if let Some(c) = COMMON.iter().find(|c| c.name == k.name) {
                    assert!(
                        k.alias_of.is_none()
                            && c.alias_of.is_none()
                            && (k.kind == c.kind || c.kind == Kind::Any),
                        "{code:?}: `{}` refines the common key as another kind",
                        k.name
                    );
                }
            }
            let mut common = std::collections::HashSet::new();
            for k in COMMON {
                assert!(common.insert(k.name), "common: `{}` twice", k.name);
            }
            for k in own.iter().chain(COMMON) {
                match k.alias_of {
                    Some(of) => {
                        let target = find(code, of)
                            .unwrap_or_else(|| panic!("{code:?}: `{}` aliases nothing", k.name));
                        assert!(
                            target.alias_of.is_none(),
                            "{code:?}: `{}` aliases an alias",
                            k.name
                        );
                    }
                    None => assert!(!k.about.is_empty(), "{code:?}: `{}` unexplained", k.name),
                }
            }
        }
    }

    use crate::error::Error;

    #[test]
    fn a_declared_error_passes_and_undeclared_codes_are_not_read() {
        check(
            &Error::new(Code::LabelNotFound, "x")
                .with("part", "p")
                .with("hint", "h"),
        );
        check_raw(Code::LabelNotFound, r#"{"part":"p","commit":"abc"}"#);
        check_raw(Code::LabelNotFound, "null");
        check_raw(
            Code::Conflict,
            "not even JSON: an undeclared code isn't read",
        );
    }

    /// In a debug build an undeclared key panics, naming the code, the key
    /// and where to declare it. (Not under the record switch, which writes
    /// instead.)
    #[test]
    fn check_panics_in_debug_builds() {
        if !cfg!(debug_assertions) || std::env::var_os(RECORD).is_some() {
            return;
        }
        // Set whole, past `with`, which would refuse it first.
        let mut e = Error::new(Code::LabelNotFound, "x");
        e.details = json!({"colour": "red"});
        let panic = std::panic::catch_unwind(|| check(&e)).unwrap_err();
        let text = panic.downcast_ref::<String>().expect("a formatted panic");
        assert!(
            text.contains("error `label_not_found`: `colour` (str) isn't declared")
                && text.contains("crates/ryu-doc/src/error/details.rs"),
            "{text}"
        );
        let raw = std::panic::catch_unwind(|| check_raw(Code::LabelNotFound, r#"{"label":1}"#));
        assert!(raw.is_err(), "a raw refusal is checked too");
    }

    /// `with` checks each key as it is added (#2848), its value's kind too;
    /// an undeclared code isn't read.
    #[test]
    fn with_checks_the_key_it_adds() {
        if !cfg!(debug_assertions) || std::env::var_os(RECORD).is_some() {
            return;
        }
        let add = |code: Code, key: &'static str, v: Value| {
            std::panic::catch_unwind(move || Error::new(code, "x").with(key, v))
                .map_err(|p| p.downcast_ref::<String>().expect("formatted").clone())
        };
        let text = add(Code::LabelNotFound, KEY, json!("red")).unwrap_err();
        assert!(
            text.contains("error `label_not_found`: `colour` (str) isn't declared"),
            "{text}"
        );
        assert!(add(Code::LabelNotFound, "label", json!(1)).is_err());
        assert!(add(Code::LabelNotFound, "label", json!("v1")).is_ok());
        assert!(add(Code::LabelNotFound, "label", Value::Null).is_ok());
        assert!(
            Code::Conflict.keys().is_none(),
            "pick another undeclared code"
        );
        assert!(add(Code::Conflict, KEY, json!("red")).is_ok());
    }

    /// A key no code declares.
    const KEY: &str = "colour";

    #[test]
    fn the_record_switch_appends_one_line_a_problem() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("found.txt");
        let found = problems(Code::LabelNotFound, &json!({"colour": "red", "label": 1}));
        record(&file, Code::LabelNotFound, &found);
        record(&file, Code::LabelNotFound, &found);
        let once = "label_not_found\tcolour\tstr\t-\nlabel_not_found\tlabel\tnum\tstr\n";
        assert_eq!(std::fs::read_to_string(&file).unwrap(), once.repeat(2));
    }

    /// The codes design 698 declares, and the codes added since it.
    #[test]
    fn the_most_used_codes_are_declared() {
        for c in [
            Code::InvalidParam,
            Code::NotFound,
            Code::InvalidDocument,
            Code::ReferenceWrongKind,
            Code::DuplicateId,
            Code::Internal,
            Code::DependencyFailed,
            Code::RebuildFailed,
            Code::InvalidExtent,
            Code::DependencyProjectMismatch,
            Code::PropertyInvalid,
            Code::ProfileInvalid,
            Code::WrongPartKind,
            Code::OperationNoEffect,
            Code::LabelNotFound,
            Code::DrcFailed,
            Code::ItemNotFound,
            Code::ItemClassUnknown,
            Code::PartNumberUnschemed,
            Code::PartNumberDuplicateElsewhere,
            Code::ItemLinkDuplicate,
            Code::ItemLinkUnresolved,
            Code::ItemNumberMismatch,
            Code::ItemPcbaMismatch,
            Code::BomUnlinked,
            Code::BomLineTwice,
            Code::BomUnread,
            Code::BomUncounted,
            Code::BomCycle,
            Code::BoardStackupInvalid,
            Code::BoardLayerNotFound,
            Code::BoardReferenceNotFound,
            Code::SwapNotPlaced,
            Code::SiteNone,
            Code::FanoutNone,
            Code::BoardEdgeCutOutside,
            Code::McadStale,
            Code::ModelProjectMissing,
            Code::AppFailed,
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
            Code::PartsFootprintAmbiguous,
            Code::PartsPackageUnmapped,
            Code::SymbolPinsInvalid,
            Code::KicadLibraryMissing,
            Code::DrcKeepoutHeight,
            Code::KeepoutHeightUnknown,
            Code::DrcViaSpan,
            Code::DrcConnectOffCentre,
            Code::DrcHoleClearance,
            Code::DrcSameNetSpacing,
            Code::SilkRefOverlap,
            Code::DrcMaskSliver,
            Code::DrcMaskOnPad,
            Code::DrcPasteForbidden,
            Code::DrcPasteOffPad,
            Code::SilkOverPad,
            Code::SilkOverVia,
            Code::SilkOverlap,
            Code::SilkTextSmall,
            Code::DesignatorUnreadable,
            Code::DesignatorUnderPart,
            Code::ImportConflict,
            Code::ImportMissing,
            Code::ImportAmlIncomplete,
            Code::ImportMappingInvalid,
            Code::ItemHistoryLabelForeign,
            Code::PartNumberTaken,
            Code::LedgerUnavailable,
            Code::DocumentNotUploaded,
            Code::DriveNotConnected,
            Code::DriveFileUnavailable,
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
            Code::RequestTemplateDiffers,
            Code::CopperDangling,
            Code::NetAmbiguous,
            Code::NoteTooLong,
            Code::TitleBlockPropertyUnset,
            Code::ReleaseBranchMissing,
            Code::ImportFootprintKept,
        ] {
            assert!(keys(c).is_some(), "{c:?}");
        }
        // The synonyms: the older spelling declared beside the declared one.
        assert_eq!(alias_of(Code::InvalidParam, "field"), Some("param"));
        assert_eq!(alias_of(Code::InvalidParam, "parameter"), Some("param"));
        assert_eq!(alias_of(Code::NotFound, "ref"), Some("reference"));
        assert_eq!(alias_of(Code::Internal, "file"), Some("path"));
        assert_eq!(alias_of(Code::InvalidParam, "expected"), Some("wanted"));
        assert_eq!(
            alias_of(Code::DependencyProjectMismatch, "found"),
            Some("got")
        );
        assert_eq!(
            kind(
                Code::InvalidParam,
                find(Code::InvalidParam, "field").unwrap()
            ),
            Kind::Str
        );
    }

    #[test]
    fn every_code_has_a_title() {
        assert!(Code::ALL.len() > 150, "{}", Code::ALL.len());
        for &c in Code::ALL {
            let t = title(c);
            assert!(!t.is_empty() && !t.contains('_'), "{c:?}: {t}");
            assert!(t.starts_with(char::is_uppercase), "{c:?}: {t}");
        }
        assert_eq!(title(Code::UnitMismatch), "Unit mismatch");
        assert_eq!(title(Code::InvalidJson), "Invalid JSON");
        assert_eq!(title(Code::OdbLayerUnreadable), "ODB++ layer unreadable");
        assert_eq!(title(Code::BomItemDuplicate), "BOM item duplicate");
        assert_eq!(title(Code::Cancelled), "Cancelled");
        assert_eq!(title(Code::BlendFailed), "Fillet or chamfer failed");
    }

    #[test]
    fn listing_names_every_code_or_one() {
        let all = listing(None).unwrap();
        assert_eq!(all["codes"].as_array().unwrap().len(), Code::ALL.len());
        assert_eq!(all["common"].as_array().unwrap().len(), COMMON.len());
        assert_eq!(
            all["common"][0],
            json!({"name": "hint", "kind": "str",
            "about": "What to do about it: a command to run or a sentence."})
        );
        let one = &listing(Some("label_not_found")).unwrap()["codes"];
        assert_eq!(one.as_array().unwrap().len(), 1);
        assert_eq!(
            (
                &one[0]["code"],
                &one[0]["exit"],
                &one[0]["title"],
                &one[0]["declared"]
            ),
            (
                &json!("label_not_found"),
                &json!(1),
                &json!("Label not found"),
                &json!(true)
            )
        );
        let usage = &listing(Some("usage")).unwrap()["codes"][0];
        assert_eq!(
            (&usage["exit"], &usage["declared"], &usage["keys"]),
            (&json!(2), &json!(false), &json!([]))
        );
        let keys = listing(Some("invalid_param")).unwrap()["codes"][0]["keys"].clone();
        let field = keys
            .as_array()
            .unwrap()
            .iter()
            .find(|k| k["name"] == "field")
            .unwrap();
        assert_eq!(
            (&field["kind"], &field["alias_of"]),
            (&json!("str"), &json!("param"))
        );
        let e = listing(Some("no_such_code")).unwrap_err();
        assert_eq!(
            (e.code, &e.details["param"]),
            (Code::InvalidParam, &json!("code"))
        );
    }
}
