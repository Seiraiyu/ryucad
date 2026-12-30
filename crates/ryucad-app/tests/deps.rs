//! Dependencies in the window against real daemons and `file://`
//! repositories: the tab's list, a fetch, the picker placing a released
//! part, the tree's marks, an update's dry run and its write, and the
//! BOM's Project column, through the same requests an agent sends.

mod common;

use common::{Project, library, release_again, ryucad};
use ryucad_app::core::workspace::Workspace;
use std::sync::Arc;
use std::time::Duration;

const WAIT: Duration = Duration::from_secs(60);

fn open(p: &Project) -> Workspace {
    let mut ws = common::open_editing(&p.root, ryucad(), "Dana", Arc::new(|| {})).unwrap();
    assert!(ws.wait_until(WAIT, |ws| ws.idle()));
    ws
}

/// The tree's text for the first feature of `frame`.
fn row(ws: &Workspace) -> String {
    match ws.part("frame").and_then(|f| f.features.first()) {
        Some(f) => ryucad_app::core::tree::row_text(f, 0, 0),
        None => String::new(),
    }
}

#[test]
fn a_dependency_is_added_placed_marked_and_updated() {
    let (lib, url) = library();
    let p = Project::new().committed();
    p.ok(&["part", "create", "frame", "--assembly"]);
    let mut ws = open(&p);
    // Added from the tab: listed and fetched.
    ws.deps.add_url = url.clone();
    ws.add_dep();
    assert!(ws.wait_until(WAIT, |ws| ws.idle() && ws.deps.row("fasteners").is_some()));
    assert!(ws.deps.failed.is_none(), "{:?}", ws.deps.failed);
    assert!(ws.deps.row("fasteners").unwrap().fetched);
    // The picker lists p at A, and places it.
    ws.set_focus(Some("frame".into()));
    assert!(ws.wait_until(WAIT, |ws| ws.idle() && ws.shown_assembly().is_some()));
    ws.open_picker();
    ws.pick_dependency("fasteners");
    assert!(ws.wait_until(WAIT, |ws| {
        ws.deps.picker.as_ref().is_some_and(|p| !p.parts.is_empty())
    }));
    let picker = ws.deps.picker.as_mut().unwrap();
    assert_eq!(picker.parts[0].text(), "B-6 (p): A released");
    picker.choose(0);
    ws.place_picked();
    // #1790: once, this waited out its minute. Whether the place was
    // refused (the picker open with its error) or answered but never
    // heard (no picker, no feature in `frame`), the message says.
    assert!(
        ws.wait_until(WAIT, |ws| ws.deps.picker.is_none()
            && ws.part("frame").is_some_and(|f| !f.features.is_empty())),
        "#1790: picker (placing, error) {:?}; frame's features {:?}; idle {}",
        ws.deps.picker.as_ref().map(|p| (p.placing, &p.error)),
        ws.part("frame").map(|f| f.features.len()),
        ws.idle()
    );
    assert!(
        ws.wait_until(WAIT, |ws| row(ws).contains("fasteners:p @ label A")),
        "{}",
        row(&ws)
    );
    // A newer release, fetched: the instance is outdated.
    release_again(&lib);
    ws.fetch_deps(Vec::new());
    assert!(
        ws.wait_until(WAIT, |ws| ws.idle() && row(ws).ends_with(", outdated)")),
        "{}",
        row(&ws)
    );
    // Update's dry run says what moves, and its write moves it.
    ws.plan_update(Vec::new(), None);
    assert!(ws.wait_until(WAIT, |ws| ws.deps.update.is_some()));
    let id = ws.part("frame").unwrap().features[0].id.clone();
    assert_eq!(
        ws.deps.update.as_ref().unwrap().moved,
        [format!("frame/{id}: fasteners:p A → B")]
    );
    ws.run_update();
    assert!(
        ws.wait_until(WAIT, |ws| ws.idle()
            && row(ws).contains("@ label B")
            && !row(ws).contains("outdated")),
        "{}",
        row(&ws)
    );
    // The BOM names its dependency.
    ws.open_bom();
    assert!(ws.wait_until(WAIT, |ws| ws.idle() && !ws.pdm.bom.tree.is_empty()));
    let at = ws
        .pdm
        .bom
        .columns
        .iter()
        .position(|c| c == "project")
        .unwrap();
    assert_eq!(ws.pdm.bom.tree[0].cells[at], "fasteners");
    assert_eq!(ws.pdm.bom.tree[0].part, "fasteners:p");
    // Removing it while something places it is refused, in the tab.
    ws.remove_dep("fasteners");
    assert!(ws.wait_until(WAIT, |ws| ws.deps.failed.is_some()));
    assert_eq!(
        ws.deps.failed.as_ref().unwrap().code,
        ryucad::error::Code::HasDependents
    );
}

/// #1790: a dependency added, or the assembly changed, just before Place
/// is pressed moves the assembly's revision (the project's file is part of
/// every part's) before the window hears of it. The place adds an instance
/// after whatever is there now, so it is no reason to refuse it.
#[test]
fn a_place_goes_through_before_the_window_hears_of_a_change() {
    let (_lib, url) = library();
    let (_more, other) = library();
    let p = Project::new().committed();
    p.ok(&["part", "create", "frame", "--assembly"]);
    p.ok(&["deps", "add", &url]);
    let mut ws = open(&p);
    ws.set_focus(Some("frame".into()));
    assert!(ws.wait_until(WAIT, |ws| ws.idle() && ws.shown_assembly().is_some()));
    ws.open_picker();
    ws.pick_dependency("fasteners");
    assert!(ws.wait_until(WAIT, |ws| {
        ws.deps.picker.as_ref().is_some_and(|p| !p.parts.is_empty())
    }));
    ws.deps.picker.as_mut().unwrap().choose(0);
    // An agent's writes, which the window can't have heard of: it hears
    // only while it is waited on.
    let read = ws.part("frame").unwrap().revision.clone();
    p.ok(&["deps", "add", &other, "--name", "more"]);
    let now = p.ok(&["feature", "list", "frame"])["revision"].clone();
    assert_ne!(now, read.as_str(), "the project's file moves its parts");
    let args = ["feature", "add", "frame", "instance", "--id", "theirs"];
    p.ok(&[&args[..], &["--of", "fasteners:p", "--rev", "A"]].concat());
    assert_eq!(ws.part("frame").unwrap().revision, read);
    ws.place_picked();
    assert!(ws.wait_until(WAIT, |ws| ws.idle()
        && ws.deps.picker.as_ref().is_none_or(|p| p.error.is_some())));
    let refused = ws.deps.picker.as_ref().map(|p| &p.error);
    assert!(refused.is_none(), "{refused:?}");
    let ids = |ws: &Workspace| -> Vec<String> {
        let f = ws.part("frame").map(|f| &f.features[..]).unwrap_or(&[]);
        f.iter().map(|f| f.id.clone()).collect()
    };
    assert!(
        ws.wait_until(WAIT, |ws| ids(ws).len() == 2),
        "{:?}",
        ids(&ws)
    );
    assert_eq!(ids(&ws)[0], "theirs", "after what is there");
}

/// Place pressed after an agent changed what the picker names, which the
/// window can't have heard of: refused with why, and nothing placed.
#[test]
fn a_place_into_or_of_what_is_gone_is_refused() {
    let (_lib, url) = library();
    let (_more, other) = library();
    let p = Project::new().committed();
    p.ok(&["part", "create", "frame", "--assembly"]);
    p.ok(&["deps", "add", &url]);
    let mut ws = open(&p);
    let mut place_after = |change: &dyn Fn()| {
        ws.set_focus(Some("frame".into()));
        assert!(ws.wait_until(WAIT, |ws| ws.idle()
            && ws.shown_assembly().is_some()
            && ws.deps.row("fasteners").is_some()));
        ws.open_picker();
        ws.pick_dependency("fasteners");
        assert!(ws.wait_until(WAIT, |ws| {
            ws.deps.picker.as_ref().is_some_and(|p| !p.parts.is_empty())
        }));
        ws.deps.picker.as_mut().unwrap().choose(0);
        change();
        ws.place_picked();
        assert!(ws.wait_until(WAIT, |ws| ws.idle()
            && ws.deps.picker.as_ref().is_none_or(|p| p.error.is_some())));
        let e = ws.deps.picker.take().and_then(|p| p.error);
        let e = e.expect("refused");
        eprintln!("{:?}: {}", e.code, e.message);
        e.code
    };
    let features = || p.ok(&["feature", "list", "frame"])["features"].clone();
    let none = serde_json::json!([]);
    use ryucad::error::Code;
    // The assembly deleted.
    let gone = place_after(&|| drop(p.ok(&["part", "delete", "frame"])));
    assert_eq!(gone, Code::NotFound);
    // Deleted, and a part made by its name.
    p.ok(&["part", "create", "frame", "--assembly"]);
    let part = place_after(&|| {
        p.ok(&["part", "delete", "frame"]);
        p.ok(&["part", "create", "frame"]);
    });
    assert_eq!(part, Code::WrongPartKind);
    assert_eq!(features(), none);
    // The dependency's name given to another project, with a part and a
    // label by the same names.
    p.ok(&["part", "delete", "frame"]);
    p.ok(&["part", "create", "frame", "--assembly"]);
    let swapped = place_after(&|| {
        p.ok(&["deps", "remove", "fasteners"]);
        p.ok(&["deps", "add", &other, "--name", "fasteners"]);
    });
    assert_eq!(swapped, Code::NotFound);
    assert_eq!(features(), none, "never another project's part");
}

#[test]
fn a_fetch_waits_aside_and_says_how_it_went() {
    let (_lib, url) = library();
    let p = Project::new();
    p.ok(&["deps", "add", &url]);
    let mut ws = open(&p);
    ws.fetch_deps(Vec::new());
    assert!(ws.wait_until(WAIT, |ws| ws.idle() && ws.deps.fetched.is_some()));
    assert_eq!(
        ws.deps.fetched.as_deref(),
        Some("fetched 1 repository, 0 changed")
    );
    assert!(ws.deps.failed.is_none(), "{:?}", ws.deps.failed);
    // A repository that can't be fetched isn't added: the agent's answer
    // says why, and the window, which sent nothing, has nothing to say.
    let gone = p.cli(&["deps", "add", "file:///nowhere/at/all", "--name", "gone"]);
    assert_eq!(gone["ok"], false, "{gone}");
    assert_eq!(gone["error"]["code"], "dependency_fetch_failed", "{gone}");
    assert!(ws.wait_until(Duration::from_secs(5), |ws| ws.idle()));
    assert!(ws.deps.failed.is_none(), "{:?}", ws.deps.failed);
    assert!(ws.deps.row("gone").is_none());
}

/// #386: showing an assembly with a dependency's instance raises no
/// `not_found` for a part of this project the window doesn't have, on
/// opening or after a change.
#[test]
fn a_dependencys_instance_raises_no_missing_part() {
    let (_lib, url) = library();
    let p = Project::new().committed();
    p.ok(&["deps", "add", &url]);
    p.ok(&["part", "create", "frame", "--assembly"]);
    p.ok(&[
        "feature",
        "add",
        "frame",
        "instance",
        "--id",
        "c1",
        "--of",
        "fasteners:p",
        "--rev",
        "A",
    ]);
    let mut ws = open(&p);
    ws.set_focus(Some("frame".into()));
    assert!(ws.wait_until(WAIT, |ws| ws.idle() && ws.shown_assembly().is_some()));
    // A change to the assembly: the window follows it.
    p.ok(&[
        "feature",
        "add",
        "frame",
        "instance",
        "--id",
        "c2",
        "--of",
        "fasteners:p",
        "--rev",
        "A",
    ]);
    assert!(ws.wait_until(WAIT, |ws| ws.idle()
        && ws.part("frame").is_some_and(|f| f.features.len() == 2)));
    let texts: Vec<String> = ws.toasts.shown().iter().map(|t| format!("{t:?}")).collect();
    assert!(!texts.iter().any(|t| t.contains("no part")), "{texts:#?}");
}
