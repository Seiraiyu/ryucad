//! A project's PDM settings, `ryupdm.json` beside the manifest: the
//! revision scheme, the release branch, the part number pattern and the
//! custom property schema. The file is absent until the first PDM write
//! that needs it, and every field has a default.
//!
//! ```json
//! {
//!   "approvals": {"rules": [{"count": 1, "from": ["alice", "bob"], "parts": ["*"]}]},
//!   "format": 2,
//!   "kind": "ryupdm.config",
//!   "part_number": { "pattern": "\\d{3}-\\d{4}" },
//!   "properties": {
//!     "finish": { "type": "enum", "values": ["anodized", "bare"], "required": true, "revising": true }
//!   },
//!   "release_branch": "main",
//!   "revisions": "letters"
//! }
//! ```
//!
//! The file is written at the lowest format holding its keys: 1, or 2
//! with `approvals` (design 261), 5 with numbering schemes
//! (`part_number.schemes`, design 734), 6 with the ledger
//! (`part_number.ledger`, design 936), 7 with document schemes (a
//! scheme's `kind`, design 937). A key a newer format added is
//! refused in a file that declares an older one.

use crate::PDM_CONFIG;
use crate::approvals::Approvals;
use ryu_doc::error::{Code, Error, Result};
use ryu_doc::files::{Obj, invalid};
use ryu_doc::source::Source;
use ryu_doc::units::Dim;
use serde_json::{Map, Value, json};
use std::collections::BTreeMap;

pub const KIND: &str = "ryupdm.config";
/// The newest format this build reads: 2 added `approvals` (and
/// `dependencies`), 3 teams in its rules and revoked keys, 4 `packages`
/// (design 436), 5 `part_number.schemes` (design 734), 6
/// `part_number.ledger` (design 936), 7 schemes' `kind` (design 937), 8
/// `eco.required`, schemes of `kind: eco`, rules' `priority` and
/// `approvals.self`, ryuplm's only (design 1027), 9 `packages.formats`'
/// `fab`, `assembly` and `schematic`, ryueda's (design 1035).
pub const FORMAT: u64 = 9;

/// How a part's revisions are labelled. Labels are always derived from the
/// scheme, never typed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Scheme {
    /// A, B, …, Y, AA, …, skipping I, O, Q, S, X and Z (ASME Y14.35).
    #[default]
    Letters,
    /// 1, 2, 3, …
    Numeric,
    /// 01, 02, …, 99, 100, …
    Numeric2,
}

impl Scheme {
    pub const ALL: [Scheme; 3] = [Scheme::Letters, Scheme::Numeric, Scheme::Numeric2];

    pub fn as_str(self) -> &'static str {
        match self {
            Scheme::Letters => "letters",
            Scheme::Numeric => "numeric",
            Scheme::Numeric2 => "numeric2",
        }
    }

    pub fn parse(s: &str) -> Option<Scheme> {
        Scheme::ALL.into_iter().find(|k| k.as_str() == s)
    }
}

/// What the hosted service does when a dependency releases a newer
/// revision of a part this project places (design 233, Notices): only
/// shows the notice, or also opens a pull request moving to it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Bump {
    #[default]
    None,
    Pr,
}

impl Bump {
    pub fn as_str(self) -> &'static str {
        match self {
            Bump::None => "none",
            Bump::Pr => "pr",
        }
    }

    pub fn parse(s: &str) -> Option<Bump> {
        [Bump::None, Bump::Pr].into_iter().find(|b| b.as_str() == s)
    }
}

/// What a property holds.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Type {
    /// One line of text.
    String,
    /// Text that may span lines.
    Text,
    /// A whole number.
    Integer,
    /// A plain (dimensionless) number.
    Number,
    /// A quantity with units, as ryucad writes them (`2.5 mm`, `4 mm^2`),
    /// of one dimension.
    Quantity(Dim),
    Boolean,
    /// One of the listed strings.
    Enum(Vec<String>),
}

impl Type {
    pub fn name(&self) -> &'static str {
        match self {
            Type::String => "string",
            Type::Text => "text",
            Type::Integer => "integer",
            Type::Number => "number",
            Type::Quantity(_) => "quantity",
            Type::Boolean => "boolean",
            Type::Enum(_) => "enum",
        }
    }
}

/// A property's declaration: its type, whether a release needs it, and
/// whether a release pins it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Decl {
    pub ty: Type,
    pub required: bool,
    pub revising: bool,
}

impl Decl {
    /// The declaration as `ryupdm.json` and `props.get` write it.
    pub fn to_json(&self) -> Value {
        let mut v = json!({"type": self.ty.name(), "required": self.required,
                           "revising": self.revising});
        match &self.ty {
            Type::Enum(values) => v["values"] = json!(values),
            Type::Quantity(dim) => v["dim"] = json!(dim.name()),
            _ => {}
        }
        v
    }

    /// Reads a declaration of a custom property at `at`.
    pub fn from_json(v: &Value, at: &str) -> Result<Decl> {
        let mut o = Obj::new(v, at)?;
        let ty = o.take("type")?;
        let ty = match ty.as_str() {
            Some("string") => Type::String,
            Some("text") => Type::Text,
            Some("integer") => Type::Integer,
            Some("number") => Type::Number,
            Some("boolean") => Type::Boolean,
            Some("quantity") => {
                let dim = o.take("dim")?;
                Type::Quantity(dim.as_str().and_then(Dim::parse).ok_or_else(|| {
                    invalid(
                        &format!("{at}/dim"),
                        "dim must be a dimension as ryucad names it: length, angle, length^2, length^3, number, …",
                    )
                })?)
            }
            Some("enum") => {
                let values = o.take("values")?;
                let list: Option<Vec<String>> = values
                    .as_array()
                    .and_then(|a| a.iter().map(|x| x.as_str().map(str::to_owned)).collect());
                let list = list
                    .filter(|l| !l.is_empty() && l.iter().all(|s| !s.is_empty()))
                    .ok_or_else(|| {
                        invalid(
                            &format!("{at}/values"),
                            "values must be a non-empty array of non-empty strings",
                        )
                    })?;
                let mut sorted = list.clone();
                sorted.sort();
                sorted.dedup();
                if sorted.len() != list.len() {
                    return Err(invalid(&format!("{at}/values"), "values must be unique"));
                }
                Type::Enum(list)
            }
            _ => {
                return Err(invalid(
                    &format!("{at}/type"),
                    "type must be string, text, integer, number, quantity, boolean or enum",
                ));
            }
        };
        let flag = |o: &mut Obj, key: &str, default: bool| -> Result<bool> {
            match o.take_opt(key) {
                None => Ok(default),
                Some(Value::Bool(b)) => Ok(b),
                Some(_) => Err(invalid(
                    &format!("{at}/{key}"),
                    &format!("{key} must be true or false"),
                )),
            }
        };
        let required = flag(&mut o, "required", false)?;
        let revising = flag(&mut o, "revising", true)?;
        o.finish()?;
        Ok(Decl {
            ty,
            required,
            revising,
        })
    }
}

/// A custom property's declaration as `pdm configure --property` takes
/// it (ryueda 15.C): its fields typed, so a fault names the field and
/// what it wanted. [`Decl::from_json`] still judges it whole: a `dim`
/// only with `quantity` and known, `values` only with `enum`, non-empty
/// and unique.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct Declaration {
    #[serde(rename = "type")]
    pub ty: TypeName,
    /// A quantity's dimension, as ryucad names it: `length`, `voltage`, …
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dim: Option<String>,
    /// An enum's values: non-empty, unique strings.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub values: Option<Vec<String>>,
    /// Whether a release needs it (false unless given).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub required: Option<bool>,
    /// Whether a release pins it (true unless given).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revising: Option<bool>,
}

/// A declaration's `type`, as [`Type::name`] writes it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum TypeName {
    String,
    Text,
    Integer,
    Number,
    Quantity,
    Boolean,
    Enum,
}

/// The properties ryupdm understands. A project can't newly declare one;
/// one it declared before we added it stays its own ([`LATER`]).
pub const CORE: [&str; 8] = [
    "number",
    "name",
    "description",
    "material",
    "uom",
    "make_buy",
    "amount",
    "role",
];

/// The core properties added after projects could declare their own
/// (#2261). A project that declares one of these names keeps its own
/// meaning of it, everywhere: ours is hidden there ([`Config::is_core`]).
/// A core property added from now on goes here too.
pub const LATER: [&str; 2] = ["amount", "role"];

/// What a part is to the product (ryucad 52.E, #1622 #1655): `product`
/// unless written, or `reference`, geometry placed for fit, interference
/// and renders that is no BOM line, needs no number and is held to no
/// required property.
pub const ROLES: [&str; 2] = ["product", "reference"];

/// Units of measure a part may be counted in.
pub const UOMS: [&str; 6] = ["each", "m", "m2", "m3", "kg", "l"];

/// Names no property may take: the file's own keys.
const RESERVED: [&str; 3] = ["format", "kind", "conflicts"];

/// The declaration of a core property.
pub fn core(name: &str) -> Option<Decl> {
    let decl = |ty, required, revising| Decl {
        ty,
        required,
        revising,
    };
    let choices = |l: &[&str]| Type::Enum(l.iter().map(|s| (*s).to_owned()).collect());
    Some(match name {
        "number" => decl(Type::String, true, true),
        "name" => decl(Type::Text, false, false),
        "description" => decl(Type::Text, false, false),
        "material" => decl(Type::String, false, true),
        "uom" => decl(choices(&UOMS), false, true),
        "make_buy" => decl(choices(&["make", "buy"]), false, false),
        // How much of the part's `uom` one occurrence uses: checked against
        // the `uom` by `props::check`, needed to release one not counted
        // `each`.
        "amount" => decl(Type::String, false, true),
        // Whether its assemblies' BOMs list it: their revisions say so,
        // not its own.
        "role" => decl(choices(&ROLES), false, false),
        _ => return None,
    })
}

/// Checks a custom property's name: like a parameter's,
/// `[a-z_][a-z0-9_]{0,62}`, and neither a core property nor one of the
/// file's own keys.
pub fn property_name(name: &str, at: &str) -> Result<()> {
    let b = name.as_bytes();
    let ok = b
        .first()
        .is_some_and(|c| c.is_ascii_lowercase() || *c == b'_')
        && b.iter()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == b'_')
        && b.len() <= 63;
    if !ok || RESERVED.contains(&name) {
        return Err(Error::new(
            Code::PropertyInvalid,
            format!(
                "bad property name {name:?}: use 1 to 63 of a-z, 0-9 and _, starting with a letter or _"
            ),
        )
        .with("property", name)
        .with("pointer", at));
    }
    if CORE.contains(&name) {
        return Err(Error::new(
            Code::PropertyInvalid,
            format!("{name} is one of ryupdm's core properties and can't be declared"),
        )
        .with("property", name)
        .with("pointer", at));
    }
    Ok(())
}

/// [`property_name`] for a command that declares `name` in `config`: a name
/// the project already declares may be declared again, a [`LATER`] core
/// one included.
pub fn declare_name(config: &Config, name: &str, at: &str) -> Result<()> {
    if config.properties.contains_key(name) {
        return Ok(());
    }
    property_name(name, at)
}

/// A part number pattern: matched against the whole number.
#[derive(Clone, Debug)]
pub struct Pattern {
    text: String,
    re: regex_lite::Regex,
}

impl PartialEq for Pattern {
    fn eq(&self, o: &Pattern) -> bool {
        self.text == o.text
    }
}

impl Eq for Pattern {}

impl Pattern {
    /// Compiles `text`, anchored at both ends.
    pub fn new(text: &str) -> Result<Pattern> {
        let re = regex_lite::Regex::new(&format!("^(?:{text})$")).map_err(|e| {
            Error::new(
                Code::InvalidParam,
                format!("bad part number pattern {text:?}: {e}"),
            )
            .with("pattern", text)
        })?;
        Ok(Pattern {
            text: text.to_owned(),
            re,
        })
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn matches(&self, number: &str) -> bool {
        self.re.is_match(number)
    }
}

/// `next`: a number with one `{seq:N}`, the sequence zero-padded to `N`
/// digits (more when it outgrows them), the rest literal (design 734).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Template {
    text: String,
    before: String,
    width: usize,
    after: String,
}

impl Template {
    pub fn new(text: &str) -> std::result::Result<Template, String> {
        let open = "{seq:";
        let Some(start) = text.find(open) else {
            return Err("next needs one {seq:N}, such as MECH-{seq:5}".into());
        };
        let rest = &text[start + open.len()..];
        let Some(close) = rest.find('}') else {
            return Err("{seq:N} is not closed".into());
        };
        let width: usize = rest[..close]
            .parse()
            .ok()
            .filter(|w| (1..=12).contains(w))
            .ok_or("N in {seq:N} must be 1 to 12")?;
        let after = &rest[close + 1..];
        if after.contains(open) {
            return Err("next takes one {seq:N}".into());
        }
        Ok(Template {
            text: text.to_owned(),
            before: text[..start].to_owned(),
            width,
            after: after.to_owned(),
        })
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    /// The number with sequence `n`.
    pub fn fill(&self, n: u64) -> String {
        format!("{}{:0w$}{}", self.before, n, self.after, w = self.width)
    }

    /// The sequence `number` was filled with, if this template made it:
    /// the literal parts match and the digits are at least `N` long.
    pub fn read(&self, number: &str) -> Option<u64> {
        let digits = number
            .strip_prefix(&self.before)?
            .strip_suffix(&self.after)?;
        (digits.len() >= self.width && digits.bytes().all(|c| c.is_ascii_digit()))
            .then(|| digits.parse().ok())
            .flatten()
    }
}

/// What a numbering scheme numbers: items (the default), or documents
/// (format 7, ryuplm design 937). A document scheme never numbers an item.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SchemeKind {
    #[default]
    Item,
    Document,
    /// ryuplm's ECOs (format 8, design 1027): a catalogue's only.
    Eco,
}

impl SchemeKind {
    pub fn as_str(self) -> &'static str {
        match self {
            SchemeKind::Item => "item",
            SchemeKind::Document => "document",
            SchemeKind::Eco => "eco",
        }
    }

    pub fn parse(s: &str) -> Option<SchemeKind> {
        [SchemeKind::Item, SchemeKind::Document, SchemeKind::Eco]
            .into_iter()
            .find(|k| k.as_str() == s)
    }
}

/// A named numbering scheme (format 5): the numbers of items of `class`
/// (every class when `None`) that match `pattern`, `next` making new ones.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NumberScheme {
    pub name: String,
    pub class: Option<String>,
    /// What it numbers (format 7): items unless written.
    pub kind: SchemeKind,
    pub pattern: Pattern,
    pub next: Option<Template>,
}

impl NumberScheme {
    pub fn to_json(&self) -> Value {
        let mut v = json!({"name": self.name, "pattern": self.pattern.text()});
        if let Some(c) = &self.class {
            v["class"] = json!(c);
        }
        if self.kind != SchemeKind::Item {
            v["kind"] = json!(self.kind.as_str());
        }
        if let Some(n) = &self.next {
            v["next"] = json!(n.text());
        }
        v
    }

    fn from_json(v: &Value, at: &str, declared: u64, product: &str) -> Result<NumberScheme> {
        let mut o = Obj::new(v, at)?;
        let name = o.take("name")?;
        let name = name
            .as_str()
            .filter(|n| scheme_name(n))
            .ok_or_else(|| {
                invalid(
                    &format!("{at}/name"),
                    "a scheme's name is 1 to 63 of a-z, 0-9, _ and -",
                )
            })?
            .to_owned();
        let class = match o.take_opt("class") {
            None => None,
            Some(c) => Some(
                c.as_str()
                    .filter(|c| scheme_name(c))
                    .ok_or_else(|| invalid(&format!("{at}/class"), "class must be a class's name"))?
                    .to_owned(),
            ),
        };
        let kind = match o.take_opt("kind") {
            None => SchemeKind::Item,
            Some(k) => {
                let kind = k.as_str().and_then(SchemeKind::parse).ok_or_else(|| {
                    invalid(&format!("{at}/kind"), "kind is item, document or eco")
                })?;
                if kind == SchemeKind::Document && declared < 7 {
                    return Err(invalid(
                        &format!("{at}/kind"),
                        "document schemes need format 7: write the file at format 7",
                    ));
                }
                if kind == SchemeKind::Eco && declared < 8 {
                    return Err(invalid(
                        &format!("{at}/kind"),
                        "ECO schemes need format 8: write the file at format 8",
                    ));
                }
                if kind == SchemeKind::Eco && product != "ryuplm" {
                    return Err(invalid(
                        &format!("{at}/kind"),
                        "ECO schemes are a ryuplm catalogue's",
                    ));
                }
                kind
            }
        };
        let p = o.take("pattern")?;
        let p = p
            .as_str()
            .ok_or_else(|| invalid(&format!("{at}/pattern"), "pattern must be a string"))?;
        let pattern = Pattern::new(p).map_err(|e| invalid(&format!("{at}/pattern"), &e.message))?;
        let next = match o.take_opt("next") {
            None => None,
            Some(n) => {
                let text = n
                    .as_str()
                    .ok_or_else(|| invalid(&format!("{at}/next"), "next must be a string"))?;
                Some(Template::new(text).map_err(|why| invalid(&format!("{at}/next"), &why))?)
            }
        };
        o.finish()?;
        Ok(NumberScheme {
            name,
            class,
            kind,
            pattern,
            next,
        })
    }
}

/// A scheme's or class's name: `[a-z0-9][a-z0-9_-]{0,62}`.
pub fn scheme_name(s: &str) -> bool {
    let b = s.as_bytes();
    !b.is_empty()
        && b.len() <= 63
        && (b[0].is_ascii_lowercase() || b[0].is_ascii_digit())
        && b.iter()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == b'_' || *c == b'-')
}

/// `ryupdm.json`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Config {
    pub revisions: Scheme,
    /// The branch whose history makes release records official.
    pub release_branch: String,
    pub pattern: Option<Pattern>,
    /// The numbering schemes (format 5), exclusive with `pattern`; judged
    /// by the product (ryuplm), never by [`crate::props::check`].
    pub schemes: Vec<NumberScheme>,
    /// Whether the organization's ledger hands out and holds this
    /// catalogue's numbers (`part_number.ledger`, format 6, design 936):
    /// committed, so every clone and the hosted service agree. ryupdm
    /// judges nothing by it; ryuplm's CLI asks the ledger.
    pub ledger: bool,
    /// ryuplm's `eco.required` (format 8, design 1027): whether a change to
    /// a released part needs an ECO. A catalogue's only.
    pub eco_required: bool,
    /// The custom properties, by name.
    pub properties: BTreeMap<String, Decl>,
    /// Who must approve releases, and the keys trusted to say they did
    /// (format 2). `None`: nothing is required.
    pub approvals: Option<Approvals>,
    /// What the hosted service does about newer releases of other
    /// projects' parts this project places (`dependencies.bump`, format
    /// 2): `None` unless the file says `pr`.
    pub bump: Bump,
    /// What a release's package holds (`packages.formats`, format 4):
    /// `None` for the default, [`crate::package::Format::DEFAULT`].
    pub packages: Option<Vec<crate::package::Format>>,
}

impl Default for Config {
    fn default() -> Config {
        Config {
            revisions: Scheme::Letters,
            release_branch: "main".to_owned(),
            pattern: None,
            schemes: Vec::new(),
            ledger: false,
            eco_required: false,
            properties: BTreeMap::new(),
            approvals: None,
            bump: Bump::None,
            packages: None,
        }
    }
}

impl Config {
    /// Whether `name` is ryupdm's own property here: a core one the project
    /// doesn't declare itself (#2261).
    pub fn is_core(&self, name: &str) -> bool {
        CORE.contains(&name) && !self.properties.contains_key(name)
    }

    /// The declaration of `name`: the project's own, else the core one.
    pub fn decl(&self, name: &str) -> Option<Decl> {
        self.properties.get(name).cloned().or_else(|| core(name))
    }

    /// Every property, core first in their fixed order, then the custom
    /// ones by name.
    pub fn decls(&self) -> Vec<(String, Decl)> {
        CORE.iter()
            .filter(|n| self.is_core(n))
            .map(|n| ((*n).to_owned(), core(n).expect("a core property")))
            .chain(self.properties.iter().map(|(n, d)| (n.clone(), d.clone())))
            .collect()
    }

    /// The lowest format that holds these settings.
    pub fn format(&self) -> u64 {
        if self
            .packages
            .as_ref()
            .is_some_and(|p| p.iter().any(|f| f.ryueda()))
        {
            9
        } else if self.eco_required
            || self.schemes.iter().any(|s| s.kind == SchemeKind::Eco)
            || self
                .approvals
                .as_ref()
                .is_some_and(|a| a.eco_at("").is_some())
        {
            8
        } else if self.schemes.iter().any(|s| s.kind == SchemeKind::Document) {
            7
        } else if self.ledger {
            6
        } else if !self.schemes.is_empty() {
            5
        } else if self.packages.is_some() {
            4
        } else if self
            .approvals
            .as_ref()
            .is_some_and(|a| a.format_3_at("").is_some())
        {
            3
        } else if self.approvals.is_some() || self.bump != Bump::None {
            2
        } else {
            1
        }
    }

    pub fn to_json(&self) -> Value {
        let mut v = json!({
            "format": self.format(),
            "kind": KIND,
            "release_branch": self.release_branch,
            "revisions": self.revisions.as_str(),
        });
        let mut pn = Map::new();
        if let Some(p) = &self.pattern {
            pn.insert("pattern".into(), json!(p.text()));
        }
        if !self.schemes.is_empty() {
            pn.insert(
                "schemes".into(),
                json!(
                    self.schemes
                        .iter()
                        .map(NumberScheme::to_json)
                        .collect::<Vec<_>>()
                ),
            );
        }
        if self.ledger {
            pn.insert("ledger".into(), json!(true));
        }
        if !pn.is_empty() {
            v["part_number"] = Value::Object(pn);
        }
        if !self.properties.is_empty() {
            let props: Map<String, Value> = self
                .properties
                .iter()
                .map(|(n, d)| (n.clone(), d.to_json()))
                .collect();
            v["properties"] = Value::Object(props);
        }
        if let Some(a) = &self.approvals {
            v["approvals"] = a.to_json();
        }
        if self.bump != Bump::None {
            v["dependencies"] = json!({"bump": self.bump.as_str()});
        }
        if let Some(f) = &self.packages {
            v["packages"] = json!({"formats": f.iter().map(|f| f.as_str()).collect::<Vec<_>>()});
        }
        if self.eco_required {
            v["eco"] = json!({"required": true});
        }
        v
    }

    /// The formats a release's package holds.
    pub fn package_formats(&self) -> Vec<crate::package::Format> {
        self.packages
            .clone()
            .unwrap_or_else(|| crate::package::Format::DEFAULT.to_vec())
    }

    /// The formats a release's package holds when `product` builds it:
    /// the project's, else that product's defaults
    /// ([`crate::package::Format::defaults`]); `None` when the project
    /// names none and the product builds no packages.
    pub fn package_formats_for(&self, product: &str) -> Option<Vec<crate::package::Format>> {
        match &self.packages {
            Some(f) => Some(f.clone()),
            None => crate::package::Format::defaults(product).map(<[_]>::to_vec),
        }
    }

    pub fn from_json(v: &Value) -> Result<Config> {
        Config::from_json_in(v, crate::NAMED)
    }

    /// The settings in `v`, as `product` reads them.
    pub fn from_json_in(v: &Value, product: &str) -> Result<Config> {
        let mut o = crate::header_in(v, KIND, FORMAT, product)?;
        let mut c = Config::default();
        // `header` has checked the format is a whole number up to FORMAT.
        let declared = v["format"].as_u64().unwrap_or(1);
        if let Some(r) = o.take_opt("revisions") {
            c.revisions = r.as_str().and_then(Scheme::parse).ok_or_else(|| {
                invalid(
                    "/revisions",
                    "revisions must be letters, numeric or numeric2",
                )
            })?;
        }
        if let Some(b) = o.take_opt("release_branch") {
            c.release_branch = b
                .as_str()
                .filter(|b| branch_name(b))
                .ok_or_else(|| invalid("/release_branch", "release_branch must be a branch name"))?
                .to_owned();
        }
        // ryuplm's ECO setting (design 1027), read before the schemes so a
        // file another product can't hold is refused at /eco first.
        if let Some(e) = o.take_opt("eco") {
            if declared < 8 {
                return Err(invalid(
                    "/eco",
                    "eco needs format 8: write the file at format 8",
                ));
            }
            if product != "ryuplm" {
                return Err(invalid("/eco", "eco is a ryuplm catalogue's setting"));
            }
            let mut eo = Obj::new(&e, "/eco")?;
            if let Some(r) = eo.take_opt("required") {
                c.eco_required = r
                    .as_bool()
                    .ok_or_else(|| invalid("/eco/required", "required is true or false"))?;
            }
            eo.finish()?;
        }
        if let Some(p) = o.take_opt("part_number") {
            let mut po = Obj::new(&p, "/part_number")?;
            if po.has("pattern") && po.has("schemes") {
                return Err(invalid(
                    "/part_number",
                    "part_number takes a pattern or schemes, not both",
                ));
            }
            // Format 1's `{pattern}`: required, unless the object holds
            // schemes or only the ledger.
            if !po.has("schemes") && (po.has("pattern") || !po.has("ledger")) {
                let text = po.take("pattern")?;
                let text = text
                    .as_str()
                    .ok_or_else(|| invalid("/part_number/pattern", "pattern must be a string"))?;
                c.pattern = Some(
                    Pattern::new(text).map_err(|e| invalid("/part_number/pattern", &e.message))?,
                );
            }
            if let Some(list) = po.take_opt("schemes") {
                if declared < 5 {
                    return Err(invalid(
                        "/part_number/schemes",
                        "schemes need format 5: write the file at format 5",
                    ));
                }
                let items = list
                    .as_array()
                    .ok_or_else(|| invalid("/part_number/schemes", "schemes must be a list"))?;
                for (i, s) in items.iter().enumerate() {
                    let at = format!("/part_number/schemes/{i}");
                    let s = NumberScheme::from_json(s, &at, declared, product)?;
                    if c.schemes.iter().any(|o| o.name == s.name) {
                        return Err(invalid(
                            &format!("{at}/name"),
                            &format!("scheme {:?} is declared twice", s.name),
                        ));
                    }
                    c.schemes.push(s);
                }
            }
            if let Some(l) = po.take_opt("ledger") {
                if declared < 6 {
                    return Err(invalid(
                        "/part_number/ledger",
                        "ledger needs format 6: write the file at format 6",
                    ));
                }
                c.ledger = l.as_bool().ok_or_else(|| {
                    invalid("/part_number/ledger", "ledger must be true or false")
                })?;
            }
            po.finish()?;
        }
        if let Some(props) = o.take_opt("properties") {
            let map = props
                .as_object()
                .ok_or_else(|| invalid("/properties", "properties must be an object"))?;
            for (name, d) in map {
                let at = format!("/properties/{name}");
                // Declared before we made it core, it stays the project's.
                if !LATER.contains(&name.as_str()) {
                    property_name(name, &at)?;
                }
                c.properties.insert(name.clone(), Decl::from_json(d, &at)?);
            }
        }
        if let Some(a) = o.take_opt("approvals") {
            if declared < 2 {
                return Err(invalid(
                    "/approvals",
                    "approvals needs format 2: write the file at format 2 (pdm configure does)",
                ));
            }
            let a = Approvals::from_json(&a, "/approvals")?;
            if let Some(at) = a.format_3_at("/approvals").filter(|_| declared < 3) {
                return Err(invalid(
                    &at,
                    "teams and revoked keys need format 3: write the file at format 3 (pdm configure does)",
                ));
            }
            if let Some(at) = a.eco_at("/approvals") {
                if declared < 8 {
                    return Err(invalid(
                        &at,
                        "ECO approval rules and approvals.self need format 8: write the file at format 8",
                    ));
                }
                if product != "ryuplm" {
                    return Err(invalid(
                        &at,
                        "ECO approval rules and approvals.self are a ryuplm catalogue's",
                    ));
                }
            }
            c.approvals = Some(a);
        }
        if let Some(deps) = o.take_opt("dependencies") {
            if declared < 2 {
                return Err(invalid(
                    "/dependencies",
                    "dependencies needs format 2: write the file at format 2 (pdm configure does)",
                ));
            }
            let mut d = Obj::new(&deps, "/dependencies")?;
            if let Some(b) = d.take_opt("bump") {
                c.bump = b
                    .as_str()
                    .and_then(Bump::parse)
                    .ok_or_else(|| invalid("/dependencies/bump", "bump must be none or pr"))?;
            }
            d.finish()?;
        }
        if let Some(p) = o.take_opt("packages") {
            if declared < 4 {
                return Err(invalid(
                    "/packages",
                    "packages needs format 4: write the file at format 4 (pdm configure does)",
                ));
            }
            let mut po = Obj::new(&p, "/packages")?;
            c.packages = Some(crate::package::formats_from(
                &po.take("formats")?,
                "/packages/formats",
            )?);
            po.finish()?;
            if declared < 9
                && c.packages
                    .as_ref()
                    .is_some_and(|p| p.iter().any(|f| f.ryueda()))
            {
                return Err(invalid(
                    "/packages",
                    "fab, assembly and schematic need format 9: write the file at format 9 (pdm configure does)",
                ));
            }
        }
        o.finish()?;
        Ok(c)
    }

    /// The project's settings as `product` reads them: the defaults when
    /// it has no `ryupdm.json`.
    pub fn read_in(src: &dyn Source, product: &str) -> Result<Config> {
        match crate::read_json_in(src, PDM_CONFIG, product)? {
            None => Ok(Config::default()),
            Some(v) => Config::from_json_in(&v, product).map_err(|e| e.with("path", PDM_CONFIG)),
        }
    }

    /// [`Config::read_in`] for ryucad.
    pub fn read(src: &dyn Source) -> Result<Config> {
        Config::read_in(src, crate::NAMED)
    }
}

/// Whether Git accepts `b` as a branch name (`git check-ref-format
/// --branch`), for the names a project would use.
pub fn branch_name(b: &str) -> bool {
    !b.is_empty()
        && !b.starts_with(['-', '/', '.'])
        && !b.ends_with(['/', '.'])
        && !b.ends_with(".lock")
        && !b.contains("..")
        && !b.contains("//")
        && !b.contains("@{")
        && !b.contains("/.")
        && b != "@"
        && b.bytes().all(|c| {
            c > b' ' && c != 0x7f && !matches!(c, b'~' | b'^' | b':' | b'?' | b'*' | b'[' | b'\\')
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// ryueda 15.C: a declaration read typed writes back as given and means
    /// what `Decl::from_json` reads it as; an unknown type or field doesn't
    /// read.
    #[test]
    fn declarations_read_typed_as_decl_reads_them() {
        for v in [
            json!({"type": "quantity", "dim": "length"}),
            json!({"type": "string"}),
            json!({"type": "text", "required": true, "revising": false}),
            json!({"type": "enum", "values": ["matte", "gloss"]}),
            json!({"type": "boolean", "required": false}),
            json!({"type": "integer"}),
            json!({"type": "number", "revising": true}),
        ] {
            let d: Declaration = serde_json::from_value(v.clone()).unwrap();
            let back = serde_json::to_value(&d).unwrap();
            assert_eq!(back, v);
            assert_eq!(
                Decl::from_json(&back, "/p").unwrap(),
                Decl::from_json(&v, "/p").unwrap()
            );
        }
        assert!(serde_json::from_value::<Declaration>(json!({"type": "colour"})).is_err());
        assert!(
            serde_json::from_value::<Declaration>(json!({"type": "string", "size": 1})).is_err()
        );
    }

    #[test]
    fn package_formats_default_by_product() {
        use crate::package::Format;
        let none = Config::default();
        assert_eq!(
            none.package_formats_for("ryucad"),
            Some(none.package_formats())
        );
        assert_eq!(
            none.package_formats_for("ryueda"),
            Some(Format::DEFAULT_EDA.to_vec())
        );
        assert_eq!(none.package_formats_for("ryuplm"), None);
        let named = Config {
            packages: Some(vec![Format::Bom, Format::Fab]),
            ..Config::default()
        };
        assert_eq!(
            named.package_formats_for("ryueda"),
            Some(vec![Format::Bom, Format::Fab])
        );
        assert_eq!(
            named.package_formats_for("ryuplm"),
            Some(vec![Format::Bom, Format::Fab])
        );
    }

    fn full() -> Value {
        json!({
            "format": 1,
            "kind": "ryupdm.config",
            "part_number": {"pattern": "\\d{3}-\\d{4}"},
            "properties": {
                "finish": {"type": "enum", "values": ["anodized", "bare", "painted"],
                           "required": true, "revising": true},
                "mass": {"type": "quantity", "dim": "length^3", "required": false,
                         "revising": true},
                "supplier_ref": {"type": "string", "required": false, "revising": false}
            },
            "release_branch": "release/v1",
            "revisions": "numeric2"
        })
    }

    #[test]
    fn round_trips() {
        let c = Config::from_json(&full()).unwrap();
        assert_eq!(c.revisions, Scheme::Numeric2);
        assert_eq!(c.release_branch, "release/v1");
        assert!(c.pattern.as_ref().unwrap().matches("100-0042"));
        assert_eq!(
            c.properties["mass"].ty,
            Type::Quantity(Dim::parse("length^3").unwrap())
        );
        assert_eq!(c.to_json(), full());
        assert_eq!(Config::from_json(&c.to_json()).unwrap(), c);
    }

    #[test]
    fn everything_has_a_default() {
        let c = Config::from_json(&json!({"format": 1, "kind": "ryupdm.config"})).unwrap();
        assert_eq!(c, Config::default());
        assert_eq!(
            c.to_json(),
            json!({"format": 1, "kind": "ryupdm.config", "release_branch": "main",
                   "revisions": "letters"})
        );
        // Flags default to optional and revising.
        let d = Decl::from_json(&json!({"type": "text"}), "/p").unwrap();
        assert_eq!((d.required, d.revising), (false, true));
        assert_eq!(
            Config::read(&BTreeMap::<String, Vec<u8>>::new()).unwrap(),
            Config::default()
        );
    }

    #[test]
    fn patterns_match_the_whole_number() {
        let p = Pattern::new("\\d{3}-\\d{4}").unwrap();
        assert!(p.matches("100-0042"));
        assert!(!p.matches("100-0042x"));
        assert!(!p.matches("x100-0042"));
        // Digits are ASCII digits.
        assert!(!p.matches("١٠٠-٠٠٤٢"));
        let alt = Pattern::new("A|B").unwrap();
        assert!(alt.matches("A") && !alt.matches("AB"));
        assert_eq!(Pattern::new("(").unwrap_err().code, Code::InvalidParam);
    }

    #[test]
    fn faults_point_at_their_field() {
        let cases = [
            (
                "/revisions",
                json!({"revisions": "roman"}),
                Code::InvalidDocument,
            ),
            (
                "/release_branch",
                json!({"release_branch": "a..b"}),
                Code::InvalidDocument,
            ),
            (
                "/part_number/pattern",
                json!({"part_number": {"pattern": "("}}),
                Code::InvalidDocument,
            ),
            (
                "/part_number/x",
                json!({"part_number": {"pattern": "x", "x": 1}}),
                Code::InvalidDocument,
            ),
            (
                "/properties/number",
                json!({"properties": {"number": {"type": "string"}}}),
                Code::PropertyInvalid,
            ),
            (
                "/properties/Finish",
                json!({"properties": {"Finish": {"type": "string"}}}),
                Code::PropertyInvalid,
            ),
            (
                "/properties/kind",
                json!({"properties": {"kind": {"type": "string"}}}),
                Code::PropertyInvalid,
            ),
            (
                "/properties/f/type",
                json!({"properties": {"f": {"type": "colour"}}}),
                Code::InvalidDocument,
            ),
            (
                "/properties/f/values",
                json!({"properties": {"f": {"type": "enum", "values": []}}}),
                Code::InvalidDocument,
            ),
            (
                "/properties/f/values",
                json!({"properties": {"f": {"type": "enum", "values": ["a", "a"]}}}),
                Code::InvalidDocument,
            ),
            (
                "/properties/f/dim",
                json!({"properties": {"f": {"type": "quantity", "dim": "mass"}}}),
                Code::InvalidDocument,
            ),
            (
                "/properties/f/required",
                json!({"properties": {"f": {"type": "text", "required": 1}}}),
                Code::InvalidDocument,
            ),
            (
                "/properties/f/x",
                json!({"properties": {"f": {"type": "text", "x": 1}}}),
                Code::InvalidDocument,
            ),
            ("/extra", json!({"extra": 1}), Code::InvalidDocument),
        ];
        for (pointer, fields, code) in cases {
            let mut v = json!({"format": 1, "kind": "ryupdm.config"});
            for (k, x) in fields.as_object().unwrap() {
                v[k] = x.clone();
            }
            let e = Config::from_json(&v).unwrap_err();
            assert_eq!(
                (e.code, e.details["pointer"].as_str()),
                (code, Some(pointer)),
                "{v}"
            );
        }
        let newer = json!({"format": FORMAT + 1, "kind": "ryupdm.config"});
        assert_eq!(
            Config::from_json(&newer).unwrap_err().code,
            Code::FormatTooNew
        );
    }

    #[test]
    fn approvals_need_format_2_and_write_it() {
        let rules = json!({"rules": [{"count": 1, "from": ["alice", "bob"], "parts": ["*"]}]});
        let v = json!({"approvals": rules, "format": 2, "kind": "ryupdm.config",
                       "release_branch": "main", "revisions": "letters"});
        let c = Config::from_json(&v).unwrap();
        assert_eq!(c.approvals.as_ref().unwrap().rules[0].count, 1);
        assert_eq!(c.format(), 2);
        assert_eq!(c.to_json(), v);
        // Without approvals it stays at format 1, whatever was read.
        let mut plain = c.clone();
        plain.approvals = None;
        assert_eq!(plain.to_json()["format"], 1);
        let read2 = Config::from_json(&json!({"format": 2, "kind": "ryupdm.config"})).unwrap();
        assert_eq!(read2.to_json()["format"], 1);
        // A format 1 file can't hold them.
        let mut old = v.clone();
        old["format"] = json!(1);
        let e = Config::from_json(&old).unwrap_err();
        assert_eq!(
            (e.code, e.details["pointer"].as_str()),
            (Code::InvalidDocument, Some("/approvals"))
        );
        // Their faults are approval_rule_invalid.
        let mut bad = v;
        bad["approvals"]["rules"][0]["count"] = json!(3);
        let e = Config::from_json(&bad).unwrap_err();
        assert_eq!(
            (e.code, e.details["pointer"].as_str()),
            (Code::ApprovalRuleInvalid, Some("/approvals/rules/0/count"))
        );
    }

    #[test]
    fn branch_names_follow_git() {
        for ok in ["main", "release/v1", "dev-2", "a.b"] {
            assert!(branch_name(ok), "{ok}");
        }
        for bad in [
            "", "-x", "a b", "a..b", "a//b", "x.lock", "a~1", "x/", ".x", "a/.b", "@", "a@{1}",
        ] {
            assert!(!branch_name(bad), "{bad}");
        }
    }

    #[test]
    fn core_properties_come_first() {
        let c = Config::from_json(&full()).unwrap();
        let names: Vec<String> = c.decls().into_iter().map(|(n, _)| n).collect();
        assert_eq!(
            names,
            [
                "number",
                "name",
                "description",
                "material",
                "uom",
                "make_buy",
                "amount",
                "role",
                "finish",
                "mass",
                "supplier_ref"
            ]
        );
        assert!(c.decl("number").unwrap().required);
        assert!(!c.decl("description").unwrap().revising);
        assert_eq!(c.decl("nothing"), None);
    }

    /// #2261: a core property added after the first six goes in [`LATER`],
    /// or projects that declared the name before stop reading.
    #[test]
    fn a_core_property_added_later_yields_to_a_projects_own() {
        let first: Vec<&str> = CORE.into_iter().filter(|n| !LATER.contains(n)).collect();
        assert_eq!(
            first,
            [
                "number",
                "name",
                "description",
                "material",
                "uom",
                "make_buy"
            ]
        );
        assert!(LATER.iter().all(|n| CORE.contains(n)));
        let of = |name: &str| {
            Config::from_json(&json!({"format": 1, "kind": KIND,
                                      "properties": {name: {"type": "string"}}}))
        };
        for name in LATER {
            let c = of(name).unwrap();
            assert_eq!(c.to_json()["properties"][name]["type"], "string");
            // A command doesn't newly declare one; it may change one there.
            let e = declare_name(&Config::default(), name, "/x").unwrap_err();
            assert_eq!(e.code, Code::PropertyInvalid);
            declare_name(&c, name, "/x").unwrap();
        }
        for name in first {
            assert_eq!(of(name).unwrap_err().code, Code::PropertyInvalid);
        }
    }

    #[test]
    fn ryuedas_package_formats_need_format_9() {
        use crate::package::Format;
        let c = Config {
            packages: Some(vec![Format::Bom, Format::Fab]),
            ..Config::default()
        };
        assert_eq!(c.format(), 9);
        let v = c.to_json();
        assert_eq!(v["packages"]["formats"], json!(["bom", "fab"]));
        assert_eq!(Config::from_json(&v).unwrap().packages, c.packages);
        let mut old = v.clone();
        old["format"] = json!(8);
        let e = Config::from_json(&old).unwrap_err();
        assert_eq!(e.details["pointer"], "/packages");
        // The plain formats stay at 4.
        let plain = Config {
            packages: Some(vec![Format::Bom]),
            ..Config::default()
        };
        assert_eq!(plain.format(), 4);
    }

    #[test]
    fn packages_are_the_default_unless_written_and_need_format_4() {
        let c = Config::default();
        assert_eq!(
            c.package_formats(),
            crate::package::Format::DEFAULT.to_vec()
        );
        let set = Config {
            packages: Some(vec![
                crate::package::Format::Dxf,
                crate::package::Format::Step,
            ]),
            ..Config::default()
        };
        let v = set.to_json();
        assert_eq!(
            (v["format"].clone(), v["packages"].clone()),
            (json!(4), json!({"formats": ["dxf", "step"]}))
        );
        assert_eq!(Config::from_json(&v).unwrap(), set);
        let mut old = v.clone();
        old["format"] = json!(3);
        assert_eq!(
            Config::from_json(&old).unwrap_err().details["pointer"],
            json!("/packages")
        );
        let mut unknown = v.clone();
        unknown["packages"]["formats"] = json!(["step", "stl"]);
        let e = Config::from_json(&unknown).unwrap_err();
        assert_eq!(
            (e.code, &e.details["pointer"]),
            (Code::PackagesFormatUnknown, &json!("/packages/formats/1"))
        );
    }

    #[test]
    fn bump_is_none_unless_written_and_needs_format_2() {
        let c = Config::default();
        assert_eq!(c.bump, Bump::None);
        assert!(c.to_json().get("dependencies").is_none());
        assert_eq!(c.format(), 1);
        let pr = Config {
            bump: Bump::Pr,
            ..Config::default()
        };
        let v = pr.to_json();
        assert_eq!(v["format"], 2);
        assert_eq!(v["dependencies"], json!({"bump": "pr"}));
        assert_eq!(Config::from_json(&v).unwrap(), pr);
        // Spelled out as none, it reads as none (and is written as nothing).
        let mut none = v.clone();
        none["dependencies"]["bump"] = json!("none");
        assert_eq!(Config::from_json(&none).unwrap(), Config::default());
        let mut bad = v.clone();
        bad["dependencies"]["bump"] = json!("push");
        let e = Config::from_json(&bad).unwrap_err();
        assert_eq!(
            (e.code, e.details["pointer"].as_str()),
            (Code::InvalidDocument, Some("/dependencies/bump"))
        );
        let mut extra = v.clone();
        extra["dependencies"]["when"] = json!("weekly");
        let e = Config::from_json(&extra).unwrap_err();
        assert_eq!(e.details["pointer"], "/dependencies/when");
        let mut old = v;
        old["format"] = json!(1);
        let e = Config::from_json(&old).unwrap_err();
        assert_eq!(e.details["pointer"], "/dependencies");
    }

    #[test]
    fn teams_and_revoked_keys_need_format_3_and_write_it() {
        let rules = json!({"rules": [{"count": 1, "from": ["@acme/qa"], "parts": ["*"]}]});
        let v = json!({"approvals": rules, "format": 3, "kind": "ryupdm.config"});
        let c = Config::from_json(&v).unwrap();
        assert_eq!(c.format(), 3);
        assert_eq!(c.to_json()["format"], 3);
        let mut old = v.clone();
        old["format"] = json!(2);
        let e = Config::from_json(&old).unwrap_err();
        assert_eq!(e.details["pointer"], "/approvals/rules/0/from/0");
        // Logins alone stay at format 2.
        let plain = json!({"approvals": {"rules": [{"count": 1, "from": ["alice"], "parts": ["*"]}]},
                           "format": 3, "kind": "ryupdm.config"});
        assert_eq!(Config::from_json(&plain).unwrap().to_json()["format"], 2);
    }
    #[test]
    fn eco_rules_and_self_need_format_8_and_ryuplm() {
        let v = json!({"format": 8, "kind": "ryupdm.config", "release_branch": "main",
            "revisions": "letters",
            "approvals": {"self": true, "rules": [
                {"count": 1, "from": ["alice"], "parts": ["*"]},
                {"count": 1, "from": ["alice"], "parts": ["*"], "priority": ["high", "critical"]}]}});
        let c = Config::from_json_in(&v, "ryuplm").unwrap();
        let a = c.approvals.as_ref().unwrap();
        assert!(a.self_approval);
        assert_eq!(c.format(), 8);
        assert_eq!(c.to_json(), v);
        // Format 7 holds neither.
        let mut old = v.clone();
        old["format"] = json!(7);
        let e = Config::from_json_in(&old, "ryuplm").unwrap_err();
        assert_eq!(
            (e.code, e.details["pointer"].as_str()),
            (Code::InvalidDocument, Some("/approvals/self"))
        );
        old["approvals"].as_object_mut().unwrap().remove("self");
        let e = Config::from_json_in(&old, "ryuplm").unwrap_err();
        assert_eq!(e.details["pointer"], "/approvals/rules/1/priority");
        // Only ryuplm takes them.
        for product in ["ryucad", "ryueda"] {
            let e = Config::from_json_in(&v, product).unwrap_err();
            assert_eq!(
                (e.code, e.details["pointer"].as_str()),
                (Code::InvalidDocument, Some("/approvals/self")),
                "{product}"
            );
        }
        // Release rules alone stay at the format they need.
        let plain = json!({"format": 2, "kind": "ryupdm.config",
            "approvals": {"rules": [{"count": 1, "from": ["alice"], "parts": ["*"]}]}});
        assert_eq!(Config::from_json_in(&plain, "ryuplm").unwrap().format(), 2);
        // self: false reads, and is written as no key.
        let mut off = v.clone();
        off["approvals"]["self"] = json!(false);
        let c = Config::from_json_in(&off, "ryuplm").unwrap();
        assert!(c.to_json()["approvals"].get("self").is_none());
        let mut bad = v.clone();
        bad["approvals"]["self"] = json!("yes");
        let e = Config::from_json_in(&bad, "ryuplm").unwrap_err();
        assert_eq!(
            (e.code, e.details["pointer"].as_str()),
            (Code::ApprovalRuleInvalid, Some("/approvals/self"))
        );
    }

    #[test]
    fn eco_schemes_and_eco_required_need_format_8_and_ryuplm() {
        let v = json!({"format": 8, "kind": "ryupdm.config",
            "release_branch": "main", "revisions": "letters",
            "eco": {"required": true},
            "part_number": {"schemes": [
                {"name": "eco", "kind": "eco", "pattern": "ECO-\\d{5}", "next": "ECO-{seq:5}"}]}});
        let c = Config::from_json_in(&v, "ryuplm").unwrap();
        assert!(c.eco_required);
        assert_eq!(c.schemes[0].kind, SchemeKind::Eco);
        assert_eq!(c.format(), 8);
        assert_eq!(c.to_json(), v);
        let mut old = v.clone();
        old["format"] = json!(7);
        let e = Config::from_json_in(&old, "ryuplm").unwrap_err();
        assert_eq!(e.details["pointer"], "/eco");
        old.as_object_mut().unwrap().remove("eco");
        let e = Config::from_json_in(&old, "ryuplm").unwrap_err();
        assert_eq!(e.details["pointer"], "/part_number/schemes/0/kind");
        for product in ["ryucad", "ryueda"] {
            let e = Config::from_json_in(&v, product).unwrap_err();
            assert_eq!(e.details["pointer"], "/eco", "{product}");
        }
        let mut s = v.clone();
        s.as_object_mut().unwrap().remove("eco");
        let e = Config::from_json_in(&s, "ryucad").unwrap_err();
        assert_eq!(e.details["pointer"], "/part_number/schemes/0/kind");
        let mut off = c.clone();
        off.eco_required = false;
        assert!(off.to_json().get("eco").is_none());
        assert_eq!(off.format(), 8, "the ECO scheme still needs 8");
        let mut bad = v.clone();
        bad["eco"] = json!({"required": "yes"});
        let e = Config::from_json_in(&bad, "ryuplm").unwrap_err();
        assert_eq!(e.details["pointer"], "/eco/required");
    }

    #[test]
    fn document_schemes_need_format_7_and_write_it() {
        let v = json!({"format": 7, "kind": "ryupdm.config", "release_branch": "main", "revisions": "letters",
            "part_number": {"schemes": [
                {"name": "mech", "pattern": "MECH-\\d{5}", "next": "MECH-{seq:5}"},
                {"name": "doc", "kind": "document", "pattern": "DOC-\\d{4}", "next": "DOC-{seq:4}"}]}});
        let c = Config::from_json(&v).unwrap();
        assert_eq!(c.schemes[0].kind, SchemeKind::Item);
        assert_eq!(c.schemes[1].kind, SchemeKind::Document);
        assert_eq!(c.format(), 7);
        let back = c.to_json();
        assert_eq!(back["part_number"]["schemes"][1]["kind"], "document");
        assert!(
            back["part_number"]["schemes"][0].get("kind").is_none(),
            "item is unwritten"
        );
        assert_eq!(Config::from_json(&back).unwrap(), c);
        // Item schemes alone stay format 5; a document scheme at 6 is refused.
        let mut six = v.clone();
        six["format"] = json!(6);
        let e = Config::from_json(&six).unwrap_err();
        assert_eq!(e.details["pointer"], "/part_number/schemes/1/kind");
        let mut items_only = c.clone();
        items_only.schemes.truncate(1);
        assert_eq!(items_only.format(), 5);
        let mut bad = v.clone();
        bad["part_number"]["schemes"][1]["kind"] = json!("drawing");
        assert_eq!(
            Config::from_json(&bad).unwrap_err().details["pointer"],
            "/part_number/schemes/1/kind"
        );
    }

    #[test]
    fn schemes_need_format_5_and_write_it() {
        let v = json!({
            "format": 5, "kind": "ryupdm.config",
            "part_number": {"schemes": [
                {"name": "mech", "class": "machined", "pattern": "MECH-\\d{5}", "next": "MECH-{seq:5}"},
                {"name": "legacy", "pattern": "[0-9]{3}-[0-9]{4}"}
            ]}
        });
        let c = Config::from_json(&v).unwrap();
        assert_eq!(c.pattern, None);
        assert_eq!(c.schemes.len(), 2);
        let mech = &c.schemes[0];
        assert_eq!(
            (mech.name.as_str(), mech.class.as_deref()),
            ("mech", Some("machined"))
        );
        assert!(mech.pattern.matches("MECH-00042"));
        assert_eq!(mech.next.as_ref().unwrap().fill(42), "MECH-00042");
        assert_eq!(mech.next.as_ref().unwrap().read("MECH-00042"), Some(42));
        assert_eq!(mech.next.as_ref().unwrap().read("MECH-0042"), None);
        assert_eq!(c.format(), 5);
        assert_eq!(Config::from_json(&c.to_json()).unwrap(), c);
        // Older formats refuse them; a pattern and schemes together are refused.
        let mut old = v.clone();
        old["format"] = json!(4);
        assert_eq!(
            Config::from_json(&old).unwrap_err().details["pointer"],
            "/part_number/schemes"
        );
        let both = json!({"format": 5, "kind": "ryupdm.config",
            "part_number": {"pattern": "x", "schemes": []}});
        assert_eq!(
            Config::from_json(&both).unwrap_err().details["pointer"],
            "/part_number"
        );
        for (bad, at) in [
            (
                json!([{"name": "a", "pattern": "("}]),
                "/part_number/schemes/0/pattern",
            ),
            (
                json!([{"name": "a", "pattern": "x"}, {"name": "a", "pattern": "y"}]),
                "/part_number/schemes/1/name",
            ),
            (
                json!([{"name": "A b", "pattern": "x"}]),
                "/part_number/schemes/0/name",
            ),
            (
                json!([{"name": "a", "pattern": "x", "next": "X-{seq:0}"}]),
                "/part_number/schemes/0/next",
            ),
            (
                json!([{"name": "a", "pattern": "x", "next": "X-{seq:3}{seq:3}"}]),
                "/part_number/schemes/0/next",
            ),
            (
                json!([{"name": "a", "pattern": "x", "next": "X-123"}]),
                "/part_number/schemes/0/next",
            ),
            (
                json!([{"name": "a", "pattern": "x", "z": 1}]),
                "/part_number/schemes/0/z",
            ),
        ] {
            let v = json!({"format": 5, "kind": "ryupdm.config", "part_number": {"schemes": bad}});
            let e = Config::from_json(&v).unwrap_err();
            assert_eq!(e.details["pointer"], at, "{e:?}");
        }
    }

    #[test]
    fn a_config_without_schemes_writes_as_before() {
        let v = json!({"format": 1, "kind": "ryupdm.config", "part_number": {"pattern": "\\d+"},
            "release_branch": "main", "revisions": "letters"});
        let c = Config::from_json(&v).unwrap();
        assert!(c.schemes.is_empty());
        assert_eq!(c.to_json(), v);
    }

    #[test]
    fn the_ledger_needs_format_6_and_writes_it() {
        let with_schemes = json!({"format": 6, "kind": "ryupdm.config", "release_branch": "main",
            "revisions": "letters", "part_number": {"ledger": true,
            "schemes": [{"name": "mech", "next": "MECH-{seq:5}", "pattern": "MECH-\\d{5}"}]}});
        let alone = json!({"format": 6, "kind": "ryupdm.config", "release_branch": "main",
            "revisions": "letters", "part_number": {"ledger": true}});
        let beside_a_pattern = json!({"format": 6, "kind": "ryupdm.config", "release_branch": "main",
            "revisions": "letters", "part_number": {"ledger": true, "pattern": "\\d+"}});
        for v in [&with_schemes, &alone, &beside_a_pattern] {
            let c = Config::from_json(v).unwrap();
            assert!(c.ledger, "{v}");
            assert_eq!(c.format(), 6);
            assert_eq!(&c.to_json(), v);
        }
        // An older format refuses it, and it is true or false.
        let mut old = with_schemes.clone();
        old["format"] = json!(5);
        assert_eq!(
            Config::from_json(&old).unwrap_err().details["pointer"],
            "/part_number/ledger"
        );
        let mut bad = alone.clone();
        bad["part_number"]["ledger"] = json!("yes");
        assert_eq!(
            Config::from_json(&bad).unwrap_err().details["pointer"],
            "/part_number/ledger"
        );
        // Off is written as nothing, at the lowest format.
        let mut off = alone.clone();
        off["part_number"]["ledger"] = json!(false);
        let c = Config::from_json(&off).unwrap();
        assert!(!c.ledger);
        assert_eq!(
            c.to_json(),
            json!({"format": 1, "kind": "ryupdm.config", "release_branch": "main", "revisions": "letters"})
        );
        // An empty part_number still needs its pattern.
        assert!(
            Config::from_json(&json!({"format": 6, "kind": "ryupdm.config", "part_number": {}}))
                .is_err()
        );
    }
}
