mod common;
use common::{Project, ryucad};
use ryucad_app::core::workspace::Workspace;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Frames until idle and the model is loaded; prints what came when.
fn watch(ws: &mut Workspace, name: &str) {
    let t = Instant::now();
    let (mut had, mut quiet) = (usize::MAX, 0);
    while quiet < 20 {
        assert!(
            t.elapsed() < Duration::from_secs(1500),
            "{name}: {}",
            ws.waiting_on()
        );
        ws.pump();
        ws.tick(Instant::now());
        let n = ws.model.meshes.len();
        if n != had {
            println!(
                "{name}: {:.1} s: {n} meshes, {} asked for, {} mesh requests",
                t.elapsed().as_secs_f64(),
                ws.model.asked.len(),
                ws.model.mesh_requests
            );
            had = n;
        }
        quiet = if ws.idle() && !ws.model.parts.is_empty() {
            quiet + 1
        } else {
            0
        };
        std::thread::sleep(Duration::from_millis(25));
    }
    println!(
        "{name}: DONE {:.1} s: {} parts, {} mesh requests, errors {:?}",
        t.elapsed().as_secs_f64(),
        ws.model.parts.len(),
        ws.model.mesh_requests,
        ws.errors
    );
}

#[test]
fn slow_1() {
    slow(1, false);
}

#[test]
fn slow_4() {
    slow(4, false);
}

#[test]
fn slow_4_two_windows() {
    slow(4, true);
}

fn slow(slow: usize, two: bool) {
    let p = Project::new();
    p.ok(&["part", "create", "p"]);
    let res = 0.15f64;
    let tree: serde_json::Value = serde_json::from_str(include_str!("zz_tree.json")).unwrap();
    for k in 0..slow {
        p.ok(&[
            "feature",
            "add",
            "p",
            "field",
            "--id",
            &format!("slow{k}"),
            "--node",
            &tree.to_string(),
            "--resolution",
            &format!("{} mm", res + 0.002 * k as f64),
        ]);
    }
    for i in 0..12 {
        p.ok(&[
            "feature",
            "add",
            "p",
            "box",
            "--id",
            &format!("b{i}"),
            "--param",
            "x=5",
            "--param",
            "y=5",
            "--param",
            "z=5",
            "--origin",
            &format!("{},0,0", 100 + 10 * i),
        ]);
    }
    let wake: ryucad_app::core::link::Wake = Arc::new(|| {});
    let mut a = Workspace::open(&p.root, ryucad(), "Ann", wake.clone()).unwrap();
    if two {
        let mut b = Workspace::open(&p.root, ryucad(), "Bo", wake).unwrap();
        std::thread::scope(|s| {
            s.spawn(|| watch(&mut b, "Bo"));
            watch(&mut a, "Ann");
        });
        assert_eq!(
            (a.model.meshes.len(), b.model.meshes.len()),
            (12 + slow, 12 + slow)
        );
    } else {
        watch(&mut a, "Ann");
        assert_eq!(a.model.meshes.len(), 12 + slow);
    }
}

#[test]
fn scale() {
    use ryucad::bench::scale::{Spec, write};
    let p = Project::new();
    let n = std::env::var("RYUCAD_SCALE_PARTS").map_or(200, |n| n.parse().unwrap());
    let root = p.root.parent().unwrap().join("scale");
    let spec = Spec {
        races: false,
        ..Spec::parts(n)
    };
    println!("{:?}", write(&root, &spec, b""));
    let root = ryucad::doc::project::plain(root.canonicalize().unwrap());
    let mut a = Workspace::open(&root, ryucad(), "Ann", Arc::new(|| {})).unwrap();
    watch(&mut a, "scale");
}
