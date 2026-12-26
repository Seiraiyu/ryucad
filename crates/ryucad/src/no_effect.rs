//! Features without effect (#1944, design 1685): which features can
//! change nothing, the refusal of one that does, and whether one had an
//! effect before a write. `feature.add` and `feature.edit` refuse a
//! write alone, `batch::refuse_no_effect` a batch's at its end.

use crate::doc::files::Feature;
use crate::doc::id::Id;
use crate::error::{Code, Error};
use crate::session::Session;

/// Whether `f` applies tools to targets: a join, cut or intersect, a
/// hole, a boolean, a pattern or a mirror. Only those can change nothing.
pub(crate) fn applies_tools(f: &Feature) -> bool {
    crate::rebuild::applies(f)
        || matches!(
            f,
            Feature::Boolean(_) | Feature::Pattern(_) | Feature::Mirror(_)
        )
}

/// The `operation_no_effect` refusing feature `fid` (`f`) of part `pid`
/// if `r` built it changing nothing, for `feature.add`, `feature.edit`
/// and `batch::refuse_no_effect`.
pub(crate) fn refusal(
    pid: &Id,
    fid: &Id,
    f: &Feature,
    r: &crate::rebuild::PartResult,
) -> Option<Error> {
    let o = r.output(fid).filter(|o| o.no_effect())?;
    let skipped = o.own_warnings();
    Some(
        Error::new(
            Code::OperationNoEffect,
            format!(
                "{} {fid} changes nothing: each of its {} tools missed its targets or lay inside them; nothing was written",
                f.type_name(),
                skipped.len()
            ),
        )
        .with("part", pid)
        .with("feature", fid)
        .with("skipped", skipped)
        .with(
            "hint",
            "read each skipped tool's hint and move it onto the part; pass --allow-no-effect (allow_no_effect: true) to write it anyway",
        ),
    )
}

/// Whether feature `fid` of part `pid` changes something as the part now
/// rebuilds: false when it changes nothing, failed or isn't there.
pub(crate) fn has_effect(session: &mut Session, pid: &Id, fid: &Id) -> bool {
    session
        .rebuilt(pid)
        .ok()
        .and_then(|r| r.output(fid).map(|o| !o.no_effect()))
        .unwrap_or(false)
}
