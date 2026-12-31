//! A model's meshes loading (#2492): a few bodies to a request, many
//! requests at once on connections of their own, which are bounded and
//! close when the loading ends, is cancelled, or the window goes.

mod common;

use common::{Project, ryucad};
use ryucad::client;
use ryucad::proto::Request;
use ryucad_app::core::workspace::Workspace;
use serde_json::json;
use std::sync::Arc;
use std::time::{Duration, Instant};

const WAIT: Duration = Duration::from_secs(300);

fn open(p: &Project) -> Workspace {
    Workspace::open(&p.root, ryucad(), "Dana", Arc::new(|| {})).unwrap()
}

/// Part `p` of `slow` long springs, each slow to mesh, first, and `quick`
/// cylinders after them.
fn springs(slow: usize, quick: usize, turns: f64) -> Project {
    let p = Project::new();
    let mut s = ryucad::session::Session::open(&p.root).unwrap();
    let mut call = |m: &str, v| {
        ryucad::server::handle(&mut s, Request::from_rpc(m, Some(v)).unwrap())
            .unwrap_or_else(|e| panic!("{m}: {e} {}", e.details))
    };
    call("part.create", json!({"part": "p"}));
    let mut ops = Vec::new();
    let mut add = |m: &str, v| ops.push(json!({"method": m, "params": v}));
    for i in 0..slow {
        let r = 10.0 + i as f64;
        let (h, k, w) = (format!("h{i}"), format!("k{i}"), format!("a{i}"));
        add(
            "feature.add",
            json!({"part": "p", "type": "helix", "id": h, "axis": "z",
                   "radius": format!("{r} mm"), "pitch": "4 mm", "turns": turns}),
        );
        add(
            "feature.add",
            json!({"part": "p", "type": "sketch", "id": k, "plane": "zx"}),
        );
        add(
            "sketch.edit",
            json!({"part": "p", "sketch": k, "ops": [
                {"op": "add", "id": "c", "type": "point", "at": [0.0, r]},
                {"op": "add", "id": "ci", "type": "circle", "center": "c", "r": 1.0}]}),
        );
        add(
            "feature.add",
            json!({"part": "p", "type": "sweep", "id": w, "sketch": k, "path": h}),
        );
    }
    for i in 0..quick {
        add(
            "feature.add",
            json!({"part": "p", "type": "cylinder", "id": format!("b{i:03}"),
                   "params": {"radius": 1.0 + 0.1 * i as f64, "height": 20}}),
        );
    }
    call("batch", json!({"ops": ops}));
    p
}

/// Pumps `ws` until `f`, watching how many connections its meshes take.
fn until(ws: &mut Workspace, most: &mut usize, mut f: impl FnMut(&Workspace) -> bool) {
    let t = Instant::now();
    while !f(ws) {
        assert!(t.elapsed() < WAIT, "{}", ws.waiting_on());
        ws.pump();
        ws.tick(Instant::now());
        *most = (*most).max(ws.mesh_connections_open());
        std::thread::sleep(Duration::from_millis(2));
    }
}

fn threads() -> usize {
    std::thread::available_parallelism().unwrap().get()
}

#[test]
fn quick_bodies_come_before_a_slow_one_asked_for_with_them() {
    let zz = Instant::now();
    let p = springs(1, 40, 1.0);
    eprintln!("ZZ {:?} made", zz.elapsed());
    let mut ws = open(&p);
    let mut most = 0;
    let slow = ("p".to_owned(), "a0".to_owned());
    let mut before = 0;
    until(&mut ws, &mut most, |ws| {
        if !ws.model.meshes.contains_key(&slow) {
            before = ws.model.meshes.len();
        }
        ws.model.meshes.len() == 41
    });
    // Those of its own request come with it.
    assert!(threads() == 1 || before >= 30, "{before} came before it");
    assert_eq!(ws.model.mesh_requests, 11, "4 bodies a request");
    assert!(ws.model.meshes[&slow].mesh.is_ok());
    assert!(
        (1..=threads().min(32)).contains(&most),
        "{most} connections"
    );
    // Loaded: they close, and the window needs none of them.
    until(&mut ws, &mut most, |ws| ws.mesh_connections_open() == 0);
    assert!(
        ws.idle() && !ws.lost && ws.errors.is_empty(),
        "{:?}",
        ws.errors
    );
    // Opened again for what comes later.
    p.ok(&["feature", "edit", "p", "b000", "--param", "height=30"]);
    let asked = ws.model.mesh_requests;
    until(&mut ws, &mut most, |ws| {
        ws.idle() && ws.model.mesh_requests > asked
    });
    assert!(ws.errors.is_empty(), "{:?}", ws.errors);
}

#[test]
fn cancel_stops_every_mesh_request_and_asks_for_none_again() {
    let zz = Instant::now();
    let p = springs(24, 0, 1.5);
    eprintln!("ZZ {:?} made", zz.elapsed());
    let mut ws = open(&p);
    let mut most = 0;
    until(&mut ws, &mut most, |ws| ws.progress.meshing());
    eprintln!("ZZ {:?} {} meshing", zz.elapsed(), std::thread::current().name().unwrap());
    let asked = ws.model.mesh_requests;
    assert_eq!(asked, 6);
    ws.cancel();
    until(&mut ws, &mut most, |ws| {
        ws.idle() && ws.mesh_connections_open() == 0
    });
    eprintln!("ZZ {:?} cancelled", zz.elapsed());
    assert!(ws.model.meshes.len() < 24, "stopped before the end");
    assert_eq!(ws.model.mesh_requests, asked);
    let codes: Vec<_> = ws.errors.iter().map(|e| e.code).collect();
    assert_eq!(codes, [ryucad::error::Code::Cancelled], "said once");
}

/// A window closed while its meshes load: the daemon hears it go, and
/// stops meshing for nobody.
#[test]
fn a_window_closed_while_loading_leaves_no_connection() {
    let zz = Instant::now();
    let p = springs(24, 0, 1.5);
    eprintln!("ZZ {:?} made", zz.elapsed());
    let mut ws = open(&p);
    let mut most = 0;
    until(&mut ws, &mut most, |ws| ws.progress.meshing());
    eprintln!("ZZ {:?} {} meshing", zz.elapsed(), std::thread::current().name().unwrap());
    until(&mut ws, &mut most, |ws| ws.mesh_connections_open() > 0);
    eprintln!("ZZ {:?} dropping", zz.elapsed());
    drop(ws);
    eprintln!("ZZ {:?} dropped", zz.elapsed());
    let t = Instant::now();
    loop {
        let s = client::status(&p.root).unwrap();
        if s["participants"].as_array().is_none_or(Vec::is_empty) {
            eprintln!("ZZ {:?} left", zz.elapsed());
            break;
        }
        assert!(t.elapsed() < WAIT, "{s}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// Two windows of one project at once: each bounded, nothing refused.
#[test]
fn two_windows_load_side_by_side() {
    let zz = Instant::now();
    let p = springs(2, 38, 0.5);
    eprintln!("ZZ {:?} made", zz.elapsed());
    let (mut a, mut b) = (open(&p), open(&p));
    let (mut most_a, mut most_b) = (0, 0);
    let t = Instant::now();
    while a.model.meshes.len() < 40 || b.model.meshes.len() < 40 {
        assert!(t.elapsed() < WAIT, "{} {}", a.waiting_on(), b.waiting_on());
        for (ws, most) in [(&mut a, &mut most_a), (&mut b, &mut most_b)] {
            ws.pump();
            *most = (*most).max(ws.mesh_connections_open());
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    assert!(most_a.max(most_b) <= threads().min(32));
    assert!(a.errors.is_empty() && b.errors.is_empty());
    for (k, m) in &a.model.meshes {
        assert_eq!(b.model.meshes[k].hash, m.hash);
    }
}
