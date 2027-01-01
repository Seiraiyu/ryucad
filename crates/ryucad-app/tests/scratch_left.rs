//! SCRATCH: run twice; the first run leaves a daemon, the second must find it stopped.
mod common;
use common::{Project, ryucad};
#[test]
fn leaves_a_daemon() {
    let p = Project::new();
    p.ok(&["part", "list"]);
    let v = p.ok(&["daemon", "status"]);
    println!("LEFT pid {} running {}", v["pid"], v["running"]);
    let _ = ryucad();
    std::mem::forget(p);
}
