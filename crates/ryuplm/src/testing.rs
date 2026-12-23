//! Seeded catalogues for tests, the golden and the fuzz target.

use crate::catalogue::{Class, MANIFEST, Manifest};
use crate::id::ProjectId;
use crate::item::Item;
use crate::units::Unit;
use serde_json::json;
use std::collections::BTreeMap;

/// A catalogue of `n` items from `seed`: three classes, numbers in two
/// schemes and a legacy form (some duplicated, some unschemed), AMLs,
/// declared properties, own lines naming other items.
pub fn catalogue(seed: &str, n: usize) -> BTreeMap<String, Vec<u8>> {
    let mut f = BTreeMap::new();
    let mut m = Manifest::new(ProjectId::from_bytes([7; 16]), Unit::Mm);
    m.classes.insert(
        "fastener".into(),
        Class {
            properties: Some(vec!["thread".into()]),
        },
    );
    m.classes
        .insert("machined".into(), Class { properties: None });
    m.classes.insert("label".into(), Class::default());
    f.insert(MANIFEST.to_owned(), m.to_text().into_bytes());
    let config = json!({"format": 5, "kind": "ryupdm.config",
        "part_number": {"schemes": [
            {"name": "mech", "class": "machined", "pattern": "MECH-\\d{5}", "next": "MECH-{seq:5}"},
            {"name": "fast", "class": "fastener", "pattern": "F\\d{4}", "next": "F{seq:4}"},
            {"name": "legacy", "pattern": "\\d{3}-\\d{4}"}]},
        "properties": {"thread": {"type": "string"}, "finish": {"type": "string"}}});
    f.insert(
        "ryupdm.json".to_owned(),
        crate::canonical::to_string(&config).into_bytes(),
    );
    let mut seeded = crate::ids::Seeded::new(seed);
    for k in 0..n {
        let id = seeded.next().expect("IDs never run out");
        let class = ["fastener", "machined", "label"][k % 3];
        let number = match k % 7 {
            0 => format!("MECH-{:05}", k),
            1 => format!("F{:04}", k),
            2 => format!("{:03}-{:04}", k % 1000, k),
            3 => format!("Legacy {k}/b"),
            // Thirteen numbers shared out: duplicates.
            _ => format!("{:03}-{:04}", k % 13, k % 13),
        };
        let mut item = Item::new(&number);
        item.class = Some(class.into());
        item.name = Some(format!("Item {k}"));
        if class == "fastener" {
            item.properties
                .insert("thread".into(), json!(format!("M{}", 2 + k % 4)));
        }
        if k % 5 == 0 {
            item.aml.push(json!({"manufacturer": format!("Maker {}", k % 4), "mpn": format!("P{k}"), "status": "active"}));
        }
        f.insert(crate::ids::item_path(&id), item.to_text().into_bytes());
    }
    f
}

/// A catalogue with structure from `seed`: [`catalogue`]'s items, with
/// own lines from item k to the next `k % 3` items (never back, so no
/// loop); every tenth item linked to ryucad assembly `a<k>`, whose lines
/// place screw `screw<k>` (no item links it: `bom_unlinked`) and
/// assembly `a<k+10>` (item k+10's), every thirtieth also naming item
/// k+10 by an own line (`bom_line_twice`); every fifteenth linked to
/// ryueda design `d<k>`, whose one line places component `c<k>`, which
/// item k+5 links. The representations' lines are held in memory.
/// Every ninetieth item from the sixtieth (60, 150, 240) has its ryucad
/// assembly marked a PCBA of the ryueda project and its design a design,
/// so the assembly's lines are left out (#1659); every ninetieth from the
/// seventy-fifth (75, 165, 255) has a design that also places the bare
/// board `b<k>`, which item k+3 links (#1657).
pub fn structure(seed: &str, n: usize) -> (BTreeMap<String, Vec<u8>>, crate::reps::Fixed) {
    use crate::id::Id;
    use crate::item::{ItemRef, Line, Link};
    use crate::reps::RepLine;
    let mut f = catalogue(seed, n);
    let cat = crate::load::Catalogue::load(&f).expect("the seeded catalogue reads");
    let ids: Vec<Id> = cat.items.keys().cloned().collect();
    let mut items: Vec<Item> = ids.iter().map(|id| Item::clone(&cat.items[id])).collect();
    let (cad, eda) = (
        ProjectId::from_bytes([3; 16]),
        ProjectId::from_bytes([4; 16]),
    );
    let part = |s: String| Id::parse(&s, "part").expect("a part ID");
    let mut reps = crate::reps::Fixed::default();
    let mut made = 0u64;
    for k in 0..ids.len() {
        let mut add: Vec<(usize, String)> = (1..=(k % 3))
            .filter(|d| k + d < ids.len())
            .map(|d| (k + d, format!("{}", 1 + k % 4)))
            .collect();
        if k % 30 == 0 && k + 10 < ids.len() {
            add.push((k + 10, "2".to_owned()));
        }
        for (child, quantity) in add {
            made += 1;
            let find = format!("{}", 10 * (items[k].bom.len() + 1));
            items[k].bom.push(Line {
                line: Id::parse(&crate::ids::text(made), "line").expect("a line ID"),
                item: ItemRef {
                    catalogue: None,
                    item: ids[child].clone(),
                },
                quantity,
                unit: None,
                find: Some(find),
                refdes: None,
                notes: None,
            });
        }
        if k % 10 == 0 {
            items[k].links.push(Link {
                product: "ryucad".into(),
                project: cad.clone(),
                part: part(format!("a{k}")),
            });
            let mut lines = vec![RepLine {
                key: format!("screw{k}"),
                project: Some(cad.clone()),
                part: part(format!("screw{k}")),
                quantity: 4,
                find: Some("1".into()),
                refdes: None,
            }];
            if k + 10 < ids.len() {
                lines.push(RepLine {
                    key: format!("a{}", k + 10),
                    project: Some(cad.clone()),
                    part: part(format!("a{}", k + 10)),
                    quantity: 2,
                    find: Some("2".into()),
                    refdes: None,
                });
            }
            reps.0
                .insert(("ryucad".into(), cad.clone(), part(format!("a{k}"))), lines);
            if k % 90 == 60 {
                // A PCBA's assembly beside its design (item k links d<k>).
                reps.1.insert(
                    ("ryucad".into(), cad.clone(), part(format!("a{k}"))),
                    crate::reps::Shape::Pcba {
                        project: Some(eda.clone()),
                    },
                );
            }
        }
        if k % 15 == 0 {
            items[k].links.push(Link {
                product: "ryueda".into(),
                project: eda.clone(),
                part: part(format!("d{k}")),
            });
            let mut lines = vec![RepLine {
                key: format!("self/c{k}\u{0}10k\u{0}R0603"),
                project: Some(eda.clone()),
                part: part(format!("c{k}")),
                quantity: 3,
                find: None,
                refdes: Some("R1,R2,R3".into()),
            }];
            if k % 90 == 75 && k + 3 < ids.len() {
                // The design's bare board, linked by item k+3 (#1657).
                lines.push(RepLine {
                    key: format!("board/b{k}\u{0}main\u{0}"),
                    project: Some(eda.clone()),
                    part: part(format!("b{k}")),
                    quantity: 1,
                    find: None,
                    refdes: None,
                });
                items[k + 3].links.push(Link {
                    product: "ryueda".into(),
                    project: eda.clone(),
                    part: part(format!("b{k}")),
                });
                reps.0.insert(
                    ("ryueda".into(), eda.clone(), part(format!("b{k}"))),
                    Vec::new(),
                );
            }
            reps.0
                .insert(("ryueda".into(), eda.clone(), part(format!("d{k}"))), lines);
            if k % 90 == 60 {
                reps.1.insert(
                    ("ryueda".into(), eda.clone(), part(format!("d{k}"))),
                    crate::reps::Shape::Design,
                );
            }
            if k + 5 < ids.len() {
                items[k + 5].links.push(Link {
                    product: "ryueda".into(),
                    project: eda.clone(),
                    part: part(format!("c{k}")),
                });
                reps.0.insert(
                    ("ryueda".into(), eda.clone(), part(format!("c{k}"))),
                    Vec::new(),
                );
            }
        }
    }
    for (id, item) in ids.iter().zip(&items) {
        f.insert(crate::ids::item_path(id), item.to_text().into_bytes());
    }
    (f, reps)
}

/// A seeded import (the golden's and the fuzz target's): a catalogue's
/// files (two classes, a `mech` scheme, `thread` and `length` declared,
/// and a third of `n` items made by hand with numbers the source also has,
/// so a first import adopts them, some with other descriptions so it
/// reports conflicts), the mapping (numbers kept, class rules, a regex, a
/// value table, a unit, an AML group, a parent column), a first CSV of `n`
/// rows (every sixth past the tenth a line of an earlier row), and a second
/// in which every fifth row's description changes, every seventh line's
/// quantity changes, every eleventh row that is no parent is gone, and
/// twenty new rows appear.
pub fn import_source(
    seed: &str,
    n: usize,
) -> (
    BTreeMap<String, Vec<u8>>,
    crate::import::mapping::Mapping,
    String,
    String,
) {
    let mut f = BTreeMap::new();
    let mut m = Manifest::new(ProjectId::from_bytes([9; 16]), Unit::Mm);
    for c in ["fastener", "machined"] {
        m.classes.insert(c.into(), Class { properties: None });
    }
    f.insert(MANIFEST.to_owned(), m.to_text().into_bytes());
    let config = json!({"format": 5, "kind": "ryupdm.config",
        "part_number": {"schemes": [
            {"name": "mech", "pattern": "MECH-\\d{5}", "next": "MECH-{seq:5}"},
            {"name": "plain", "pattern": "P-\\d{5}"}]},
        "properties": {"thread": {"type": "string"}, "length": {"type": "quantity", "dim": "length"}}});
    f.insert(
        "ryupdm.json".to_owned(),
        crate::canonical::to_string(&config).into_bytes(),
    );
    let mut seeded = crate::ids::Seeded::new(seed);
    for k in (0..n).filter(|k| k % 3 == 1) {
        let id = seeded.next().expect("IDs never run out");
        let mut item = Item::new(&format!("P-{k:05}"));
        item.description = Some(if k % 2 == 0 {
            format!("Hand {k}")
        } else {
            desc(k)
        });
        f.insert(crate::ids::item_path(&id), item.to_text().into_bytes());
    }
    let mapping = crate::import::mapping::Mapping::from_json(
        "seeded",
        &json!({"format": 1, "kind": "ryuplm.import", "reader": {"type": "csv"}, "key": "ID",
            "fields": {
                "number": {"from": "PN", "trim": true},
                "description": {"from": "Desc", "trim": true},
                "properties.thread": {"from": "Desc", "regex": "\\b(M\\d+)\\b"},
                "properties.length": {"from": "Len", "unit": "mm"},
                "make_buy": {"from": "Src", "values": {"M": "make", "P": "buy"}},
                "aml.0.manufacturer": {"from": "Mfr"},
                "aml.0.mpn": {"from": "MPN"}},
            "class": [{"when": {"Kind": "S"}, "class": "fastener"}, {"class": "machined"}],
            "bom": {"parent": "Parent", "quantity": "Qty"}}),
    )
    .expect("the seeded mapping reads");
    fn desc(k: usize) -> String {
        if k.is_multiple_of(3) {
            format!("Screw M{} x {}", 3 + k % 5, 4 + k % 9)
        } else {
            format!("Part {k}")
        }
    }
    let row = |k: usize, second: bool| -> String {
        let mut d = desc(k);
        if second && k.is_multiple_of(5) {
            d += " rev B";
        }
        let parent = (k > 10 && k.is_multiple_of(6)).then(|| k / 10 + 1);
        let mut qty = 1 + k % 3;
        if second && k.is_multiple_of(7) {
            qty += 1;
        }
        let (mfr, mpn) = if k % 4 == 1 {
            (format!("Maker {}", k % 6), format!("MP-{k}"))
        } else {
            (String::new(), String::new())
        };
        format!(
            "{},P-{k:05},{d},{},{},{mfr},{mpn},{},{},{},n{}\n",
            k + 1,
            if k.is_multiple_of(2) { "P" } else { "M" },
            if k.is_multiple_of(4) {
                String::new()
            } else {
                (k % 50).to_string()
            },
            if k.is_multiple_of(3) { "S" } else { "" },
            parent.map(|p| p.to_string()).unwrap_or_default(),
            if parent.is_some() {
                qty.to_string()
            } else {
                String::new()
            },
            k % 7,
        )
    };
    let header = "ID,PN,Desc,Src,Len,Mfr,MPN,Kind,Parent,Qty,Note\n";
    let mut first = header.to_owned();
    let mut second = header.to_owned();
    for k in 0..n {
        first += &row(k, false);
        // Rows up to n / 10 are parents: they stay.
        if !(k % 11 == 0 && k > n / 10 + 1) {
            second += &row(k, true);
        }
    }
    for k in n..n + 20 {
        second += &row(k, true);
    }
    (f, mapping, first, second)
}

/// A CSV's rows (comma-delimited, header first) as the same records in
/// JSON (`{"records": [{column: cell}]}`) and in XML
/// (`<Export><Record><column>cell</column></Record></Export>`), for the
/// tree readers' tests and bars (design 935). Every cell is written, empty
/// or not, so a JSON table has every column the CSV has; an XML element
/// with no text gives no column, as the reader decides. The columns must
/// be XML names.
pub fn csv_as_trees(csv: &str) -> (String, String) {
    let raw = crate::import::csv::parse(csv, ',').expect("the CSV reads");
    let mut rows = raw.into_iter().map(|(_, c)| c);
    let header = rows.next().expect("a header row");
    let empty = String::new();
    let esc = |s: &str| {
        s.replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;")
    };
    let mut json = String::from("{\"records\": [");
    let mut xml = String::from("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<Export>\n");
    let mut first = true;
    for r in rows {
        if r.iter().all(|c| c.trim().is_empty()) {
            continue;
        }
        if !first {
            json.push(',');
        }
        first = false;
        json.push_str("\n {");
        xml.push_str(" <Record>");
        for (j, (h, c)) in header
            .iter()
            .zip(r.iter().chain(std::iter::repeat(&empty)))
            .enumerate()
        {
            if j > 0 {
                json.push_str(", ");
            }
            json.push_str(&serde_json::to_string(h).expect("a string"));
            json.push_str(": ");
            json.push_str(&serde_json::to_string(c).expect("a string"));
            xml.push_str(&format!("<{h}>{}</{h}>", esc(c)));
        }
        json.push('}');
        xml.push_str("</Record>\n");
    }
    json.push_str("\n]}\n");
    xml.push_str("</Export>\n");
    (json, xml)
}

/// Mapping `m`, written for a CSV, for the trees [`csv_as_trees`] makes:
/// a JSON reader at `/records` naming each column `/<column>`, or an XML
/// reader at `/Export/Record` naming each column by its element.
pub fn tree_mapping(
    m: &crate::import::mapping::Mapping,
    kind: crate::import::mapping::ReaderKind,
) -> crate::import::mapping::Mapping {
    use crate::import::mapping::{Reader, ReaderKind};
    let name = |c: &str| match kind {
        ReaderKind::Json => format!("/{}", crate::import::json::escape(c)),
        _ => c.to_owned(),
    };
    let mut t = m.clone();
    t.reader = Reader {
        kind,
        file: None,
        encoding: None,
        delimiter: None,
        sheet: None,
        header_row: 1,
        records: Some(
            if kind == ReaderKind::Json {
                "/records"
            } else {
                "/Export/Record"
            }
            .to_owned(),
        ),
        children: None,
        lines: false,
    };
    t.key = name(&m.key);
    for f in t.fields.values_mut().filter(|f| f.value.is_none()) {
        f.from = name(&f.from);
    }
    for r in &mut t.class {
        r.when = r.when.iter().map(|(k, v)| (name(k), v.clone())).collect();
    }
    if let Some(b) = &mut t.bom {
        b.quantity = name(&b.quantity);
        for c in [&mut b.parent, &mut b.level, &mut b.find, &mut b.refdes]
            .into_iter()
            .flatten()
        {
            *c = name(c);
        }
    }
    t
}

/// A seeded master and a legacy revision history for it (design 935):
/// `import_source`'s first source imported, then for every other row's
/// number one to four revisions, dated in two patterns, every fifth
/// key's last revision in work, every seventeenth key's labels outside
/// the letters scheme. Returns the catalogue's files with the master
/// imported, the history mapping and its CSV.
pub fn history_source(
    seed: &str,
    n: usize,
) -> (
    BTreeMap<String, Vec<u8>>,
    crate::import::mapping::Mapping,
    String,
) {
    let (mut files, master, csv, _) = import_source(seed, n);
    let config = ryupdm::config::Config::read_in(&files, crate::catalogue::NAME)
        .expect("the seeded settings read");
    let cat = crate::load::Catalogue::load(&files).expect("the seeded catalogue loads");
    let table = crate::import::rows::Table::from_raw(
        crate::import::csv::parse(&csv, ',').expect("the CSV reads"),
        1,
    )
    .expect("a table");
    let (rows, _) =
        crate::import::records::map(&table, &master, &config, cat.manifest.default_unit)
            .expect("the master maps");
    let out = crate::import::run::plan(&files, &cat, &config, &master, &rows, None, 10)
        .expect("the master plans");
    for (id, it) in &out.items {
        files.insert(crate::ids::item_path(id), it.to_text().into_bytes());
    }
    let mapping = crate::import::mapping::Mapping::from_json(
        "history",
        &json!({"format": 2, "kind": "ryuplm.import",
            "reader": {"type": "csv"}, "key": "PN",
            "fields": {"number": {"from": "PN", "trim": true}}, "numbers": "keep",
            "history": {"revision": "Rev",
                "date": {"from": "Released", "date": ["DD/MM/YYYY", "YYYY-MM-DD"]},
                "state": "Lifecycle", "change": "ECO", "author": "By",
                "released": {"Lifecycle": "Released"}}}),
    )
    .expect("the history mapping reads");
    let mut h = String::from("PN,Rev,Released,Lifecycle,ECO,By,Title\n");
    for k in (0..n).filter(|k| k % 2 == 0) {
        let revs = 1 + k % 4;
        for r in 0..revs {
            let label = if k % 17 == 0 {
                format!("X{}", r + 1)
            } else {
                ryupdm::label::label(ryupdm::config::Scheme::Letters, r as u64 + 1)
            };
            let in_work = k % 5 == 0 && r + 1 == revs;
            let (day, month, year) = (1 + (k + r) % 28, 1 + (k + 3 * r) % 12, 2010 + r);
            let date = if in_work {
                String::new()
            } else if (k + r) % 2 == 0 {
                format!("{day:02}/{month:02}/{year}")
            } else {
                format!("{year}-{month:02}-{day:02}")
            };
            h += &format!(
                "P-{k:05},{label},{date},{},ECO-{k}-{r},Author {},Part {k} at {label}\n",
                if in_work { "In Work" } else { "Released" },
                k % 9
            );
        }
    }
    (files, mapping, h)
}

/// A cell for [`xlsx`]: a shared string, an inline string, a number as
/// written, a boolean, or no cell at all (the next one keeps its column).
#[derive(Clone, Copy, Debug)]
pub enum Cell<'a> {
    Str(&'a str),
    Inline(&'a str),
    Num(&'a str),
    Bool(bool),
    Skip,
}

fn escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn column(mut c: usize) -> String {
    let mut s = Vec::new();
    loop {
        s.push(b'A' + (c % 26) as u8);
        if c < 26 {
            break;
        }
        c = c / 26 - 1;
    }
    s.reverse();
    String::from_utf8(s).expect("ASCII")
}

/// An XLSX workbook of `sheets`, as a spreadsheet program writes one:
/// shared strings with one rich-text run in every other, `r` references,
/// an empty row left out. Written by us, for tests and the fixtures.
pub fn xlsx(sheets: &[(&str, Vec<Vec<Cell>>)]) -> Vec<u8> {
    const NS: &str = "http://schemas.openxmlformats.org/spreadsheetml/2006/main";
    const R: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
    let mut shared: Vec<String> = Vec::new();
    let mut parts: Vec<(String, String)> = Vec::new();
    for (k, (_, rows)) in sheets.iter().enumerate() {
        let mut x = format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<worksheet xmlns=\"{NS}\"><sheetData>"
        );
        for (i, row) in rows.iter().enumerate() {
            if row.is_empty() {
                continue;
            }
            x += &format!("<row r=\"{}\">", i + 1);
            for (j, c) in row.iter().enumerate() {
                let r = format!("{}{}", column(j), i + 1);
                match c {
                    Cell::Skip => {}
                    Cell::Str(s) => {
                        let at = shared.iter().position(|x| x == s).unwrap_or_else(|| {
                            shared.push((*s).to_owned());
                            shared.len() - 1
                        });
                        x += &format!("<c r=\"{r}\" t=\"s\"><v>{at}</v></c>");
                    }
                    Cell::Inline(s) => {
                        x += &format!(
                            "<c r=\"{r}\" t=\"inlineStr\"><is><t xml:space=\"preserve\">{}</t></is></c>",
                            escape(s)
                        )
                    }
                    Cell::Num(n) => x += &format!("<c r=\"{r}\"><v>{n}</v></c>"),
                    Cell::Bool(b) => {
                        x += &format!("<c r=\"{r}\" t=\"b\"><v>{}</v></c>", u8::from(*b))
                    }
                }
            }
            x += "</row>";
        }
        x += "</sheetData></worksheet>";
        parts.push((format!("xl/worksheets/sheet{}.xml", k + 1), x));
    }
    let mut sst = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<sst xmlns=\"{NS}\" count=\"{0}\" uniqueCount=\"{0}\">",
        shared.len()
    );
    for (i, s) in shared.iter().enumerate() {
        sst += &if i % 2 == 1 {
            format!(
                "<si><r><t xml:space=\"preserve\">{}</t></r></si>",
                escape(s)
            )
        } else {
            format!("<si><t>{}</t></si>", escape(s))
        };
    }
    sst += "</sst>";
    let mut wb = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<workbook xmlns=\"{NS}\" xmlns:r=\"{R}\"><sheets>"
    );
    let mut rels = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">",
    );
    for (k, (name, _)) in sheets.iter().enumerate() {
        wb += &format!(
            "<sheet name=\"{}\" sheetId=\"{}\" r:id=\"rId{}\"/>",
            escape(name),
            k + 1,
            k + 1
        );
        rels += &format!(
            "<Relationship Id=\"rId{}\" Type=\"{R}/worksheet\" Target=\"worksheets/sheet{}.xml\"/>",
            k + 1,
            k + 1
        );
    }
    wb += "</sheets></workbook>";
    rels += &format!(
        "<Relationship Id=\"rId{}\" Type=\"{R}/sharedStrings\" Target=\"sharedStrings.xml\"/></Relationships>",
        sheets.len() + 1
    );
    let types = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\"><Default Extension=\"xml\" ContentType=\"application/xml\"/><Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/><Override PartName=\"/xl/workbook.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml\"/></Types>".to_owned();
    let root_rels = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\"><Relationship Id=\"rId1\" Type=\"{R}/officeDocument\" Target=\"xl/workbook.xml\"/></Relationships>"
    );
    let mut all: Vec<(String, String)> = vec![
        ("[Content_Types].xml".into(), types),
        ("_rels/.rels".into(), root_rels),
        ("xl/workbook.xml".into(), wb),
        ("xl/_rels/workbook.xml.rels".into(), rels),
        ("xl/sharedStrings.xml".into(), sst),
    ];
    all.extend(parts);
    let entries: Vec<(&str, &[u8])> = all
        .iter()
        .map(|(n, t)| (n.as_str(), t.as_bytes()))
        .collect();
    ryupdm::package::zip::write(&entries).expect("a small workbook fits a zip")
}

/// [`catalogue`]'s `n` items with `m` documents from `seed`: a document
/// scheme, numbers in it, some legacy, two shared; each document's bytes
/// seeded (1 to 4,096 bytes from BLAKE3 of the seed and its index), every
/// eleventh changed after its record was written, every thirteenth
/// missing, every seventeenth on the service; item k naming documents k %
/// m and (k * 7) % m, every nineteenth also one this catalogue lacks.
pub fn documents(seed: &str, n: usize, m: usize) -> BTreeMap<String, Vec<u8>> {
    let mut f = catalogue(seed, n);
    let config = json!({"format": 7, "kind": "ryupdm.config",
        "part_number": {"schemes": [
            {"name": "mech", "class": "machined", "pattern": "MECH-\\d{5}", "next": "MECH-{seq:5}"},
            {"name": "fast", "class": "fastener", "pattern": "F\\d{4}", "next": "F{seq:4}"},
            {"name": "legacy", "pattern": "\\d{3}-\\d{4}"},
            {"name": "doc", "kind": "document", "pattern": "DOC-\\d{4}", "next": "DOC-{seq:4}"}]},
        "properties": {"thread": {"type": "string"}, "finish": {"type": "string"}}});
    f.insert(
        "ryupdm.json".to_owned(),
        crate::canonical::to_string(&config).into_bytes(),
    );
    let doc_seed = format!("{seed}.documents");
    let mut seeded = crate::ids::Seeded::new(&doc_seed);
    let mut ids = Vec::new();
    for k in 0..m {
        let id = seeded.next().expect("IDs never run out");
        let len = 1 + (crate::ids::seeded_bits(seed, k as u64) % 4096) as usize;
        let mut bytes = vec![0u8; len];
        let mut h = blake3::Hasher::new();
        h.update(seed.as_bytes());
        h.update(&(k as u64).to_le_bytes());
        h.finalize_xof().fill(&mut bytes);
        let number = match k % 5 {
            0..=2 => format!("DOC-{:04}", k),
            3 => format!("Legacy spec {k}"),
            _ => format!("DOC-{:04}", k % 2), // shared: duplicates
        };
        let name = [
            "Spec.pdf",
            "datasheet.PDF",
            "drawing 1.dxf",
            "cert.png",
            "notes.txt",
        ][k % 5];
        let mut d = crate::document::Document::new(
            &number,
            &format!("Document {k}"),
            crate::document::File::of(name, &bytes, None).expect("a seeded file"),
        );
        d.doc_type = crate::document::TYPES[k % 6].to_owned();
        if k % 17 == 0 {
            d.storage = crate::document::Storage::Service;
        }
        f.insert(crate::ids::document_path(&id), d.to_text().into_bytes());
        if d.storage == crate::document::Storage::Git && k % 13 != 0 {
            if k % 11 == 0 {
                bytes[0] ^= 0xff;
            }
            f.insert(crate::ids::bytes_path(&id, &d.file.name), bytes);
        }
        ids.push(id);
    }
    let item_ids: Vec<crate::id::Id> = f.keys().filter_map(|p| crate::ids::item_of(p)).collect();
    for (k, iid) in item_ids.iter().enumerate() {
        if m == 0 {
            break;
        }
        let path = crate::ids::item_path(iid);
        let mut item = Item::read(iid, &f[&path]).expect("a seeded item");
        for j in [k % m, (k * 7) % m] {
            item.documents.push(crate::document::DocRef {
                catalogue: None,
                document: ids[j].clone(),
            });
        }
        if k % 19 == 0 {
            item.documents
                .push(crate::document::DocRef::parse("zzzzzzzzzzzzf").expect("an ID"));
        }
        item.documents.sort();
        item.documents.dedup();
        f.insert(path, item.to_text().into_bytes());
    }
    f
}

/// A catalogue judging evidence (design 1028): `rohs` asks for it; two
/// certificates with their bytes, `00000000000a1` valid until 2026-06-30
/// and `00000000000a2` until 2027-06-30; item `…1` declares rohs on the
/// first, `…2` on both, `…3` with none. Answers the files and the two IDs.
pub fn evidence_files() -> (BTreeMap<String, Vec<u8>>, crate::id::Id, crate::id::Id) {
    use crate::compliance::{Declaration, Status};
    use crate::document::{DocRef, Document, File};
    use crate::id::Id;
    let mut f = BTreeMap::new();
    let mut m = Manifest::new(ProjectId::from_bytes([7; 16]), Unit::Mm);
    m.compliance.regulations.insert(
        "rohs".into(),
        crate::regulation::Regulation {
            title: "EU RoHS".into(),
            evidence: true,
            ..Default::default()
        },
    );
    f.insert(MANIFEST.to_owned(), m.to_text().into_bytes());
    let mut docs = Vec::new();
    for (k, until) in [
        ("00000000000a1", "2026-06-30"),
        ("00000000000a2", "2027-06-30"),
    ] {
        let id = Id::parse(k, "document").expect("an ID");
        let bytes = format!("%PDF cert {k}").into_bytes();
        let mut d = Document::new(
            &format!("CERT-{k}"),
            "RoHS certificate",
            File::of("cert.pdf", &bytes, None).expect("a file"),
        );
        d.doc_type = "certificate".into();
        d.valid_until = crate::day::Day::parse(until);
        f.insert(crate::ids::document_path(&id), d.to_text().into_bytes());
        f.insert(crate::ids::bytes_path(&id, "cert.pdf"), bytes);
        docs.push(id);
    }
    for (k, evidence) in [(1, vec![0]), (2, vec![0, 1]), (3, vec![])] {
        let id = Id::parse(&format!("000000000000{k}"), "item").expect("an ID");
        let mut item = Item::new(&format!("A-{k}"));
        let mut d = Declaration::new(Status::Compliant);
        for e in evidence {
            d.evidence.push(DocRef {
                catalogue: None,
                document: docs[e].clone(),
            });
        }
        item.compliance.insert("rohs".into(), d);
        f.insert(crate::ids::item_path(&id), item.to_text().into_bytes());
    }
    (f, docs[0].clone(), docs[1].clone())
}

/// `cat`'s manifest and items written under `dir` as a catalogue of
/// project `project`: another catalogue for tests. Answers the project ID.
pub fn write_catalogue_with_project(
    dir: &std::path::Path,
    cat: &crate::load::Catalogue,
    project: ProjectId,
) -> String {
    let mut m = cat.manifest.clone();
    m.project = project.clone();
    let mut files: Vec<(String, Vec<u8>)> = vec![(MANIFEST.to_owned(), m.to_text().into_bytes())];
    for (id, item) in &cat.items {
        files.push((crate::ids::item_path(id), item.to_text().into_bytes()));
    }
    for (p, b) in files {
        let at = dir.join(p);
        std::fs::create_dir_all(at.parent().expect("a folder")).expect("written");
        std::fs::write(at, b).expect("written");
    }
    project.to_string()
}

/// A catalogue declaring `rohs` with `n` items from `seed`: item k has 0
/// to 3 own lines, only to later items (no loop, no AML), and about a
/// third declare one of the five statuses at random. For the rollup's
/// property test.
pub fn random_dag(seed: u64, n: usize) -> BTreeMap<String, Vec<u8>> {
    use crate::compliance::{Declaration, Status, Substance};
    let mut f = BTreeMap::new();
    let mut m = Manifest::new(ProjectId::from_bytes([7; 16]), Unit::Mm);
    m.compliance.regulations.insert(
        "rohs".into(),
        crate::regulation::Regulation {
            title: "RoHS".into(),
            ..Default::default()
        },
    );
    f.insert(MANIFEST.to_owned(), m.to_text().into_bytes());
    let mut x = seed
        .wrapping_mul(6364136223846793005)
        .wrapping_add(1442695040888963407);
    let mut next = move || {
        x = x
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        x >> 33
    };
    let name = format!("dag{seed}");
    let mut seeded = crate::ids::Seeded::new(&name);
    let ids: Vec<crate::id::Id> = (0..n).map(|_| seeded.next().expect("IDs")).collect();
    let mut line = 0u64;
    for k in 0..n {
        let mut item = Item::new(&format!("D-{k}"));
        let lines = if k + 1 < n { next() % 4 } else { 0 };
        for _ in 0..lines {
            let child = k + 1 + (next() as usize % (n - k - 1));
            line += 1;
            item.bom.push(crate::item::Line {
                line: crate::id::Id::parse(&crate::ids::text(line), "line").expect("a line ID"),
                item: crate::item::ItemRef {
                    catalogue: None,
                    item: ids[child].clone(),
                },
                quantity: "1".into(),
                unit: None,
                find: None,
                refdes: None,
                notes: None,
            });
        }
        if next() % 3 == 0 {
            let s = [
                Status::Compliant,
                Status::Exempt,
                Status::Contains,
                Status::NotCompliant,
                Status::NotApplicable,
            ][next() as usize % 5];
            let mut d = Declaration::new(s);
            if s == Status::Exempt {
                d.exemptions = vec!["7(a)".into()];
            }
            if s == Status::Contains {
                d.substances = vec![Substance {
                    name: "Lead".into(),
                    cas: None,
                    fraction: None,
                }];
            }
            item.compliance.insert("rohs".into(), d);
        }
        f.insert(crate::ids::item_path(&ids[k]), item.to_text().into_bytes());
    }
    f
}

/// [`structure`] declaring compliance (design 1028): `rohs` (required,
/// evidence) and `reach` (fasteners and machined parts, revising), twenty
/// certificates (certificate j valid until 2026-0(1 + j % 9)-28, every
/// fourth undated), declarations on leaves by `k % 5` (compliant, exempt
/// 7(a) or 6(c), none, contains lead, not applicable), every third parent
/// claiming compliant, `reach` on every second leaf (every seventh
/// contains), `rohs` on the AML entries of every tenth item, and evidence
/// on two declared leaves in three.
pub fn compliance(seed: &str, n: usize) -> (BTreeMap<String, Vec<u8>>, crate::reps::Fixed) {
    compliance_with(seed, n, false)
}

/// [`compliance`] with every eleventh declared leaf's `rohs` turned to
/// `not_compliant`.
pub fn compliance_edited(seed: &str, n: usize) -> (BTreeMap<String, Vec<u8>>, crate::reps::Fixed) {
    compliance_with(seed, n, true)
}

fn compliance_with(
    seed: &str,
    n: usize,
    edited: bool,
) -> (BTreeMap<String, Vec<u8>>, crate::reps::Fixed) {
    use crate::compliance::{Declaration, Status, Substance};
    use crate::document::{DocRef, Document, File};
    let (mut f, reps) = structure(seed, n);
    let mut m = Manifest::read(&f[MANIFEST]).expect("the seeded manifest");
    m.compliance.regulations.insert(
        "rohs".into(),
        crate::regulation::Regulation {
            title: "EU RoHS".into(),
            required: true,
            evidence: true,
            ..Default::default()
        },
    );
    m.compliance.regulations.insert(
        "reach".into(),
        crate::regulation::Regulation {
            title: "EU REACH Article 33".into(),
            classes: Some(vec!["fastener".into(), "machined".into()]),
            revising: true,
            ..Default::default()
        },
    );
    m.compliance.warn_days = Some(30);
    f.insert(MANIFEST.to_owned(), m.to_text().into_bytes());
    let cat = crate::load::Catalogue::load(&f).expect("the seeded catalogue reads");
    let cert_seed = format!("{seed}.certs");
    let mut seeded = crate::ids::Seeded::new(&cert_seed);
    let mut certs = Vec::new();
    for j in 0..20 {
        let id = loop {
            let id = seeded.next().expect("IDs never run out");
            if !cat.items.contains_key(&id) {
                break id;
            }
        };
        let bytes = format!("%PDF cert {j}").into_bytes();
        let mut d = Document::new(
            &format!("CERT-{j:03}"),
            &format!("Certificate {j}"),
            File::of("cert.pdf", &bytes, None).expect("a seeded file"),
        );
        d.doc_type = "certificate".into();
        if j % 4 != 0 {
            d.valid_until = crate::day::Day::parse(&format!("2026-0{}-28", 1 + j % 9));
        }
        f.insert(crate::ids::document_path(&id), d.to_text().into_bytes());
        f.insert(crate::ids::bytes_path(&id, "cert.pdf"), bytes);
        certs.push(id);
    }
    let mut declared_leaves = 0usize;
    for (k, (id, item)) in cat.items.iter().enumerate() {
        let mut item = Item::clone(item);
        let leaf = item.bom.is_empty() && item.links.is_empty();
        if leaf {
            let status = match k % 5 {
                0 => Some(Status::Compliant),
                1 => Some(Status::Exempt),
                2 => None,
                3 => Some(Status::Contains),
                _ => Some(Status::NotApplicable),
            };
            if let Some(mut s) = status {
                declared_leaves += 1;
                if edited && declared_leaves.is_multiple_of(11) {
                    s = Status::NotCompliant;
                }
                let mut d = Declaration::new(s);
                if s == Status::Exempt {
                    d.exemptions = vec![if k % 2 == 0 { "7(a)" } else { "6(c)" }.into()];
                }
                if s == Status::Contains {
                    d.substances = vec![Substance {
                        name: "Lead".into(),
                        cas: Some("7439-92-1".into()),
                        fraction: Some("0.0012".into()),
                    }];
                }
                if s != Status::NotApplicable && k % 3 != 2 {
                    d.evidence.push(DocRef {
                        catalogue: None,
                        document: certs[k % 20].clone(),
                    });
                }
                item.compliance.insert("rohs".into(), d);
            }
            if k % 2 == 0 {
                let s = if k % 7 == 0 {
                    Status::Contains
                } else {
                    Status::Compliant
                };
                let mut d = Declaration::new(s);
                if s == Status::Contains {
                    d.substances = vec![Substance {
                        name: "Lead".into(),
                        cas: None,
                        fraction: None,
                    }];
                }
                item.compliance.insert("reach".into(), d);
            }
        } else if k % 3 == 0 {
            item.compliance
                .insert("rohs".into(), Declaration::new(Status::Compliant));
        }
        if k % 10 == 0 {
            for a in item.aml.iter_mut() {
                a["compliance"] = serde_json::json!({"rohs": {"status": "compliant"}});
            }
        }
        f.insert(crate::ids::item_path(id), item.to_text().into_bytes());
    }
    (f, reps)
}

/// [`structure`] with costs (design 1028): the catalogue's currency USD;
/// every leaf but each seventh records a cost, `amount` from the seed's
/// own sequence with two to six decimals, every third in EUR, every
/// fourth per 100, every fifth per 3 (a quotient that doesn't end); every
/// thirteenth assembly records its own cost, so rolling stops there.
/// Some own lines get quantities with decimals, and every eleventh own
/// line names the child in `kg`, a unit mismatch.
pub fn costs(seed: &str, n: usize) -> (BTreeMap<String, Vec<u8>>, crate::reps::Fixed) {
    costs_with(seed, n, false)
}

/// [`costs`] with every fifth recorded amount doubled: the golden's diff.
pub fn costs_edited(seed: &str, n: usize) -> (BTreeMap<String, Vec<u8>>, crate::reps::Fixed) {
    costs_with(seed, n, true)
}

fn costs_with(
    seed: &str,
    n: usize,
    edited: bool,
) -> (BTreeMap<String, Vec<u8>>, crate::reps::Fixed) {
    use crate::cost::Cost;
    let (mut f, reps) = structure(seed, n);
    let mut m = Manifest::read(&f[MANIFEST]).expect("the seeded manifest");
    m.cost.currency = Some("USD".into());
    f.insert(MANIFEST.to_owned(), m.to_text().into_bytes());
    let cat = crate::load::Catalogue::load(&f).expect("the seeded catalogue reads");
    let mut x: u64 = seed.bytes().fold(1469598103934665603u64, |h, b| {
        (h ^ u64::from(b)).wrapping_mul(1099511628211)
    });
    let mut next = move || {
        x = x
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        x >> 33
    };
    let mut priced = 0usize;
    for (k, (id, item)) in cat.items.iter().enumerate() {
        let mut item = Item::clone(item);
        let leaf = item.bom.is_empty() && item.links.is_empty();
        if (leaf && k % 7 != 0) || (!leaf && k % 13 == 0) {
            priced += 1;
            let places = 2 + (next() % 5) as usize;
            let cents = next() % 10u64.pow(places as u32 + 3);
            let mut amount = format!("{cents:0>w$}", w = places + 1);
            amount.insert(amount.len() - places, '.');
            if edited && priced.is_multiple_of(5) {
                let d = crate::decimal::Dec::parse(&amount).expect("seeded");
                amount = d.add(&d).to_string();
            }
            let mut c = Cost::new(&amount);
            if k % 3 == 0 {
                c.currency = Some("EUR".into());
            }
            if k % 4 == 0 {
                c.per = Some("100".into());
            } else if k % 5 == 0 {
                c.per = Some("3".into());
            }
            if k % 2 == 0 {
                c.as_of = crate::day::Day::parse("2026-10-01");
                c.source = Some(format!("Quote Q-{k}"));
            }
            item.cost = Some(Box::new(c));
        }
        for (i, l) in item.bom.iter_mut().enumerate() {
            if (k + i) % 6 == 0 {
                l.quantity = format!("{}.{}", 1 + k % 3, 25 * (1 + i % 3));
            }
            if (k + i) % 11 == 0 {
                l.unit = Some("kg".into());
            }
        }
        f.insert(crate::ids::item_path(id), item.to_text().into_bytes());
    }
    (f, reps)
}

/// [`compliance`]'s catalogue with [`costs`]' currency and recorded
/// costs: both are [`structure`] of the same seed, so the item IDs agree.
/// What the window's tests and snapshots draw.
pub fn compliance_costs(seed: &str, n: usize) -> (BTreeMap<String, Vec<u8>>, crate::reps::Fixed) {
    let (mut f, reps) = compliance(seed, n);
    let (priced, _) = costs(seed, n);
    let mut m = Manifest::read(&f[MANIFEST]).expect("the seeded manifest");
    m.cost.currency = Some("USD".into());
    f.insert(MANIFEST.to_owned(), m.to_text().into_bytes());
    let cat = crate::load::Catalogue::load(&f).expect("the seeded catalogue reads");
    let costed = crate::load::Catalogue::load(&priced).expect("the priced catalogue reads");
    for (id, item) in &cat.items {
        let mut item = Item::clone(item);
        item.cost = costed.items.get(id).and_then(|i| i.cost.clone());
        f.insert(crate::ids::item_path(id), item.to_text().into_bytes());
    }
    (f, reps)
}

/// A ten-level tree of 10,010 own lines (the bar's): root `T-0` with ten
/// lines to level 1; levels 1 to 8 hold 125 items each, item j of a
/// level with ten lines to items `(10 j + t) % 125` of the next; level 9
/// holds 125 leaves. Quantities `1`, `2.5` and `0.125` by turns; leaves
/// priced in USD (every third EUR, every fourth per 100), every seventh
/// unpriced; every 97th mid-level item records its own cost.
pub fn cost_tree(seed: &str) -> BTreeMap<String, Vec<u8>> {
    use crate::cost::Cost;
    use crate::item::{ItemRef, Line};
    const WIDTH: usize = 125;
    let mut f = catalogue(seed, 0);
    let mut m = Manifest::read(&f[MANIFEST]).expect("the seeded manifest");
    m.cost.currency = Some("USD".into());
    f.insert(MANIFEST.to_owned(), m.to_text().into_bytes());
    let name = format!("{seed}.tree");
    let mut seeded = crate::ids::Seeded::new(&name);
    let mut id = || seeded.next().expect("IDs never run out");
    let root = id();
    let levels: Vec<Vec<crate::id::Id>> =
        (0..9).map(|_| (0..WIDTH).map(|_| id()).collect()).collect();
    let quantities = ["1", "2.5", "0.125"];
    let mut made = 0u64;
    let mut lines_to = |kids: Vec<&crate::id::Id>| -> Vec<Line> {
        kids.into_iter()
            .map(|c| {
                made += 1;
                Line {
                    line: crate::id::Id::parse(&crate::ids::text(made), "line").expect("a line ID"),
                    item: ItemRef {
                        catalogue: None,
                        item: c.clone(),
                    },
                    quantity: quantities[made as usize % 3].into(),
                    unit: None,
                    find: None,
                    refdes: None,
                    notes: None,
                }
            })
            .collect()
    };
    let mut top = Item::new("T-0");
    top.bom = lines_to(levels[0].iter().take(10).collect());
    f.insert(crate::ids::item_path(&root), top.to_text().into_bytes());
    for (lv, ids) in levels.iter().enumerate() {
        for (j, me) in ids.iter().enumerate() {
            let mut it = Item::new(&format!("T-{}-{j}", lv + 1));
            if lv + 1 < levels.len() {
                let next = &levels[lv + 1];
                it.bom = lines_to((0..10).map(|t| &next[(10 * j + t) % WIDTH]).collect());
                if (lv * WIDTH + j).is_multiple_of(97) {
                    it.cost = Some(Box::new(Cost::new("40")));
                }
            } else if j % 7 != 0 {
                let mut c = Cost::new(&format!("{}.{:02}", 1 + j % 9, j % 100));
                if j % 3 == 0 {
                    c.currency = Some("EUR".into());
                }
                if j % 4 == 0 {
                    c.per = Some("100".into());
                }
                it.cost = Some(Box::new(c));
            }
            f.insert(crate::ids::item_path(me), it.to_text().into_bytes());
        }
    }
    f
}

/// [`random_dag`] with costs, for the rolled sums' property test: the
/// catalogue's currency USD, quantities `1`, `3`, `0.5` or `2.25` by the
/// seed, and about half the items recording a cost (USD or EUR, `per` 1,
/// 4 or 3).
pub fn random_cost_dag(seed: u64, n: usize) -> BTreeMap<String, Vec<u8>> {
    use crate::cost::Cost;
    let mut f = random_dag(seed, n);
    let mut m = Manifest::read(&f[MANIFEST]).expect("the manifest");
    m.cost.currency = Some("USD".into());
    f.insert(MANIFEST.to_owned(), m.to_text().into_bytes());
    let cat = crate::load::Catalogue::load(&f).expect("the DAG reads");
    let mut x = seed.wrapping_add(0x9e3779b97f4a7c15);
    let mut next = move || {
        x = x
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        x >> 33
    };
    for (id, item) in &cat.items {
        let mut item = Item::clone(item);
        for l in item.bom.iter_mut() {
            l.quantity = ["1", "3", "0.5", "2.25"][next() as usize % 4].into();
        }
        if next() % 2 == 0 {
            let mut c = Cost::new(&format!("{}.{}", next() % 50, next() % 100));
            if next() % 3 == 0 {
                c.currency = Some("EUR".into());
            }
            c.per = match next() % 3 {
                0 => None,
                1 => Some("4".into()),
                _ => Some("3".into()),
            };
            item.cost = Some(Box::new(c));
        }
        f.insert(crate::ids::item_path(id), item.to_text().into_bytes());
    }
    f
}

/// [`structure`]'s catalogue of `n` items with `m` seeded ECOs: each lists
/// up to four of the items (some with a row override, every fifth a
/// document entry when there are documents), a priority, type and reason
/// by turns, every seventh resolved; the settings at format 8 with an ECO
/// scheme and `eco.required`. Also the representations' reader.
pub fn ecos(seed: &str, n: usize, m: usize) -> (BTreeMap<String, Vec<u8>>, crate::reps::Fixed) {
    use crate::eco::{
        Affected, Category, ChangeType, Dispose, Disposition, Eco, Effectivity, Priority, Reason,
        Resolution, Resolved, Row,
    };
    use crate::id::Id;
    let (mut f, reps) = structure(seed, n);
    let mut config: serde_json::Value =
        crate::canonical::parse(std::str::from_utf8(&f["ryupdm.json"]).unwrap()).unwrap();
    config["format"] = json!(8);
    config["eco"] = json!({"required": true});
    if let Some(s) = config["part_number"]["schemes"].as_array_mut() {
        s.push(
            json!({"name": "eco", "kind": "eco", "pattern": "ECO-\\d{5}", "next": "ECO-{seq:5}"}),
        );
    }
    f.insert(
        "ryupdm.json".into(),
        crate::canonical::to_string(&config).into_bytes(),
    );
    let cat = crate::load::Catalogue::load(&f).expect("the seeded catalogue reads");
    let items: Vec<&Id> = cat.items.keys().collect();
    let eco_seed = format!("{seed}.ecos");
    let mut seeded = crate::ids::Seeded::new(&eco_seed);
    for k in 0..m {
        let id = seeded.next().expect("IDs never run out");
        let bits = crate::ids::seeded_bits(&eco_seed, k as u64);
        let mut e = Eco::new(&format!("ECO-{:05}", k + 1), &format!("Change {k}"));
        e.priority = Priority::ALL[(bits % 4) as usize];
        e.change_type = Some(ChangeType::ALL[((bits >> 2) % 6) as usize]);
        e.reason = Some(Reason {
            category: Category::ALL[((bits >> 5) % 7) as usize],
            text: Some(format!("Reason {k}")),
        });
        for j in 0..(1 + (bits >> 8) % 4) as usize {
            let item = items[((bits >> (12 + j * 8)) as usize) % items.len()];
            let d = Disposition {
                stock: Dispose::ALL[j % 3],
                wip: Dispose::ALL[(j + 1) % 3],
                field: Dispose::UseAsIs,
            };
            let eff = match k % 4 {
                0 => Effectivity::Immediate,
                1 => Effectivity::Date("2026-12-01".into()),
                2 => Effectivity::Serial(format!("SN{k}")),
                _ => Effectivity::Lot(format!("L{k}")),
            };
            let rows = match cat.items[item].bom.first() {
                Some(l) if k % 3 == 0 => vec![Row {
                    row: format!("own:{}", l.line),
                    disposition: Disposition::all(Dispose::Scrap),
                    effectivity: None,
                }],
                _ => Vec::new(),
            };
            e.put(Affected::Item {
                item: item.clone(),
                disposition: Some(d),
                effectivity: Some(eff),
                rows,
                notes: None,
            });
        }
        if k % 7 == 6 {
            e.resolution = Some(Resolution {
                status: Resolved::ALL[k % 2],
                text: "Not done".into(),
            });
        }
        if k % 5 == 0 {
            e.closes.push(format!("#{}", k + 1));
        }
        f.insert(crate::ids::eco_path(&id), e.to_text().into_bytes());
    }
    (f, reps)
}

/// `n` seeded change request bodies over `cat` (and `other`, for
/// references elsewhere), each with a name for the golden: the empty
/// body, a hand-written one and one past both bounds, then form bodies
/// drawn by index: numbers, IDs, references, hosted links, previous and
/// unknown numbers, repeats, bullets, choices in every case and outside
/// their lists, empty answers, extra sections and CRLF line ends.
pub fn requests(
    seed: &str,
    cat: &crate::load::Catalogue,
    other: &crate::load::Catalogue,
    n: usize,
) -> Vec<(String, String)> {
    use crate::eco::{Category, Priority};
    let items: Vec<(&crate::id::Id, &Item)> = cat.items.iter().map(|(i, x)| (i, &**x)).collect();
    let docs: Vec<&crate::id::Id> = other.documents.keys().collect();
    let item = |k: usize| items[k % items.len()];
    let mut out = vec![
        (format!("{seed}-empty"), String::new()),
        (
            format!("{seed}-by-hand"),
            format!(
                "The bracket item/{} cracks; see https://plm.example/acme/parts/items/{}?tab=bom.\nPlease look.",
                item(1).0,
                item(2).0
            ),
        ),
    ];
    let mut long = String::from("### Items\n\n");
    for k in 0..crate::request::MAX_REFS + 10 {
        long.push_str(&format!("LONG-{k}\n"));
    }
    long.push_str("\n### Description\n\n");
    while long.chars().count() < crate::request::MAX_BODY + 100 {
        long.push_str("It cracks at the bend. ");
    }
    out.push((format!("{seed}-long"), long));
    for k in out.len()..n {
        let (id, it) = item(k * 7);
        let mut lines = vec![it.number.clone()];
        match k % 8 {
            0 => lines.push(id.to_string()),
            1 => lines.push(format!("item/{}", item(k * 7 + 1).0)),
            2 => lines.push(format!("- {}", item(k * 7 + 2).1.number)),
            3 => lines.push(format!("NOPE-{k}")),
            4 => lines.push(it.number.clone()),
            5 if !docs.is_empty() => lines.push(format!("document/{}", docs[k % docs.len()])),
            6 => lines.push(format!(
                "https://plm.example/acme/parts/items/{}/",
                item(k * 7 + 3).0
            )),
            7 => lines.push(format!("* item/{}/line/8x2m4c1pk3v9q", item(k * 7 + 4).0)),
            _ => lines.push("_No response_".to_owned()),
        }
        if let Some(p) = it.previous_numbers.first() {
            lines.push(p.clone());
        }
        let reason = match k % 5 {
            0 => "_No response_".to_owned(),
            1 => "Because".to_owned(),
            2 => Category::ALL[k % Category::ALL.len()]
                .as_str()
                .to_ascii_uppercase(),
            _ => Category::ALL[k % Category::ALL.len()].as_str().to_owned(),
        };
        let priority = match k % 4 {
            0 => "_No response_".to_owned(),
            1 => "URGENT".to_owned(),
            _ => Priority::ALL[k % Priority::ALL.len()].as_str().to_owned(),
        };
        let description = match k % 3 {
            0 => "_No response_".to_owned(),
            1 => format!("Request {k}.\n\n### Steps\n\n1. Bend it."),
            _ => format!("Request {k}: also document/{}.", item(k).0),
        };
        let heads = if k % 6 == 0 {
            ["### ITEMS", "### reason", "### PRIORITY", "### description"]
        } else {
            ["### Items", "### Reason", "### Priority", "### Description"]
        };
        let mut body = format!(
            "{}\n\n{}\n\n{}\n\n{reason}\n\n{}\n\n{priority}\n\n{}\n\n{description}",
            heads[0],
            lines.join("\n"),
            heads[1],
            heads[2],
            heads[3]
        );
        if k % 9 == 0 {
            body = body.replace('\n', "\r\n");
        }
        out.push((format!("{seed}-{k}"), body));
    }
    out.truncate(n.max(3));
    out
}
