//! IPC-2581 read from any writer (revisions A, B and C; ryueda 11.E,
//! design 1145), written from the IPC-2581 Consortium's public schema and
//! files observed (Allegro 16.6 to 17.4, OrCAD X 24.1, Zuken CR5000,
//! KiCad 10); no other reader was read. Everything in nanometres and
//! millidegrees, exact where the file's decimals allow, a finer decimal
//! rounded half to even and counted.
//!
//! Elements are matched by their local name, so revision A's prefixed
//! files and the unprefixed ones read alike.

use std::collections::BTreeMap;

pub mod dict;
pub mod geom;
#[cfg(any(test, feature = "testing"))]
pub mod samples;
pub mod step;

/// The most bytes a file may hold.
pub const MAX_BYTES: usize = 512 << 20;
/// The most XML nodes a file may hold.
pub const MAX_ELEMENTS: usize = 50_000_000;

/// The deepest nesting of elements read. Every writer's files nest a few
/// dozen deep; the readers below recurse into some elements (a
/// `UserSpecial` in a `UserSpecial`), so a hostile file is refused before
/// it can exhaust the stack.
pub const MAX_DEPTH: usize = 256;

/// IPC-2581's namespace.
pub const NAMESPACE: &str = "http://webstds.ipc.org/2581";

/// The largest length read, in nanometres (about 1.1 km).
const MAX_NM: i128 = 1 << 40;

/// What a file says, in nanometres and millidegrees.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Doc {
    /// `IPC-2581@revision` (`A`, `B`, `C`), or none (Zuken's).
    pub revision: Option<String>,
    /// `SoftwarePackage`'s vendor, name and revision, or
    /// `HistoryRecord@software` as the name alone.
    pub software: Option<(String, String, String)>,
    /// `CadHeader@units`, millimetres when the file names none.
    pub units: Option<Units>,
    pub dict: dict::Dictionaries,
    pub layers: Vec<step::Layer>,
    /// Every `Layer`'s name in the file's order (`layers` is in stack
    /// order).
    pub layer_order: Vec<String>,
    pub stackup: Vec<step::StackupLayer>,
    pub step: step::Step,
    /// Lengths rounded to a nanometre: how many, and the largest
    /// difference in picometres.
    pub rounded: (usize, i64),
    /// Arcs whose start and end are more than a micrometre apart in
    /// radius: how many, and the largest difference in nanometres.
    pub arcs: (usize, i64),
    /// Elements this reader passes over (`Text`, `Octagon`), by name and
    /// count, so an import can say what it lost.
    pub unknown: BTreeMap<String, usize>,
}

/// Why a file was not read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParseError {
    /// `not_xml`, `not_ipc2581`, `too_large`, `missing`, `number`, `reference`.
    pub reason: &'static str,
    pub message: String,
    /// The element's line, from 1, when known.
    pub line: Option<u32>,
}

impl std::fmt::Display for ParseError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self.line {
            Some(l) => write!(f, "line {l}: {}", self.message),
            None => f.write_str(&self.message),
        }
    }
}

impl std::error::Error for ParseError {}

impl ParseError {
    pub(crate) fn new(reason: &'static str, message: impl Into<String>) -> ParseError {
        ParseError {
            reason,
            message: message.into(),
            line: None,
        }
    }

    /// The same error at `node`'s line, unless it has one already.
    pub(crate) fn at(mut self, node: roxmltree::Node) -> ParseError {
        if self.line.is_none() {
            self.line = Some(line(node));
        }
        self
    }
}

/// `node`'s line, from 1.
pub(crate) fn line(node: roxmltree::Node) -> u32 {
    node.document().text_pos_at(node.range().start).row
}

/// A length's unit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Units {
    Millimeter,
    Inch,
    Micron,
}

impl Units {
    /// `CadHeader@units` and the like.
    pub fn from_attr(s: &str) -> Option<Units> {
        match s.trim().to_ascii_uppercase().as_str() {
            "MILLIMETER" | "MM" => Some(Units::Millimeter),
            "INCH" => Some(Units::Inch),
            "MICRON" => Some(Units::Micron),
            _ => None,
        }
    }

    /// Nanometres per unit, exactly.
    fn nm_per_unit(self) -> i128 {
        match self {
            Units::Millimeter => 1_000_000,
            Units::Inch => 25_400_000,
            Units::Micron => 1_000,
        }
    }
}

/// A decimal in `u` as nanometres: exact when it is, else rounded half
/// to even and counted in `rounded` (how many, and the largest
/// difference in picometres). An exponent (`1e-3`) is read too.
pub fn length(s: &str, u: Units, rounded: &mut (usize, i64)) -> Result<i64, ParseError> {
    fixed(s, u.nm_per_unit(), rounded)
}

/// An angle in degrees as millidegrees, rounded half to even.
pub fn angle(s: &str) -> Result<i64, ParseError> {
    fixed(s, 1_000, &mut (0, 0))
}

/// A decimal times `per_unit`, rounded half to even to an integer, within
/// ±2^40; `rounded` counts the inexact ones (and the largest difference
/// in thousandths).
pub(crate) fn fixed(
    s: &str,
    per_unit: i128,
    rounded: &mut (usize, i64),
) -> Result<i64, ParseError> {
    let bad = || ParseError::new("number", format!("not a number: {s:?}"));
    let t = s.trim();
    let (neg, t) = match t.as_bytes().first() {
        Some(b'-') => (true, &t[1..]),
        Some(b'+') => (false, &t[1..]),
        _ => (false, t),
    };
    let (mant, exp) = match t.find(['e', 'E']) {
        Some(i) => (&t[..i], Some(&t[i + 1..])),
        None => (t, None),
    };
    let exp: i32 = match exp {
        None => 0,
        Some(e) => {
            let digits = e.strip_prefix(['-', '+']).unwrap_or(e);
            if digits.is_empty() || digits.len() > 4 || !digits.bytes().all(|b| b.is_ascii_digit())
            {
                return Err(bad());
            }
            e.parse().map_err(|_| bad())?
        }
    };
    let (int, frac) = mant.split_once('.').unwrap_or((mant, ""));
    let digit = |s: &str| s.bytes().all(|b| b.is_ascii_digit());
    if (int.is_empty() && frac.is_empty()) || !digit(int) || !digit(frac) {
        return Err(bad());
    }
    let frac = frac.trim_end_matches('0');
    let joined = format!("{int}{frac}");
    let digits = joined.trim_start_matches('0');
    if digits.len() > 30 {
        return Err(bad());
    }
    let n: i128 = if digits.is_empty() {
        0
    } else {
        digits.parse().map_err(|_| bad())?
    };
    // The value is n · 10^scale units; num is it in nm · 10^-scale.
    let scale = exp - frac.len() as i32;
    let num = n * per_unit;
    let nm = if num == 0 {
        0
    } else if scale >= 0 {
        if scale > 30 {
            return Err(bad());
        }
        num.checked_mul(10i128.pow(scale as u32)).ok_or_else(bad)?
    } else {
        let mut k = (-scale) as u32;
        let mut num = num;
        // Digits beyond 10^-35 only break ties: fold them into `sticky`.
        let mut sticky = false;
        if k > 35 {
            let drop = k - 35;
            if drop > 38 {
                sticky = true;
                num = 0;
            } else {
                let d = 10i128.pow(drop);
                sticky = num % d != 0;
                num /= d;
            }
            k = 35;
        }
        let den = 10i128.pow(k);
        let (q, r) = (num / den, num % den);
        let up = 2 * r > den || (2 * r == den && (sticky || q % 2 == 1));
        let q = if up { q + 1 } else { q };
        if r != 0 || sticky {
            let diff = (num - q * den).abs();
            let pm = (diff * 1000 / den) as i64;
            rounded.0 += 1;
            rounded.1 = rounded.1.max(pm);
        }
        q
    };
    if nm > MAX_NM {
        return Err(bad());
    }
    Ok(if neg { -(nm as i64) } else { nm as i64 })
}

/// An element's local name.
pub(crate) fn name<'a>(n: roxmltree::Node<'a, '_>) -> &'a str {
    n.tag_name().name()
}

/// What reading carries along: the units in force, what was rounded or
/// passed over, and the dictionaries' pens and fills for references.
pub(crate) struct Cx {
    pub units: Units,
    pub rounded: (usize, i64),
    pub arcs: (usize, i64),
    pub unknown: BTreeMap<String, usize>,
    pub lines: BTreeMap<String, dict::LineDesc>,
    pub fills: BTreeMap<String, dict::Fill>,
}

impl Cx {
    pub fn new(units: Units) -> Cx {
        Cx {
            units,
            rounded: (0, 0),
            arcs: (0, 0),
            unknown: BTreeMap::new(),
            lines: BTreeMap::new(),
            fills: BTreeMap::new(),
        }
    }

    /// A required length attribute.
    pub fn len(&mut self, n: roxmltree::Node, attr: &str) -> Result<i64, ParseError> {
        let v = n.attribute(attr).ok_or_else(|| {
            ParseError::new("missing", format!("a {} with no {attr}", name(n))).at(n)
        })?;
        length(v, self.units, &mut self.rounded).map_err(|e| e.at(n))
    }

    /// An optional length attribute, `default` when absent.
    pub fn len_or(
        &mut self,
        n: roxmltree::Node,
        attr: &str,
        default: i64,
    ) -> Result<i64, ParseError> {
        match n.attribute(attr) {
            Some(_) => self.len(n, attr),
            None => Ok(default),
        }
    }

    /// An `xsd:boolean` attribute (`true`, `false`, `1`, `0`), in any
    /// case: revision A's Allegro files write `TRUE`.
    pub fn boolean(&mut self, n: roxmltree::Node, attr: &str) -> Result<Option<bool>, ParseError> {
        let v = n.attribute(attr).map(|v| v.trim().to_ascii_lowercase());
        match v.as_deref() {
            None => Ok(None),
            Some("true" | "1") => Ok(Some(true)),
            Some("false" | "0") => Ok(Some(false)),
            Some(v) => {
                Err(ParseError::new("number", format!("{attr}={v:?} is not a boolean")).at(n))
            }
        }
    }

    /// An element passed over, counted.
    pub fn unknown(&mut self, name: &str) {
        *self.unknown.entry(name.to_owned()).or_default() += 1;
    }
}

/// The first child element of `node` with the local name `name`.
pub(crate) fn child<'a, 'i>(
    node: roxmltree::Node<'a, 'i>,
    name: &str,
) -> Option<roxmltree::Node<'a, 'i>> {
    node.children()
        .find(|c| c.is_element() && c.tag_name().name() == name)
}

/// An IPC-2581 file of any writer's, read.
pub fn parse(text: &str) -> Result<Doc, ParseError> {
    if text.len() > MAX_BYTES {
        return Err(ParseError::new(
            "too_large",
            format!("{} bytes, more than {MAX_BYTES}", text.len()),
        ));
    }
    let opt = roxmltree::ParsingOptions {
        nodes_limit: MAX_ELEMENTS as u32,
        ..Default::default()
    };
    let xml = roxmltree::Document::parse_with_options(text, opt).map_err(|e| ParseError {
        reason: if matches!(e, roxmltree::Error::NodesLimitReached) {
            "too_large"
        } else {
            "not_xml"
        },
        message: e.to_string(),
        line: Some(e.pos().row),
    })?;
    let root = xml.root_element();
    // Its depth, walked with a stack of our own.
    let mut stack = vec![(root, 1usize)];
    while let Some((n, d)) = stack.pop() {
        if d > MAX_DEPTH {
            return Err(ParseError::new(
                "too_large",
                format!("elements nest more than {MAX_DEPTH} deep"),
            )
            .at(n));
        }
        stack.extend(n.children().filter(|c| c.is_element()).map(|c| (c, d + 1)));
    }
    let ns = root.tag_name().namespace();
    if root.tag_name().name() != "IPC-2581" || !matches!(ns, None | Some(NAMESPACE)) {
        return Err(ParseError::new(
            "not_ipc2581",
            format!("the root is {:?}, not IPC-2581", root.tag_name().name()),
        )
        .at(root));
    }
    let mut doc = Doc {
        revision: root.attribute("revision").map(|r| r.trim().to_owned()),
        ..Doc::default()
    };
    if let Some(h) = child(root, "HistoryRecord") {
        let package = h
            .descendants()
            .find(|n| n.is_element() && n.tag_name().name() == "SoftwarePackage");
        let attr = |n: roxmltree::Node, a: &str| n.attribute(a).unwrap_or("").trim().to_owned();
        doc.software = match package {
            Some(p) => Some((attr(p, "vendor"), attr(p, "name"), attr(p, "revision"))),
            None => h
                .attribute("software")
                .map(|s| (String::new(), s.trim().to_owned(), String::new())),
        };
    }
    if let Some(units) = child(root, "Ecad")
        .and_then(|e| child(e, "CadHeader"))
        .and_then(|h| h.attribute("units"))
    {
        doc.units = Some(
            Units::from_attr(units)
                .ok_or_else(|| ParseError::new("number", format!("unknown units {units:?}")))?,
        );
    }
    let mut cx = Cx::new(doc.units.unwrap_or(Units::Millimeter));
    if let Some(content) = child(root, "Content") {
        doc.dict = dict::read(&mut cx, content)?;
    }
    if let Some(ecad) = child(root, "Ecad") {
        let header = child(ecad, "CadHeader");
        if let Some(cad) = child(ecad, "CadData") {
            doc.layers = step::layers(cad)?;
            doc.layer_order = doc.layers.iter().map(|l| l.name.clone()).collect();
            let specs = step::specs(&mut cx, header);
            doc.stackup = step::stackup(&mut cx, &specs, cad)?;
            step::in_stack_order(&mut doc.layers, &doc.stackup);
            doc.step = step::step(&mut cx, &specs, cad)?;
        }
    }
    doc.rounded = cx.rounded;
    doc.arcs = cx.arcs;
    doc.unknown = cx.unknown;
    Ok(doc)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nesting_deeper_than_any_writer_is_refused_not_recursed() {
        // UserSpecial in UserSpecial, as deep as a few hundred KB allows:
        // drawn() would recurse once a level.
        let depth = 20_000;
        let text = format!(
            r#"<IPC-2581 revision="C" xmlns="http://webstds.ipc.org/2581"><Content><DictionaryUser units="MILLIMETER"><EntryUser id="U"><UserSpecial>{}{}</UserSpecial></EntryUser></DictionaryUser></Content></IPC-2581>"#,
            "<UserSpecial>".repeat(depth),
            "</UserSpecial>".repeat(depth)
        );
        let e = parse(&text).unwrap_err();
        assert_eq!(e.reason, "too_large", "{e:?}");
    }

    #[test]
    fn lengths_are_exact_in_every_unit_and_finer_decimals_are_counted() {
        let mut r = (0, 0);
        assert_eq!(length("1.650", Units::Inch, &mut r).unwrap(), 41_910_000);
        assert_eq!(length("-0.05", Units::Millimeter, &mut r).unwrap(), -50_000);
        assert_eq!(length("12.5", Units::Micron, &mut r).unwrap(), 12_500);
        assert_eq!(length("+3.", Units::Millimeter, &mut r).unwrap(), 3_000_000);
        assert_eq!(length(".25", Units::Millimeter, &mut r).unwrap(), 250_000);
        assert_eq!(length("0", Units::Inch, &mut r).unwrap(), 0);
        assert_eq!(r, (0, 0));
        assert_eq!(length("0.0000001", Units::Millimeter, &mut r).unwrap(), 0);
        assert_eq!(r, (1, 100));
        // Half to even: 0.5 nm down, 1.5 nm up, 2.5 nm down.
        assert_eq!(length("0.0000005", Units::Millimeter, &mut r).unwrap(), 0);
        assert_eq!(length("0.0000015", Units::Millimeter, &mut r).unwrap(), 2);
        assert_eq!(length("0.0000025", Units::Millimeter, &mut r).unwrap(), 2);
        assert_eq!(length("-0.0000015", Units::Millimeter, &mut r).unwrap(), -2);
        // A tie broken by a far digit.
        let tie = format!("0.0000025{}1", "0".repeat(20));
        assert_eq!(length(&tie, Units::Millimeter, &mut r).unwrap(), 3);
        assert_eq!(r.0, 6);
        assert_eq!(r.1, 500);
        assert_eq!(length("1e-3", Units::Millimeter, &mut r).unwrap(), 1_000);
        assert_eq!(length("2.5E2", Units::Micron, &mut r).unwrap(), 250_000);
        assert_eq!(length("1e-9999", Units::Millimeter, &mut r).unwrap(), 0);
        for bad in [
            "1.2.3", "", "-", ".", "e3", "1e", "1e+", "1ee3", "0x10", " 1 2", "1e99", "1e99999",
        ] {
            assert!(length(bad, Units::Inch, &mut r).is_err(), "{bad:?}");
        }
        // About a kilometre is the limit.
        assert!(length("1000000", Units::Millimeter, &mut r).is_ok());
        assert!(length("2000000", Units::Millimeter, &mut r).is_err());
        assert!(length(&"9".repeat(31), Units::Millimeter, &mut r).is_err());
    }

    #[test]
    fn only_ipc2581_is_read() {
        let e = parse("<root/>").unwrap_err();
        assert_eq!(e.reason, "not_ipc2581");
        assert_eq!(e.line, Some(1));
        let e = parse(r#"<IPC-2581 xmlns="urn:other"/>"#).unwrap_err();
        assert_eq!(e.reason, "not_ipc2581");
        let d = parse(
            r#"<IPC-2581 revision="B" xmlns="http://webstds.ipc.org/2581"><Ecad name="x"><CadHeader units="INCH"/></Ecad></IPC-2581>"#,
        )
        .unwrap();
        assert_eq!(d.revision.as_deref(), Some("B"));
        assert_eq!(d.units, Some(Units::Inch));
        // Zuken's: no namespace, no revision.
        let d = parse("<IPC-2581><Ecad/></IPC-2581>").unwrap();
        assert_eq!(d.revision, None);
        assert_eq!(d.units, None);
        // Revision A's prefixed elements.
        let d = parse(
            r#"<i:IPC-2581 revision="A" xmlns:i="http://webstds.ipc.org/2581"><i:HistoryRecord software="Allegro"/><i:Ecad><i:CadHeader units="MICRON"/></i:Ecad></i:IPC-2581>"#,
        )
        .unwrap();
        assert_eq!(d.units, Some(Units::Micron));
        assert_eq!(
            d.software,
            Some((String::new(), "Allegro".into(), String::new()))
        );
        let e = parse("<IPC-2581").unwrap_err();
        assert_eq!(e.reason, "not_xml");
        let e =
            parse(r#"<IPC-2581><Ecad><CadHeader units="FURLONG"/></Ecad></IPC-2581>"#).unwrap_err();
        assert_eq!(e.reason, "number");
    }

    #[test]
    fn booleans_read_in_any_case_and_nothing_else() {
        let doc =
            roxmltree::Document::parse(r#"<a t="TRUE" f="False" o="1" z=" 0 " y="yes"/>"#).unwrap();
        let n = doc.root_element();
        let mut cx = Cx::new(Units::Millimeter);
        assert_eq!(cx.boolean(n, "t").unwrap(), Some(true));
        assert_eq!(cx.boolean(n, "f").unwrap(), Some(false));
        assert_eq!(cx.boolean(n, "o").unwrap(), Some(true));
        assert_eq!(cx.boolean(n, "z").unwrap(), Some(false));
        assert_eq!(cx.boolean(n, "none").unwrap(), None);
        assert_eq!(cx.boolean(n, "y").unwrap_err().reason, "number");
    }

    #[test]
    fn the_software_comes_from_its_package() {
        let d = parse(
            r#"<IPC-2581 revision="C" xmlns="http://webstds.ipc.org/2581"><HistoryRecord number="1" software="x"><FileRevision fileRevisionId="1"><SoftwarePackage name="Allegro" revision="17.4" vendor="Cadence"/></FileRevision></HistoryRecord></IPC-2581>"#,
        )
        .unwrap();
        assert_eq!(
            d.software,
            Some(("Cadence".into(), "Allegro".into(), "17.4".into()))
        );
    }
}
