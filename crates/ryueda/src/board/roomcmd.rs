//! `board room add | edit | delete` (ryueda 16.E). A room whose contour
//! doesn't close, or whose parts query uses anything but part terms, is
//! refused by the commit with its fault's code.

use super::file::{Contour, PlacementSide, ROOM_KIND, ROOMS, route_path};
use super::keepcmd::rect;
use super::room::Room;
use super::route::{answer, field, start};
use crate::error::{Code, Error, Result};
use crate::id::Id;
use crate::query::Query;
use crate::session::Session;
use crate::units::Unit;
use crate::write::{Writes, commit, new_id};
use serde_json::{Value, json};

fn invalid(msg: impl Into<String>, param: &str) -> Error {
    Error::new(Code::InvalidParam, msg.into()).with("param", param)
}

/// The keys a room's ask takes: any other is refused, never dropped.
const KEYS: [&str; 6] = ["id", "rect", "contour", "sides", "parts", "strict"];

fn known(a: &Value, i: usize) -> Result<()> {
    if let Some(k) = a
        .as_object()
        .and_then(|o| o.keys().find(|k| !KEYS.contains(&k.as_str())))
    {
        return Err(invalid(
            format!("room {i} has no key {k}: its keys are {}", KEYS.join(", ")),
            k,
        ));
    }
    Ok(())
}

fn contour_of(a: &Value, unit: Unit) -> Result<Option<Contour>> {
    match (field(a, "contour"), field(a, "rect")) {
        (Some(_), Some(_)) => Err(invalid("give --contour or --rect, not both", "contour")),
        (Some(c), None) => super::cmd::contour_from(c, unit).map(Some),
        (None, Some(r)) => rect(r, unit).map(Some),
        (None, None) => Ok(None),
    }
}

/// The sides an ask names: `None` when it doesn't say; `both` (or both
/// named) is the empty list, which holds either side.
fn sides_of(a: &Value) -> Result<Option<Vec<PlacementSide>>> {
    let Some(v) = field(a, "sides") else {
        return Ok(None);
    };
    let words: Vec<&str> = match v {
        Value::String(s) => s.split(',').map(str::trim).collect(),
        Value::Array(l) => l.iter().filter_map(Value::as_str).collect(),
        _ => return Err(invalid("--sides is top, bottom or both", "sides")),
    };
    let mut out = Vec::new();
    for w in words {
        let s = match w {
            "both" => return Ok(Some(Vec::new())),
            "top" => PlacementSide::Top,
            "bottom" => PlacementSide::Bottom,
            x => {
                return Err(invalid(
                    format!("a room's side is top, bottom or both, not {x}"),
                    "sides",
                ));
            }
        };
        if !out.contains(&s) {
            out.push(s);
        }
    }
    // Both sides named is both: the file says it by saying nothing.
    if out.len() == 2 {
        out.clear();
    }
    Ok(Some(out))
}

fn parts_of(a: &Value) -> Result<Option<Query>> {
    let Some(v) = field(a, "parts") else {
        return Ok(None);
    };
    serde_json::from_value(v.clone()).map(Some).map_err(|e| {
        invalid(
            format!("--parts is a query over parts, such as {{\"part\": \"U*\"}}: {e}"),
            "parts",
        )
    })
}

fn strict_of(a: &Value) -> Result<Option<bool>> {
    match field(a, "strict") {
        None => Ok(None),
        Some(Value::Bool(b)) => Ok(Some(*b)),
        Some(_) => Err(invalid("strict is true or false", "strict")),
    }
}

fn shown(id: &Id, rid: &Id, r: &Room) -> Value {
    json!({"id": rid, "reference": format!("{id}:room/{rid}"),
           "room": super::file::value(r, ROOM_KIND)})
}

/// `board.room.add`: one room or several (all or nothing).
pub fn add(
    session: &mut Session,
    board: &str,
    asks: Vec<Value>,
    expected: Option<&str>,
) -> Result<Value> {
    let (id, before) = start(session, board, expected)?;
    let p = session.project();
    let unit = p.manifest.default_unit;
    let b = &p.boards[&id];
    let mut taken: std::collections::BTreeSet<String> =
        b.rooms.keys().map(ToString::to_string).collect();
    let mut w = Writes::default();
    let mut made = Vec::new();
    for (i, a) in asks.iter().enumerate() {
        known(a, i)?;
        let contour = contour_of(a, unit)?
            .ok_or_else(|| invalid(format!("room {i} needs --contour or --rect"), "contour"))?;
        let parts =
            parts_of(a)?.ok_or_else(|| invalid(format!("room {i} needs --parts"), "parts"))?;
        let r = Room {
            contour,
            sides: sides_of(a)?.unwrap_or_default(),
            parts,
            strict: strict_of(a)?.unwrap_or(false),
        };
        let rid = new_id(field(a, "id").and_then(Value::as_str), "room", |s| {
            taken.contains(s)
        })?;
        taken.insert(rid.to_string());
        w.put(route_path(&id, ROOMS, &rid), &r, ROOM_KIND);
        made.push(shown(&id, &rid, &r));
    }
    commit(session, &format!("board {id} room"), w)?;
    let room = (made.len() == 1).then(|| made[0]["id"].clone());
    let mut out = json!({"rooms": made});
    if let Some(r) = room {
        out["room"] = r;
    }
    Ok(answer(session, &id, out, before))
}

/// `board.room.edit`: a room's contour, sides, parts or strictness
/// replaced.
pub fn edit(
    session: &mut Session,
    board: &str,
    room: &str,
    a: &Value,
    expected: Option<&str>,
) -> Result<Value> {
    let (id, before) = start(session, board, expected)?;
    let p = session.project();
    let unit = p.manifest.default_unit;
    let rid = Id::parse(room, "room")?;
    let mut r = p.boards[&id]
        .rooms
        .get(&rid)
        .and_then(|l| l.item.as_ref().ok())
        .cloned()
        .ok_or_else(|| not_found(&id, room))?;
    if let Some(c) = contour_of(a, unit)? {
        r.contour = c;
    }
    if let Some(s) = sides_of(a)? {
        r.sides = s;
    }
    if let Some(q) = parts_of(a)? {
        r.parts = q;
    }
    if let Some(s) = strict_of(a)? {
        r.strict = s;
    }
    let mut w = Writes::default();
    w.put(route_path(&id, ROOMS, &rid), &r, ROOM_KIND);
    commit(session, &format!("board {id} room {rid}"), w)?;
    Ok(answer(
        session,
        &id,
        json!({"room": rid, "rooms": [shown(&id, &rid, &r)]}),
        before,
    ))
}

fn not_found(board: &Id, room: &str) -> Error {
    Error::new(
        Code::BoardRoomNotFound,
        format!("board {board} has no room {room}"),
    )
    .with("room", room)
}

/// `board.room.delete`: rooms by ID, all or nothing; an unknown one is
/// `board_room_not_found`.
pub fn delete(
    session: &mut Session,
    board: &str,
    ids: &[String],
    expected: Option<&str>,
) -> Result<Value> {
    super::route::delete(session, board, ROOMS, "room", ids, expected)
}
