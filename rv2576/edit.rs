fn rv_NAME() {
    // Springs: each takes a while to mesh.
    let p = Project::new();
    let mut ops = Vec::new();
    for i in 0..6 {
        let (h, k, r) = (format!("h{i}"), format!("k{i}"), 10.0 + f64::from(i));
        for (m, v) in [
            (
                "feature.add",
                json!({"part": "p", "type": "helix", "id": h, "axis": "z",
                       "radius": format!("{r} mm"), "pitch": "4 mm", "turns": 0.75}),
            ),
            (
                "feature.add",
                json!({"part": "p", "type": "sketch", "id": k, "plane": "zx"}),
            ),
            (
                "sketch.edit",
                json!({"part": "p", "sketch": k, "ops": [
                    {"op": "add", "id": "c", "type": "point", "at": [0.0, r]},
                    {"op": "add", "id": "ci", "type": "circle", "center": "c", "r": 1.0}]}),
            ),
            (
                "feature.add",
                json!({"part": "p", "type": "sweep", "id": format!("a{i}"),
                       "sketch": k, "path": h}),
            ),
        ] {
            ops.push(json!({"method": m, "params": v}));
        }
    }
    let mut s = ryucad::session::Session::open(&p.root).unwrap();
    for (m, v) in [
        ("part.create", json!({"part": "p"})),
        ("batch", json!({"ops": ops})),
    ] {
        let req = ryucad::proto::Request::from_rpc(m, Some(v)).unwrap();
        ryucad::server::handle(&mut s, req).unwrap_or_else(|e| panic!("{m}: {e} {}", e.details));
    }
    drop(s);
    let wait = Duration::from_secs(300);
    let mut ws = open(&p);
    // Meshing is what Cancel is for: the oldest long request.
    let meshing = |ws: &Workspace| {
        let oldest = ws.progress.oldest();
        oldest.is_some_and(|m| m.label.starts_with("Meshing"))
    };
    assert!(ws.wait_until(wait, meshing));
    ws.cancel();
    assert!(ws.wait_until(wait, Workspace::idle));
    assert!(ws.model.meshes.len() < 6, "stopped before the end");
    assert_eq!(ws.model.mesh_requests, 1, "none asked for again");
    let codes: Vec<_> = ws.errors.iter().map(|e| e.code).collect();
    assert_eq!(codes, [ryucad::error::Code::Cancelled]);
    let toast = ws.toasts.shown().last().unwrap();
    assert_eq!(toast.text, "Loading p was cancelled");
    let load = ryucad_app::core::toast::Action::Load("p".into());
    assert_eq!(toast.actions, [load]);
    let state = |ws: &Workspace, w: &str| println!("RV NAME {w}: meshes {} requests {} toasts {:?}", ws.model.meshes.len(), ws.model.mesh_requests,
        ws.toasts.shown().iter().map(|t| (t.text.clone(), t.actions.len())).collect::<Vec<_>>());
    state(&ws, "cancelled");
    let mut other = ryucad::client::Client::connect(&p.root).unwrap();
    OTHER
    let _ = ws.wait_until(Duration::from_secs(60), |ws| ws.idle() && ws.model.meshes.len() >= 6);
    state(&ws, "after another's edit");
}
