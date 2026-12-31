//! The window against real daemons (design 938, Testing): the list over
//! the seeded catalogue, a search, a pick read by an agent, an agent's
//! show adopted, a finding's Show, Undo, an import arriving as one round,
//! a lost daemon found again, documents and a BOM that loops.

mod common;

use common::{agent, catalogue, cli, daemon, ecos, gpu, one_at_a_time, priced, released};
use eframe::egui;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use ryuplm_app::ui::app::App;
use serde_json::json;
use std::path::Path;
use std::time::{Duration, Instant};

fn window(root: &Path) -> Harness<'static, App> {
    let root = root.to_owned();
    Harness::builder()
        .with_size(egui::vec2(1400.0, 900.0))
        .wgpu()
        .build_eframe(move |cc| App::open(&cc.egui_ctx, &root, daemon()))
}

/// Steps frames until `done` holds, 30 s at most.
fn frames(h: &mut Harness<'static, App>, done: impl Fn(&App) -> bool) {
    let end = Instant::now() + Duration::from_secs(30);
    while !done(h.state()) {
        assert!(Instant::now() < end, "the window never got there");
        h.step();
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn loaded(h: &mut Harness<'static, App>, n: usize) {
    frames(h, |a| {
        a.opened()
            .is_some_and(|w| w.rows.total == Some(n) && !w.rows.rows.is_empty())
    });
}

/// The first row's item: `(id, number, name)`.
fn first(a: &App) -> (String, String, String) {
    let r = a.opened().unwrap().rows.get(0).unwrap();
    (
        r.id.clone(),
        r.number.clone(),
        r.name.clone().unwrap_or_default(),
    )
}

/// The band says what is open, at the window's right (ryucad 59.A).
#[test]
fn the_band_names_what_is_open() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let root = catalogue("band", 3);
    let mut h = window(&root);
    loaded(&mut h, 3);
    h.step();
    let name = root.file_name().unwrap().to_string_lossy();
    h.get_by_label(&name);
    assert_eq!(h.state().title(), format!("{name} — ryuplm"));
}

/// #1967: About's links open in the browser (here a record of it).
#[test]
fn abouts_links_open() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let root = catalogue("about-links", 3);
    let mut h = window(&root);
    loaded(&mut h, 3);
    let opened = std::sync::Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    let sink = opened.clone();
    h.state_mut().opener = Box::new(move |u| sink.lock().unwrap().push(u.to_owned()));
    h.state_mut().about = true;
    for _ in 0..3 {
        h.step();
    }
    h.get_by_label("Docs").click();
    h.step();
    h.step();
    assert_eq!(
        *opened.lock().unwrap(),
        ["https://github.com/Seiraiyu/ryucad#readme"]
    );
}

#[test]
fn the_list_reads_the_seeded_catalogue_and_searches() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let root = catalogue("list", 300);
    let mut h = window(&root);
    loaded(&mut h, 300);
    // Only the rows in view and those ahead were read.
    assert!(h.state().opened().unwrap().rows.rows.len() < 300);
    let (_, number, _) = first(h.state());
    let w = h.state_mut().opened_mut().unwrap();
    w.set_filter(ryuplm_app::core::rows::Filter {
        text: Some(number.clone()),
        ..Default::default()
    });
    frames(&mut h, |a| {
        a.opened().is_some_and(|w| {
            w.rows.get(0).is_some_and(|r| r.number == number) && w.rows.total < Some(300)
        })
    });
    // The Navigator's counts came in.
    frames(&mut h, |a| {
        a.opened()
            .is_some_and(|w| w.counts.get("count:all") == Some(&300))
    });
}

#[test]
fn a_pick_is_read_by_the_agent() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let root = catalogue("pick", 300);
    let mut h = window(&root);
    loaded(&mut h, 300);
    h.step();
    let (id, number, name) = first(h.state());
    h.get_by_label(format!("{number} {name}").trim()).click();
    frames(&mut h, |a| {
        a.opened()
            .is_some_and(|w| w.selection == [format!("item/{id}")])
    });
    let end = Instant::now() + Duration::from_secs(5);
    loop {
        h.step();
        let got = agent(&root, "selection.get", json!({}));
        if got["selection"] == json!([format!("item/{id}")]) {
            assert_eq!(got["objects"][0]["number"], number.as_str());
            break;
        }
        assert!(Instant::now() < end, "the agent never saw the pick: {got}");
        std::thread::sleep(Duration::from_millis(20));
    }
    // The pick opened the item.
    frames(&mut h, |a| {
        a.opened()
            .and_then(|w| w.card.value.as_ref())
            .is_some_and(|c| c.id == id)
    });
}

#[test]
fn an_agent_s_show_is_adopted() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let root = catalogue("show", 300);
    let mut h = window(&root);
    loaded(&mut h, 300);
    // An own line, added by the agent (the seeded catalogue has none).
    let (id, child) = {
        let w = h.state().opened().unwrap();
        (
            w.rows.get(0).unwrap().id.clone(),
            w.rows.get(1).unwrap().id.clone(),
        )
    };
    let added = agent(
        &root,
        "bom.add",
        json!({"item": id, "child": child, "quantity": "2"}),
    );
    let line = (
        id.clone(),
        added["line"].as_str().expect("a line").to_owned(),
    );
    let (id, l) = line;
    let a = agent(
        &root,
        "view.show",
        json!({"ref": format!("item/{id}/line/{l}")}),
    );
    assert_eq!(a["shown"].as_array().unwrap().len(), 1, "{a}");
    frames(&mut h, |a| {
        a.opened().is_some_and(|w| {
            w.item.as_deref() == Some(id.as_str())
                && w.tab.as_deref() == Some("bom")
                && w.selection == [format!("item/{id}/line/{l}")]
        })
    });
    assert!(ryu_app::shell::is_open(&h.state().tree, "bom"));
    // With Follow what agents show off, the next show isn't adopted.
    h.state_mut().opened_mut().unwrap().follow_shows = false;
    let other = h.state().opened().unwrap().rows.get(5).unwrap().id.clone();
    agent(&root, "view.show", json!({"ref": format!("item/{other}")}));
    for _ in 0..20 {
        h.step();
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(
        h.state().opened().unwrap().item.as_deref(),
        Some(id.as_str())
    );
}

#[test]
fn a_finding_s_show_selects_what_it_names() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let root = catalogue("finding", 300);
    let mut h = window(&root);
    loaded(&mut h, 300);
    let a = h.state_mut();
    ryu_app::shell::open(&ryuplm_app::ui::tiles::SPEC, &mut a.tree, "findings");
    frames(&mut h, |a| {
        a.opened()
            .and_then(|w| w.findings.value.as_ref())
            .is_some_and(|f| f.iter().any(|f| f.reference().is_some()))
    });
    h.step();
    let want = h
        .state()
        .opened()
        .unwrap()
        .findings
        .value
        .as_ref()
        .unwrap()
        .iter()
        .find_map(|f| f.reference())
        .unwrap();
    let k = h
        .state()
        .opened()
        .unwrap()
        .findings
        .value
        .as_ref()
        .unwrap()
        .iter()
        .position(|f| f.reference().is_some())
        .unwrap();
    h.query_all_by_label("Show").nth(k).unwrap().click();
    frames(&mut h, |a| {
        a.opened().is_some_and(|w| w.selection == [want.clone()])
    });
}

#[test]
fn undo_takes_the_newest_change() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let root = catalogue("undo", 300);
    let mut h = window(&root);
    loaded(&mut h, 300);
    let (id, _, name) = first(h.state());
    let a = h.state_mut();
    ryu_app::shell::open(&ryuplm_app::ui::tiles::SPEC, &mut a.tree, "activity");
    agent(
        &root,
        "item.edit",
        json!({"item": id, "name": "Renamed by the agent"}),
    );
    frames(&mut h, |a| {
        a.opened()
            .and_then(|w| w.activity.value.as_ref())
            .is_some_and(|e| e.iter().any(|e| e.undo))
    });
    h.step();
    h.get_by_label("Undo agent edited").click();
    let end = Instant::now() + Duration::from_secs(10);
    loop {
        h.step();
        let v = cli(&root, &["item", "show", &id]);
        if v["item"]["name"].as_str().unwrap_or_default() == name {
            break;
        }
        assert!(Instant::now() < end, "never undone: {v}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// #2162: a toast's Undo undoes the change the toast names, though a newer
/// one could be undone, and goes with its toast: pressed again, it can't
/// take an older change nobody named.
#[test]
fn a_toasts_undo_takes_only_the_changes_it_names() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let root = catalogue("undo-toast", 300);
    let mut h = window(&root);
    loaded(&mut h, 300);
    let ids: Vec<String> = (0..3)
        .map(|i| h.state().opened().unwrap().rows.get(i).unwrap().id.clone())
        .collect();
    let rename = |id: &str, name: &str| {
        agent(&root, "item.edit", json!({"item": id, "name": name}));
    };
    let name = |id: &str| cli(&root, &["item", "show", id])["item"]["name"].clone();
    let toasts = |a: &App| a.opened().map_or(0, |w| w.toasts.shown().len());
    let was = name(&ids[1]);
    // More than a batch (a second) apart: a toast each.
    let gap = || std::thread::sleep(Duration::from_millis(1100));
    // An older change, whose toast is closed: never to be touched.
    rename(&ids[0], "Older");
    frames(&mut h, |a| toasts(a) == 1);
    let id = h.state().opened().unwrap().toasts.shown()[0].id;
    h.state_mut().opened_mut().unwrap().toasts.close(id);
    gap();
    rename(&ids[1], "Named");
    frames(&mut h, |a| toasts(a) == 1);
    gap();
    rename(&ids[2], "Newest");
    frames(&mut h, |a| toasts(a) == 2);
    // The older toast's Undo first (the upper one).
    let settle = |h: &mut Harness<'static, App>| h.run_steps(4);
    let undo = |h: &Harness<'static, App>| {
        h.query_all_by_label("Undo")
            .map(|n| n.rect().center())
            .min_by(|a, b| a.y.total_cmp(&b.y))
            .unwrap()
    };
    let press = |h: &mut Harness<'static, App>, at: egui::Pos2| {
        h.event(egui::Event::PointerMoved(at));
        for pressed in [true, false] {
            h.event(egui::Event::PointerButton {
                pos: at,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            });
        }
        h.step();
    };
    settle(&mut h);
    let at = undo(&h);
    press(&mut h, at);
    frames(&mut h, |a| toasts(a) == 1);
    frames(&mut h, |_| name(&ids[1]) == was);
    assert_eq!(name(&ids[2]), json!("Newest"), "not the newest");
    // The last toast's, pressed twice.
    settle(&mut h);
    let at = undo(&h);
    press(&mut h, at);
    press(&mut h, at);
    frames(&mut h, |a| toasts(a) == 0);
    frames(&mut h, |_| name(&ids[2]) != json!("Newest"));
    settle(&mut h);
    assert_eq!(name(&ids[0]), json!("Older"));
}

#[test]
fn an_import_arriving_as_one_change_is_one_round() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let root = catalogue("import", 300);
    agent(&root, "settings.edit", json!({"class": "part"}));
    let mut csv = String::from("ID,Number,Name\n");
    // 2,000 rows: the window's rule holds for any size, and seeded IDs
    // (RYUPLM_ID_SEED) make a large import slow to seed (tests/bar.rs).
    for k in 0..2_000 {
        csv += &format!("{k},P-{k:06},Part {k}\n");
    }
    let src = root.join("master.csv");
    std::fs::write(&src, &csv).unwrap();
    std::fs::create_dir_all(root.join("imports")).unwrap();
    std::fs::write(
        root.join("imports/erp.json"),
        ryuplm::canonical::to_string(&json!({"format": 1, "kind": "ryuplm.import",
            "reader": {"type": "csv"}, "key": "ID",
            "fields": {"number": {"from": "Number"}, "name": {"from": "Name"}}, "class": "part"})),
    )
    .unwrap();
    let mut h = window(&root);
    loaded(&mut h, 300);
    for t in ["findings", "changes", "imports", "activity"] {
        let a = h.state_mut();
        ryu_app::shell::open(&ryuplm_app::ui::tiles::SPEC, &mut a.tree, t);
        h.step();
    }
    frames(&mut h, |a| a.opened().is_some_and(|w| w.idle()));
    let before = h.state().opened().unwrap().asks.clone();
    agent(
        &root,
        "import.run",
        json!({"name": "erp", "file": src.display().to_string()}),
    );
    frames(&mut h, |a| {
        a.opened()
            .is_some_and(|w| w.counts.get("count:all") == Some(&2_300))
    });
    frames(&mut h, |a| a.opened().is_some_and(|w| w.idle()));
    let after = &h.state().opened().unwrap().asks;
    for (k, n) in after {
        let was = before.get(k).copied().unwrap_or(0);
        assert!(
            n - was <= 2,
            "{k} was asked {} times for one import",
            n - was
        );
    }
    assert_eq!(h.state().opened().unwrap().rows.total, Some(2_300));
}

#[test]
fn a_lost_daemon_is_found_again() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let root = catalogue("lost", 300);
    let mut h = window(&root);
    loaded(&mut h, 300);
    let out = std::process::Command::new(common::ryuplm_exe())
        .current_dir(&root)
        .args(["daemon", "stop"])
        .output()
        .unwrap();
    assert!(out.status.success());
    frames(&mut h, |a| a.opened().is_some_and(|w| w.lost));
    frames(&mut h, |a| {
        a.opened()
            .is_some_and(|w| !w.lost && w.rows.total == Some(300))
    });
}

#[test]
fn a_document_opens_through_the_opener() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let root = common::write("documents", ryuplm::testing::documents("app", 300, 20));
    // A Git-stored document whose bytes read, and an item naming it.
    let listed = cli(&root, &["document", "list"]);
    let (doc, item, size) = listed["documents"]
        .as_array()
        .unwrap()
        .iter()
        .find_map(|d| {
            let id = d["id"].as_str()?;
            let s = cli(&root, &["document", "show", id]);
            (s["document"]["storage"] == "git" && s["faults"].as_array()?.is_empty())
                .then(|| {
                    Some((
                        id.to_owned(),
                        s["items"][0]["id"].as_str()?.to_owned(),
                        s["document"]["file"]["size"].as_u64()?,
                    ))
                })
                .flatten()
        })
        .expect("a readable Git-stored document named by an item");
    #[cfg(unix)]
    let said = common::fake_opener();
    let mut h = window(&root);
    frames(&mut h, |a| {
        a.opened().is_some_and(|w| w.rows.total.is_some())
    });
    let a = h.state_mut();
    a.opened_mut().unwrap().open_item(Some(item.clone()));
    ryu_app::shell::open(&ryuplm_app::ui::tiles::SPEC, &mut a.tree, "documents");
    frames(&mut h, |a| {
        a.opened()
            .and_then(|w| w.doc_cards.get(&doc))
            .is_some_and(|g| g.value.is_some())
    });
    h.step();
    let number = h.state().opened().unwrap().doc_cards[&doc]
        .value
        .as_ref()
        .unwrap()
        .number
        .clone();
    h.get_by_label(&format!("Open {number}")).click();
    // The opener is a shell script: its bytes are checked on Unix only.
    #[cfg(not(unix))]
    let _ = size;
    #[cfg(unix)]
    {
        let end = Instant::now() + Duration::from_secs(10);
        while !said.exists() {
            h.step();
            assert!(Instant::now() < end, "the opener never ran");
            std::thread::sleep(Duration::from_millis(20));
        }
        let path = std::fs::read_to_string(&said).unwrap();
        assert_eq!(std::fs::metadata(path.trim()).unwrap().len(), size);
    }
    // Every document: the list, searched.
    let w = h.state_mut().opened_mut().unwrap();
    w.set_docs(true, &number);
    frames(&mut h, |a| {
        a.opened()
            .and_then(|w| w.documents.value.as_ref())
            .is_some_and(|d| d.iter().any(|d| d.number == number))
    });
}

#[test]
fn the_documents_tab_shown_first_lists_the_opened_item_s_own() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let root = common::write(
        "documents-first",
        ryuplm::testing::documents("app", 300, 20),
    );
    let listed = cli(&root, &["document", "list"]);
    let (doc, item) = listed["documents"]
        .as_array()
        .unwrap()
        .iter()
        .find_map(|d| {
            let id = d["id"].as_str()?;
            let s = cli(&root, &["document", "show", id]);
            Some((id.to_owned(), s["items"][0]["id"].as_str()?.to_owned()))
        })
        .expect("a document named by an item");
    let mut h = window(&root);
    frames(&mut h, |a| {
        a.opened().is_some_and(|w| w.rows.total.is_some())
    });
    // The tab first, with no item open: every document.
    ryu_app::shell::open(
        &ryuplm_app::ui::tiles::SPEC,
        &mut h.state_mut().tree,
        "documents",
    );
    frames(&mut h, |a| {
        a.opened().is_some_and(|w| w.documents.value.is_some())
    });
    let w = h.state().opened().unwrap();
    assert!(w.docs_listing() && !w.docs_all, "listed, not chosen");
    // Then an item: its own documents, read card by card.
    h.state_mut()
        .opened_mut()
        .unwrap()
        .open_item(Some(item.clone()));
    frames(&mut h, |a| {
        a.opened()
            .and_then(|w| w.doc_cards.get(&doc))
            .is_some_and(|g| g.value.is_some())
    });
    h.step();
    let w = h.state().opened().unwrap();
    assert!(!w.docs_listing(), "the item's own documents, not every one");
    assert!(!w.docs_all);
}

#[test]
fn a_bom_that_loops_opens_without_end() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    // A's own line names B and B's names A, as a hand edit or a merge
    // leaves (writes refuse it); C's names itself.
    let mut files = ryuplm::testing::catalogue("loop", 40);
    let items: Vec<(String, String)> = files
        .keys()
        .filter_map(|p| {
            let id = p
                .strip_prefix("items/")?
                .split('/')
                .nth(1)?
                .strip_suffix(".json")?;
            Some((p.clone(), id.to_owned()))
        })
        .take(3)
        .collect();
    let [(pa, a), (pb, b), (pc, c)] = &items[..] else {
        panic!("three item files")
    };
    for (path, child) in [(pa, b), (pb, a), (pc, c)] {
        let mut item: serde_json::Value = serde_json::from_slice(&files[path]).unwrap();
        item["bom"] = json!([{"line": "0000000000001", "item": child, "quantity": "1"}]);
        files.insert(
            path.clone(),
            ryuplm::canonical::to_string(&item).into_bytes(),
        );
    }
    let root = common::write("loop", files);
    let mut h = window(&root);
    frames(&mut h, |a| {
        a.opened().is_some_and(|w| w.rows.total.is_some())
    });
    let st = h.state_mut();
    st.opened_mut().unwrap().open_item(Some(a.clone()));
    ryu_app::shell::open(&ryuplm_app::ui::tiles::SPEC, &mut st.tree, "bom");
    let bom = |h: &Harness<'static, App>| {
        h.state()
            .opened()
            .and_then(|w| w.bom.value.clone())
            .filter(|b| !b.is_empty())
    };
    let end = Instant::now() + Duration::from_secs(30);
    while bom(&h).is_none() {
        assert!(Instant::now() < end, "A's BOM never came");
        h.step();
        std::thread::sleep(Duration::from_millis(20));
    }
    h.step();
    let b_title = bom(&h).unwrap()[0].title();
    // B's lines: A, which is above them.
    h.get_by_label(&format!("Lines of {b_title}")).click();
    frames(&mut h, |w| {
        w.opened()
            .and_then(|w| w.children.get(b))
            .is_some_and(|g| g.value.is_some())
    });
    for _ in 0..3 {
        h.step();
    }
    let a_title = h.state().opened().unwrap().children[b]
        .value
        .as_ref()
        .unwrap()[0]
        .title();
    assert!(
        h.query_by_label(&format!("Lines of {a_title}")).is_none(),
        "A under B is drawn with no lines of its own"
    );
    // C under itself, at the top: no lines either.
    h.state_mut()
        .opened_mut()
        .unwrap()
        .open_item(Some(c.clone()));
    let end = Instant::now() + Duration::from_secs(30);
    while !bom(&h).is_some_and(|l| l[0].child.as_deref() == Some(&format!("item/{c}"))) {
        assert!(Instant::now() < end, "C's BOM never came");
        h.step();
        std::thread::sleep(Duration::from_millis(20));
    }
    for _ in 0..3 {
        h.step();
    }
    let c_title = bom(&h).unwrap()[0].title();
    assert!(h.query_by_label(&format!("Lines of {c_title}")).is_none());
}

#[test]
fn the_compliance_navigator_filters_items() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let root = priced("navigator-compliance", 200);
    let mut h = window(&root);
    loaded(&mut h, 200);
    h.state_mut().opened_mut().unwrap().set_today("2026-06-15");
    frames(&mut h, |a| {
        a.opened()
            .is_some_and(|w| !ryuplm_app::core::window::regulations(&w.counts).is_empty())
    });
    h.step();
    let n = {
        let w = h.state().opened().unwrap();
        ryuplm_app::core::window::statuses(&w.counts, "rohs")
            .into_iter()
            .find(|(s, _)| s == "unknown")
            .expect("the seed leaves some rohs unknown")
            .1
    };
    h.get_by_label(&format!("rohs unknown ({n})")).click();
    frames(&mut h, |a| {
        a.opened().is_some_and(|w| {
            w.rows.filter.compliance.as_deref() == Some("rohs:unknown")
                && w.rows.current()
                && w.rows.total == Some(n)
        })
    });
    // The list's filter reached the daemon's view, as every filter does.
    let me = h.state().opened().unwrap().me().to_owned();
    let end = Instant::now() + Duration::from_secs(10);
    loop {
        h.step();
        let p = agent(&root, "participant.list", json!({}));
        if p["participants"]
            .as_array()
            .into_iter()
            .flatten()
            .any(|p| p["id"] == me.as_str() && p["list"]["compliance"] == "rohs:unknown")
        {
            break;
        }
        assert!(
            Instant::now() < end,
            "the view never carried the filter: {p}"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn a_compliance_finding_s_show_selects_its_item() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let root = priced("finding-compliance", 200);
    let mut h = window(&root);
    loaded(&mut h, 200);
    h.state_mut().opened_mut().unwrap().set_today("2026-06-15");
    let a = h.state_mut();
    ryu_app::shell::open(&ryuplm_app::ui::tiles::SPEC, &mut a.tree, "findings");
    let ours = |f: &ryuplm_app::core::lists::Finding| {
        f.code.starts_with("compliance_") && f.reference().is_some()
    };
    frames(&mut h, |a| {
        a.opened()
            .and_then(|w| w.findings.value.as_ref())
            .is_some_and(|f| f.iter().any(ours))
    });
    h.step();
    let findings = h.state().opened().unwrap().findings.value.clone().unwrap();
    // Every finding has its Show, enabled or not: the k-th is this one's.
    let k = findings.iter().position(ours).unwrap();
    let want = findings[k].reference().unwrap();
    // Far down the list (the seed's other findings sort first): scrolled
    // to, then clicked.
    h.query_all_by_label("Show").nth(k).unwrap().scroll_to_me();
    for _ in 0..4 {
        h.step();
    }
    h.query_all_by_label("Show").nth(k).unwrap().click();
    frames(&mut h, |a| {
        a.opened().is_some_and(|w| w.selection == [want.clone()])
    });
}

#[test]
fn the_bom_tab_sums_its_costs() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let root = priced("bom-costs", 200);
    let mut h = window(&root);
    loaded(&mut h, 200);
    let a = h.state_mut();
    ryu_app::shell::open(&ryuplm_app::ui::tiles::SPEC, &mut a.tree, "bom");
    // An item whose BOM is priced, as an agent finds it.
    let rows = agent(&root, "item.list", json!({"limit": 200}));
    let parent = rows["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["id"].as_str().unwrap().to_owned())
        .find(|id| {
            agent(
                &root,
                "bom.get",
                json!({"item": id, "cost": true, "rolled": true}),
            )["sum"]["currencies"]
                .as_object()
                .is_some_and(|c| !c.is_empty())
        })
        .expect("some item's BOM is priced");
    h.state_mut().opened_mut().unwrap().open_item(Some(parent));
    frames(&mut h, |a| {
        a.opened()
            .and_then(|w| w.bom_sum.as_ref())
            .is_some_and(|s| s.priced())
    });
    h.step();
    h.step();
    let cur = h
        .state()
        .opened()
        .unwrap()
        .bom_sum
        .as_ref()
        .unwrap()
        .currencies[0]
        .0
        .clone();
    h.get_by_label(&format!("Sum {cur}"));
}

/// The first item of `root` whose `compliance.show` at 2026-06-15 has a
/// regulation for which `pick` finds something: `(id, found)`.
fn standing_with(
    root: &Path,
    pick: impl Fn(&serde_json::Value) -> Option<String>,
) -> (String, String) {
    let rows = agent(root, "item.list", json!({"limit": 200}));
    rows["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["id"].as_str().unwrap().to_owned())
        .find_map(|id| {
            let v = agent(
                root,
                "compliance.show",
                json!({"item": id, "as_of": "2026-06-15"}),
            );
            v["regulations"]
                .as_array()
                .into_iter()
                .flatten()
                .find_map(&pick)
                .map(|f| (id.clone(), f))
        })
        .expect("the seed has one")
}

/// #1320: a representation's Open comes first in its row, and the row
/// doesn't carry the project's 32-character hash, so at the default size
/// Open isn't pushed off the Item tile.
#[test]
fn a_representation_s_open_leads_its_row() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let root = catalogue("rep-open", 20);
    let item = &cli(&root, &["item", "list", "--limit", "1"])["items"][0];
    let (id, number) = (
        item["id"].as_str().unwrap().to_owned(),
        item["number"].as_str().unwrap().to_owned(),
    );
    let project = "0123456789abcdef0123456789abcdef";
    cli(
        &root,
        &["item", "link", &number, "ryucad", project, "bracket"],
    );
    let mut h = window(&root);
    loaded(&mut h, 20);
    h.state_mut()
        .opened_mut()
        .unwrap()
        .open_item(Some(id.clone()));
    frames(&mut h, |a| {
        a.opened()
            .and_then(|w| w.card.value.as_ref())
            .is_some_and(|c| c.id == id && !c.links.is_empty())
    });
    for _ in 0..3 {
        h.step();
    }
    let open = h.get_by_label("Open").rect();
    let row = h.get_by_label("ryucad bracket").rect();
    assert!(
        open.right() <= row.left(),
        "Open {open:?} before the row's text {row:?}"
    );
    assert!(
        h.query_by_label_contains(project).is_none(),
        "the hash isn't drawn in the row"
    );
    assert!(
        h.query_by_label("not found").is_some(),
        "the project's folder, or that it wasn't found"
    );
}

#[test]
fn the_item_tile_s_show_selects_an_unknown_child_and_open_waits_for_the_card() {
    use egui_kittest::kittest::NodeT;
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let root = priced("item-compliance", 200);
    let mut h = window(&root);
    loaded(&mut h, 200);
    h.state_mut().opened_mut().unwrap().set_today("2026-06-15");
    // An unknown child one level down that is one of this catalogue's
    // items, under a regulation in scope (an out-of-scope block draws no
    // Show).
    let (parent, child) = standing_with(&root, |r| {
        if r["in_scope"] != true {
            return None;
        }
        r["unknown"]
            .as_array()?
            .iter()
            .find_map(|u| match u["path"].as_array()?.as_slice() {
                [one] => one.as_str().filter(|s| s.len() == 13).map(str::to_owned),
                _ => None,
            })
    });
    h.state_mut()
        .opened_mut()
        .unwrap()
        .open_item(Some(parent.clone()));
    frames(&mut h, |a| {
        a.opened()
            .and_then(|w| w.compliance.value.as_ref())
            .is_some_and(|s| !s.regs.is_empty())
    });
    h.step();
    // #1322: the path names the child by its number.
    let number = cli(&root, &["item", "show", &child])["item"]["number"]
        .as_str()
        .unwrap()
        .to_owned();
    let show = format!("Show {number}");
    h.get_by_label(&show).scroll_to_me();
    for _ in 0..4 {
        h.step();
    }
    h.get_by_label(&show).click();
    let want = format!("item/{child}");
    frames(&mut h, |a| {
        a.opened().is_some_and(|w| w.selection == [want.clone()])
    });

    // Evidence this catalogue holds: Open is enabled once its card is read.
    let (holder, doc) = standing_with(&root, |r| {
        if r["in_scope"] != true {
            return None;
        }
        r["evidence"].as_array()?.iter().find_map(|e| {
            e["document"]
                .as_str()
                .filter(|d| !d.contains(':'))
                .map(str::to_owned)
        })
    });
    h.state_mut()
        .opened_mut()
        .unwrap()
        .open_item(Some(holder.clone()));
    frames(&mut h, |a| {
        a.opened().is_some_and(|w| {
            w.item.as_deref() == Some(holder.as_str())
                && w.doc_cards.get(&doc).is_some_and(|g| g.value.is_some())
        })
    });
    h.step();
    h.step();
    let open = h
        .query_all_by(|n| n.label().is_some_and(|l| l.starts_with("Open CERT-")))
        .next()
        .expect("an evidence Open");
    assert!(
        !open.accesskit_node().is_disabled(),
        "its card is read: Open is enabled"
    );
}

/// Waits for the open window's ECO list, then its ECO tile's card.
fn eco_opened(h: &mut Harness<'static, App>, id: &str) {
    frames(h, |a| {
        a.opened().is_some_and(|w| {
            w.eco.as_deref() == Some(id) && w.eco_card.value.as_ref().is_some_and(|c| c.id == id)
        })
    });
    h.step();
    h.step();
}

#[test]
fn the_ecos_tab_lists_and_opens_an_eco() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let root = ecos("ecos-tab", 200, 40);
    let mut h = window(&root);
    loaded(&mut h, 200);
    let a = h.state_mut();
    ryu_app::shell::open(&ryuplm_app::ui::tiles::SPEC, &mut a.tree, "ecos");
    frames(&mut h, |a| {
        a.opened()
            .and_then(|w| w.ecos.value.as_ref())
            .is_some_and(|e| e.len() == 40)
    });
    h.step();
    // The Navigator's Implemented filters the tab.
    let rows = h.state().opened().unwrap().ecos.value.clone().unwrap();
    let implemented = rows.iter().filter(|r| r.state == "implemented").count();
    assert!(
        implemented > 0 && implemented < 40,
        "some resolved: {implemented}"
    );
    h.get_by_label(&format!("Implemented ECOs ({implemented})"))
        .click();
    frames(&mut h, |a| {
        a.opened()
            .is_some_and(|w| w.eco_group.as_deref() == Some("implemented"))
    });
    h.step();
    // A row picked: the ECO opens, and an agent reads the pick and view.
    let r = rows
        .iter()
        .find(|r| r.state == "implemented")
        .unwrap()
        .clone();
    h.get_by_label(&format!(
        "{} {} {} {}",
        r.number, r.title, r.priority, r.state
    ))
    .click();
    eco_opened(&mut h, &r.id);
    assert!(ryu_app::shell::is_open(&h.state().tree, "eco"));
    frames(&mut h, |_| {
        agent(&root, "selection.get", json!({}))["selection"] == json!([format!("eco/{}", r.id)])
    });
    frames(&mut h, |_| {
        agent(&root, "view.get", json!({}))["view"]["eco"] == json!(r.id)
    });
    // An affected item's Show opens it.
    let e = h.state().opened().unwrap().eco_card.value.clone().unwrap();
    let first = e
        .affected
        .iter()
        .find(|x| x.reference().is_some())
        .unwrap()
        .clone();
    h.get_by_label(&format!("Show {}", first.title())).click();
    frames(&mut h, |a| {
        a.opened()
            .is_some_and(|w| w.item.as_deref() == Some(first.part.as_str()))
    });
    // A parent's Show, when the impact names one in this catalogue.
    frames(&mut h, |a| {
        a.opened().and_then(|w| w.impact.value.as_ref()).is_some()
    });
    h.step();
    let parent = h
        .state()
        .opened()
        .unwrap()
        .impact
        .value
        .clone()
        .unwrap()
        .into_iter()
        .flat_map(|i| i.parents)
        .next();
    if let Some(p) = parent {
        h.get_by_label(&format!("Show {}", p.number)).click();
        frames(&mut h, |a| {
            a.opened()
                .is_some_and(|w| w.item.as_deref() == Some(p.item.as_str()))
        });
    }
}

#[test]
fn an_agent_s_show_of_an_eco_is_adopted() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let root = ecos("eco-show", 200, 10);
    let mut h = window(&root);
    loaded(&mut h, 200);
    let first = agent(&root, "eco.list", json!({}))["ecos"][0].clone();
    let (id, number) = (
        first["id"].as_str().unwrap().to_owned(),
        first["number"].as_str().unwrap().to_owned(),
    );
    let a = agent(&root, "view.show", json!({"ref": format!("eco/{number}")}));
    assert_eq!(a["eco"], json!(id));
    eco_opened(&mut h, &id);
    let w = h.state().opened().unwrap();
    assert_eq!(w.tab.as_deref(), Some("ecos"));
    assert_eq!(w.selection, [format!("eco/{id}")]);
    assert!(ryu_app::shell::is_open(&h.state().tree, "eco"));
}

#[test]
fn an_uncovered_change_shows_its_item_and_the_item_s_history() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let (root, one, two) = released("uncovered");
    let mut h = window(&root);
    loaded(&mut h, 2);
    let a = h.state_mut();
    ryu_app::shell::open(&ryuplm_app::ui::tiles::SPEC, &mut a.tree, "findings");
    frames(&mut h, |a| {
        a.opened()
            .and_then(|w| w.findings.value.as_ref())
            .is_some_and(|f| f.iter().any(|f| f.code == "eco_uncovered"))
    });
    h.step();
    let findings = h.state().opened().unwrap().findings.value.clone().unwrap();
    let shown: Vec<_> = findings
        .iter()
        .filter(|f| f.reference().is_some())
        .collect();
    let k = shown
        .iter()
        .position(|f| f.code == "eco_uncovered")
        .unwrap();
    let want = shown[k].reference().unwrap();
    h.query_all_by_label("Show").nth(k).unwrap().click();
    frames(&mut h, |a| {
        a.opened().is_some_and(|w| {
            w.selection == [want.clone()]
                && Some(format!("item/{}", w.item.clone().unwrap_or_default()))
                    == Some(want.clone())
        })
    });
    // BRK-1's History: ECO-00001, implemented on the fixed day.
    frames(&mut h, |a| {
        a.opened()
            .and_then(|w| w.history.value.as_ref())
            .is_some_and(|r| r.iter().any(|r| r.eco == one))
    });
    let row = h.state().opened().unwrap().history.value.clone().unwrap()[0].clone();
    assert_eq!(
        row.date.as_deref(),
        Some("2026-01-01"),
        "common::git's dates"
    );
    h.step();
    h.get_by_label(&format!("Show {}", row.number)).click();
    eco_opened(&mut h, &one);
    // The open ECO covers BRK-2: the ECO tile says so.
    h.state_mut()
        .opened_mut()
        .unwrap()
        .open_eco(Some(two.clone()));
    eco_opened(&mut h, &two);
    frames(&mut h, |a| {
        a.opened()
            .and_then(|w| w.coverage.value.as_ref())
            .is_some_and(|c| c.covered_by(&two).any(|x| x.number == "BRK-2"))
    });
}

#[test]
fn an_eco_finding_s_show_opens_the_eco() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let (root, _, two) = released("eco-finding");
    // An override naming a row that didn't change: eco_row_unknown, about
    // ECO-00002's entry for BRK-2.
    cli(
        &root,
        &[
            "eco",
            "row",
            &two,
            "BRK-2",
            "own:0000000000000",
            "--stock",
            "scrap",
            "--wip",
            "scrap",
            "--field",
            "use_as_is",
        ],
    );
    let mut h = window(&root);
    loaded(&mut h, 2);
    let a = h.state_mut();
    ryu_app::shell::open(&ryuplm_app::ui::tiles::SPEC, &mut a.tree, "findings");
    frames(&mut h, |a| {
        a.opened()
            .and_then(|w| w.findings.value.as_ref())
            .is_some_and(|f| f.iter().any(|f| f.eco.as_deref() == Some(two.as_str())))
    });
    h.step();
    let findings = h.state().opened().unwrap().findings.value.clone().unwrap();
    let shown: Vec<_> = findings
        .iter()
        .filter(|f| f.reference().is_some())
        .collect();
    let k = shown
        .iter()
        .position(|f| f.eco.as_deref() == Some(two.as_str()))
        .unwrap();
    h.query_all_by_label("Show").nth(k).unwrap().click();
    eco_opened(&mut h, &two);
}

#[cfg(unix)]
#[test]
fn an_eco_s_supporting_document_opens() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let root = common::write("eco-docs", ryuplm::testing::documents("app", 300, 20));
    // A Git-stored document whose bytes read, attached to a new ECO.
    let doc = cli(&root, &["document", "list"])["documents"]
        .as_array()
        .unwrap()
        .iter()
        .find_map(|d| {
            let id = d["id"].as_str()?;
            let s = cli(&root, &["document", "show", id]);
            (s["document"]["storage"] == "git" && s["faults"].as_array()?.is_empty()).then(|| {
                (
                    id.to_owned(),
                    s["document"]["number"].as_str().unwrap().to_owned(),
                )
            })
        })
        .expect("a readable Git-stored document");
    let e = cli(
        &root,
        &[
            "eco",
            "create",
            "--title",
            "With a report",
            "--number",
            "ECO-00001",
        ],
    )["eco"]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    cli(&root, &["eco", "attach", &e, &doc.0]);
    let said = common::fake_opener();
    let mut h = window(&root);
    frames(&mut h, |a| {
        a.opened().is_some_and(|w| w.rows.total.is_some())
    });
    h.state_mut()
        .opened_mut()
        .unwrap()
        .open_eco(Some(e.clone()));
    eco_opened(&mut h, &e);
    frames(&mut h, |a| {
        a.opened()
            .and_then(|w| w.doc_cards.get(&doc.0))
            .is_some_and(|g| g.value.is_some())
    });
    h.step();
    h.get_by_label(&format!("Open {} (supporting)", doc.1))
        .click();
    let end = Instant::now() + Duration::from_secs(10);
    while !said.exists() {
        h.step();
        assert!(Instant::now() < end, "the opener never ran");
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// The person closes the window: whether it closed, or stayed for a write.
fn close(h: &mut Harness<'static, App>) -> bool {
    let id = egui::ViewportId::ROOT;
    h.input_mut()
        .viewports
        .entry(id)
        .or_default()
        .events
        .push(egui::ViewportEvent::Close);
    h.step();
    closed(h)
}

/// Whether the last frame let the window close.
fn closed(h: &Harness<'static, App>) -> bool {
    let commands = &h.output().viewport_output[&egui::ViewportId::ROOT].commands;
    !commands.contains(&egui::ViewportCommand::CancelClose)
}

const CLOSING: &str = "RYUPLM_TEST_CLOSING";

/// The person sends an undo, closes the window, and does `then` once asked.
/// Prints `asked` when asked, and its process ends as a real window's
/// does. Not a test of its own: the tests below run it.
#[test]
fn a_window_that_closes() {
    let Some(given) = std::env::var_os(CLOSING) else {
        return;
    };
    let given = given.into_string().unwrap();
    let [root, run, then] = given.split('\n').collect::<Vec<_>>()[..] else {
        panic!("{given}");
    };
    let _one = one_at_a_time();
    common::shared();
    // The daemon and the lock of the test that runs this.
    // SAFETY: before any thread of this process's own reads it.
    unsafe { std::env::set_var("RYUPLM_RUNTIME_DIR", run) };
    let mut h = window(Path::new(root));
    loaded(&mut h, 30);
    let a = h.state_mut();
    ryu_app::shell::open(&ryuplm_app::ui::tiles::SPEC, &mut a.tree, "activity");
    frames(&mut h, |a| {
        a.opened()
            .and_then(|w| w.activity.value.as_ref())
            .is_some_and(|e| e.iter().any(|e| e.undo))
    });
    h.state_mut().opened_mut().unwrap().undo();
    // Long enough for the daemon to have it.
    std::thread::sleep(Duration::from_millis(300));
    let mut went = close(&mut h);
    let end = Instant::now() + Duration::from_secs(20);
    while !went {
        assert!(Instant::now() < end, "never closed");
        h.step();
        if h.query_by_label(ryu_app::closing::TITLE).is_some() {
            println!("\nasked");
            if then == "leave" {
                h.get_by_label(&ryu_app::closing::leave(1)).click();
                h.step();
            }
        }
        let root = &h.output().viewport_output[&egui::ViewportId::ROOT];
        went = root.commands.contains(&egui::ViewportCommand::Close) && close(&mut h);
        std::thread::sleep(Duration::from_millis(20));
    }
    std::process::exit(0);
}

/// An item renamed, then [`a_window_that_closes`] with the catalogue's lock
/// held by this process until it says `until` or has gone: whether it asked, and
/// whether its undo was made.
fn closes(name: &str, then: &str, until: &str) -> (bool, bool) {
    use std::io::BufRead;
    let root = ryuplm_app::core::link::find_root(&catalogue(name, 30)).unwrap();
    let rows = cli(&root, &["item", "list"]);
    let id = rows["items"][0]["id"].as_str().unwrap().to_owned();
    let named = || cli(&root, &["item", "show", &id])["item"]["name"].clone();
    let was = named();
    agent(&root, "item.edit", json!({"item": id, "name": "Changed"}));
    assert_eq!(named(), "Changed");
    let held = ryu_session::lock::try_take::<ryuplm::Plm>(&root, "import.run").unwrap();
    let mut held = Some(held.expect("nobody else has it"));
    let run = std::env::var("RYUPLM_RUNTIME_DIR").unwrap();
    let mut child = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "a_window_that_closes", "--nocapture"])
        .env(CLOSING, format!("{}\n{run}\n{then}", root.display()))
        .stdout(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let mut asked = false;
    for line in std::io::BufReader::new(child.stdout.take().unwrap()).lines() {
        let line = line.unwrap();
        asked |= line == "asked";
        if line == until {
            held = None;
        }
    }
    assert!(child.wait().unwrap().success());
    // The daemon sees that the window has gone, then the lock is free.
    std::thread::sleep(Duration::from_millis(500));
    drop(held);
    std::thread::sleep(Duration::from_secs(1));
    (asked, named() == was)
}

/// #2628: an undo sent just before the window closes, while another process
/// has the catalogue's lock. The window says it isn't saved and waits, and
/// closes by itself once it is.
#[test]
fn a_window_waits_for_an_edit_sent_just_before_it_closes() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    assert_eq!(closes("closing", "wait", "asked"), (true, true));
}

/// The other choice: the window closes, and the undo isn't made later.
#[test]
fn a_window_closed_anyway_loses_what_it_said_it_would() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    assert_eq!(closes("closing-anyway", "leave", "never"), (true, false));
}
