//! ryupdm's BOM workbooks read back by ryuplm's XLSX reader (ryucad 50.D,
//! design 1500 phase 7): every seeded structure's Indented and Flat sheets
//! hold the CSV's cells, any text XML allows round-trips, and what it
//! doesn't is refused.
#![cfg(feature = "cad")]

use ryucad_doc::doc::assembly::Rev;
use ryucad_doc::doc::project::Project;
use ryupdm::bom::{self, xlsx};
use ryupdm::structure::{Cache, Reader};
use ryuplm::import::{csv, xlsx as read};

/// Knuth's MMIX LCG, as `ryukei_testkit::Lcg` (which ryuplm doesn't
/// reach), so the boms golden section's seeds give the same projects.
struct Lcg(u64);

impl Lcg {
    fn next_u64(&mut self) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        self.0
    }
}

/// A cell as both readers give it: a decimal as the shortest double it
/// is (XLSX's numbers are doubles; ryuplm reads them so), trailing empty
/// cells dropped.
fn normal(cells: &[String]) -> Vec<String> {
    let mut out: Vec<String> = cells
        .iter()
        .map(|c| {
            if xlsx::is_decimal(c) {
                let f: f64 = c.parse().unwrap();
                if f == 0.0 {
                    "0".to_owned()
                } else {
                    format!("{f}")
                }
            } else {
                c.clone()
            }
        })
        .collect();
    while out.last().is_some_and(String::is_empty) {
        out.pop();
    }
    out
}

fn same(book: &[u8], sheet: &str, csv_text: &str) {
    let got = read::read(book, Some(sheet)).unwrap();
    let want = csv::parse(csv_text, ',').unwrap();
    assert_eq!(got.len(), want.len(), "{sheet}: rows");
    for ((_, g), (_, w)) in got.iter().zip(&want) {
        assert_eq!(normal(g), normal(w), "{sheet}");
    }
}

#[test]
fn every_seeded_workbook_reads_back_to_the_csvs_cells() {
    let mut g = Lcg(0x626f_6d30);
    let mut books = 0;
    for _ in 0..64 {
        let bytes: Vec<u8> = (0..64).map(|_| g.next_u64() as u8).collect();
        let st = ryucad_doc::doc::fixtures::structure(&bytes);
        let project = Project::load_from(std::path::Path::new(""), &st.files).unwrap();
        let config = ryupdm::config::Config::read(&st.files).unwrap();
        let mut cache = Cache::new();
        let mut r = Reader::new(&st.files, &project, None, None, &mut cache);
        for part in project.parts.keys() {
            let row = bom::tree(&mut r, part, &Rev::Working, None).unwrap();
            let rows = bom::flat(&row, &config);
            let book = xlsx::write(&[
                xlsx::tree(&row, &config, None),
                xlsx::flat(&rows, &config, None),
            ])
            .unwrap();
            assert_eq!(read::sheets(&book).unwrap(), ["Indented", "Flat"]);
            same(&book, "Indented", &bom::csv_tree(&row, &config));
            same(&book, "Flat", &bom::csv_flat(&rows, &config));
            books += 1;
        }
    }
    assert!(books > 64, "{books}");
}

fn one_cell(text: &str) -> Result<Vec<u8>, xlsx::Refused> {
    xlsx::write(&[xlsx::Sheet {
        name: "S".into(),
        header: vec!["h".into()],
        lines: vec![xlsx::Line {
            outline: 0,
            bold: false,
            cells: vec![xlsx::Cell::Text(text.into())],
        }],
        price_columns: vec![],
    }])
}

#[test]
fn any_allowed_text_round_trips() {
    let mut g = Lcg(0x786c_7378);
    let pick = |g: &mut Lcg| -> char {
        match g.next_u64() % 8 {
            0 => ['\t', '\n', '\r', '&', '<', '>', '"', '\'', ' '][(g.next_u64() % 9) as usize],
            1 => char::from_u32(0xE000 + (g.next_u64() % 0x1FFE) as u32).unwrap(),
            2 => char::from_u32(0x80 + (g.next_u64() % 0xD000) as u32).unwrap_or('x'),
            _ => char::from_u32(0x20 + (g.next_u64() % 0x5F) as u32).unwrap(),
        }
    };
    for _ in 0..500 {
        let n = (g.next_u64() % 12) as usize;
        let text: String = (0..n).map(|_| pick(&mut g)).collect();
        if text.is_empty() {
            continue;
        }
        let book = one_cell(&text).unwrap();
        let rows = read::read(&book, Some("S")).unwrap();
        assert_eq!(rows[1].1, std::slice::from_ref(&text), "{text:?}");
    }
}

#[test]
fn a_forbidden_character_is_refused() {
    for bad in ['\u{0}', '\u{1}', '\u{b}', '\u{1f}', '\u{fffe}', '\u{ffff}'] {
        let e = one_cell(&format!("a{bad}b")).unwrap_err();
        assert_eq!(
            e,
            xlsx::Refused::Character {
                sheet: "S".into(),
                cell: "A2".into(),
                ch: bad
            }
        );
    }
}

/// #2009: Excel takes 32,767 characters a cell, counting UTF-16 units: a
/// character past the basic plane is two.
#[test]
fn text_past_what_a_cell_takes_is_refused() {
    let most = "é".repeat(xlsx::MAX_TEXT);
    let rows = read::read(&one_cell(&most).unwrap(), Some("S")).unwrap();
    assert_eq!(rows[1].1, [most]);
    let pairs = "😀".repeat(xlsx::MAX_TEXT / 2);
    one_cell(&pairs).unwrap();
    for (long, length) in [("x".repeat(32_768), 32_768), (format!("{pairs}😀"), 32_768)] {
        assert_eq!(
            one_cell(&long).unwrap_err(),
            xlsx::Refused::CellTooLong {
                sheet: "S".into(),
                cell: "A2".into(),
                length
            }
        );
    }
}
