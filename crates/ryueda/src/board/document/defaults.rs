//! What `board document create` writes (design 1357). A fabrication
//! document holds the top view with the outline's overall dimensions and
//! the datum, the drill, stackup, impedance (where the board has targets)
//! and files tables, and the fab notes. A custom one is a sheet. Places
//! are left to layout.

use super::*;

fn sheet1(
    size: Option<ryu_draw::paper::Size>,
    orientation: DocOrientation,
    standard: DocStandard,
) -> BTreeMap<Key, Sheet> {
    let size = size.unwrap_or_else(|| ryu_draw::paper::Size::default_for(standard.draw()));
    BTreeMap::from([(
        Key {
            kind: 's',
            number: 1,
        },
        Sheet {
            size: size.as_str().into(),
            orientation,
            scale: None,
        },
    )])
}

pub fn custom(
    name: &str,
    size: Option<ryu_draw::paper::Size>,
    orientation: DocOrientation,
    standard: Option<DocStandard>,
) -> Document {
    Document {
        name: name.into(),
        kind: DocType::Custom,
        standard,
        unit: None,
        precision: None,
        fields: BTreeMap::new(),
        sheets: sheet1(size, orientation, standard.unwrap_or_default()),
        views: BTreeMap::new(),
        annotations: BTreeMap::new(),
    }
}

/// `standard` is the document's own, written only when asked; paper
/// follows it, else ASME's.
pub fn fabrication(
    name: &str,
    size: Option<ryu_draw::paper::Size>,
    orientation: DocOrientation,
    standard: Option<DocStandard>,
    has_targets: bool,
) -> Document {
    let s1 = Key {
        kind: 's',
        number: 1,
    };
    let v1 = Key {
        kind: 'v',
        number: 1,
    };
    let mut d = custom(name, size, orientation, standard);
    d.kind = DocType::Fabrication;
    d.views.insert(
        v1,
        View {
            sheet: s1,
            at: None,
            scale: None,
            side: Side::Top,
            content: Content::Fabrication,
            outlines: None,
            designators: None,
            values: None,
            pin1: None,
            polarity: None,
            dnp: None,
        },
    );
    let mut add = |kind: AnnType, f: &dyn Fn(&mut Annotation)| {
        let k = Key::next(kind.letter(), d.annotations.keys().copied());
        let mut a = Annotation::of(kind);
        f(&mut a);
        d.annotations.insert(k, a);
    };
    for axis in [Axis::X, Axis::Y] {
        add(AnnType::Linear, &|a| {
            a.view = Some(v1);
            a.a = Some("outline".into());
            a.extent = Some(axis);
        });
    }
    add(AnnType::Datum, &|a| a.view = Some(v1));
    let mut kinds = vec![TableKind::Drill, TableKind::Stackup];
    if has_targets {
        kinds.push(TableKind::Impedance);
    }
    kinds.push(TableKind::Layers);
    for t in kinds {
        add(AnnType::Table, &|a| {
            a.sheet = Some(s1);
            a.table = Some(t);
        });
    }
    add(AnnType::Note, &|a| {
        a.sheet = Some(s1);
        a.template = Some("fab-notes".into());
    });
    d
}

/// The assembly document (ryueda 20.E): the top view, the bottom one when
/// parts are placed there, the BOM and DNP tables and the assembly notes.
pub fn assembly(
    name: &str,
    size: Option<ryu_draw::paper::Size>,
    orientation: DocOrientation,
    standard: Option<DocStandard>,
    has_bottom: bool,
) -> Document {
    let s1 = Key {
        kind: 's',
        number: 1,
    };
    let mut d = custom(name, size, orientation, standard);
    d.kind = DocType::Assembly;
    let sides: &[Side] = if has_bottom {
        &[Side::Top, Side::Bottom]
    } else {
        &[Side::Top]
    };
    for (i, side) in sides.iter().enumerate() {
        d.views.insert(
            Key {
                kind: 'v',
                number: i as u32 + 1,
            },
            View::new(s1, *side, Content::Assembly),
        );
    }
    let mut add = |kind: AnnType, f: &dyn Fn(&mut Annotation)| {
        let k = Key::next(kind.letter(), d.annotations.keys().copied());
        let mut a = Annotation::of(kind);
        f(&mut a);
        d.annotations.insert(k, a);
    };
    for t in [TableKind::Bom, TableKind::Dnp] {
        add(AnnType::Table, &|a| {
            a.sheet = Some(s1);
            a.table = Some(t);
        });
    }
    add(AnnType::Note, &|a| {
        a.sheet = Some(s1);
        a.template = Some("assembly-notes".into());
    });
    d
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_assembly_document_has_its_views_tables_and_notes() {
        let d = assembly("Assembly", None, Default::default(), None, true);
        assert_eq!(d.kind, DocType::Assembly);
        let keys: Vec<String> = d
            .views
            .keys()
            .chain(d.annotations.keys())
            .map(ToString::to_string)
            .collect();
        assert_eq!(keys, ["v1", "v2", "n1", "t1", "t2"]);
        let sides: Vec<Side> = d.views.values().map(|v| v.side).collect();
        assert_eq!(sides, [Side::Top, Side::Bottom]);
        assert!(d.views.values().all(|v| v.content == Content::Assembly));
        let tables: Vec<_> = d.annotations.values().filter_map(|a| a.table).collect();
        assert_eq!(tables, [TableKind::Bom, TableKind::Dnp]);
        assert!(
            d.annotations
                .values()
                .any(|a| a.template.as_deref() == Some("assembly-notes"))
        );
        assert!(super::super::judge(&d).is_empty());
        // No bottom parts, no bottom view.
        assert_eq!(
            assembly("A", None, Default::default(), None, false)
                .views
                .len(),
            1
        );
    }

    #[test]
    fn a_fabrication_document_has_its_view_dimensions_datum_tables_and_notes() {
        let d = fabrication("Fabrication", None, Default::default(), None, true);
        let keys: Vec<String> = d
            .views
            .keys()
            .chain(d.annotations.keys())
            .map(ToString::to_string)
            .collect();
        assert_eq!(keys, ["v1", "d1", "d2", "g1", "n1", "t1", "t2", "t3", "t4"]);
        let tables: Vec<_> = d.annotations.values().filter_map(|a| a.table).collect();
        assert_eq!(
            tables,
            [
                TableKind::Drill,
                TableKind::Stackup,
                TableKind::Impedance,
                TableKind::Layers
            ]
        );
        assert_eq!(
            d.sheets[&Key {
                kind: 's',
                number: 1
            }]
                .size,
            "ansi_b"
        );
        assert!(super::super::judge(&d).is_empty());
        // No targets, no impedance table; ISO paper by default under ISO.
        let d = fabrication("F", None, Default::default(), Some(DocStandard::Iso), false);
        assert!(
            d.annotations
                .values()
                .all(|a| a.table != Some(TableKind::Impedance))
        );
        assert_eq!(
            d.sheets[&Key {
                kind: 's',
                number: 1
            }]
                .size,
            "iso_a3"
        );
        assert_eq!(
            custom("C", None, Default::default(), None)
                .annotations
                .len(),
            0
        );
    }
}
