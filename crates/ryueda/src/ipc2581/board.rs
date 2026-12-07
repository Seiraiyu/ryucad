//! An IPC-2581 board mapped onto the import model: its copper layers and
//! stackup, outline, footprints, placements, tracks, vias and pours.
//!
//! Written from the IPC-2581 Consortium's schema and the files its
//! members' tools wrote (ryueda 11.E, design 1145); no other reader was
//! read.

use crate::board::file::CopperLayer;
use crate::board::stackup::{MAX_COPPER, StackLayer, Stackup, judge};
use crate::error::{Code, Error};
use crate::import::model::Note;
use ryu_ipc2581::parse::Doc;
use ryu_ipc2581::parse::step::{Function, StackupLayer};
use std::collections::{BTreeMap, BTreeSet};

/// A copper layer's thickness when the file gives none: 1 oz.
const COPPER_NM: i64 = 35_000;

/// The board's copper, top to bottom, by the file's layer names.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Layers {
    /// The file's copper layer names, top to bottom.
    pub order: Vec<String>,
    /// Each copper layer name → ryueda's layer.
    pub copper: BTreeMap<String, CopperLayer>,
    /// The copper layers the file calls `PLANE`.
    pub planes: BTreeSet<String>,
    /// The stackup, when the file's makes one ryueda holds.
    pub stackup: Option<Stackup>,
}

/// Dielectrics between two copper layers, merged as 11.A merges KiCad's
/// and 11.D Altium's: thicknesses summed, εr and loss weighted by
/// thickness (exactly, in millionths, ties to even), the first material.
fn dielectric(subs: &[&StackupLayer]) -> StackLayer {
    let t: i64 = subs.iter().map(|s| s.thickness.unwrap_or(0)).sum();
    let weighted = |f: fn(&StackupLayer) -> Option<i64>| {
        if t <= 0 || subs.iter().any(|s| f(s).is_none()) {
            return None;
        }
        let sum: i128 = subs
            .iter()
            .map(|s| i128::from(f(s).unwrap_or(0)) * i128::from(s.thickness.unwrap_or(0)))
            .sum();
        Some(ryu_board::geom::div_round(sum, i128::from(t)) as i64)
    };
    StackLayer::Dielectric {
        thickness_nm: t,
        material: subs.iter().find_map(|s| s.material.clone()),
        er_ppm: weighted(|s| s.er_ppm),
        loss_ppm: weighted(|s| s.loss_ppm),
    }
}

/// The file's stackup between its first and last copper layer, or why
/// it makes none: copper and dielectrics only (masks, paste and the rest
/// are left out), each run of dielectrics between two copper layers one.
fn stackup(doc: &Doc, copper: &[String]) -> Result<Stackup, &'static str> {
    let function: BTreeMap<&str, &Function> = doc
        .layers
        .iter()
        .map(|l| (l.name.as_str(), &l.function))
        .collect();
    let mut layers = Vec::new();
    let mut seen = Vec::new();
    let mut subs: Vec<&StackupLayer> = Vec::new();
    for s in &doc.stackup {
        match function.get(s.layer.as_str()) {
            Some(Function::Copper { .. }) => {
                if !seen.is_empty() {
                    if subs.is_empty() {
                        return Err("no dielectric between two copper layers");
                    }
                    layers.push(dielectric(&subs));
                }
                subs.clear();
                layers.push(StackLayer::Copper {
                    thickness_nm: s.thickness.filter(|t| *t > 0).unwrap_or(COPPER_NM),
                });
                seen.push(s.layer.clone());
            }
            Some(Function::Dielectric) if !seen.is_empty() => {
                if s.thickness.is_none_or(|t| t <= 0) {
                    return Err("a dielectric with no thickness");
                }
                subs.push(s);
            }
            _ => {}
        }
    }
    if seen.is_empty() {
        return Err("no copper in the stackup");
    }
    if seen != copper {
        return Err("the stackup's copper isn't the board's");
    }
    let s = Stackup { layers };
    if judge(&s).is_empty() {
        Ok(s)
    } else {
        Err("not a stackup ryueda holds")
    }
}

/// The board's copper layers in stack order (the first `Top`, the last
/// `Bottom`, the rest `Inner(1..)`), its planes and its stackup. A
/// stackup the file doesn't give, or gives in a way ryueda can't hold, is
/// left to the preset for that copper count, said.
pub fn layers(doc: &Doc, source: &str, notes: &mut Vec<Note>) -> Result<Layers, Error> {
    let order: Vec<String> = doc
        .layers
        .iter()
        .filter(|l| matches!(l.function, Function::Copper { .. }))
        .map(|l| l.name.clone())
        .collect();
    if order.is_empty() || order.len() > MAX_COPPER {
        return Err(Error::new(
            Code::ImportUnsupported,
            format!(
                "{source}: {} copper layers: ryueda holds 1 to {MAX_COPPER}",
                order.len()
            ),
        )
        .with("format", "ipc2581")
        .with("files", [source])
        .with("reason", "copper_count"));
    }
    let last = order.len() - 1;
    let copper = order
        .iter()
        .enumerate()
        .map(|(i, name)| {
            let l = if i == 0 {
                CopperLayer::Top
            } else if i == last {
                CopperLayer::Bottom
            } else {
                CopperLayer::Inner(u8::try_from(i).expect("at most 32"))
            };
            (name.clone(), l)
        })
        .collect();
    let planes = doc
        .layers
        .iter()
        .filter(|l| l.function == Function::Copper { plane: true })
        .map(|l| l.name.clone())
        .collect();
    let stackup = match stackup(doc, &order) {
        Ok(s) => Some(s),
        Err(why) => {
            if order.len() > 2 || !doc.stackup.is_empty() {
                notes.push(
                    Note::warning(
                        Code::ImportStackupGuessed,
                        source,
                        "stackup",
                        &format!("{why}: the preset's for {} copper layers", order.len()),
                    )
                    .with("copper", order.len()),
                );
            }
            None
        }
    };
    Ok(Layers {
        order,
        copper,
        planes,
        stackup,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use ryu_ipc2581::parse::{parse, samples};

    #[test]
    fn copper_layers_come_top_to_bottom_with_their_dielectrics() {
        let doc = parse(samples::STACK_DOC).unwrap();
        let mut notes = Vec::new();
        let l = layers(&doc, "board.xml", &mut notes).unwrap();
        assert_eq!(l.order, ["TOP", "GND", "IS1", "IS2", "VCC", "BOTTOM"]);
        assert_eq!(l.copper["TOP"], CopperLayer::Top);
        assert_eq!(l.copper["IS1"], CopperLayer::Inner(2));
        assert_eq!(l.copper["BOTTOM"], CopperLayer::Bottom);
        assert_eq!(
            l.planes.iter().map(String::as_str).collect::<Vec<_>>(),
            ["GND", "VCC"]
        );
        let s = l.stackup.unwrap();
        assert_eq!(s.layers.len(), 11);
        assert_eq!(
            s.layers[0],
            StackLayer::Copper {
                thickness_nm: 25_400
            }
        );
        assert_eq!(
            s.layers[1],
            StackLayer::Dielectric {
                thickness_nm: 203_200,
                material: Some("FR-4".into()),
                er_ppm: Some(4_200_000),
                loss_ppm: Some(20_000),
            }
        );
        assert!(notes.is_empty(), "{notes:?}");
    }

    #[test]
    fn dielectrics_between_two_copper_layers_merge_by_thickness() {
        let a = StackupLayer {
            thickness: Some(100),
            er_ppm: Some(4_000_000),
            loss_ppm: Some(10_000),
            material: Some("core".into()),
            ..StackupLayer::default()
        };
        let b = StackupLayer {
            thickness: Some(300),
            er_ppm: Some(3_000_000),
            loss_ppm: None,
            ..StackupLayer::default()
        };
        assert_eq!(
            dielectric(&[&a, &b]),
            StackLayer::Dielectric {
                thickness_nm: 400,
                material: Some("core".into()),
                er_ppm: Some(3_250_000),
                loss_ppm: None,
            }
        );
    }

    #[test]
    fn a_stackup_ryueda_cant_hold_is_the_presets_said() {
        // A dielectric with no thickness.
        let odd = samples::STACK_DOC.replacen(
            r#"layerOrGroupRef="D2" thickness="0.008""#,
            r#"layerOrGroupRef="D2""#,
            1,
        );
        let mut notes = Vec::new();
        let l = layers(&parse(&odd).unwrap(), "board.xml", &mut notes).unwrap();
        assert_eq!(l.stackup, None);
        assert_eq!(notes.len(), 1);
        assert_eq!(notes[0].0.error.code, Code::ImportStackupGuessed);
        assert_eq!(notes[0].0.error.details["copper"], 6);
        // No stackup at all.
        let i = samples::STACK_DOC.find("<Stackup ").unwrap();
        let j = samples::STACK_DOC.find("</Stackup>").unwrap() + "</Stackup>".len();
        let bare = format!("{}{}", &samples::STACK_DOC[..i], &samples::STACK_DOC[j..]);
        let mut notes = Vec::new();
        let l = layers(&parse(&bare).unwrap(), "board.xml", &mut notes).unwrap();
        assert_eq!(
            (l.order.len(), l.stackup.is_none(), notes.len()),
            (6, true, 1)
        );
    }

    #[test]
    fn no_copper_or_too_much_is_unsupported() {
        let none = r#"<IPC-2581><Ecad><CadData><Layer name="SM" layerFunction="SOLDERMASK" side="TOP" polarity="POSITIVE"/></CadData></Ecad></IPC-2581>"#;
        let e = layers(&parse(none).unwrap(), "a.xml", &mut Vec::new()).unwrap_err();
        assert_eq!(
            (e.code, e.details["reason"].as_str()),
            (Code::ImportUnsupported, Some("copper_count"))
        );
        let many: String = (0..33)
            .map(|k| format!(r#"<Layer name="L{k}" layerFunction="CONDUCTOR" side="INTERNAL" polarity="POSITIVE"/>"#))
            .collect();
        let doc = format!("<IPC-2581><Ecad><CadData>{many}</CadData></Ecad></IPC-2581>");
        let e = layers(&parse(&doc).unwrap(), "a.xml", &mut Vec::new()).unwrap_err();
        assert!(e.message.contains("33 copper layers"), "{}", e.message);
    }
}
