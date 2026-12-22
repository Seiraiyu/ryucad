//! `import guess` (design 734): a mapping proposed from a source's header
//! and first rows, by column name and spelling only. No vendor's layout
//! is known here: the spellings are generic words.

use super::mapping::{Bom, Case, Field, Mapping, Numbers, Reader, ReaderKind};
use super::rows::{Raw, Table};
use super::text::Encoding;
use crate::error::{Code, Error, Result};
use crate::session::Session;
use ryupdm::config::Config;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

/// Generic spellings, normalized (lower case, letters and digits only).
const SPELLINGS: &[(&str, &[&str])] = &[
    ("key", &["id", "itemid", "key", "partid"]),
    (
        "number",
        &[
            "partnumber",
            "pn",
            "partno",
            "number",
            "itemnumber",
            "partnum",
        ],
    ),
    ("name", &["name", "title", "shortdescription"]),
    ("description", &["description", "desc", "longdescription"]),
    ("unit", &["unit", "uom", "unitofmeasure"]),
    ("make_buy", &["makebuy", "makeorbuy", "procurement"]),
    (
        "cost.amount",
        &[
            "cost",
            "unitcost",
            "price",
            "unitprice",
            "standardcost",
            "stdcost",
        ],
    ),
    ("cost.currency", &["currency", "curr", "currencycode"]),
    ("cost.per", &["per", "priceunit", "priceper", "costper"]),
    ("bom.quantity", &["quantity", "qty", "count"]),
    ("bom.level", &["level", "lvl", "bomlevel"]),
    (
        "bom.parent",
        &["parent", "parentnumber", "parentpart", "parentid"],
    ),
    ("bom.find", &["find", "findnumber", "findno", "position"]),
    (
        "bom.refdes",
        &[
            "refdes",
            "designator",
            "designators",
            "reference",
            "references",
        ],
    ),
    (
        "aml.manufacturer",
        &["manufacturer", "mfr", "mfg", "manufacturername"],
    ),
    (
        "aml.mpn",
        &[
            "mpn",
            "manufacturerpartnumber",
            "mfrpartnumber",
            "mfrpn",
            "mfgpartnumber",
            "mfrpart",
            "mfgpart",
            "manufacturerpart",
            "mfrpartno",
            "mfgpartno",
            "manufacturerpartno",
            "mfgpn",
        ],
    ),
];

pub fn norm(s: &str) -> String {
    s.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

fn edits(a: &str, b: &str) -> usize {
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    for (i, ca) in a.iter().enumerate() {
        let mut cur = vec![i + 1];
        for (j, cb) in b.iter().enumerate() {
            cur.push(
                (prev[j] + usize::from(ca != cb))
                    .min(prev[j + 1] + 1)
                    .min(cur[j] + 1),
            );
        }
        prev = cur;
    }
    prev[b.len()]
}

/// Whether column name `n` spells `s`: equal, or one edit apart when both
/// have five letters or more.
fn spells(n: &str, s: &str, exact: bool) -> bool {
    n == s || (!exact && n.chars().count() >= 5 && s.chars().count() >= 5 && edits(n, s) <= 1)
}

/// The column's role and AML group: a name with a trailing number
/// (`Manufacturer 2`) is that group, 1-based in the name.
fn role(
    column: &str,
    config: &Config,
    regs: &BTreeMap<String, crate::regulation::Regulation>,
    exact: bool,
) -> Option<(String, usize)> {
    let n = norm(column);
    let digits = n.len() - n.trim_end_matches(|c: char| c.is_ascii_digit()).len();
    let (base, group) = match n[n.len() - digits..].parse::<usize>() {
        Ok(g) if digits > 0 && (1..=10).contains(&g) => (&n[..n.len() - digits], g - 1),
        _ => (n.as_str(), 0),
    };
    for (r, list) in SPELLINGS {
        let b = if r.starts_with("aml.") {
            base
        } else {
            n.as_str()
        };
        if list.iter().any(|s| spells(b, s, exact)) {
            return Some((
                (*r).to_owned(),
                if r.starts_with("aml.") { group } else { 0 },
            ));
        }
    }
    // A declared regulation by its key or title, `status` or not after
    // it (design 1028).
    let bare = n
        .strip_suffix("status")
        .filter(|b| !b.is_empty())
        .unwrap_or(&n);
    for (key, r) in regs {
        if [norm(key), norm(&r.title)]
            .iter()
            .any(|s| spells(&n, s, exact) || spells(bare, s, exact))
        {
            return Some((format!("compliance.{key}.status"), 0));
        }
    }
    for (p, _) in config.decls() {
        if spells(&n, &norm(&p), exact) {
            return Some((format!("properties.{p}"), 0));
        }
    }
    None
}

/// A tree reader's column as guess reads it (design 935): its last name,
/// and the AML group its nearest index gives (`/alts/1/mpn` is `mpn` in
/// group 1, `Alt[2]/MPN` is `MPN` in group 1).
fn leaf(column: &str, kind: ReaderKind) -> (String, Option<usize>) {
    let mut name = column.to_owned();
    let mut group = None;
    for step in column.split('/').filter(|s| !s.is_empty()) {
        match kind {
            ReaderKind::Json => match step.parse::<usize>() {
                Ok(i) => group = Some(i),
                Err(_) => name = step.replace("~1", "/").replace("~0", "~"),
            },
            _ => {
                let s = step.trim_start_matches('@');
                match s.strip_suffix(']').and_then(|x| x.split_once('[')) {
                    Some((n, i)) => {
                        name = n.to_owned();
                        group = i.parse::<usize>().ok().and_then(|i| i.checked_sub(1));
                    }
                    None => name = s.to_owned(),
                }
            }
        }
    }
    (name, group)
}

/// The mapping proposed for `table`, and each column's verdict.
pub fn propose(
    name: &str,
    table: &Table,
    reader: Reader,
    config: &Config,
    regs: &BTreeMap<String, crate::regulation::Regulation>,
) -> (Mapping, Vec<Value>) {
    let kind = reader.kind;
    let mut given: BTreeMap<String, String> = BTreeMap::new();
    let mut verdicts: Vec<Value> = table.columns.iter().map(|c| json!({"column": c})).collect();
    for exact in [true, false] {
        for (i, c) in table.columns.iter().enumerate() {
            if verdicts[i].get("target").is_some() {
                continue;
            }
            let found = if kind.tree() {
                let (n, g) = leaf(c, kind);
                role(&n, config, regs, exact).map(|(r, g0)| {
                    let g = if r.starts_with("aml.") {
                        g.unwrap_or(g0)
                    } else {
                        0
                    };
                    (r, g)
                })
            } else {
                role(c, config, regs, exact)
            };
            let Some((r, g)) = found.filter(|(_, g)| *g < 10) else {
                continue;
            };
            let t = match r.strip_prefix("aml.") {
                Some(part) => format!("aml.{g}.{part}"),
                None => r,
            };
            if let Some(other) = given.get(&t) {
                verdicts[i]["why"] = json!(format!("would be {t}, already given to {other:?}"));
                continue;
            }
            given.insert(t.clone(), c.clone());
            verdicts[i]["target"] = json!(t);
            verdicts[i]["why"] = json!(if exact {
                "its name"
            } else {
                "its spelling, one letter off"
            });
        }
    }
    let mut key = given
        .get("key")
        .or_else(|| given.get("number"))
        .or_else(|| given.get("aml.0.mpn"))
        .cloned()
        .unwrap_or_else(|| table.columns.first().cloned().unwrap_or_default());
    // A BOM's parents name rows by the key: when the key's values don't
    // hold every parent, the column whose do is the key (#1163; an ERP's
    // `Item No` beside its part number).
    if let Some(i) = given
        .get("bom.parent")
        .and_then(|p| referred(table, p, &key))
    {
        key = table.columns[i].clone();
        if verdicts[i].get("target").is_none() {
            verdicts[i]["target"] = json!("key");
            verdicts[i]["why"] = json!("the values its parent column names");
        }
    }
    let mut fields = BTreeMap::new();
    for (t, c) in &given {
        if t == "key" || t.starts_with("bom.") {
            continue;
        }
        let mut f = Field::from(c);
        f.trim = true;
        if t == "make_buy" {
            f.case = make_buy_case(table, c);
        }
        fields.insert(t.clone(), f);
    }
    let bom = given.get("bom.quantity").map(|q| Bom {
        parent: given.get("bom.parent").cloned(),
        level: if given.contains_key("bom.parent") {
            None
        } else {
            given.get("bom.level").cloned()
        },
        root: None,
        quantity: q.clone(),
        find: given.get("bom.find").cloned(),
        refdes: given.get("bom.refdes").cloned(),
    });
    let numbers = if fields.contains_key("number") {
        Numbers::Keep
    } else {
        Numbers::Assign(None)
    };
    let m = Mapping {
        name: name.to_owned(),
        reader,
        key,
        fields,
        class: Vec::new(),
        bom,
        history: None,
        numbers,
        incomplete: Default::default(),
    };
    (m, verdicts)
}

/// The column names' row when the first filled row is a title (#1168):
/// one filled cell, then a row of two or more distinct names with no gap
/// before the last, none a number.
fn title_row(raw: &[Raw]) -> Option<u64> {
    let filled = |c: &[String]| c.iter().filter(|x| !x.trim().is_empty()).count();
    let mut it = raw.iter().filter(|(_, c)| filled(c) > 0);
    let (_, first) = it.next()?;
    let (at, next) = it.next()?;
    let names: Vec<&str> = next.iter().map(|x| x.trim()).collect();
    let last = names.iter().rposition(|x| !x.is_empty())?;
    let names = &names[..=last];
    let distinct: BTreeSet<&str> = names.iter().copied().collect();
    (filled(first) == 1
        && names.len() >= 2
        && distinct.len() == names.len()
        && !distinct.contains("")
        && names.iter().all(|n| n.parse::<f64>().is_err()))
    .then_some(*at)
}
/// The column a BOM's parent column refers to, when it isn't `key`: the
/// first other column whose values are filled, distinct, and hold every
/// parent. `None` with no parents, when `key` holds them, or when no
/// column does.
fn referred(table: &Table, parent: &str, key: &str) -> Option<usize> {
    let p = table.column(parent)?;
    let col = |i: usize| -> Vec<&str> { table.rows.iter().map(|r| r.cells[i].trim()).collect() };
    let parents: BTreeSet<&str> = col(p).into_iter().filter(|v| !v.is_empty()).collect();
    if parents.is_empty() {
        return None;
    }
    if let Some(k) = table.column(key)
        && parents.is_subset(&col(k).into_iter().collect())
    {
        return None;
    }
    (0..table.columns.len()).filter(|&i| i != p).find(|&i| {
        let vs = col(i);
        let set: BTreeSet<&str> = vs.iter().copied().collect();
        set.len() == vs.len() && !set.contains("") && parents.is_subset(&set)
    })
}

/// A make/buy column's values, trimmed and non-empty, as `todo` and the
/// case judge them.
fn values<'a>(table: &'a Table, column: &str) -> BTreeSet<&'a str> {
    let Some(i) = table.column(column) else {
        return BTreeSet::new();
    };
    table
        .rows
        .iter()
        .map(|r| r.cells[i].trim())
        .filter(|v| !v.is_empty())
        .collect()
}

/// `case: lower` for a make/buy column whose values are all make and buy,
/// some in another case (`Make`, `BUY`), as spreadsheets write them
/// (#1162).
fn make_buy_case(table: &Table, column: &str) -> Option<Case> {
    let vs = values(table, column);
    let all = vs
        .iter()
        .all(|v| matches!(v.to_lowercase().as_str(), "make" | "buy"));
    (all && vs.iter().any(|v| *v != "make" && *v != "buy")).then_some(Case::Lower)
}

/// What the proposal leaves to finish, each a sentence: `--save` refuses
/// the proposal while any is left.
pub fn todo(m: &Mapping, table: &Table) -> Vec<String> {
    let mut out = Vec::new();
    if m.bom
        .as_ref()
        .is_some_and(|b| b.parent.is_none() && b.level.is_none())
    {
        out.push("bom: no parent or level column; set bom.root to the number of the item this is the BOM of".to_owned());
    }
    // An AML group needs both halves, or every row with one is refused
    // (#1161).
    for g in 0..10 {
        let mf = m.fields.get(&format!("aml.{g}.manufacturer"));
        let mpn = m.fields.get(&format!("aml.{g}.mpn"));
        let (f, has, lacks) = match (mf, mpn) {
            (Some(f), None) => (f, "manufacturer", "mpn"),
            (None, Some(f)) => (f, "mpn", "manufacturer"),
            _ => continue,
        };
        out.push(format!(
            "aml.{g}: {:?} gives its {has} but no column its {lacks}; map aml.{g}.{lacks}, or leave aml.{g}.{has} out (aml.incomplete: skip then imports a row with one half without its entry)",
            f.from
        ));
    }
    // Values that no case makes make or buy are refused at every row.
    if let Some(f) = m.fields.get("make_buy") {
        let odd: Vec<String> = values(table, &f.from)
            .into_iter()
            .filter(|v| !matches!(v.to_lowercase().as_str(), "make" | "buy"))
            .take(5)
            .map(|v| format!("{v:?}"))
            .collect();
        if let Some(first) = odd.first() {
            out.push(format!(
                "make_buy: {:?} holds {} besides make and buy; give the field values, such as {{{first}: \"make\"}}",
                f.from,
                odd.join(", ")
            ));
        }
    }
    // A header of one name, the rest blank: likely a title (#1168).
    let n = table.columns.len();
    let blank = table
        .columns
        .iter()
        .enumerate()
        .filter(|(i, c)| **c == format!("#{}", i + 1))
        .count();
    if !m.reader.kind.tree() && n >= 2 && blank == n - 1 {
        out.push(format!(
            "the header (row {}) names one column of {n}; if the column names are on a later row, guess again with --header-row",
            m.reader.header_row
        ));
    }
    out
}

/// `import.guess`: the proposal for the file at `file`, saved as
/// `imports/<save>.json` when asked.
#[allow(clippy::too_many_arguments)]
pub fn answer(
    session: &mut Session,
    file: &Path,
    sheet: Option<String>,
    delimiter: Option<String>,
    encoding: Option<String>,
    records: Option<String>,
    header_row: Option<u64>,
    save: Option<String>,
) -> Result<Value> {
    let bytes = super::read_file(file)?;
    let ext = file
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let (kind, lines) = match ext.as_str() {
        "xlsx" => (ReaderKind::Xlsx, false),
        "json" => (ReaderKind::Json, false),
        "jsonl" | "ndjson" => (ReaderKind::Json, true),
        "xml" => (ReaderKind::Xml, false),
        _ => (ReaderKind::Csv, false),
    };
    let usage = |m: &str| Error::new(Code::Usage, m);
    if kind.tree()
        && (sheet.is_some() || delimiter.is_some() || encoding.is_some() || header_row.is_some())
    {
        return Err(usage(
            "--sheet, --delimiter, --encoding and --header-row are for CSV and XLSX files",
        ));
    }
    if header_row.is_some_and(|h| !(1..=1_000_000).contains(&h)) {
        return Err(usage("--header-row is a row number from 1"));
    }
    if !kind.tree() && records.is_some() {
        return Err(usage("--records is for JSON and XML files"));
    }
    let encoding = encoding
        .map(|e| {
            Encoding::parse(&e).ok_or_else(|| {
                usage("--encoding is utf-8, utf-16le, utf-16be, latin1 or windows-1252")
            })
        })
        .transpose()?;
    let delimiter = delimiter
        .map(|d| {
            let d = if d == "\\t" || d == "tab" {
                "\t".to_owned()
            } else {
                d
            };
            let mut cs = d.chars();
            match (cs.next(), cs.next()) {
                (Some(c), None) => Ok(c),
                _ => Err(usage("--delimiter is one character (or tab)")),
            }
        })
        .transpose()?;
    let mut reader = Reader {
        kind,
        file: (!ext.is_empty()).then(|| format!("*.{ext}")),
        encoding: None,
        delimiter: None,
        sheet,
        header_row: 1,
        records: None,
        children: None,
        lines: false,
    };
    let mut sheets = Value::Null;
    match kind {
        ReaderKind::Csv => {
            let enc = encoding.unwrap_or_else(|| super::text::sniff(&bytes));
            let text = super::text::decode(&bytes, enc).map_err(Error::from)?;
            reader.encoding = Some(enc);
            reader.delimiter = Some(delimiter.unwrap_or_else(|| super::csv::sniff(&text)));
        }
        ReaderKind::Xlsx => {
            sheets = json!(super::xlsx::sheets(&bytes).map_err(Error::from)?);
        }
        ReaderKind::Json => {
            if lines && records.is_some() {
                return Err(usage(
                    "--records is for JSON and XML documents; JSON Lines' records are its lines",
                ));
            }
            let (r, c) =
                super::json::survey(&bytes, lines, records.as_deref()).map_err(Error::from)?;
            reader.records = (!lines).then_some(r);
            reader.children = c;
            reader.lines = lines;
        }
        ReaderKind::Xml => {
            if let Some(r) = &records
                && !super::xml::path_ok(r, true)
            {
                return Err(usage(
                    "--records for XML is the elements' path from the root by local name: /Export/Items/Item",
                ));
            }
            let (r, c) = super::xml::survey(&bytes, records.as_deref()).map_err(Error::from)?;
            reader.records = Some(r);
            reader.children = c;
        }
    }
    // A title above the column names (Numbers' `Table 1`) is skipped
    // unless the row is given (#1168).
    if let Some(h) = header_row {
        reader.header_row = h;
    } else if !kind.tree() {
        let raw = match kind {
            ReaderKind::Xlsx => super::xlsx::read(&bytes, reader.sheet.as_deref()),
            _ => super::text::decode(
                &bytes,
                reader.encoding.expect("CSV's encoding is set above"),
            )
            .and_then(|t| {
                super::csv::parse(&t, reader.delimiter.expect("CSV's delimiter is set above"))
            }),
        }
        .map_err(Error::from)?;
        if let Some(h) = title_row(&raw) {
            reader.header_row = h;
        }
    }
    let table = super::read_table(&bytes, &reader).map_err(Error::from)?;
    let config = Config::read_in(&session.snapshot(), crate::catalogue::NAME)?;
    let name = save.clone().unwrap_or_else(|| "proposed".to_owned());
    let (m, columns) = propose(
        &name,
        &table,
        reader,
        &config,
        &session.catalogue().manifest.compliance.regulations.clone(),
    );
    let sample: Vec<Value> = table
        .rows
        .iter()
        .take(5)
        .map(|r| json!({"row": r.at, "cells": table.cells(r)}))
        .collect();
    let todo = todo(&m, &table);
    let mut v = json!({"mapping": m.to_json(), "columns": columns, "rows": table.rows.len(), "sample": sample, "todo": todo});
    if !sheets.is_null() {
        v["sheets"] = sheets;
    }
    if let Some(name) = save {
        if !super::mapping::name_ok(&name) {
            return Err(usage(
                "--save names a mapping: 1 to 63 of a-z, 0-9, _ and -",
            ));
        }
        let path = super::mapping_path(&name);
        if session.files().contains_key(&path) {
            return Err(Error::new(
                Code::Conflict,
                format!("{path} exists; edit it, or save under another name"),
            )
            .with("path", &path));
        }
        if !todo.is_empty() {
            return Err(Error::new(
                Code::InvalidParam,
                format!(
                    "the proposal is incomplete ({}); save it after fixing that",
                    todo.join("; ")
                ),
            )
            .with("todo", &todo));
        }
        crate::write::commit(
            session,
            &format!("saving mapping {name}"),
            crate::write::Writes(vec![(path.clone(), Some(m.to_text()))]),
        )?;
        v["saved"] = json!(path);
    }
    Ok(v)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::import::rows::Table;

    fn table(header: &[&str]) -> Table {
        Table::from_raw(
            vec![(1, header.iter().map(|s| (*s).to_owned()).collect())],
            1,
        )
        .unwrap()
    }

    fn csv() -> Reader {
        Reader {
            kind: ReaderKind::Csv,
            file: None,
            encoding: None,
            delimiter: Some(','),
            sheet: None,
            header_row: 1,
            records: None,
            children: None,
            lines: false,
        }
    }

    /// The 1.B e2e's sheet (#1161, #1162, #1163): `Parent` names `Item No`
    /// values, the part number is another column, Make/Buy in title case.
    pub(crate) const LAMP_CSV: &str = "Item No,Part Number,Description,Make/Buy,Manufacturer,MFR Part #,Qty,Parent\n\
1,LO-ASM-100,Lamp base assembly,Make,,,1,\n\
2,LO-ASM-200,Lamp head assembly,Make,,,1,\n\
3,LO-P-101,Base plate,Make,,,1,1\n\
4,LO-P-102,Base weight,Buy,Acme Metals,AM-W-500,2,1\n\
5,LO-P-103,Rubber foot,Buy,Grip Co,GF-12,4,1\n\
6,LO-P-104,\"Screw, M3 x 8\",Buy,Bossard,BN-610-M3x8,6,1\n\
7,LO-P-201,Shade,Make,,,1,2\n\
8,LO-P-202,LED board,Buy,Lumen Ltd,LB-2200,1,2\n\
9,LO-P-203,Heat sink,Buy,Cool Inc,HS-40,1,2\n\
10,LO-P-204,Switch,Buy,Omron,D2F-01,1,2\n\
11,LO-P-301,Spacer 3 × 5 mm – nylon,Buy,Harwin,R30-3000502,1,\n\
12,LO-P-302,Capacitor 10 µF – 25 V,Buy,Murata,GRM21BR61E106KA73L,1,\n";

    fn plain() -> Config {
        Config::from_json_in(&json!({"format": 5, "kind": "ryupdm.config"}), "ryuplm").unwrap()
    }

    /// `text` read as a comma-separated table, header on row 1.
    fn csv_table(text: &str) -> Table {
        Table::from_raw(crate::import::csv::parse(text, ',').unwrap(), 1).unwrap()
    }

    /// `import.guess` of `text` written as `parts.csv` in `root`.
    fn guess_csv(root: &Path, text: &str, save: Option<&str>) -> Result<Value> {
        let f = root.join("parts.csv");
        std::fs::write(&f, text).unwrap();
        crate::server::tests::ask(
            root,
            crate::proto::Request::ImportGuess {
                file: f.display().to_string(),
                sheet: None,
                delimiter: None,
                encoding: None,
                records: None,
                header_row: None,
                save: save.map(str::to_owned),
            },
        )
    }

    /// #1161: `MFR Part #` and its spellings are the MPN; a group with one
    /// half only is left to do, and `--save` refuses it.
    #[test]
    fn a_mfr_part_column_is_the_mpn_and_half_an_aml_is_left_to_do() {
        for name in [
            "MFR Part #",
            "Mfr. Part #",
            "Mfg Part #",
            "Manufacturer Part #",
            "Mfr Part No",
        ] {
            let t = table(&["PN", "Manufacturer", name]);
            let (m, _) = propose("x", &t, csv(), &plain(), &Default::default());
            assert_eq!(
                m.fields.get("aml.0.mpn").map(|f| f.from.as_str()),
                Some(name),
                "{name}"
            );
            assert_eq!(todo(&m, &t), Vec::<String>::new(), "{name}");
        }
        let t = table(&["PN", "Manufacturer", "Supplier"]);
        let (m, _) = propose("x", &t, csv(), &plain(), &Default::default());
        assert_eq!(
            todo(&m, &t),
            [
                "aml.0: \"Manufacturer\" gives its manufacturer but no column its mpn; map aml.0.mpn, or leave aml.0.manufacturer out (aml.incomplete: skip then imports a row with one half without its entry)"
            ]
        );
        let t = table(&["PN", "Manufacturer 2", "MPN 2", "MPN 3"]);
        let (m, _) = propose("x", &t, csv(), &plain(), &Default::default());
        assert_eq!(
            todo(&m, &t),
            [
                "aml.2: \"MPN 3\" gives its mpn but no column its manufacturer; map aml.2.manufacturer, or leave aml.2.mpn out (aml.incomplete: skip then imports a row with one half without its entry)"
            ]
        );
        let (_d, root) = crate::server::tests::catalogue();
        let v = guess_csv(&root, LAMP_CSV, None).unwrap();
        assert_eq!(
            v["mapping"]["fields"]["aml.0.mpn"]["from"], "MFR Part #",
            "{v}"
        );
        let e = guess_csv(&root, "PN,Manufacturer\nA,Acme\n", Some("half")).unwrap_err();
        assert_eq!(e.code, Code::InvalidParam, "{e:?}");
        assert!(!root.join("imports/half.json").exists());
    }

    #[test]
    fn columns_are_matched_by_name_and_spelling() {
        let config = Config::from_json_in(&json!({"format": 5, "kind": "ryupdm.config", "properties": {"finish": {"type": "string"}}}), "ryuplm").unwrap();
        let t = table(&[
            "Item ID",
            "Part No.",
            "Descripton",
            "Qty",
            "Parent",
            "Manufacturer 1",
            "Mfr. Part Number 1",
            "Manufacturer 2",
            "MPN 2",
            "Finish",
            "Colour",
        ]);
        let (m, cols) = propose("x", &t, csv(), &config, &Default::default());
        assert_eq!(m.key, "Item ID");
        let targets: Vec<Option<&str>> = cols.iter().map(|c| c["target"].as_str()).collect();
        assert_eq!(
            targets,
            [
                Some("key"),
                Some("number"),
                Some("description"),
                Some("bom.quantity"),
                Some("bom.parent"),
                Some("aml.0.manufacturer"),
                Some("aml.0.mpn"),
                Some("aml.1.manufacturer"),
                Some("aml.1.mpn"),
                Some("properties.finish"),
                None
            ]
        );
        assert_eq!(cols[2]["why"], "its spelling, one letter off");
        assert_eq!(m.numbers, Numbers::Keep);
        assert!(m.fields["number"].trim);
        let b = m.bom.clone().unwrap();
        assert_eq!(
            (b.parent.as_deref(), b.quantity.as_str()),
            (Some("Parent"), "Qty")
        );
        // The proposal is itself a valid mapping file.
        Mapping::read("x", m.to_text().as_bytes()).unwrap();
    }

    #[test]
    fn regulations_and_costs_are_guessed_by_spelling() {
        let t = Table::from_raw(
          crate::import::csv::parse(
              "Part Number,RoHS,REACH status,EU RoHS,Unit Cost,Currency,Price Unit,Colour\nA-1,Yes,Yes,Yes,1.50,USD,100,red\n",
              ',',
          )
          .unwrap(),
          1,
      )
      .unwrap();
        let config =
            Config::from_json_in(&json!({"format": 5, "kind": "ryupdm.config"}), "ryuplm").unwrap();
        let regs: std::collections::BTreeMap<String, crate::regulation::Regulation> = [
            (
                "rohs".to_owned(),
                crate::regulation::Regulation {
                    title: "EU RoHS".into(),
                    ..Default::default()
                },
            ),
            (
                "reach".to_owned(),
                crate::regulation::Regulation {
                    title: "EU REACH".into(),
                    ..Default::default()
                },
            ),
        ]
        .into();
        let (m, cols) = propose("x", &t, csv(), &config, &regs);
        let target = |c: &str| cols.iter().find(|v| v["column"] == c).unwrap()["target"].clone();
        assert_eq!(target("RoHS"), "compliance.rohs.status");
        assert_eq!(target("REACH status"), "compliance.reach.status");
        assert_eq!(target("Unit Cost"), "cost.amount");
        assert_eq!(target("Currency"), "cost.currency");
        assert_eq!(target("Price Unit"), "cost.per");
        assert_eq!(target("Colour"), serde_json::Value::Null);
        // EU RoHS is the same target, already given: a verdict, not a target.
        assert!(
            cols.iter().find(|v| v["column"] == "EU RoHS").unwrap()["why"]
                .as_str()
                .unwrap()
                .contains("already given")
        );
        assert_eq!(m.to_json()["format"], 3, "the guess uses format 3 targets");
        // Without regulations, no compliance target.
        let (_, cols) = propose("x", &t, csv(), &config, &Default::default());
        assert_eq!(
            cols.iter()
                .find(|v| v["column"] == "RoHS")
                .unwrap()
                .get("target"),
            None
        );
    }

    #[test]
    fn without_a_number_column_numbers_are_assigned() {
        let config =
            Config::from_json_in(&json!({"format": 5, "kind": "ryupdm.config"}), "ryuplm").unwrap();
        let (m, _) = propose(
            "x",
            &table(&[
                "Comment",
                "Designator",
                "Quantity",
                "Manufacturer Part Number 1",
            ]),
            csv(),
            &config,
            &Default::default(),
        );
        assert_eq!(m.numbers, Numbers::Assign(None));
        assert_eq!(m.key, "Manufacturer Part Number 1");
    }

    #[test]
    fn tree_columns_are_named_by_their_last_step() {
        assert_eq!(
            leaf("/alts/1/mpn", ReaderKind::Json),
            ("mpn".to_owned(), Some(1))
        );
        assert_eq!(leaf("/a~1b", ReaderKind::Json), ("a/b".to_owned(), None));
        assert_eq!(
            leaf("Alt[2]/MPN", ReaderKind::Xml),
            ("MPN".to_owned(), Some(1))
        );
        assert_eq!(leaf("@id", ReaderKind::Xml), ("id".to_owned(), None));
        assert_eq!(
            leaf("#level", ReaderKind::Json),
            ("#level".to_owned(), None)
        );
        let config =
            Config::from_json_in(&json!({"format": 5, "kind": "ryupdm.config"}), "ryuplm").unwrap();
        let t = Table::from_records(vec![crate::import::rows::Leaves {
            place: "/items/0".into(),
            cells: vec![
                ("#level".into(), "0".into()),
                ("/id".into(), "1".into()),
                ("/pn".into(), "A".into()),
                ("/qty".into(), "1".into()),
                ("/sources/0/mpn".into(), "M".into()),
                ("/sources/1/manufacturer".into(), "Acme".into()),
                ("/sources/12/mpn".into(), "Z".into()),
            ],
        }])
        .unwrap();
        let mut r = csv();
        r.kind = ReaderKind::Json;
        r.delimiter = None;
        r.records = Some("/items".into());
        r.children = Some("/parts".into());
        let (m, cols) = propose("t", &t, r, &config, &Default::default());
        let targets: Vec<Option<&str>> = cols.iter().map(|c| c["target"].as_str()).collect();
        assert_eq!(
            targets,
            [
                Some("bom.level"),
                Some("key"),
                Some("number"),
                Some("bom.quantity"),
                Some("aml.0.mpn"),
                Some("aml.1.manufacturer"),
                None
            ]
        );
        assert_eq!(m.bom.clone().unwrap().level.as_deref(), Some("#level"));
        Mapping::read("t", m.to_text().as_bytes()).unwrap();
    }

    #[test]
    fn json_and_xml_files_get_tree_proposals() {
        use crate::proto::Request;
        use crate::server::tests::{ask, catalogue};
        let (_d, root) = catalogue();
        let guess = |file: &std::path::Path, records: Option<&str>, sheet: Option<&str>| {
            ask(
                &root,
                Request::ImportGuess {
                    file: file.display().to_string(),
                    sheet: sheet.map(str::to_owned),
                    delimiter: None,
                    encoding: None,
                    records: records.map(str::to_owned),
                    header_row: None,
                    save: None,
                },
            )
        };
        let j = root.join("export.json");
        std::fs::write(
            &j,
            r#"{"items": [{"id": "1", "pn": "A", "sources": [{"mpn": "M1"}, {"mpn": "M2"}]}, {"id": "2", "pn": "B"}]}"#,
        )
        .unwrap();
        let v = guess(&j, None, None).unwrap();
        assert_eq!(v["mapping"]["format"], 2);
        assert_eq!(
            v["mapping"]["reader"],
            json!({"type": "json", "file": "*.json", "records": "/items"})
        );
        assert_eq!(v["mapping"]["key"], "/id");
        assert_eq!(
            v["mapping"]["fields"]["aml.1.mpn"]["from"],
            "/sources/1/mpn"
        );
        let l = root.join("dump.jsonl");
        std::fs::write(&l, "{\"id\": \"1\", \"pn\": \"A\"}\n").unwrap();
        assert_eq!(
            guess(&l, None, None).unwrap()["mapping"]["reader"],
            json!({"type": "json", "file": "*.jsonl", "lines": true})
        );
        let x = root.join("export.xml");
        std::fs::write(
            &x,
            r#"<E><I id="1"><PN>A</PN></I><I id="2"><PN>B</PN></I></E>"#,
        )
        .unwrap();
        let v = guess(&x, None, None).unwrap();
        assert_eq!(
            v["mapping"]["reader"],
            json!({"type": "xml", "file": "*.xml", "records": "/E/I"})
        );
        assert_eq!(v["mapping"]["key"], "@id");
        assert_eq!(
            guess(&x, Some("/E"), None).unwrap()["mapping"]["reader"]["records"],
            "/E"
        );
        assert_eq!(guess(&x, None, Some("S")).unwrap_err().code, Code::Usage);
        let c = root.join("items.csv");
        std::fs::write(&c, "ID,PN\n1,A\n").unwrap();
        assert_eq!(guess(&c, Some("/x"), None).unwrap_err().code, Code::Usage);
        // XML records are an absolute path, as the saved mapping must say,
        // and JSON Lines' records are its lines.
        let e = guess(&x, Some("E/I"), None).unwrap_err();
        assert_eq!(e.code, Code::Usage, "{e:?}");
        assert_eq!(guess(&l, Some("/x"), None).unwrap_err().code, Code::Usage);
    }

    /// #1162: Make and Buy as spreadsheets write them are lowered by the
    /// proposal; values that are neither are left to do.
    #[test]
    fn make_and_buy_in_another_case_are_lowered() {
        let t = csv_table(LAMP_CSV);
        let (m, _) = propose("x", &t, csv(), &plain(), &Default::default());
        assert_eq!(m.fields["make_buy"].case, Some(Case::Lower));
        assert_eq!(todo(&m, &t), Vec::<String>::new());
        let t = csv_table("PN,Make/Buy\nA,make\nB,buy\n");
        let (m, _) = propose("x", &t, csv(), &plain(), &Default::default());
        assert_eq!(m.fields["make_buy"].case, None, "already lowercase");
        let t = csv_table("PN,Make/Buy\nA,M\nB,Buy\nC,M\n");
        let (m, _) = propose("x", &t, csv(), &plain(), &Default::default());
        assert_eq!(m.fields["make_buy"].case, None);
        assert_eq!(
            todo(&m, &t),
            [
                "make_buy: \"Make/Buy\" holds \"M\" besides make and buy; give the field values, such as {\"M\": \"make\"}"
            ]
        );
        // The sheet's own guess, saved, reads every row.
        let (_d, root) = crate::server::tests::catalogue();
        guess_csv(&root, LAMP_CSV, Some("lo")).unwrap();
        let e = crate::server::tests::ask(
            &root,
            crate::proto::Request::ImportCheck {
                name: "lo".into(),
                file: root.join("parts.csv").display().to_string(),
                limit: None,
            },
        );
        // Before Task 6's check plans placement, check passes here.
        assert!(e.is_ok(), "{e:?}");
    }

    /// #1163: a BOM's key is the column its parent column names, when the
    /// number isn't it.
    #[test]
    fn the_key_is_the_column_the_parents_name() {
        let t = csv_table(LAMP_CSV);
        let (m, cols) = propose("x", &t, csv(), &plain(), &Default::default());
        assert_eq!(m.key, "Item No");
        assert_eq!(cols[0]["target"], "key", "{cols:?}");
        assert_eq!(m.fields["number"].from, "Part Number");
        // Parents that are numbers keep the number as the key.
        let t = csv_table("Part Number,Qty,Parent\nA-1,1,\nA-2,2,A-1\n");
        assert_eq!(
            propose("x", &t, csv(), &plain(), &Default::default()).0.key,
            "Part Number"
        );
        // The sheet guessed, saved, checked and run: every line placed.
        let (_d, root) = crate::server::tests::catalogue();
        guess_csv(&root, LAMP_CSV, Some("lo")).unwrap();
        let file = root.join("parts.csv").display().to_string();
        let ask = |r| crate::server::tests::ask(&root, r);
        ask(crate::proto::Request::ImportCheck {
            name: "lo".into(),
            file: file.clone(),
            limit: None,
        })
        .unwrap();
        let r = ask(crate::proto::Request::ImportRun {
            name: "lo".into(),
            file,
            dry_run: false,
            prefer: None,
            limit: None,
            numbers: Default::default(),
            expected_revision: None,
        })
        .unwrap();
        assert_eq!(
            (
                r["created"]["count"].clone(),
                r["lines"]["added"]["count"].clone()
            ),
            (json!(12), json!(8)),
            "{r}"
        );
    }

    /// #1168: a Numbers export's table title above the column names is
    /// skipped; --header-row says otherwise; a header of one name is left
    /// to do.
    #[test]
    fn a_title_row_above_the_names_is_skipped() {
        use crate::testing::{Cell, xlsx};
        let (_d, root) = crate::server::tests::catalogue();
        let rows: Vec<Vec<String>> = crate::import::csv::parse(LAMP_CSV, ',')
            .unwrap()
            .into_iter()
            .map(|(_, c)| c)
            .collect();
        let mut sheet: Vec<Vec<Cell>> = vec![
            std::iter::once(Cell::Inline("Table 1"))
                .chain(std::iter::repeat_n(Cell::Inline(""), 7))
                .collect(),
        ];
        sheet.extend(rows.iter().map(|r| {
            r.iter()
                .map(|c| {
                    if c.is_empty() {
                        Cell::Skip
                    } else {
                        Cell::Inline(c)
                    }
                })
                .collect()
        }));
        let book = root.join("parts.xlsx");
        std::fs::write(&book, xlsx(&[("Parts", sheet)])).unwrap();
        let guess = |file: &Path, sheet: Option<&str>, header_row: Option<u64>| {
            crate::server::tests::ask(
                &root,
                crate::proto::Request::ImportGuess {
                    file: file.display().to_string(),
                    sheet: sheet.map(str::to_owned),
                    delimiter: None,
                    encoding: None,
                    records: None,
                    header_row,
                    save: None,
                },
            )
        };
        let v = guess(&book, Some("Parts"), None).unwrap();
        assert_eq!(v["mapping"]["reader"]["header_row"], 2, "{v}");
        assert_eq!(v["mapping"]["fields"]["number"]["from"], "Part Number");
        assert_eq!(
            (v["rows"].clone(), v["todo"].clone()),
            (json!(12), json!([]))
        );
        // Told row 1, it takes row 1, and says the header names one column.
        let v = guess(&book, Some("Parts"), Some(1)).unwrap();
        assert_eq!(v["columns"][1]["column"], "#2");
        let todo = v["todo"].as_array().unwrap();
        assert_eq!(todo.len(), 1, "{v}");
        assert!(todo[0].as_str().unwrap().contains("--header-row"), "{v}");
        // A CSV with a title line too; and a plain one keeps row 1.
        let titled = root.join("titled.csv");
        std::fs::write(&titled, format!("Parts list\n{LAMP_CSV}")).unwrap();
        let v = guess(&titled, None, None).unwrap();
        assert_eq!(v["mapping"]["reader"]["header_row"], 2, "{v}");
        let v = guess_csv(&root, LAMP_CSV, None).unwrap();
        assert!(v["mapping"]["reader"].get("header_row").is_none(), "{v}");
        // --header-row is for tables, from 1.
        let j = root.join("x.json");
        std::fs::write(&j, r#"{"items": [{"id": "1"}]}"#).unwrap();
        assert_eq!(guess(&j, None, Some(2)).unwrap_err().code, Code::Usage);
        assert_eq!(guess(&book, None, Some(0)).unwrap_err().code, Code::Usage);
    }
}
