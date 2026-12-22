//! The fastener checks (ryucad 50.A, design 1500): warnings read from an
//! assembly's joints, only when asked (`fasteners check`, `check
//! --fasteners`). Each finding is `{code, severity, joint, message,
//! details, fixes}`; fixes come with 50.B's `fasteners.place`.

use super::{Form, Joint, Joints, Options, Role, ScrewIn, occurrence};
use crate::doc::id::Id;
use crate::error::Result;
use crate::session::Session;
use ryukei::tol::LINEAR_RESOLUTION;
use serde_json::{Value, json};
use std::collections::BTreeMap;

/// Every code, in the order findings come out within a joint.
pub const CODES: [(&str, &str); 7] = [
    ("hole_unfastened", "warning"),
    ("fastener_unholed", "warning"),
    ("fastener_size_mismatch", "warning"),
    ("fastener_misaligned", "warning"),
    ("fastener_short", "warning"),
    ("fastener_long", "warning"),
    ("fastener_cannot_check", "warning"),
];

#[derive(Clone, Debug, PartialEq)]
pub struct Finding {
    pub code: &'static str,
    pub joint: Option<String>,
    pub message: String,
    pub details: Value,
    pub fixes: Vec<Value>,
}

impl Finding {
    pub fn severity(&self) -> &'static str {
        CODES
            .iter()
            .find(|(c, _)| *c == self.code)
            .map_or("warning", |(_, s)| s)
    }

    pub fn to_json(&self) -> Value {
        json!({"code": self.code, "severity": self.severity(), "joint": self.joint,
               "message": self.message, "details": self.details, "fixes": self.fixes})
    }
}

fn finding(code: &'static str, joint: Option<&str>, message: String, details: Value) -> Finding {
    Finding {
        code,
        joint: joint.map(str::to_owned),
        message,
        details,
        fixes: Vec::new(),
    }
}

/// The findings of `asm`'s joints at `rev`, joint by joint in their
/// order, then each unholed screw.
pub fn run(session: &mut Session, asm: &Id, rev: Option<&str>, o: Options) -> Result<Vec<Finding>> {
    let j = super::joints(session, asm, rev, o)?;
    let fits = fitting(session, &j);
    Ok(with_fixes(asm, findings(asm, &j, &[]), &fits))
}

/// Each fastened joint's shortest screw on sale that fits, by joint ID:
/// in the product code its screw was placed as (else its series), and
/// only where `fasteners.place` would take that length without refusing
/// (ryucad 50.B).
fn fitting(session: &Session, j: &Joints) -> BTreeMap<String, f64> {
    use super::place::{Pick, length_for, on_sale, pick_of, screw_pick, size_of};
    let table = crate::components::table(session).ok().flatten();
    let cache = session.components_root().ok();
    let mut out = BTreeMap::new();
    for joint in &j.joints {
        let (Some(s), Some(l)) = (joint.screws.first(), joint.lengths.as_ref()) else {
            continue;
        };
        if l.plus_nut {
            continue;
        }
        let Some(pick) = screw_pick(session, cache.as_deref(), &s.screw.part) else {
            continue;
        };
        let Ok(Pick::Series { series, code }) = pick_of(session, table.as_ref(), &pick) else {
            continue;
        };
        let Some(size) = size_of(joint) else {
            continue;
        };
        let Ok(Some(sale)) = on_sale(
            cache.as_deref(),
            table.as_ref(),
            &series,
            &size,
            code.as_deref(),
        ) else {
            continue;
        };
        if let Ok(fit) = length_for(&joint.id, &sale, l, 0.0, None) {
            out.insert(joint.id.clone(), fit.length);
        }
    }
    out
}

/// The fix that places joint `j`'s stack, or re-lengths its screw to `l`.
fn place_fix(asm: &Id, j: &str, l: Option<f64>) -> Value {
    let mut params = json!({"part": asm, "joints": [j]});
    if let Some(l) = l {
        params["length"] = json!(super::place::mm_text(l));
    }
    json!({"method": "fasteners.place", "params": params})
}

/// `found` with the fixes `fasteners.place` makes: an unfastened joint
/// placed, a screw too short or too long re-lengthed to one that fits.
fn with_fixes(asm: &Id, mut found: Vec<Finding>, fits: &BTreeMap<String, f64>) -> Vec<Finding> {
    for f in &mut found {
        let Some(id) = f.joint.clone() else { continue };
        match f.code {
            "hole_unfastened" => f.fixes = vec![place_fix(asm, &id, None)],
            "fastener_short" | "fastener_long" if f.details["reason"] != "no_thread" => {
                if let Some(l) = fits.get(&id) {
                    f.fixes = vec![place_fix(asm, &id, Some(*l))];
                }
            }
            _ => {}
        }
    }
    found
}

/// `fasteners.check`: the findings of the joints with a member or screw
/// under `instance` (every joint when none). `passed` is always true:
/// every fastener finding is a warning, and it is there for the shape
/// `holes.check` answers in.
pub fn request(
    session: &mut Session,
    part: &str,
    instance: Option<&str>,
    rev: Option<&str>,
    o: Options,
) -> Result<Value> {
    let asm = crate::part::part_id(part)?;
    let under = instance
        .map(super::path_of)
        .transpose()?
        .unwrap_or_default();
    let j = super::joints(session, &asm, rev, o)?;
    let fits = fitting(session, &j);
    let found: Vec<Value> = with_fixes(&asm, findings(&asm, &j, &under), &fits)
        .iter()
        .map(Finding::to_json)
        .collect();
    let checked = j.joints.iter().filter(|x| x.under(&under)).count();
    Ok(
        json!({"findings": found, "checked": checked, "passed": true,
              "options": {"min_engagement": o.min_engagement, "protrusion": o.protrusion}}),
    )
}

/// The findings of `j`'s joints with a member or screw under `under`.
pub(crate) fn findings(asm: &Id, j: &Joints, under: &[Id]) -> Vec<Finding> {
    let mut out = Vec::new();
    for joint in j.joints.iter().filter(|x| x.under(under)) {
        let mut found = of_joint(asm, joint);
        found.sort_by_key(|f| CODES.iter().position(|(c, _)| *c == f.code));
        out.extend(found);
    }
    for s in j.unholed.iter().filter(|s| s.occurrence.starts_with(under)) {
        let at = occurrence(asm, &s.occurrence);
        out.push(finding(
            "fastener_unholed",
            None,
            format!(
                "{at} ({}) lies in no hole: its shank meets no member's line",
                s.part
            ),
            json!({"assembly": asm, "fastener": at, "part": s.part}),
        ));
    }
    out
}

fn members_json(asm: &Id, j: &Joint) -> Value {
    json!(
        j.members
            .iter()
            .map(|m| json!({
                "ref": format!("{}/{}", occurrence(asm, &m.member.occurrence), m.member.reference),
                "role": m.role.key()}))
            .collect::<Vec<_>>()
    )
}

fn lengths_json(j: &Joint) -> Value {
    j.lengths
        .as_ref()
        .map_or(Value::Null, super::Lengths::to_json)
}

fn of_joint(asm: &Id, j: &Joint) -> Vec<Finding> {
    let mut out = Vec::new();
    let id = j.id.as_str();
    if j.uncertain {
        out.push(finding(
            "fastener_cannot_check",
            Some(id),
            format!(
                "{id}: the material along it couldn't be found for certain, so its reach isn't checked"
            ),
            json!({"assembly": asm, "joint": id}),
        ));
    }
    if j.screws.is_empty() {
        let l = j.lengths.as_ref().map_or(String::new(), |l| {
            let max = l
                .max
                .map_or("any".to_owned(), |m| format!("{:.2}", m * 1e3));
            format!(" (a screw {:.2} to {max} mm long fits)", l.min * 1e3)
        });
        out.push(finding(
            "hole_unfastened",
            Some(id),
            format!("{id} has no fastener{l}"),
            json!({"assembly": asm, "joint": id, "members": members_json(asm, j),
                   "lengths": lengths_json(j)}),
        ));
        out.extend(misaligned(asm, j, None));
        return out;
    }
    for s in &j.screws {
        out.extend(size(asm, j, s));
        out.extend(misaligned(asm, j, Some(s)));
        out.extend(reach(asm, j, s));
    }
    out
}

fn size(asm: &Id, j: &Joint, s: &ScrewIn) -> Vec<Finding> {
    let mut out = Vec::new();
    let id = j.id.as_str();
    let at = occurrence(asm, &s.screw.occurrence);
    let Some(st) = s.screw.thread.as_ref() else {
        return out;
    };
    let mismatch =
        |reason: &str, member: Option<String>, msg: String, screw: Value, hole: Value| {
            finding(
                "fastener_size_mismatch",
                Some(id),
                msg,
                json!({"assembly": asm, "joint": id, "fastener": at, "reason": reason,
                   "member": member, "screw": screw, "hole": hole}),
            )
        };
    if let Some(jt) = j.thread.as_ref().filter(|t| t.from == "thread")
        && ((st.major - jt.major).abs() > 1e-6 || (st.pitch - jt.pitch).abs() > 1e-9)
    {
        out.push(mismatch(
            "thread",
            None,
            format!(
                "{at} is {}, but {id}'s thread is {}",
                st.designation, jt.designation
            ),
            json!(st.designation),
            json!(jt.designation),
        ));
    }
    for m in &j.members {
        let clearance = matches!(m.role, Role::Head | Role::Pass) && m.member.thread.is_none();
        if clearance && st.major > m.member.drill + LINEAR_RESOLUTION {
            let r = format!(
                "{}/{}",
                occurrence(asm, &m.member.occurrence),
                m.member.reference
            );
            out.push(mismatch(
                "clearance",
                Some(r.clone()),
                format!(
                    "{at}'s {:.2} mm shank doesn't pass {r}'s {:.2} mm drill",
                    st.major * 1e3,
                    m.member.drill * 1e3
                ),
                json!({"major_mm": st.major * 1e3}),
                json!({"drill_mm": m.member.drill * 1e3}),
            ));
        }
    }
    let head = &j.members[0];
    if head.role == Role::Head
        && let Some(d) = s.screw.head_diameter
    {
        let r = format!(
            "{}/{}",
            occurrence(asm, &head.member.occurrence),
            head.member.reference
        );
        let (wrong, hole) = match head.member.form {
            Form::Counterbore(cd, depth) => (
                d > cd + LINEAR_RESOLUTION,
                json!({"counterbore_mm": cd * 1e3, "depth_mm": depth * 1e3}),
            ),
            Form::Countersink(cd, angle) => (
                d > cd + LINEAR_RESOLUTION
                    || s.screw.head_angle.is_some_and(|a| (a - angle).abs() > 1e-9),
                json!({"countersink_mm": cd * 1e3, "angle_rad": angle}),
            ),
            _ => (false, Value::Null),
        };
        if wrong {
            out.push(mismatch(
                "head",
                Some(r.clone()),
                format!("{at}'s head doesn't fit {r}'s mouth"),
                json!({"head_diameter_mm": d * 1e3, "head_angle_rad": s.screw.head_angle}),
                hole,
            ));
        }
    }
    out
}

/// How far a thread member's axis may sit off its screw's.
pub const THREAD_OFFSET: f64 = 1e-5;

/// How far a screw may sit off its joint's seat and still seat.
pub const SEATED: f64 = 1e-6;

/// Each member's axis against the screw's (or, with none, the head's
/// axis against the joint's thread size), and the screw against its seat.
fn misaligned(asm: &Id, j: &Joint, s: Option<&ScrewIn>) -> Vec<Finding> {
    let mut out = Vec::new();
    let id = j.id.as_str();
    let (from, dir, major, at) = match s {
        Some(s) => (
            s.screw.seat,
            s.screw.axis,
            s.screw.thread.as_ref().map(|t| t.major),
            Some(occurrence(asm, &s.screw.occurrence)),
        ),
        None => (j.origin, j.axis, j.thread.as_ref().map(|t| t.major), None),
    };
    let Some(major) = major else {
        return out;
    };
    let line = super::Line {
        from,
        dir,
        len: 0.0,
        radius: 0.0,
    };
    for m in &j.members {
        let mm = &m.member;
        let end = mm.mouth + mm.axis * mm.depth;
        let off = line.off(mm.mouth).max(line.off(end));
        let r = format!("{}/{}", occurrence(asm, &mm.occurrence), mm.reference);
        let (reason, room) = match m.role {
            Role::Head | Role::Pass | Role::NutSide if mm.thread.is_none() => {
                ("clearance", (mm.drill - major) / 2.0)
            }
            Role::Thread => ("thread", THREAD_OFFSET),
            _ => continue,
        };
        if off > room + LINEAR_RESOLUTION {
            out.push(finding(
                "fastener_misaligned",
                Some(id),
                format!(
                    "{id}: {} is {:.3} mm off {r}'s axis, with room for {:.3} mm",
                    at.as_deref().unwrap_or("a screw on its axis"),
                    off * 1e3,
                    room.max(0.0) * 1e3
                ),
                json!({"assembly": asm, "joint": id, "fastener": at, "reason": reason,
                       "member": r, "offset_mm": off * 1e3, "room_mm": room * 1e3}),
            ));
        }
    }
    if let (Some(s), Some(seat)) = (s, j.seat)
        && (s.seat - seat).abs() > SEATED
    {
        let at = occurrence(asm, &s.screw.occurrence);
        out.push(finding(
            "fastener_misaligned",
            Some(id),
            format!(
                "{at} sits {:.3} mm off its seat in {id}",
                (s.seat - seat) * 1e3
            ),
            json!({"assembly": asm, "joint": id, "fastener": at, "reason": "not_seated",
                   "member": Value::Null, "offset_mm": (s.seat - seat) * 1e3,
                   "room_mm": SEATED * 1e3}),
        ));
    }
    out
}

fn reach(asm: &Id, j: &Joint, s: &ScrewIn) -> Vec<Finding> {
    let mut out = Vec::new();
    let (Some(l), Some(seat), Some(end)) = (j.lengths.as_ref(), j.seat, j.grip_end) else {
        return out;
    };
    let id = j.id.as_str();
    let at = occurrence(asm, &s.screw.occurrence);
    let len = s.tip - seat;
    if l.plus_nut {
        out.push(finding(
            "fastener_short",
            Some(id),
            format!(
                "{at} has nothing to thread into in {id}: add a nut past its far side, or tap the far hole"
            ),
            json!({"assembly": asm, "joint": id, "fastener": at, "reason": "no_thread",
                   "length_mm": len * 1e3, "engaged_mm": 0.0, "needed_mm": l.engagement * 1e3,
                   "lengths": l.to_json()}),
        ));
    } else {
        let engaged = s.tip - end;
        if engaged < l.engagement - LINEAR_RESOLUTION {
            out.push(finding(
                "fastener_short",
                Some(id),
                format!(
                    "{at} engages {:.2} mm of thread in {id}, short of the {:.2} mm the rule asks",
                    engaged.max(0.0) * 1e3,
                    l.engagement * 1e3
                ),
                json!({"assembly": asm, "joint": id, "fastener": at, "reason": "engagement",
                       "length_mm": len * 1e3, "engaged_mm": engaged.max(0.0) * 1e3,
                       "needed_mm": l.engagement * 1e3, "lengths": l.to_json()}),
            ));
        }
    }
    if !j.uncertain
        && let Some(max) = l.max
        && len > max + LINEAR_RESOLUTION
    {
        out.push(finding(
            "fastener_long",
            Some(id),
            format!(
                "{at} reaches {:.2} mm past its seat in {id}, past the {:.2} mm free before it meets the thread's end or material",
                len * 1e3,
                max * 1e3
            ),
            json!({"assembly": asm, "joint": id, "fastener": at, "length_mm": len * 1e3,
                   "max_mm": max * 1e3, "lengths": l.to_json()}),
        ));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fasteners::tests::{frame, place, screw, stacked};
    use crate::testing::call;
    use serde_json::json;

    fn codes(s: &mut Session) -> Vec<&'static str> {
        run(s, &frame(), None, Options::default())
            .unwrap()
            .iter()
            .map(|f| f.code)
            .collect()
    }

    #[test]
    fn a_joint_with_no_screw_is_unfastened_and_a_screw_in_the_air_unholed() {
        let (_dir, mut s) = stacked();
        assert_eq!(codes(&mut s), ["hole_unfastened"]);
        screw(&mut s, "screw", 8.0);
        place(&mut s, "s", "screw", [60.0, 60.0, 60.0], false);
        assert_eq!(codes(&mut s), ["hole_unfastened", "fastener_unholed"]);
        let f = &run(&mut s, &frame(), None, Options::default()).unwrap()[0];
        assert_eq!(f.details["joint"], "frame/t/top/h/a");
        assert!(f.details["lengths"]["min_mm"].is_number(), "{f:?}");
        assert_eq!(f.severity(), "warning");
    }

    /// `stacked`'s joint with an M3 screw of `length` mm seated on the
    /// counterbore's floor.
    pub(crate) fn screwed(length: f64) -> (tempfile::TempDir, Session) {
        let (dir, mut s) = stacked();
        let cb = depth(&mut s);
        screw(&mut s, "screw", length);
        place(&mut s, "s", "screw", [10.0, 10.0, 15.0 - cb], false);
        (dir, s)
    }

    /// `top`'s counterbore's depth, mm.
    pub(crate) fn depth(s: &mut Session) -> f64 {
        let holes = crate::holes::list(s, &Id::parse("top", "part").unwrap(), None).unwrap();
        holes.rows[0].sizes.counterbore.as_ref().unwrap().1.si * 1e3
    }

    #[test]
    fn a_screw_too_short_or_too_long_says_by_how_much() {
        // Grip 5 − cb, 3 mm to engage, 6 mm of thread: 4 mm is short, 30 long.
        let (_a, mut s) = screwed(4.0);
        let f = run(&mut s, &frame(), None, Options::default()).unwrap();
        assert_eq!(
            f.iter().map(|f| f.code).collect::<Vec<_>>(),
            ["fastener_short"],
            "{f:?}"
        );
        assert_eq!(f[0].details["reason"], "engagement");
        assert!((f[0].details["needed_mm"].as_f64().unwrap() - 3.0).abs() < 1e-9);
        let (_b, mut s) = screwed(30.0);
        let f = run(&mut s, &frame(), None, Options::default()).unwrap();
        assert_eq!(
            f.iter().map(|f| f.code).collect::<Vec<_>>(),
            ["fastener_long"],
            "{f:?}"
        );
        // One that fits: nothing.
        let (_c, mut s) = stacked();
        let j = crate::fasteners::joints(&mut s, &frame(), None, Options::default()).unwrap();
        let l = j.joints[0].lengths.clone().unwrap();
        let fits = ((l.min * 1e3).ceil() * 1e3).round() / 1e6;
        assert!(fits <= l.max.unwrap(), "{l:?}");
        let (_d, mut s) = screwed(fits * 1e3);
        assert_eq!(run(&mut s, &frame(), None, Options::default()).unwrap(), []);
    }

    #[test]
    fn a_screw_of_another_size_or_a_head_too_wide_is_a_mismatch() {
        let (_dir, mut s) = stacked();
        let cb = depth(&mut s);
        call(&mut s, "part.create", json!({"part": "m4"})).unwrap();
        call(
            &mut s,
            "feature.add",
            json!({"part": "m4", "type": "component", "id": "component",
                   "family": "socket_head_screw", "thread": "iso_metric:M4",
                   "dimensions": {"length": "6 mm", "head_diameter": "7 mm", "head_height": "4 mm",
                                  "socket_across_flats": "3 mm", "socket_depth": "2 mm"}}),
        )
        .unwrap();
        place(&mut s, "s", "m4", [10.0, 10.0, 15.0 - cb], false);
        let f = run(&mut s, &frame(), None, Options::default()).unwrap();
        let reasons: Vec<_> = f
            .iter()
            .filter(|f| f.code == "fastener_size_mismatch")
            .map(|f| f.details["reason"].as_str().unwrap())
            .collect();
        assert_eq!(reasons, ["thread", "clearance", "head"], "{f:?}");
    }

    #[test]
    fn a_screw_off_its_axis_or_its_seat_is_misaligned() {
        let (_dir, mut s) = stacked();
        let cb = depth(&mut s);
        screw(&mut s, "screw", 5.0);
        // 0.3 mm off: inside the bores' overlap, outside the clearance's room.
        place(&mut s, "s", "screw", [10.3, 10.0, 15.0 - cb], false);
        let f = run(&mut s, &frame(), None, Options::default()).unwrap();
        let mis: Vec<_> = f
            .iter()
            .filter(|f| f.code == "fastener_misaligned")
            .collect();
        assert!(
            mis.iter().any(|f| f.details["reason"] == "clearance"),
            "{f:?}"
        );
        assert!(mis.iter().any(|f| f.details["reason"] == "thread"), "{f:?}");
        // Seated 1 mm high: not seated.
        let (_d2, mut s) = stacked();
        screw(&mut s, "screw", 5.0);
        place(&mut s, "s", "screw", [10.0, 10.0, 16.0 - cb], false);
        let f = run(&mut s, &frame(), None, Options::default()).unwrap();
        assert!(
            f.iter().any(|f| f.details["reason"] == "not_seated"),
            "{f:?}"
        );
    }

    #[test]
    fn fasteners_check_answers_its_findings() {
        let (_dir, mut s) = stacked();
        let v = call(&mut s, "fasteners.check", json!({"part": "frame"})).unwrap();
        assert_eq!(v["checked"], 1);
        assert_eq!(v["findings"][0]["code"], "hole_unfastened");
        assert_eq!(v["passed"], true, "warnings only");
        assert_eq!(
            v["options"],
            json!({"min_engagement": 1.0, "protrusion": 2.0})
        );
        // Under an instance no joint reaches: nothing checked.
        screw(&mut s, "screw", 8.0);
        place(&mut s, "s", "screw", [60.0, 60.0, 60.0], false);
        let v = call(
            &mut s,
            "fasteners.check",
            json!({"part": "frame", "instance": "s"}),
        )
        .unwrap();
        assert_eq!(v["checked"], 0);
        let codes: Vec<_> = v["findings"]
            .as_array()
            .unwrap()
            .iter()
            .map(|f| f["code"].clone())
            .collect();
        assert_eq!(codes, [json!("fastener_unholed")]);
    }

    #[test]
    fn findings_carry_the_fasteners_place_that_fixes_them() {
        let (_dir, mut s) = stacked();
        let f = run(&mut s, &frame(), None, Options::default()).unwrap();
        let u = f.iter().find(|f| f.code == "hole_unfastened").unwrap();
        assert_eq!(
            u.fixes,
            [json!({"method": "fasteners.place",
                    "params": {"part": "frame", "joints": [u.joint.clone().unwrap()]}})]
        );
    }

    #[test]
    fn a_short_screw_relengths_through_its_fix() {
        // screwed(4.0), its screw naming ACME's M3 as its series, so the
        // fix knows ACME's lengths on sale: 6 mm is the shortest that fits.
        let (dir, mut s) = stacked();
        let cb = depth(&mut s);
        screw(&mut s, "screw", 4.0);
        call(
            &mut s,
            "feature.edit",
            json!({"part": "screw", "id": "component",
                   "series": {"name": "ACME", "size": "M3"}}),
        )
        .unwrap();
        place(&mut s, "s", "screw", [10.0, 10.0, 15.0 - cb], false);
        std::fs::write(
            dir.path().join("components.json"),
            serde_json::to_string_pretty(&crate::fasteners::place::tests::acme()).unwrap(),
        )
        .unwrap();
        let f = run(&mut s, &frame(), None, Options::default()).unwrap();
        let short = f.iter().find(|f| f.code == "fastener_short").unwrap();
        let fix = &short.fixes[0];
        assert_eq!(fix["params"]["joints"][0], json!(short.joint), "{fix}");
        assert_eq!(fix["params"]["length"], "6 mm", "{fix}");
        call(
            &mut s,
            fix["method"].as_str().unwrap(),
            fix["params"].clone(),
        )
        .unwrap();
        let after = run(&mut s, &frame(), None, Options::default()).unwrap();
        assert!(after.is_empty(), "{after:?}");
    }
}
