//! Dragging a part on a sheet against a real daemon (ryueda 25.D, #2019),
//! with no window and no graphics adapter, so it never skips: what a drop
//! writes, its one undo, and a drop the agent got in front of.

mod common;

use common::{agent, breakout, daemon, one_at_a_time};
use ryueda_app::core::scene::Pin;
use ryueda_app::core::window::Window;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

const WAIT: Duration = Duration::from_secs(60);

fn opened(root: &Path) -> Window {
    let mut w = Window::open(root, daemon(), "drag", Arc::new(|| {}), false).expect("a window");
    assert!(w.wait_until(WAIT, |w| w.scene.is_some()), "no sheet");
    assert!(w.wait_until(WAIT, Window::idle), "never idle");
    w
}

/// Every file of the project but the daemon's own, by path.
fn files(root: &Path) -> BTreeMap<String, Vec<u8>> {
    fn walk(root: &Path, dir: &Path, out: &mut BTreeMap<String, Vec<u8>>) {
        for e in std::fs::read_dir(dir).unwrap() {
            let p = e.unwrap().path();
            let name = p
                .strip_prefix(root)
                .unwrap()
                .to_string_lossy()
                .replace('\\', "/");
            if name.starts_with(".ryueda") || name.starts_with(".git") {
                continue;
            }
            if p.is_dir() {
                walk(root, &p, out);
            } else {
                out.insert(name, std::fs::read(&p).unwrap());
            }
        }
    }
    let mut out = BTreeMap::new();
    walk(root, root, &mut out);
    out
}

fn entries(root: &Path) -> Vec<Value> {
    agent(root, "activity.log", json!({"limit": 50}))["entries"]
        .as_array()
        .unwrap()
        .clone()
}

fn pin(w: &Window, reference: &str) -> Pin {
    let sc = w.scene.as_ref().unwrap();
    sc.pins
        .iter()
        .find(|p| p.reference == reference)
        .unwrap_or_else(|| panic!("no pin {reference}"))
        .clone()
}

/// Every drop of one part level with a joined pin of a part that stays, on
/// a sheet of `w`: `(part, moving pin, pin that stays, steps)`, the
/// shortest first.
fn level(w: &Window) -> Vec<(String, String, String, [i64; 2])> {
    let sc = w.scene.as_ref().unwrap();
    let mut out = Vec::new();
    for m in &sc.pins {
        for s in &sc.pins {
            if m.owner == s.owner || m.net.is_none() || m.net != s.net {
                continue;
            }
            let steps = ((s.at[1] - m.at[1]) / 1.27).round() as i64;
            if steps != 0 {
                let part = sc.owners[m.owner.unwrap()].reference.clone();
                out.push((part, m.reference.clone(), s.reference.clone(), [0, steps]));
            }
        }
    }
    out.sort_by_key(|(p, m, s, n)| (n[1].abs(), p.clone(), m.clone(), s.clone()));
    out
}

#[test]
fn a_part_dropped_level_with_its_neighbour_is_one_write_undone_as_one() {
    // The fixtures are made in one folder: one at a time.
    let _one = one_at_a_time();
    let root = breakout("drag-level");
    let mut w = opened(&root);
    let before = files(&root);
    let seen = entries(&root).len();
    // The first drop the layout takes: the sheet has no room for some,
    // which are refused and change nothing.
    let mut done = None;
    for (part, moving, still, steps) in level(&w) {
        w.start_drag(&part, pin(&w, &moving).at);
        // The pointer 0.4 of a step short: the pin draws it in.
        let at = [
            pin(&w, &moving).at[0],
            pin(&w, &still).at[1] - 0.4 * 1.27 * steps[1].signum() as f64,
        ];
        let o = w.drag.as_ref().expect("a drag").drag.offset(at, 8.0, false);
        assert_eq!(o.steps, steps, "{part} to {still}");
        w.drop_drag(o.steps);
        assert!(w.wait_until(WAIT, |w| w.drag.is_none() && w.idle()));
        if w.toasts.shown().iter().any(|t| t.text == "Move") {
            assert_eq!(files(&root), before, "a refused drop writes nothing");
            w = opened(&root);
            continue;
        }
        done = Some((moving, still));
        break;
    }
    let (moving, still) = done.expect("a part that can be lined up");
    assert_eq!(pin(&w, &moving).at[1], pin(&w, &still).at[1], "level");
    let after = files(&root);
    let moved: Vec<&String> = after
        .iter()
        .filter(|(k, v)| before.get(*k) != Some(v))
        .map(|(k, _)| k)
        .collect();
    let block = &w.scene.as_ref().unwrap().block;
    assert_eq!(moved, [&format!("blocks/{block}/layout.json")]);
    assert_eq!(after.len(), before.len(), "no file made or removed");
    let log = entries(&root);
    assert_eq!(log.len(), seen + 1, "one entry");
    assert!(log.iter().any(|e| e["method"] == "layout.place"));
    // Undone by one undo, byte for byte.
    w.undo();
    assert!(w.wait_until(WAIT, |w| { w.idle() && files(&root) == before }));
}

#[test]
fn a_drop_after_the_agent_moved_the_sheet_is_refused_and_leaves_it() {
    // The fixtures are made in one folder: one at a time.
    let _one = one_at_a_time();
    let root = breakout("drag-conflict");
    let mut w = opened(&root);
    let block = w.scene.as_ref().unwrap().block.clone();
    let (part, _, _, steps) = level(&w).remove(0);
    w.start_drag(&part, [0.0, 0.0]);
    assert!(w.drag.is_some());
    // The agent writes; the window hasn't read of it when the person lets
    // go.
    let on: Vec<String> = w
        .scene
        .as_ref()
        .unwrap()
        .owners
        .iter()
        .filter(|o| o.kind == "component" && o.reference != part)
        .map(|o| o.reference.rsplit('/').next().unwrap().to_owned())
        .collect();
    let wrote = on.iter().any(|name| {
        ["left", "right", "up", "down"].iter().any(|side| {
            let before = files(&root);
            let out = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                agent(
                    &root,
                    "layout.place",
                    json!({"block": block, "moves": [format!("shift {name} {side} 1 alone")]}),
                )
            }));
            out.is_ok() && files(&root) != before
        })
    });
    assert!(wrote, "no part the agent could move");
    let agents = files(&root);
    w.drop_drag(steps);
    assert!(w.wait_until(WAIT, |w| w.drag.is_none() && w.idle()));
    let said: Vec<String> = w
        .toasts
        .shown()
        .iter()
        .filter(|t| t.text == "Move")
        .filter_map(|t| t.detail.clone())
        .collect();
    assert_eq!(said.len(), 1, "refused once: {said:?}");
    assert_eq!(files(&root), agents, "the agent's layout is untouched");
}

/// U2's ID is also the ID of the block's instance: the one pressed moves.
#[test]
fn a_part_whose_id_an_instance_has_too_is_the_one_moved() {
    // The fixtures are made in one folder: one at a time.
    let _one = one_at_a_time();
    let root = breakout("drag-same-id");
    let at = root.join("blocks/breakout/components");
    std::fs::rename(at.join("u2.json"), at.join("s1.json")).unwrap();
    agent(&root, "layout", json!({"block": "breakout"}));
    let places = || -> serde_json::Map<String, Value> {
        let text = std::fs::read(root.join("blocks/breakout/layout.json")).unwrap();
        let v: Value = serde_json::from_slice(&text).unwrap();
        v["placed"].as_object().unwrap().clone()
    };
    for (part, key) in [
        ("breakout/s1", "s1"),
        ("breakout/instance:s1", "instance:s1"),
    ] {
        let mut w = opened(&root);
        let before = places();
        w.start_drag(part, [0.0, 0.0]);
        w.drop_drag([1, 0]);
        assert!(w.wait_until(WAIT, |w| w.drag.is_none() && w.idle()));
        let after = places();
        let moved: Vec<&String> = before
            .iter()
            .filter(|(k, x)| after[*k]["at"] != x["at"])
            .map(|(k, _)| k)
            .collect();
        assert_eq!(moved, [key], "{part}");
    }
}
