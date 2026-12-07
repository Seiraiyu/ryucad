//! Layers, the stackup and the step: what `Ecad/CadData` holds.

use std::collections::BTreeMap;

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

/// The board's `Step` (filled by ryueda 11.E Tasks 7 and 8).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Step {}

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

    #[test]
    fn a_stackup_naming_a_missing_spec_is_refused() {
        let bad = STACK_DOC.replacen(r#"<SpecRef id="FR4"/>"#, r#"<SpecRef id="FR5"/>"#, 1);
        assert_eq!(parse(&bad).unwrap_err().reason, "reference");
    }
}
