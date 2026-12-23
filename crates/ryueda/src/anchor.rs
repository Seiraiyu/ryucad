//! Thread anchors (design 667): a reference path with its design,
//! `<design>:<block>/<object>` or a sheet `<design>:<block>/sheet:<id>`,
//! as the hosted review service pins a comment thread, and whether it
//! stands in a project: the sheet and box that draw it, or what took it
//! away. Read-only.
//!
//! A board anchor (design 1220) is `board/<board>:<owner>`, the owner as
//! `board scene` names it after the board's ID (`U1`, `U1/3`,
//! `track/<id>`, `outline`): it stands when the board draws it.

use crate::error::{Code, Error, Result};
use crate::project::Project;
use serde_json::{Value, json};

/// `anchor` as its design and its reference path, or `invalid_param`
/// (`param: "ref"`).
pub fn split(anchor: &str) -> Result<(&str, &str)> {
    match anchor.split_once(':') {
        Some((d, rest)) if !d.is_empty() && !d.contains('/') && rest.contains('/') => Ok((d, rest)),
        _ => Err(Error::new(
            Code::InvalidParam,
            format!("{anchor} isn't a thread anchor: <design>:<block>/<object>"),
        )
        .with("param", "ref")
        .with("ref", anchor)),
    }
}

/// A board anchor's board and owner, `None` for any other anchor, or
/// `invalid_param` (`param: "ref"`) for one that starts `board/` and
/// isn't `board/<board>:<owner>` (a net, `net:<name>`, is no owner).
pub fn board_split(anchor: &str) -> Result<Option<(&str, &str)>> {
    let Some(rest) = anchor.strip_prefix("board/") else {
        return Ok(None);
    };
    match rest.split_once(':') {
        Some((b, o))
            if !b.is_empty() && !b.contains('/') && !o.is_empty() && !o.starts_with("net:") =>
        {
            Ok(Some((b, o)))
        }
        _ => Err(Error::new(
            Code::InvalidParam,
            format!("{anchor} isn't a board anchor: board/<board>:<owner>"),
        )
        .with("param", "ref")
        .with("ref", anchor)),
    }
}

/// Each board's scene owners as one `resolve` call builds them: `None`
/// for a board the project hasn't.
type Boards = std::collections::BTreeMap<String, Option<Vec<crate::board::scene::Owner>>>;

/// Where a board anchor stands in `p`: `{ref, stands: true, kind, board,
/// side, layers, box}` (the box over what its owner, or the owners under
/// it, draw, in the board's frame, as `board scene` boxes them),
/// `{ref, stands: false, removed_in: "board"}` when `p` has no such
/// board, else `{ref, stands: false, gone: true}`. A board that doesn't
/// build (its design doesn't flatten) is the call's error.
fn stand_board(
    p: &Project,
    anchor: &str,
    board: &str,
    owner: &str,
    seen: &mut Boards,
) -> Result<Value> {
    if !seen.contains_key(board) {
        let found = crate::id::Id::parse(board, "board")
            .ok()
            .and_then(|id| p.boards.get(&id));
        let owners = match found {
            None => None,
            Some(b) => {
                let shapes = crate::board::shapes::build(p, b)?;
                Some(crate::board::scene::owners(
                    &shapes,
                    &mut Default::default(),
                ))
            }
        };
        seen.insert(board.to_owned(), owners);
    }
    let Some(owners) = &seen[board] else {
        return Ok(json!({"ref": anchor, "stands": false, "removed_in": "board"}));
    };
    let reference = format!("{board}:{owner}");
    let Some(at) = crate::board::scene::locate(owners, &reference) else {
        return Ok(json!({"ref": anchor, "stands": false, "gone": true}));
    };
    // The layers of what `locate` boxed: the owner itself, else those
    // under it.
    let under = format!("{reference}/");
    let exact = owners.iter().any(|o| o.reference == reference);
    let layers: std::collections::BTreeSet<&str> = owners
        .iter()
        .filter(|o| {
            if exact {
                o.reference == reference
            } else {
                o.reference.starts_with(&under)
            }
        })
        .flat_map(|o| o.layers.keys().map(String::as_str))
        .collect();
    Ok(json!({
        "ref": anchor,
        "stands": true,
        "kind": crate::board::scene::kind_of(&reference),
        "board": board,
        "side": at.side,
        "layers": layers,
        "box": [[at.bbox[0], at.bbox[1]], [at.bbox[2], at.bbox[3]]],
    }))
}

/// Where `anchor` stands in `p`: `{ref, stands: true, kind, block,
/// sheet, box}` (the first sheet in canvas order drawing it, its box in
/// `scene`'s frame, the box `scene` gives its owner; both null when it is
/// drawn on no sheet), `{ref, stands: false, removed_in: "design" |
/// "block"}` when its design is gone or no longer places its block, else
/// `{ref, stands: false, gone: true}`.
pub fn stand(p: &Project, anchor: &str) -> Result<Value> {
    let (design, rest) = split(anchor)?;
    let missing = |why: Value| {
        let mut v = json!({"ref": anchor, "stands": false});
        if let (Some(o), Value::Object(w)) = (v.as_object_mut(), why) {
            o.extend(w);
        }
        v
    };
    if !p.conn.designs.keys().any(|k| k.as_str() == design) {
        return Ok(missing(json!({"removed_in": "design"})));
    }
    let block = rest.split_once('/').map_or(rest, |(b, _)| b);
    let placed = crate::schemcmd::blocks(p, Some(design), None)?;
    let Some(b) = placed.iter().find(|b| b.id.as_str() == block) else {
        return Ok(missing(json!({"removed_in": "block"})));
    };
    if let Some(sheet) = rest.strip_prefix(&format!("{block}/sheet:")) {
        let laid = crate::schem::lay(p, b, None, &[], ryusch::input::Relayout::None)?;
        return Ok(match laid.outcome.layout.sheets.get(sheet) {
            Some(_) => json!({"ref": anchor, "stands": true, "kind": "sheet", "block": block,
                              "sheet": sheet, "box": null}),
            None => missing(json!({"gone": true})),
        });
    }
    let rest = &crate::refs::canonical(p, rest);
    let r = match crate::refs::resolve(p, rest) {
        Ok(r) => r,
        Err(e) if e.code == Code::RefUnresolved => return Ok(missing(json!({"gone": true}))),
        Err(e) => return Err(e),
    };
    let stands = |sheet: Value, boxed: Value| {
        json!({"ref": anchor, "stands": true, "kind": r.kind, "block": r.block,
               "sheet": sheet, "box": boxed})
    };
    match crate::scene::locate(p, &r, rest, &crate::view::View::default()) {
        // `locate` boxes what the sheet paints, in the sheet's own frame,
        // as `scene` boxes its owners: no shift.
        Ok(f) => {
            let (a, z) = (f.boxed.min, f.boxed.max);
            Ok(stands(
                json!(f.shown.sheet),
                json!([[a[0], a[1]], [z[0], z[1]]]),
            ))
        }
        Err(e) if e.details.get("reason").and_then(Value::as_str) == Some("not_drawn") => {
            Ok(stands(Value::Null, Value::Null))
        }
        Err(e) => Err(e),
    }
}

/// `resolve`: each of `anchors` as [`stand`] answers it, in order;
/// the first malformed one refuses the whole call.
///
/// With `any` (ryueda 15.D, `resolve --any`), text that isn't an anchor
/// but names something in a form ryueda prints (`R1`, `pico:c17/2`,
/// `mitayi/V_EN`, `rail/v3v3`) is answered `{ref, stands: true,
/// canonical, kind}`, its canonical form as [`crate::refs::any`] reads
/// it; anchors answer as they always did, and without `any` such text is
/// refused as before (the review service relies on it).
/// Whether `c` is a flattened net's ID, `<design>:<net>`, as the
/// netlist and ERC name it.
fn flattened_net(p: &Project, c: &str) -> bool {
    let Some((d, _)) = c.split_once(':') else {
        return false;
    };
    p.conn
        .designs
        .keys()
        .find(|k| k.as_str() == d)
        .is_some_and(|d| {
            crate::netlist::flattened(p, d).is_ok_and(|nl| nl.nets.iter().any(|n| n.id == c))
        })
}

pub fn stand_all(p: &Project, anchors: &[String], any: bool) -> Result<Value> {
    let mut read: std::collections::BTreeMap<&str, String> = Default::default();
    for a in anchors {
        if board_split(a)?.is_none()
            && let Err(e) = split(a)
        {
            match crate::refs::any(p, a, crate::refs::Want::Any) {
                Ok(c) if any => {
                    read.insert(a.as_str(), c);
                }
                // Plain resolve keeps refusing, but says where the
                // reading is (ryueda 15.D).
                Ok(c) => {
                    let m = format!("{}; it reads as {c}: `resolve --any` answers it", e.message);
                    return Err(Error { message: m, ..e });
                }
                Err(_) if any => return Err(e),
                Err(_) => {
                    let m = format!(
                        "{}; for any printed form (a designator, a net or rail by name), `resolve --any`",
                        e.message
                    );
                    return Err(Error { message: m, ..e });
                }
            }
        }
    }
    let mut seen = Boards::new();
    let refs: Vec<Value> = anchors
        .iter()
        .map(|a| {
            if let Some(c) = read.get(a.as_str()) {
                // What `refs::read` answers besides reference paths, each
                // by its form; nothing is guessed.
                let kind = match crate::refs::resolve(p, c) {
                    Ok(r) => json!(r.kind),
                    Err(_) if c.starts_with("lib/") => json!("libcomp"),
                    Err(_) if crate::dreview::record::on_board(p, c) => json!("board"),
                    Err(_) if c.starts_with("rail:") || c.contains("/rail:") => json!("rail"),
                    Err(_) if flattened_net(p, c) => json!("net"),
                    Err(_) => Value::Null,
                };
                return Ok(json!({"ref": a, "stands": true, "canonical": c, "kind": kind}));
            }
            match board_split(a)? {
                Some((board, owner)) => stand_board(p, a, board, owner, &mut seen),
                None => stand(p, a),
            }
        })
        .collect::<Result<_>>()?;
    Ok(json!({"refs": refs}))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::netlist::tests::project;

    #[test]
    fn anchors_split_into_design_and_path() {
        assert_eq!(split("d:top/r1").unwrap(), ("d", "top/r1"));
        assert_eq!(split("d:top/rail:gnd").unwrap(), ("d", "top/rail:gnd"));
        for bad in ["top/r1", ":top/r1", "d:top", "top/rail:gnd"] {
            let e = split(bad).unwrap_err();
            assert_eq!(
                (e.code, &e.details["param"]),
                (Code::InvalidParam, &json!("ref")),
                "{bad}"
            );
        }
    }

    #[test]
    fn board_anchors_split_into_board_and_owner() {
        assert_eq!(board_split("d:top/r1").unwrap(), None);
        assert_eq!(board_split("board/b:R1/1").unwrap(), Some(("b", "R1/1")));
        assert_eq!(
            board_split("board/b:outline").unwrap(),
            Some(("b", "outline"))
        );
        for bad in ["board/b", "board/:R1", "board/b:", "board/b:net:gnd"] {
            let e = board_split(bad).unwrap_err();
            assert_eq!(
                (e.code, &e.details["param"]),
                (Code::InvalidParam, &json!("ref")),
                "{bad}"
            );
        }
    }

    #[test]
    fn board_anchors_stand_by_their_owners() {
        let (_dir, p, id) = crate::board::shapes::tests::placed();
        let shapes = crate::board::shapes::build(&p, &p.boards[&id]).unwrap();
        let owners = crate::board::scene::owners(&shapes, &mut Default::default());
        let pad = owners.iter().find(|o| o.kind == "pad").expect("a pad");
        let anchor = format!("board/{}", pad.reference);
        let v = stand_all(
            &p,
            &[
                anchor.clone(),
                format!("board/{id}:track/nope"),
                "board/nope:R1".to_owned(),
            ],
            false,
        )
        .unwrap();
        let r = v["refs"].as_array().unwrap();
        assert_eq!(
            (&r[0]["ref"], &r[0]["stands"], &r[0]["kind"], &r[0]["board"]),
            (
                &json!(anchor),
                &json!(true),
                &json!("pad"),
                &json!(id.to_string())
            ),
            "{}",
            r[0]
        );
        assert_eq!(
            r[0]["box"],
            json!([[pad.bbox[0], pad.bbox[1]], [pad.bbox[2], pad.bbox[3]]]),
            "the picker's box"
        );
        let layers: Vec<&str> = pad.layers.keys().map(String::as_str).collect();
        assert_eq!(r[0]["layers"], json!(layers));
        assert!(
            r[0]["side"] == "top" || r[0]["side"] == "bottom",
            "{}",
            r[0]
        );
        assert_eq!(
            r[1],
            json!({"ref": format!("board/{id}:track/nope"), "stands": false, "gone": true})
        );
        assert_eq!(
            r[2],
            json!({"ref": "board/nope:R1", "stands": false, "removed_in": "board"})
        );
    }

    #[test]
    fn what_stands_and_what_is_gone() {
        let (_dir, p) = project(&[]);
        let r = stand(&p, "d:top/r1").unwrap();
        assert_eq!(
            (&r["stands"], &r["kind"], &r["block"]),
            (&json!(true), &json!("component"), &json!("top")),
            "{r}"
        );
        assert!(r["sheet"].is_string() && r["box"].is_array(), "{r}");
        assert_eq!(stand(&p, "d:top/nope").unwrap()["gone"], true);
        assert_eq!(stand(&p, "d:nope/r1").unwrap()["removed_in"], "block");
        assert_eq!(stand(&p, "x:top/r1").unwrap()["removed_in"], "design");
    }

    #[test]
    fn a_components_box_is_its_box_in_the_scene() {
        let (_dir, p) = project(&[]);
        let r = stand(&p, "d:top/r1").unwrap();
        let ask = crate::scene::Ask {
            design: None,
            block: Some("top".into()),
            sheet: r["sheet"].as_str().map(str::to_owned),
            layer: None,
            theme: Default::default(),
            dates: Default::default(),
        };
        let scene: Value = serde_json::from_str(&crate::scene::scene(&p, &ask).unwrap()).unwrap();
        let owner = scene["owners"]
            .as_array()
            .unwrap()
            .iter()
            .find(|o| o["ref"] == "top/r1")
            .unwrap();
        assert_eq!(r["box"], owner["box"], "the picker and resolve agree");
    }
}
