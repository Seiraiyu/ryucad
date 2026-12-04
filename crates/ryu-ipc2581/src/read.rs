//! A reader of exactly what this crate writes (one element a line,
//! attributes in double quotes), for its tests, ryueda's and the fuzz
//! target. Not a general reader: the schema check in the devcontainer is
//! the third-party one.

use std::collections::BTreeMap;

/// A `Set`'s net and its polygons', cutouts' and polylines' points.
pub type Set = (Option<String>, Vec<Vec<[i64; 2]>>);

/// What a file says, in nanometres and millidegrees.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Read {
    /// Every `Layer` but the drill layers, in order.
    pub layers: Vec<String>,
    /// Each `Component`: designator, package, `[x, y]`, rotation, mirror.
    pub components: Vec<(String, String, [i64; 2], i64, bool)>,
    /// Each `LogicalNet`'s pins: (designator, pin).
    pub nets: BTreeMap<String, Vec<(String, String)>>,
    /// Each layer's `Set`s: the net, and each polygon, cutout and
    /// polyline in it as its points.
    pub features: BTreeMap<String, Vec<Set>>,
    /// Each drill layer's holes: centre, diameter, plating.
    pub holes: BTreeMap<String, Vec<([i64; 2], i64, String)>>,
}

fn unescape(s: &str) -> String {
    s.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&#9;", "\t")
        .replace("&#10;", "\n")
        .replace("&#13;", "\r")
        .replace("&amp;", "&")
}

/// An element line: its name, attributes and whether it closes itself.
fn element(line: &str) -> Result<(String, BTreeMap<String, String>, bool), String> {
    let inner = line
        .strip_prefix('<')
        .ok_or_else(|| format!("not an element: {line}"))?;
    let (inner, empty) = match inner.strip_suffix("/>") {
        Some(i) => (i, true),
        None => (
            inner
                .strip_suffix('>')
                .ok_or_else(|| format!("unclosed: {line}"))?,
            false,
        ),
    };
    let (name, mut rest) = inner.split_once(' ').unwrap_or((inner, ""));
    let mut attrs = BTreeMap::new();
    while !rest.trim().is_empty() {
        let (k, r) = rest
            .trim_start()
            .split_once("=\"")
            .ok_or_else(|| format!("bad attribute in {line}"))?;
        let (v, r) = r
            .split_once('"')
            .ok_or_else(|| format!("unquoted value in {line}"))?;
        attrs.insert(k.to_owned(), unescape(v));
        rest = r;
    }
    Ok((name.to_owned(), attrs, empty))
}

/// A decimal with at most `places` decimals as an integer of that many.
fn fixed(s: &str, places: usize) -> Result<i64, String> {
    let (neg, s) = s.strip_prefix('-').map_or((false, s), |t| (true, t));
    let (w, f) = s.split_once('.').unwrap_or((s, ""));
    if f.len() > places || w.is_empty() || !(w.bytes().chain(f.bytes()).all(|b| b.is_ascii_digit()))
    {
        return Err(format!("not an exact decimal: {s}"));
    }
    let v: i64 = format!("{w}{f:0<places$}")
        .parse()
        .map_err(|_| format!("out of range: {s}"))?;
    Ok(if neg { -v } else { v })
}

/// Millimetres back to nanometres, exactly.
pub fn nm(s: &str) -> Result<i64, String> {
    fixed(s, 6)
}

/// Reads a file this crate wrote.
pub fn read(text: &str) -> Result<Read, String> {
    let mut out = Read::default();
    let mut stack: Vec<(String, BTreeMap<String, String>)> = Vec::new();
    let mut layer: Option<String> = None;
    let mut ring: Option<Vec<[i64; 2]>> = None;
    let get =
        |a: &BTreeMap<String, String>, k: &str| a.get(k).cloned().ok_or_else(|| format!("no {k}"));
    for line in text.lines().skip(1) {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        if let Some(name) = line.strip_prefix("</") {
            let name = name.trim_end_matches('>');
            let (open, _) = stack.pop().ok_or("a close with nothing open")?;
            if open != name {
                return Err(format!("{name} closes {open}"));
            }
            if matches!(name, "Polygon" | "Cutout" | "Polyline")
                && let (Some(r), Some(l)) = (ring.take(), &layer)
                && let Some(set) = out.features.get_mut(l).and_then(|v| v.last_mut())
            {
                set.1.push(r);
            }
            if name == "LayerFeature" {
                layer = None;
            }
            continue;
        }
        let (name, a, empty) = element(line)?;
        let parent = stack.last().map(|(n, _)| n.as_str()).unwrap_or("");
        match name.as_str() {
            "Layer" if a.get("layerFunction").map(String::as_str) != Some("DRILL") => {
                out.layers.push(get(&a, "name")?)
            }
            "Component" => {
                out.components
                    .push((get(&a, "refDes")?, get(&a, "packageRef")?, [0, 0], 0, false))
            }
            "Xform" if parent == "Component" => {
                let c = out.components.last_mut().ok_or("an Xform outside")?;
                c.3 = fixed(&get(&a, "rotation")?, 3)?;
                c.4 = a.get("mirror").map(String::as_str) == Some("true");
            }
            "Location" if parent == "Component" => {
                let c = out.components.last_mut().ok_or("a Location outside")?;
                c.2 = [nm(&get(&a, "x")?)?, nm(&get(&a, "y")?)?];
            }
            "LogicalNet" => {
                out.nets.entry(get(&a, "name")?).or_default();
            }
            "PinRef" if parent == "LogicalNet" => {
                let net = stack
                    .last()
                    .and_then(|(_, a)| a.get("name").cloned())
                    .unwrap_or_default();
                out.nets
                    .entry(net)
                    .or_default()
                    .push((get(&a, "componentRef")?, get(&a, "pin")?));
            }
            "LayerFeature" => {
                let l = get(&a, "layerRef")?;
                out.features.entry(l.clone()).or_default();
                layer = Some(l);
            }
            "Set" => {
                if let Some(l) = &layer {
                    out.features
                        .get_mut(l)
                        .ok_or("a Set outside")?
                        .push((a.get("net").cloned(), Vec::new()));
                }
            }
            "Polygon" | "Cutout" | "Polyline" => ring = Some(Vec::new()),
            "PolyBegin" | "PolyStepSegment" | "PolyStepCurve" => {
                if let Some(r) = &mut ring {
                    r.push([nm(&get(&a, "x")?)?, nm(&get(&a, "y")?)?]);
                }
            }
            "Hole" => {
                let l = layer.clone().ok_or("a Hole outside a LayerFeature")?;
                out.holes.entry(l).or_default().push((
                    [nm(&get(&a, "x")?)?, nm(&get(&a, "y")?)?],
                    nm(&get(&a, "diameter")?)?,
                    get(&a, "platingStatus")?,
                ));
            }
            _ => {}
        }
        if !empty {
            stack.push((name, a));
        }
    }
    if !stack.is_empty() {
        return Err(format!("{} left open", stack.len()));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn attributes_unescape_and_numbers_read_exactly() {
        let (n, a, e) = element("<A b=\"&lt;&amp;&#10;\" c=\"1\"/>").unwrap();
        assert_eq!((n.as_str(), e), ("A", true));
        assert_eq!(a["b"], "<&\n");
        assert_eq!(nm("-0.000123").unwrap(), -123);
        assert_eq!(nm("1.5").unwrap(), 1_500_000);
        assert!(nm("0.0000001").is_err());
        assert_eq!(fixed("314.5", 3).unwrap(), 314_500);
    }
}
