//! The Library tile against a real daemon (ryueda 19.E): the buck's
//! library listed, searched by a condition, a component chosen with its
//! previews, its maker's datasheet opened, and its where-used Show; and
//! a selected part's datasheets in Properties.

mod common;

use common::{agent, buck_board, daemon, gpu, one_at_a_time};
use eframe::egui;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use ryueda_app::core::library::Kind;
use ryueda_app::ui::app::App;
use serde_json::json;
use std::path::Path;
use std::time::{Duration, Instant};

const MAKER: &str = "https://maker.example/r47k.pdf";
const DISTRIBUTOR: &str = "https://dist.example/r47k.pdf";

fn window(root: &Path) -> Harness<'static, App> {
    let root = root.to_owned();
    Harness::builder()
        .with_size(egui::vec2(1400.0, 900.0))
        .wgpu()
        .build_eframe(move |cc| App::open(&cc.egui_ctx, &root, daemon()))
}

/// Steps frames until `done` holds, 60 s at most, saying where it was
/// going when it times out.
fn frames_to(h: &mut Harness<'static, App>, what: &str, done: impl Fn(&App) -> bool) {
    let end = Instant::now() + Duration::from_secs(60);
    while !done(h.state()) {
        assert!(
            Instant::now() < end,
            "the window never got {what}: toasts {:?}",
            texts(h.state())
        );
        h.step();
        std::thread::sleep(Duration::from_millis(20));
    }
    for _ in 0..4 {
        h.step();
    }
}

fn texts(a: &App) -> Vec<String> {
    a.opened()
        .map(|w| w.toasts.shown().iter().map(|t| t.text.clone()).collect())
        .unwrap_or_default()
}

/// The buck with a parameter on its 4.7 uF capacitor and both datasheets
/// on its 47k resistor (R1).
fn library_project(name: &str) -> std::path::PathBuf {
    let root = buck_board(name);
    agent(
        &root,
        "libcomp.edit",
        json!({"libcomp": "c_4_7uf", "parameters": {"capacitance": "4.7uF"}}),
    );
    agent(
        &root,
        "libcomp.edit",
        json!({"libcomp": "r_47k", "maker_datasheet": MAKER, "datasheet": DISTRIBUTOR}),
    );
    root
}

/// The window open on `root` with the Library tile showing this
/// project's library, every kind listed.
fn library_open(root: &Path) -> Harness<'static, App> {
    let mut h = window(root);
    frames_to(&mut h, "the navigator", |a| {
        a.opened()
            .is_some_and(|w| w.nav.boards_of("supply").next().is_some())
    });
    h.state_mut().opened_mut().unwrap().open_library();
    frames_to(&mut h, "the library", |a| {
        a.opened().is_some_and(|w| {
            w.library
                .libs
                .first()
                .is_some_and(|l| Kind::ALL.iter().all(|k| l.rows.contains_key(k)))
        })
    });
    h
}

#[test]
fn the_library_is_searched_and_a_datasheet_followed() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let root = library_project("library-search");
    let mut h = library_open(&root);
    // Every component listed under this project's library.
    assert!(h.query_by_label("47k").is_some(), "47k isn't listed");
    // A condition searched: only what meets it stays.
    let field = h.get_by_role_and_label(egui::accesskit::Role::TextInput, "Library search");
    field.click();
    field.type_text("capacitance=4.7uF");
    frames_to(&mut h, "the search's answer", |a| {
        a.opened().is_some_and(|w| w.library.found.is_some())
    });
    let found = h.state().opened().unwrap().library.found.clone().unwrap();
    assert_eq!(
        found.into_iter().collect::<Vec<_>>(),
        ["lib/self/libcomp/c_4_7uf"]
    );
    assert!(
        h.query_by_label("4.7uF").is_some(),
        "the capacitor isn't shown"
    );
    assert!(
        h.query_by_label("47k").is_none(),
        "the resistor is still shown"
    );
    // Cleared, then the resistor chosen: its page and previews.
    {
        let w = h.state_mut().opened_mut().unwrap();
        w.library.filter.query.clear();
        w.library_search();
    }
    h.step();
    h.get_by_label("47k").click();
    frames_to(&mut h, "the resistor's page", |a| {
        a.opened().is_some_and(|w| {
            let p = &w.library.page;
            p.show.is_some() && p.symbol.is_some() && p.footprint.is_some()
        })
    });
    assert_eq!(
        h.state().opened().unwrap().library.page.reference,
        "lib/self/libcomp/r_47k"
    );
    // The maker's datasheet first, opened by the app's opener (the
    // browser, here a record of it).
    let opened = std::sync::Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    let sink = opened.clone();
    h.state_mut().opener = Box::new(move |u| sink.lock().unwrap().push(u.to_owned()));
    h.get_by_label("Maker's datasheet").click();
    h.step();
    assert_eq!(*opened.lock().unwrap(), [MAKER]);
    assert!(h.query_by_label("Distributor's datasheet").is_some());
    // Where the design places it: R1, shown and selected.
    assert!(h.query_by_label("R1").is_some(), "R1 isn't listed as a use");
    // At rest: the previews move the page's rows as they come.
    frames_to(&mut h, "the page at rest", |a| {
        a.opened().is_some_and(|w| w.idle())
    });
    h.step();
    h.get_by_label("Show R1").click();
    frames_to(&mut h, "R1 selected", |a| {
        a.opened()
            .is_some_and(|w| w.selection.iter().any(|r| r.ends_with("r1")))
    });
}

#[test]
fn properties_link_a_parts_datasheets() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let root = library_project("library-properties");
    let mut h = window(&root);
    frames_to(&mut h, "the navigator", |a| {
        a.opened()
            .is_some_and(|w| w.nav.boards_of("supply").next().is_some())
    });
    h.state_mut().opened_mut().unwrap().go_to("buck/r1");
    frames_to(&mut h, "R1's properties", |a| {
        a.opened()
            .and_then(|w| w.props.as_ref())
            .is_some_and(|p| !p.links.is_empty())
    });
    assert_eq!(
        h.state().opened().unwrap().props.as_ref().unwrap().links,
        [
            ("Maker's datasheet".to_owned(), MAKER.to_owned()),
            ("Distributor's datasheet".to_owned(), DISTRIBUTOR.to_owned())
        ]
    );
    assert!(h.query_by_label("Maker's datasheet").is_some());
    // A long name is shortened in its strip, inside the window, and said
    // whole when pointed at (ryucad 59.F).
    let long = "Buck converter, 28 V in, 3 A, synchronous, 500 kHz, thermal pad";
    let w = h.state_mut().opened_mut().unwrap();
    w.props.as_mut().unwrap().title = Some(long.to_owned());
    h.run_steps(3);
    let r = h.get_by_label(long).rect();
    let width = h.ctx.content_rect().right();
    assert!(r.right() <= width && r.height() < 25.0, "{r:?} in {width}");
    h.hover_at(r.center());
    for _ in 0..40 {
        h.step();
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(h.query_all_by_label(long).count(), 2, "its hover says it");
    // A datasheet's button opens its address.
    let opened = std::sync::Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    let sink = opened.clone();
    h.state_mut().opener = Box::new(move |u| sink.lock().unwrap().push(u.to_owned()));
    h.get_by_label("Maker's datasheet").click();
    h.step();
    assert_eq!(*opened.lock().unwrap(), [MAKER]);
}

/// #2543: what arrives after a component's page is up (its footprint's
/// facts, its release, a preview's refusal) moves none of its buttons: a
/// click whose press and release fell either side of it was lost.
#[test]
fn a_page_filling_in_moves_no_button() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let root = library_project("library-still");
    let mut h = library_open(&root);
    h.get_by_label("47k").click();
    frames_to(&mut h, "the page at rest", |a| {
        a.opened()
            .is_some_and(|w| w.library.page.footprint.is_some() && w.idle())
    });
    // The page as it first comes up, then with all that comes later.
    let facts = {
        let p = &mut h.state_mut().opened_mut().unwrap().library.page;
        p.release = None;
        p.facts.take().expect("the footprint's facts")
    };
    h.run_steps(2);
    let labels = ["Show R1", "Maker's datasheet", "Distributor's datasheet"];
    let before = labels.map(|l| h.get_by_label(l).rect());
    let at = before[0].center();
    h.hover_at(at);
    h.drag_at(at);
    h.step();
    {
        let p = &mut h.state_mut().opened_mut().unwrap().library.page;
        p.facts = Some(facts);
        p.release = Some("released at B".into());
        p.error = Some(ryu_doc::error::Error::new(
            ryu_doc::error::Code::Internal,
            "the symbol can't be drawn",
        ));
    }
    h.step();
    assert_eq!(labels.map(|l| h.get_by_label(l).rect()), before);
    assert!(h.query_by_label("Release: released at B").is_some());
    h.drop_at(at);
    frames_to(&mut h, "R1 selected", |a| {
        a.opened()
            .is_some_and(|w| w.selection.iter().any(|r| r.ends_with("r1")))
    });
}

/// #2158: a write to the library runs the tile's search again. #2160: a
/// use's Show brings the Sheet tile in front of the Board's.
#[test]
fn a_search_follows_the_library_and_a_uses_show_brings_the_sheet() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let root = library_project("library-follows");
    let mut h = library_open(&root);
    {
        let w = h.state_mut().opened_mut().unwrap();
        w.library.filter.query = "resistance=47kohm".into();
        w.library_search();
    }
    frames_to(&mut h, "the search's answer", |a| {
        a.opened().is_some_and(|w| w.library.found.is_some())
    });
    let found = |a: &App| {
        a.opened()
            .unwrap()
            .library
            .found
            .clone()
            .unwrap_or_default()
    };
    assert!(found(h.state()).is_empty(), "{:?}", found(h.state()));
    agent(
        &root,
        "libcomp.edit",
        json!({"libcomp": "r_47k", "parameters": {"resistance": "47kohm"}}),
    );
    frames_to(&mut h, "the resistor found", |a| {
        found(a).contains("lib/self/libcomp/r_47k")
    });
    h.state_mut().opened_mut().unwrap().show_board("buck");
    frames_to(&mut h, "the board", |a| {
        a.opened()
            .and_then(|w| w.board.as_ref())
            .is_some_and(|b| b.scene.is_some())
    });
    assert!(h.query_by_label("Schematic sheet").is_none(), "behind it");
    h.get_by_label("47k").click();
    frames_to(&mut h, "the resistor's page", |a| {
        a.opened().is_some_and(|w| w.library.page.show.is_some())
    });
    // At rest: the previews move the page's rows as they come.
    frames_to(&mut h, "the page at rest", |a| {
        a.opened().is_some_and(|w| w.idle())
    });
    h.step();
    h.get_by_label("Show R1").click();
    frames_to(&mut h, "R1 selected", |a| {
        a.opened()
            .is_some_and(|w| w.selection.iter().any(|r| r.ends_with("r1")))
    });
    assert!(h.query_by_label("Schematic sheet").is_some(), "the Sheet");
}

/// #1969: a library whose folder isn't there says so in its row, not as
/// an empty library.
#[test]
fn a_missing_librarys_row_says_so() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let root = buck_board("library-missing");
    let at = root.join("ryueda.json");
    let mut v: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&at).unwrap()).unwrap();
    v["libraries"]["passives"] = json!({"path": "../passives"});
    std::fs::write(&at, serde_json::to_string(&v).unwrap()).unwrap();
    let h = library_open(&root);
    assert!(
        h.query_by_label_contains("no folder at ../passives")
            .is_some(),
        "the row doesn't say why"
    );
    assert!(texts(h.state()).is_empty(), "{:?}", texts(h.state()));
}
