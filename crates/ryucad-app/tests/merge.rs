//! The window during a merge, against a real daemon and a real
//! repository: the status it reads and hears of, and conflicts settled
//! from it.

mod common;

use common::{Project, ryucad};
use ryucad_app::core::workspace::Workspace;
use std::sync::Arc;
use std::time::Duration;

const WAIT: Duration = Duration::from_secs(30);

fn open(p: &Project) -> Workspace {
    common::open_editing(&p.root, ryucad(), "Dana", Arc::new(|| {})).unwrap()
}

const CONFLICT: &str = "parts/p/features/base.json#/params/x";

#[test]
fn the_window_follows_a_merge_and_settles_it() {
    let p = Project::new().with_part().committed().diverged();
    let mut ws = open(&p);
    assert!(ws.wait_until(WAIT, |ws| ws.idle() && ws.model.meshes.len() == 2));
    assert!(ws.branches.merge.is_none());
    // Git stops the merge for the conflict; the window hears of it.
    assert!(!p.try_git(&["merge", "--no-edit", "theirs"]));
    let heard = ws.wait_until(WAIT, |ws| {
        ws.branches
            .merge
            .as_ref()
            .is_some_and(|m| m.conflicts().len() == 1)
    });
    // Rarely seen in CI and never reproduced: say whether the daemon or
    // the window is the one behind.
    assert!(
        heard,
        "the window holds {:?}; the daemon answers {}",
        ws.branches.merge,
        p.cli(&["merge", "status"])
    );
    let m = ws.branches.merge.as_ref().unwrap();
    assert_eq!(m.summary(), "merge: 1 conflict");
    let c = m.conflict(CONFLICT).unwrap_or_else(|| {
        panic!(
            "no conflict {CONFLICT}: the window holds {:?}; the daemon answers {}",
            m.conflicts().iter().map(|c| &c["id"]).collect::<Vec<_>>(),
            p.cli(&["merge", "status"])
        )
    });
    assert_eq!(
        (c["ours"].as_str(), c["theirs"].as_str()),
        (Some("12 mm"), Some("15 mm"))
    );
    // Taking theirs settles it; the file waits for `git add`.
    // Once the window has the merged part, as a person would see it.
    let now = p.ok(&["part", "list"])["parts"][0]["revision"].clone();
    assert!(ws.wait_until(WAIT, |ws| ws.part("p").is_some_and(|p| p.revision == now)));
    ws.resolve(CONFLICT, "theirs", None);
    assert!(ws.wait_until(WAIT, |ws| {
        ws.idle()
            && ws
                .branches
                .merge
                .as_ref()
                .is_some_and(|m| m.clean() && !m.resolving)
    }));
    assert_eq!(
        ws.branches.merge.as_ref().unwrap().unstaged(),
        ["parts/p/features/base.json"]
    );
    let shown = p.ok(&["feature", "show", "p", "base"]);
    assert_eq!(shown["params"]["x"]["value"], "15 mm");
    // Committed, the merge is over.
    p.git(&["add", "."]);
    p.git(&["commit", "-q", "--no-edit"]);
    assert!(ws.wait_until(WAIT, |ws| ws.branches.merge.is_none()));
}

#[test]
fn a_window_opened_during_a_merge_sees_it() {
    let p = Project::new().with_part().committed().diverged();
    assert!(!p.try_git(&["merge", "--no-edit", "theirs"]));
    let mut ws = open(&p);
    assert!(ws.wait_until(WAIT, |ws| ws.idle() && ws.branches.merge.is_some()));
    assert_eq!(ws.branches.merge.as_ref().unwrap().conflicts().len(), 1);
    // A resolution against a revision that moved is refused and the
    // status read again.
    p.ok(&["feature", "edit", "p", "boss", "--param", "radius=2"]);
    let stale = ws.model.parts["p"].revision.clone();
    ws.model.parts.get_mut("p").unwrap().revision = "0".repeat(stale.len());
    ws.resolve(CONFLICT, "ours", None);
    assert!(ws.wait_until(WAIT, |ws| {
        ws.idle()
            && ws
                .branches
                .merge
                .as_ref()
                .is_some_and(|m| m.failed.is_some())
    }));
    let m = ws.branches.merge.as_ref().unwrap();
    assert_eq!(
        m.failed.as_ref().unwrap().code,
        ryucad::error::Code::Conflict
    );
    assert_eq!(m.conflicts().len(), 1);
}

/// Whether the window's last doctor report has an issue `code`.
fn diagnosed(ws: &Workspace, code: &str) -> bool {
    ws.session.doctor.as_ref().is_some_and(|d| {
        d["issues"]
            .as_array()
            .into_iter()
            .flatten()
            .any(|i| i["code"] == code)
    })
}

#[test]
fn doctor_badges_follow_a_conflict_record_settled() {
    let p = Project::new().with_part().committed().diverged();
    let mut ws = open(&p);
    // The window diagnoses once when it opens.
    ws.diagnose();
    assert!(ws.wait_until(WAIT, |ws| ws.idle() && ws.session.doctor.is_some()));
    assert!(!diagnosed(&ws, "merge_conflict"));
    // The merge writes a conflict record: its badge comes with it.
    assert!(!p.try_git(&["merge", "--no-edit", "theirs"]));
    assert!(ws.wait_until(WAIT, |ws| diagnosed(ws, "merge_conflict")));
    // Settled, it goes without anyone asking for a report. The window
    // settles only a conflict its merge status holds, which may come after
    // the badge: wait for it, or `resolve` sends nothing.
    assert!(ws.wait_until(WAIT, |ws| {
        ws.branches
            .merge
            .as_ref()
            .is_some_and(|m| m.conflict(CONFLICT).is_some())
    }));
    let now = p.ok(&["part", "list"])["parts"][0]["revision"].clone();
    assert!(ws.wait_until(WAIT, |ws| ws.part("p").is_some_and(|p| p.revision == now)));
    ws.resolve(CONFLICT, "theirs", None);
    assert!(ws.wait_until(WAIT, |ws| ws.idle()
        && ws.branches.merge.as_ref().is_some_and(|m| m.clean())
        && !diagnosed(ws, "merge_conflict")));
}
