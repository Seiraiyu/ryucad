//! Board documents (ryueda 20.D, design 1357): a board's fabrication
//! drawings, `boards/<b>/documents/<id>.json`. A document holds its sheets,
//! views and annotations by key, their places and options only. What
//! they show (the outline, holes, tables) is read from the board each
//! time, so a document never goes stale. Layout writes every place it
//! chooses back to the file, so the file is what gets drawn.
//!
//! Places are sheet nanometres from the sheet's lower left, y up; a
//! datum's origin is board nanometres. A note's or table's `at` is on the
//! sheet even when it names a view, which only maps a note's leader. Drawing is in sheet millimetres
//! through `ryu_draw`.

pub mod build;
pub mod cmd;
pub mod defaults;
pub mod dims;
pub mod layout;
pub mod lint;
pub(crate) mod lint_rules;
pub mod marks;
pub mod notes;
pub mod output;
pub mod parts;
pub mod refs;
pub mod resolve;
pub mod sheet;
pub mod tables;
pub mod title;
pub mod view;

use crate::error::Code;
use crate::fault::Fault;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::collections::BTreeMap;
use std::fmt;

/// The folder under a board, and the kind and format of its files.
pub const DOCUMENTS: &str = "documents";
pub const DOCUMENT_KIND: &str = "ryueda.board-document";
pub const FORMAT: u64 = 1;
/// The most decimals a document prints.
pub const MAX_PRECISION: u32 = 6;
/// Every key's letter: sheets, views, dimensions, notes, tables, datums.
pub const LETTERS: &str = "svdntg";

/// A member's key: its letter and a number from 1 (`s1`, `v2`, `d10`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Key {
    pub kind: char,
    pub number: u32,
}

impl Key {
    /// `text` as a key whose letter is one of `kinds`: a number from 1,
    /// with no leading zero.
    pub fn parse(text: &str, kinds: &str) -> Option<Key> {
        let mut c = text.chars();
        let kind = c.next()?;
        let rest = c.as_str();
        if !kinds.contains(kind)
            || rest.is_empty()
            || rest.starts_with('0')
            || !rest.bytes().all(|b| b.is_ascii_digit())
        {
            return None;
        }
        Some(Key {
            kind,
            number: rest.parse().ok()?,
        })
    }

    /// The next key of `kind` after every one `taken` holds.
    pub fn next(kind: char, taken: impl IntoIterator<Item = Key>) -> Key {
        let n = taken
            .into_iter()
            .filter(|k| k.kind == kind)
            .map(|k| k.number)
            .max()
            .unwrap_or(0);
        Key {
            kind,
            number: n + 1,
        }
    }
}

impl fmt::Display for Key {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "{}{}", self.kind, self.number)
    }
}

impl Serialize for Key {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for Key {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Key, D::Error> {
        let s = String::deserialize(d)?;
        Key::parse(&s, LETTERS)
            .ok_or_else(|| serde::de::Error::custom(format!("{s:?} isn't a key such as s1 or v1")))
    }
}

/// A scale, sheet to board: `1:2` draws a board millimetre as half a
/// sheet millimetre. Each side 1 to 1000.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Scale {
    pub sheet: u32,
    pub board: u32,
}

impl Scale {
    pub fn parse(text: &str) -> Option<Scale> {
        let (a, b) = text.split_once(':')?;
        let side = |t: &str| -> Option<u32> {
            if t.is_empty() || t.starts_with('0') || !t.bytes().all(|c| c.is_ascii_digit()) {
                return None;
            }
            t.parse().ok().filter(|n| (1..=1000).contains(n))
        };
        Some(Scale {
            sheet: side(a)?,
            board: side(b)?,
        })
    }

    /// Sheet millimetres per board millimetre.
    pub fn k(self) -> f64 {
        f64::from(self.sheet) / f64::from(self.board)
    }
}

impl fmt::Display for Scale {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "{}:{}", self.sheet, self.board)
    }
}

impl Serialize for Scale {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for Scale {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Scale, D::Error> {
        let s = String::deserialize(d)?;
        Scale::parse(&s).ok_or_else(|| {
            serde::de::Error::custom(format!("{s:?} isn't a scale such as 1:1 or 2:1"))
        })
    }
}

/// What a document is: it only chooses `create`'s defaults.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DocType {
    Fabrication,
    Assembly,
    Custom,
}

/// The drafting standard: ASME Y14 or ISO.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DocStandard {
    #[default]
    Asme,
    Iso,
}

impl DocStandard {
    pub fn draw(self) -> ryu_draw::Standard {
        match self {
            DocStandard::Asme => ryu_draw::Standard::Asme,
            DocStandard::Iso => ryu_draw::Standard::Iso,
        }
    }
}

/// The unit a document's values print in.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DocUnit {
    #[default]
    Mm,
    In,
}

impl DocUnit {
    /// Nanometres per unit.
    pub fn nm(self) -> f64 {
        match self {
            DocUnit::Mm => 1e6,
            DocUnit::In => 25.4e6,
        }
    }

    pub fn default_precision(self) -> u32 {
        match self {
            DocUnit::Mm => 2,
            DocUnit::In => 3,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DocOrientation {
    #[default]
    Landscape,
    Portrait,
}

impl DocOrientation {
    pub fn draw(self) -> ryu_draw::paper::Orientation {
        match self {
            DocOrientation::Landscape => ryu_draw::paper::Orientation::Landscape,
            DocOrientation::Portrait => ryu_draw::paper::Orientation::Portrait,
        }
    }
}

fn is_default<T: Default + PartialEq>(t: &T) -> bool {
    *t == T::default()
}

/// One sheet: its paper (`ansi_b`, `iso_a3`, … as `ryu_draw::paper`
/// names them), its orientation and a scale its views share.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Sheet {
    pub size: String,
    #[serde(default, skip_serializing_if = "is_default")]
    pub orientation: DocOrientation,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scale: Option<Scale>,
}

impl Sheet {
    /// Its paper size; `judge` refuses a file whose size doesn't parse.
    pub fn paper(&self) -> ryu_draw::paper::Size {
        ryu_draw::paper::Size::parse(&self.size).unwrap_or(ryu_draw::paper::Size::AnsiB)
    }
}

/// Which side a view shows: the bottom is drawn as seen from below,
/// mirrored, and says so in its caption.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Side {
    #[default]
    Top,
    Bottom,
}

/// What a board view draws.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Content {
    /// The outline, cutouts, slots, and every drilled hole by its mark.
    Fabrication,
    /// The outline and each part on the view's side: its fab outline (its
    /// courtyard without one), designator, value, pin 1 and polarity
    /// marks, DNP parts crossed (20.E).
    Assembly,
    /// The named layers' shapes, as `board render` draws them, in line
    /// form (`outline` for the board's edges, `drill` for its holes).
    Layers(Vec<String>),
}

/// The classes an assembly view may hide or show.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Class {
    Outlines,
    Designators,
    Values,
    Pin1,
    Polarity,
    Dnp,
}

/// A view's class switches: unset is the content's default.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Show {
    pub outlines: Option<bool>,
    pub designators: Option<bool>,
    pub values: Option<bool>,
    pub pin1: Option<bool>,
    pub polarity: Option<bool>,
    pub dnp: Option<bool>,
}

impl Show {
    pub fn get(&self, c: Class) -> Option<bool> {
        match c {
            Class::Outlines => self.outlines,
            Class::Designators => self.designators,
            Class::Values => self.values,
            Class::Pin1 => self.pin1,
            Class::Polarity => self.polarity,
            Class::Dnp => self.dnp,
        }
    }

    /// The switches written, by their names in the file.
    pub fn written(&self) -> Vec<&'static str> {
        [
            ("outlines", self.outlines),
            ("designators", self.designators),
            ("values", self.values),
            ("pin1", self.pin1),
            ("polarity", self.polarity),
            ("dnp", self.dnp),
        ]
        .into_iter()
        .filter_map(|(n, v)| v.map(|_| n))
        .collect()
    }
}

/// A view of the board on a sheet: its centre (`at`) and scale, written
/// by layout when the file has none.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct View {
    pub sheet: Key,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<[i64; 2]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scale: Option<Scale>,
    #[serde(default, skip_serializing_if = "is_default")]
    pub side: Side,
    pub content: Content,
    /// An assembly view's class switches (20.E): unset is the default,
    /// every class shown but values.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outlines: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub designators: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub values: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pin1: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub polarity: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dnp: Option<bool>,
}

impl View {
    /// A view of `content` on `sheet` from `side`, placed by layout.
    pub fn new(sheet: Key, side: Side, content: Content) -> View {
        View {
            sheet,
            at: None,
            scale: None,
            side,
            content,
            outlines: None,
            designators: None,
            values: None,
            pin1: None,
            polarity: None,
            dnp: None,
        }
    }

    /// Its switches as one value.
    pub fn show(&self) -> Show {
        Show {
            outlines: self.outlines,
            designators: self.designators,
            values: self.values,
            pin1: self.pin1,
            polarity: self.polarity,
            dnp: self.dnp,
        }
    }

    /// Whether the view draws `c`: its switch, else the content's default
    /// (everything but values).
    pub fn shows(&self, c: Class) -> bool {
        self.show().get(c).unwrap_or(!matches!(c, Class::Values))
    }
}

/// An annotation's type; its key's letter follows from it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AnnType {
    Linear,
    Ordinate,
    Radius,
    Diameter,
    Note,
    Table,
    Datum,
}

impl AnnType {
    pub fn letter(self) -> char {
        match self {
            AnnType::Linear | AnnType::Ordinate | AnnType::Radius | AnnType::Diameter => 'd',
            AnnType::Note => 'n',
            AnnType::Table => 't',
            AnnType::Datum => 'g',
        }
    }
}

/// Which way a linear dimension or an ordinate measures.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Along {
    Horizontal,
    Vertical,
    Aligned,
}

/// The outline's overall extent a dimension measures.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Axis {
    X,
    Y,
}

/// A derived table.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TableKind {
    Drill,
    Stackup,
    Impedance,
    Layers,
    /// The board's BOM lines, DNP marked (20.E).
    Bom,
    /// The parts left off (20.E).
    Dnp,
}

impl TableKind {
    pub fn title(self) -> &'static str {
        match self {
            TableKind::Drill => "DRILL TABLE",
            TableKind::Stackup => "STACKUP",
            TableKind::Impedance => "CONTROLLED IMPEDANCE",
            TableKind::Layers => "FABRICATION FILES",
            TableKind::Bom => "BILL OF MATERIALS",
            TableKind::Dnp => "DO NOT POPULATE",
        }
    }
}

/// An annotation, on a view (`view`, its `at` from the view's centre) or
/// a sheet (`sheet`, its `at` from the sheet's corner). One flat record:
/// `judge` says which fields each type takes.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Annotation {
    #[serde(rename = "type")]
    pub kind: AnnType,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub view: Option<Key>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sheet: Option<Key>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<[i64; 2]>,
    /// A dimension's line from its feet, sheet nanometres, signed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub offset: Option<i64>,
    /// A linear dimension's ends.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub a: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub b: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub extent: Option<Axis>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub along: Option<Along>,
    /// An ordinate's datum; the board's origin when left out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub datum: Option<Key>,
    /// What an ordinate, radius or diameter measures.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub of: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    /// A built-in note (`fab-notes`) in place of `text`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub template: Option<String>,
    /// A note's leader, to an entity.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub leader: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub table: Option<TableKind>,
    /// A datum's place on the board, board nanometres; the origin when
    /// left out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub origin: Option<[i64; 2]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub precision: Option<u32>,
    /// A dimension's tolerance (ryueda 20.F).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tolerance: Option<DimTolerance>,
}

/// A dimension's tolerance, board nanometres: `{"symmetric": t}` (±t),
/// `{"deviation": [upper, lower]}` (stacked after the value), `"basic"`
/// (boxed) or `"reference"` (in parentheses).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DimTolerance {
    Symmetric(i64),
    Deviation([i64; 2]),
    Basic,
    Reference,
}

impl Annotation {
    /// An annotation of `kind` with every other field empty.
    pub fn of(kind: AnnType) -> Annotation {
        Annotation {
            kind,
            view: None,
            sheet: None,
            at: None,
            offset: None,
            a: None,
            b: None,
            extent: None,
            along: None,
            datum: None,
            of: None,
            text: None,
            template: None,
            leader: None,
            table: None,
            origin: None,
            precision: None,
            tolerance: None,
        }
    }
}

/// A board document.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Document {
    pub name: String,
    #[serde(rename = "type")]
    pub kind: DocType,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub standard: Option<DocStandard>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unit: Option<DocUnit>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub precision: Option<u32>,
    /// Free text for the title block and notes' `{field}`s.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub fields: BTreeMap<String, String>,
    pub sheets: BTreeMap<Key, Sheet>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub views: BTreeMap<Key, View>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub annotations: BTreeMap<Key, Annotation>,
}

impl Document {
    pub fn unit(&self) -> DocUnit {
        self.unit.unwrap_or_default()
    }

    pub fn precision(&self) -> u32 {
        self.precision
            .unwrap_or_else(|| self.unit().default_precision())
    }

    /// The standard: the document's, else `project`'s.
    pub fn standard(&self, project: DocStandard) -> DocStandard {
        self.standard.unwrap_or(project)
    }

    /// The sheet an annotation is on: its own, or its view's.
    pub fn sheet_of(&self, a: &Annotation) -> Option<Key> {
        a.sheet
            .or_else(|| a.view.and_then(|v| self.views.get(&v)).map(|v| v.sheet))
    }
}

/// The project's drawing standard: its style's, else its organisation
/// style's, else ASME.
pub fn project_standard(p: &crate::project::Project) -> DocStandard {
    let own = p.style.item.as_ref().ok().and_then(|s| s.drawing_standard);
    let org = p
        .org_style
        .as_ref()
        .and_then(|o| o.style.item.as_ref().ok())
        .and_then(|s| s.drawing_standard);
    own.or(org).unwrap_or_default()
}

/// A board's document by ID, or `board_document_not_found`.
pub fn find<'a>(
    b: &'a crate::board::load::BoardFiles,
    text: &str,
) -> crate::error::Result<(crate::id::Id, &'a Document)> {
    let not_found = || {
        crate::error::Error::new(
            Code::BoardDocumentNotFound,
            format!("board {} has no document {text}", b.id),
        )
        .with("board", b.id.as_str())
        .with("document", text)
        .with(
            "documents",
            b.documents
                .keys()
                .map(ToString::to_string)
                .collect::<Vec<_>>(),
        )
    };
    let id = crate::id::Id::parse(text, "document").map_err(|_| not_found())?;
    match b.documents.get(&id) {
        None => Err(not_found()),
        Some(l) => match &l.item {
            Ok(d) => Ok((id, d)),
            Err(e) => Err(e.clone()),
        },
    }
}

/// A document's faults, beyond what serde refuses: keys of the right
/// letter, sheets and views that exist, each type's fields, references
/// that parse, field names, precision.
pub fn judge(d: &Document) -> Vec<Fault> {
    let mut out = Vec::new();
    if d.precision.is_some_and(|p| p > MAX_PRECISION) {
        out.push(bad(
            "/precision",
            format!("a precision is 0 to {MAX_PRECISION}"),
        ));
    }
    for k in d.fields.keys() {
        let ok = k.len() <= 63
            && k.bytes()
                .next()
                .is_some_and(|c| c.is_ascii_lowercase() || c == b'_')
            && k.bytes()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'_');
        if !ok {
            out.push(bad(
                &format!("/fields/{k}"),
                "a field's name is [a-z_][a-z0-9_]*",
            ));
        }
    }
    if d.sheets.is_empty() {
        out.push(bad("/sheets", "a document has a sheet at least"));
    }
    for (k, s) in &d.sheets {
        if k.kind != 's' {
            out.push(bad(&format!("/sheets/{k}"), "a sheet's key is s<n>"));
        }
        if ryu_draw::paper::Size::parse(&s.size).is_none() {
            let names: Vec<&str> = ryu_draw::paper::SIZES.iter().map(|(n, _)| *n).collect();
            out.push(bad(
                &format!("/sheets/{k}/size"),
                format!("a sheet's size is one of {}", names.join(", ")),
            ));
        }
    }
    for (k, v) in &d.views {
        if k.kind != 'v' {
            out.push(bad(&format!("/views/{k}"), "a view's key is v<n>"));
        }
        if !d.sheets.contains_key(&v.sheet) {
            out.push(bad(
                &format!("/views/{k}/sheet"),
                format!("there is no sheet {}", v.sheet),
            ));
        }
        match &v.content {
            Content::Layers(l) if l.is_empty() => out.push(bad(
                &format!("/views/{k}/content/layers"),
                "a layers view names one layer or more",
            )),
            Content::Layers(l) => {
                for (i, name) in l.iter().enumerate() {
                    if !crate::board::render::layer_name_ok(name) {
                        out.push(bad(
                            &format!("/views/{k}/content/layers/{i}"),
                            format!("{name:?} isn't a board layer (copper.top, silk.bottom, fab.top, outline, drill, …)"),
                        ));
                    }
                }
            }
            Content::Fabrication | Content::Assembly => {}
        }
        if !matches!(v.content, Content::Assembly) {
            for s in v.show().written() {
                out.push(bad(
                    &format!("/views/{k}/{s}"),
                    format!("{s} applies to an assembly view only"),
                ));
            }
        }
    }
    for (k, a) in &d.annotations {
        let at = format!("/annotations/{k}");
        if k.kind != a.kind.letter() {
            out.push(bad(
                &at,
                format!("a {:?} annotation's key is {}<n>", a.kind, a.kind.letter()),
            ));
        }
        let on_view = matches!(
            a.kind,
            AnnType::Linear
                | AnnType::Ordinate
                | AnnType::Radius
                | AnnType::Diameter
                | AnnType::Datum
        );
        match (a.view, a.sheet) {
            (Some(v), None) if !d.views.contains_key(&v) => {
                out.push(bad(&format!("{at}/view"), format!("there is no view {v}")))
            }
            (None, Some(_)) if on_view => out.push(bad(
                &format!("{at}/sheet"),
                "dimensions and datums are on a view",
            )),
            (None, Some(s)) if !d.sheets.contains_key(&s) => out.push(bad(
                &format!("{at}/sheet"),
                format!("there is no sheet {s}"),
            )),
            (Some(_), Some(_)) | (None, None) => {
                out.push(bad(&at, "an annotation is on one view or one sheet"))
            }
            _ => {}
        }
        let refs = |field: &str, v: &Option<String>, out: &mut Vec<Fault>| {
            if let Some(t) = v
                && refs::Ref::parse(t).is_none()
            {
                out.push(bad(
                    &format!("{at}/{field}"),
                    format!("{t:?} isn't a board reference such as outline, hole/h1 or pad/U1/1"),
                ));
            }
        };
        let need = |field: &str, has: bool, out: &mut Vec<Fault>| {
            if !has {
                out.push(bad(
                    &format!("{at}/{field}"),
                    format!("a {:?} needs {field}", a.kind),
                ));
            }
        };
        refs("a", &a.a, &mut out);
        refs("b", &a.b, &mut out);
        refs("of", &a.of, &mut out);
        refs("leader", &a.leader, &mut out);
        match a.kind {
            AnnType::Linear => {
                need("a", a.a.is_some(), &mut out);
                let extent = a.a.as_deref() == Some("outline") && a.extent.is_some();
                if a.extent.is_some() && a.a.as_deref() != Some("outline") {
                    out.push(bad(
                        &format!("{at}/extent"),
                        "extent measures the outline: a is outline",
                    ));
                }
                need("b", extent || a.b.is_some(), &mut out);
            }
            AnnType::Ordinate | AnnType::Radius | AnnType::Diameter => {
                need("of", a.of.is_some(), &mut out);
                if let Some(g) = a.datum
                    && !(g.kind == 'g' && d.annotations.contains_key(&g))
                {
                    out.push(bad(
                        &format!("{at}/datum"),
                        format!("there is no datum {g}"),
                    ));
                }
            }
            AnnType::Note => {
                if a.text.is_some() == a.template.is_some() {
                    out.push(bad(&at, "a note has text or a template, one of them"));
                }
            }
            AnnType::Table => need("table", a.table.is_some(), &mut out),
            AnnType::Datum => {}
        }
        let dimension = matches!(
            a.kind,
            AnnType::Linear | AnnType::Ordinate | AnnType::Radius | AnnType::Diameter
        );
        if dimension
            && let Some(t) = &a.text
            && t.matches("<>").count() != 1
        {
            out.push(bad(
                &format!("{at}/text"),
                "a dimension's text holds <> once, where its value goes",
            ));
        }
        match a.tolerance {
            Some(_) if !dimension => out.push(bad(
                &format!("{at}/tolerance"),
                "only a dimension has a tolerance",
            )),
            Some(DimTolerance::Symmetric(t)) if t <= 0 => out.push(bad(
                &format!("{at}/tolerance"),
                "a symmetric tolerance is more than zero",
            )),
            Some(DimTolerance::Deviation([u, l])) if u <= l => out.push(bad(
                &format!("{at}/tolerance"),
                "a deviation's upper is more than its lower",
            )),
            Some(DimTolerance::Basic) if a.kind != AnnType::Linear => out.push(bad(
                &format!("{at}/tolerance"),
                "only a linear dimension is basic",
            )),
            _ => {}
        }
        if a.precision.is_some_and(|p| p > MAX_PRECISION) {
            out.push(bad(
                &format!("{at}/precision"),
                format!("a precision is 0 to {MAX_PRECISION}"),
            ));
        }
    }
    out
}

/// An `invalid_document` fault at `pointer`.
pub(crate) fn bad(pointer: &str, message: impl Into<String>) -> Fault {
    Fault::error(Code::InvalidDocument, message.into()).with("pointer", pointer)
}

#[cfg(test)]
mod tests {
    use super::*;

    const ONE: &str = r#"{
  "kind": "ryueda.board-document",
  "format": 1,
  "name": "Fabrication",
  "type": "fabrication",
  "sheets": {"s1": {"size": "ansi_b", "scale": "2:1"}},
  "views": {"v1": {"sheet": "s1", "at": [150000000, 120000000], "content": "fabrication"}},
  "annotations": {
    "d1": {"type": "linear", "view": "v1", "a": "outline", "extent": "x"},
    "t1": {"type": "table", "sheet": "s1", "table": "drill"},
    "n1": {"type": "note", "sheet": "s1", "template": "fab-notes"}
  }
}
"#;

    #[test]
    fn a_document_reads_and_writes_canonically() {
        let d: Document =
            crate::doc::read(ONE.as_bytes(), "x.json", DOCUMENT_KIND, FORMAT).unwrap();
        assert_eq!(
            d.sheets[&Key::parse("s1", "s").unwrap()].scale.unwrap().k(),
            2.0
        );
        assert_eq!(d.unit(), DocUnit::Mm);
        assert_eq!(d.precision(), 2);
        let text = crate::doc::to_string(&d, DOCUMENT_KIND, FORMAT);
        assert!(ryu_doc::canonical::is_canonical(&text));
        let again: Document =
            crate::doc::read(text.as_bytes(), "x.json", DOCUMENT_KIND, FORMAT).unwrap();
        assert_eq!(again, d);
        // Defaults are left out: no orientation, side or standard.
        assert!(!text.contains("orientation") && !text.contains("side"));
    }

    #[test]
    fn keys_and_scales_parse_strictly() {
        assert_eq!(
            Key::parse("v12", "v"),
            Some(Key {
                kind: 'v',
                number: 12
            })
        );
        for bad in ["v0", "v01", "v", "x1", "v1a", ""] {
            assert_eq!(Key::parse(bad, LETTERS), None, "{bad}");
        }
        let k = |s: &str| Key::parse(s, LETTERS).unwrap();
        assert_eq!(
            Key::next('d', [k("d1"), k("d4"), k("n9")]).to_string(),
            "d5"
        );
        assert_eq!(Scale::parse("1:2").map(|s| s.k()), Some(0.5));
        for bad in ["0:1", "1:01", "1:1001", "1", "a:b"] {
            assert!(Scale::parse(bad).is_none(), "{bad}");
        }
    }

    #[test]
    fn a_dimensions_text_and_tolerance_are_judged() {
        let mut d: Document =
            crate::doc::read(ONE.as_bytes(), "x.json", DOCUMENT_KIND, FORMAT).unwrap();
        let k = |s: &str| Key::parse(s, LETTERS).unwrap();
        let d1 = d.annotations.get_mut(&k("d1")).unwrap();
        d1.text = Some("<> TYP".into());
        d1.tolerance = Some(DimTolerance::Symmetric(5_000));
        assert!(judge(&d).is_empty(), "{:?}", judge(&d));
        let d1 = d.annotations.get_mut(&k("d1")).unwrap();
        d1.text = Some("no value".into());
        d1.tolerance = Some(DimTolerance::Deviation([0, 100_000]));
        let mut n = Annotation::of(AnnType::Note);
        n.sheet = Some(k("s1"));
        n.text = Some("x".into());
        n.tolerance = Some(DimTolerance::Basic);
        d.annotations.insert(k("n2"), n);
        let pointers: Vec<String> = judge(&d)
            .iter()
            .map(|f| f.error.details["pointer"].as_str().unwrap().to_owned())
            .collect();
        assert_eq!(
            pointers,
            [
                "/annotations/d1/text",
                "/annotations/d1/tolerance",
                "/annotations/n2/tolerance"
            ]
        );
        // The file's form: nanometres, one key a kind.
        let t: DimTolerance = serde_json::from_str(r#"{"deviation": [100000, -50000]}"#).unwrap();
        assert_eq!(t, DimTolerance::Deviation([100_000, -50_000]));
        assert_eq!(
            serde_json::to_string(&DimTolerance::Basic).unwrap(),
            r#""basic""#
        );
    }

    #[test]
    fn the_judge_names_each_fault_by_pointer() {
        let mut d: Document =
            crate::doc::read(ONE.as_bytes(), "x.json", DOCUMENT_KIND, FORMAT).unwrap();
        assert!(judge(&d).is_empty());
        let k = |s: &str| Key::parse(s, LETTERS).unwrap();
        d.views.get_mut(&k("v1")).unwrap().sheet = k("s9");
        d.annotations.get_mut(&k("d1")).unwrap().a = Some("net/gnd".into());
        d.annotations
            .insert(k("n2"), Annotation::of(AnnType::Table));
        d.fields.insert("Bad Name".into(), "x".into());
        d.precision = Some(7);
        let pointers: Vec<String> = judge(&d)
            .iter()
            .map(|f| f.error.details["pointer"].as_str().unwrap().to_owned())
            .collect();
        assert_eq!(
            pointers,
            [
                "/precision",
                "/fields/Bad Name",
                "/views/v1/sheet",
                "/annotations/d1/a",
                "/annotations/d1/extent",
                "/annotations/d1/b",
                "/annotations/n2",
                "/annotations/n2",
                "/annotations/n2/table",
            ]
        );
    }

    #[test]
    fn assembly_and_layers_views_read_and_their_switches_are_judged() {
        let read = |t: &str| -> Document {
            crate::doc::read(t.as_bytes(), "x.json", DOCUMENT_KIND, FORMAT).unwrap()
        };
        let text = ONE
            .replace("\"type\": \"fabrication\",", "\"type\": \"assembly\",")
            .replace(
                "\"content\": \"fabrication\"}",
                "\"content\": \"assembly\", \"values\": true}",
            );
        let d = read(&text);
        assert_eq!(d.kind, DocType::Assembly);
        let v = d.views.values().next().unwrap();
        assert_eq!(v.content, Content::Assembly);
        assert_eq!(v.show().values, Some(true));
        assert!(v.shows(Class::Values));
        assert!(v.shows(Class::Designators));
        assert!(judge(&d).is_empty(), "{:?}", judge(&d));
        // A layers view names layers; an empty list is refused.
        let text = ONE.replace(
            "\"content\": \"fabrication\"}",
            "\"content\": {\"layers\": []}}",
        );
        let f = judge(&read(&text));
        assert_eq!(f.len(), 1, "{f:?}");
        assert_eq!(f[0].error.details["pointer"], "/views/v1/content/layers");
        // A switch on a fabrication view is refused: it draws no parts.
        let text = ONE.replace(
            "\"content\": \"fabrication\"}",
            "\"content\": \"fabrication\", \"designators\": false}",
        );
        assert_eq!(
            judge(&read(&text))[0].error.details["pointer"],
            "/views/v1/designators"
        );
        // Content round-trips in its forms.
        for (c, j) in [
            (Content::Assembly, serde_json::json!("assembly")),
            (
                Content::Layers(vec!["silk.top".into()]),
                serde_json::json!({"layers": ["silk.top"]}),
            ),
        ] {
            assert_eq!(serde_json::to_value(&c).unwrap(), j);
            assert_eq!(serde_json::from_value::<Content>(j).unwrap(), c);
        }
    }

    #[test]
    fn unknown_fields_and_types_are_refused() {
        let extra = ONE.replace("\"type\": \"fabrication\",", "\"type\": \"custom2\",");
        assert!(
            crate::doc::read::<Document>(extra.as_bytes(), "x", DOCUMENT_KIND, FORMAT).is_err()
        );
        let extra = ONE.replace("\"scale\": \"2:1\"", "\"scale\": \"2:1\", \"zoom\": 3");
        assert!(
            crate::doc::read::<Document>(extra.as_bytes(), "x", DOCUMENT_KIND, FORMAT).is_err()
        );
    }
}
