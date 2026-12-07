//! Layers, the stackup and the step: what `Ecad/CadData` holds.

use std::collections::BTreeMap;

use super::geom::{self, Contour, Drawn, Point, Xform};
use super::{Cx, ParseError, child, name};

/// What a layer is for, from `layerFunction`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Function {
    /// `CONDUCTOR`, `SIGNAL`, `MIXED`, and `PLANE` (`plane` true).
    Copper {
        plane: bool,
    },
    /// `DIELPREG`, `DIELCORE`, `DIELADHV`, `DIELBASE`, `DIELBONDPLY`,
    /// `DIELCOVERLAY`.
    Dielectric,
    /// `DRILL`, with its `Span`.
    Drill {
        from: Option<String>,
        to: Option<String>,
    },
    SolderMask,
    /// `SOLDERPASTE` and `PASTEMASK`.
    SolderPaste,
    /// `SILKSCREEN` and `LEGEND`.
    Silkscreen,
    Assembly,
    /// `DOCUMENT`, `COMPONENT_TOP` and `COMPONENT_BOTTOM`.
    Document,
    /// Any other `layerFunction`, as written.
    Other(String),
}

impl Function {
    fn of(f: &str, span: Option<(Option<String>, Option<String>)>) -> Function {
        match f {
            "CONDUCTOR" | "SIGNAL" | "MIXED" => Function::Copper { plane: false },
            "PLANE" => Function::Copper { plane: true },
            "DIELPREG" | "DIELCORE" | "DIELADHV" | "DIELBASE" | "DIELBONDPLY" | "DIELCOVERLAY" => {
                Function::Dielectric
            }
            "DRILL" => {
                let (from, to) = span.unwrap_or_default();
                Function::Drill { from, to }
            }
            "SOLDERMASK" => Function::SolderMask,
            "SOLDERPASTE" | "PASTEMASK" => Function::SolderPaste,
            "SILKSCREEN" | "LEGEND" => Function::Silkscreen,
            "ASSEMBLY" => Function::Assembly,
            "DOCUMENT" | "COMPONENT_TOP" | "COMPONENT_BOTTOM" => Function::Document,
            other => Function::Other(other.to_owned()),
        }
    }
}

/// A `Layer`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Layer {
    pub name: String,
    pub function: Function,
    /// `TOP`, `BOTTOM`, `INTERNAL`, `ALL`, `BOTH` or `NONE`, as written.
    pub side: String,
    /// `polarity` is `POSITIVE`, or none is given.
    pub positive: bool,
}

/// A `StackupLayer`, with what its specs say.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct StackupLayer {
    /// `layerOrGroupRef`.
    pub layer: String,
    /// `sequence` in thousandths (it is a decimal), or none.
    pub sequence: Option<i64>,
    pub thickness: Option<i64>,
    /// The first `General MATERIAL` property's text.
    pub material: Option<String>,
    /// `Dielectric DIELECTRIC_CONSTANT` and `LOSS_TANGENT`, in millionths.
    pub er_ppm: Option<i64>,
    pub loss_ppm: Option<i64>,
    /// One of its specs holds an `Impedance`.
    pub impedance: bool,
}

/// The board's `Step`: its outline, packages, pad stacks and components.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Step {
    pub name: String,
    /// `Datum`: kept, not applied (coordinates are already absolute).
    pub datum: Point,
    /// `Profile`: the outline and its cutouts.
    pub profile: Option<Contour>,
    pub packages: BTreeMap<String, Package>,
    pub padstacks: BTreeMap<String, PadStack>,
    pub components: Vec<Component>,
    /// Each `LogicalNet`'s pins: (component, pin).
    pub nets: BTreeMap<String, Vec<(String, String)>>,
    /// How many `PhyNet`s the file holds (only counted, a check).
    pub phy_nets: usize,
    /// Each `LayerFeature`, in the file's order.
    pub features: Vec<LayerFeature>,
    /// Each placed `PadStack` (Zuken's vias and pins, revision A's way).
    pub stacks: Vec<PlacedStack>,
}

/// A `PadStack` placed in the step: its net, its hole and span, and its
/// pads by layer.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PlacedStack {
    pub net: Option<String>,
    pub hole: Option<Hole>,
    /// The hole's `Span`: from and to layer.
    pub span: Option<(Option<String>, Option<String>)>,
    pub pads: Vec<(String, Pad)>,
}

/// A `LayerFeature`: one layer's sets.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LayerFeature {
    pub layer: String,
    pub sets: Vec<Set>,
}

/// A `Set`: what one net (or none) has on a layer, and what it is for.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Set {
    pub net: Option<String>,
    /// `padUsage` (`TERMINATION`, `VIA`, `PLANE`, `TOOLING`, `NONE`), as
    /// written.
    pub pad_usage: Option<String>,
    /// `geometryUsage` (`TEARDROP`, `TEXT`, `GRAPHIC`, `THIEVING`), as
    /// written.
    pub geometry_usage: Option<String>,
    /// `geometry`: the pad stack or via's name (Allegro's), as written.
    pub geometry: Option<String>,
    pub component: Option<String>,
    pub plated: Option<bool>,
    /// `polarity="NEGATIVE"`: a clearance, not copper.
    pub negative: bool,
    pub pads: Vec<Pad>,
    /// Each `Features` element's drawing, placed by its location and
    /// transform.
    pub features: Vec<Drawn>,
    pub holes: Vec<Hole>,
    /// `SlotCavity`s, counted.
    pub slots: usize,
}

/// A `Set`'s `Pad`: where, what pad stack and primitive, and its pin
/// (component, pin) when it is one.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Pad {
    pub padstack: Option<String>,
    pub at: Point,
    pub xform: Xform,
    pub primitive: Option<(String, bool)>,
    pub pin: Option<(String, String)>,
}

/// A `Hole`: its centre, diameter and `platingStatus` (`PLATED`,
/// `NONPLATED`, `VIA`) as written.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hole {
    pub at: Point,
    pub diameter: i64,
    pub plating: String,
}

/// A `Package`: a footprint in its own frame.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Package {
    pub name: String,
    /// `Outline`'s polygon.
    pub outline: Option<Contour>,
    pub pins: Vec<Pin>,
    /// `LandPattern`'s pads (Allegro's), each naming its pin.
    pub land: Vec<Pin>,
    pub silk: Vec<Drawn>,
    pub assembly: Vec<Drawn>,
}

/// A package's `Pin` (or a `LandPattern` pad): where it is and what it
/// is drawn with, a dictionary primitive by id and whether a user one.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Pin {
    /// `number` (a `LandPattern` pad's `PinRef@pin`): what Allegro's
    /// nets name.
    pub number: String,
    /// `name`: what Zuken's nets name (its `number` is an index, `0.0`).
    pub name: Option<String>,
    /// `type`: `SURFACE`, `THRU`, `BLIND`, … as written.
    pub kind: String,
    pub at: Point,
    pub xform: Xform,
    pub primitive: Option<(String, bool)>,
    /// `padstackDefRef`, when it names one.
    pub padstack: Option<String>,
    /// The pad drawn as an `Outline` in the package's frame (Zuken's).
    pub outline: Option<Contour>,
}

/// A `PadStackDef`: its hole (diameter, plated) and its pads (layer,
/// `padUse`, what is drawn).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PadStack {
    pub hole: Option<(i64, bool)>,
    pub pads: Vec<(String, String, Drawn)>,
}

/// A placed `Component`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Component {
    pub refdes: String,
    pub package: String,
    pub layer: String,
    pub part: String,
    pub at: Point,
    pub xform: Xform,
    /// `mountType` `THMT` (or revision A's `THROUGH`).
    pub through: bool,
}

/// What a `Spec` says of a stackup layer.
#[derive(Clone, Debug, Default)]
struct Spec {
    material: Option<String>,
    er_ppm: Option<i64>,
    loss_ppm: Option<i64>,
    impedance: bool,
}

/// A `Property@value` as millionths. A spec only informs, so a value
/// that is no number (a hand-written file's `null`) is left out and
/// counted as an unknown `Property`, not refused.
fn ppm(cx: &mut Cx, n: roxmltree::Node) -> Option<i64> {
    let v = child(n, "Property").and_then(|p| p.attribute("value"))?;
    let read = super::fixed(v, 1_000_000, &mut (0, 0)).ok();
    if read.is_none() {
        cx.unknown("Property");
    }
    read
}

/// `CadHeader`'s specs by name.
fn specs(cx: &mut Cx, header: Option<roxmltree::Node>) -> BTreeMap<String, Spec> {
    let mut out = BTreeMap::new();
    let Some(header) = header else {
        return out;
    };
    for s in header
        .children()
        .filter(|c| c.is_element() && name(*c) == "Spec")
    {
        let mut spec = Spec::default();
        for e in s.children().filter(|c| c.is_element()) {
            match (name(e), e.attribute("type")) {
                ("General", Some("MATERIAL")) if spec.material.is_none() => {
                    spec.material = e
                        .children()
                        .filter_map(|p| p.attribute("text"))
                        .map(str::trim)
                        .find(|t| !t.is_empty())
                        .map(str::to_owned);
                }
                ("Dielectric", Some("DIELECTRIC_CONSTANT")) => spec.er_ppm = ppm(cx, e),
                ("Dielectric", Some("LOSS_TANGENT")) => spec.loss_ppm = ppm(cx, e),
                ("Impedance", _) => spec.impedance = true,
                _ => {}
            }
        }
        if let Some(n) = s.attribute("name") {
            out.insert(n.to_owned(), spec);
        }
    }
    out
}

/// `CadData` and its `LayerDesc`s: where layers and stackups are (Zuken's
/// files hold them in a `LayerDesc`).
fn holders<'a, 'i>(cad: roxmltree::Node<'a, 'i>) -> impl Iterator<Item = roxmltree::Node<'a, 'i>> {
    std::iter::once(cad).chain(
        cad.children()
            .filter(|c| c.is_element() && name(*c) == "LayerDesc"),
    )
}

/// Every `Layer` of `CadData` (or its `LayerDesc`s), in the file's order.
pub(crate) fn layers(cad: roxmltree::Node) -> Result<Vec<Layer>, ParseError> {
    let mut out = Vec::new();
    for l in holders(cad)
        .flat_map(|h| h.children())
        .filter(|c| c.is_element() && name(*c) == "Layer")
    {
        let layer_name = l
            .attribute("name")
            .ok_or_else(|| ParseError::new("missing", "a Layer with no name").at(l))?;
        let span = child(l, "Span").map(|s| {
            (
                s.attribute("fromLayer").map(str::to_owned),
                s.attribute("toLayer").map(str::to_owned),
            )
        });
        let function = Function::of(l.attribute("layerFunction").unwrap_or("").trim(), span);
        out.push(Layer {
            name: layer_name.to_owned(),
            function,
            side: l.attribute("side").unwrap_or("").trim().to_owned(),
            positive: l.attribute("polarity").map(str::trim) != Some("NEGATIVE"),
        });
    }
    Ok(out)
}

/// The first `Stackup`'s layers, in `sequence` order (the file's order
/// where none is given), with their specs.
pub(crate) fn stackup(
    cx: &mut Cx,
    header: Option<roxmltree::Node>,
    cad: roxmltree::Node,
) -> Result<Vec<StackupLayer>, ParseError> {
    let Some(stack) = holders(cad).find_map(|h| child(h, "Stackup")) else {
        return Ok(Vec::new());
    };
    let specs = specs(cx, header);
    let mut out = Vec::new();
    for l in stack
        .descendants()
        .filter(|c| c.is_element() && name(*c) == "StackupLayer")
    {
        let layer = l.attribute("layerOrGroupRef").ok_or_else(|| {
            ParseError::new("missing", "a StackupLayer with no layerOrGroupRef").at(l)
        })?;
        let sequence = match l.attribute("sequence") {
            Some(s) => Some(super::fixed(s, 1_000, &mut (0, 0)).map_err(|e| e.at(l))?),
            None => None,
        };
        let mut s = StackupLayer {
            layer: layer.to_owned(),
            sequence,
            thickness: match l.attribute("thickness") {
                Some(_) => Some(cx.len(l, "thickness")?),
                None => None,
            },
            ..StackupLayer::default()
        };
        for r in l
            .children()
            .filter(|c| c.is_element() && name(*c) == "SpecRef")
        {
            let id = r.attribute("id").unwrap_or("");
            let spec = specs
                .get(id)
                .ok_or_else(|| ParseError::new("reference", format!("no spec {id:?}")).at(r))?;
            s.material = s.material.or_else(|| spec.material.clone());
            s.er_ppm = s.er_ppm.or(spec.er_ppm);
            s.loss_ppm = s.loss_ppm.or(spec.loss_ppm);
            s.impedance |= spec.impedance;
        }
        out.push(s);
    }
    // Stable: equal or missing sequences keep the file's order.
    out.sort_by_key(|s| s.sequence.unwrap_or(i64::MAX));
    Ok(out)
}

/// `layers` with those in the stackup in its order, first; the rest after,
/// in the file's.
pub(crate) fn in_stack_order(layers: &mut [Layer], stackup: &[StackupLayer]) {
    let at: BTreeMap<&str, usize> = stackup
        .iter()
        .enumerate()
        .map(|(i, s)| (s.layer.as_str(), i))
        .collect();
    let key: Vec<usize> = layers
        .iter()
        .map(|l| at.get(l.name.as_str()).copied().unwrap_or(usize::MAX))
        .collect();
    let mut order: Vec<usize> = (0..layers.len()).collect();
    order.sort_by_key(|&i| key[i]);
    let sorted: Vec<Layer> = order.iter().map(|&i| layers[i].clone()).collect();
    layers.clone_from_slice(&sorted);
}

/// A required attribute, as a string.
fn attr<'a>(n: roxmltree::Node<'a, '_>, a: &str) -> Result<&'a str, ParseError> {
    n.attribute(a)
        .ok_or_else(|| ParseError::new("missing", format!("a {} with no {a}", name(n))).at(n))
}

/// An element's `Location`, or the origin.
fn location(cx: &mut Cx, n: roxmltree::Node) -> Result<Point, ParseError> {
    match child(n, "Location") {
        Some(l) => Ok([cx.len_or(l, "x", 0)?, cx.len_or(l, "y", 0)?]),
        None => Ok([0, 0]),
    }
}

/// An element's dictionary reference: its id and whether a user one.
fn primitive(n: roxmltree::Node) -> Option<(String, bool)> {
    n.children()
        .filter(|c| c.is_element())
        .find_map(|c| match name(c) {
            "StandardPrimitiveRef" => c.attribute("id").map(|i| (i.to_owned(), false)),
            "UserPrimitiveRef" => c.attribute("id").map(|i| (i.to_owned(), true)),
            _ => None,
        })
}

/// A `Pin`, or a `LandPattern`'s `Pad` (its pin in a `PinRef`).
fn pin(cx: &mut Cx, n: roxmltree::Node) -> Result<Pin, ParseError> {
    let number = match n.attribute("number") {
        Some(num) => num.to_owned(),
        None => child(n, "PinRef")
            .and_then(|r| r.attribute("pin"))
            .unwrap_or("")
            .to_owned(),
    };
    let outline = match child(n, "Outline").and_then(|o| child(o, "Polygon")) {
        Some(poly) => Some(Contour {
            outer: geom::path(cx, poly)?,
            holes: Vec::new(),
        }),
        None => None,
    };
    Ok(Pin {
        number,
        name: n.attribute("name").map(str::to_owned),
        outline,
        kind: n.attribute("type").unwrap_or("").to_owned(),
        at: location(cx, n)?,
        xform: geom::xform(cx, child(n, "Xform"))?,
        primitive: primitive(n),
        padstack: n.attribute("padstackDefRef").map(str::to_owned),
    })
}

/// What a `SilkScreen` or `AssemblyDrawing` draws: its outlines and each
/// `Marking`'s drawing, moved by the marking's `Location`.
fn markings(cx: &mut Cx, n: roxmltree::Node, out: &mut Vec<Drawn>) -> Result<(), ParseError> {
    for c in n.children().filter(|c| c.is_element()) {
        match name(c) {
            "Marking" => {
                let at = location(cx, c)?;
                let mut drawn = Vec::new();
                for d in c.children().filter(|d| d.is_element()) {
                    geom::drawn(cx, d, &mut drawn)?;
                }
                out.extend(drawn.into_iter().map(|d| d.moved(at)));
            }
            _ => geom::drawn(cx, c, out)?,
        }
    }
    Ok(())
}

fn package(cx: &mut Cx, n: roxmltree::Node) -> Result<Package, ParseError> {
    let mut p = Package {
        name: attr(n, "name")?.to_owned(),
        ..Package::default()
    };
    for c in n.children().filter(|c| c.is_element()) {
        match name(c) {
            "Outline" => {
                if let Some(poly) = child(c, "Polygon") {
                    p.outline = Some(Contour {
                        outer: geom::path(cx, poly)?,
                        holes: Vec::new(),
                    });
                }
            }
            "Pin" => p.pins.push(pin(cx, c)?),
            "LandPattern" => {
                for pad in c.children().filter(|d| d.is_element() && name(*d) == "Pad") {
                    p.land.push(pin(cx, pad)?);
                }
            }
            "SilkScreen" => markings(cx, c, &mut p.silk)?,
            "AssemblyDrawing" => markings(cx, c, &mut p.assembly)?,
            _ => {}
        }
    }
    Ok(p)
}

fn padstack(cx: &mut Cx, n: roxmltree::Node) -> Result<PadStack, ParseError> {
    let mut s = PadStack::default();
    for c in n.children().filter(|c| c.is_element()) {
        match name(c) {
            "PadstackHoleDef" => {
                let plated = c.attribute("platingStatus").map(str::trim) != Some("NONPLATED");
                s.hole = Some((cx.len(c, "diameter")?, plated));
            }
            "PadstackPadDef" => {
                let layer = attr(c, "layerRef")?.to_owned();
                let usage = c.attribute("padUse").unwrap_or("REGULAR").to_owned();
                let at = location(cx, c)?;
                let xform = geom::xform(cx, child(c, "Xform"))?;
                if let Some((id, user)) = primitive(c) {
                    s.pads.push((
                        layer,
                        usage,
                        Drawn::Primitive {
                            id,
                            user,
                            at,
                            xform,
                        },
                    ));
                }
            }
            _ => {}
        }
    }
    Ok(s)
}

fn component(cx: &mut Cx, n: roxmltree::Node) -> Result<Component, ParseError> {
    let mount = n.attribute("mountType").map(str::trim).unwrap_or("");
    Ok(Component {
        refdes: attr(n, "refDes")?.to_owned(),
        package: attr(n, "packageRef")?.to_owned(),
        layer: attr(n, "layerRef")?.to_owned(),
        part: n.attribute("part").unwrap_or("").to_owned(),
        at: location(cx, n)?,
        xform: geom::xform(cx, child(n, "Xform"))?,
        through: matches!(mount, "THMT" | "THROUGH"),
    })
}

/// A `PinRef` (or Zuken's `LogicalNetPin`): component and pin.
fn pin_ref(n: roxmltree::Node) -> (String, String) {
    (
        n.attribute("componentRef").unwrap_or("").to_owned(),
        n.attribute("pin").unwrap_or("").to_owned(),
    )
}

/// A `Pad` (or `LayerPad`).
fn pad(cx: &mut Cx, n: roxmltree::Node) -> Result<Pad, ParseError> {
    Ok(Pad {
        padstack: n.attribute("padstackDefRef").map(str::to_owned),
        at: location(cx, n)?,
        xform: geom::xform(cx, child(n, "Xform"))?,
        primitive: primitive(n),
        pin: child(n, "PinRef").map(pin_ref),
    })
}

/// A `Hole` (or `LayerHole`).
fn hole(cx: &mut Cx, n: roxmltree::Node) -> Result<Hole, ParseError> {
    Ok(Hole {
        at: geom::point(cx, n, "x", "y")?,
        diameter: cx.len(n, "diameter")?,
        plating: n.attribute("platingStatus").unwrap_or("").trim().to_owned(),
    })
}

fn set(cx: &mut Cx, n: roxmltree::Node) -> Result<Set, ParseError> {
    let s_attr = |a: &str| n.attribute(a).map(|v| v.trim().to_owned());
    let mut s = Set {
        net: s_attr("net"),
        pad_usage: s_attr("padUsage"),
        geometry_usage: s_attr("geometryUsage"),
        geometry: s_attr("geometry"),
        component: s_attr("componentRef"),
        plated: cx.boolean(n, "plate")?,
        negative: n.attribute("polarity").map(str::trim) == Some("NEGATIVE"),
        ..Set::default()
    };
    for c in n.children().filter(|c| c.is_element()) {
        match name(c) {
            "Features" => {
                let at = location(cx, c)?;
                let x = geom::xform(cx, child(c, "Xform"))?;
                let mut drawn = Vec::new();
                for d in c.children().filter(|d| d.is_element()) {
                    geom::drawn(cx, d, &mut drawn)?;
                }
                for d in drawn {
                    s.features.push(d.in_features(&x, at, cx));
                }
            }
            "Pad" => s.pads.push(pad(cx, c)?),
            "Hole" => s.holes.push(hole(cx, c)?),
            "SlotCavity" => s.slots += 1,
            _ => {}
        }
    }
    Ok(s)
}

/// The board's step among `CadData`'s (or Zuken's `StepList`'s): the
/// first of type `BOARD`, else the first.
fn board_step<'a, 'i>(cad: roxmltree::Node<'a, 'i>) -> Option<roxmltree::Node<'a, 'i>> {
    let steps: Vec<_> = std::iter::once(cad)
        .chain(
            cad.children()
                .filter(|c| c.is_element() && name(*c) == "StepList"),
        )
        .flat_map(|h| h.children())
        .filter(|c| c.is_element() && name(*c) == "Step")
        .collect();
    steps
        .iter()
        .find(|s| s.attribute("type").map(str::trim) == Some("BOARD"))
        .or(steps.first())
        .copied()
}

/// The board's `Step`, or an empty one when the file has none (a
/// stackup-only file).
pub(crate) fn step(cx: &mut Cx, cad: roxmltree::Node) -> Result<Step, ParseError> {
    let Some(n) = board_step(cad) else {
        return Ok(Step::default());
    };
    let mut s = Step {
        name: n.attribute("name").unwrap_or("").to_owned(),
        ..Step::default()
    };
    for c in n.children().filter(|c| c.is_element()) {
        match name(c) {
            "Datum" => s.datum = [cx.len_or(c, "x", 0)?, cx.len_or(c, "y", 0)?],
            "Profile" => {
                // parallella's Allegro file writes an empty one.
                let Some(poly) = child(c, "Polygon") else {
                    continue;
                };
                let outer = geom::path(cx, poly)?;
                let mut holes = Vec::new();
                for h in c
                    .children()
                    .filter(|h| h.is_element() && name(*h) == "Cutout")
                {
                    holes.push(geom::path(cx, h)?);
                }
                s.profile = Some(Contour { outer, holes });
            }
            "Package" => {
                let p = package(cx, c)?;
                s.packages.insert(p.name.clone(), p);
            }
            "PadStackDef" => {
                let name = attr(c, "name")?.to_owned();
                s.padstacks.insert(name, padstack(cx, c)?);
            }
            "Component" => s.components.push(component(cx, c)?),
            "LogicalNet" => {
                let net = attr(c, "name")?.to_owned();
                let pins = c
                    .children()
                    .filter(|p| p.is_element() && matches!(name(*p), "PinRef" | "LogicalNetPin"))
                    .map(pin_ref);
                s.nets.entry(net).or_default().extend(pins);
            }
            "PhyNetGroup" => {
                s.phy_nets += c
                    .children()
                    .filter(|p| p.is_element() && name(*p) == "PhyNet")
                    .count();
            }
            "PadStack" => {
                let mut p = PlacedStack {
                    net: c.attribute("net").map(|v| v.trim().to_owned()),
                    ..PlacedStack::default()
                };
                for e in c.children().filter(|e| e.is_element()) {
                    match name(e) {
                        "LayerHole" => {
                            p.hole = Some(hole(cx, e)?);
                            p.span = child(e, "Span").map(|sp| {
                                (
                                    sp.attribute("fromLayer").map(str::to_owned),
                                    sp.attribute("toLayer").map(str::to_owned),
                                )
                            });
                        }
                        "LayerPad" => {
                            let layer = attr(e, "layerRef")?.to_owned();
                            let mut pad = pad(cx, e)?;
                            if pad.pin.is_none() {
                                pad.pin = e
                                    .attribute("pin")
                                    .map(|pin| (String::new(), pin.to_owned()));
                            }
                            p.pads.push((layer, pad));
                        }
                        _ => {}
                    }
                }
                s.stacks.push(p);
            }
            "LayerFeature" => {
                let mut f = LayerFeature {
                    layer: attr(c, "layerRef")?.to_owned(),
                    sets: Vec::new(),
                };
                for x in c.children().filter(|x| x.is_element() && name(*x) == "Set") {
                    f.sets.push(set(cx, x)?);
                }
                s.features.push(f);
            }
            _ => {}
        }
    }
    Ok(s)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parse::parse;

    /// testcase3's shape (Allegro 17.2), trimmed: six copper layers and
    /// five dielectrics, the file's layers out of stack order.
    const STACK_DOC: &str = r#"<IPC-2581 revision="C" xmlns="http://webstds.ipc.org/2581">
  <Ecad name="testcase3">
    <CadHeader units="INCH">
      <Spec name="CU"><General type="MATERIAL"><Property text="COPPER"/></General></Spec>
      <Spec name="FR4"><General type="MATERIAL"><Property/><Property text="FR-4"/></General>
        <Conductor type="CONDUCTIVITY"><Property value="0.0" unit="MHO/CM"/></Conductor>
        <Dielectric type="DIELECTRIC_CONSTANT"><Property value="4.200"/></Dielectric>
        <Dielectric type="LOSS_TANGENT"><Property value="0.020"/></Dielectric></Spec>
      <Spec name="Z50"><Impedance value="50" unit="OHM"/></Spec>
    </CadHeader>
    <CadData>
      <Layer name="TOP" layerFunction="CONDUCTOR" side="TOP" polarity="POSITIVE"/>
      <Layer name="D2" layerFunction="DIELPREG" side="INTERNAL" polarity="POSITIVE"/>
      <Layer name="IS1" layerFunction="SIGNAL" side="INTERNAL" polarity="POSITIVE"/>
      <Layer name="GND" layerFunction="PLANE" side="INTERNAL" polarity="NEGATIVE"/>
      <Layer name="D4" layerFunction="DIELCORE" side="INTERNAL" polarity="POSITIVE"/>
      <Layer name="D6" layerFunction="DIELPREG" side="INTERNAL" polarity="POSITIVE"/>
      <Layer name="IS2" layerFunction="CONDUCTOR" side="INTERNAL" polarity="POSITIVE"/>
      <Layer name="D8" layerFunction="DIELPREG" side="INTERNAL" polarity="POSITIVE"/>
      <Layer name="VCC" layerFunction="PLANE" side="INTERNAL" polarity="POSITIVE"/>
      <Layer name="D10" layerFunction="DIELPREG" side="INTERNAL" polarity="POSITIVE"/>
      <Layer name="BOTTOM" layerFunction="CONDUCTOR" side="BOTTOM" polarity="POSITIVE"/>
      <Layer name="SS_TOP" layerFunction="DOCUMENT" side="TOP" polarity="POSITIVE"/>
      <Layer name="DRILL_1-6" layerFunction="DRILL" side="ALL" polarity="POSITIVE"><Span fromLayer="TOP" toLayer="BOTTOM"/></Layer>
      <Layer name="SMT" layerFunction="SOLDERMASK" side="TOP" polarity="POSITIVE"/>
      <Layer name="KEEP" layerFunction="THIEVING_KEEP_INOUT" side="TOP" polarity="POSITIVE"/>
      <Stackup name="PRIMARY" overallThickness="0.047" tolPlus="0" tolMinus="0" whereMeasured="METAL" stackupStatus="PROPOSED">
        <StackupGroup name="G" thickness="0.047" tolPlus="0" tolMinus="0">
          <StackupLayer layerOrGroupRef="BOTTOM" thickness="0.001" tolPlus="0" tolMinus="0" sequence="11"><SpecRef id="CU"/></StackupLayer>
          <StackupLayer layerOrGroupRef="TOP" thickness="0.001" tolPlus="0" tolMinus="0" sequence="1"><SpecRef id="CU"/></StackupLayer>
          <StackupLayer layerOrGroupRef="D2" thickness="0.008" tolPlus="0" tolMinus="0" sequence="2"><SpecRef id="FR4"/><SpecRef id="Z50"/></StackupLayer>
          <StackupLayer layerOrGroupRef="GND" thickness="0.001" tolPlus="0" tolMinus="0" sequence="3"><SpecRef id="CU"/></StackupLayer>
          <StackupLayer layerOrGroupRef="D4" thickness="0.008" tolPlus="0" tolMinus="0" sequence="4"><SpecRef id="FR4"/></StackupLayer>
          <StackupLayer layerOrGroupRef="IS1" thickness="0.001" tolPlus="0" tolMinus="0" sequence="5.0"><SpecRef id="CU"/></StackupLayer>
          <StackupLayer layerOrGroupRef="D6" thickness="0.008" tolPlus="0" tolMinus="0" sequence="6"><SpecRef id="FR4"/></StackupLayer>
          <StackupLayer layerOrGroupRef="IS2" thickness="0.001" tolPlus="0" tolMinus="0" sequence="7"><SpecRef id="CU"/></StackupLayer>
          <StackupLayer layerOrGroupRef="D8" thickness="0.008" tolPlus="0" tolMinus="0" sequence="8"><SpecRef id="FR4"/></StackupLayer>
          <StackupLayer layerOrGroupRef="VCC" thickness="0.001" tolPlus="0" tolMinus="0" sequence="9"><SpecRef id="CU"/></StackupLayer>
          <StackupLayer layerOrGroupRef="D10" thickness="0.008" tolPlus="0" tolMinus="0" sequence="10"><SpecRef id="FR4"/></StackupLayer>
        </StackupGroup>
      </Stackup>
    </CadData>
  </Ecad>
</IPC-2581>"#;

    #[test]
    fn copper_layers_come_in_stack_order_with_their_dielectrics() {
        let d = parse(STACK_DOC).unwrap();
        let copper: Vec<&str> = d
            .layers
            .iter()
            .filter(|l| matches!(l.function, Function::Copper { .. }))
            .map(|l| l.name.as_str())
            .collect();
        assert_eq!(copper, ["TOP", "GND", "IS1", "IS2", "VCC", "BOTTOM"]);
        let gnd = d.layers.iter().find(|l| l.name == "GND").unwrap();
        assert_eq!(gnd.function, Function::Copper { plane: true });
        assert!(!gnd.positive);
        let s = &d.stackup[1];
        assert_eq!(s.layer, "D2");
        assert_eq!((s.er_ppm, s.loss_ppm), (Some(4_200_000), Some(20_000)));
        assert_eq!(s.material.as_deref(), Some("FR-4"));
        assert_eq!(s.thickness, Some(203_200));
        assert!(s.impedance);
        assert_eq!(d.stackup[0].material.as_deref(), Some("COPPER"));
        assert_eq!(d.stackup[5].sequence, Some(6_000));
        assert_eq!(
            d.layers
                .iter()
                .find(|l| l.name == "DRILL_1-6")
                .unwrap()
                .function,
            Function::Drill {
                from: Some("TOP".into()),
                to: Some("BOTTOM".into())
            }
        );
        // Layers outside the stackup follow, in the file's order.
        let rest: Vec<&str> = d.layers[11..].iter().map(|l| l.name.as_str()).collect();
        assert_eq!(rest, ["SS_TOP", "DRILL_1-6", "SMT", "KEEP"]);
        assert_eq!(
            d.layers[14].function,
            Function::Other("THIEVING_KEEP_INOUT".into())
        );
    }

    #[test]
    fn a_spec_value_that_is_no_number_is_left_out_and_counted() {
        let odd = STACK_DOC.replace(
            r#"<Property value="0.020"/>"#,
            r#"<Property value="null"/>"#,
        );
        let d = parse(&odd).unwrap();
        assert_eq!(
            (d.stackup[1].er_ppm, d.stackup[1].loss_ppm),
            (Some(4_200_000), None)
        );
        assert_eq!(d.unknown.get("Property"), Some(&1));
    }

    #[test]
    fn zukens_layers_are_in_a_layer_desc() {
        let zuken = STACK_DOC
            .replace("<CadData>", r#"<CadData><LayerDesc name="b">"#)
            .replace("</CadData>", "</LayerDesc></CadData>");
        let d = parse(&zuken).unwrap();
        assert_eq!((d.layers.len(), d.stackup.len()), (15, 11));
        assert_eq!(d.layers[0].name, "TOP");
    }

    /// testcase3's step, trimmed: a PLCC28, a through-hole connector with
    /// its outline, a pad stack, U11 on the bottom and J1, and a profile
    /// with a cutout.
    fn step_doc() -> String {
        let pins: String = (1..=28)
            .map(|k| {
                format!(
                    r#"<Pin number="{k}" type="SURFACE" electricalType="ELECTRICAL"><Location x="0.{:03}" y="0.210"/><StandardPrimitiveRef id="RECTCENTER_2"/></Pin>"#,
                    k * 5
                )
            })
            .collect();
        format!(
            r#"<IPC-2581 revision="C" xmlns="http://webstds.ipc.org/2581">
  <Ecad name="testcase3">
    <CadHeader units="INCH"/>
    <CadData>
      <Layer name="TOP" layerFunction="CONDUCTOR" side="TOP" polarity="POSITIVE"/>
      <Step name="test-3_r2.-17_4">
        <PadStackDef name="100C75D">
          <PadstackHoleDef name="PH75" diameter="0.075" platingStatus="PLATED" plusTol="0.0" minusTol="0.0" x="0.0" y="0.0"/>
          <PadstackPadDef layerRef="TOP" padUse="ANTIPAD"><Location x="0.0" y="0.0"/><StandardPrimitiveRef id="CIRCLE_9"/></PadstackPadDef>
          <PadstackPadDef layerRef="TOP" padUse="REGULAR"><Location x="0.0" y="0.0"/><StandardPrimitiveRef id="CIRCLE_3"/></PadstackPadDef>
        </PadStackDef>
        <Datum x="0.0" y="0.0"/>
        <Profile>
          <Polygon><PolyBegin x="0.0" y="-0.250"/><PolyStepSegment x="3.250" y="-0.250"/><PolyStepSegment x="3.250" y="2.0"/><PolyStepSegment x="0.0" y="2.0"/><PolyStepSegment x="0.0" y="-0.250"/></Polygon>
          <Cutout><PolyBegin x="1.0" y="1.0"/><PolyStepCurve x="1.0" y="1.0" centerX="1.050000" centerY="1.0" clockwise="false"/></Cutout>
        </Profile>
        <Package name="ELECTROMECH" type="OTHER" pinOne="1" pinOneOrientation="OTHER" height="0.265">
          <Outline><Polygon><PolyBegin x="-0.300" y="-0.200"/><PolyStepSegment x="0.700" y="-0.200"/><PolyStepSegment x="0.700" y="0.150"/><PolyStepSegment x="-0.300" y="0.150"/><PolyStepSegment x="-0.300" y="-0.200"/></Polygon><LineDescRef id="ROUND_0"/></Outline>
          <PickupPoint x="0.200" y="-0.025"/>
          <AssemblyDrawing><Marking markingUsage="NONE"><Location x="0.1" y="0.0"/><Polyline><PolyBegin x="-0.262" y="0.0"/><PolyStepSegment x="0.0" y="0.0"/><LineDesc lineEnd="ROUND" lineWidth="0.0"/></Polyline></Marking></AssemblyDrawing>
          <LandPattern><Pad><PinRef pin="2"/><Xform rotation="180.000"/><Location x="0.4" y="0.0"/><StandardPrimitiveRef id="RECTCENTER_1"/></Pad></LandPattern>
          <Pin number="1" type="THRU" electricalType="ELECTRICAL"><Location x="0.0" y="0.0"/><StandardPrimitiveRef id="CIRCLE_3"/></Pin>
          <Pin number="2" type="THRU" electricalType="ELECTRICAL"><Location x="0.4" y="0.0"/><StandardPrimitiveRef id="CIRCLE_3"/></Pin>
        </Package>
        <Package name="PLCC28" type="OTHER" pinOne="1" pinOneOrientation="OTHER" height="0.175">{pins}</Package>
        <Component refDes="J1" packageRef="ELECTROMECH" layerRef="TOP" part="ELECTROMECH" mountType="THMT" standoff="0.0" height="0.265"><Location x="0.250" y="1.0"/></Component>
        <Component refDes="U11" packageRef="PLCC28" layerRef="BOTTOM" part="100E151" mountType="SMT" standoff="0.0" height="0.175"><Xform rotation="82.601" mirror="true"/><Location x="1.750" y="1.350"/></Component>
      </Step>
    </CadData>
  </Ecad>
</IPC-2581>"#
        )
    }

    #[test]
    fn packages_and_components_read() {
        let s = parse(&step_doc()).unwrap().step;
        assert_eq!(s.name, "test-3_r2.-17_4");
        assert_eq!(s.packages["PLCC28"].pins.len(), 28);
        assert_eq!(s.packages["PLCC28"].pins[27].at, [3_556_000, 5_334_000]);
        assert_eq!(
            s.packages["PLCC28"].pins[0].primitive,
            Some(("RECTCENTER_2".into(), false))
        );
        let u11 = s.components.iter().find(|c| c.refdes == "U11").unwrap();
        assert_eq!(
            (
                u11.layer.as_str(),
                u11.xform.rotation_mdeg,
                u11.xform.mirror
            ),
            ("BOTTOM", 82_601, true)
        );
        assert_eq!(
            (u11.at, u11.part.as_str(), u11.through),
            ([44_450_000, 34_290_000], "100E151", false)
        );
        assert!(
            s.components
                .iter()
                .find(|c| c.refdes == "J1")
                .unwrap()
                .through
        );
        let profile = s.profile.as_ref().unwrap();
        assert_eq!((profile.outer.steps.len(), profile.holes.len()), (4, 1));
        let em = &s.packages["ELECTROMECH"];
        assert_eq!(em.outline.as_ref().unwrap().outer.steps.len(), 4);
        assert_eq!(
            (em.pins[1].number.as_str(), em.pins[1].kind.as_str()),
            ("2", "THRU")
        );
        assert_eq!(em.land[0].number, "2");
        assert_eq!(em.land[0].xform.rotation_mdeg, 180_000);
        // The marking moved by its location.
        let Drawn::Stroke { path, .. } = &em.assembly[0] else {
            panic!("{:?}", em.assembly)
        };
        assert_eq!(path.start, [-4_114_800, 0]);
        let ps = &s.padstacks["100C75D"];
        assert_eq!(ps.hole, Some((1_905_000, true)));
        assert_eq!(
            (ps.pads[1].0.as_str(), ps.pads[1].1.as_str()),
            ("TOP", "REGULAR")
        );
        assert!(
            matches!(&ps.pads[1].2, Drawn::Primitive { id, user: false, .. } if id == "CIRCLE_3")
        );
    }

    #[test]
    fn zukens_step_is_in_a_step_list_and_a_component_needs_its_package() {
        let doc = step_doc()
            .replace("<Step ", r#"<StepList name="b"><Step "#)
            .replace("</Step>", "</Step></StepList>");
        assert_eq!(parse(&doc).unwrap().step.components.len(), 2);
        let bad = step_doc().replace(r#"packageRef="PLCC28" "#, "");
        let e = parse(&bad).unwrap_err();
        assert_eq!(e.reason, "missing");
        assert!(e.message.contains("packageRef"), "{e}");
    }

    #[test]
    fn zukens_pins_have_names_and_outlines_and_an_empty_profile_is_none() {
        let doc = step_doc()
            .replace(
                r#"<Pin number="1" type="THRU" electricalType="ELECTRICAL"><Location x="0.0" y="0.0"/><StandardPrimitiveRef id="CIRCLE_3"/></Pin>"#,
                r#"<Pin name="1" type="THRU" number="0.0"><Location x="0" y="0"/><Outline><Polygon><PolyBegin x="-0.1" y="0"/><PolyStepCurve x="-0.1" y="0" centerX="0" centerY="0" clockwise="true"/></Polygon><LineDesc lineEnd="ROUND" lineWidth="0"/></Outline></Pin>"#,
            );
        let s = parse(&doc).unwrap().step;
        let pin = &s.packages["ELECTROMECH"].pins[0];
        assert_eq!(
            (pin.number.as_str(), pin.name.as_deref()),
            ("0.0", Some("1"))
        );
        assert_eq!(pin.primitive, None);
        assert_eq!(pin.outline.as_ref().unwrap().outer.start, [-2_540_000, 0]);
        let i = doc.find("<Profile>").unwrap();
        let j = doc.find("</Profile>").unwrap();
        let empty = format!("{}<Profile>\n</Profile>{}", &doc[..i], &doc[j + 10..]);
        assert_eq!(parse(&empty).unwrap().step.profile, None);
    }

    /// testcase3's sets, quoted: a teardrop, a track, a via's pad and its
    /// hole, a pin's pad, a rotated figure (BeagleBone's), a slot, and
    /// two nets.
    const SETS_DOC: &str = r#"<IPC-2581 revision="C" xmlns="http://webstds.ipc.org/2581">
  <Content roleRef="Owner">
    <DictionaryLineDesc units="INCH"><EntryLineDesc id="ROUND_8"><LineDesc lineWidth="0.008" lineEnd="ROUND"/></EntryLineDesc></DictionaryLineDesc>
    <DictionaryFillDesc units="INCH"><EntryFillDesc id="SOLID_FILL"><FillDesc fillProperty="FILL"/></EntryFillDesc><EntryFillDesc id="HOLLOW"><FillDesc fillProperty="HOLLOW"/></EntryFillDesc></DictionaryFillDesc>
  </Content>
  <Ecad name="testcase3">
    <CadHeader units="INCH"/>
    <CadData>
      <Step name="test-3_r2.-17_4">
        <LogicalNet name="ZEROCROSS"><PinRef pin="13" componentRef="U13"/><PinRef pin="27" componentRef="U14"/></LogicalNet>
        <LogicalNet name="VDD"><PinRef pin="1" componentRef="U13"/></LogicalNet>
        <PhyNetGroup name="AllPhyNets"><PhyNet name="ZEROCROSS"/><PhyNet name="VDD"/></PhyNetGroup>
        <LayerFeature layerRef="TOP">
          <Set><ColorRef id="COLOR_TOP"/></Set>
          <Set net="ZEROCROSS" geometryUsage="TEARDROP">
            <NonstandardAttribute name="FILLET" value="true" type="STRING"/>
            <Features><Location x="0.0" y="0.0"/><Contour><Polygon><PolyBegin x="1.653" y="0.449"/><PolyStepSegment x="1.663" y="0.461"/><PolyStepSegment x="1.650" y="0.476"/><PolyStepSegment x="1.637" y="0.461"/><PolyStepSegment x="1.647" y="0.449"/><PolyStepCurve x="1.653" y="0.449" centerX="1.650000" centerY="0.452000" clockwise="false"/><FillDescRef id="HOLLOW"/></Polygon></Contour></Features>
          </Set>
          <Set net="VDD"><Features><Location x="0.0" y="0.0"/><Polyline><PolyBegin x="1.650" y="0.387"/><PolyStepSegment x="1.650" y="0.475"/><LineDescRef id="ROUND_8"/></Polyline></Features></Set>
          <Set net="ZEROCROSS" testPoint="false" plate="TRUE" padUsage="VIA" geometry="VIA"><Pad padstackDefRef="VIA"><Location x="1.650" y="0.475"/><StandardPrimitiveRef id="CIRCLE_1"/></Pad></Set>
          <Set net="ZEROCROSS" padUsage="TERMINATION" componentRef="U13"><Pad padstackDefRef="SMD"><Xform rotation="90"/><Location x="1.0" y="1.0"/><StandardPrimitiveRef id="RECTCENTER_2"/><PinRef pin="13" componentRef="U13"/></Pad></Set>
          <Set net="GND" polarity="NEGATIVE"><Features><Xform rotation="90.000"/><Location x="3.0" y="1.0"/><UserPrimitiveRef id="FIGURE_OBLONG"/></Features></Set>
          <Set><Features><Xform rotation="90" mirror="true"/><Location x="1" y="0"/><Line startX="0" startY="0" endX="0.1" endY="0"><LineDescRef id="ROUND_8"/></Line></Features></Set>
        </LayerFeature>
        <LayerFeature layerRef="DRILL_1-6">
          <Set net="ZEROCROSS" geometry="VIA"><ColorRef id="COLOR_DRILL_1-6"/><Hole name="H1" diameter="0.024" platingStatus="VIA" plusTol="0.0" minusTol="0.0" x="1.650" y="0.475"/></Set>
          <Set><SlotCavity name="S860" platingStatus="PLATED" plusTol="0.003" minusTol="0.003"><Outline><Polygon><PolyBegin x="3.35" y="1.12"/><PolyStepSegment x="3.31" y="1.12"/></Polygon><LineDesc lineEnd="ROUND" lineWidth="0"/></Outline></SlotCavity></Set>
        </LayerFeature>
      </Step>
    </CadData>
  </Ecad>
</IPC-2581>"#;

    #[test]
    fn sets_say_pads_vias_tracks_and_holes() {
        let s = parse(SETS_DOC).unwrap().step;
        let top = s.features.iter().find(|f| f.layer == "TOP").unwrap();
        let via = top
            .sets
            .iter()
            .find(|x| x.pad_usage.as_deref() == Some("VIA"))
            .unwrap();
        assert_eq!(via.pads.len(), 1);
        assert_eq!(via.pads[0].at, [41_910_000, 12_065_000]);
        assert_eq!(
            (via.plated, via.geometry.as_deref()),
            (Some(true), Some("VIA"))
        );
        let track = top
            .sets
            .iter()
            .find(|x| x.net.as_deref() == Some("VDD"))
            .unwrap();
        assert!(matches!(track.features[0], Drawn::Stroke { .. }));
        let tear = top
            .sets
            .iter()
            .find(|x| x.geometry_usage.as_deref() == Some("TEARDROP"))
            .unwrap();
        let Drawn::Area { fill, .. } = &tear.features[0] else {
            panic!("{:?}", tear.features)
        };
        assert_eq!(*fill, crate::parse::dict::Fill::Hollow);
        let pin = top
            .sets
            .iter()
            .find(|x| x.pad_usage.as_deref() == Some("TERMINATION"))
            .unwrap();
        assert_eq!(pin.pads[0].pin, Some(("U13".into(), "13".into())));
        assert_eq!(pin.pads[0].xform.rotation_mdeg, 90_000);
        assert_eq!(pin.component.as_deref(), Some("U13"));
        let fig = top.sets.iter().find(|x| x.negative).unwrap();
        assert_eq!(
            fig.features[0],
            Drawn::Primitive {
                id: "FIGURE_OBLONG".into(),
                user: true,
                at: [76_200_000, 25_400_000],
                xform: Xform {
                    rotation_mdeg: 90_000,
                    ..Xform::default()
                }
            }
        );
        // A stroke under a turn and a mirror: (0.1, 0) turns to (0, 0.1),
        // mirrors to (-0, 0.1), then moves by (1, 0).
        let Drawn::Stroke { path, .. } = &top.sets[6].features[0] else {
            panic!()
        };
        assert_eq!(path.start, [25_400_000, 0]);
        assert_eq!(path.steps, [geom::Step::Line([25_400_000, 2_540_000])]);
        let drill = s.features.iter().find(|f| f.layer == "DRILL_1-6").unwrap();
        assert_eq!(drill.sets[0].holes[0].plating, "VIA");
        assert_eq!(drill.sets[0].holes[0].diameter, 609_600);
        assert_eq!(drill.sets[1].slots, 1);
        assert_eq!(s.nets["ZEROCROSS"].len(), 2);
        assert_eq!(s.nets["VDD"], [("U13".to_owned(), "1".to_owned())]);
        assert_eq!(s.phy_nets, 2);
    }

    #[test]
    fn zukens_vias_and_pins_are_placed_pad_stacks() {
        let doc = SETS_DOC.replace(
            "<LayerFeature layerRef=\"TOP\">",
            r#"<PadStack net="routed:+1.2V"><LayerHole x="48.41574" y="38.89074" name="routed:HOLE_1" plusTol="0.0" diameter="0.1" minusTol="0.0" platingStatus="PLATED"><Span toLayer="Conductive3" fromLayer="Conductive1"/></LayerHole><LayerPad layerRef="Conductive1"><Location x="48.41574" y="38.89074"/><StandardPrimitiveRef id="routed:C_0.35"/></LayerPad><LayerPad layerRef="Conductive3"><Location x="48.41574" y="38.89074"/><StandardPrimitiveRef id="routed:C_0.35"/></LayerPad></PadStack>
            <PadStack net="routed:GND"><LayerPad layerRef="Conductive1" pin="2"><Xform rotation="90"/><Location x="1" y="1"/><StandardPrimitiveRef id="routed:R1"/></LayerPad></PadStack>
            <LayerFeature layerRef="TOP">"#,
        ).replace("<CadHeader units=\"INCH\"/>", "<CadHeader units=\"MILLIMETER\"/>");
        let s = parse(&doc).unwrap().step;
        assert_eq!(s.stacks.len(), 2);
        let via = &s.stacks[0];
        assert_eq!(via.net.as_deref(), Some("routed:+1.2V"));
        assert_eq!(via.hole.as_ref().unwrap().diameter, 100_000);
        assert_eq!(
            via.span,
            Some((Some("Conductive1".into()), Some("Conductive3".into())))
        );
        assert_eq!(via.pads.len(), 2);
        assert_eq!(via.pads[1].1.at, [48_415_740, 38_890_740]);
        let pin = &s.stacks[1];
        assert_eq!(pin.hole, None);
        assert_eq!(pin.pads[0].1.pin, Some((String::new(), "2".into())));
        assert_eq!(pin.pads[0].1.xform.rotation_mdeg, 90_000);
    }

    #[test]
    fn a_stackup_naming_a_missing_spec_is_refused() {
        let bad = STACK_DOC.replacen(r#"<SpecRef id="FR4"/>"#, r#"<SpecRef id="FR5"/>"#, 1);
        assert_eq!(parse(&bad).unwrap_err().reason, "reference");
    }
}
