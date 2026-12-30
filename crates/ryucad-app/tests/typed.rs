//! What someone typed outlives a change made meanwhile (#2540). A part's
//! revision covers `ryucad.json`, so adding a dependency refuses every save
//! made against the revision a form read. Each form is tried twice against
//! a real daemon: with a dependency added before Save, which must save, and
//! with someone's change to the same thing, which must be said and never
//! overwritten. The window is deaf where the order matters: it hears of the
//! change only from the refusal, as a busy one does.

mod common;

use common::{Project, ryucad};
use ryucad_app::core::edit::{Changed, Field, Form};
use ryucad_app::core::workspace::Workspace;
use serde_json::Value;
use std::sync::Arc;
use std::time::Duration;

const WAIT: Duration = Duration::from_secs(60);

fn open(p: &Project) -> Workspace {
    let mut ws = common::open_editing(&p.root, ryucad(), "Dana", Arc::new(|| {})).unwrap();
    assert!(ws.wait_until(WAIT, |ws| ws.idle()));
    ws
}

/// Someone adds a dependency the window hasn't heard of.
#[must_use]
fn dependency_added(p: &Project, ws: &mut Workspace) -> Project {
    ws.deaf = true;
    let (lib, url) = common::library();
    p.ok(&["deps", "add", &url]);
    lib
}

/// Waits for whatever Save started.
fn settled(ws: &mut Workspace) {
    assert!(ws.wait_until(WAIT, |ws| ws.idle()), "{}", ws.waiting_on());
}

fn listed(c: &Changed) -> (&str, &str, &str) {
    (&c.name, &c.theirs, &c.yours)
}

/// The window with the form of `p`'s cylinder `boss` open.
fn form_open(p: &Project) -> Workspace {
    let mut ws = open(p);
    ws.open_form(Some(("p".into(), "boss".into())));
    assert!(ws.wait_until(WAIT, |ws| ws.idle() && ws.forms.form.is_some()));
    ws
}

fn form(ws: &Workspace) -> &Form {
    ws.forms.form.as_ref().unwrap()
}

fn param<'a>(ws: &'a mut Workspace, name: &str) -> &'a mut Field {
    let form = ws.forms.form.as_mut().unwrap();
    form.params.iter_mut().find(|f| f.name == name).unwrap()
}

fn boss(p: &Project, name: &str) -> Value {
    p.ok(&["feature", "show", "p", "boss"])["params"][name]["value"].clone()
}

#[test]
fn a_features_value_is_saved_after_a_dependency_is_added() {
    let p = Project::new().with_part();
    let mut ws = form_open(&p);
    param(&mut ws, "radius").text = "4 mm".into();
    let _lib = dependency_added(&p, &mut ws);
    ws.save_form();
    settled(&mut ws);
    let f = form(&ws);
    assert!(!f.saving && !f.dirty(), "{f:?}");
    assert_eq!((f.error.as_ref(), f.changed.len()), (None, 0));
    assert_eq!(boss(&p, "radius"), "4 mm");
}

#[test]
fn a_features_value_is_saved_after_another_feature_changes() {
    let p = Project::new().with_part();
    let mut ws = form_open(&p);
    param(&mut ws, "radius").text = "4 mm".into();
    ws.deaf = true;
    p.ok(&["feature", "edit", "p", "base", "--param", "x=30"]);
    ws.save_form();
    settled(&mut ws);
    assert_eq!(boss(&p, "radius"), "4 mm");
    let base = p.ok(&["feature", "show", "p", "base"]);
    assert_eq!(base["params"]["x"]["value"], "30 mm");
}

/// Someone changed the same feature, elsewhere in it: nothing is saved
/// until the person has been told, and nothing they typed goes.
#[test]
fn a_change_elsewhere_in_the_feature_is_said_and_the_value_stays_typed() {
    let p = Project::new().with_part();
    let mut ws = form_open(&p);
    param(&mut ws, "radius").text = "4 mm".into();
    ws.deaf = true;
    p.ok(&["feature", "edit", "p", "boss", "--param", "height=9"]);
    ws.save_form();
    settled(&mut ws);
    assert_eq!(boss(&p, "radius"), "3 mm");
    assert_eq!(param(&mut ws, "radius").text, "4 mm");
    assert_eq!(param(&mut ws, "height").text, "9 mm");
    let f = form(&ws);
    assert!(f.dirty() && !f.saving);
    let said = &f.error.as_ref().expect("said").message;
    assert!(said.contains("boss changed after you opened it"), "{said}");
    // Applied again, on purpose, it is saved beside the other's change.
    ws.save_form();
    settled(&mut ws);
    assert_eq!(
        (boss(&p, "radius"), boss(&p, "height")),
        ("4 mm".into(), "9 mm".into())
    );
}

/// Two values typed, one of them changed by someone else: the other one
/// stays typed, and Keep mine puts the first back.
#[test]
fn a_clash_lists_its_value_and_keeps_the_others() {
    let p = Project::new().with_part();
    let mut ws = form_open(&p);
    param(&mut ws, "radius").text = "4 mm".into();
    param(&mut ws, "height").text = "7 mm".into();
    ws.deaf = true;
    p.ok(&["feature", "edit", "p", "boss", "--param", "radius=5"]);
    ws.save_form();
    settled(&mut ws);
    assert_eq!(
        (boss(&p, "radius"), boss(&p, "height")),
        ("5 mm".into(), "8 mm".into())
    );
    let changed: Vec<_> = form(&ws).changed.iter().map(listed).collect();
    assert_eq!(changed, [("radius", "5 mm", "4 mm")]);
    assert_eq!(param(&mut ws, "height").text, "7 mm");
    // What was listed outlives the readings after it.
    ws.deaf = false;
    p.ok(&["feature", "edit", "p", "base", "--param", "x=30"]);
    ws.wait_until(Duration::from_secs(2), |_| false);
    settled(&mut ws);
    assert_eq!(form(&ws).changed.len(), 1);
    ws.forms.form.as_mut().unwrap().keep_mine();
    assert_eq!(param(&mut ws, "radius").text, "4 mm");
    ws.save_form();
    settled(&mut ws);
    assert_eq!(
        (boss(&p, "radius"), boss(&p, "height")),
        ("4 mm".into(), "7 mm".into())
    );
}

#[test]
fn a_deleted_features_form_keeps_what_was_typed_and_says_so() {
    let p = Project::new().with_part();
    let mut ws = form_open(&p);
    param(&mut ws, "radius").text = "4 mm".into();
    ws.deaf = true;
    p.ok(&["feature", "delete", "p", "boss"]);
    ws.save_form();
    settled(&mut ws);
    assert_eq!(param(&mut ws, "radius").text, "4 mm");
    let f = form(&ws);
    assert!(f.error.is_some() && !f.saving);
}

/// Someone moved the instance by less than the form shows: said, and not
/// written over until it is applied again.
#[test]
fn a_move_too_small_to_show_isnt_written_over_unsaid() {
    let p = common::two_bolts();
    let mut ws = open(&p);
    ws.open_form(Some(("frame".into(), "b2".into())));
    assert!(ws.wait_until(WAIT, |ws| ws.idle() && ws.forms.form.is_some()));
    ws.forms.form.as_mut().unwrap().origin[0].text = "50 mm".into();
    ws.deaf = true;
    p.ok(&[
        "feature",
        "edit",
        "frame",
        "b2",
        "--origin",
        "40.00000000001,0,0",
    ]);
    let x = |p: &Project| {
        let b2 = p.ok(&["feature", "show", "frame", "b2"]);
        b2["pose"]["origin_m"][0].as_f64().unwrap()
    };
    let theirs = x(&p);
    assert_ne!(theirs, 0.04);
    ws.save_form();
    settled(&mut ws);
    assert_eq!(x(&p), theirs);
    assert_eq!(form(&ws).changed.len(), 1);
}

#[test]
fn a_dimension_is_saved_after_a_dependency_is_added() {
    let p = Project::new().with_sketch();
    let mut ws = open(&p);
    ws.open_dimension(Some(("p".into(), "s".into(), "d1".into())));
    assert!(ws.wait_until(WAIT, |ws| ws.idle() && ws.forms.dimension.is_some()));
    ws.forms.dimension.as_mut().unwrap().value.text = "30 mm".into();
    let _lib = dependency_added(&p, &mut ws);
    ws.save_dimension();
    settled(&mut ws);
    let f = ws.forms.dimension.as_ref().unwrap();
    assert!(!f.saving && !f.dirty() && f.error.is_none(), "{f:?}");
    let s = p.ok(&["feature", "show", "p", "s"]);
    assert_eq!(s["constraints"]["d1"]["value"]["value"], "30 mm");
}
