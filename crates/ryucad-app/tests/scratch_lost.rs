//! SCRATCH: a window whose daemon's socket file went, as another daemon of
//! the project took it on stopping.
mod common;
use common::{Project, ryucad};
use ryucad_app::core::workspace::Workspace;
use std::sync::Arc;
use std::time::{Duration, Instant};

fn whole(ws: &Workspace) -> bool {
    !ws.lost && ws.idle() && ws.model.meshes.len() == 2
}

/// Opened with its first three connections made; then the socket goes
/// before a mesh is asked for.
fn cut() -> (Project, Workspace) {
    let p = Project::new().with_part();
    p.ok(&["daemon", "stop"]);
    let ws = common::open_editing(&p.root, ryucad(), "Dana", Arc::new(|| {})).unwrap();
    let e = ryucad::endpoint::Endpoint::for_project(&p.root).unwrap();
    std::fs::remove_file(&e.address).unwrap();
    (p, ws)
}

#[test]
fn a_real_windows_frames() {
    let (_p, mut ws) = cut();
    let t = Instant::now();
    let (mut was, mut lost) = (false, 0);
    while !whole(&ws) && t.elapsed() < Duration::from_secs(30) {
        ws.pump();
        ws.tick(Instant::now());
        if ws.lost && !was {
            lost += 1;
            println!("{:.2} s: lost", t.elapsed().as_secs_f64());
        }
        was = ws.lost;
        std::thread::sleep(Duration::from_millis(16));
    }
    println!("WINDOW whole {} after {:.2} s, lost {lost} times, toasts {:?}, errors {:?}", whole(&ws), t.elapsed().as_secs_f64(), ws.toasts.shown().iter().map(|t| &t.text).collect::<Vec<_>>(), ws.errors);
    assert!(whole(&ws));
}

#[test]
fn a_wait_then_another() {
    let (_p, mut ws) = cut();
    let t = Instant::now();
    let a = ws.wait_until(Duration::from_secs(20), |ws| ws.part("p").is_some_and(|p| !p.solids.is_empty()));
    println!("WAIT first {a} after {:.2} s, lost {}", t.elapsed().as_secs_f64(), ws.lost);
    std::thread::sleep(Duration::from_millis(500));
    for k in 0..2 {
        let t = Instant::now();
        let b = ws.wait_until(Duration::from_secs(20), whole);
        println!("WAIT again {k}: {b} after {:.2} s of 20, lost {}, {}", t.elapsed().as_secs_f64(), ws.lost, ws.waiting_on());
    }
}
