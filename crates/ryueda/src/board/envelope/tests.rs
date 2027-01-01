//! `board envelope` (ryueda 9.C) on a 40 × 30 mm two-layer board `b`.

use super::*;
use ryu_mcad::envelope::testing::plate;

/// A project with board `b` (40 × 30 mm, the default preset) and a
/// session on it.
fn board() -> (tempfile::TempDir, Session) {
    let (dir, p) = crate::netlist::tests::project(&[]);
    let design = crate::netlist::one_design(&p, None).unwrap();
    let b = Board {
        outlined_texts: false,
        mcad: None,
        name: "B".into(),
        design,
        preset: crate::board::preset::DEFAULT.name.to_string(),
        outline: Contour::rect(40_000_000, 30_000_000),
        cutouts: vec![],
        stackup: None,
    };
    let root = dir.path().join("board");
    let path = root.join("boards/b/board.json");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, crate::doc::to_string(&b, BOARD_KIND, 1)).unwrap();
    let s = Session::open(&root).unwrap();
    (dir, s)
}

/// `d` written to `name` in the temporary directory; its path.
fn file(dir: &tempfile::TempDir, name: &str, d: &Envelope) -> String {
    let path = dir.path().join(name);
    std::fs::write(&path, env::to_text(d)).unwrap();
    path.to_string_lossy().into_owned()
}

fn id() -> Id {
    Id::parse("b", "board").unwrap()
}

fn holes(s: &Session) -> Vec<Hole> {
    s.project().boards[&id()]
        .holes
        .values()
        .map(|h| h.item.clone().unwrap())
        .collect()
}

fn keepouts(s: &Session) -> Vec<Keepout> {
    s.project().boards[&id()]
        .keepouts
        .values()
        .map(|k| k.item.clone().unwrap())
        .collect()
}

fn board_file(s: &Session) -> Board {
    board_of(&s.project().boards[&id()]).unwrap().clone()
}

#[test]
fn the_plate_sets_the_boards_shape_holes_and_keepout() {
    let (dir, mut s) = board();
    let path = file(&dir, "plate.envelope.json", &plate());
    let v = apply(&mut s, "b", &path, false, None).unwrap();
    assert_eq!(v["envelope"], "plate.envelope.json");
    assert!(v["drc"].is_object(), "{v}");
    let f = board_file(&s);
    assert_eq!(f.outline, contour(&plate().outline.contour));
    assert_eq!(f.cutouts.len(), 1);
    let m = f.mcad.unwrap();
    assert_eq!(m.envelope, "plate.envelope.json");
    assert_eq!(m.cutouts, ["loop/round"]);
    assert_eq!(m.frame, plate().frame);
    let hs = holes(&s);
    assert_eq!(hs.len(), 4);
    assert!(
        hs.iter()
            .all(|h| h.drill_nm == 3_200_000 && h.mcad.is_some())
    );
    let ks = keepouts(&s);
    assert_eq!(ks.len(), 1);
    assert_eq!(ks[0].layers, ["top"]);
    assert_eq!(ks[0].side, Some(Side::Top));
    assert_eq!(ks[0].max_height_nm, Some(2_000_000));
    assert!(
        ks[0].keeps.is_empty(),
        "a height keepout keeps taller parts only"
    );
    let mut added: Vec<String> = v["written"]["added"]
        .as_array()
        .unwrap()
        .iter()
        .map(|x| x.as_str().unwrap().to_owned())
        .collect();
    added.sort();
    assert_eq!(added.len(), 6, "{added:?}");
}

#[test]
fn a_circle_past_the_largest_drill_is_routed() {
    let (dir, mut s) = board();
    let mut d = plate();
    d.circles[0].diameter_nm = 8_000_000;
    d.circles[0].at = [10_000_000, 6_000_000];
    let path = file(&dir, "e.json", &d);
    apply(&mut s, "b", &path, false, None).unwrap();
    let f = board_file(&s);
    assert_eq!(f.cutouts.len(), 2);
    assert_eq!(f.mcad.unwrap().cutouts, ["loop/round", "circle/0"]);
    assert_eq!(holes(&s).len(), 3);
}

#[test]
fn applying_again_replaces_what_the_envelope_wrote_and_nothing_else() {
    let (dir, mut s) = board();
    let path = file(&dir, "plate.envelope.json", &plate());
    apply(&mut s, "b", &path, false, None).unwrap();
    // ryueda's own hole and keepout.
    super::super::route::hole_add(
        &mut s,
        "b",
        vec![json!({"at": [20_000_000, 2_000_000], "drill": 1_000_000})],
        None,
    )
    .unwrap();
    let ours: Vec<Hole> = holes(&s).into_iter().filter(|h| h.mcad.is_none()).collect();
    assert_eq!(ours.len(), 1);
    let mut d = plate();
    d.circles[0].at[0] += 1_000_000;
    d.circles.remove(3);
    d.circles.push(env::Circle {
        id: "circle/9".into(),
        at: [20_000_000, 20_000_000],
        diameter_nm: 2_000_000,
    });
    d.keepouts[0].max_height_nm = Some(3_000_000);
    let path2 = file(&dir, "plate2.envelope.json", &d);
    let v = apply(&mut s, "b", &path2, false, None).unwrap();
    let w = &v["written"];
    assert_eq!(w["added"], json!(["circle/9"]), "{v}");
    assert_eq!(w["removed"], json!(["circle/3"]), "{v}");
    let mut changed: Vec<&str> = w["changed"]
        .as_array()
        .unwrap()
        .iter()
        .map(|x| x.as_str().unwrap())
        .collect();
    changed.sort();
    // The same outline: only its BLAKE3 in `mcad` moved.
    assert_eq!(changed, ["circle/0", "keepout/lid/1"], "{v}");
    let hs = holes(&s);
    assert_eq!(hs.len(), 5, "4 of the envelope's and ryueda's own");
    assert!(hs.contains(&ours[0]), "ryueda's hole untouched");
    assert_eq!(keepouts(&s)[0].max_height_nm, Some(3_000_000));
    // The same file again writes nothing.
    let before = s.project().boards[&id()].revision.clone();
    let v = apply(&mut s, "b", &path2, false, None).unwrap();
    assert_eq!(
        v["written"],
        json!({"added": [], "changed": [], "removed": []}),
        "{v}"
    );
    assert_eq!(s.project().boards[&id()].revision, before);
}

#[test]
fn check_says_whether_an_envelope_is_applied() {
    let (dir, mut s) = board();
    let path = file(&dir, "plate.envelope.json", &plate());
    let e = apply(&mut s, "b", &path, true, None).unwrap_err();
    assert_eq!(e.code, Code::EnvelopeUnapplied, "{e:?}");
    apply(&mut s, "b", &path, false, None).unwrap();
    assert_eq!(
        apply(&mut s, "b", &path, true, None).unwrap()["applied"],
        true
    );
    let mut d = plate();
    d.circles[1].diameter_nm = 3_000_000;
    let path2 = file(&dir, "plate2.envelope.json", &d);
    let e = apply(&mut s, "b", &path2, true, None).unwrap_err();
    assert_eq!(e.code, Code::EnvelopeUnapplied);
    assert_eq!(e.details["differs"], json!(["circle/1"]), "{e:?}");
}

#[test]
fn a_file_that_isnt_an_envelope_is_unreadable() {
    let (dir, mut s) = board();
    let path = dir.path().join("x.json");
    std::fs::write(&path, r#"{"kind": "ryu.pcba", "format": 1}"#).unwrap();
    let e = apply(&mut s, "b", &path.to_string_lossy(), false, None).unwrap_err();
    assert_eq!(e.code, Code::EnvelopeUnreadable, "{e:?}");
    assert_eq!(e.details["pointer"], "/kind");
}

/// The IDs of `b`'s holes and keepouts an envelope wrote, and of one it
/// didn't.
fn marked(s: &Session) -> (String, String) {
    let b = &s.project().boards[&id()];
    let h = b
        .holes
        .iter()
        .find(|(_, h)| h.item.as_ref().unwrap().mcad.is_some())
        .unwrap()
        .0
        .to_string();
    let k = b
        .keepouts
        .iter()
        .find(|(_, k)| k.item.as_ref().unwrap().mcad.is_some())
        .unwrap()
        .0
        .to_string();
    (h, k)
}

#[test]
fn what_an_envelope_wrote_is_mcads_until_detached() {
    use super::super::{cmd, keepcmd, route};
    let (dir, mut s) = board();
    let path = file(&dir, "plate.envelope.json", &plate());
    apply(&mut s, "b", &path, false, None).unwrap();
    let rect = json!({"start": [0, 0], "edges": [{"type": "line", "to": [1, 0]}]});
    let e = cmd::edit(&mut s, "b", None, Some(&rect), None, None, None, None, None).unwrap_err();
    assert_eq!(e.code, Code::McadOwned, "{e:?}");
    assert_eq!(e.details["item"], "outline");
    assert_eq!(e.details["envelope"], "plate.envelope.json");
    let e = cmd::edit(
        &mut s,
        "b",
        None,
        None,
        Some(&json!([])),
        None,
        None,
        None,
        None,
    )
    .unwrap_err();
    assert_eq!(e.details["item"], "cutouts");
    let (h, k) = marked(&s);
    let e = route::hole_delete(&mut s, "b", std::slice::from_ref(&h), None).unwrap_err();
    assert_eq!(e.code, Code::McadOwned);
    assert!(e.details["item"].as_str().unwrap().starts_with("circle/"));
    let e = keepcmd::delete(&mut s, "b", std::slice::from_ref(&k), None).unwrap_err();
    assert_eq!(e.code, Code::McadOwned);
    let e = keepcmd::edit(&mut s, "b", &k, &json!({"layer": ["bottom"]}), None).unwrap_err();
    assert_eq!(e.code, Code::McadOwned);
    // The name is still ryueda's.
    cmd::edit(
        &mut s,
        "b",
        Some("Renamed"),
        None,
        None,
        None,
        None,
        None,
        None,
    )
    .unwrap();
    // Detached: the shapes stay, the marks go, and the edits work.
    let v = detach(&mut s, "b", None).unwrap();
    assert_eq!(v["detached"], "plate.envelope.json");
    assert_eq!(v["items"], 5);
    let f = board_file(&s);
    assert!(f.mcad.is_none());
    assert_eq!(f.outline, contour(&plate().outline.contour));
    assert!(holes(&s).iter().all(|h| h.mcad.is_none()));
    route::hole_delete(&mut s, "b", &[h], None).unwrap();
    keepcmd::delete(&mut s, "b", &[k], None).unwrap();
    let e = detach(&mut s, "b", None).unwrap_err();
    assert_eq!(e.code, Code::InvalidParam);
}

#[test]
fn a_board_made_from_an_envelope_is_one_change() {
    let (dir, mut s) = board();
    let path = file(&dir, "plate.envelope.json", &plate());
    let design = s.project().boards[&id()]
        .board
        .item
        .as_ref()
        .unwrap()
        .design
        .to_string();
    let v = super::super::cmd::create(
        &mut s,
        "C",
        &design,
        None,
        None,
        Some(&path),
        None,
        None,
        Some("c"),
        None,
    )
    .unwrap();
    assert!(v["drc"].is_object(), "{v}");
    let c = Id::parse("c", "board").unwrap();
    let b = &s.project().boards[&c];
    let f = board_of(b).unwrap();
    assert_eq!(f.outline, contour(&plate().outline.contour));
    assert_eq!(f.mcad.as_ref().unwrap().envelope, "plate.envelope.json");
    assert_eq!(b.holes.len(), 4);
    assert_eq!(b.keepouts.len(), 1);
    // As made, it is applied.
    assert_eq!(
        apply(&mut s, "c", &path, true, None).unwrap()["applied"],
        true
    );
}

#[test]
fn the_pcba_carries_the_frame_the_envelope_gave() {
    let (dir, mut s) = board();
    let pcba = |s: &mut Session| {
        let v = super::super::mcad::run(s, "b", false, None, "0.0.0").unwrap();
        ryu_mcad::read(v["document"].as_str().unwrap().as_bytes()).unwrap()
    };
    assert_eq!(pcba(&mut s).frame, None, "no envelope, no frame");
    let mut d = plate();
    d.frame = ryu_mcad::Frame {
        origin_nm: [1_000_000_000, 0, 0],
        rotation_q30: [759_250_125, 0, 0, 759_250_125],
    };
    let path = file(&dir, "plate.envelope.json", &d);
    apply(&mut s, "b", &path, false, None).unwrap();
    assert_eq!(pcba(&mut s).frame, Some(d.frame));
}

#[test]
fn a_cutout_that_changes_shape_under_its_item_is_changed() {
    let (dir, mut s) = board();
    // An 8 mm circle, routed as a cutout, beside the plate's own cutout.
    let mut d = plate();
    d.circles[0].diameter_nm = 8_000_000;
    d.circles[0].at = [10_000_000, 6_000_000];
    let path = file(&dir, "plate.envelope.json", &d);
    apply(&mut s, "b", &path, false, None).unwrap();
    // The plate's cutout widened 1 mm to the right, the routed circle
    // moved 1 mm up: the same items, other shapes.
    let mut e = d.clone();
    if let ryu_mcad::Edge::Arc { to, .. } = &mut e.cutouts[0].contour.edges[0] {
        to[0] += 1_000_000;
    }
    if let ryu_mcad::Edge::Arc { mid, .. } = &mut e.cutouts[0].contour.edges[0] {
        mid[0] += 500_000;
    }
    if let ryu_mcad::Edge::Arc { mid, .. } = &mut e.cutouts[0].contour.edges[1] {
        mid[0] += 500_000;
    }
    e.circles[0].at[1] += 1_000_000;
    let path2 = file(&dir, "plate2.envelope.json", &e);
    let c = apply(&mut s, "b", &path2, true, None).unwrap_err();
    assert_eq!(c.code, Code::EnvelopeUnapplied);
    let mut differs: Vec<&str> = c.details["differs"]
        .as_array()
        .unwrap()
        .iter()
        .map(|x| x.as_str().unwrap())
        .collect();
    differs.sort();
    assert_eq!(differs, ["circle/0", "loop/round"], "{c:?}");
    let v = apply(&mut s, "b", &path2, false, None).unwrap();
    let mut changed: Vec<&str> = v["written"]["changed"]
        .as_array()
        .unwrap()
        .iter()
        .map(|x| x.as_str().unwrap())
        .collect();
    changed.sort();
    assert_eq!(changed, ["circle/0", "loop/round"], "{v}");
    assert!(v["written"]["added"].as_array().unwrap().is_empty(), "{v}");
}

#[test]
fn a_thinner_stackup_than_the_plate_warns_with_its_fit() {
    let (_dir, s) = board();
    let f = board_file(&s);
    let w = thickness_warning(&Default::default(), &id(), &f, 1_613_800)
        .expect("1.6 mm against 1.6138 mm");
    let j = w.to_json();
    assert_eq!(j["code"], "envelope_thickness_differs", "{j}");
    assert_eq!(j["details"]["difference_nm"], -13_800, "{j}");
    assert!(
        j["details"]["fix"]
            .as_str()
            .unwrap()
            .starts_with("ryueda board edit b --stackup '"),
        "{j}"
    );
    assert!(
        thickness_warning(&Default::default(), &id(), &f, 1_600_000).is_none(),
        "equal"
    );
    assert!(
        thickness_warning(&Default::default(), &id(), &f, 1_600_999).is_none(),
        "within the micrometre floor"
    );
}

fn thick_plate(t: i64) -> Envelope {
    Envelope {
        thickness_nm: Some(t),
        ..plate()
    }
}

#[test]
fn applying_a_thicker_plate_warns_and_records_it() {
    let (dir, mut s) = board();
    let path = file(&dir, "p.envelope.json", &thick_plate(1_613_800));
    let v = apply(&mut s, "b", &path, false, None).unwrap();
    assert_eq!(
        v["warnings"][0]["code"], "envelope_thickness_differs",
        "{v}"
    );
    assert_eq!(board_file(&s).mcad.unwrap().thickness_nm, Some(1_613_800));
    let again = apply(&mut s, "b", &path, true, None).unwrap();
    assert_eq!(again["applied"], true);
    assert_eq!(
        again["warnings"][0]["code"], "envelope_thickness_differs",
        "{again}"
    );
}

#[test]
fn a_plate_as_thick_as_the_stackup_says_nothing() {
    let (dir, mut s) = board();
    let path = file(&dir, "p.envelope.json", &thick_plate(1_600_000));
    let v = apply(&mut s, "b", &path, false, None).unwrap();
    assert!(v.get("warnings").is_none(), "{v}");
}

#[test]
fn an_unapplied_check_carries_the_warning_too() {
    let (dir, mut s) = board();
    let path = file(&dir, "p.envelope.json", &thick_plate(1_613_800));
    let e = apply(&mut s, "b", &path, true, None).unwrap_err();
    assert_eq!(e.code, Code::EnvelopeUnapplied);
    assert_eq!(
        e.details["warnings"][0]["code"], "envelope_thickness_differs",
        "{e:?}"
    );
}

#[test]
fn creating_a_board_from_a_thicker_plate_warns() {
    let (dir, mut s) = board();
    let path = file(&dir, "p.envelope.json", &thick_plate(1_613_800));
    let design = board_file(&s).design.to_string();
    let v = crate::board::cmd::create(
        &mut s,
        "C",
        &design,
        None,
        None,
        Some(&path),
        None,
        None,
        Some("c"),
        None,
    )
    .unwrap();
    assert_eq!(
        v["warnings"][0]["code"], "envelope_thickness_differs",
        "{v}"
    );
}

#[test]
fn a_stackup_edited_away_from_the_plate_warns() {
    let (dir, mut s) = board();
    let path = file(&dir, "p.envelope.json", &thick_plate(1_600_000));
    apply(&mut s, "b", &path, false, None).unwrap();
    // `even` on the default preset fills its 1.6 mm, so four layers say nothing.
    // (Four copper layers on a two-layer preset are #1487's warning, not this one.)
    let v =
        crate::board::cmd::edit(&mut s, "b", None, None, None, Some(4), None, None, None).unwrap();
    assert_eq!(v["warnings"], serde_json::json!([v["warnings"][0]]), "{v}");
    assert_eq!(v["warnings"][0]["code"], "preset_layers_mismatch", "{v}");
    let thin = serde_json::json!({"layers": [
        {"kind": "copper", "thickness_nm": 35_000},
        {"kind": "dielectric", "thickness_nm": 1_000_000},
        {"kind": "copper", "thickness_nm": 35_000}]});
    let v = crate::board::cmd::edit(&mut s, "b", None, None, None, None, Some(&thin), None, None)
        .unwrap();
    assert_eq!(
        v["warnings"][0]["code"], "envelope_thickness_differs",
        "{v}"
    );
    assert_eq!(v["warnings"][0]["details"]["difference_nm"], -530_000);
}
