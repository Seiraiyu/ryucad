//! `measure`'s picks (design 1087): a reference, a snap point on one,
//! where two entities meet, or a free point.

use crate::error::{Code, Error, Result};
use serde_json::{Value, json};

/// A point on an entity a pick names.
#[derive(Clone, Debug, PartialEq)]
pub enum Snap {
    /// An arc's, circle's or sphere's centre; a cylinder's axis point.
    Centre,
    /// An edge's middle, by length.
    Mid,
    Start,
    End,
    /// A circle's points at 0°, 90°, 180°, 270° from its own x.
    Quadrant(u8),
    /// A point on the entity: these quantities, projected onto it.
    Point([Value; 3]),
}

impl Snap {
    pub fn name(&self) -> &'static str {
        match self {
            Snap::Centre => "centre",
            Snap::Mid => "mid",
            Snap::Start => "start",
            Snap::End => "end",
            Snap::Quadrant(_) => "quadrant",
            Snap::Point(_) => "point",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Pick {
    Ref(String),
    At {
        reference: String,
        snap: Snap,
    },
    /// Where two entities meet.
    Meet([String; 2]),
    /// A free point in the shown model's frame, as quantities.
    Free([Value; 3]),
}

fn bad(why: impl Into<String>, v: &Value) -> Error {
    Error::new(Code::InvalidParam, why).with("pick", v)
}

impl Pick {
    pub fn parse(v: &Value) -> Result<Pick> {
        if let Some(r) = v.as_str() {
            return Ok(Pick::Ref(r.to_owned()));
        }
        let triple = |p: &Value| -> Result<[Value; 3]> {
            let a = p
                .as_array()
                .filter(|a| a.len() == 3)
                .ok_or_else(|| bad("a point is three quantities", v))?;
            Ok([a[0].clone(), a[1].clone(), a[2].clone()])
        };
        if let Some(m) = v.get("intersection") {
            let pair = m
                .as_array()
                .filter(|a| a.len() == 2)
                .and_then(|a| Some([a[0].as_str()?.to_owned(), a[1].as_str()?.to_owned()]))
                .ok_or_else(|| bad("intersection is two references", v))?;
            return Ok(Pick::Meet(pair));
        }
        if let Some(r) = v.get("ref").and_then(Value::as_str) {
            let snap = match v.get("at").and_then(Value::as_str) {
                None => return Ok(Pick::Ref(r.to_owned())),
                Some("centre") => Snap::Centre,
                Some("mid") => Snap::Mid,
                Some("start") => Snap::Start,
                Some("end") => Snap::End,
                Some("quadrant") => Snap::Quadrant(
                    v["n"]
                        .as_u64()
                        .filter(|n| *n < 4)
                        .ok_or_else(|| bad("a quadrant's n is 0 to 3", v))?
                        as u8,
                ),
                Some("point") => Snap::Point(triple(&v["point"])?),
                Some(other) => {
                    return Err(bad(
                        format!(
                            "unknown snap {other:?}: centre, mid, start, end, quadrant or point"
                        ),
                        v,
                    ));
                }
            };
            return Ok(Pick::At {
                reference: r.to_owned(),
                snap,
            });
        }
        if let Some(p) = v.get("point") {
            return Ok(Pick::Free(triple(p)?));
        }
        Err(bad(
            "a pick is a reference, {ref, at}, {intersection: [a, b]} or {point: [x, y, z]}",
            v,
        ))
    }

    pub fn to_json(&self) -> Value {
        match self {
            Pick::Ref(r) => json!(r),
            Pick::At {
                reference,
                snap: Snap::Quadrant(n),
            } => {
                json!({"ref": reference, "at": "quadrant", "n": n})
            }
            Pick::At {
                reference,
                snap: Snap::Point(p),
            } => {
                json!({"ref": reference, "at": "point", "point": p})
            }
            Pick::At { reference, snap } => json!({"ref": reference, "at": snap.name()}),
            Pick::Meet([a, b]) => json!({"intersection": [a, b]}),
            Pick::Free(p) => json!({"point": p}),
        }
    }

    /// The reference it names, if one.
    pub fn reference(&self) -> Option<&str> {
        match self {
            Pick::Ref(r) | Pick::At { reference: r, .. } => Some(r),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picks_read_and_write_as_the_protocol_has_them() {
        for v in [
            json!("p/b/0123"),
            json!({"ref": "p/b/1", "at": "centre"}),
            json!({"ref": "p/b/1", "at": "mid"}),
            json!({"ref": "p/b/1", "at": "quadrant", "n": 2}),
            json!({"ref": "p/b/1", "at": "point", "point": ["1 mm", 0, 0]}),
            json!({"intersection": ["p/b/1", "p/b/2"]}),
            json!({"point": ["10 mm", "0", 0]}),
        ] {
            assert_eq!(Pick::parse(&v).unwrap().to_json(), v, "{v}");
        }
        assert_eq!(
            Pick::parse(&json!({"ref": "p/b/1"})).unwrap(),
            Pick::Ref("p/b/1".into())
        );
        for bad in [
            json!(3),
            json!({"ref": "p/b/1", "at": "corner"}),
            json!({"ref": "p/b/1", "at": "quadrant", "n": 4}),
            json!({"intersection": ["p/b/1"]}),
            json!({"point": [1, 2]}),
        ] {
            assert_eq!(
                Pick::parse(&bad).unwrap_err().code,
                Code::InvalidParam,
                "{bad}"
            );
        }
    }
}
