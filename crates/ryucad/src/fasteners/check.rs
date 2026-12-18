//! The fastener checks (ryucad 50.A, design 1500): warnings read from an
//! assembly's joints, only when asked (`fasteners check`, `check
//! --fasteners`). Each finding is `{code, severity, joint, message,
//! details, fixes}`; fixes come with 50.B's `fasteners.place`.

use super::{Joint, Joints, Options, ScrewIn, occurrence};
use crate::doc::id::Id;
use crate::error::Result;
use crate::session::Session;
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

fn reach(_asm: &Id, _j: &Joint, _s: &ScrewIn) -> Vec<Finding> {
    Vec::new()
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
}
