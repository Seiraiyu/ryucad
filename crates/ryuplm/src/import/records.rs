//! Rows through a mapping (design 734): each row's key, its mapped values
//! by target, its class, the cells nothing maps (kept in `extra`), and for
//! a BOM its parent, quantity and find number.

use super::history::{Legacy, Revision};
use super::mapping::{Incomplete, Mapping, Numbers, Order, SubstanceForm, Target, target};
use super::rows::{Record, Refusal, Table};
use super::transform::Dates;
use crate::error::{Code, Error, Result};
use crate::fault::Fault;
use crate::units::Unit;
use ryupdm::config::Config;
use serde_json::{Map, Value, json};
use std::collections::BTreeMap;

/// A row read through a mapping.
#[derive(Clone, Debug, PartialEq)]
pub struct Mapped {
    pub record: Record,
    /// By target: `number`, `name`, `description`, `unit`, `make_buy`,
    /// `class`, `properties.<name>`, and `aml` (the whole imported list).
    pub values: BTreeMap<String, Value>,
    pub extra: BTreeMap<String, String>,
    /// A history mapping's revisions of this key (design 935); `None`
    /// for every other mapping.
    pub history: Option<Legacy>,
    /// The `import_aml_incomplete` warnings of this row (of every row of
    /// a history's key): the AML groups `aml.incomplete: skip` left out
    /// (#1445).
    pub incomplete: Vec<Value>,
}

pub const AML_STATUSES: [&str; 4] = ["active", "nrnd", "obsolete", "unknown"];

/// The depth of a level cell: an integer, or a dotted outline's number of
/// parts (`1.2.3` is 3).
pub fn depth(s: &str) -> Option<usize> {
    let s = s.trim();
    if let Ok(n) = s.parse::<usize>() {
        return Some(n);
    }
    let parts: Vec<&str> = s.split('.').collect();
    (parts.len() > 1
        && parts
            .iter()
            .all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit())))
    .then_some(parts.len())
}

/// A `substances` piece as a substance: its name, or with
/// `name|cas|fraction` up to three `|`-separated parts (a fourth stays
/// in the fraction, which then doesn't read).
fn substance(piece: &str, form: Option<SubstanceForm>) -> Value {
    match form.unwrap_or(SubstanceForm::Name) {
        SubstanceForm::Name => json!({"name": piece}),
        SubstanceForm::NameCasFraction => {
            let mut parts = piece.splitn(3, '|').map(str::trim);
            let mut v = json!({"name": parts.next().unwrap_or("")});
            if let Some(c) = parts.next().filter(|c| !c.is_empty()) {
                v["cas"] = json!(c);
            }
            if let Some(x) = parts.next().filter(|x| !x.is_empty()) {
                v["fraction"] = json!(x);
            }
            v
        }
    }
}

/// One row's grouped parts (`compliance.<reg>`, `cost`, or an AML entry's
/// declaration) read as one declaration or cost on its own: the value, or
/// the column to refuse at and why. A part that fails names its own
/// column, a missing status the status's.
fn read_group(
    m: &Mapping,
    prefix: &str,
    parts: Map<String, Value>,
) -> std::result::Result<Value, (Option<String>, String)> {
    let v = Value::Object(parts);
    let read = if prefix == "cost" {
        crate::cost::Cost::from_json(&v, "").map(drop)
    } else {
        crate::compliance::Declaration::from_json(&v, "").map(drop)
    };
    match read {
        Ok(()) => Ok(v),
        Err(e) => {
            let p = e.details["pointer"].as_str().unwrap_or("");
            let part = p.trim_start_matches('/').split('/').next().unwrap_or("");
            let lead = if prefix == "cost" { "amount" } else { "status" };
            let column = m
                .fields
                .get(&format!("{prefix}.{part}"))
                .or_else(|| m.fields.get(&format!("{prefix}.{lead}")))
                .and_then(|f| f.column().map(str::to_owned));
            Err((column, format!("{prefix}: {}", e.message)))
        }
    }
}

pub fn map(
    table: &Table,
    m: &Mapping,
    config: &Config,
    unit: Unit,
) -> Result<(Vec<Mapped>, Vec<Refusal>)> {
    let missing: Vec<&str> = m
        .columns()
        .into_iter()
        .filter(|c| table.column(c).is_none())
        .collect();
    if !missing.is_empty() {
        return Err(Error::new(
            Code::ImportMappingInvalid,
            format!(
                "the source has no column {}",
                missing
                    .iter()
                    .map(|c| format!("{c:?}"))
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
        )
        .with("import", &m.name)
        .with("missing", &missing)
        .with("columns", &table.columns));
    }
    let col = |c: &str| table.column(c).expect("checked above");
    let used = m.columns();
    let mut out: Vec<Mapped> = Vec::with_capacity(table.rows.len());
    let mut refusals = Vec::new();
    let mut first: BTreeMap<String, usize> = BTreeMap::new();
    // Indented BOMs: the open ancestors, (depth, key).
    let mut stack: Vec<(usize, String)> = Vec::new();
    let mut top: Option<usize> = None;
    let dates = if table.date1904 {
        Dates::S1904
    } else {
        Dates::S1900
    };
    // A history mapping's rows by key, in order of first appearance: the
    // key's first row's record, and its revisions so far.
    let mut groups: Vec<(Record, Vec<Revision>, Vec<Value>)> = Vec::new();
    let mut group_of: BTreeMap<String, usize> = BTreeMap::new();
    for row in &table.rows {
        let at = row.at;
        let cell = |c: &str| row.cells[col(c)].as_str();
        let mut refuse = |c: Option<&str>, msg: String| refusals.push(Refusal::at(at, c, msg));
        let key = cell(&m.key).trim().to_owned();
        if key.is_empty() {
            refuse(Some(m.key.as_str()), "the key is empty".into());
            continue;
        }
        let mut values: BTreeMap<String, Value> = BTreeMap::new();
        let mut aml: BTreeMap<usize, BTreeMap<&str, String>> = BTreeMap::new();
        // Design 1028: each declaration's mapped parts, by regulation; an
        // AML group's, by group and regulation; the cost's.
        let mut decls: BTreeMap<&str, Map<String, Value>> = BTreeMap::new();
        let mut aml_decls: BTreeMap<usize, BTreeMap<&str, Map<String, Value>>> = BTreeMap::new();
        let mut cost: Map<String, Value> = Map::new();
        let mut ok = true;
        for (t, f) in &m.fields {
            // A constant is one piece, as written (#1446).
            let read = match &f.value {
                Some(v) => Ok(vec![v.clone()]),
                None => super::transform::apply_list(f, cell(&f.from), dates),
            };
            let pieces = match read {
                Ok(p) => p,
                Err(why) => {
                    refuse(f.column(), format!("{t}: {why}"));
                    ok = false;
                    continue;
                }
            };
            let tg = target(t);
            // A list part: the pieces are the list.
            if let Some(
                Target::Compliance(_, part @ ("exemptions" | "substances"))
                | Target::AmlCompliance(_, _, part @ ("exemptions" | "substances")),
            ) = tg
            {
                if pieces.is_empty() {
                    continue;
                }
                let list: Vec<Value> = if part == "substances" {
                    pieces.iter().map(|p| substance(p, f.substance)).collect()
                } else {
                    pieces.iter().map(|p| json!(p)).collect()
                };
                let slot = match tg {
                    Some(Target::Compliance(reg, _)) => decls.entry(reg).or_default(),
                    Some(Target::AmlCompliance(n, reg, _)) => {
                        aml_decls.entry(n).or_default().entry(reg).or_default()
                    }
                    _ => unreachable!("a list part"),
                };
                slot.insert(part.to_owned(), Value::Array(list));
                continue;
            }
            let v = match pieces.as_slice() {
                [] => continue,
                [one] => one.clone(),
                many => {
                    refuse(
                        f.column(),
                        format!("{t}: {} values where one is expected", many.len()),
                    );
                    ok = false;
                    continue;
                }
            };
            match tg {
                Some(Target::Plain("number")) if !crate::item::number_ok(&v) => {
                    refuse(
                        f.column(),
                        format!(
                            "{v:?} can't be a part number: 1 to 200 characters, no control characters, no space at either end"
                        ),
                    );
                    ok = false;
                }
                Some(Target::Plain("unit")) if !crate::item::UNITS.contains(&v.as_str()) => {
                    refuse(
                        f.column(),
                        format!("unit {v:?} is none of each, m, m2, m3, kg, l"),
                    );
                    ok = false;
                }
                Some(Target::Plain("make_buy")) if v != "make" && v != "buy" => {
                    refuse(
                        f.column(),
                        format!("make_buy {v:?} is neither make nor buy; map it with values"),
                    );
                    ok = false;
                }
                Some(Target::Plain(p)) => {
                    values.insert(p.to_owned(), json!(v));
                }
                Some(Target::Property(p)) => {
                    let Some(decl) = config.decl(p) else {
                        return Err(Error::new(
                            Code::ImportMappingInvalid,
                            format!("property {p:?} isn't declared in ryupdm.json"),
                        )
                        .with("import", &m.name));
                    };
                    let value = ryupdm::props::coerce(&decl, json!(v));
                    if let Some(why) = ryupdm::props::fits(&decl, &value, unit) {
                        refuse(f.column(), format!("{p}: {why}"));
                        ok = false;
                    } else {
                        values.insert(t.clone(), value);
                    }
                }
                Some(Target::Aml(n, part)) => {
                    aml.entry(n).or_default().insert(part, v);
                }
                Some(Target::Compliance(reg, part)) => {
                    decls
                        .entry(reg)
                        .or_default()
                        .insert(part.to_owned(), json!(v));
                }
                Some(Target::AmlCompliance(n, reg, part)) => {
                    aml_decls
                        .entry(n)
                        .or_default()
                        .entry(reg)
                        .or_default()
                        .insert(part.to_owned(), json!(v));
                }
                Some(Target::Cost(part)) => {
                    cost.insert(part.to_owned(), json!(v));
                }
                None => unreachable!("mappings read only known targets"),
            }
        }
        // Each group's parts must read on their own; else the row is
        // refused at the failing part's column.
        for (reg, parts) in std::mem::take(&mut decls) {
            let prefix = format!("compliance.{reg}");
            match read_group(m, &prefix, parts) {
                Ok(v) => {
                    values.insert(prefix, v);
                }
                Err((c, why)) => {
                    refuse(c.as_deref(), why);
                    ok = false;
                }
            }
        }
        if !cost.is_empty() {
            match read_group(m, "cost", std::mem::take(&mut cost)) {
                Ok(v) => {
                    values.insert("cost".into(), v);
                }
                Err((c, why)) => {
                    refuse(c.as_deref(), why);
                    ok = false;
                }
            }
        }
        let mut list = Vec::new();
        let skip = m.incomplete == Incomplete::Skip;
        // Groups `aml.incomplete: skip` leaves out: (group, what it lacks).
        let mut skipped: Vec<(usize, &str)> = Vec::new();
        for (n, e) in &aml {
            let (Some(mf), Some(mpn)) = (e.get("manufacturer"), e.get("mpn")) else {
                if skip {
                    aml_decls.remove(n);
                    skipped.push((
                        *n,
                        match (e.contains_key("manufacturer"), e.contains_key("mpn")) {
                            (true, false) => "mpn",
                            (false, true) => "manufacturer",
                            _ => "manufacturer and mpn",
                        },
                    ));
                    continue;
                }
                refuse(
                    None,
                    format!("aml.{n} needs both a manufacturer and an mpn"),
                );
                ok = false;
                continue;
            };
            let status = e.get("status").cloned().unwrap_or_else(|| "unknown".into());
            if !AML_STATUSES.contains(&status.as_str()) {
                refuse(
                    None,
                    format!("aml.{n}.status {status:?} is none of active, nrnd, obsolete, unknown"),
                );
                ok = false;
                continue;
            }
            let mut entry = json!({"manufacturer": mf, "mpn": mpn, "status": status});
            if let Some(regs) = aml_decls.remove(n) {
                let mut c = Map::new();
                for (reg, parts) in regs {
                    match read_group(m, &format!("aml.{n}.compliance.{reg}"), parts) {
                        Ok(v) => {
                            c.insert(reg.to_owned(), v);
                        }
                        Err((col, why)) => {
                            refuse(col.as_deref(), why);
                            ok = false;
                        }
                    }
                }
                if !c.is_empty() {
                    entry["compliance"] = Value::Object(c);
                }
            }
            list.push(entry);
        }
        for n in aml_decls.keys() {
            if skip {
                skipped.push((*n, "manufacturer and mpn"));
                continue;
            }
            refuse(
                None,
                format!("aml.{n}.compliance needs the entry's manufacturer and mpn"),
            );
            ok = false;
        }
        skipped.sort();
        let incomplete: Vec<Value> = skipped
            .iter()
            .map(|(n, missing)| {
                Fault::warning(
                    Code::ImportAmlIncomplete,
                    format!(
                        "row {at}: aml.{n} has no {missing}, so the row is imported without it"
                    ),
                )
                .with("row", at)
                .with("key", &key)
                .with("group", n)
                .with("missing", missing)
                .to_json()
            })
            .collect();
        if !list.is_empty() {
            values.insert("aml".into(), Value::Array(list));
        }
        // `numbers: keep` writes the number as mapped, so a row without one
        // is refused here, where `import check` sees it too.
        if ok
            && m.numbers == Numbers::Keep
            && !values.contains_key("number")
            && let Some(f) = m.fields.get("number")
        {
            refuse(f.column(), "the part number is empty".into());
            ok = false;
        }
        if let Some(r) = m
            .class
            .iter()
            .find(|r| r.when.iter().all(|(c, v)| cell(c).trim() == v))
        {
            values.insert("class".into(), json!(r.class));
        }
        let extra: BTreeMap<String, String> = table
            .columns
            .iter()
            .zip(&row.cells)
            .filter(|(c, v)| !v.is_empty() && !used.contains(c.as_str()))
            .map(|(c, v)| (c.clone(), v.clone()))
            .collect();
        let mut record = Record {
            at,
            key: key.clone(),
            cells: table.cells(row),
            parent: None,
            quantity: None,
            find: None,
            refdes: None,
        };
        if let Some(b) = &m.bom {
            let opt = |c: &Option<String>| {
                c.as_deref()
                    .map(|c| cell(c).trim().to_owned())
                    .filter(|s| !s.is_empty())
            };
            record.quantity = Some(cell(&b.quantity).trim().to_owned()).filter(|s| !s.is_empty());
            record.find = opt(&b.find);
            record.refdes = opt(&b.refdes);
            if b.parent.is_some() {
                record.parent = opt(&b.parent);
            } else if let Some(l) = &b.level {
                match depth(cell(l)) {
                    None => {
                        refuse(
                            Some(l.as_str()),
                            format!(
                                "level {:?} is neither a number nor an outline like 1.2.3",
                                cell(l)
                            ),
                        );
                        ok = false;
                    }
                    Some(d) => {
                        let t = *top.get_or_insert(d);
                        while stack.last().is_some_and(|(sd, _)| *sd >= d) {
                            stack.pop();
                        }
                        if d < t {
                            refuse(
                                Some(l.as_str()),
                                format!("level {d} is above the first row's level {t}"),
                            );
                            ok = false;
                        } else if d > t {
                            match stack.last() {
                                Some((sd, k)) if *sd + 1 == d => record.parent = Some(k.clone()),
                                _ => {
                                    refuse(
                                        Some(l.as_str()),
                                        format!("level {d} has no row at level {} above it", d - 1),
                                    );
                                    ok = false;
                                }
                            }
                        }
                        stack.push((d, key.clone()));
                    }
                }
            }
            let has_parent = record.parent.is_some() || b.root.is_some();
            if has_parent && record.quantity.is_none() {
                refuse(
                    Some(b.quantity.as_str()),
                    "a BOM line needs its quantity".into(),
                );
                ok = false;
            }
        }
        if !ok {
            continue;
        }
        if let Some(h) = &m.history {
            let label = cell(&h.revision).trim().to_owned();
            if label.is_empty() {
                refuse(Some(h.revision.as_str()), "the revision is empty".into());
                continue;
            }
            let mut parts: [Option<String>; 4] = Default::default();
            for (i, f) in [&h.date, &h.state, &h.change, &h.author]
                .into_iter()
                .enumerate()
            {
                let Some(f) = f else { continue };
                match super::transform::apply_in(f, cell(&f.from), dates) {
                    Ok(v) => parts[i] = v,
                    Err(why) => {
                        refuse(Some(f.from.as_str()), format!("history: {why}"));
                        ok = false;
                    }
                }
            }
            if ok && h.order == Order::Date && parts[0].is_none() {
                let from = h
                    .date
                    .as_ref()
                    .expect("order: date has a date")
                    .from
                    .as_str();
                refuse(Some(from), "order: date needs every revision's date".into());
                ok = false;
            }
            if !ok {
                continue;
            }
            let g = match group_of.get(&key) {
                Some(&g) => g,
                None => {
                    group_of.insert(key.clone(), groups.len());
                    groups.push((record, Vec::new(), Vec::new()));
                    groups.len() - 1
                }
            };
            if let Some(prev) = groups[g].1.iter().find(|r| r.label == label) {
                refuse(
                    Some(h.revision.as_str()),
                    format!("key {key:?} has revision {label:?} on row {} too", prev.at),
                );
                continue;
            }
            let released = h.released.iter().all(|(c, v)| cell(c).trim() == v);
            let [date, state, change, author] = parts;
            groups[g].2.extend(incomplete);
            groups[g].1.push(Revision {
                label,
                date,
                state,
                change,
                author,
                values,
                extra,
                at,
                released,
            });
            continue;
        }
        match first.get(&key) {
            Some(&i) if m.bom.is_none() => {
                refuse(
                    Some(m.key.as_str()),
                    format!("key {key:?} is on row {} too", out[i].record.at),
                );
                continue;
            }
            Some(&i) if out[i].values != values => {
                refuse(
                    Some(m.key.as_str()),
                    format!("key {key:?} has other values on row {}", out[i].record.at),
                );
                continue;
            }
            Some(_) => {}
            None => {
                first.insert(key.clone(), out.len());
            }
        }
        out.push(Mapped {
            record,
            values,
            extra,
            history: None,
            incomplete,
        });
    }
    for (record, mut revisions, incomplete) in groups {
        if m.history.as_ref().is_some_and(|h| h.order == Order::Date) {
            // Stable: revisions of one date keep the file's order.
            revisions.sort_by(|a, b| a.date.cmp(&b.date));
        }
        let carried = revisions.iter().rposition(|r| r.released);
        let take = carried.unwrap_or(revisions.len() - 1);
        out.push(Mapped {
            record,
            values: revisions[take].values.clone(),
            extra: revisions[take].extra.clone(),
            history: Some(Legacy {
                carried: carried.map(|i| revisions[i].label.clone()),
                revisions,
            }),
            incomplete,
        });
    }
    Ok((out, refusals))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::import::mapping::Mapping;
    use crate::import::rows::Table;

    fn table(rows: &[&[&str]]) -> Table {
        let raw = rows
            .iter()
            .enumerate()
            .map(|(i, r)| ((i + 1) as u64, r.iter().map(|s| (*s).to_owned()).collect()))
            .collect();
        Table::from_raw(raw, 1).unwrap()
    }

    pub(crate) fn config() -> Config {
        Config::from_json_in(
            &json!({"format": 5, "kind": "ryupdm.config", "properties": {"thread": {"type": "string"}, "length": {"type": "quantity", "dim": "length"}}}),
            "ryuplm",
        )
        .unwrap()
    }

    fn mapping(v: Value) -> Mapping {
        Mapping::from_json("m", &v).unwrap()
    }

    #[test]
    fn an_item_master_maps_row_by_row() {
        let m = mapping(
            json!({"format": 1, "kind": "ryuplm.import", "reader": {"type": "csv"}, "key": "ID",
            "fields": {"number": {"from": "PN", "trim": true}, "properties.thread": {"from": "Desc", "regex": "(M\\d+)"},
                "properties.length": {"from": "Len", "unit": "mm"}, "make_buy": {"from": "Src", "values": {"P": "buy"}},
                "aml.0.manufacturer": {"from": "Mfr"}, "aml.0.mpn": {"from": "MPN"}},
            "class": [{"when": {"Cat": "Screws"}, "class": "fastener"}]}),
        );
        let t = table(&[
            &["ID", "PN", "Desc", "Len", "Src", "Mfr", "MPN", "Cat", "Old"],
            &[
                "1",
                " 100-0001 ",
                "Screw M3",
                "8",
                "P",
                "Acme",
                "S-3",
                "Screws",
                "x",
            ],
            &["2", "100-0002", "Plate", "", "Q", "", "", "", ""],
            &["", "100-0003", "", "", "", "", "", "", ""],
            &["1", "100-0009", "", "", "", "", "", "", ""],
            &["4", "100-0004", "", "", "", "Acme", "", "", ""],
        ]);
        let (rows, refusals) = map(&t, &m, &config(), Unit::Mm).unwrap();
        assert_eq!(rows.len(), 1);
        let r = &rows[0];
        assert_eq!(r.record.key, "1");
        assert_eq!(r.values["number"], "100-0001");
        assert_eq!(r.values["properties.thread"], "M3");
        assert_eq!(r.values["properties.length"], "8 mm");
        assert_eq!(r.values["make_buy"], "buy");
        assert_eq!(r.values["class"], "fastener");
        assert_eq!(
            r.values["aml"],
            json!([{"manufacturer": "Acme", "mpn": "S-3", "status": "unknown"}])
        );
        assert_eq!(
            r.extra,
            BTreeMap::from([("Old".to_owned(), "x".to_owned())])
        );
        let at: Vec<(u64, Option<&str>)> = refusals
            .iter()
            .map(|x| (x.row, x.column.as_deref()))
            .collect();
        assert_eq!(
            at,
            [
                (3, Some("Src")),
                (4, Some("ID")),
                (5, Some("ID")),
                (6, None)
            ]
        );
    }

    #[test]
    fn compliance_and_cost_columns_group_into_one_value_each() {
        let m = mapping(
            json!({"format": 3, "kind": "ryuplm.import", "reader": {"type": "csv"}, "key": "PN",
            "fields": {"number": {"from": "PN"},
                "compliance.rohs.status": {"from": "RoHS", "values": {"Yes": "compliant", "Exempt": "exempt"}},
                "compliance.rohs.exemptions": {"from": "Ex", "split": ";"},
                "compliance.reach.status": {"from": "REACH", "values": {"Contains": "contains"}},
                "compliance.reach.substances": {"from": "SVHC", "split": ";", "substance": "name|cas|fraction"},
                "aml.0.manufacturer": {"from": "Mfr"}, "aml.0.mpn": {"from": "MPN"},
                "aml.0.compliance.rohs.status": {"from": "Mfr RoHS"},
                "cost.amount": {"from": "Price"}, "cost.currency": {"from": "Cur"}, "cost.per": {"from": "Per"}},
            "numbers": "keep"}),
        );
        let t = table(&[
            &[
                "PN", "RoHS", "Ex", "REACH", "SVHC", "Mfr", "MPN", "Mfr RoHS", "Price", "Cur",
                "Per",
            ],
            &[
                "A-1",
                "Exempt",
                "7(a); 7(c)-I",
                "Contains",
                "Lead|7439-92-1|0.0012;Cadmium",
                "Acme",
                "A1",
                "compliant",
                "12.50",
                "USD",
                "100",
            ],
            &["A-2", "Maybe", "", "", "", "", "", "", "1", "usd", ""],
            &[
                "A-3",
                "Yes",
                "",
                "Contains",
                "Lead|7439-92-2",
                "",
                "",
                "",
                "",
                "",
                "",
            ],
            &["A-4", "", "7(a)", "", "", "", "", "", "", "", ""],
        ]);
        let (rows, refusals) = map(&t, &m, &config(), Unit::Mm).unwrap();
        assert_eq!(rows.len(), 1, "{refusals:?}");
        let v = &rows[0].values;
        assert_eq!(
            v["compliance.rohs"],
            json!({"status": "exempt", "exemptions": ["7(a)", "7(c)-I"]})
        );
        assert_eq!(
            v["compliance.reach"],
            json!({"status": "contains", "substances": [
                {"name": "Lead", "cas": "7439-92-1", "fraction": "0.0012"}, {"name": "Cadmium"}]})
        );
        assert_eq!(
            v["aml"],
            json!([{"manufacturer": "Acme", "mpn": "A1", "status": "unknown",
                    "compliance": {"rohs": {"status": "compliant"}}}])
        );
        assert_eq!(
            v["cost"],
            json!({"amount": "12.50", "currency": "USD", "per": "100"})
        );
        let at: Vec<(u64, Option<&str>)> = refusals
            .iter()
            .map(|x| (x.row, x.column.as_deref()))
            .collect();
        // A-2: a status that isn't one, a currency that isn't three
        // capitals; A-3: a CAS number with a bad check digit; A-4:
        // exemptions with no status.
        assert_eq!(
            at,
            [
                (3, Some("RoHS")),
                (3, Some("Cur")),
                (4, Some("SVHC")),
                (5, Some("RoHS"))
            ]
        );
    }

    #[test]
    fn a_missing_column_is_the_mappings_fault() {
        let m = mapping(
            json!({"format": 1, "kind": "ryuplm.import", "reader": {"type": "csv"}, "key": "ID", "fields": {"number": {"from": "Part"}}}),
        );
        let e = map(&table(&[&["ID", "PN"]]), &m, &config(), Unit::Mm).unwrap_err();
        assert_eq!(e.code, Code::ImportMappingInvalid);
        assert_eq!(e.details["missing"], json!(["Part"]));
    }

    #[test]
    fn indented_boms_find_their_parents() {
        let m = mapping(
            json!({"format": 1, "kind": "ryuplm.import", "reader": {"type": "csv"}, "key": "PN",
            "fields": {"number": {"from": "PN"}}, "bom": {"level": "Lvl", "quantity": "Qty", "find": "Find"}}),
        );
        let t = table(&[
            &["Lvl", "PN", "Qty", "Find"],
            &["0", "TOP", "", ""],
            &["1", "A", "2", "10"],
            &["2", "A1", "4", "10"],
            &["1", "B", "1", "20"],
            &["1", "A", "2", "30"],
            &["3", "X", "1", ""],
        ]);
        let (rows, refusals) = map(&t, &m, &config(), Unit::Mm).unwrap();
        let parents: Vec<(&str, Option<&str>)> = rows
            .iter()
            .map(|r| (r.record.key.as_str(), r.record.parent.as_deref()))
            .collect();
        assert_eq!(
            parents,
            [
                ("TOP", None),
                ("A", Some("TOP")),
                ("A1", Some("A")),
                ("B", Some("TOP")),
                ("A", Some("TOP"))
            ]
        );
        assert_eq!(refusals.len(), 1);
        assert_eq!(
            (refusals[0].row, refusals[0].column.as_deref()),
            (7, Some("Lvl"))
        );
        assert_eq!(depth("1.2.3"), Some(3));
        assert_eq!(depth("1..2"), None);
    }

    #[test]
    fn an_empty_number_is_refused_when_numbers_are_kept() {
        let m = mapping(
            json!({"format": 1, "kind": "ryuplm.import", "reader": {"type": "csv"}, "key": "ID",
            "fields": {"number": {"from": "PN", "trim": true}, "description": {"from": "Desc"}}}),
        );
        let t = table(&[
            &["ID", "PN", "Desc"],
            &["1", "  ", "Screw"],
            &["2", "A-2", "Plate"],
        ]);
        let (rows, refusals) = map(&t, &m, &config(), Unit::Mm).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(
            refusals,
            vec![Refusal::at(2, Some("PN"), "the part number is empty")]
        );
        // Assigned numbers need no column.
        let a = mapping(
            json!({"format": 1, "kind": "ryuplm.import", "reader": {"type": "csv"}, "key": "ID",
            "fields": {"description": {"from": "Desc"}}, "numbers": "assign"}),
        );
        let (rows, refusals) = map(&t, &a, &config(), Unit::Mm).unwrap();
        assert_eq!((rows.len(), refusals.len()), (2, 0));
    }

    fn hist() -> Mapping {
        mapping(crate::import::mapping::tests::hist())
    }

    const HEAD: &[&str] = &["PN", "Rev", "Released", "Lifecycle", "ECO", "By", "Note"];

    #[test]
    fn a_date_that_doesnt_read_is_refused_at_its_cell() {
        let m = mapping(
            json!({"format": 2, "kind": "ryuplm.import", "reader": {"type": "csv"}, "key": "ID",
            "fields": {"number": {"from": "PN"}, "description": {"from": "Made", "date": ["DD/MM/YYYY", "serial"]}}}),
        );
        let mut t = table(&[
            &["ID", "PN", "Made"],
            &["1", "A", "07/03/2019"],
            &["2", "B", "43531"],
            &["3", "C", "someday"],
        ]);
        let (rows, refused) = map(&t, &m, &config(), Unit::Mm).unwrap();
        assert_eq!(rows[0].values["description"], "2019-03-07");
        assert_eq!(rows[1].values["description"], "2019-03-07");
        assert_eq!(
            (refused[0].row, refused[0].column.as_deref()),
            (4, Some("Made"))
        );
        t.date1904 = true;
        let (rows, _) = map(&t, &m, &config(), Unit::Mm).unwrap();
        assert_eq!(rows[1].values["description"], "2023-03-08");
    }

    #[test]
    fn history_rows_group_by_key_and_carry_the_last_released() {
        let t = table(&[
            HEAD,
            &["A-1", "A", "07/03/2019", "Released", "E1", " Jo ", "first"],
            &["B-1", "01", "2018-01-15", "Released", "", "Kim", ""],
            &["A-1", "B", "2020-11-02", "Released", "E2", "Jo", ""],
            &["A-1", "C", "", "In Work", "E3", "Al", "next"],
        ]);
        let (rows, refused) = map(&t, &hist(), &config(), Unit::Mm).unwrap();
        assert_eq!(refused, vec![]);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].record.key, "A-1");
        let a = rows[0].history.as_ref().unwrap();
        let labels: Vec<&str> = a.revisions.iter().map(|r| r.label.as_str()).collect();
        assert_eq!(labels, ["A", "B", "C"]);
        assert_eq!(a.carried.as_deref(), Some("B"));
        assert_eq!(a.revisions[0].date.as_deref(), Some("2019-03-07"));
        assert_eq!(a.revisions[0].author.as_deref(), Some("Jo"));
        assert_eq!(a.revisions[2].date, None);
        assert_eq!(a.revisions[2].state.as_deref(), Some("In Work"));
        assert_eq!(a.revisions[0].extra["Note"], "first");
        assert_eq!(rows[0].values["number"], "A-1");
        assert!(rows[0].extra.is_empty(), "B's unmapped cells: none");
        assert_eq!(
            a.revisions[0].to_json(),
            json!({"label": "A", "date": "2019-03-07", "state": "Released", "change": "E1",
                   "author": "Jo", "values": {"number": "A-1"}, "extra": {"Note": "first"}})
        );
        assert_eq!(
            rows[1].history.as_ref().unwrap().carried.as_deref(),
            Some("01")
        );
    }

    #[test]
    fn a_revision_twice_and_an_undated_one_by_date_are_refused() {
        let twice = table(&[
            HEAD,
            &["A-1", "A", "", "Released", "", "", ""],
            &["A-1", "A", "", "Released", "", "", ""],
        ]);
        let (_, refused) = map(&twice, &hist(), &config(), Unit::Mm).unwrap();
        assert_eq!(
            (refused[0].row, refused[0].column.as_deref()),
            (3, Some("Rev"))
        );
        let mut j = crate::import::mapping::tests::hist();
        j["history"]["order"] = json!("date");
        let by_date = mapping(j);
        let t = table(&[
            HEAD,
            &["A-1", "B", "2020-11-02", "Released", "", "", ""],
            &["A-1", "A", "07/03/2019", "Released", "", "", ""],
            &["A-1", "C", "", "In Work", "", "", ""],
        ]);
        let (rows, refused) = map(&t, &by_date, &config(), Unit::Mm).unwrap();
        assert_eq!(
            (refused[0].row, refused[0].column.as_deref()),
            (4, Some("Released"))
        );
        let labels: Vec<&str> = rows[0]
            .history
            .as_ref()
            .unwrap()
            .revisions
            .iter()
            .map(|r| r.label.as_str())
            .collect();
        assert_eq!(labels, ["A", "B"]);
    }

    #[test]
    fn with_none_released_nothing_is_carried_and_the_last_gives_the_values() {
        let t = table(&[
            HEAD,
            &["A-1", "A", "", "In Work", "", "", "a"],
            &["A-1", "B", "", "In Work", "", "", "b"],
        ]);
        let (rows, _) = map(&t, &hist(), &config(), Unit::Mm).unwrap();
        assert_eq!(rows[0].history.as_ref().unwrap().carried, None);
        assert_eq!(rows[0].extra["Note"], "b");
    }

    /// #1446: a constant is every row's value, judged as a mapped one,
    /// and a bad one is refused at its row with no column.
    #[test]
    fn a_constant_is_every_rows_value() {
        let m = mapping(
            json!({"format": 4, "kind": "ryuplm.import", "reader": {"type": "csv"}, "key": "PN",
            "fields": {"number": {"from": "PN"}, "make_buy": {"value": "buy"},
                "properties.length": {"value": "8 mm"}},
            "numbers": "keep"}),
        );
        let t = table(&[&["PN"], &["A-1"], &["A-2"]]);
        let (rows, refusals) = map(&t, &m, &config(), Unit::Mm).unwrap();
        assert_eq!(refusals, vec![]);
        for r in &rows {
            assert_eq!(r.values["make_buy"], "buy");
            assert_eq!(
                r.values["properties.length"], "8 mm",
                "coerced and judged as declared"
            );
        }
        let bad = mapping(
            json!({"format": 4, "kind": "ryuplm.import", "reader": {"type": "csv"}, "key": "PN",
            "fields": {"number": {"from": "PN"}, "make_buy": {"value": "bought"}}, "numbers": "keep"}),
        );
        let (rows, refusals) = map(&t, &bad, &config(), Unit::Mm).unwrap();
        assert!(rows.is_empty());
        let at: Vec<(u64, Option<&str>)> = refusals
            .iter()
            .map(|x| (x.row, x.column.as_deref()))
            .collect();
        assert_eq!(at, [(2, None), (3, None)]);
        assert!(
            refusals[0].message.contains("make_buy \"bought\""),
            "{}",
            refusals[0].message
        );
    }

    /// #1445: with `aml.incomplete: skip` a group with one half, or only a
    /// status or a declaration, is left out of the row with a warning; the
    /// default still refuses the row.
    #[test]
    fn skip_leaves_incomplete_groups_out_with_a_warning() {
        let mut v = json!({"format": 4, "kind": "ryuplm.import", "reader": {"type": "csv"}, "key": "PN",
            "fields": {"number": {"from": "PN"},
                "aml.0.manufacturer": {"from": "Mfr"}, "aml.0.mpn": {"from": "MPN"},
                "aml.0.status": {"from": "Life", "values": {"Production": "active"}},
                "aml.1.manufacturer": {"from": "Mfr 2"}, "aml.1.mpn": {"from": "MPN 2"},
                "aml.1.compliance.rohs.status": {"from": "RoHS 2"}},
            "numbers": "keep", "aml": {"incomplete": "skip"}});
        let t = table(&[
            &["PN", "Mfr", "MPN", "Life", "Mfr 2", "MPN 2", "RoHS 2"],
            &[
                "A-1",
                "Acme",
                "X-1",
                "Production",
                "Brix",
                "Y-1",
                "compliant",
            ],
            &["A-2", "", "X-2", "Production", "Brix", "", ""],
            &["A-3", "", "", "Production", "", "", "compliant"],
            &["A-4", "", "", "", "", "", ""],
        ]);
        let (rows, refusals) = map(&t, &mapping(v.clone()), &config(), Unit::Mm).unwrap();
        assert_eq!(refusals, vec![]);
        assert_eq!(
            rows[0].values["aml"],
            json!([{"manufacturer": "Acme", "mpn": "X-1", "status": "active"},
                {"manufacturer": "Brix", "mpn": "Y-1", "status": "unknown",
                 "compliance": {"rohs": {"status": "compliant"}}}])
        );
        assert!(rows[0].incomplete.is_empty());
        let warned: Vec<Vec<(Value, Value, Value)>> = rows
            .iter()
            .map(|r| {
                r.incomplete
                    .iter()
                    .map(|w| {
                        (
                            w["code"].clone(),
                            w["details"]["group"].clone(),
                            w["details"]["missing"].clone(),
                        )
                    })
                    .collect()
            })
            .collect();
        let w = |g: u64, m: &str| (json!("import_aml_incomplete"), json!(g), json!(m));
        assert_eq!(
            warned,
            vec![
                vec![],
                vec![w(0, "manufacturer"), w(1, "mpn")],
                vec![w(0, "manufacturer and mpn"), w(1, "manufacturer and mpn")],
                vec![],
            ]
        );
        assert!(!rows[1].values.contains_key("aml"));
        assert!(!rows[2].values.contains_key("aml"));
        assert_eq!(rows[1].incomplete[0]["details"]["row"], 3);
        assert_eq!(rows[1].incomplete[0]["details"]["key"], "A-2");
        assert_eq!(rows[1].incomplete[0]["severity"], "warning");
        // Refuse, the default: rows 3 and 4 refused as before.
        v.as_object_mut().unwrap().remove("aml");
        let (rows, refusals) = map(&t, &mapping(v), &config(), Unit::Mm).unwrap();
        assert_eq!(rows.len(), 2);
        let at: Vec<u64> = refusals.iter().map(|x| x.row).collect();
        assert_eq!(at, [3, 3, 4, 4]);
    }
}
