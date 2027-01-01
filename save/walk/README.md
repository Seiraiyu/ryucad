# The walk check

`walk.rs` is a second judge for every point where `point_in_body` and the shapes' formulas disagree. Use it before calling a body wrong: #2416 makes the point test wrong even millimetres from every surface.

    include!("walk.rs");
    let w = walk(&[&target, &tool], &|p| ask(&body, p), want, p);

Count a body wrong only on `Cell::Wrong`, and take a mesh to it. `Cell::Right` is a misread. Report `Cell::Unsure` as undecided.

`walk_self_test.rs` proves it on known answers: a right body, a body that truly lacks a piece, and a point test that lies at random. Run it with `cargo test -p ryukei --release --test walk_self_test` after copying both files into `crates/ryukei/tests`.
