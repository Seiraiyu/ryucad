//! What this crate writes, read back for its tests, ryueda's and the fuzz
//! target: a summary over the general reader ([`crate::parse`]). The
//! schema check in the devcontainer is the third-party one.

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

/// Reads a file this crate wrote, through the general reader
/// ([`crate::parse`], ryueda 11.E): its non-drill layers in the file's
/// order, components as written, logical nets, each layer's sets with
/// their polygons', cutouts' and polylines' vertices, and holes.
pub fn read(text: &str) -> Result<Read, String> {
    use crate::parse::geom::{Drawn, Path};
    use crate::parse::step::Function;
    let doc = crate::parse::parse(text).map_err(|e| e.to_string())?;
    let mut out = Read::default();
    let drill: BTreeMap<&str, bool> = doc
        .layers
        .iter()
        .map(|l| {
            (
                l.name.as_str(),
                matches!(l.function, Function::Drill { .. }),
            )
        })
        .collect();
    out.layers = doc
        .layer_order
        .iter()
        .filter(|l| !drill.get(l.as_str()).copied().unwrap_or(false))
        .cloned()
        .collect();
    for c in &doc.step.components {
        out.components.push((
            c.refdes.clone(),
            c.package.clone(),
            c.at,
            c.xform.rotation_mdeg,
            c.xform.mirror,
        ));
    }
    for (n, pins) in &doc.step.nets {
        out.nets.insert(n.clone(), pins.clone());
    }
    let vertices = |p: &Path| -> Vec<[i64; 2]> {
        std::iter::once(p.start)
            .chain(p.steps.iter().map(|s| s.to()))
            .collect()
    };
    for f in &doc.step.features {
        let sets = out.features.entry(f.layer.clone()).or_default();
        for s in &f.sets {
            let mut rings = Vec::new();
            for d in s.pads.iter().flat_map(|p| &p.features).chain(&s.features) {
                match d {
                    Drawn::Stroke { path, .. } => rings.push(vertices(path)),
                    Drawn::Area { contour, .. } => {
                        rings.push(vertices(&contour.outer));
                        rings.extend(contour.holes.iter().map(vertices));
                    }
                    Drawn::Shape { .. } | Drawn::Primitive { .. } => {}
                }
            }
            sets.push((s.net.clone(), rings));
            for h in &s.holes {
                out.holes.entry(f.layer.clone()).or_default().push((
                    h.at,
                    h.diameter,
                    h.plating.clone(),
                ));
            }
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn attributes_unescape_and_numbers_read_exactly() {
        assert_eq!(nm("-0.000123").unwrap(), -123);
        assert_eq!(nm("1.5").unwrap(), 1_500_000);
        assert!(nm("0.0000001").is_err());
        assert_eq!(fixed("314.5", 3).unwrap(), 314_500);
    }
}
