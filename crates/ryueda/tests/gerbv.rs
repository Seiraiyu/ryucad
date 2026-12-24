//! A third-party reader for the fabrication package (design 732): gerbv
//! reads every exported Gerber and drill file without a warning and
//! rasterizes each, and each raster matches `ryu-board`'s raster of the
//! shapes that went into the file: at most `MAX_SHARE` of the ink pixels
//! differ, every one within `EDGE_REACH` pixels of an edge in either
//! picture, under the closer of two registrations (both cut to their
//! ink, or both over one window gerbv is given too; see `check`), a pixel
//! of ours exactly half covered matching either way (see `TIE`). Both slot forms are read too, and the one `export::SLOTS`
//! names must pass. gerbv is GPL C, installed in the devcontainer only:
//! verification, never a dependency.
//!
//! ```sh
//! RYUEDA_REQUIRE_GERBV=1 cargo test -p ryueda --release --test gerbv -- --ignored --nocapture
//! ```

#[path = "support/board_gen.rs"]
mod board_gen;
#[path = "support/breakout.rs"]
mod breakout;
#[path = "support/breakout_board.rs"]
mod breakout_board;
#[path = "support/buck.rs"]
mod buck;
#[path = "support/buck_board.rs"]
mod buck_board;
#[path = "support/buck_parts.rs"]
mod buck_parts;
#[path = "support/draw.rs"]
mod draw;
#[path = "support/rp2040.rs"]
mod rp2040;
#[path = "support/rp2040_board.rs"]
mod rp2040_board;
#[path = "support/rp2040_parts.rs"]
mod rp2040_parts;

#[path = "support/gerbv.rs"]
mod gerbv_support;

use assert_cmd::Command as Cli;
use gerbv_support::*;
use ryu_board::geom::{Pen, Rect, Region};
use ryu_board::model::Polarity;
use ryu_board::shape::{Shape, circle, line_outline};
use ryu_gerber::excellon::{self, Drill, Drills, Hole, SlotForm};
use std::path::Path;
/// A 12-pixel band whose edges run through pixel centres, as the
/// RP2040's thin silk strokes do (`TIE`): ours inks both edge columns as
/// ties, a centre-sampling reader one of them, and they match; a pixel
/// that differs and isn't a tie still counts.
#[test]
fn a_half_covered_edge_matches_either_way() {
    use ryu_board::geom::Point;
    // 40 by 10 pixels of 10 µm, the band from 10.5 to 22.5 pixels across:
    // columns 10 and 22 are each half covered.
    let px = 10_000;
    let band = ryu_board::shape::polygon(&[
        Point::new(10 * px + px / 2, 0),
        Point::new(22 * px + px / 2, 0),
        Point::new(22 * px + px / 2, 10 * px),
        Point::new(10 * px + px / 2, 10 * px),
    ])
    .unwrap();
    let shape = Shape::regions(Polarity::Positive, [Region::solid(band)]);
    let window = Rect::new(Point::new(0, 0), Point::new(40 * px, 10 * px));
    let mine = ours(&[&shape], window, 40, 10);
    let column = |r: &Raster, x: usize| (0..10).all(|y| r.ink[y * 40 + x]);
    let tie = |x: usize| (0..10).all(|y| mine.tie[y * 40 + x]);
    assert!(tie(10) && tie(22), "both edge columns are ties");
    assert!((11..22).all(|x| column(&mine, x) && !tie(x)));
    assert!(column(&mine, 10) && column(&mine, 22), "ties are ink");
    // gerbv's: 12 columns, the tie inked on the left (11..=22).
    let gerbv = |cols: &dyn Fn(usize) -> bool| Raster {
        w: 40,
        h: 10,
        ink: (0..400).map(|i| cols(i % 40)).collect(),
        tie: vec![false; 400],
    };
    let theirs = gerbv(&|x| (11..=22).contains(&x));
    let c = compare(&mine, &theirs);
    assert_eq!(c.diff, 0, "a tie matches either way");
    assert_eq!(c.ink, 130);
    // Without the tie rule the band is a column wider: 10 of 130 pixels.
    let blind = Raster {
        tie: vec![false; 400],
        ..ours(&[&shape], window, 40, 10)
    };
    assert_eq!(compare(&blind, &theirs).diff, 10);
    // A column gerbv left out inside the band is still a difference.
    let holed = gerbv(&|x| (11..=22).contains(&x) && x != 16);
    let c = compare(&mine, &holed);
    assert_eq!(c.diff, 10);
    assert!(c.share() > 0.07);
}

/// gerbv on `file`: no warning, and its raster against ours of `shapes`.
fn check(file: &Path, shapes: &[&Shape], dir: &Path) {
    let name = file.file_name().unwrap().to_string_lossy().into_owned();
    let bounds = ryu_board::render::bounds(shapes.iter().copied());
    // The dpi is the nearest multiple of 254: a whole number of pixels per
    // 0.1 mm, so outlines and pads on a 0.1 mm grid fall on pixel edges in
    // both pictures. At 3,165 dpi the buck's 32 mm outline spanned 3,987.4
    // pixels, and gerbv put a long side a pixel from ours (7.G: 5.2 % of a
    // profile that is all edge; 0 % at 3,302). Not always down: small holes
    // and stroke text are nearly all edge too, and drawn coarser they
    // differ more (rounding down took two drill files from 3.0 % to 4.0 %,
    // always up the buck's silk from 1.0 % to 3.0 %; the nearest keeps every
    // file at or under 2.2 %, devcontainer gerbv 2.10.0).
    let dpi = bounds.map_or(100, |b| {
        let long = (b.max.x - b.min.x).max(b.max.y - b.min.y) as f64 / 25_400_000.0;
        let raw = (LONG_SIDE / long).clamp(50.0, 4000.0) as u32;
        ((raw + 127) / 254).max(1) * 254
    });
    let (theirs, said) = gerbv_raster(file, dpi, None, dir);
    let notes = said.lines().filter(|l| x2_attribute_note(l)).count();
    let rest: Vec<&str> = said
        .lines()
        .filter(|l| !x2_attribute_note(l) && !l.trim().is_empty())
        .collect();
    println!(
        "{name}: gerbv at {dpi} dpi, {}x{}, {notes} X2 attribute notes{}",
        theirs.w,
        theirs.h,
        if rest.is_empty() {
            String::new()
        } else {
            format!(": {}", rest.join(" | "))
        }
    );
    assert!(!warned(&said), "{name}: gerbv said: {said}");
    if theirs.cropped().is_none() {
        assert!(
            shapes.iter().all(|s| s.parts.is_empty()),
            "{name}: gerbv drew nothing"
        );
        return;
    }
    // Ours at exactly gerbv's scale: the shapes' box grown to a whole
    // number of pixels at `dpi`, so the view's scale is `dpi` on both
    // axes. Two registrations of the pictures are tried, and the closer
    // judged: both cut to their ink, and both over one window that gerbv
    // is given too. Cutting to ink registers them only to a whole pixel
    // (either may ink a fraction of a pixel at an outermost edge that the
    // other doesn't), so stroke text, nearly all edge, differed by up to
    // half a pixel along every stroke (5.D: the breakout's designators,
    // 3.4 %); the shared window doesn't register gerbv's outlines at every
    // dpi (the profile at 3,892 dpi, 3.7 %). Within each, the closest of
    // the nine alignments within a pixel is the one judged.
    let b = bounds.expect("gerbv drew something");
    let per_px = 25_400_000.0 / f64::from(dpi);
    let window = |origin: ryu_board::geom::Point| {
        let whole = |span: i64| (span as f64 / per_px).ceil().max(1.0);
        let (pw, ph) = (whole(b.max.x - origin.x), whole(b.max.y - origin.y));
        let r = Rect::new(
            origin,
            ryu_board::geom::Point::new(
                origin.x + (pw * per_px).round() as i64,
                origin.y + (ph * per_px).round() as i64,
            ),
        );
        (r, pw as usize, ph as usize)
    };
    let (r, pw, ph) = window(b.min);
    let cut = (
        ours(shapes, r, pw, ph)
            .cropped()
            .expect("ours has ink where gerbv's has"),
        theirs.cropped().expect("checked above"),
    );
    let shared = window(ryu_board::geom::Point::new(
        b.min.x.div_euclid(254) * 254,
        b.min.y.div_euclid(254) * 254,
    ));
    let (theirs_there, said_there) = gerbv_raster(file, dpi, Some(shared), dir);
    assert!(!warned(&said_there), "{name}: gerbv said: {said_there}");
    let there = (ours(shapes, shared.0, shared.1, shared.2), theirs_there);
    let (one, two) = (compare(&cut.0, &cut.1), compare(&there.0, &there.1));
    let (
        Compared {
            diff,
            ink,
            far,
            shift,
            w,
            h,
        },
        (mine, theirs),
        how,
    ) = if two.share() < one.share() {
        (two, &there, "the shared window")
    } else {
        (one, &cut, "cut to ink")
    };
    assert!(
        far.is_none(),
        "{name}: pixel {far:?} differs away from any edge (ours shifted {shift:?})"
    );
    let share = diff as f64 / ink.max(1) as f64;
    println!(
        "{name}: {diff} of {ink} ink pixels differ ({:.3} %, {how})",
        share * 100.0
    );
    // Both pictures as PBM, to look at a layer that differs.
    if let Ok(to) = std::env::var("RYUEDA_GERBV_DUMP") {
        for (who, r) in [("ours", &mine), ("gerbv", &theirs)] {
            let mut pbm = format!("P1\n{w} {h}\n");
            for y in 0..h {
                for x in 0..w {
                    pbm.push(if r.at(x, y).unwrap_or(false) {
                        '1'
                    } else {
                        '0'
                    });
                }
                pbm.push('\n');
            }
            std::fs::write(Path::new(&to).join(format!("{name}.{who}.pbm")), pbm).unwrap();
        }
    }
    assert!(share <= MAX_SHARE, "{name}: {share}");
}

fn hole_shape(d: &Drill) -> Shape {
    let region = match *d {
        Drill::Round { at, d } => circle(at, ryu_board::geom::half(d)).ok().map(Region::solid),
        Drill::Slot { a, b, d } => line_outline(a, b, Pen::Round(d)),
    };
    Shape::regions(Polarity::Positive, region)
}

/// Every file of a board's package checked, the board in `root`.
fn check_package(root: &Path, board: &str, out: &Path) {
    let p = ryueda::project::Project::load(root).unwrap();
    let id = ryueda::id::Id::parse(board, "board").unwrap();
    let s = ryueda::board::shapes::build(&p, &p.boards[&id]).unwrap();
    // Files are named for the board's name, made safe (#1169).
    let name = &ryueda::board::cmd::board_of(&p.boards[&id]).unwrap().name;
    let stem = ryueda::board::file_stem(name, &id, &ryueda::board::other_stems(&p, &id));
    for lf in ryueda::board::fab::layers(board, &s).unwrap() {
        let file = out.join(format!("{stem}-{}.{}", lf.function, lf.ext));
        let shapes: Vec<&Shape> = lf.layer.items.iter().map(|i| &i.shape).collect();
        check(&file, &shapes, out);
    }
    for (function, d) in ryueda::board::fab::drills(&s) {
        if d.holes.is_empty() {
            continue;
        }
        let owned: Vec<Shape> = d.holes.iter().map(|h| hole_shape(&h.drill)).collect();
        let shapes: Vec<&Shape> = owned.iter().collect();
        check(&out.join(format!("{stem}-{function}.drl")), &shapes, out);
    }
}

fn ryueda(dir: &Path, args: &[&str]) -> serde_json::Value {
    let o = Cli::cargo_bin("ryueda")
        .unwrap()
        .env("GIT_CEILING_DIRECTORIES", std::env::temp_dir())
        .current_dir(dir)
        .env("RYUEDA_NO_DAEMON", "1")
        .env("RYUEDA_ID_SEED", "1")
        .args(args)
        .output()
        .unwrap();
    let v: serde_json::Value = serde_json::from_slice(&o.stdout).unwrap();
    assert_eq!(v["ok"], true, "{args:?}: {v}");
    v["result"].clone()
}

/// The breakout placed by hand, one net routed, a via and an unplated
/// hole, exported with `--allow-errors`: `npth.drl` and the via's paths,
/// whatever the round drew.
/// Every write takes `--allow-errors` too: since ryueda 15.A (#1730)
/// each write is judged, and this hand placement adds errors on purpose.
#[test]
#[ignore = "needs gerbv: the devcontainer, full.yml"]
fn gerbv_reads_a_partly_routed_breakouts_package() {
    if !have_gerbv() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("board");
    std::fs::create_dir_all(&root).unwrap();
    ryueda(&root, &["init"]);
    for (path, text) in breakout::footprints() {
        let at = root.join(path);
        std::fs::create_dir_all(at.parent().unwrap()).unwrap();
        std::fs::write(at, text).unwrap();
    }
    for args in breakout::script() {
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        ryueda(&root, &args);
    }
    ryueda(
        &root,
        &[
            "board", "create", "Main", "--design", "board", "--rect", "26,20", "--id", "main",
        ],
    );
    for (r, xy, rot) in [
        ("U1", "8,10", "0"),
        ("C1", "8,14", "90"),
        ("U2", "18,10", "0"),
        ("C2", "15,6", "0"),
        ("C3", "21,6", "0"),
        ("R1", "12,15", "90"),
        ("R2", "14,15", "90"),
        ("J1", "3,10", "0"),
    ] {
        ryueda(
            &root,
            &[
                "board",
                "place",
                "main",
                r,
                "--at",
                xy,
                "--rotation",
                rot,
                "--allow-errors",
            ],
        );
    }
    let pads = ryueda(&root, &["board", "show", "main", "--pads"])["pads"].clone();
    let net = pads[0]["net"].as_str().unwrap().to_owned();
    ryueda(
        &root,
        &[
            "board",
            "via",
            "add",
            "main",
            "--net",
            &net,
            "--at",
            "13,17",
            "--id",
            "v1",
            "--allow-errors",
        ],
    );
    ryueda(
        &root,
        &[
            "board",
            "track",
            "add",
            "main",
            "--net",
            &net,
            "--layer",
            "bottom",
            "--path",
            "via/v1",
            "13,18.5",
            "--id",
            "t1",
            "--allow-errors",
        ],
    );
    ryueda(
        &root,
        &[
            "board",
            "hole",
            "add",
            "main",
            "--at",
            "23,17",
            "--drill",
            "3.2",
            "--id",
            "h1",
            "--allow-errors",
        ],
    );
    ryueda(
        &root,
        &["board", "export", "main", "--out", "fab", "--allow-errors"],
    );
    check_package(&root, "main", &root.join("fab"));
}

#[test]
#[ignore = "needs gerbv: the devcontainer, full.yml"]
fn gerbv_reads_a_generated_boards_package() {
    if !have_gerbv() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("board");
    std::fs::create_dir_all(&root).unwrap();
    board_gen::write(&root, &board_gen::seeded(5));
    // A seeded board may carry one seeded fault: what gerbv reads is the
    // same either way.
    ryueda(
        &root,
        &["board", "export", "main", "--out", "fab", "--allow-errors"],
    );
    check_package(&root, "main", &root.join("fab"));
}

/// A generated board on four copper layers with parts on the bottom and
/// one via cut short at `in1` (ryueda 7.A): every copper file, the inner
/// ones too, and the blind span's drill file read by gerbv.
#[test]
#[ignore = "needs gerbv: the devcontainer, full.yml"]
fn gerbv_reads_a_four_layer_package() {
    if !have_gerbv() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("board");
    std::fs::create_dir_all(&root).unwrap();
    // The first seed whose board has inner connections, bottom parts and
    // a connection by the bottom.
    let spec = (0..64u64)
        .map(|seed| board_gen::Spec {
            layers: 4,
            bottom_every: 3,
            ..board_gen::seeded(seed)
        })
        .find(|s| {
            // Tracks wide enough that edges aren't most of the picture.
            s.width >= 200 * board_gen::UM
                && s.cols >= 4
                && (0..s.count()).any(|n| s.bottom(n))
                && (0..s.count() - 1).any(|n| s.inner(n))
                && (0..s.count() - 1).any(|n| s.by_vias(n))
        })
        .unwrap();
    let blind = (0..spec.count() - 1).find(|&n| spec.by_vias(n)).unwrap();
    let spec = board_gen::Spec {
        fault: Some(board_gen::Fault::ViaToIn1(blind)),
        ..spec
    };
    assert!((0..spec.count()).any(|n| spec.bottom(n)));
    assert!((0..spec.count() - 1).any(|n| spec.inner(n)));
    board_gen::write(&root, &spec);
    // ryueda 16.F: a via back-drilled to in1 in the outline's margin:
    // its own non-plated blind drill file over in2 and the bottom.
    let pads = ryueda(&root, &["board", "show", "main", "--pads"])["pads"].clone();
    let net = pads
        .as_array()
        .unwrap()
        .iter()
        .find_map(|p| p["net"].as_str())
        .unwrap()
        .to_owned();
    ryueda(
        &root,
        &[
            "board",
            "via",
            "add",
            "main",
            "--net",
            &net,
            "--at",
            "0.6,0.6",
            "--id",
            "bd",
            "--backdrill",
            "in1",
            "--allow-errors",
        ],
    );
    ryueda(
        &root,
        &["board", "export", "main", "--out", "fab", "--allow-errors"],
    );
    let fab = root.join("fab");
    // Named for the board's name, "Generated", not its ID (#1169).
    for name in [
        "generated-copper-in1.g2",
        "generated-copper-in2.g3",
        "generated-pth-l1-l2.drl",
        "generated-backdrill-l3-l4.drl",
    ] {
        assert!(fab.join(name).is_file(), "{name}");
    }
    check_package(&root, "main", &fab);
}

#[test]
#[ignore = "needs gerbv: the devcontainer, full.yml"]
fn gerbv_reads_slots_in_the_chosen_form() {
    if !have_gerbv() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let p = |x, y| ryu_board::geom::Point::new(x, y);
    let holes = vec![
        Hole {
            drill: Drill::Round {
                at: p(0, 0),
                d: 1_000_000,
            },
            function: None,
        },
        Hole {
            drill: Drill::Slot {
                a: p(3_000_000, 0),
                b: p(6_000_000, 0),
                d: 800_000,
            },
            function: None,
        },
        Hole {
            drill: Drill::Slot {
                a: p(0, 3_000_000),
                b: p(2_000_000, 5_000_000),
                d: 1_000_000,
            },
            function: None,
        },
    ];
    let d = Drills {
        function: "Plated,1,2,PTH".into(),
        holes: holes.clone(),
    };
    let sw = ryu_gerber::Software {
        vendor: "Seiraiyu".into(),
        application: "ryueda".into(),
        version: "test".into(),
    };
    let owned: Vec<Shape> = holes.iter().map(|h| hole_shape(&h.drill)).collect();
    let shapes: Vec<&Shape> = owned.iter().collect();
    for form in [SlotForm::G85, SlotForm::Routed] {
        let file = dir.path().join(format!("slots-{form:?}.drl"));
        std::fs::write(&file, excellon::write(&d, &sw, form).unwrap()).unwrap();
        let chosen = form == ryueda::board::export::SLOTS;
        let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            check(&file, &shapes, dir.path())
        }));
        println!(
            "slots {form:?}: {}",
            if r.is_ok() {
                "read and matched"
            } else {
                "NOT read cleanly"
            }
        );
        if chosen {
            assert!(
                r.is_ok(),
                "the chosen slot form {form:?} isn't read cleanly by gerbv"
            );
        }
    }
}

/// The breakout as agent round 5.D laid it out: clean, so exported
/// without `--allow-errors`, every file read by gerbv.
#[test]
#[ignore = "needs gerbv: the devcontainer, full.yml"]
fn gerbv_reads_the_breakouts_package() {
    if !have_gerbv() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("board");
    std::fs::create_dir_all(&root).unwrap();
    ryueda(&root, &["init"]);
    for (path, text) in breakout::footprints() {
        let at = root.join(path);
        std::fs::create_dir_all(at.parent().unwrap()).unwrap();
        std::fs::write(at, text).unwrap();
    }
    for args in breakout::script()
        .into_iter()
        .chain(breakout_board::script())
    {
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        ryueda(&root, &args);
    }
    let id = breakout_board::BOARD;
    ryueda(&root, &["board", "export", id, "--out", "fab"]);
    check_package(&root, id, &root.join("fab"));
}

/// The breakout with an arc track on each side (ryueda 8.A): gerbv reads
/// the G02/G03 strokes as `ryu-board` draws them. The arcs short nets on
/// purpose, so their writes take `--allow-errors` (judged since #1730).
#[test]
#[ignore = "needs gerbv: the devcontainer, full.yml"]
fn gerbv_reads_arc_tracks() {
    if !have_gerbv() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("board");
    std::fs::create_dir_all(&root).unwrap();
    ryueda(&root, &["init"]);
    for (path, text) in breakout::footprints() {
        let at = root.join(path);
        std::fs::create_dir_all(at.parent().unwrap()).unwrap();
        std::fs::write(at, text).unwrap();
    }
    for args in breakout::script()
        .into_iter()
        .chain(breakout_board::script())
    {
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        ryueda(&root, &args);
    }
    let id = breakout_board::BOARD;
    let pads = ryueda(&root, &["board", "show", id, "--pads"]);
    let net = pads["pads"]
        .as_array()
        .unwrap()
        .iter()
        .find_map(|p| p["net"].as_str())
        .unwrap()
        .to_owned();
    for (layer, y) in [("top", "1"), ("bottom", "2")] {
        let ops = format!(
            r#"[{{"net":"{net}","layer":"{layer}","width":"0.2mm","path":{{"start":["1","{y}"],"edges":[{{"type":"arc","mid":["3","{y}.8"],"to":["5","{y}"]}},{{"type":"line","to":["6","{y}"]}}]}}}}]"#
        );
        ryueda(
            &root,
            &["board", "track", "add", id, "--ops", &ops, "--allow-errors"],
        );
    }
    ryueda(
        &root,
        &["board", "export", id, "--out", "fab", "--allow-errors"],
    );
    check_package(&root, id, &root.join("fab"));
}

/// The buck as agent round 7.G laid it out (design 924's gate): four
/// layers, the GND plane on `in1`, the outer pours, exported clean, and
/// every file read by gerbv against `ryu-board`'s raster.
#[test]
#[ignore = "needs gerbv: the devcontainer, full.yml"]
fn gerbv_reads_the_bucks_package() {
    if !have_gerbv() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("board");
    std::fs::create_dir_all(&root).unwrap();
    ryueda(&root, &["init"]);
    for (path, text) in buck_parts::footprints() {
        let at = root.join(path);
        std::fs::create_dir_all(at.parent().unwrap()).unwrap();
        std::fs::write(at, text).unwrap();
    }
    for args in buck::script()
        .into_iter()
        .chain(buck_parts::script())
        .chain(buck_board::script())
    {
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        ryueda(&root, &args);
    }
    let id = buck_board::BOARD;
    ryueda(&root, &["board", "export", id, "--out", "fab"]);
    let fab = root.join("fab");
    for f in ["copper-in1.g2", "copper-in2.g3"] {
        assert!(fab.join(format!("buck-{f}")).is_file(), "{f}");
    }
    check_package(&root, id, &fab);
}

/// The RP2040 as agent round 8.D routed it (design 1036's gate): four
/// layers, arcs and meanders in its copper if the round made them, the
/// planes, exported clean, and every file read by gerbv against
/// `ryu-board`'s raster.
#[test]
#[ignore = "needs gerbv: the devcontainer, full.yml"]
fn gerbv_reads_the_rp2040s_package() {
    if !have_gerbv() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("board");
    std::fs::create_dir_all(&root).unwrap();
    ryueda(&root, &["init"]);
    for (path, text) in rp2040_parts::footprints() {
        let at = root.join(path);
        std::fs::create_dir_all(at.parent().unwrap()).unwrap();
        std::fs::write(at, text).unwrap();
    }
    for args in rp2040::script()
        .into_iter()
        .chain(rp2040_parts::script())
        .chain(rp2040_board::script())
    {
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        ryueda(&root, &args);
    }
    let id = rp2040_board::BOARD;
    ryueda(&root, &["board", "export", id, "--out", "fab"]);
    let fab = root.join("fab");
    // Named for the board's name, "pico", not its ID (#1169).
    for f in ["copper-in1.g2", "copper-in2.g3"] {
        assert!(fab.join(format!("pico-{f}")).is_file(), "{f}");
    }
    check_package(&root, id, &fab);
}
