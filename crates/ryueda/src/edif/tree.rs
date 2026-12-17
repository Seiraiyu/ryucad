//! A small view over an EDIF file's s-expressions: keywords compared
//! case-free (EDIF's are), names with their renames, the distance unit
//! and points.

use crate::error::Result;
use crate::kicad::sexpr::{Dialect, Pos, Sexpr, unreadable_in};

/// A fault at `pos`: `import_unreadable`, reason `edif`.
pub fn bad(pos: Pos, message: impl Into<String>) -> crate::error::Error {
    unreadable_in(Dialect::Edif, pos, message)
}

/// A list's head, lower-cased: EDIF's keywords are case-free.
pub fn head(s: &Sexpr) -> Option<String> {
    s.head().map(str::to_ascii_lowercase)
}

/// Whether `s` is a list headed `kw` (lower case).
pub fn is(s: &Sexpr, kw: &str) -> bool {
    s.head().is_some_and(|h| h.eq_ignore_ascii_case(kw))
}

/// Every item of `s` that is a list headed `kw`.
pub fn children<'a>(s: &'a Sexpr, kw: &'a str) -> impl Iterator<Item = &'a Sexpr> {
    s.items().iter().filter(move |c| is(c, kw))
}

/// The first item of `s` headed `kw`.
pub fn first<'a>(s: &'a Sexpr, kw: &str) -> Option<&'a Sexpr> {
    s.items().iter().find(|c| is(c, kw))
}

/// The first string anywhere in `s`, depth first (a property's value:
/// `(string "x")` or `(string (stringDisplay "x" …))`).
pub fn first_string(s: &Sexpr) -> Option<&str> {
    match s {
        Sexpr::Str(t, _) => Some(t),
        Sexpr::Atom(..) => None,
        Sexpr::List(items, _) => items.iter().skip(1).find_map(first_string),
    }
}

/// An EDIF name: its identifier (the key) and its display string (a
/// `rename`'s string, else the identifier without a leading `&`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Name {
    pub id: String,
    pub text: String,
}

fn bare(id: &str) -> String {
    id.strip_prefix('&').unwrap_or(id).to_owned()
}

/// `nameDef ::= id | (name id display*) | (rename id-or-(name …) "string")`.
pub fn name(s: &Sexpr) -> Result<Name> {
    match s {
        Sexpr::Atom(id, _) => Ok(Name {
            id: id.clone(),
            text: bare(id),
        }),
        Sexpr::List(..) if is(s, "name") => {
            let id = s
                .items()
                .first()
                .and_then(|i| match i {
                    Sexpr::Atom(t, _) => Some(t.clone()),
                    _ => None,
                })
                .ok_or_else(|| bad(s.pos(), "a name with no identifier"))?;
            Ok(Name {
                text: bare(&id),
                id,
            })
        }
        Sexpr::List(..) if is(s, "rename") => {
            let inner = s
                .items()
                .first()
                .ok_or_else(|| bad(s.pos(), "a rename with nothing to rename"))?;
            let id = name(inner)?.id;
            let text = s
                .items()
                .get(1)
                .and_then(first_string_or_self)
                .map(str::to_owned)
                .unwrap_or_else(|| bare(&id));
            Ok(Name { id, text })
        }
        // `(array nameDef size…)`: a bus port's name is its name.
        Sexpr::List(..) if is(s, "array") => name(
            s.items()
                .first()
                .ok_or_else(|| bad(s.pos(), "an array with no name"))?,
        ),
        _ => Err(bad(s.pos(), "not a name")),
    }
}

/// An array port's members (`(array nameDef size)`, one dimension;
/// ryueda 22.C, #1535): each its ID `<id>[<i>]`, which no EDIF identifier
/// can take, and its text from the rename's range (`D[7:0]`, `D[0:7]`)
/// where the range has `size` members, else `<text>[<i>]`. `None` for a
/// scalar; an array of no members or more than 1,024 is refused.
pub fn array_members(s: &Sexpr) -> Result<Option<Vec<Name>>> {
    if !is(s, "array") {
        return Ok(None);
    }
    let base = name(s)?;
    let size = s
        .items()
        .get(1)
        .map(int)
        .transpose()?
        .ok_or_else(|| bad(s.pos(), "an array with no size"))?;
    if !(1..=1024).contains(&size) {
        return Err(bad(s.pos(), format!("an array of {size} members")));
    }
    let range = base.text.rsplit_once('[').and_then(|(stem, r)| {
        let (a, b) = r.strip_suffix(']')?.split_once(':')?;
        Some((
            stem.to_owned(),
            a.trim().parse::<i64>().ok()?,
            b.trim().parse::<i64>().ok()?,
        ))
    });
    Ok(Some(
        (0..size)
            .map(|i| {
                let text = match &range {
                    Some((stem, a, b)) if (a - b).abs() + 1 == size => {
                        let at = if a <= b { a + i } else { a - i };
                        format!("{stem}[{at}]")
                    }
                    _ => format!("{}[{i}]", base.text),
                };
                Name {
                    id: format!("{}[{i}]", base.id),
                    text,
                }
            })
            .collect(),
    ))
}

fn first_string_or_self(s: &Sexpr) -> Option<&str> {
    match s {
        Sexpr::Str(t, _) => Some(t),
        _ => first_string(s),
    }
}

/// The name an item gives itself: its first item after the head.
pub fn own_name(s: &Sexpr) -> Result<Name> {
    name(
        s.items()
            .first()
            .ok_or_else(|| bad(s.pos(), "a form with no name"))?,
    )
}

/// An EDIF integer.
pub fn int(s: &Sexpr) -> Result<i64> {
    s.text()
        .and_then(|t| t.parse::<i64>().ok())
        .ok_or_else(|| bad(s.pos(), "not an integer"))
}

/// `(e m x)`, or a plain integer, as `(m, x)`: m × 10^x.
fn scaled(s: &Sexpr) -> Result<(i128, i32)> {
    if is(s, "e") {
        let i = s.items();
        let (m, x) = (
            i.first()
                .ok_or_else(|| bad(s.pos(), "an e with no mantissa"))?,
            i.get(1)
                .ok_or_else(|| bad(s.pos(), "an e with no exponent"))?,
        );
        let x = int(x)?;
        if !(-40..=40).contains(&x) {
            return Err(bad(s.pos(), "a scale's exponent past 10^±40"));
        }
        return Ok((i128::from(int(m)?), x as i32));
    }
    Ok((i128::from(int(s)?), 0))
}

/// Capture's unit when a file names none: 10 mil.
pub const CAPTURE_UNIT_NM: i64 = 254_000;

/// The distance unit in nanometres: `(numberDefinition (scale 1 (e 254
/// -6) (unit DISTANCE)))` gives 254,000 nm a unit; none gives Capture's
/// 10 mil. A scale that isn't a whole number of nanometres, or is more
/// than a metre, is refused (reason `scale`).
pub fn unit_nm(technology: Option<&Sexpr>) -> Result<i64> {
    let Some(t) = technology else {
        return Ok(CAPTURE_UNIT_NM);
    };
    let scale = first(t, "numberDefinition")
        .into_iter()
        .flat_map(|n| children(n, "scale"))
        .find(|s| {
            first(s, "unit")
                .and_then(|u| u.items().first())
                .and_then(Sexpr::text)
                .is_some_and(|u| u.eq_ignore_ascii_case("DISTANCE"))
        });
    let Some(s) = scale else {
        return Ok(CAPTURE_UNIT_NM);
    };
    let refuse = |m: &str| bad(s.pos(), m).with("reason", "scale");
    let i = s.items();
    let (a, ax) = scaled(
        i.first()
            .ok_or_else(|| refuse("a scale with no EDIF value"))?,
    )?;
    let (m, x) = scaled(i.get(1).ok_or_else(|| refuse("a scale with no SI value"))?)?;
    // nm per unit = m·10^(x+9) / (a·10^ax).
    let p = x + 9 - ax;
    if a <= 0 || m <= 0 || !(-30..=30).contains(&p) {
        return Err(refuse("a scale ryueda can't read"));
    }
    // Checked: a mantissa of i64::MAX times 10^30 is past i128.
    let ten = |k: i32| 10i128.checked_pow(k.unsigned_abs());
    let (num, den) = if p >= 0 {
        (ten(p).and_then(|t| m.checked_mul(t)), Some(a))
    } else {
        (Some(m), ten(p).and_then(|t| a.checked_mul(t)))
    };
    let (Some(num), Some(den)) = (num, den) else {
        return Err(refuse("a scale ryueda can't read"));
    };
    if num % den != 0 {
        return Err(refuse("a unit that isn't a whole number of nanometres"));
    }
    let nm = num / den;
    if !(1..=1_000_000_000).contains(&nm) {
        return Err(refuse("a unit of more than a metre"));
    }
    Ok(nm as i64)
}

/// The largest coordinate taken: 2^40 nm.
const LIMIT: i64 = 1 << 40;

/// `(pt x y)` in nanometres, y up as EDIF has it.
pub fn pt(s: &Sexpr, unit: i64) -> Result<[i64; 2]> {
    if !is(s, "pt") {
        return Err(bad(s.pos(), "not a point"));
    }
    let i = s.items();
    let c = |k: usize| -> Result<i64> {
        let v = int(i
            .get(k)
            .ok_or_else(|| bad(s.pos(), "a point short of a coordinate"))?)?;
        v.checked_mul(unit)
            .filter(|v| v.unsigned_abs() <= LIMIT as u64)
            .ok_or_else(|| bad(s.pos(), "a point past 2^40 nm"))
    };
    Ok([c(0)?, c(1)?])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::kicad::sexpr::parse_with;

    fn sx(t: &str) -> Sexpr {
        parse_with(t, Dialect::Edif).unwrap()
    }

    #[test]
    fn a_scale_too_large_for_i128_is_refused_not_overflowed() {
        for t in [
            "(technology (numberDefinition (scale 1 (e 9223372036854775807 21) (unit DISTANCE))))",
            "(technology (numberDefinition (scale (e 9223372036854775807 30) (e 1 -9) (unit DISTANCE))))",
        ] {
            let e = unit_nm(Some(&sx(t))).unwrap_err();
            assert_eq!(e.details["reason"], "scale", "{t}: {e:?}");
        }
    }

    #[test]
    fn an_array_ports_members_take_the_renames_range() {
        let m = array_members(&sx(r#"(array (rename D "D[7:0]") 8)"#))
            .unwrap()
            .unwrap();
        assert_eq!(m.len(), 8);
        assert_eq!((m[0].id.as_str(), m[0].text.as_str()), ("D[0]", "D[7]"));
        assert_eq!((m[7].id.as_str(), m[7].text.as_str()), ("D[7]", "D[0]"));
        let up = array_members(&sx(r#"(array (rename D "D[0:7]") 8)"#))
            .unwrap()
            .unwrap();
        assert_eq!(up[3].text, "D[3]");
        let plain = array_members(&sx("(array A 3)")).unwrap().unwrap();
        assert_eq!(
            plain.iter().map(|n| n.text.as_str()).collect::<Vec<_>>(),
            ["A[0]", "A[1]", "A[2]"]
        );
        // A range that doesn't match the size: members by index.
        let odd = array_members(&sx(r#"(array (rename Q "Q[0:3]") 2)"#))
            .unwrap()
            .unwrap();
        assert_eq!(odd[1].text, "Q[0:3][1]");
        assert!(array_members(&sx("(rename A \"A\")")).unwrap().is_none());
        assert!(array_members(&sx("(array A 0)")).is_err());
        assert!(array_members(&sx("(array A 100000)")).is_err());
    }

    #[test]
    fn a_point_at_i64_min_is_refused_not_overflowed() {
        let e = pt(&sx("(pt -9223372036854775808 0)"), 1).unwrap_err();
        assert!(e.message.contains("2^40"), "{e:?}");
    }

    #[test]
    fn names_take_their_rename_and_units_their_scale() {
        let n = name(&sx("(rename VIN \"Vin\")")).unwrap();
        assert_eq!((n.id.as_str(), n.text.as_str()), ("VIN", "Vin"));
        let n = name(&sx(
            "(rename (name BUTTONOUT (display ALIAS)) \"ButtonOut\")",
        ))
        .unwrap();
        assert_eq!((n.id.as_str(), n.text.as_str()), ("BUTTONOUT", "ButtonOut"));
        let n = name(&sx("(name BUZZER_IN (display ALIAS (origin (pt 1 2))))")).unwrap();
        assert_eq!(name(&sx("(array BUNDLE 512)")).unwrap().id, "BUNDLE");
        assert_eq!(n.text, "BUZZER_IN");
        let port = sx("(port &2 (designator \"2\"))");
        let n = own_name(&port).unwrap();
        assert_eq!((n.id.as_str(), n.text.as_str()), ("&2", "2"));
        let t = sx(
            "(technology (numberDefinition (scale 1 (e 254 -6) (unit DISTANCE)) (gridMap 1 1)))",
        );
        assert_eq!(unit_nm(Some(&t)).unwrap(), 254_000);
        let t = sx("(TECHNOLOGY (NUMBERDEFINITION (SCALE 100 (E 254 -4) (UNIT distance))))");
        assert_eq!(unit_nm(Some(&t)).unwrap(), 254_000);
        assert_eq!(unit_nm(None).unwrap(), CAPTURE_UNIT_NM);
        for bad in [
            "(technology (numberDefinition (scale 3 (e 1 -6) (unit DISTANCE))))",
            "(technology (numberDefinition (scale 1 (e 2 0) (unit DISTANCE))))",
        ] {
            let e = unit_nm(Some(&sx(bad))).unwrap_err();
            assert_eq!(e.details["reason"], "scale", "{bad}");
        }
        assert_eq!(
            pt(&sx("(pt 400 -30)"), 254_000).unwrap(),
            [101_600_000, -7_620_000]
        );
        assert!(pt(&sx("(pt 99999999999 0)"), 254_000).is_err());
        assert_eq!(
            first_string(&sx("(string (stringDisplay \"10K\" (display PARTVALUE)))")),
            Some("10K")
        );
    }
}
