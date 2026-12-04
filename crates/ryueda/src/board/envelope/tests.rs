//! `board envelope` (ryueda 9.C) on a 40 × 30 mm two-layer board `b`.

use super::*;
use ryu_mcad::envelope::testing::plate;

/// A project with board `b` (40 × 30 mm, jlc-2l) and a session on it.
fn board() -> (tempfile::TempDir, Session) {
    let (dir, p) = crate::netlist::tests::project(&[]);
    let design = crate::netlist::one_design(&p, None).unwrap();
    let b = Board {
        mcad: None,
        name: "B".into(),
        design,
        preset: "jlc-2l".into(),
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
