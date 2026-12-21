//! A board document's notes (design 1357): text with `{field}`s, or a
//! built-in template. Fields fill from the document's `fields` and a few
//! the document knows (`board`, `unit_name`). A field with no value prints
//! `{name}?` in the warning colour, and the document's answer lists it
//! (20.E's lint flags it as `dwg_field_missing`).

use super::DocUnit;
use std::collections::BTreeMap;

/// The fabrication notes (IPC-6012, IPC-A-600).
pub const FAB_NOTES: &str = "NOTES:
1. FABRICATE TO IPC-6012 CLASS {class}. ACCEPTABILITY TO IPC-A-600 CLASS {class}.
2. MATERIAL: {material}.
3. FINISH: {finish}.
4. SOLDER MASK: {mask_colour}, BOTH SIDES. SILKSCREEN: {silk_colour}.
5. REMOVE ALL BURRS AND SHARP EDGES.
6. DIMENSIONS ARE IN {unit_name}. DO NOT SCALE DRAWING.";

/// The assembly notes (IPC-A-610, J-STD-001; ryueda 20.E).
pub const ASSEMBLY_NOTES: &str = "NOTES:
1. ASSEMBLE TO IPC-A-610 CLASS {class}. SOLDER TO J-STD-001 CLASS {class}.
2. DO NOT POPULATE PARTS MARKED DNP; THEIR PADS STAY UNSOLDERED.
3. PIN 1 IS MARKED WITH A DOT, A CATHODE WITH A BAR, A POSITIVE TERMINAL WITH +.
4. PARTS ARE ON BOTH SIDES WHERE A VIEW FROM BOTTOM IS SHOWN.
5. DIMENSIONS ARE IN {unit_name}. DO NOT SCALE DRAWING.";

/// A built-in note by name.
pub fn template(name: &str) -> Option<&'static str> {
    match name {
        "fab-notes" => Some(FAB_NOTES),
        "assembly-notes" => Some(ASSEMBLY_NOTES),
        _ => None,
    }
}

/// The fields a document fills itself.
pub fn builtins(board: &str, unit: DocUnit) -> BTreeMap<String, String> {
    let mut m = BTreeMap::new();
    m.insert("board".into(), board.to_owned());
    m.insert(
        "unit_name".into(),
        match unit {
            DocUnit::Mm => "MILLIMETRES",
            DocUnit::In => "INCHES",
        }
        .into(),
    );
    m
}

/// One line of a note, filled, and the fields it lacked.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Line {
    pub text: String,
    pub missing: Vec<String>,
}

/// `text`'s lines with each `{name}` filled from `fields`, then `builtins`.
pub fn fill(
    text: &str,
    fields: &BTreeMap<String, String>,
    builtins: &BTreeMap<String, String>,
) -> Vec<Line> {
    text.split('\n')
        .map(|l| {
            let mut out = String::new();
            let mut missing = Vec::new();
            let mut rest = l;
            while let Some(i) = rest.find('{') {
                out.push_str(&rest[..i]);
                let after = &rest[i + 1..];
                match after.find('}') {
                    Some(j) => {
                        let name = &after[..j];
                        match fields.get(name).or_else(|| builtins.get(name)) {
                            Some(v) => out.push_str(v),
                            None => {
                                out.push_str(&format!("{{{name}}}?"));
                                if !missing.iter().any(|m| m == name) {
                                    missing.push(name.to_owned());
                                }
                            }
                        }
                        rest = &after[j + 1..];
                    }
                    None => {
                        out.push('{');
                        rest = after;
                    }
                }
            }
            out.push_str(rest);
            Line { text: out, missing }
        })
        .collect()
}

/// A note drawn at `at` (its first baseline's start), a leader to `tip`
/// when it has one; lines with a missing field in the warning colour.
pub fn draw(
    lines: &[Line],
    at: ryu_draw::P,
    tip: Option<ryu_draw::P>,
    standard: ryu_draw::Standard,
) -> ryu_draw::dim::Drawn {
    let text: Vec<&str> = lines.iter().map(|l| l.text.as_str()).collect();
    let mut d = ryu_draw::note::draw(standard, &text.join("\n"), at, tip);
    for (item, line) in d.items.iter_mut().zip(lines) {
        if let ryu_draw::Item::Text { colour, .. } = item
            && !line.missing.is_empty()
        {
            *colour = super::build::WARNING;
        }
    }
    d
}

/// A note's height on the sheet: its lines 1.6 apart.
pub fn height(lines: usize, standard: ryu_draw::Standard) -> f64 {
    1.6 * ryu_draw::dim::text_size(standard) * lines as f64
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    #[test]
    fn fields_fill_a_template_and_a_missing_one_is_marked() {
        let mut fields = BTreeMap::new();
        fields.insert("finish".to_owned(), "ENIG".to_owned());
        let lines = fill(
            FAB_NOTES,
            &fields,
            &builtins("Buck", crate::board::document::DocUnit::Mm),
        );
        let text: Vec<&str> = lines.iter().map(|l| l.text.as_str()).collect();
        assert!(text.iter().any(|t| t.contains("FINISH: ENIG.")), "{text:?}");
        assert!(text.iter().any(|t| t.contains("MILLIMETRES")), "{text:?}");
        let class = lines
            .iter()
            .find(|l| l.text.contains("{class}?"))
            .expect("class is missing");
        assert_eq!(class.missing, ["class"]);
        let all: std::collections::BTreeSet<&str> = lines
            .iter()
            .flat_map(|l| l.missing.iter().map(String::as_str))
            .collect();
        assert_eq!(
            all.into_iter().collect::<Vec<_>>(),
            ["class", "mask_colour", "material", "silk_colour"]
        );
        assert_eq!(template("fab-notes"), Some(FAB_NOTES));
        assert_eq!(template("assembly-notes"), Some(ASSEMBLY_NOTES));
        assert_eq!(template("nope"), None);
    }

    #[test]
    fn the_assembly_notes_ask_for_the_class_alone() {
        let lines = fill(
            ASSEMBLY_NOTES,
            &BTreeMap::new(),
            &builtins("Buck", crate::board::document::DocUnit::Mm),
        );
        let missing: std::collections::BTreeSet<&str> = lines
            .iter()
            .flat_map(|l| l.missing.iter().map(String::as_str))
            .collect();
        assert_eq!(missing.into_iter().collect::<Vec<_>>(), ["class"]);
        assert!(lines.iter().any(|l| l.text.contains("IPC-A-610")));
        assert!(lines.iter().any(|l| l.text.contains("DNP")));
    }
}
