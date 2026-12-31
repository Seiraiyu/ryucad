//! What someone typed outlives a change made meanwhile (#2540). A part's
//! revision covers `ryucad.json`, so adding a dependency refuses every save
//! made against the revision a form read. Each form is tried twice against
//! a real daemon: with a dependency added before Save, which must save, and
//! with someone's change to the same thing, which must be said and never
//! overwritten. The window is deaf where the order matters: it hears of the
//! change only from the refusal, as a busy one does.

mod common;

use common::{Project, ryucad};
use ryucad_app::core::drawings::Pick;
use ryucad_app::core::edit::{Changed, Field, Form};
use ryucad_app::core::mover::Grip;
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

/// Only what Apply sent is saved when it is sent again: a value half typed
/// since stays in its field.
#[test]
fn what_is_typed_after_apply_isnt_saved_with_it() {
    let p = Project::new().with_part();
    let mut ws = form_open(&p);
    param(&mut ws, "radius").text = "4 mm".into();
    let _lib = dependency_added(&p, &mut ws);
    ws.save_form();
    param(&mut ws, "height").text = "1".into();
    settled(&mut ws);
    assert_eq!(
        (boss(&p, "radius"), boss(&p, "height")),
        ("4 mm".into(), "8 mm".into())
    );
    assert_eq!(param(&mut ws, "height").text, "1");
    let f = form(&ws);
    assert!(f.dirty() && !f.saving && f.changed.is_empty(), "{f:?}");
}

/// The same while a save that works is on its way, a value typed over
/// since among them.
#[test]
fn what_is_typed_during_a_save_stays_typed() {
    let p = Project::new().with_part();
    let mut ws = form_open(&p);
    param(&mut ws, "radius").text = "4".into();
    ws.save_form();
    param(&mut ws, "height").text = "12 mm".into();
    settled(&mut ws);
    assert_eq!(
        (boss(&p, "radius"), boss(&p, "height")),
        ("4 mm".into(), "8 mm".into())
    );
    assert_eq!(param(&mut ws, "height").text, "12 mm");
    // What was sent reads as the file wrote it, and isn't typed any more.
    assert!(!param(&mut ws, "radius").dirty());
    ws.save_form();
    param(&mut ws, "height").text = "13 mm".into();
    settled(&mut ws);
    assert_eq!(boss(&p, "height"), "12 mm");
    assert_eq!(param(&mut ws, "height").text, "13 mm");
}

/// #2570: the value a form first read, typed back after Apply, stays typed
/// over what was saved, refused first or not, in every form.
#[test]
fn an_old_value_typed_back_during_a_save_stays_typed() {
    let p = Project::new().with_part();
    let mut ws = form_open(&p);
    for (refused, old, sent) in [(true, "3 mm", "4 mm"), (false, "4 mm", "5 mm")] {
        assert_eq!(param(&mut ws, "radius").read, old);
        param(&mut ws, "radius").text = sent.into();
        let _lib = refused.then(|| dependency_added(&p, &mut ws));
        ws.save_form();
        param(&mut ws, "radius").text = old.into();
        settled(&mut ws);
        assert_eq!(boss(&p, "radius"), sent);
        let f = param(&mut ws, "radius");
        assert_eq!((&*f.read, &*f.text), (sent, old));
        assert!(form(&ws).dirty() && form(&ws).changed.is_empty());
        param(&mut ws, "radius").text = sent.into();
    }
    drop(ws);

    p.ok(&["param", "set", "--project", "wall=4 mm"]);
    let mut ws = equations_open(&p);
    let i = type_row(&mut ws, "4 mm", "6 mm");
    ws.save_equation(i);
    let row = |ws: &mut Workspace, text: Option<&str>| {
        let f = &mut ws.parameters.equations.as_mut().unwrap().rows[i].field;
        if let Some(t) = text {
            f.text = t.into();
        }
        (f.read.clone(), f.text.clone())
    };
    row(&mut ws, Some("4 mm"));
    settled(&mut ws);
    assert_eq!(parameter(&p, "--project", "wall"), "6 mm");
    assert_eq!(row(&mut ws, None), ("6 mm".into(), "4 mm".into()));
}

#[test]
fn an_old_value_typed_back_in_a_panel_or_a_dimension_stays_typed() {
    let p = Project::new().with_sketch();
    let mut ws = params_open(&p);
    let old = width(&mut ws).read.clone();
    width(&mut ws).text = "30 mm".into();
    ws.save_params();
    width(&mut ws).text = old.clone();
    settled(&mut ws);
    assert_eq!(parameter(&p, "p", "width"), "30 mm");
    let w = width(&mut ws);
    assert_eq!((&*w.read, &*w.text), ("30 mm", &*old));

    ws.open_dimension(Some(("p".into(), "s".into(), "d1".into())));
    assert!(ws.wait_until(WAIT, |ws| ws.idle() && ws.forms.dimension.is_some()));
    fn value(ws: &mut Workspace) -> &mut Field {
        &mut ws.forms.dimension.as_mut().unwrap().value
    }
    let old = value(&mut ws).read.clone();
    value(&mut ws).text = "31 mm".into();
    ws.save_dimension();
    value(&mut ws).text = old.clone();
    settled(&mut ws);
    let f = value(&mut ws);
    assert_eq!((&*f.read, &*f.text), ("31 mm", &*old));
    drop(ws);

    let p = Project::new().with_drawing();
    let mut ws = tolerance_typed(&p);
    let old = ws.drawings.form.as_ref().unwrap().value.read.clone();
    ws.drawings.form.as_mut().unwrap().value.text = "0.2 mm".into();
    ws.save_drawing_dimension();
    ws.drawings.form.as_mut().unwrap().value.text = old.clone();
    settled(&mut ws);
    assert_eq!(dimension(&p)["tolerance"]["symmetric"], "0.2 mm");
    let f = &ws.drawings.form.as_ref().unwrap().value;
    assert_eq!((&*f.read, &*f.text), ("0.2 mm", &*old));
}

/// Applying another value doesn't answer the banner.
#[test]
fn a_banner_stays_when_another_value_is_applied() {
    let p = Project::new().with_part();
    let mut ws = form_open(&p);
    param(&mut ws, "radius").text = "4 mm".into();
    ws.deaf = true;
    p.ok(&["feature", "edit", "p", "boss", "--param", "radius=5"]);
    ws.save_form();
    settled(&mut ws);
    assert_eq!(form(&ws).changed.len(), 1);
    param(&mut ws, "height").text = "7 mm".into();
    ws.save_form();
    settled(&mut ws);
    assert_eq!(
        (boss(&p, "radius"), boss(&p, "height")),
        ("5 mm".into(), "7 mm".into())
    );
    let changed: Vec<_> = form(&ws).changed.iter().map(listed).collect();
    assert_eq!(changed, [("radius", "5 mm", "4 mm")]);
    // Typing over it and applying that does.
    param(&mut ws, "radius").text = "6 mm".into();
    ws.save_form();
    settled(&mut ws);
    assert_eq!(boss(&p, "radius"), "6 mm");
    assert_eq!(form(&ws).changed.len(), 0);
}

/// Another feature chosen right after Apply: what was applied is saved all
/// the same, or said, and the other's form is left alone.
#[test]
fn a_form_closed_before_its_answer_is_saved_or_said() {
    let p = Project::new().with_part();
    let mut ws = form_open(&p);
    param(&mut ws, "radius").text = "4 mm".into();
    let _lib = dependency_added(&p, &mut ws);
    ws.save_form();
    ws.open_form(Some(("p".into(), "base".into())));
    settled(&mut ws);
    assert_eq!(boss(&p, "radius"), "4 mm");
    assert_eq!(form(&ws).feature, "base");
    assert!(ws.errors.is_empty(), "{:?}", ws.errors);
    // With someone's change to the feature in the way, it is said.
    ws.open_form(Some(("p".into(), "boss".into())));
    settled(&mut ws);
    param(&mut ws, "radius").text = "6 mm".into();
    p.ok(&["feature", "edit", "p", "boss", "--param", "radius=5"]);
    ws.save_form();
    ws.open_form(Some(("p".into(), "base".into())));
    settled(&mut ws);
    assert_eq!(boss(&p, "radius"), "5 mm");
    let said = &ws.errors.last().expect("said").message;
    assert!(said.contains("wasn't saved"), "{said}");
    assert!(form(&ws).feature == "base" && form(&ws).error.is_none());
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

#[test]
fn what_is_typed_after_a_dimensions_apply_isnt_saved_with_it() {
    let p = Project::new().with_sketch();
    let mut ws = open(&p);
    ws.open_dimension(Some(("p".into(), "s".into(), "d1".into())));
    assert!(ws.wait_until(WAIT, |ws| ws.idle() && ws.forms.dimension.is_some()));
    let value = |p: &Project| {
        let s = p.ok(&["feature", "show", "p", "s"]);
        s["constraints"]["d1"]["value"]["value"].clone()
    };
    let text = |ws: &mut Workspace, t: &str| {
        ws.forms.dimension.as_mut().unwrap().value.text = t.into();
    };
    text(&mut ws, "30 mm");
    let _lib = dependency_added(&p, &mut ws);
    ws.save_dimension();
    text(&mut ws, "3");
    settled(&mut ws);
    assert_eq!(value(&p), "30 mm");
    let f = ws.forms.dimension.as_ref().unwrap();
    assert_eq!(
        (f.value.read.as_str(), f.value.text.as_str()),
        ("30 mm", "3")
    );
    assert!(!f.saving && f.changed.is_none(), "{f:?}");
    // And when nothing refuses it.
    text(&mut ws, "35 mm");
    ws.save_dimension();
    text(&mut ws, "36 mm");
    settled(&mut ws);
    assert_eq!(value(&p), "35 mm");
    let f = ws.forms.dimension.as_ref().unwrap();
    assert_eq!(f.value.text, "36 mm");
}

/// A form closed and opened again before its refused save lands was never
/// typed in: it shows what was saved.
#[test]
fn a_form_opened_again_before_its_save_lands_shows_what_was_saved() {
    let p = Project::new().with_part();
    let mut ws = form_open(&p);
    param(&mut ws, "radius").text = "4 mm".into();
    let _lib = dependency_added(&p, &mut ws);
    ws.save_form();
    ws.open_form(Some(("p".into(), "base".into())));
    ws.open_form(Some(("p".into(), "boss".into())));
    settled(&mut ws);
    assert_eq!(boss(&p, "radius"), "4 mm");
    let f = param(&mut ws, "radius");
    assert_eq!((&*f.read, &*f.text), ("4 mm", "4 mm"));

    let p = Project::new().with_sketch();
    let d1 = || Some(("p".into(), "s".into(), "d1".into()));
    let mut ws = open(&p);
    ws.open_dimension(d1());
    assert!(ws.wait_until(WAIT, |ws| ws.idle() && ws.forms.dimension.is_some()));
    ws.forms.dimension.as_mut().unwrap().value.text = "30 mm".into();
    let _lib = dependency_added(&p, &mut ws);
    ws.save_dimension();
    ws.open_dimension(None);
    ws.open_dimension(d1());
    settled(&mut ws);
    let f = &ws.forms.dimension.as_ref().unwrap().value;
    assert_eq!((&*f.read, &*f.text), ("30 mm", "30 mm"));
}

/// A parameter someone renamed: what was typed over it is listed, never
/// written under the old name. The feature reading it changed with it.
#[test]
fn a_renamed_parameter_is_said_in_the_panel_and_in_a_form() {
    let p = Project::new().with_part();
    p.ok(&["param", "set", "p", "r=3 mm"]);
    p.ok(&["feature", "edit", "p", "boss", "--param", "radius=r"]);
    let mut ws = form_open(&p);
    ws.show_params(Some("p"));
    assert!(ws.wait_until(WAIT, |ws| ws.idle() && ws.parameters.params.is_some()));
    param(&mut ws, "radius").text = "r * 2".into();
    ws.parameters.params.as_mut().unwrap().params[0].field.text = "5 mm".into();
    ws.deaf = true;
    p.ok(&["param", "rename", "p", "r", "half"]);
    ws.save_params();
    settled(&mut ws);
    let changed = &ws.parameters.params.as_ref().unwrap().changed;
    let changed: Vec<_> = changed.iter().map(listed).collect();
    assert_eq!(changed, [("r", "(deleted)", "5 mm")]);
    assert_eq!(parameter(&p, "p", "r"), Value::Null);
    assert_eq!(parameter(&p, "p", "half"), "3 mm");
    ws.save_form();
    settled(&mut ws);
    let changed: Vec<_> = form(&ws).changed.iter().map(listed).collect();
    assert_eq!(changed, [("radius", "half", "r * 2")]);
    assert_eq!(boss(&p, "radius"), "half");
}

#[test]
fn a_deleted_parameter_is_said_and_keep_mine_offers_it_again() {
    let p = Project::new().with_sketch();
    p.ok(&["param", "set", "p", "tall=9 mm"]);
    let mut ws = params_open(&p);
    {
        let panel = ws.parameters.params.as_mut().unwrap();
        let tall = panel.params.iter_mut().find(|r| r.field.name == "tall");
        tall.unwrap().field.text = "8 mm".into();
    }
    ws.deaf = true;
    p.ok(&["param", "delete", "p", "tall"]);
    ws.save_params();
    settled(&mut ws);
    assert_eq!(parameter(&p, "p", "tall"), Value::Null);
    let panel = ws.parameters.params.as_mut().unwrap();
    let changed: Vec<_> = panel.changed.iter().map(listed).collect();
    assert_eq!(changed, [("tall", "(deleted)", "8 mm")]);
    assert!(!panel.changed[0].gone, "it can be added again");
    panel.keep_mine();
    assert_eq!((&*panel.new_name, &*panel.new_value), ("tall", "8 mm"));
}

/// `width`'s expression in part `p`, or the project's `wall`.
fn parameter(p: &Project, scope: &str, name: &str) -> Value {
    let list = p.ok(&["param", "list", scope]);
    let rows = list["parameters"].as_array().unwrap();
    let row = rows.iter().find(|r| r["name"] == name);
    row.map_or(Value::Null, |r| r["value"].clone())
}

fn params_open(p: &Project) -> Workspace {
    let mut ws = open(p);
    ws.show_params(Some("p"));
    assert!(ws.wait_until(WAIT, |ws| ws.idle() && ws.parameters.params.is_some()));
    ws
}

fn width(ws: &mut Workspace) -> &mut Field {
    let p = ws.parameters.params.as_mut().unwrap();
    let mut fields = p.params.iter_mut().map(|r| &mut r.field);
    fields.find(|f| f.name == "width").unwrap()
}

#[test]
fn parameters_are_saved_after_a_dependency_is_added() {
    let p = Project::new().with_sketch();
    let mut ws = params_open(&p);
    width(&mut ws).text = "30 mm".into();
    {
        let panel = ws.parameters.params.as_mut().unwrap();
        panel.new_name = "depth".into();
        panel.new_value = "5 mm".into();
    }
    let _lib = dependency_added(&p, &mut ws);
    ws.save_params();
    settled(&mut ws);
    let panel = ws.parameters.params.as_ref().unwrap();
    assert!(!panel.saving && !panel.dirty() && panel.error.is_none());
    assert_eq!(parameter(&p, "p", "width"), "30 mm");
    assert_eq!(parameter(&p, "p", "depth"), "5 mm");
}

/// Two parameters typed, one changed by someone else, and a third being
/// added by a name someone took: only what clashes is listed.
#[test]
fn a_parameter_clash_keeps_the_others_and_never_writes_over_a_new_one() {
    let p = Project::new().with_sketch();
    p.ok(&["param", "set", "p", "tall=9 mm"]);
    let mut ws = params_open(&p);
    width(&mut ws).text = "30 mm".into();
    {
        let panel = ws.parameters.params.as_mut().unwrap();
        let tall = panel.params.iter_mut().find(|r| r.field.name == "tall");
        tall.unwrap().field.text = "8 mm".into();
        panel.new_name = "depth".into();
        panel.new_value = "5 mm".into();
    }
    ws.deaf = true;
    p.ok(&["param", "set", "p", "width=25 mm", "depth=6 mm"]);
    ws.save_params();
    settled(&mut ws);
    assert_eq!(parameter(&p, "p", "width"), "25 mm");
    assert_eq!(parameter(&p, "p", "depth"), "6 mm");
    let panel = ws.parameters.params.as_ref().unwrap();
    let changed: Vec<_> = panel.changed.iter().map(listed).collect();
    assert_eq!(
        changed,
        [("width", "25 mm", "30 mm"), ("depth", "6 mm", "5 mm")]
    );
    let tall = panel
        .params
        .iter()
        .find(|r| r.field.name == "tall")
        .unwrap();
    assert_eq!(tall.field.text, "8 mm");
}

fn equations_open(p: &Project) -> Workspace {
    let mut ws = open(p);
    ws.show_equations();
    assert!(ws.wait_until(WAIT, |ws| ws.idle() && ws.parameters.equations.is_some()));
    ws
}

/// Types `text` into the table's row reading `read`: its index.
fn type_row(ws: &mut Workspace, read: &str, text: &str) -> usize {
    let e = ws.parameters.equations.as_mut().unwrap();
    let i = e.rows.iter().position(|r| r.field.read == read).unwrap();
    e.rows[i].field.text = text.into();
    i
}

#[test]
fn an_equation_is_written_after_a_dependency_is_added() {
    let p = Project::new().with_part();
    p.ok(&["param", "set", "--project", "wall=4 mm"]);
    p.ok(&["feature", "edit", "p", "base", "--param", "x=wall * 3"]);
    let mut ws = equations_open(&p);
    let i = type_row(&mut ws, "wall * 3", "wall * 2");
    let _lib = dependency_added(&p, &mut ws);
    ws.save_equation(i);
    settled(&mut ws);
    let e = ws.parameters.equations.as_ref().unwrap();
    assert!(e.saving.is_none() && !e.dirty() && e.error.is_none());
    let base = p.ok(&["feature", "show", "p", "base"]);
    assert_eq!(base["params"]["x"]["value"], "wall * 2");
}

#[test]
fn a_new_project_parameter_is_added_after_a_dependency_is() {
    let p = Project::new().with_part();
    let mut ws = equations_open(&p);
    {
        let e = ws.parameters.equations.as_mut().unwrap();
        e.new_name = "gap".into();
        e.new_value = "1 mm".into();
    }
    let _lib = dependency_added(&p, &mut ws);
    ws.add_equation();
    settled(&mut ws);
    assert!(!ws.parameters.equations.as_ref().unwrap().dirty());
    assert_eq!(parameter(&p, "--project", "gap"), "1 mm");
}

/// The row typed in is gone: listed with what was typed, and marked so
/// that the banner offers no Keep mine, which would do nothing.
#[test]
fn a_deleted_row_is_listed_as_gone() {
    let p = Project::new().with_part();
    p.ok(&["param", "set", "--project", "wall=4 mm"]);
    let mut ws = equations_open(&p);
    let i = type_row(&mut ws, "4 mm", "6 mm");
    ws.deaf = true;
    p.ok(&["param", "delete", "--project", "wall"]);
    ws.save_equation(i);
    settled(&mut ws);
    assert_eq!(parameter(&p, "--project", "wall"), Value::Null);
    let e = ws.parameters.equations.as_mut().unwrap();
    let row = Changed {
        name: "project wall".into(),
        theirs: "(deleted)".into(),
        yours: "6 mm".into(),
        gone: true,
    };
    assert_eq!(e.changed, [row]);
    e.keep_mine();
    assert_eq!(e.changed.len(), 1, "what was typed isn't dropped");
}

/// The window hears of someone's change to the very row being typed: the
/// table follows, so it must say so, or the next Apply writes over it.
#[test]
fn a_row_changed_while_it_is_typed_is_said_before_it_can_be_written() {
    let p = Project::new().with_part();
    p.ok(&["param", "set", "--project", "wall=4 mm"]);
    let mut ws = equations_open(&p);
    type_row(&mut ws, "4 mm", "6 mm");
    p.ok(&["param", "set", "--project", "wall=5 mm"]);
    let follows = |ws: &Workspace| {
        let e = ws.parameters.equations.as_ref().unwrap();
        ws.idle() && e.rows[0].field.read == "5 mm"
    };
    assert!(ws.wait_until(WAIT, follows));
    let e = ws.parameters.equations.as_ref().unwrap();
    assert_eq!(
        (e.changed.len(), e.rows[0].field.text.as_str()),
        (1, "5 mm")
    );
    assert_eq!(
        (e.changed[0].theirs.as_str(), e.changed[0].yours.as_str()),
        ("5 mm", "6 mm")
    );
}

#[test]
fn a_property_is_saved_after_a_dependency_is_added() {
    let p = Project::new().with_part();
    p.ok(&["pdm", "init"]);
    p.ok(&["props", "set", "p", "number=100"]);
    let mut ws = open(&p);
    ws.show_props(Some("p"));
    assert!(ws.wait_until(WAIT, |ws| ws.idle() && ws.pdm.props.is_some()));
    {
        let props = ws.pdm.props.as_mut().unwrap();
        let number = props.props.iter_mut().find(|x| x.field.name == "number");
        number.unwrap().field.text = "101".into();
    }
    let _lib = dependency_added(&p, &mut ws);
    ws.save_props();
    settled(&mut ws);
    let props = ws.pdm.props.as_ref().unwrap();
    assert!(!props.saving && !props.dirty() && props.error.is_none());
    assert_eq!(
        p.ok(&["props", "show", "p"])["properties"][0]["value"],
        "101"
    );
}

/// The panel's Apply sends what is typed when it is pressed, the new row
/// too: what is typed since stays typed, refused or not.
#[test]
fn what_is_typed_after_the_panels_apply_isnt_saved_with_it() {
    let p = Project::new().with_sketch();
    p.ok(&["param", "set", "p", "tall=9 mm"]);
    let mut ws = params_open(&p);
    let tall = |ws: &mut Workspace| {
        let panel = ws.parameters.params.as_mut().unwrap();
        let i = panel.params.iter().position(|r| r.field.name == "tall");
        i.unwrap()
    };
    let i = tall(&mut ws);
    for refused in [true, false] {
        let (sent, since) = if refused {
            ("30 mm", "31 mm")
        } else {
            ("32 mm", "33 mm")
        };
        width(&mut ws).text = sent.into();
        let _lib = refused.then(|| dependency_added(&p, &mut ws));
        ws.save_params();
        width(&mut ws).text = since.into();
        let panel = ws.parameters.params.as_mut().unwrap();
        panel.params[i].field.text = "1".into();
        panel.new_name = "depth".into();
        settled(&mut ws);
        assert_eq!(parameter(&p, "p", "width"), sent);
        assert_eq!(parameter(&p, "p", "tall"), "9 mm");
        assert_eq!(parameter(&p, "p", "depth"), Value::Null);
        let w = width(&mut ws);
        assert_eq!((&*w.read, &*w.text), (sent, since));
        let panel = ws.parameters.params.as_mut().unwrap();
        assert!(!panel.saving && panel.changed.is_empty() && panel.error.is_none());
        assert_eq!(panel.params[i].field.text, "1");
        assert_eq!(panel.new_name, "depth");
        panel.params[i].field.text = "9 mm".into();
        panel.new_name.clear();
    }
}

/// Applying another parameter doesn't answer the banner.
#[test]
fn the_panels_banner_stays_when_another_parameter_is_applied() {
    let p = Project::new().with_sketch();
    let mut ws = params_open(&p);
    width(&mut ws).text = "30 mm".into();
    ws.deaf = true;
    p.ok(&["param", "set", "p", "width=25 mm"]);
    ws.save_params();
    settled(&mut ws);
    {
        let panel = ws.parameters.params.as_mut().unwrap();
        assert_eq!(panel.changed.len(), 1);
        panel.new_name = "depth".into();
        panel.new_value = "5 mm".into();
    }
    ws.save_params();
    settled(&mut ws);
    assert_eq!(parameter(&p, "p", "depth"), "5 mm");
    let panel = ws.parameters.params.as_ref().unwrap();
    let changed: Vec<_> = panel.changed.iter().map(listed).collect();
    assert_eq!(changed, [("width", "25 mm", "30 mm")]);
    assert!(panel.new_name.is_empty() && panel.new_value.is_empty());
}

/// Only the row applied is written, as it was then.
#[test]
fn what_is_typed_after_a_rows_apply_isnt_saved_with_it() {
    let p = Project::new().with_part();
    p.ok(&["param", "set", "--project", "wall=4 mm"]);
    let mut ws = equations_open(&p);
    let i = type_row(&mut ws, "4 mm", "6 mm");
    for (refused, sent, since) in [(true, "6 mm", "6"), (false, "7 mm", "8 mm")] {
        ws.parameters.equations.as_mut().unwrap().rows[i].field.text = sent.into();
        let _lib = refused.then(|| dependency_added(&p, &mut ws));
        ws.save_equation(i);
        {
            let e = ws.parameters.equations.as_mut().unwrap();
            e.rows[i].field.text = since.into();
            e.new_name = "gap".into();
            e.new_value = "1 mm".into();
        }
        settled(&mut ws);
        assert_eq!(parameter(&p, "--project", "wall"), sent);
        assert_eq!(parameter(&p, "--project", "gap"), Value::Null);
        let e = ws.parameters.equations.as_ref().unwrap();
        let f = &e.rows[i].field;
        assert_eq!((&*f.read, &*f.text), (sent, since));
        assert!(e.saving.is_none() && e.changed.is_empty() && e.error.is_none());
        assert_eq!((&*e.new_name, &*e.new_value), ("gap", "1 mm"));
    }
    // The new parameter the same: another begun once it was applied stays.
    ws.add_equation();
    ws.parameters.equations.as_mut().unwrap().new_name = "gap2".into();
    settled(&mut ws);
    assert_eq!(parameter(&p, "--project", "gap"), "1 mm");
    assert_eq!(parameter(&p, "--project", "gap2"), Value::Null);
    assert_eq!(ws.parameters.equations.as_ref().unwrap().new_name, "gap2");
}

#[test]
fn what_is_typed_after_the_propertys_apply_isnt_saved_with_it() {
    let p = Project::new().with_part();
    p.ok(&["pdm", "init"]);
    p.ok(&["props", "set", "p", "number=100"]);
    let mut ws = open(&p);
    ws.show_props(Some("p"));
    assert!(ws.wait_until(WAIT, |ws| ws.idle() && ws.pdm.props.is_some()));
    fn number(ws: &mut Workspace) -> &mut Field {
        let props = &mut ws.pdm.props.as_mut().unwrap().props;
        let mut fields = props.iter_mut().map(|x| &mut x.field);
        fields.find(|f| f.name == "number").unwrap()
    }
    for (refused, sent, since) in [(true, "101", "10"), (false, "102", "103")] {
        number(&mut ws).text = sent.into();
        let _lib = refused.then(|| dependency_added(&p, &mut ws));
        ws.save_props();
        number(&mut ws).text = since.into();
        settled(&mut ws);
        let shown = p.ok(&["props", "show", "p"]);
        assert_eq!(shown["properties"][0]["value"], sent);
        let f = number(&mut ws);
        assert_eq!((&*f.read, &*f.text), (sent, since));
        let props = ws.pdm.props.as_ref().unwrap();
        assert!(!props.saving && props.changed.is_empty() && props.error.is_none());
    }
}

/// The same for the panels: closed and opened again before what was
/// applied lands, they show it, with nothing to apply.
#[test]
fn a_panel_opened_again_before_its_save_lands_shows_what_was_saved() {
    let p = Project::new().with_sketch();
    p.ok(&["pdm", "init"]);
    p.ok(&["props", "set", "p", "number=100"]);
    p.ok(&["param", "set", "--project", "wall=4 mm"]);

    let mut ws = params_open(&p);
    width(&mut ws).text = "30 mm".into();
    let _lib = dependency_added(&p, &mut ws);
    ws.save_params();
    ws.show_params(None);
    ws.show_params(Some("p"));
    settled(&mut ws);
    assert_eq!(parameter(&p, "p", "width"), "30 mm");
    let w = width(&mut ws);
    assert_eq!((&*w.read, &*w.text), ("30 mm", "30 mm"));
    drop(ws);

    let mut ws = open(&p);
    ws.show_props(Some("p"));
    assert!(ws.wait_until(WAIT, |ws| ws.idle() && ws.pdm.props.is_some()));
    let number = |ws: &mut Workspace, text: Option<&str>| {
        let props = &mut ws.pdm.props.as_mut().unwrap().props;
        let f = props.iter_mut().find(|x| x.field.name == "number");
        let f = &mut f.unwrap().field;
        if let Some(t) = text {
            f.text = t.into();
        }
        (f.read.clone(), f.text.clone())
    };
    number(&mut ws, Some("101"));
    ws.deaf = true;
    p.ok(&["param", "set", "--project", "wall=5 mm"]);
    ws.save_props();
    ws.show_props(None);
    ws.show_props(Some("p"));
    settled(&mut ws);
    assert_eq!(number(&mut ws, None), ("101".into(), "101".into()));
}

/// Two bolts in assembly `frame`, its BOM shown, and `5` being typed as
/// the bolt's item number.
fn item_typed(p: &Project) -> (Workspace, String) {
    let mut ws = open(p);
    ws.load_bom();
    assert!(ws.wait_until(WAIT, |ws| ws.idle() && !ws.pdm.bom.tree.is_empty()));
    let line = ws.pdm.bom.tree[0].clone();
    ws.pdm.bom.edit(&line);
    ws.pdm.bom.editing.as_mut().unwrap().text = "5".into();
    (ws, line.part)
}

#[test]
fn an_item_number_is_set_after_a_dependency_is_added() {
    let p = common::two_bolts();
    let (mut ws, part) = item_typed(&p);
    let _lib = dependency_added(&p, &mut ws);
    ws.save_item();
    settled(&mut ws);
    assert_eq!(ws.pdm.bom.changed, None);
    assert!(ws.pdm.bom.editing.is_none() && !ws.pdm.bom.saving);
    let bom = p.ok(&["bom", "frame"]);
    let lines = bom["tree"]["children"].as_array().unwrap();
    let line = lines.iter().find(|l| l["part"] == part.as_str()).unwrap();
    assert_eq!(line["item"], 5, "{bom}");
}

#[test]
fn an_item_number_someone_changed_is_said_and_stays_typed() {
    let p = common::two_bolts();
    let (mut ws, part) = item_typed(&p);
    ws.deaf = true;
    p.ok(&["bom", "renumber", "frame", &format!("{part}=3")]);
    ws.save_item();
    settled(&mut ws);
    let said = ws.pdm.bom.changed.as_deref().expect("said");
    assert!(said.contains("is now 3 (you typed 5)"), "{said}");
    assert_eq!(ws.pdm.bom.editing.as_ref().unwrap().text, "5");
    assert!(!ws.pdm.bom.saving);
}

/// Two bolts in assembly `frame`, `b2` free at 40 mm along x.
fn bolts(p: &Project) -> Workspace {
    let mut ws = open(p);
    assert!(ws.wait_until(WAIT, |ws| ws.idle()
        && ws.model.middles("frame").contains_key("b2")));
    ws
}

/// Moves `b2` 20 mm along x: by the Move tool, or dragged and dropped.
fn moved_by(ws: &mut Workspace, tool: bool) {
    if tool {
        ws.start_move("frame", "b2").expect("b2 is free");
        ws.assembly.mover.as_mut().unwrap().grip = Some(Grip::Arrow(0));
        ws.type_move("20");
        ws.send_move();
    } else {
        ws.drag_to("frame", "b2", [0.02, 0.0, 0.0]);
        ws.drop_drag();
    }
}

fn origin(p: &Project) -> [f64; 3] {
    let b2 = p.ok(&["feature", "show", "frame", "b2"]);
    [0, 1, 2].map(|k| b2["pose"]["origin_m"][k].as_f64().unwrap())
}

fn along_x(p: &Project) -> f64 {
    origin(p)[0]
}

/// #2541: a move refused for a change to something else is made again: of
/// an instance as it was placed, and of turned ones, whose axes the
/// daemon's answers write to a different last bit.
#[test]
fn a_move_is_made_after_a_dependency_is_added() {
    let turns = [None, Some(("1,2,3", "37deg")), Some(("3,-1,2", "101deg"))];
    for (turn, tool) in turns.into_iter().flat_map(|t| [(t, true), (t, false)]) {
        let p = common::two_bolts();
        if let Some((axis, angle)) = turn {
            p.ok(&[
                "assembly", "move", "frame", "b2", "--axis", axis, "--angle", angle,
            ]);
        }
        let from = origin(&p);
        let mut ws = bolts(&p);
        let _lib = dependency_added(&p, &mut ws);
        moved_by(&mut ws, tool);
        settled(&mut ws);
        assert!(ws.errors.is_empty(), "{turn:?}: {:?}", ws.errors);
        let to = origin(&p);
        let far = [0, 1, 2].map(|k| to[k] - from[k]);
        let far = far.iter().map(|d| d * d).sum::<f64>().sqrt();
        assert!((far - 0.02).abs() < 1e-9, "{turn:?}: {from:?} to {to:?}");
    }
}

/// One of an instance someone else moved, or deleted, is said, and leaves
/// theirs.
#[test]
fn a_move_of_an_instance_someone_moved_is_said_and_leaves_theirs() {
    for tool in [true, false] {
        let p = common::two_bolts();
        let mut ws = bolts(&p);
        ws.deaf = true;
        p.ok(&["assembly", "move", "frame", "b2", "--translate", "0,5,0"]);
        moved_by(&mut ws, tool);
        settled(&mut ws);
        assert_eq!(ws.errors.len(), 1, "{:?}", ws.errors);
        let said = &ws.errors[0].message;
        assert_eq!(
            said,
            "b2 moved while you moved it, so your move wasn't made"
        );
        assert!(ws.model.preview.is_empty());
        assert!((along_x(&p) - 0.04).abs() < 1e-9);

        p.ok(&["feature", "delete", "frame", "b2"]);
        moved_by(&mut ws, tool);
        settled(&mut ws);
        let said = &ws.errors.last().unwrap().message;
        assert_eq!(said, "b2 is gone from frame, so your move wasn't made");
    }
}

/// `p`'s drawing `d` shown, its dimension's form open with a tolerance of
/// 0.2 mm typed over 0.1 mm.
fn tolerance_typed(p: &Project) -> Workspace {
    let mut ws = open(p);
    ws.open_drawing("p", "d");
    ws.show_drawings(Some("p"));
    assert!(ws.wait_until(WAIT, |ws| ws.idle() && ws.drawings.sheet.is_some()));
    ws.drawings.choose(Some(Pick::Annotation("d1".into())));
    ws.drawings.form.as_mut().unwrap().value.text = "0.2 mm".into();
    ws
}

fn dimension(p: &Project) -> Value {
    let file = std::fs::read_to_string(p.root.join("parts/p/drawings/d.json")).unwrap();
    serde_json::from_str::<Value>(&file).unwrap()["annotations"]["d1"].clone()
}

#[test]
fn a_drawings_dimension_is_written_after_a_dependency_is_added() {
    let p = Project::new().with_drawing();
    let mut ws = tolerance_typed(&p);
    let _lib = dependency_added(&p, &mut ws);
    ws.save_drawing_dimension();
    settled(&mut ws);
    assert_eq!(dimension(&p)["tolerance"]["symmetric"], "0.2 mm");
    assert_eq!(ws.drawings.note, None);
}

#[test]
fn a_drawings_dimension_someone_changed_is_said_and_stays_typed() {
    let p = Project::new().with_drawing();
    let mut ws = tolerance_typed(&p);
    ws.deaf = true;
    let ops = r#"[{"op": "set", "id": "d1", "fields": {"tolerance": {"symmetric": "0.3 mm"}}}]"#;
    p.ok(&["drawing", "edit", "p", "d", "--ops", ops]);
    ws.save_drawing_dimension();
    settled(&mut ws);
    assert_eq!(dimension(&p)["tolerance"]["symmetric"], "0.3 mm");
    let note = ws.drawings.note.as_deref().expect("said");
    assert!(note.contains("is now 0.3 mm (you typed 0.2 mm)"), "{note}");
    assert_eq!(ws.drawings.form.as_ref().unwrap().value.text, "0.2 mm");
}

/// Another drawing opened while a refused write waits for its drawing to be
/// read again: it isn't made, and nobody is said to have changed anything.
#[test]
fn a_refused_change_to_a_drawing_left_since_says_it_wasnt_saved() {
    let p = Project::new().with_drawing();
    p.ok(&["drawing", "create", "p", "e", "--name", "Other"]);
    let mut ws = tolerance_typed(&p);
    let _lib = dependency_added(&p, &mut ws);
    ws.save_drawing_dimension();
    let list = ws.drawings.list.as_ref().expect("listed");
    let other = list.entries.iter().find(|e| e.drawing == "e").unwrap();
    let sheet = other.sheets[0].0.clone();
    ws.choose_drawing("e", &sheet);
    settled(&mut ws);
    assert_eq!(ws.drawings.sheet.as_ref().unwrap().drawing, "e");
    let note = ws.drawings.note.as_deref().expect("said");
    assert!(note.contains("change to d wasn't saved"), "{note}");
    assert!(!note.contains("Someone"), "{note}");
    assert_eq!(dimension(&p)["tolerance"]["symmetric"], "0.1 mm");
    assert!(!ws.drawings.writing());
}

#[test]
fn a_mate_is_added_after_a_dependency_is() {
    let (p, top, foot) = common::plate_and_bolt();
    let mut ws = open(&p);
    let middles = |ws: &Workspace| ws.idle() && ws.model.middles("frame").len() == 2;
    assert!(ws.wait_until(WAIT, middles));
    ws.open_mate("frame", Some("pin"));
    ws.mate_pick(&foot).unwrap();
    ws.mate_pick(&top).unwrap();
    ws.assembly.mating.as_mut().unwrap().flip = true;
    ws.preview_mate();
    let addable = |ws: &Workspace| ws.assembly.mating.as_ref().is_some_and(|d| d.addable());
    assert!(ws.wait_until(WAIT, addable));
    let _lib = dependency_added(&p, &mut ws);
    ws.add_mate();
    settled(&mut ws);
    let features = p.ok(&["feature", "list", "frame"]).to_string();
    assert!(features.contains("\"mate\""), "{features}");
}

/// The number set is the one typed when it was applied; one typed since
/// stays typed, refused or not.
#[test]
fn an_item_number_typed_after_apply_stays_typed() {
    let p = common::two_bolts();
    let (mut ws, part) = item_typed(&p);
    for (refused, sent, since) in [(true, "5", "50"), (false, "6", "60")] {
        ws.pdm.bom.editing.as_mut().unwrap().text = sent.into();
        let _lib = refused.then(|| dependency_added(&p, &mut ws));
        ws.save_item();
        ws.pdm.bom.editing.as_mut().unwrap().text = since.into();
        settled(&mut ws);
        assert_eq!(ws.pdm.bom.changed, None);
        let e = ws.pdm.bom.editing.as_ref().expect("still typed");
        assert_eq!((e.was, &*e.text), (sent.parse().ok(), since));
        assert!(!ws.pdm.bom.saving);
        let bom = p.ok(&["bom", "frame"]);
        let lines = bom["tree"]["children"].as_array().unwrap();
        let line = lines.iter().find(|l| l["part"] == part.as_str()).unwrap();
        assert_eq!(line["item"].to_string(), sent, "{bom}");
    }
}

#[test]
fn what_is_typed_after_a_drawings_apply_stays_typed() {
    let p = Project::new().with_drawing();
    let mut ws = tolerance_typed(&p);
    for (refused, sent, since) in [(true, "0.2 mm", "0"), (false, "0.3 mm", "0.4 mm")] {
        ws.drawings.form.as_mut().unwrap().value.text = sent.into();
        let _lib = refused.then(|| dependency_added(&p, &mut ws));
        ws.save_drawing_dimension();
        let form = ws.drawings.form.as_mut().unwrap();
        form.value.text = since.into();
        form.precision.text = "1".into();
        settled(&mut ws);
        let d = dimension(&p);
        assert_eq!(d["tolerance"]["symmetric"], sent);
        assert_eq!(d["precision"], Value::Null);
        assert_eq!(ws.drawings.note, None);
        let form = ws.drawings.form.as_mut().expect("still open");
        assert_eq!((&*form.value.read, &*form.value.text), (sent, since));
        assert_eq!(form.precision.text, "1");
        form.precision.text = form.precision.read.clone();
    }
    // Nothing typed since: the form reads as the file, nothing to apply.
    ws.save_drawing_dimension();
    settled(&mut ws);
    assert_eq!(dimension(&p)["tolerance"]["symmetric"], "0.4 mm");
    let form = ws.drawings.form.as_ref();
    assert!(form.is_some_and(|f| !f.dirty() && f.value.read == "0.4 mm"));
}

/// Another dimension chosen and this one again before its save lands: its
/// form shows what was saved, with nothing to apply.
#[test]
fn a_drawings_form_opened_again_before_its_save_lands_shows_what_was_saved() {
    let p = Project::new().with_drawing();
    let mut ws = tolerance_typed(&p);
    let _lib = dependency_added(&p, &mut ws);
    ws.save_drawing_dimension();
    ws.drawings.choose(None);
    ws.drawings.choose(Some(Pick::Annotation("d1".into())));
    settled(&mut ws);
    assert_eq!(dimension(&p)["tolerance"]["symmetric"], "0.2 mm");
    let form = ws.drawings.form.as_ref().expect("open");
    assert_eq!((&*form.value.read, form.dirty()), ("0.2 mm", false));
}

/// Where the shown sheet has view `v1`.
fn view_at(ws: &Workspace) -> [f64; 2] {
    ws.drawings.sheet.as_ref().unwrap().view("v1").unwrap().at
}

/// A second drag before the first is saved isn't made, and says so; the
/// first is, refused or not (#2540).
#[test]
fn a_drag_made_while_one_is_saved_is_said_and_loses_neither() {
    let p = Project::new().with_drawing();
    let mut ws = tolerance_typed(&p);
    ws.drawings.choose(None);
    let v1 = Pick::View("v1".into());
    for refused in [true, false] {
        let from = view_at(&ws);
        let _lib = refused.then(|| dependency_added(&p, &mut ws));
        ws.drag_drawing(&v1, [10.0, 0.0]);
        ws.drag_drawing(&v1, [0.0, 7.0]);
        // Nor while the first is answered but the sheet not read again.
        let answered = |ws: &Workspace| !ws.drawings.saving && ws.drawings.writing();
        assert!(ws.wait_until(WAIT, answered));
        ws.drag_drawing(&v1, [0.0, 7.0]);
        settled(&mut ws);
        assert_eq!(view_at(&ws), [from[0] + 10.0, from[1]]);
        let note = ws.drawings.note.as_deref().expect("said");
        assert!(note.contains("still being saved"), "{note}");
        assert!(ws.drawings.error.is_none() && !ws.drawings.writing());
        ws.drag_drawing(&v1, [0.0, 7.0]);
        settled(&mut ws);
        assert_eq!(view_at(&ws), [from[0] + 10.0, from[1] + 7.0]);
        assert_eq!(ws.drawings.note, None);
    }
}

/// The same of a drag and an Apply, either first: what was typed stays.
#[test]
fn a_drag_and_an_apply_in_a_row_lose_neither() {
    for (refused, drag_first) in [(true, true), (true, false), (false, true), (false, false)] {
        let p = Project::new().with_drawing();
        let mut ws = tolerance_typed(&p);
        let (v1, from) = (Pick::View("v1".into()), view_at(&ws));
        let _lib = refused.then(|| dependency_added(&p, &mut ws));
        let drag = |ws: &mut Workspace| ws.drag_drawing(&v1, [10.0, 0.0]);
        let apply = Workspace::save_drawing_dimension;
        if drag_first {
            drag(&mut ws);
            apply(&mut ws);
        } else {
            apply(&mut ws);
            drag(&mut ws);
        }
        settled(&mut ws);
        let tolerance = |p: &Project| dimension(p)["tolerance"]["symmetric"].clone();
        let made = (view_at(&ws)[0] == from[0] + 10.0, tolerance(&p) == "0.2 mm");
        assert_eq!(made, (drag_first, !drag_first));
        let note = ws.drawings.note.as_deref().expect("said");
        assert!(note.contains("still being saved"), "{note}");
        if drag_first {
            assert_eq!(ws.drawings.form.as_ref().unwrap().value.text, "0.2 mm");
            apply(&mut ws);
        } else {
            drag(&mut ws);
        }
        settled(&mut ws);
        assert_eq!(view_at(&ws), [from[0] + 10.0, from[1]]);
        assert_eq!(tolerance(&p), "0.2 mm");
        assert_eq!(ws.drawings.note, None);
    }
}
