//! Pin tables (#1593): number, name, electrical type, and optional group,
//! side and unit, as JSON (a list, or `{"pins": [...]}`) or CSV with a
//! header row, read into the pin specs a box is drawn from. The agent
//! writes them from a datasheet; ryueda draws them deterministically.

use crate::error::{Code, Error, Result};
use crate::symbol::{Alternate, PinType, Side};
use crate::template::PinSpec;

fn invalid(i: usize, field: &str, line: Option<usize>, message: String) -> Error {
    let e =
        Error::new(Code::SymbolPinsInvalid, message).with("pointer", format!("/pins/{i}/{field}"));
    match line {
        Some(l) => e.with("line", l as u64),
        None => e,
    }
}

/// A pin type from its name or a usual short spelling.
pub fn pin_type(text: &str) -> Option<PinType> {
    Some(
        match text
            .trim()
            .to_ascii_lowercase()
            .replace(['-', ' '], "_")
            .as_str()
        {
            "input" | "in" | "i" => PinType::Input,
            "output" | "out" | "o" => PinType::Output,
            "bidirectional" | "bidir" | "io" | "inout" | "i/o" => PinType::Bidirectional,
            "tri_state" | "tristate" => PinType::TriState,
            "passive" | "pas" => PinType::Passive,
            "free" => PinType::Free,
            "unspecified" => PinType::Unspecified,
            "power_in" | "pwr_in" | "pwr" | "power" => PinType::PowerIn,
            "power_out" | "pwr_out" => PinType::PowerOut,
            "open_collector" | "oc" | "open_drain" | "od" => PinType::OpenCollector,
            "open_emitter" | "oe" => PinType::OpenEmitter,
            "no_connect" | "nc" => PinType::NoConnect,
            _ => return None,
        },
    )
}

fn side(text: &str) -> Option<Side> {
    Some(match text.trim().to_ascii_lowercase().as_str() {
        "left" | "l" => Side::Left,
        "right" | "r" => Side::Right,
        "up" | "top" | "t" => Side::Up,
        "down" | "bottom" | "b" => Side::Down,
        _ => return None,
    })
}

/// Reads a pin table, JSON or CSV, refusing the first cell that doesn't
/// read (`symbol_pins_invalid`, `pointer`; a CSV's `line` too) and a pin
/// number given twice.
pub fn read(text: &str) -> Result<Vec<PinSpec>> {
    let t = text.trim_start_matches('\u{feff}').trim();
    let rows = if t.starts_with('[') || t.starts_with('{') {
        json(t)?
    } else {
        csv(t)?
    };
    if rows.is_empty() {
        return Err(
            Error::new(Code::SymbolPinsInvalid, "a pin table holds no pins")
                .with("pointer", "/pins"),
        );
    }
    let mut seen = std::collections::BTreeMap::new();
    for (i, (p, line)) in rows.iter().enumerate() {
        if let Some(first) = seen.insert(p.number.clone(), i) {
            return Err(invalid(
                i,
                "number",
                *line,
                format!("pin {} is given twice (rows {first} and {i})", p.number),
            ));
        }
    }
    Ok(rows.into_iter().map(|(p, _)| p).collect())
}

/// A JSON row, typed loosely so a type's short spelling reads.
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Row {
    number: serde_json::Value,
    #[serde(default)]
    name: String,
    #[serde(rename = "type")]
    ty: String,
    #[serde(default)]
    group: Option<String>,
    #[serde(default)]
    side: Option<String>,
    #[serde(default)]
    unit: Option<u32>,
    #[serde(default)]
    alternates: Vec<Alternate>,
}

type Read = (PinSpec, Option<usize>);

fn json(t: &str) -> Result<Vec<Read>> {
    let v: serde_json::Value = serde_json::from_str(t).map_err(|e| {
        Error::new(
            Code::SymbolPinsInvalid,
            format!("the pin table isn't JSON: {e}"),
        )
        .with("pointer", "")
    })?;
    let list = match v {
        serde_json::Value::Array(a) => a,
        serde_json::Value::Object(mut o) => match o.remove("pins") {
            Some(serde_json::Value::Array(a)) => a,
            _ => {
                return Err(Error::new(
                    Code::SymbolPinsInvalid,
                    "a pin table object holds a pins list",
                )
                .with("pointer", "/pins"));
            }
        },
        _ => {
            return Err(
                Error::new(Code::SymbolPinsInvalid, "a pin table is a list of pins")
                    .with("pointer", ""),
            );
        }
    };
    list.into_iter()
        .enumerate()
        .map(|(i, v)| {
            let r: Row = serde_json::from_value(v)
                .map_err(|e| invalid(i, "", None, format!("pin {i}: {e}")))?;
            let number = match r.number {
                serde_json::Value::String(s) => s,
                serde_json::Value::Number(n) => n.to_string(),
                _ => {
                    return Err(invalid(
                        i,
                        "number",
                        None,
                        format!("pin {i}'s number is text or a number"),
                    ));
                }
            };
            spec(
                i,
                None,
                Cells {
                    number: &number,
                    name: &r.name,
                    ty: &r.ty,
                    group: r.group.as_deref(),
                    side: r.side.as_deref(),
                    unit: r.unit,
                },
                r.alternates,
            )
        })
        .collect()
}

/// One row's cells, as written.
struct Cells<'a> {
    number: &'a str,
    name: &'a str,
    ty: &'a str,
    group: Option<&'a str>,
    side: Option<&'a str>,
    unit: Option<u32>,
}

fn spec(i: usize, line: Option<usize>, c: Cells, alternates: Vec<Alternate>) -> Result<Read> {
    let number = c.number.trim();
    if !crate::symbol::pin_number_ok(number) {
        return Err(invalid(
            i,
            "number",
            line,
            format!("pin number {number:?} is empty, has white space or /, or is longer than 32"),
        ));
    }
    let ty = pin_type(c.ty).ok_or_else(|| {
        invalid(
            i,
            "type",
            line,
            format!(
                "{:?} isn't a pin type (input, output, bidirectional, tri_state, passive, power_in, power_out, open_collector, open_emitter, no_connect, free, unspecified)",
                c.ty
            ),
        )
    })?;
    let side = match c.side.map(str::trim).filter(|s| !s.is_empty()) {
        None => None,
        Some(s) => Some(side(s).ok_or_else(|| {
            invalid(
                i,
                "side",
                line,
                format!("{s:?} isn't a side (left, right, up, down)"),
            )
        })?),
    };
    if c.unit == Some(0) {
        return Err(invalid(i, "unit", line, "units count from 1".into()));
    }
    Ok((
        PinSpec {
            number: number.to_owned(),
            name: c.name.trim().to_owned(),
            ty,
            unit: c.unit,
            side,
            group: c
                .group
                .map(str::trim)
                .filter(|g| !g.is_empty())
                .map(str::to_owned),
            alternates,
        },
        line,
    ))
}

const COLUMNS: [&str; 6] = ["number", "name", "type", "group", "side", "unit"];

/// CSV with a header naming its columns (`number`, `name`, `type`;
/// `group`, `side`, `unit` optional); fields may be quoted.
fn csv(t: &str) -> Result<Vec<Read>> {
    let mut lines = t.lines().enumerate().filter(|(_, l)| !l.trim().is_empty());
    let Some((_, header)) = lines.next() else {
        return Ok(Vec::new());
    };
    let cols: Vec<String> = fields(header)
        .into_iter()
        .map(|c| c.trim().to_ascii_lowercase())
        .collect();
    if let Some(c) = cols.iter().find(|c| !COLUMNS.contains(&c.as_str())) {
        return Err(Error::new(
            Code::SymbolPinsInvalid,
            format!("column {c:?} isn't number, name, type, group, side or unit"),
        )
        .with("pointer", "/pins")
        .with("line", 1u64));
    }
    let at = |name: &str| cols.iter().position(|c| c == name);
    let mut out = Vec::new();
    for (i, (n, line)) in lines.enumerate() {
        let f = fields(line);
        let get = |name: &str| at(name).and_then(|k| f.get(k)).map(String::as_str);
        let ln = Some(n + 1);
        let number = get("number")
            .ok_or_else(|| invalid(i, "number", ln, "a pin table has a number column".into()))?;
        let ty = get("type")
            .ok_or_else(|| invalid(i, "type", ln, "a pin table has a type column".into()))?;
        let unit =
            match get("unit").map(str::trim).filter(|s| !s.is_empty()) {
                None => None,
                Some(u) => Some(u.parse::<u32>().map_err(|_| {
                    invalid(i, "unit", ln, format!("unit {u:?} isn't a whole number"))
                })?),
            };
        out.push(spec(
            i,
            ln,
            Cells {
                number,
                name: get("name").unwrap_or(""),
                ty,
                group: get("group"),
                side: get("side"),
                unit,
            },
            Vec::new(),
        )?);
    }
    Ok(out)
}

/// One CSV line's fields: commas split them, double quotes hold commas,
/// `""` is a quote.
fn fields(line: &str) -> Vec<String> {
    let (mut out, mut cur, mut quoted) = (Vec::new(), String::new(), false);
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        match (c, quoted) {
            ('"', true) if chars.peek() == Some(&'"') => {
                cur.push('"');
                chars.next();
            }
            ('"', _) => quoted = !quoted,
            (',', false) => out.push(std::mem::take(&mut cur)),
            (c, _) => cur.push(c),
        }
    }
    out.push(cur);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn csv_and_json_read_alike() {
        let csv = "number,name,type,group,side,unit\n1,VDD,power_in,,,\n2,PA0,io,gpio,left,\n3,GND,pwr,,,\n";
        let json = r#"[{"number":"1","name":"VDD","type":"power_in"},
            {"number":2,"name":"PA0","type":"bidirectional","group":"gpio","side":"left"},
            {"number":"3","name":"GND","type":"power_in"}]"#;
        let a = read(csv).unwrap();
        assert_eq!(a, read(json).unwrap());
        assert_eq!(a[1].ty, PinType::Bidirectional);
        assert_eq!(a[1].side, Some(Side::Left));
        assert_eq!(a[1].group.as_deref(), Some("gpio"));
        // A wrapping object reads too, and quoted CSV fields hold commas.
        assert_eq!(read(&format!("{{\"pins\": {json}}}")).unwrap(), a);
        let q = read("number,name,type\n1,\"A,B\",in\n").unwrap();
        assert_eq!(q[0].name, "A,B");
    }

    #[test]
    fn refusals_point_at_the_cell() {
        let e = read("number,name,type\n1,A,in\n1,B,out\n").unwrap_err();
        assert_eq!(
            (
                e.code,
                e.details["pointer"].as_str(),
                e.details["line"].as_u64()
            ),
            (Code::SymbolPinsInvalid, Some("/pins/1/number"), Some(3))
        );
        let e = read("number,name,type\n1,A,sideways\n").unwrap_err();
        assert_eq!(e.details["pointer"], "/pins/0/type");
        let e = read(r#"[{"number":"1","type":"in","colour":"red"}]"#).unwrap_err();
        assert_eq!(e.code, Code::SymbolPinsInvalid);
        let e = read("name,type\nA,in\n").unwrap_err();
        assert_eq!(e.details["pointer"], "/pins/0/number");
        let e = read("number,type,colour\n1,in,red\n").unwrap_err();
        assert_eq!(e.details["line"], 1);
        let e = read("number,type,side\n1,in,inward\n").unwrap_err();
        assert_eq!(e.details["pointer"], "/pins/0/side");
        assert_eq!(
            read("number,name,type\n").unwrap_err().code,
            Code::SymbolPinsInvalid
        );
    }
}
