//! The fastener checks (ryucad 50.A, design 1500): warnings read from an
//! assembly's joints, only when asked (`fasteners check`, `check
//! --fasteners`). Each finding is `{code, severity, joint, message,
//! details, fixes}`; fixes come with 50.B's `fasteners.place`.

use super::{Joint, Joints, Options, ScrewIn, occurrence};
use crate::doc::id::Id;
use crate::error::Result;
use crate::session::Session;
use ryukei::tol::LINEAR_RESOLUTION;
use serde_json::{Value, json};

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
    Ok(findings(asm, &j, &[]))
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
            let max = l.max.map_or("any".to_owned(), |m| format!("{:.2}", m * 1e3));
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

fn size(_asm: &Id, _j: &Joint, _s: &ScrewIn) -> Vec<Finding> {
    Vec::new()
}

fn misaligned(_asm: &Id, _j: &Joint, _s: Option<&ScrewIn>) -> Vec<Finding> {
    Vec::new()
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
        assert_eq!(f.iter().map(|f| f.code).collect::<Vec<_>>(), ["fastener_short"], "{f:?}");
        assert_eq!(f[0].details["reason"], "engagement");
        assert!((f[0].details["needed_mm"].as_f64().unwrap() - 3.0).abs() < 1e-9);
        let (_b, mut s) = screwed(30.0);
        let f = run(&mut s, &frame(), None, Options::default()).unwrap();
        assert_eq!(f.iter().map(|f| f.code).collect::<Vec<_>>(), ["fastener_long"], "{f:?}");
        // One that fits: nothing.
        let (_c, mut s) = stacked();
        let j = crate::fasteners::joints(&mut s, &frame(), None, Options::default()).unwrap();
        let l = j.joints[0].lengths.clone().unwrap();
        let fits = ((l.min * 1e3).ceil() * 1e3).round() / 1e6;
        assert!(fits <= l.max.unwrap(), "{l:?}");
        let (_d, mut s) = screwed(fits * 1e3);
        assert_eq!(run(&mut s, &frame(), None, Options::default()).unwrap(), []);
    }
}
