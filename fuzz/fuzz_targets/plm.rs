//! ryuplm from bytes: the first byte picks what the rest is read as. An
//! item, manifest or settings file that reads must write canonically and
//! read back the same; a merge of three readable items must give a file
//! that reads (or text with markers); textconv never panics; a catalogue
//! of what reads is judged without panicking; ryueda's bom answer read
//! and a joined BOM judged; an import mapping that reads writes
//! canonically and reads back; the CSV and XLSX readers on any bytes never
//! panic, nor does a small source planned through the seeded import, nor
//! the JSON and XML readers and their surveys, nor a seeded history
//! planned from any bytes, nor a date read by any pattern; a reference
//! that parses prints back the same and stands or doesn't without
//! panicking; a document record that reads writes canonically and reads
//! back; a clean merge of three readable documents reads; an ECO file
//! that reads writes canonically and reads back, and a clean merge of
//! three readable ECOs reads; a seeded compliance catalogue with any
//! item is judged and rolled up, and a declaration or day that reads
//! reads back; a cost or currency that reads reads back; decimals
//! multiply, add and divide as num-bigint's integers do; and a seeded
//! cost catalogue with any item is costed, rolled.
#![no_main]

use libfuzzer_sys::fuzz_target;
use std::collections::BTreeMap;

fuzz_target!(|data: &[u8]| {
    let Some((&mode, rest)) = data.split_first() else {
        return;
    };
    let id = ryuplm::id::Id::parse("k3v9q2m8x4c1p", "item").unwrap();
    match mode % 24 {
        0 => {
            if let Ok(item) = ryuplm::item::Item::read(&id, rest) {
                let text = item.to_text();
                assert!(ryuplm::canonical::is_canonical(&text));
                assert_eq!(
                    ryuplm::item::Item::read(&id, text.as_bytes()).unwrap(),
                    item
                );
                let _ = ryuplm::aml::judge(&id, &item.aml);
                let _ = ryuplm::pdm::content_of(&item);
            }
        }
        1 => {
            if let Ok(m) = ryuplm::catalogue::Manifest::read(rest) {
                assert_eq!(
                    ryuplm::catalogue::Manifest::read(m.to_text().as_bytes()).unwrap(),
                    m
                );
            }
        }
        2 => {
            // Three items split by NUL bytes: base, ours, theirs.
            let parts: Vec<&[u8]> = rest.splitn(3, |b| *b == 0).collect();
            if let [b, o, t] = parts.as_slice() {
                let (out, outcome) = ryuplm::merge::bytes(b, o, t);
                if outcome == ryuplm::merge::Outcome::Clean
                    && ryuplm::item::Item::read(&id, o).is_ok()
                    && ryuplm::item::Item::read(&id, t).is_ok()
                    && (b.is_empty() || ryuplm::item::Item::read(&id, b).is_ok())
                {
                    ryuplm::item::Item::read(&id, &out).expect("a clean merge of items is an item");
                }
            }
        }
        3 => {
            let _ = ryuplm::textconv::textconv(rest);
        }
        4 => {
            // ryueda's bom answer, and the structured catalogue with this
            // item added: judged and joined without panicking.
            let _ = ryuplm::reps::eda_answer(rest, &ryuplm::id::ProjectId::from_bytes([4; 16]));
            let (mut f, mut reps) = ryuplm::testing::structure("fuzz", 31);
            f.insert(ryuplm::ids::item_path(&id), rest.to_vec());
            if let Ok(c) = ryuplm::load::Catalogue::load(&f) {
                let _ = ryuplm::judge::all(&f, &c, &Default::default());
                let _ = ryuplm::bom::joined(&c, &mut reps, &ryuplm::reps::At::Working);
            }
        }
        5 => {
            // A small catalogue: the seeded one, with this item added.
            let mut f: BTreeMap<String, Vec<u8>> = ryuplm::testing::catalogue("fuzz", 12);
            f.insert(ryuplm::ids::item_path(&id), rest.to_vec());
            if let Ok(c) = ryuplm::load::Catalogue::load(&f) {
                let _ = ryuplm::judge::all(&f, &c, &Default::default());
            }
        }
        6 => {
            // A mapping file: if it reads, it writes canonically and reads back.
            if let Ok(m) = ryuplm::import::mapping::Mapping::read("fuzz", rest) {
                let text = m.to_text();
                assert!(ryuplm::canonical::is_canonical(&text));
                assert_eq!(
                    ryuplm::import::mapping::Mapping::read("fuzz", text.as_bytes()).unwrap(),
                    m
                );
            }
        }
        7 => {
            // The CSV reader on any bytes, in a sniffed encoding and delimiter,
            // and its table: never a panic.
            let enc = ryuplm::import::text::sniff(rest);
            if let Ok(s) = ryuplm::import::text::decode(rest, enc) {
                let d = ryuplm::import::csv::sniff(&s);
                if let Ok(raw) = ryuplm::import::csv::parse(&s, d) {
                    let _ = ryuplm::import::rows::Table::from_raw(raw, 1);
                }
            }
        }
        8 => {
            // The XLSX reader on any bytes.
            let _ = ryuplm::import::xlsx::read(rest, None);
            let _ = ryuplm::import::xlsx::sheets(rest);
        }
        9 => {
            // A small source through the golden's mapping, planned against
            // its catalogue: never a panic.
            let (files, m, _, _) = ryuplm::testing::import_source("fuzz", 12);
            if let Ok(s) = std::str::from_utf8(rest)
                && let Ok(raw) = ryuplm::import::csv::parse(s, ',')
                && let Ok(t) = ryuplm::import::rows::Table::from_raw(raw, 1)
                && let Ok(cat) = ryuplm::load::Catalogue::load(&files)
                && let Ok(config) = ryupdm::config::Config::read_in(&files, "ryuplm")
                && let Ok((rows, _)) =
                    ryuplm::import::records::map(&t, &m, &config, cat.manifest.default_unit)
            {
                let _ = ryuplm::import::run::plan(&files, &cat, &config, &m, &rows, None, 10);
            }
        }
        10 => {
            // The JSON reader on any bytes, as records, with children and as
            // JSON Lines, and its survey: never a panic.
            use ryuplm::import::json::{self, Shape};
            for shape in [
                Shape {
                    records: "/items",
                    children: Some("/c"),
                    lines: false,
                },
                Shape {
                    records: "",
                    children: None,
                    lines: false,
                },
                Shape {
                    records: "",
                    children: Some("/c"),
                    lines: true,
                },
            ] {
                if let Ok(r) = json::read(rest, shape) {
                    let _ = ryuplm::import::rows::Table::from_records(r);
                }
            }
            let _ = json::survey(rest, false, None);
            let _ = json::survey(rest, true, None);
        }
        11 => {
            // The XML reader on any bytes, with children, and its survey.
            if let Ok(r) = ryuplm::import::xml::read(rest, "/a/b", Some("c/d")) {
                let _ = ryuplm::import::rows::Table::from_records(r);
            }
            let _ = ryuplm::import::xml::survey(rest, None);
        }
        12 => {
            // A reference: what parses prints back as it was read, and is
            // judged against the seeded structure without panicking.
            if let Ok(s) = std::str::from_utf8(rest)
                && let Some(r) = ryuplm::refs::Ref::parse(s)
            {
                assert_eq!(r.text(), s);
                assert_eq!(ryuplm::refs::Ref::parse(&r.text()), Some(r.clone()));
                let (f, _) = ryuplm::testing::structure("fuzz", 31);
                if let Ok(c) = ryuplm::load::Catalogue::load(&f) {
                    let _ = ryuplm::refs::standing(&c, &r);
                }
            }
        }
        13 => {
            // A seeded history planned from any bytes, and any first line
            // read as a date pattern over the rest: never a panic.
            use ryuplm::import::transform::{DatePattern, Dates, read_date};
            let Ok(s) = std::str::from_utf8(rest) else {
                return;
            };
            let (files, m, _) = ryuplm::testing::history_source("fuzz", 8);
            if let Ok(raw) = ryuplm::import::csv::parse(s, ',')
                && let Ok(t) = ryuplm::import::rows::Table::from_raw(raw, 1)
                && let Ok(cat) = ryuplm::load::Catalogue::load(&files)
                && let Ok(config) = ryupdm::config::Config::read_in(&files, "ryuplm")
                && let Ok((rows, _)) =
                    ryuplm::import::records::map(&t, &m, &config, cat.manifest.default_unit)
            {
                let _ = ryuplm::import::run::plan(&files, &cat, &config, &m, &rows, None, 10);
            }
            let (pattern, value) = s.split_once('\n').unwrap_or((s, ""));
            if let Ok(p) = DatePattern::parse(pattern) {
                for d in [Dates::S1900, Dates::S1904] {
                    let _ = read_date(value, std::slice::from_ref(&p), d);
                }
            }
        }
        14 => {
            // A document record: if it reads, it writes canonically, reads
            // back the same, and has a content hash and textconv lines.
            let id = ryuplm::id::Id::parse("k3v9q2m8x4c1p", "document").unwrap();
            if let Ok(d) = ryuplm::document::Document::read(&id, rest) {
                let text = d.to_text();
                assert!(ryuplm::canonical::is_canonical(&text));
                assert_eq!(
                    ryuplm::document::Document::read(&id, text.as_bytes()).unwrap(),
                    d
                );
                let _ = ryuplm::pdm::document_content(&d);
                let _ = ryuplm::textconv::textconv(text.as_bytes());
            }
            // A seeded catalogue with these bytes as a document's: judged
            // without panicking.
            let mut f = ryuplm::testing::documents("fuzz", 12, 6);
            f.insert(ryuplm::ids::bytes_path(&id, "f.bin"), rest.to_vec());
            f.insert(ryuplm::ids::document_path(&id), rest.to_vec());
            if let Ok(c) = ryuplm::load::Catalogue::load(&f) {
                let _ = ryuplm::judge::all(&f, &c, &Default::default());
            }
        }
        16 => {
            // An ECO file: if it reads, it writes canonically and reads back;
            // judged with the seeded catalogue, without panicking.
            let eid = ryuplm::id::Id::parse("m8x4c1pk3v9q2", "eco").unwrap();
            if let Ok(e) = ryuplm::eco::Eco::read(&eid, rest) {
                let text = e.to_text();
                assert!(ryuplm::canonical::is_canonical(&text));
                assert_eq!(ryuplm::eco::Eco::read(&eid, text.as_bytes()).unwrap(), e);
            }
            let mut f: BTreeMap<String, Vec<u8>> = ryuplm::testing::catalogue("fuzz", 12);
            f.insert(ryuplm::ids::eco_path(&eid), rest.to_vec());
            if let Ok(c) = ryuplm::load::Catalogue::load(&f) {
                let _ = ryuplm::judge::all(&f, &c, &Default::default());
            }
        }
        17 => {
            // Three ECO files split by NUL: a clean merge of readable ones reads.
            let eid = ryuplm::id::Id::parse("m8x4c1pk3v9q2", "eco").unwrap();
            let parts: Vec<&[u8]> = rest.splitn(3, |b| *b == 0).collect();
            if let [b, o, t] = parts.as_slice() {
                let (out, outcome) = ryuplm::merge::bytes(b, o, t);
                let reads = |x: &[u8]| ryuplm::eco::Eco::read(&eid, x).is_ok();
                if outcome == ryuplm::merge::Outcome::Clean
                    && reads(o)
                    && reads(t)
                    && (b.is_empty() || reads(b))
                {
                    ryuplm::eco::Eco::read(&eid, &out).expect("a clean merge of ECOs is an ECO");
                }
                let _ = ryuplm::textconv::textconv(o);
            }
        }
        15 => {
            // Three document records split by NUL bytes: a clean merge of
            // readable records is a record.
            let id = ryuplm::id::Id::parse("k3v9q2m8x4c1p", "document").unwrap();
            let parts: Vec<&[u8]> = rest.splitn(3, |b| *b == 0).collect();
            if let [b, o, t] = parts.as_slice() {
                let (out, outcome) = ryuplm::merge::bytes(b, o, t);
                let reads = |x: &[u8]| ryuplm::document::Document::read(&id, x).is_ok();
                if outcome == ryuplm::merge::Outcome::Clean
                    && reads(o)
                    && reads(t)
                    && (b.is_empty() || reads(b))
                {
                    ryuplm::document::Document::read(&id, &out)
                        .expect("a clean merge of documents is a document");
                }
            }
        }
        18 => {
            // A seeded compliance catalogue with these bytes as an item and
            // the manifest's compliance: judged, rolled up and its evidence
            // judged without panicking.
            let (mut f, mut reps) = ryuplm::testing::compliance("fuzz", 24);
            f.insert(ryuplm::ids::item_path(&id), rest.to_vec());
            if let Ok(c) = ryuplm::load::Catalogue::load(&f) {
                let _ = ryuplm::judge::all(&f, &c, &Default::default());
                let w = ryuplm::rollup::World::alone(&c);
                let r = ryuplm::rollup::of(&w, &mut reps, &ryuplm::reps::At::Working);
                let _ = ryuplm::rollup::findings(&c, &r);
                let _ = ryuplm::compliance::evidence(
                    &c,
                    &ryuplm::day::Day::parse("2026-06-15").unwrap(),
                );
                if c.items.contains_key(&id) {
                    let _ = ryuplm::complying::show_of(
                        &w,
                        &r,
                        &id,
                        None,
                        &ryuplm::day::Day::parse("2026-06-15").unwrap(),
                    );
                }
            }
        }
        19 => {
            // A declaration and a day from any bytes: one that reads writes
            // back the same.
            if let Ok(v) = std::str::from_utf8(rest).map(ryuplm::canonical::parse) {
                if let Ok(v) = v
                    && let Ok(d) = ryuplm::compliance::Declaration::from_json(&v, "")
                {
                    assert_eq!(
                        ryuplm::compliance::Declaration::from_json(&d.to_json(), "").unwrap(),
                        d
                    );
                }
            }
            if let Ok(s) = std::str::from_utf8(rest)
                && let Some(d) = ryuplm::day::Day::parse(s)
            {
                assert_eq!(ryuplm::day::Day::from_unix_days(d.unix_days()), d);
            }
        }
        20 => {
            // A cost and a manifest's cost settings from any bytes: one that
            // reads writes back the same.
            if let Ok(v) = std::str::from_utf8(rest).map(ryuplm::canonical::parse)
                && let Ok(v) = v
            {
                if let Ok(c) = ryuplm::cost::Cost::from_json(&v, "/cost") {
                    assert_eq!(
                        ryuplm::cost::Cost::from_json(&c.to_json(), "/cost").unwrap(),
                        c
                    );
                    let _ = c.unit();
                    let _ = c.line();
                }
                if let Ok(s) = ryuplm::cost::Settings::from_json(&v) {
                    assert_eq!(ryuplm::cost::Settings::from_json(&s.to_json()).unwrap(), s);
                }
            }
        }
        21 => {
            // Two decimals from the bytes, split at the first 0xff: their
            // product and sum against num-bigint's integers, digit for
            // digit; a quotient that says it is exact is.
            use num_bigint::BigUint;
            let Some(at) = rest.iter().position(|b| *b == 0xff) else {
                return;
            };
            let (Ok(a), Ok(b)) = (
                std::str::from_utf8(&rest[..at]),
                std::str::from_utf8(&rest[at + 1..]),
            ) else {
                return;
            };
            let (Some(da), Some(db)) = (
                ryuplm::decimal::Dec::parse(a),
                ryuplm::decimal::Dec::parse(b),
            ) else {
                return;
            };
            let int = |s: &str| -> (BigUint, u32) {
                let (i, f) = s.split_once('.').unwrap_or((s, ""));
                (format!("{i}{f}").parse().unwrap(), f.len() as u32)
            };
            let ten = |k: u32| BigUint::from(10u32).pow(k);
            // `n / 10^scale` printed as `Dec` prints it.
            let shown = |n: &BigUint, scale: u32| -> String {
                let d = n.to_string();
                let s = scale as usize;
                let d = if d.len() <= s {
                    format!("{}{d}", "0".repeat(s + 1 - d.len()))
                } else {
                    d
                };
                let (i, f) = d.split_at(d.len() - s);
                let f = f.trim_end_matches('0');
                if f.is_empty() {
                    i.to_owned()
                } else {
                    format!("{i}.{f}")
                }
            };
            let ((ia, sa), (ib, sb)) = (int(a), int(b));
            assert_eq!(
                da.mul(&db).to_string(),
                shown(&(&ia * &ib), sa + sb),
                "{a} × {b}"
            );
            let s = sa.max(sb);
            assert_eq!(
                da.add(&db).to_string(),
                shown(&(&ia * ten(s - sa) + &ib * ten(s - sb)), s),
                "{a} + {b}"
            );
            if let Some((q, rounded)) = da.div_round(&db, ryuplm::decimal::PLACES)
                && !rounded
            {
                assert_eq!(q.mul(&db), da, "{a} ÷ {b} is exact");
            }
        }
        22 => {
            // A seeded cost catalogue with these bytes as one item: judged
            // and costed, rolled, without panicking.
            let (mut f, mut reps) = ryuplm::testing::costs("fuzz", 24);
            f.insert(ryuplm::ids::item_path(&id), rest.to_vec());
            if let Ok(c) = ryuplm::load::Catalogue::load(&f) {
                let _ = ryuplm::judge::all(&f, &c, &Default::default());
                let w = ryuplm::rollup::World::alone(&c);
                let mut walk = ryuplm::costing::Walk::new(&w, true);
                for k in c.items.keys() {
                    let _ = walk.bom(
                        &(c.manifest.project.clone(), k.clone()),
                        &mut reps,
                        &ryuplm::reps::At::Working,
                    );
                }
            }
        }
        23 => {
            // A change request's body (design 1063): read without panicking,
            // within its bounds, the same twice; resolved against a seeded
            // catalogue; and as gh's JSON when it is JSON.
            let text = String::from_utf8_lossy(rest);
            let b = ryuplm::request::parse(&text);
            assert!(b.refs.len() <= ryuplm::request::MAX_REFS);
            assert!(b.description.chars().count() <= ryuplm::request::MAX_BODY);
            assert_eq!(b, ryuplm::request::parse(&text));
            let f: BTreeMap<String, Vec<u8>> = ryuplm::testing::catalogue("fuzz", 12);
            let c = ryuplm::load::Catalogue::load(&f).unwrap();
            let v = ryuplm::request::read(&text, true, &[&c], &[]).unwrap();
            assert!(v["parts"].as_array().unwrap().len() <= ryuplm::request::MAX_REFS);
            let _ = ryuplm::request::read(&text, false, &[&c], &[]);
        }
        _ => unreachable!("mode % 24"),
    }
});
