//! Bit-exact determinism of everything ryucad computes from files. Every CI
//! platform and CPU level must reproduce `tests/golden/rebuild.txt`:
//! expressions, rebuilt bodies, display meshes, the pixels of renders, and
//! solved sketches and the bodies swept from them, features that refer
//! to other features' faces, edges and vertices, solids that features
//! join, cut and intersect, holes and patterns, how sketches are drawn,
//! what diffs say, what merges make, the content hashes release records
//! name, where assemblies place their parts, the bodies and names of
//! imported STEP files, the bytes of exported STEP, STL, 3MF and USD
//! files, cameras:
//! the cube's views, named views and views normal to faces, renders
//! in colour, translucent, in X-ray, with an assembly's overrides, and the disk
//! cache's keys and entries under a release's identity (what lets a
//! release on one platform read what another wrote), and datum planes,
//! axes and points with what is built on them. After
//! a deliberate change, regenerate with
//! `UPDATE_GOLDEN=1 cargo test -p ryucad --test determinism` and review the
//! diff like any other change.

mod common;

use ryucad::doc::files::{Feature, PartFile, Placement, Primitive, PrimitiveType};
use ryucad::doc::id::Id;
use ryucad::doc::project::Part;
use ryucad::rebuild::{placement, rebuild_part};
use ryucad::units::{Quantity, Unit};
use ryukei::geom::Point3;
use ryukei_testkit::{Golden, Lcg, Section};

/// A decimal string with up to 6 digits after the point, in 0.1 to 1000.
fn decimal(g: &mut Lcg) -> String {
    let whole = g.next_u64() % 1000;
    let frac = g.next_u64() % 1_000_000;
    format!("{}.{frac:06}", whole.max(1))
}

fn unit(g: &mut Lcg) -> Unit {
    Unit::ALL[(g.next_u64() % 6) as usize]
}

fn units_section(golden: &mut Golden) {
    let mut s = golden.section("units");
    let mut g = Lcg::new(0x756e_6974);
    for _ in 0..4096 {
        let text = format!("{} {}", decimal(&mut g), unit(&mut g));
        s.f64(Quantity::parse(&text, Unit::Mm).unwrap().meters());
    }
}

/// A random expression over `len`, `ang` and `n`, with every operator
/// and function, `depth` levels deep.
fn expression(g: &mut Lcg, depth: u32) -> String {
    const LEAVES: [&str; 6] = ["len", "ang", "n", "pi", "2.5 mm", "7 deg"];
    const FUNCTIONS: [&str; 11] = [
        "sin", "cos", "tan", "asin", "acos", "atan", "sqrt", "abs", "floor", "ceil", "round",
    ];
    if depth == 0 {
        return match g.next_u64() % 3 {
            0 => decimal(g),
            _ => LEAVES[(g.next_u64() % 6) as usize].to_owned(),
        };
    }
    let a = expression(g, depth - 1);
    match g.next_u64() % 8 {
        0 => format!("{a} + {}", expression(g, depth - 1)),
        1 => format!("{a} - {}", expression(g, depth - 1)),
        2 => format!("{a} * {}", expression(g, depth - 1)),
        3 => format!("{a} / ({})", expression(g, depth - 1)),
        4 => format!("({a})^{}", g.next_u64() % 4),
        5 => format!("{}({a})", FUNCTIONS[(g.next_u64() % 11) as usize]),
        6 => format!("atan2({a}, {})", expression(g, depth - 1)),
        _ => format!("max({a}, {})", expression(g, depth - 1)),
    }
}

/// Expressions evaluated, values or the code that refused them. Most mix
/// kinds and fail; the rest pin the arithmetic and `ryukei::math`.
fn expressions_section(golden: &mut Golden) {
    use ryucad::expr::{Expr, Val, no_parameters};
    use ryucad::units::Dim;
    let lookup = |name: &str| match name {
        "len" => Ok(Val::new(0.0125, Dim::LENGTH)),
        "ang" => Ok(Val::new(0.375, Dim::ANGLE)),
        "n" => Ok(Val::new(3.0, Dim::NUMBER)),
        _ => no_parameters(name),
    };
    let mut s = golden.section("expressions");
    let mut g = Lcg::new(0x6578_7072);
    for i in 0..4096 {
        let text = expression(&mut g, 1 + i % 4);
        match Expr::parse(&text).unwrap().eval(&lookup) {
            Ok(v) => {
                s.f64(v.x);
                s.str(&v.dim.name());
            }
            Err(e) => s.str(&serde_json::json!(e.code).to_string()),
        }
    }
}

fn random_placement(g: &mut Lcg) -> Placement {
    let mut p = Placement::identity(Unit::Mm);
    for o in &mut p.origin {
        *o = Quantity::parse(&format!("{} mm", g.next_f64(-1000.0, 1000.0)), Unit::Mm).unwrap();
    }
    p.z = [
        g.next_f64(-1.0, 1.0),
        g.next_f64(-1.0, 1.0),
        g.next_f64(-1.0, 1.0),
    ];
    p.x = [
        g.next_f64(-1.0, 1.0),
        g.next_f64(-1.0, 1.0),
        g.next_f64(-1.0, 1.0),
    ];
    p
}

fn placement_section(golden: &mut Golden) {
    let mut s = golden.section("placement");
    let mut g = Lcg::new(0x706c_6163);
    for _ in 0..1024 {
        let r = placement(&random_placement(&mut g)).unwrap();
        let q = r.apply_point(Point3::new(0.1, 0.2, 0.3));
        for x in r.rotation_matrix().iter().flatten().chain(&[q.x, q.y, q.z]) {
            s.f64(*x);
        }
    }
}

fn rebuild_section(golden: &mut Golden) {
    let mut s = golden.section("rebuild");
    let mut g = Lcg::new(0x7265_6275);
    let mut order = Vec::new();
    let mut features = std::collections::BTreeMap::new();
    for i in 0..120 {
        let ty = PrimitiveType::ALL[i % 5];
        let q = |g: &mut Lcg| Quantity::parse(&format!("{} mm", decimal(g)), Unit::Mm).unwrap();
        let mut params = std::collections::BTreeMap::new();
        for name in ty.required() {
            params.insert(name.to_string(), q(&mut g));
        }
        if ty == PrimitiveType::Torus {
            // The tube must be thinner than the ring.
            let major = params["major_radius"].meters();
            let minor = Quantity::parse(&format!("{} m", major / 3.0), Unit::Mm).unwrap();
            params.insert("minor_radius".into(), minor);
        }
        if ty == PrimitiveType::Cone && i % 2 == 0 {
            params.insert("top_radius".into(), q(&mut g));
        }
        let id = Id::parse(&format!("f{i}"), "feature").unwrap();
        let feature = Feature::Primitive(Primitive {
            align: None,
            ty,
            params,
            placement: random_placement(&mut g),
            combine: ryucad::doc::solid::Combine::NEW,
        });
        order.push(id.clone());
        features.insert(id, Ok(feature));
    }
    let part = Part {
        id: Id::parse("golden", "part").unwrap(),
        file: Ok(PartFile::new(order)),
        parameters: None,
        env: ryucad::expr::Env::empty(),
        project_reads: Default::default(),
        hole_standards: None,
        uses: Default::default(),
        acts: Default::default(),
        imports: Default::default(),
        fonts: Default::default(),
        views: Default::default(),
        appearance: None,
        manufacture: None,
        explodes: Default::default(),
        explode_uses: Default::default(),
        motions: Default::default(),
        motion_uses: Default::default(),
        drawings: Default::default(),
        features,
        revision: String::new(),
    };
    let result = rebuild_part(&part);
    assert_eq!(result.failed(), 0);
    for (_, b) in &result.features {
        s.str(&b.as_ref().unwrap().body().unwrap().body.dump());
    }
    s.str(&result.hash);
}

/// A project with one of each primitive, placed apart and tilted.
fn showcase() -> (tempfile::TempDir, ryucad::session::Session) {
    let dir = tempfile::tempdir().unwrap();
    ryucad::server::init(dir.path(), None).unwrap();
    let mut s = ryucad::session::Session::open(dir.path()).unwrap();
    let call = |s: &mut ryucad::session::Session, m: &str, p: serde_json::Value| {
        ryucad::server::handle(s, ryucad::proto::Request::from_rpc(m, Some(p)).unwrap()).unwrap()
    };
    call(&mut s, "part.create", serde_json::json!({"part": "show"}));
    let features = [
        (
            "box",
            serde_json::json!({"x": 10, "y": 20, "z": 30}),
            [0, 0, 0],
            [0.0, 0.0, 1.0],
        ),
        (
            "cylinder",
            serde_json::json!({"radius": 6, "height": 25}),
            [30, 0, 0],
            [0.0, 0.3, 1.0],
        ),
        (
            "cone",
            serde_json::json!({"radius": 8, "height": 20, "top_radius": 3}),
            [60, 0, 0],
            [0.2, 0.0, 1.0],
        ),
        (
            "sphere",
            serde_json::json!({"radius": 9}),
            [0, 40, 10],
            [0.0, 0.0, 1.0],
        ),
        (
            "torus",
            serde_json::json!({"major_radius": 12, "minor_radius": 3}),
            [40, 40, 5],
            [1.0, 1.0, 1.0],
        ),
    ];
    for (ty, params, origin, z) in features {
        call(
            &mut s,
            "feature.add",
            serde_json::json!({"part": "show", "type": ty, "id": ty, "params": params,
                               "placement": {"origin": origin, "z": z}}),
        );
    }
    (dir, s)
}

fn display_section(golden: &mut Golden) {
    let mut s = golden.section("display");
    use ryucad::mesh::Quality;
    let mut g = Lcg::new(0x6469_7370);
    for _ in 0..256 {
        let d = g.next_f64(1e-9, 1000.0);
        for q in [Quality::Coarse, Quality::Normal, Quality::Fine] {
            let p = q.params(d);
            s.f64(p.chord);
            s.f64(p.angle);
        }
    }
    let (_dir, mut session) = showcase();
    let part = Id::parse("show", "part").unwrap();
    for q in [Quality::Coarse, Quality::Fine] {
        let meshes = ryucad::scene::meshes(&mut session, &part, None, q).unwrap();
        s.str(&format!("{:x}", md(&ryucad::mesh::encode(&meshes))));
    }
}

/// The disk cache under a fixed release's identity: the identity, a key
/// of each kind, and every entry a rebuild and its meshes write (sorted by
/// their bytes, since a feature's key holds the versions a release stamps,
/// and its payload doesn't). Every platform must write the same bytes, or
/// a remote cache couldn't serve one platform what another filled.
fn cache_section(golden: &mut Golden) {
    use ryucad::cache::{Disk, Identity, Kind, released_identity};
    let mut s = golden.section("cache");
    let bytes = released_identity("0.7.0", "0.7.0", "0.7.0", "0123456789ab");
    s.str(&blake3::Hash::from(bytes).to_hex());
    let identity = Identity {
        bytes,
        shared: true,
    };
    let (dir, _) = showcase();
    let disk = std::sync::Arc::new(Disk::open_as(dir.path().join("cache"), identity));
    for kind in Kind::ALL.into_iter().filter(|k| k.shared()) {
        s.str(&disk.key(kind, b"golden input"));
    }
    let mut session = ryucad::session::Session::open(dir.path())
        .unwrap()
        .with_disk(Some(std::sync::Arc::clone(&disk)));
    let part = Id::parse("show", "part").unwrap();
    ryucad::scene::meshes(&mut session, &part, None, ryucad::mesh::Quality::Coarse).unwrap();
    for kind in Kind::ALL.into_iter().filter(|k| k.shared()) {
        let keys = disk.keys_of(kind, &bytes);
        let mut entries: Vec<(u128, usize)> = keys
            .iter()
            .map(|k| {
                let e = disk.get_entry(kind, k).unwrap();
                (md(&e), e.len())
            })
            .collect();
        entries.sort();
        s.str(&format!("{} {}", kind.as_str(), entries.len()));
        for (h, len) in entries {
            s.str(&format!("{h:x} {len}"));
        }
        // A mesh's key is the body's hash and the parameters alone.
        if kind == Kind::Mesh {
            for k in keys {
                s.str(&k);
            }
        }
    }
}

/// A short digest of bytes.
fn md(bytes: &[u8]) -> u128 {
    u128::from_le_bytes(blake3::hash(bytes).as_bytes()[..16].try_into().unwrap())
}

fn render_section(golden: &mut Golden) {
    let mut s = golden.section("render");
    let (dir, mut session) = showcase();
    let face = {
        let v = ryucad::server::handle(
            &mut session,
            ryucad::proto::Request::from_rpc(
                "inspect",
                Some(serde_json::json!({"part": "show", "feature": "torus"})),
            )
            .unwrap(),
        )
        .unwrap();
        format!(
            "show/torus/{}",
            v["bodies"][0]["faces"][0]["name"].as_str().unwrap()
        )
    };
    let views = ["iso", "front", "top", "right"];
    for (i, view) in views.iter().enumerate() {
        let params = serde_json::json!({"view": view, "width": 320, "height": 240,
                                        "highlight": if i == 0 { vec![face.clone()] } else { vec![] },
                                        "labels": i == 0, "edges": i != 3});
        let req = ryucad::proto::Request::from_rpc("render", Some(params)).unwrap();
        let a =
            ryucad::server::handle_safely(&mut Some(session), None, None, dir.path(), req).unwrap();
        session = ryucad::session::Session::open(dir.path()).unwrap();
        let png = a.binary.unwrap();
        let mut r = png::Decoder::new(std::io::Cursor::new(png))
            .read_info()
            .unwrap();
        let mut buf = vec![0; r.output_buffer_size().unwrap()];
        let info = r.next_frame(&mut buf).unwrap();
        s.str(&format!("{:x}", md(&buf[..info.buffer_size()])));
    }
}

/// The showcase from the cube's edges and corners, dimetric and
/// trimetric, a named view with the origin drawn, and cameras normal to
/// a tilted face and to a cone's axis.
fn views_section(golden: &mut Golden) {
    let mut s = golden.section("views");
    let (dir, mut session) = showcase();
    let call = |session: &mut ryucad::session::Session,
                live: &mut ryucad::live::Live,
                m: &str,
                p: serde_json::Value| {
        ryucad::server::handle_live(
            session,
            Some(live),
            None,
            ryucad::proto::Request::from_rpc(m, Some(p)).unwrap(),
        )
        .unwrap()
    };
    let mut live = ryucad::live::Live::new();
    // The cylinder's flat ends lean with its axis; the cone is revolved.
    let faces = |session: &mut ryucad::session::Session, live: &mut ryucad::live::Live, f: &str| {
        let v = call(
            session,
            live,
            "inspect",
            serde_json::json!({"part": "show", "feature": f}),
        );
        v["bodies"][0]["faces"]
            .as_array()
            .unwrap()
            .iter()
            .map(|x| {
                (
                    x["surface"]["type"].as_str().unwrap().to_owned(),
                    format!("show/{f}/{}", x["name"].as_str().unwrap()),
                )
            })
            .collect::<Vec<_>>()
    };
    let end = faces(&mut session, &mut live, "cylinder")
        .into_iter()
        .find(|(t, _)| t == "plane")
        .unwrap()
        .1;
    let side = faces(&mut session, &mut live, "cone")
        .into_iter()
        .find(|(t, _)| t == "cone")
        .unwrap()
        .1;
    for face in [end, side] {
        let c = call(
            &mut session,
            &mut live,
            "camera.set",
            serde_json::json!({"normal_to": face}),
        );
        for k in ["eye", "target", "up"] {
            for x in c["camera"][k].as_array().unwrap() {
                s.f64(x.as_f64().unwrap());
            }
        }
    }
    call(
        &mut session,
        &mut live,
        "view.save",
        serde_json::json!({"part": "show", "view": "detail",
                           "camera": {"eye": ["90 mm", "-60 mm", "70 mm"], "target": ["30 mm", "20 mm", "10 mm"],
                                      "up": [0, 0, 1], "projection": {"orthographic": {"height": "110 mm"}}}}),
    );
    let renders = [
        serde_json::json!({"view": "front_top_left"}),
        serde_json::json!({"view": "back_bottom_right"}),
        serde_json::json!({"view": "top_right"}),
        serde_json::json!({"view": "dimetric"}),
        serde_json::json!({"view": "trimetric"}),
        serde_json::json!({"view": "detail", "origin": true}),
    ];
    for mut params in renders {
        params["width"] = serde_json::json!(320);
        params["height"] = serde_json::json!(240);
        let req = ryucad::proto::Request::from_rpc("render", Some(params)).unwrap();
        let a =
            ryucad::server::handle_safely(&mut Some(session), None, None, dir.path(), req).unwrap();
        session = ryucad::session::Session::open(dir.path()).unwrap();
        let png = a.binary.unwrap();
        let mut r = png::Decoder::new(std::io::Cursor::new(png))
            .read_info()
            .unwrap();
        let mut buf = vec![0; r.output_buffer_size().unwrap()];
        let info = r.next_frame(&mut buf).unwrap();
        s.str(&format!("{:x}", md(&buf[..info.buffer_size()])));
    }
}

/// The showcase coloured: the part, one solid translucent over another,
/// the box's faces each its own colour, the cone in its material's
/// colour; and an assembly placing it twice, one occurrence recoloured
/// and its torus made translucent. Renders of both, the theme's render
/// beside them, and `appearance.get`'s answers.
fn appearance_section(golden: &mut Golden) {
    let mut s = golden.section("appearance");
    let (dir, mut session) = showcase();
    let call = |session: &mut ryucad::session::Session, m: &str, p: serde_json::Value| {
        ryucad::server::handle(
            session,
            ryucad::proto::Request::from_rpc(m, Some(p)).unwrap(),
        )
        .unwrap()
    };
    call(
        &mut session,
        "materials.set",
        serde_json::json!({"name": "brass", "density": "8.5 g/cm^3", "colour": "#b5a642",
                           "default": true}),
    );
    call(
        &mut session,
        "appearance.set",
        serde_json::json!({"entities": ["show"], "colour": "#4a78c2"}),
    );
    call(
        &mut session,
        "appearance.set",
        serde_json::json!({"entities": ["show/sphere"], "opacity": 0.35}),
    );
    call(
        &mut session,
        "appearance.set",
        serde_json::json!({"entities": ["show/cone"], "material": true}),
    );
    let v = call(
        &mut session,
        "inspect",
        serde_json::json!({"part": "show", "feature": "box"}),
    );
    let palette = [
        "#d03030", "#30a050", "#e0a020", "#8040c0", "#20a0c0", "#c06080",
    ];
    for (f, colour) in v["bodies"][0]["faces"]
        .as_array()
        .unwrap()
        .iter()
        .zip(palette)
    {
        call(
            &mut session,
            "appearance.set",
            serde_json::json!({"entities": [format!("show/box/{}", f["name"].as_str().unwrap())],
                               "colour": colour, "opacity": 0.8}),
        );
    }
    call(
        &mut session,
        "part.create",
        serde_json::json!({"part": "rack", "kind": "assembly"}),
    );
    for (id, x) in [("one", 0), ("two", 100)] {
        call(
            &mut session,
            "feature.add",
            serde_json::json!({"part": "rack", "type": "instance", "id": id, "of": "show",
                               "placement": {"origin": [x, 0, 0]}}),
        );
    }
    call(
        &mut session,
        "appearance.set",
        serde_json::json!({"entities": ["rack/two"], "colour": "#606060"}),
    );
    call(
        &mut session,
        "appearance.set",
        serde_json::json!({"entities": ["rack/two/torus"], "opacity": 0.5}),
    );
    for part in ["show", "rack"] {
        let v = call(
            &mut session,
            "appearance.get",
            serde_json::json!({"part": part}),
        );
        s.str(&ryucad::doc::canonical::to_string(&v["solids"]));
    }
    let renders = [
        serde_json::json!({"part": "show"}),
        serde_json::json!({"part": "show", "view": "front_top_left"}),
        serde_json::json!({"part": "show", "appearance": false}),
        serde_json::json!({"part": "rack"}),
    ];
    for mut params in renders {
        params["width"] = serde_json::json!(320);
        params["height"] = serde_json::json!(240);
        let req = ryucad::proto::Request::from_rpc("render", Some(params)).unwrap();
        let a =
            ryucad::server::handle_safely(&mut Some(session), None, None, dir.path(), req).unwrap();
        session = ryucad::session::Session::open(dir.path()).unwrap();
        let png = a.binary.unwrap();
        let mut r = png::Decoder::new(std::io::Cursor::new(png))
            .read_info()
            .unwrap();
        let mut buf = vec![0; r.output_buffer_size().unwrap()];
        let info = r.next_frame(&mut buf).unwrap();
        s.str(&format!("{:x}", md(&buf[..info.buffer_size()])));
    }
}

/// Renders of `session`'s project, each `params` at 320×240, hashed into
/// `s`; returns the session, opened again after each.
fn renders(
    s: &mut Section<'_>,
    dir: &std::path::Path,
    mut session: ryucad::session::Session,
    renders: Vec<serde_json::Value>,
) -> ryucad::session::Session {
    for mut params in renders {
        params["width"] = serde_json::json!(320);
        params["height"] = serde_json::json!(240);
        let req = ryucad::proto::Request::from_rpc("render", Some(params)).unwrap();
        let a = ryucad::server::handle_safely(&mut Some(session), None, None, dir, req).unwrap();
        session = ryucad::session::Session::open(dir).unwrap();
        let png = a.binary.unwrap();
        let mut r = png::Decoder::new(std::io::Cursor::new(png))
            .read_info()
            .unwrap();
        let mut buf = vec![0; r.output_buffer_size().unwrap()];
        let info = r.next_frame(&mut buf).unwrap();
        s.str(&format!("{:x}", md(&buf[..info.buffer_size()])));
    }
    session
}

/// The showcase cut: by an origin plane, by two planes from another
/// side, askew, in orthographic, translucent faces and all, and by a
/// named view that saved its planes.
fn sections_section(golden: &mut Golden) {
    let mut s = golden.section("sections");
    let (dir, mut session) = showcase();
    ryucad::server::handle(
        &mut session,
        ryucad::proto::Request::from_rpc(
            "appearance.set",
            Some(serde_json::json!({"entities": ["show/sphere"], "opacity": 0.4})),
        )
        .unwrap(),
    )
    .unwrap();
    let views = dir.path().join("parts/show/views");
    std::fs::create_dir_all(&views).unwrap();
    ryucad::doc::project::write_json(
        &views.join("cut.json"),
        &serde_json::json!({"eye_m": [0.25, -0.2, 0.15], "format": 2, "fov_deg": 30,
                            "kind": "ryucad.view", "projection": "perspective",
                            "sections": [{"origin_m": [0, 0.01, 0], "normal": [0, 1, 0]}],
                            "target_m": [0.03, 0.02, 0.01], "up": [0, 0, 1]}),
    )
    .unwrap();
    session.refresh().unwrap();
    renders(
        &mut s,
        dir.path(),
        session,
        vec![
            serde_json::json!({"part": "show", "section": [{"plane": "xy", "offset": 12}]}),
            serde_json::json!({"part": "show", "view": "front_top_left",
                               "section": [{"plane": "zx", "offset": 20, "flip": true},
                                           {"plane": "yz", "offset": 30}]}),
            serde_json::json!({"part": "show",
                               "section": [{"origin": [0, 0, 15], "normal": [1, 1, 0.5]}]}),
            serde_json::json!({"part": "show", "section": [{"plane": "xy", "offset": 8}],
                               "camera": {"eye": [200, -150, 120], "target": [30, 20, 10],
                                          "up": [0, 0, 1],
                                          "projection": {"orthographic": {"height": 140}}}}),
            serde_json::json!({"part": "show", "view": "cut"}),
        ],
    );
}

/// The showcase see-through (design 1838): all of it, all but the solid
/// a highlight points at, one solid among the rest, and cut.
fn xray_section(golden: &mut Golden) {
    let mut s = golden.section("xray");
    let (dir, mut session) = showcase();
    let v = ryucad::server::handle(
        &mut session,
        ryucad::proto::Request::from_rpc(
            "inspect",
            Some(serde_json::json!({"part": "show", "feature": "cylinder"})),
        )
        .unwrap(),
    )
    .unwrap();
    let name = v["bodies"][0]["faces"][0]["name"].as_str().unwrap();
    let face = format!("show/cylinder/{name}");
    renders(
        &mut s,
        dir.path(),
        session,
        vec![
            serde_json::json!({"part": "show", "xray": true}),
            serde_json::json!({"part": "show", "view": "front_top_left", "xray": true,
                               "highlight": [face]}),
            serde_json::json!({"part": "show", "see_through": ["show/box"]}),
            serde_json::json!({"part": "show", "xray": true, "see_through": ["show/sphere"],
                               "section": [{"plane": "xy", "offset": 12}],
                               "camera": {"eye": [200, -150, 120], "target": [30, 20, 10],
                                          "up": [0, 0, 1],
                                          "projection": {"orthographic": {"height": 140}}}}),
        ],
    );
}

/// A part `dt`: a box, a datum by every construction that reads it, a
/// sketch on an angled plane extruded, a ring revolved about a datum axis,
/// and a pocket mirrored in a midplane: each datum's report and every
/// solid's hash, rebuilt on one thread and on four; and renders with the
/// datums, a highlighted one, and without them.
fn datums_section(golden: &mut Golden) {
    use serde_json::json;
    let mut s = golden.section("datums");
    let call = |s: &mut ryucad::session::Session, m: &str, p: serde_json::Value| {
        ryucad::server::handle(s, ryucad::proto::Request::from_rpc(m, Some(p)).unwrap())
            .unwrap_or_else(|e| panic!("{m}: {e}"))
    };
    let dir = tempfile::tempdir().unwrap();
    ryucad::server::init(dir.path(), None).unwrap();
    let mut session = ryucad::session::Session::open(dir.path()).unwrap();
    call(&mut session, "part.create", json!({"part": "dt"}));
    let add = |s: &mut ryucad::session::Session, f: serde_json::Value| {
        let mut f = f;
        f["part"] = json!("dt");
        call(s, "feature.add", f);
    };
    add(
        &mut session,
        json!({"type": "box", "id": "b", "params": {"x": 30, "y": 20, "z": 8}}),
    );
    let face =
        |s: &mut ryucad::session::Session, n| format!("dt/b/{}", face_along(s, "dt", "b", n));
    let top = face(&mut session, [0.0, 0.0, 1.0]);
    let end = face(&mut session, [1.0, 0.0, 0.0]);
    let start = face(&mut session, [-1.0, 0.0, 0.0]);
    let body = call(
        &mut session,
        "inspect",
        json!({"part": "dt", "feature": "b"}),
    )["bodies"][0]
        .clone();
    let corner = |p: [f64; 3]| {
        let v = body["vertices"]
            .as_array()
            .unwrap()
            .iter()
            .find(|v| (0..3).all(|k| (v["point"][k].as_f64().unwrap() - p[k]).abs() < 1e-12))
            .unwrap();
        format!("dt/b/{}", v["name"].as_str().unwrap())
    };
    // `edge_between` names the blended part's solids.
    let front_top =
        edge_between(&body, "b", [0.0, 0.0, 0.008], [0.03, 0.0, 0.008]).replacen("bl/", "dt/", 1);
    for f in [
        json!({"type": "plane", "id": "off", "by": "offset", "from": top, "distance": "12.5 mm"}),
        json!({"type": "plane", "id": "tilt", "by": "angle", "from": top, "about": front_top,
               "angle": "17 deg"}),
        json!({"type": "plane", "id": "tri", "by": "three_points",
               "points": [corner([0.0, 0.0, 0.0]), corner([0.03, 0.02, 0.0]),
                          corner([0.0, 0.02, 0.008])]}),
        json!({"type": "plane", "id": "par", "by": "parallel", "from": "yz",
               "through": corner([0.03, 0.0, 0.0])}),
        json!({"type": "plane", "id": "ap", "by": "axis_point", "axis": "z",
               "point": corner([0.03, 0.02, 0.008])}),
        json!({"type": "plane", "id": "nt", "by": "normal_to", "curve": front_top, "at": "end"}),
        json!({"type": "plane", "id": "mid", "by": "midplane", "between": [start, end]}),
        json!({"type": "plane", "id": "wedge", "by": "midplane", "between": [top, "dt/tilt"]}),
        json!({"type": "axis", "id": "diag", "by": "two_points",
               "points": [corner([0.0, 0.0, 0.0]), corner([0.03, 0.02, 0.008])]}),
        json!({"type": "axis", "id": "hinge", "by": "planes", "between": ["dt/tilt", "dt/tri"]}),
        json!({"type": "axis", "id": "up", "by": "normal", "plane": "dt/tilt",
               "point": corner([0.03, 0.02, 0.008])}),
        json!({"type": "axis", "id": "zz", "by": "of", "axis": "z", "flip": true}),
        json!({"type": "point", "id": "q1", "by": "coordinates",
               "coordinates": ["1.5 mm", "2.25 mm", "3 mm"], "in": "dt/tilt"}),
        json!({"type": "point", "id": "q2", "by": "along", "curve": front_top, "from": "end",
               "fraction": "0.3"}),
        json!({"type": "point", "id": "q3", "by": "intersection", "between": ["dt/diag", "dt/off"]}),
        json!({"type": "point", "id": "q4", "by": "projection", "point": "dt/q1", "onto": "dt/hinge"}),
        json!({"type": "point", "id": "q5", "by": "midpoint", "points": ["dt/q2", "dt/q3"]}),
        json!({"type": "sketch", "id": "s", "plane": "dt/tilt"}),
    ] {
        add(&mut session, f);
    }
    let rect = |at: [f64; 2], [w, h]: [f64; 2]| {
        let mut ops: Vec<serde_json::Value> = Vec::new();
        for (i, p) in [
            at,
            [at[0] + w, at[1]],
            [at[0] + w, at[1] + h],
            [at[0], at[1] + h],
        ]
        .into_iter()
        .enumerate()
        {
            ops.push(json!({"op": "add", "id": format!("p{}", i + 1), "type": "point", "at": p}));
            ops.push(json!({"op": "add", "type": "fix", "a": format!("p{}", i + 1)}));
        }
        for i in 1..=4 {
            ops.push(json!({"op": "add", "id": format!("l{i}"), "type": "line",
                            "start": format!("p{i}"), "end": format!("p{}", i % 4 + 1)}));
        }
        ops
    };
    call(
        &mut session,
        "sketch.edit",
        json!({"part": "dt", "sketch": "s", "ops": rect([4.0, 3.0], [6.0, 4.0])}),
    );
    add(
        &mut session,
        json!({"type": "extrude", "id": "e", "sketch": "s", "extent": {"length": 3}}),
    );
    add(
        &mut session,
        json!({"type": "sketch", "id": "u", "plane": "zx"}),
    );
    call(
        &mut session,
        "sketch.edit",
        json!({"part": "dt", "sketch": "u", "ops": rect([0.0, 40.0], [5.0, 3.0])}),
    );
    add(
        &mut session,
        json!({"type": "revolve", "id": "r", "sketch": "u", "axis": "dt/zz", "angle": "full"}),
    );
    add(
        &mut session,
        json!({"type": "box", "id": "c", "operation": "cut", "targets": ["b"],
               "params": {"x": 4, "y": 4, "z": 3}, "placement": {"origin": [22, 8, 5]}}),
    );
    add(
        &mut session,
        json!({"type": "pattern", "id": "m", "form": "mirror", "features": ["c"],
               "plane": "dt/mid"}),
    );
    let part = Id::parse("dt", "part").unwrap();
    let p = session.project().part(&part).unwrap().clone();
    let mut answers = Vec::new();
    for threads in [1, 4] {
        let r = rayon::ThreadPoolBuilder::new()
            .num_threads(threads)
            .build()
            .unwrap()
            .install(|| rebuild_part(&p));
        assert_eq!(r.failed(), 0, "{:?}", r.features);
        let lines: Vec<String> = r
            .features
            .iter()
            .map(|(id, o)| {
                let o = o.as_ref().unwrap();
                match o.datum() {
                    Some(d) => format!("{id} {}", ryucad::doc::canonical::to_string(&d.report())),
                    None => format!("{id} {}", o.hash()),
                }
            })
            .collect();
        answers.push(lines);
    }
    assert_eq!(answers[0], answers[1], "one thread and four");
    for l in &answers[0] {
        s.str(l);
    }
    renders(
        &mut s,
        dir.path(),
        session,
        vec![
            json!({"part": "dt", "view": "iso"}),
            json!({"part": "dt", "view": "front", "highlight": ["dt/tilt"]}),
            json!({"part": "dt", "view": "iso", "datums": false}),
        ],
    );
}

/// A part `cs`: a box, a coordinate system by each construction on it, an
/// offset from one, a sketch on one extruded, a datum point of one's
/// origin; each datum's report and every solid's hash, rebuilt on one
/// thread and on four; and renders with the triads, one highlighted, and
/// without them (ryucad 46.C).
fn coordinate_systems_section(golden: &mut Golden) {
    use serde_json::json;
    let mut s = golden.section("coordinate_systems");
    let call = |s: &mut ryucad::session::Session, m: &str, p: serde_json::Value| {
        ryucad::server::handle(s, ryucad::proto::Request::from_rpc(m, Some(p)).unwrap())
            .unwrap_or_else(|e| panic!("{m}: {e}"))
    };
    let dir = tempfile::tempdir().unwrap();
    ryucad::server::init(dir.path(), None).unwrap();
    let mut session = ryucad::session::Session::open(dir.path()).unwrap();
    call(&mut session, "part.create", json!({"part": "cs"}));
    let add = |s: &mut ryucad::session::Session, f: serde_json::Value| {
        let mut f = f;
        f["part"] = json!("cs");
        call(s, "feature.add", f);
    };
    add(
        &mut session,
        json!({"type": "box", "id": "b", "params": {"x": 30, "y": 20, "z": 8}}),
    );
    let top = format!(
        "cs/b/{}",
        face_along(&mut session, "cs", "b", [0.0, 0.0, 1.0])
    );
    let body = call(
        &mut session,
        "inspect",
        json!({"part": "cs", "feature": "b"}),
    )["bodies"][0]
        .clone();
    let corner = |p: [f64; 3]| {
        let v = body["vertices"]
            .as_array()
            .unwrap()
            .iter()
            .find(|v| (0..3).all(|k| (v["point"][k].as_f64().unwrap() - p[k]).abs() < 1e-12))
            .unwrap();
        format!("cs/b/{}", v["name"].as_str().unwrap())
    };
    for f in [
        json!({"type": "coordinate_system", "id": "ax", "by": "axes",
               "origin": corner([0.03, 0.0, 0.008]), "z": top, "x": "y"}),
        json!({"type": "coordinate_system", "id": "pl", "by": "plane", "plane": top,
               "origin": corner([0.03, 0.02, 0.008])}),
        json!({"type": "coordinate_system", "id": "pt", "by": "points",
               "origin": corner([0.0, 0.0, 0.0]), "on_x": corner([0.03, 0.02, 0.0]),
               "in_xy": corner([0.0, 0.0, 0.008])}),
        json!({"type": "coordinate_system", "id": "of", "by": "offset", "from": "cs/pt",
               "translate": ["2.5 mm", "1.25 mm", "3 mm"],
               "rotate": [{"about": "z", "angle": "17 deg"}, {"about": "x", "angle": "90 deg"}]}),
        json!({"type": "point", "id": "q", "by": "of", "point": "cs/of"}),
        json!({"type": "sketch", "id": "s", "plane": "cs/of"}),
    ] {
        add(&mut session, f);
    }
    let mut ops: Vec<serde_json::Value> = Vec::new();
    for (i, p) in [[1.0, 1.0], [5.0, 1.0], [5.0, 4.0], [1.0, 4.0]]
        .into_iter()
        .enumerate()
    {
        ops.push(json!({"op": "add", "id": format!("p{}", i + 1), "type": "point", "at": p}));
        ops.push(json!({"op": "add", "type": "fix", "a": format!("p{}", i + 1)}));
    }
    for i in 1..=4 {
        ops.push(json!({"op": "add", "id": format!("l{i}"), "type": "line",
                        "start": format!("p{i}"), "end": format!("p{}", i % 4 + 1)}));
    }
    call(
        &mut session,
        "sketch.edit",
        json!({"part": "cs", "sketch": "s", "ops": ops}),
    );
    add(
        &mut session,
        json!({"type": "extrude", "id": "e", "sketch": "s", "extent": {"length": 2}}),
    );
    let part = Id::parse("cs", "part").unwrap();
    let p = session.project().part(&part).unwrap().clone();
    let mut answers = Vec::new();
    for threads in [1, 4] {
        let r = rayon::ThreadPoolBuilder::new()
            .num_threads(threads)
            .build()
            .unwrap()
            .install(|| rebuild_part(&p));
        assert_eq!(r.failed(), 0, "{:?}", r.features);
        let lines: Vec<String> = r
            .features
            .iter()
            .map(|(id, o)| {
                let o = o.as_ref().unwrap();
                match o.datum() {
                    Some(d) => format!("{id} {}", ryucad::doc::canonical::to_string(&d.report())),
                    None => format!("{id} {}", o.hash()),
                }
            })
            .collect();
        answers.push(lines);
    }
    assert_eq!(answers[0], answers[1], "one thread and four");
    for l in &answers[0] {
        s.str(l);
    }
    renders(
        &mut s,
        dir.path(),
        session,
        vec![
            json!({"part": "cs", "view": "iso"}),
            json!({"part": "cs", "view": "front", "highlight": ["cs/of"]}),
            json!({"part": "cs", "view": "iso", "datums": false}),
        ],
    );
}

/// Field bodies (ryufield 1.B): a gyroid block and a reused field, their
/// rebuild hashes on one thread and four.
fn fields_section(golden: &mut Golden) {
    use serde_json::json;
    let mut s = golden.section("fields");
    let call = |s: &mut ryucad::session::Session, m: &str, p: serde_json::Value| {
        ryucad::server::handle(s, ryucad::proto::Request::from_rpc(m, Some(p)).unwrap())
            .unwrap_or_else(|e| panic!("{m}: {e}"))
    };
    let dir = tempfile::tempdir().unwrap();
    ryucad::server::init(dir.path(), None).unwrap();
    let mut session = ryucad::session::Session::open(dir.path()).unwrap();
    call(&mut session, "part.create", json!({"part": "p"}));
    let gyroid = json!({"node": "tpms", "kind": "gyroid", "cell": "8 mm"});
    call(
        &mut session,
        "feature.add",
        json!({"part": "p", "type": "field", "id": "block",
        "resolution": "0.5 mm",
        "node": {"node": "intersect", "of": [
            {"node": "sheet", "thickness": "1 mm", "of": gyroid},
            {"node": "box", "size": ["16 mm", "16 mm", "8 mm"]}]}}),
    );
    call(
        &mut session,
        "feature.add",
        json!({"part": "p", "type": "field", "id": "g",
        "node": gyroid}),
    );
    call(
        &mut session,
        "feature.add",
        json!({"part": "p", "type": "field", "id": "ball",
        "resolution": "0.5 mm",
        "node": {"node": "intersect", "of": [
            {"node": "solid", "of": {"node": "field", "id": "g"}},
            {"node": "ball", "radius": "5 mm"}]}}),
    );
    let part = Id::parse("p", "part").unwrap();
    let p = session.project().part(&part).unwrap().clone();
    let mut answers = Vec::new();
    for threads in [1, 4] {
        let r = rayon::ThreadPoolBuilder::new()
            .num_threads(threads)
            .build()
            .unwrap()
            .install(|| rebuild_part(&p));
        assert_eq!(r.failed(), 0, "{:?}", r.features);
        answers.push(
            r.features
                .iter()
                .map(|(id, o)| format!("{id} {}", o.as_ref().unwrap().hash()))
                .collect::<Vec<_>>(),
        );
    }
    assert_eq!(answers[0], answers[1], "one thread and four");
    for line in &answers[0] {
        s.str(line);
    }
    // The gate's bracket at a tenth of its size (ryufield 1.C), its
    // gyroid, walls and resolution as the gate's would be at that size:
    // exported as 3MF in a new project on one thread and on four (so
    // neither answer is the other's cache), the same bytes.
    let mut bytes = Vec::new();
    for threads in [1, 4] {
        let (line, b) = rayon::ThreadPoolBuilder::new()
            .num_threads(threads)
            .build()
            .unwrap()
            .install(mini_bracket_3mf);
        s.str(&format!("mini {threads}: {line}"));
        bytes.push(b);
    }
    assert_eq!(bytes[0], bytes[1], "the 3MF on one thread and four");
    s.str(&format!("mini 3mf {}", blake3::hash(&bytes[0]).to_hex()));
}

/// The fields section's miniature bracket: a 6 x 4 x 2 mm block shelled
/// to 0.24 mm, a 1.6 mm gyroid of 0.12 mm walls filling it at 0.2 mm,
/// kept 0.4 mm off two solid bosses united in, exported as 3MF at chord
/// 0.02 mm: the export's `fields` and the file's bytes.
fn mini_bracket_3mf() -> (serde_json::Value, Vec<u8>) {
    use serde_json::json;
    let call = |s: &mut ryucad::session::Session, m: &str, p: serde_json::Value| {
        ryucad::server::handle(s, ryucad::proto::Request::from_rpc(m, Some(p)).unwrap())
            .unwrap_or_else(|e| panic!("{m}: {e}"))
    };
    let dir = tempfile::tempdir().unwrap();
    ryucad::server::init(dir.path(), None).unwrap();
    let mut session = ryucad::session::Session::open(dir.path()).unwrap();
    call(&mut session, "part.create", json!({"part": "mini"}));
    for (t, id, params, extra) in [
        (
            "box",
            "bracket",
            json!({"x": "6 mm", "y": "4 mm", "z": "2 mm"}),
            json!({}),
        ),
        (
            "cylinder",
            "bosses",
            json!({"radius": "0.5 mm", "height": "2 mm"}),
            json!({"placement": {"origin": ["1.25 mm", "2 mm", "0 mm"]}}),
        ),
        (
            "cylinder",
            "boss-2",
            json!({"radius": "0.5 mm", "height": "2 mm"}),
            json!({"placement": {"origin": ["4.75 mm", "2 mm", "0 mm"]},
                   "operation": "join", "targets": ["bosses"]}),
        ),
    ] {
        let mut f = json!({"part": "mini", "type": t, "id": id, "params": params});
        f.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        call(&mut session, "feature.add", f);
    }
    call(
        &mut session,
        "feature.add",
        json!({"part": "mini", "type": "field", "id": "infill",
        "resolution": "0.2 mm",
        "node": {"node": "subtract",
            "from": {"node": "intersect", "of": [
                {"node": "sheet", "thickness": "0.12 mm",
                 "of": {"node": "tpms", "kind": "gyroid", "cell": "1.6 mm"}},
                {"node": "offset", "by": "-0.12 mm",
                 "of": {"node": "distance", "body": "bracket"}}]},
            "minus": {"node": "offset", "by": "0.4 mm",
                      "of": {"node": "distance", "body": "bosses"}}}}),
    );
    call(
        &mut session,
        "feature.add",
        json!({"part": "mini", "type": "shell", "id": "skin",
        "target": "bracket", "thickness": "0.24 mm"}),
    );
    call(
        &mut session,
        "feature.add",
        json!({"part": "mini", "type": "boolean", "id": "mount",
        "op": "unite", "target": "bracket", "tools": ["bosses"]}),
    );
    // `export_stamped` with "0.0.0": the 3MF's `Application` names the
    // version, which a release stamps (#1669's class, ryucad 51.D).
    let out = dir.path().join("mini.3mf");
    let ask = ryucad::export::Ask {
        part: "mini".into(),
        out: Some(out.to_str().unwrap().into()),
        chord: Some("0.02 mm".into()),
        time_stamp: Some("2026-12-18T00:00:00".into()),
        ..Default::default()
    };
    let a = ryucad::export::export_stamped(&mut session, ask, "0.0.0")
        .unwrap_or_else(|e| panic!("export: {e}"));
    (a.result["fields"].clone(), std::fs::read(&out).unwrap())
}

/// Component parts (ryucad 46.D): one part per family at fixed
/// dimensions, each one's body hash, on one thread and four.
fn components_section(golden: &mut Golden) {
    use serde_json::json;
    let mut s = golden.section("components");
    let call = |s: &mut ryucad::session::Session, m: &str, p: serde_json::Value| {
        ryucad::server::handle(s, ryucad::proto::Request::from_rpc(m, Some(p)).unwrap())
            .unwrap_or_else(|e| panic!("{m}: {e}"))
    };
    let dir = tempfile::tempdir().unwrap();
    ryucad::server::init(dir.path(), None).unwrap();
    let mut session = ryucad::session::Session::open(dir.path()).unwrap();
    let families = [
        (
            "socket_head_screw",
            json!({"length": "8 mm", "head_diameter": "5.5 mm", "head_height": "3 mm",
                   "socket_across_flats": "2.5 mm", "socket_depth": "1.3 mm"}),
            "M3",
            None,
        ),
        (
            "button_head_screw",
            json!({"length": "10 mm", "head_diameter": "5.7 mm", "head_height": "1.65 mm",
                   "socket_across_flats": "2 mm", "socket_depth": "1.04 mm"}),
            "M3",
            None,
        ),
        (
            "countersunk_screw",
            json!({"length": "12 mm", "head_diameter": "6.72 mm", "head_angle": "90 deg",
                   "socket_across_flats": "2 mm", "socket_depth": "1.1 mm"}),
            "M3",
            None,
        ),
        (
            "slot_t_nut",
            json!({"width": "10 mm", "length": "12 mm", "height": "6 mm",
                   "shoulder_width": "6 mm", "shoulder_height": "2 mm"}),
            "M4",
            None,
        ),
        (
            "press_in_nut",
            json!({"body_diameter": "6.4 mm", "body_height": "1.5 mm",
                   "shank_diameter": "4.2 mm", "shank_height": "1 mm"}),
            "M3",
            None,
        ),
        (
            "rubber_mount",
            json!({"diameter": "20 mm", "height": "15 mm", "stud_length": "6 mm",
                   "bore_depth": "6 mm"}),
            "M5",
            Some(json!(["stud", "bore"])),
        ),
    ];
    for (family, dims, size, ends) in &families {
        let part = family.replace('_', "-");
        call(&mut session, "part.create", json!({"part": part}));
        let mut f = json!({"part": part, "type": "component", "id": "component",
                           "family": family, "dimensions": dims,
                           "thread": {"standard": "iso_metric", "size": size}});
        if let Some(e) = ends {
            f["ends"] = e.clone();
        }
        call(&mut session, "feature.add", f);
    }
    for (family, ..) in &families {
        let part = Id::parse(&family.replace('_', "-"), "part").unwrap();
        let p = session.project().part(&part).unwrap().clone();
        let mut answers = Vec::new();
        for threads in [1, 4] {
            let r = rayon::ThreadPoolBuilder::new()
                .num_threads(threads)
                .build()
                .unwrap()
                .install(|| rebuild_part(&p));
            assert_eq!(r.failed(), 0, "{family}: {:?}", r.features);
            let (_, o) = r.features.last().unwrap();
            answers.push(o.as_ref().unwrap().hash().to_string());
        }
        assert_eq!(answers[0], answers[1], "{family}: one thread and four");
        s.str(&format!("{family} {}", answers[0]));
    }
}

/// Fastener joints (ryucad 50.A): a plate counterbored for ISO 4762 M3 on
/// one tapped M3 6 deep, ten holes each in a row 10 mm apart, and three
/// screws: one beside its seat, one 0.3 mm out of line, one high above
/// its joint; `fasteners.list` with lone holes and `fasteners.check`,
/// canonical, at one thread and four.
fn fasteners_section(golden: &mut Golden) {
    use serde_json::json;
    let mut s = golden.section("fasteners");
    let call = |s: &mut ryucad::session::Session, m: &str, p: serde_json::Value| {
        ryucad::server::handle(s, ryucad::proto::Request::from_rpc(m, Some(p)).unwrap())
            .unwrap_or_else(|e| panic!("{m}: {e}"))
    };
    let build = || {
        let dir = tempfile::tempdir().unwrap();
        ryucad::server::init(dir.path(), None).unwrap();
        let mut ses = ryucad::session::Session::open(dir.path()).unwrap();
        for (id, z, spec) in [
            ("top", 5, "CBORE ISO4762 M3 THRU"),
            ("base", 10, "M3x0.5-6H 6 DEEP, DRILL 8 DEEP 118DEG"),
        ] {
            call(&mut ses, "part.create", json!({"part": id}));
            call(
                &mut ses,
                "feature.add",
                json!({"part": id, "type": "box", "id": "b", "params": {"x": 120, "y": 20, "z": z}}),
            );
            call(
                &mut ses,
                "feature.add",
                json!({"part": id, "type": "point", "id": "c", "by": "coordinates",
                       "coordinates": [10, 10, z]}),
            );
            call(
                &mut ses,
                "feature.add",
                json!({"part": id, "type": "hole", "id": "h", "spec": spec,
                       "targets": ["b"], "places": {"a": {"at": format!("{id}/c")}}}),
            );
            call(
                &mut ses,
                "feature.add",
                json!({"part": id, "type": "pattern", "id": "row", "features": ["h"],
                       "direction": "x", "spacing": 10, "count": 10}),
            );
        }
        call(&mut ses, "part.create", json!({"part": "screw"}));
        call(
            &mut ses,
            "feature.add",
            json!({"part": "screw", "type": "component", "id": "component",
                   "family": "socket_head_screw", "thread": "iso_metric:M3",
                   "dimensions": {"length": "8 mm", "head_diameter": "5.5 mm", "head_height": "3 mm",
                                  "socket_across_flats": "2.5 mm", "socket_depth": "1.3 mm"}}),
        );
        call(
            &mut ses,
            "part.create",
            json!({"part": "frame", "kind": "assembly"}),
        );
        call(
            &mut ses,
            "feature.add",
            json!({"part": "frame", "type": "instance", "id": "b", "of": "base", "fixed": true}),
        );
        call(
            &mut ses,
            "feature.add",
            json!({"part": "frame", "type": "instance", "id": "t", "of": "top",
                   "placement": {"origin": [0, 0, 10]}}),
        );
        for (id, x, z) in [("s1", 10.0, 12.0), ("s2", 20.3, 12.0), ("s3", 30.0, 20.0)] {
            call(
                &mut ses,
                "feature.add",
                json!({"part": "frame", "type": "instance", "id": id, "of": "screw",
                       "placement": {"origin": [x, 10.0, z]}}),
            );
        }
        let list = call(
            &mut ses,
            "fasteners.list",
            json!({"part": "frame", "holes": true}),
        );
        let check = call(&mut ses, "fasteners.check", json!({"part": "frame"}));
        (
            ryucad::doc::canonical::to_string(&list),
            ryucad::doc::canonical::to_string(&check),
        )
    };
    let answers: Vec<_> = [1, 4]
        .into_iter()
        .map(|n| {
            rayon::ThreadPoolBuilder::new()
                .num_threads(n)
                .stack_size(64 << 20)
                .build()
                .unwrap()
                .install(build)
        })
        .collect();
    assert_eq!(answers[0], answers[1], "one thread and four");
    s.str(&answers[0].0);
    s.str(&answers[0].1);
}

/// Paths and helices (plan 13.B): a filleted box's rim from one edge
/// propagated, a path of sketch curves across two sketches, helices right
/// and left, tapered and from a start point, a path along one, and datums
/// along, normal to and through them; each feature's report, on one
/// thread and four, and renders drawing them.
fn paths_section(golden: &mut Golden) {
    use serde_json::json;
    let mut s = golden.section("paths");
    let call = |s: &mut ryucad::session::Session, m: &str, p: serde_json::Value| {
        ryucad::server::handle(s, ryucad::proto::Request::from_rpc(m, Some(p)).unwrap())
            .unwrap_or_else(|e| panic!("{m}: {e}"))
    };
    let dir = tempfile::tempdir().unwrap();
    ryucad::server::init(dir.path(), None).unwrap();
    let mut session = ryucad::session::Session::open(dir.path()).unwrap();
    call(&mut session, "part.create", json!({"part": "pt"}));
    let add = |s: &mut ryucad::session::Session, f: serde_json::Value| {
        let mut f = f;
        f["part"] = json!("pt");
        call(s, "feature.add", f);
    };
    add(
        &mut session,
        json!({"type": "box", "id": "b", "params": {"x": 30, "y": 20, "z": 8}}),
    );
    let body = call(
        &mut session,
        "inspect",
        json!({"part": "pt", "feature": "b"}),
    )["bodies"][0]
        .clone();
    let edge = |a: [f64; 3], b: [f64; 3]| edge_between(&body, "b", a, b).replacen("bl/", "pt/", 1);
    let uprights: Vec<String> = [(0.0, 0.0), (0.03, 0.0), (0.03, 0.02), (0.0, 0.02)]
        .iter()
        .map(|(x, y)| edge([*x, *y, 0.0], [*x, *y, 0.008]))
        .collect();
    let front = edge([0.0, 0.0, 0.008], [0.03, 0.0, 0.008]);
    add(
        &mut session,
        json!({"type": "fillet", "id": "f", "radius": "3 mm", "edges": uprights}),
    );
    add(
        &mut session,
        json!({"type": "sketch", "id": "s1", "plane": "xy"}),
    );
    call(
        &mut session,
        "sketch.edit",
        json!({"part": "pt", "sketch": "s1", "ops": [
            {"op": "add", "id": "p1", "type": "point", "at": [-10, -10]},
            {"op": "add", "id": "p2", "type": "point", "at": [5, -10]},
            {"op": "add", "id": "l1", "type": "line", "start": "p1", "end": "p2"}
        ]}),
    );
    // On zx moved to y = -10 mm: its x along z, its y along x.
    add(
        &mut session,
        json!({"type": "plane", "id": "y10", "by": "offset", "from": "zx", "distance": "-10 mm"}),
    );
    add(
        &mut session,
        json!({"type": "sketch", "id": "s2", "plane": "pt/y10"}),
    );
    call(
        &mut session,
        "sketch.edit",
        json!({"part": "pt", "sketch": "s2", "ops": [
            {"op": "add", "id": "c", "type": "point", "at": [4, 5]},
            {"op": "add", "id": "a", "type": "point", "at": [4, 9]},
            {"op": "add", "id": "z", "type": "point", "at": [0, 5]},
            {"op": "add", "id": "a1", "type": "arc", "center": "c", "start": "a", "end": "z"}
        ]}),
    );
    for f in [
        json!({"type": "path", "id": "rim", "segments": [{"curve": front, "propagate": true}]}),
        json!({"type": "helix", "id": "h1", "axis": "z", "radius": "6 mm", "pitch": "1.5 mm",
               "turns": "4.25"}),
        json!({"type": "point", "id": "st", "by": "coordinates",
               "coordinates": ["40 mm", "5 mm", "0"]}),
        json!({"type": "axis", "id": "ax", "by": "normal", "plane": "xy",
               "point": "pt/st"}),
        json!({"type": "helix", "id": "h2", "axis": "pt/ax", "radius": "4 mm", "height": "12 mm",
               "turns": 3, "hand": "left", "taper": "-7.5 deg"}),
        json!({"type": "path", "id": "along", "segments": ["pt/h1"], "reverse": true}),
        json!({"type": "point", "id": "q1", "by": "along", "curve": "pt/rim", "from": "start",
               "fraction": "0.4"}),
        json!({"type": "plane", "id": "n1", "by": "normal_to", "curve": "pt/h2", "at": "end"}),
        json!({"type": "plane", "id": "z3", "by": "offset", "from": "xy", "distance": "3 mm"}),
        json!({"type": "point", "id": "q2", "by": "intersection", "between": ["pt/along", "pt/z3"]}),
        json!({"type": "axis", "id": "a2", "by": "of", "axis": "pt/h2"}),
    ] {
        add(&mut session, f);
    }
    // A path of sketch curves across the two sketches, added last: its
    // arc's end meets the line where it ends.
    add(
        &mut session,
        json!({"type": "path", "id": "w", "segments": ["pt/s1/l1", "pt/s2/a1"]}),
    );
    let part = Id::parse("pt", "part").unwrap();
    let p = session.project().part(&part).unwrap().clone();
    let mut answers = Vec::new();
    for threads in [1, 4] {
        let r = rayon::ThreadPoolBuilder::new()
            .num_threads(threads)
            .build()
            .unwrap()
            .install(|| rebuild_part(&p));
        assert_eq!(r.failed(), 0, "{:?}", r.features);
        let lines: Vec<String> = r
            .features
            .iter()
            .map(|(id, o)| {
                let o = o.as_ref().unwrap();
                match (o.datum(), o.path()) {
                    (Some(d), _) => {
                        format!("{id} {}", ryucad::doc::canonical::to_string(&d.report()))
                    }
                    (_, Some(m)) => format!(
                        "{id} {} {}",
                        m.hash,
                        ryucad::doc::canonical::to_string(&m.report(&part))
                    ),
                    _ => format!("{id} {}", o.hash()),
                }
            })
            .collect();
        answers.push(lines);
    }
    assert_eq!(answers[0], answers[1], "one thread and four");
    for l in &answers[0] {
        s.str(l);
    }
    renders(
        &mut s,
        dir.path(),
        session,
        vec![
            json!({"part": "pt", "view": "iso"}),
            json!({"part": "pt", "view": "top", "highlight": ["pt/rim"]}),
            json!({"part": "pt", "view": "iso", "datums": false}),
        ],
    );
}

/// Sweeps along paths (plan 14.A): a circle up a line, a square twisted
/// and scaled up another, a circle along a path of a line and a tangent
/// arc, and a box's top face swept up and joined to it; each sweep's body
/// by hash, passing the self-intersection check, with its report, on one
/// thread and four, and a render.
fn sweeps_along_section(golden: &mut Golden) {
    use serde_json::json;
    let mut s = golden.section("sweeps_along");
    let call = |s: &mut ryucad::session::Session, m: &str, p: serde_json::Value| {
        ryucad::server::handle(s, ryucad::proto::Request::from_rpc(m, Some(p)).unwrap())
            .unwrap_or_else(|e| panic!("{m}: {e}"))
    };
    let dir = tempfile::tempdir().unwrap();
    ryucad::server::init(dir.path(), None).unwrap();
    let mut session = ryucad::session::Session::open(dir.path()).unwrap();
    call(&mut session, "part.create", json!({"part": "pt"}));
    let add = |s: &mut ryucad::session::Session, f: serde_json::Value| {
        let mut f = f;
        f["part"] = json!("pt");
        call(s, "feature.add", f);
    };
    let sketch =
        |s: &mut ryucad::session::Session, id: &str, plane: &str, ops: serde_json::Value| {
            add(s, json!({"type": "sketch", "id": id, "plane": plane}));
            call(
                s,
                "sketch.edit",
                json!({"part": "pt", "sketch": id, "ops": ops}),
            );
        };
    let line = |a: [f64; 2], b: [f64; 2]| {
        json!([
            {"op": "add", "id": "a", "type": "point", "at": a},
            {"op": "add", "id": "b", "type": "point", "at": b},
            {"op": "add", "id": "l1", "type": "line", "start": "a", "end": "b"}
        ])
    };
    add(
        &mut session,
        json!({"type": "box", "id": "b", "params": {"x": 20, "y": 20, "z": 6}}),
    );
    sketch(
        &mut session,
        "c",
        "xy",
        json!([
            {"op": "add", "id": "o", "type": "point", "at": [40, 0]},
            {"op": "add", "id": "ci", "type": "circle", "center": "o", "r": 3}
        ]),
    );
    sketch(&mut session, "up", "zx", line([0.0, 40.0], [25.0, 40.0]));
    sketch(
        &mut session,
        "sq",
        "xy",
        json!([
            {"op": "add", "id": "p1", "type": "point", "at": [-42, -2]},
            {"op": "add", "id": "p2", "type": "point", "at": [-38, -2]},
            {"op": "add", "id": "p3", "type": "point", "at": [-38, 2]},
            {"op": "add", "id": "p4", "type": "point", "at": [-42, 2]},
            {"op": "add", "id": "l1", "type": "line", "start": "p1", "end": "p2"},
            {"op": "add", "id": "l2", "type": "line", "start": "p2", "end": "p3"},
            {"op": "add", "id": "l3", "type": "line", "start": "p3", "end": "p4"},
            {"op": "add", "id": "l4", "type": "line", "start": "p4", "end": "p1"}
        ]),
    );
    sketch(&mut session, "up2", "zx", line([0.0, -40.0], [20.0, -40.0]));
    // A bend on zx moved to y = -40 mm: up z from the y axis, then a
    // quarter turn towards +x (sketch x is z, sketch y is x).
    add(
        &mut session,
        json!({"type": "plane", "id": "y40", "by": "offset", "from": "zx", "distance": "-40 mm"}),
    );
    add(
        &mut session,
        json!({"type": "sketch", "id": "bend", "plane": "pt/y40"}),
    );
    call(
        &mut session,
        "sketch.edit",
        json!({"part": "pt", "sketch": "bend", "ops": [
            {"op": "add", "id": "a", "type": "point", "at": [0, 0]},
            {"op": "add", "id": "b", "type": "point", "at": [10, 0]},
            {"op": "add", "id": "c", "type": "point", "at": [10, 15]},
            {"op": "add", "id": "e", "type": "point", "at": [25, 15]},
            {"op": "add", "id": "l1", "type": "line", "start": "a", "end": "b"},
            {"op": "add", "id": "a1", "type": "arc", "center": "c", "start": "b", "end": "e"}
        ]}),
    );
    sketch(
        &mut session,
        "c2",
        "xy",
        json!([
            {"op": "add", "id": "o", "type": "point", "at": [0, -40]},
            {"op": "add", "id": "ci", "type": "circle", "center": "o", "r": 2}
        ]),
    );
    add(
        &mut session,
        json!({"type": "path", "id": "pb", "segments": ["pt/bend/l1", "pt/bend/a1"]}),
    );
    let top = face_along(&mut session, "pt", "b", [0.0, 0.0, 1.0]);
    sketch(&mut session, "rise", "zx", line([6.0, 10.0], [16.0, 10.0]));
    for f in [
        json!({"type": "sweep", "id": "w1", "sketch": "c", "path": "pt/up/l1"}),
        json!({"type": "sweep", "id": "w2", "sketch": "sq", "path": "pt/up2/l1",
               "twist": "120 deg", "scale": "0.6"}),
        json!({"type": "sweep", "id": "w3", "sketch": "c2", "path": "pb"}),
        json!({"type": "sweep", "id": "w4", "face": format!("pt/b/{top}"), "path": "pt/rise/l1",
               "operation": "join", "targets": ["b"]}),
    ] {
        add(&mut session, f);
    }
    let part = Id::parse("pt", "part").unwrap();
    let p = session.project().part(&part).unwrap().clone();
    let mut answers = Vec::new();
    for threads in [1, 4] {
        let r = rayon::ThreadPoolBuilder::new()
            .num_threads(threads)
            .build()
            .unwrap()
            .install(|| rebuild_part(&p));
        assert_eq!(r.failed(), 0, "{:?}", r.features);
        let mut lines = Vec::new();
        for (id, o) in &r.features {
            let o = o.as_ref().unwrap();
            let Some(Ok(Feature::Sweep(w))) = p.features.get(id) else {
                continue;
            };
            for (solid, b) in o.solids() {
                assert_eq!(ryukei::check::check_intersections(&b.body), [], "{id}");
                lines.push(format!("{id} {solid} {}", b.hash));
            }
            let d = ryucad::along::described(&p, id, w, &r).unwrap();
            lines.push(format!("{id} {}", ryucad::doc::canonical::to_string(&d)));
        }
        answers.push(lines);
    }
    assert_eq!(answers[0], answers[1], "one thread and four");
    for l in &answers[0] {
        s.str(l);
    }
    renders(
        &mut s,
        dir.path(),
        session,
        vec![json!({"part": "pt", "view": "iso"})],
    );
}

/// Lofts (plan 14.B): a square to a smaller one on a datum plane facing
/// back (turned over), the same pinned a quarter turn round by `loops`,
/// three circles on datum planes with end tangents, and a box's top face
/// lofted to a sketch above it and joined; each loft's body by hash,
/// passing the self-intersection check, with its report, on one thread
/// and four, and a render.
fn lofts_section(golden: &mut Golden) {
    use serde_json::json;
    let mut s = golden.section("lofts");
    let call = |s: &mut ryucad::session::Session, m: &str, p: serde_json::Value| {
        ryucad::server::handle(s, ryucad::proto::Request::from_rpc(m, Some(p)).unwrap())
            .unwrap_or_else(|e| panic!("{m}: {e}"))
    };
    let dir = tempfile::tempdir().unwrap();
    ryucad::server::init(dir.path(), None).unwrap();
    let mut session = ryucad::session::Session::open(dir.path()).unwrap();
    call(&mut session, "part.create", json!({"part": "pt"}));
    let add = |s: &mut ryucad::session::Session, f: serde_json::Value| {
        let mut f = f;
        f["part"] = json!("pt");
        call(s, "feature.add", f);
    };
    let sketch =
        |s: &mut ryucad::session::Session, id: &str, plane: &str, ops: serde_json::Value| {
            add(s, json!({"type": "sketch", "id": id, "plane": plane}));
            call(
                s,
                "sketch.edit",
                json!({"part": "pt", "sketch": id, "ops": ops}),
            );
        };
    let square = |x: f64, y: f64, a: f64| {
        let h = a / 2.0;
        json!([
            {"op": "add", "id": "p1", "type": "point", "at": [x - h, y - h]},
            {"op": "add", "id": "p2", "type": "point", "at": [x + h, y - h]},
            {"op": "add", "id": "p3", "type": "point", "at": [x + h, y + h]},
            {"op": "add", "id": "p4", "type": "point", "at": [x - h, y + h]},
            {"op": "add", "id": "l1", "type": "line", "start": "p1", "end": "p2"},
            {"op": "add", "id": "l2", "type": "line", "start": "p2", "end": "p3"},
            {"op": "add", "id": "l3", "type": "line", "start": "p3", "end": "p4"},
            {"op": "add", "id": "l4", "type": "line", "start": "p4", "end": "p1"}
        ])
    };
    let circle = |x: f64, y: f64, r: f64| {
        json!([
            {"op": "add", "id": "o", "type": "point", "at": [x, y]},
            {"op": "add", "id": "ci", "type": "circle", "center": "o", "r": r}
        ])
    };
    let level = |s: &mut ryucad::session::Session, id: &str, mm: f64, flip: bool| {
        let mut f = json!({"type": "plane", "id": id, "by": "offset", "from": "xy",
                           "distance": format!("{mm} mm")});
        if flip {
            f["flip"] = json!(true);
        }
        add(s, f);
    };
    add(
        &mut session,
        json!({"type": "box", "id": "b", "params": {"x": 20, "y": 20, "z": 6}}),
    );
    sketch(&mut session, "q1", "xy", square(40.0, 0.0, 10.0));
    level(&mut session, "back", 12.0, true);
    // On a plane facing down, sketch y runs the other way.
    sketch(&mut session, "q2", "pt/back", square(40.0, 0.0, 5.0));
    sketch(&mut session, "c1", "xy", circle(-40.0, 0.0, 3.0));
    level(&mut session, "m", 10.0, false);
    sketch(&mut session, "c2", "pt/m", circle(-40.0, 0.0, 5.0));
    level(&mut session, "t", 20.0, false);
    sketch(&mut session, "c3", "pt/t", circle(-40.0, 0.0, 2.0));
    level(&mut session, "over", 16.0, false);
    sketch(&mut session, "q3", "pt/over", square(10.0, 10.0, 6.0));
    let top = face_along(&mut session, "pt", "b", [0.0, 0.0, 1.0]);
    for f in [
        json!({"type": "loft", "id": "f1", "sections": ["q1", "q2"]}),
        json!({"type": "loft", "id": "f2", "sections": [
            {"section": "q1", "loops": ["p1"]}, {"section": "q2", "loops": ["l2"]}]}),
        json!({"type": "loft", "id": "f3", "sections": ["c1", "c2", "c3"],
               "start_tangent": "normal", "end_tangent": "z", "end_weight": "0.5"}),
        json!({"type": "loft", "id": "f4", "sections": [format!("pt/b/{top}"), "q3"],
               "operation": "join", "targets": ["b"]}),
    ] {
        add(&mut session, f);
    }
    let part = Id::parse("pt", "part").unwrap();
    let p = session.project().part(&part).unwrap().clone();
    let mut answers = Vec::new();
    for threads in [1, 4] {
        let r = rayon::ThreadPoolBuilder::new()
            .num_threads(threads)
            .build()
            .unwrap()
            .install(|| rebuild_part(&p));
        assert_eq!(r.failed(), 0, "{:?}", r.features);
        let mut lines = Vec::new();
        for (id, o) in &r.features {
            let o = o.as_ref().unwrap();
            let Some(Ok(Feature::Loft(l))) = p.features.get(id) else {
                continue;
            };
            for (solid, b) in o.solids() {
                assert_eq!(ryukei::check::check_intersections(&b.body), [], "{id}");
                lines.push(format!("{id} {solid} {}", b.hash));
            }
            let d = ryucad::loft::described(&p, id, l, &r).unwrap();
            lines.push(format!("{id} {}", ryucad::doc::canonical::to_string(&d)));
        }
        answers.push(lines);
    }
    assert_eq!(answers[0], answers[1], "one thread and four");
    for l in &answers[0] {
        s.str(l);
    }
    renders(
        &mut s,
        dir.path(),
        session,
        vec![json!({"part": "pt", "view": "iso"})],
    );
}

/// Surface sweeps and planar faces (ryucad 18.A): an extruded arc, a
/// revolved dome, an open line swept along a bend, two chains lofted, a
/// square's planar face; every body bit for bit on one thread and four,
/// each a sheet checking clean; then renders of them from in front and
/// behind (a sheet's back tinted) and cut by a section through them
/// (never capped).
fn surfaces_section(golden: &mut Golden) {
    use serde_json::json;
    let mut s = golden.section("surfaces");
    let call = |s: &mut ryucad::session::Session, m: &str, p: serde_json::Value| {
        ryucad::server::handle(s, ryucad::proto::Request::from_rpc(m, Some(p)).unwrap())
            .unwrap_or_else(|e| panic!("{m}: {e}"))
    };
    let dir = tempfile::tempdir().unwrap();
    ryucad::server::init(dir.path(), None).unwrap();
    let mut session = ryucad::session::Session::open(dir.path()).unwrap();
    call(&mut session, "part.create", json!({"part": "su"}));
    let add = |s: &mut ryucad::session::Session, f: serde_json::Value| {
        let mut f = f;
        f["part"] = json!("su");
        call(s, "feature.add", f);
    };
    let sketch =
        |s: &mut ryucad::session::Session, id: &str, plane: &str, ops: serde_json::Value| {
            add(s, json!({"type": "sketch", "id": id, "plane": plane}));
            call(
                s,
                "sketch.edit",
                json!({"part": "su", "sketch": id, "ops": ops}),
            );
        };
    sketch(
        &mut session,
        "arc",
        "xy",
        json!([
            {"op": "add", "id": "o", "type": "point", "at": [0, 0]},
            {"op": "add", "id": "p", "type": "point", "at": [10, 0]},
            {"op": "add", "id": "q", "type": "point", "at": [0, 10]},
            {"op": "add", "id": "a1", "type": "arc", "center": "o", "start": "p", "end": "q"}
        ]),
    );
    add(
        &mut session,
        json!({"type": "extrude", "id": "wall", "sketch": "arc", "surface": true,
               "extent": {"type": "blind", "length": "20 mm"}}),
    );
    sketch(
        &mut session,
        "dome",
        "zx",
        json!([
            {"op": "add", "id": "o", "type": "point", "at": [0, -25]},
            {"op": "add", "id": "p", "type": "point", "at": [0, -17]},
            {"op": "add", "id": "q", "type": "point", "at": [8, -25]},
            {"op": "add", "id": "a1", "type": "arc", "center": "o", "start": "q", "end": "p"},
            {"op": "add", "id": "ax", "type": "line", "start": "o", "end": "q", "construction": true}
        ]),
    );
    add(
        &mut session,
        json!({"type": "revolve", "id": "cap", "sketch": "dome", "axis": "ax",
               "angle": "full", "surface": true}),
    );
    sketch(
        &mut session,
        "sq",
        "xy",
        json!([
            {"op": "add", "id": "p1", "type": "point", "at": [20, 0]},
            {"op": "add", "id": "p2", "type": "point", "at": [30, 0]},
            {"op": "add", "id": "p3", "type": "point", "at": [30, 10]},
            {"op": "add", "id": "p4", "type": "point", "at": [20, 10]},
            {"op": "add", "id": "l1", "type": "line", "start": "p1", "end": "p2"},
            {"op": "add", "id": "l2", "type": "line", "start": "p2", "end": "p3"},
            {"op": "add", "id": "l3", "type": "line", "start": "p3", "end": "p4"},
            {"op": "add", "id": "l4", "type": "line", "start": "p4", "end": "p1"}
        ]),
    );
    add(
        &mut session,
        json!({"type": "planar", "id": "pad", "sketch": "sq"}),
    );
    // An open line swept up and round a bend.
    sketch(
        &mut session,
        "band",
        "xy",
        json!([
            {"op": "add", "id": "a", "type": "point", "at": [38, 0]},
            {"op": "add", "id": "b", "type": "point", "at": [42, 0]},
            {"op": "add", "id": "l1", "type": "line", "start": "a", "end": "b"}
        ]),
    );
    sketch(
        &mut session,
        "bend",
        "zx",
        json!([
            {"op": "add", "id": "a", "type": "point", "at": [0, 40]},
            {"op": "add", "id": "b", "type": "point", "at": [10, 40]},
            {"op": "add", "id": "c", "type": "point", "at": [10, 55]},
            {"op": "add", "id": "e", "type": "point", "at": [25, 55]},
            {"op": "add", "id": "l1", "type": "line", "start": "a", "end": "b"},
            {"op": "add", "id": "a1", "type": "arc", "center": "c", "start": "b", "end": "e"}
        ]),
    );
    add(
        &mut session,
        json!({"type": "path", "id": "pb", "segments": ["su/bend/l1", "su/bend/a1"]}),
    );
    add(
        &mut session,
        json!({"type": "sweep", "id": "ribbon", "sketch": "band", "path": "su/pb",
               "surface": true}),
    );
    // Two chains lofted: a line on xy and one 10 mm above, drawn back.
    sketch(
        &mut session,
        "la",
        "xy",
        json!([
            {"op": "add", "id": "a", "type": "point", "at": [-20, 0]},
            {"op": "add", "id": "b", "type": "point", "at": [-10, 0]},
            {"op": "add", "id": "l1", "type": "line", "start": "a", "end": "b"}
        ]),
    );
    add(
        &mut session,
        json!({"type": "plane", "id": "up", "by": "offset", "from": "xy", "distance": "10 mm"}),
    );
    sketch(
        &mut session,
        "lb",
        "su/up",
        json!([
            {"op": "add", "id": "a", "type": "point", "at": [-8, 0]},
            {"op": "add", "id": "b", "type": "point", "at": [-20, 2]},
            {"op": "add", "id": "l1", "type": "line", "start": "a", "end": "b"}
        ]),
    );
    add(
        &mut session,
        json!({"type": "loft", "id": "skin", "sections": ["la", "lb"], "surface": true}),
    );
    let part = Id::parse("su", "part").unwrap();
    let p = session.project().part(&part).unwrap().clone();
    let mut answers = Vec::new();
    for threads in [1, 4] {
        let r = rayon::ThreadPoolBuilder::new()
            .num_threads(threads)
            .build()
            .unwrap()
            .install(|| rebuild_part(&p));
        assert_eq!(r.failed(), 0, "{:?}", r.features);
        let mut lines = Vec::new();
        for (id, o) in &r.features {
            let o = o.as_ref().unwrap();
            for (solid, b) in o.solids() {
                assert_eq!(b.body.kind(), ryukei::topo::BodyKind::Sheet, "{id}");
                assert_eq!(ryukei::check::check_intersections(&b.body), [], "{id}");
                lines.push(format!("{id} {solid} {}", b.hash));
            }
        }
        lines.push(r.hash.clone());
        answers.push(lines);
    }
    assert_eq!(answers[0], answers[1], "one thread and four");
    for l in &answers[0] {
        s.str(l);
    }
    renders(
        &mut s,
        dir.path(),
        session,
        vec![
            json!({"part": "su", "view": "iso"}),
            json!({"part": "su", "view": "back_bottom_left"}),
            json!({"part": "su", "view": "iso", "section": [{"plane": "zx", "offset": 5}]}),
        ],
    );
}

/// A protocol call a section's builder makes.
type Call<'a> = dyn FnMut(&str, serde_json::Value) -> serde_json::Value + 'a;

/// A part `name`'s features, built through the protocol by `build` in a
/// project of its own, rebuilt on one thread and on four: each body's
/// dump, kind and boundaries (checked clean), and the rebuild report's
/// `fill` and `consumes` of each feature that has one (plan 18.B).
fn surface_part_section(
    golden: &mut Golden,
    name: &'static str,
    part: &str,
    build: fn(&mut Call<'_>),
) {
    use serde_json::json;
    let mut s = golden.section(name);
    let dir = tempfile::tempdir().unwrap();
    ryucad::server::init(dir.path(), None).unwrap();
    let mut session = ryucad::session::Session::open(dir.path()).unwrap();
    let mut call = |m: &str, p: serde_json::Value| {
        ryucad::server::handle(
            &mut session,
            ryucad::proto::Request::from_rpc(m, Some(p)).unwrap(),
        )
        .unwrap_or_else(|e| panic!("{m}: {e}"))
    };
    call("part.create", json!({"part": part}));
    build(&mut call);
    let report = call("rebuild", json!({"part": part}));
    let p = session
        .project()
        .part(&Id::parse(part, "part").unwrap())
        .unwrap()
        .clone();
    let on = |n: usize| {
        rayon::ThreadPoolBuilder::new()
            .num_threads(n)
            .build()
            .unwrap()
            .install(|| rebuild_part(&p))
    };
    let (one, four) = (on(1), on(4));
    assert_eq!(one.failed(), 0, "{:?}", one.features);
    assert_eq!(one.hash, four.hash, "one thread and four");
    for (id, o) in &one.features {
        let o = o.as_ref().unwrap();
        for (solid, b) in o.solids() {
            assert_eq!(ryukei::check::check_intersections(&b.body), [], "{id}");
            s.str(&format!(
                "{id} {solid} {} {} faces {} boundaries {}",
                b.hash,
                ryucad::kind::name(&b.body),
                b.body.faces().count(),
                ryucad::kind::boundaries(&b.body)
            ));
            s.str(&b.body.dump());
        }
    }
    for f in report["parts"][0]["features"].as_array().unwrap() {
        for key in ["fill", "consumes"] {
            if let Some(v) = f.get(key) {
                s.str(&format!(
                    "{} {key} {}",
                    f["id"],
                    ryucad::doc::canonical::to_string(v)
                ));
            }
        }
    }
    s.str(&one.hash);
}

/// The ops drawing a square of side `a` mm from `(x, y)`, lines `l1`..`l4`.
fn square_ops(x: f64, y: f64, a: f64) -> serde_json::Value {
    let p = [[x, y], [x + a, y], [x + a, y + a], [x, y + a]];
    let mut ops = Vec::new();
    for (i, q) in p.iter().enumerate() {
        ops.push(
            serde_json::json!({"op": "add", "id": format!("p{}", i + 1), "type": "point", "at": q}),
        );
    }
    for i in 1..=4 {
        ops.push(
            serde_json::json!({"op": "add", "id": format!("l{i}"), "type": "line",
                        "start": format!("p{i}"), "end": format!("p{}", i % 4 + 1)}),
        );
    }
    serde_json::Value::Array(ops)
}

/// Each face of `feature`'s body in part `part`, as `<part>/<feature>/<name>`.
fn faces_of(call: &mut Call<'_>, part: &str, feature: &str) -> Vec<String> {
    let v = call(
        "inspect",
        serde_json::json!({"part": part, "feature": feature}),
    );
    v["bodies"][0]["faces"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| format!("{part}/{feature}/{}", f["name"].as_str().unwrap()))
        .collect()
}

/// Fills (a pentagon, a quad tangent to a quarter cylinder sheet) and
/// extracts (a box's top, and all its faces as a closed sheet).
fn fills_section(golden: &mut Golden) {
    surface_part_section(golden, "fills", "fi", |call| {
        use serde_json::json;
        call(
            "feature.add",
            json!({"part": "fi", "type": "sketch", "id": "pent", "plane": "xy"}),
        );
        let mut ops = Vec::new();
        for k in 0..5 {
            let (sn, c) = ryukei::math::sin_cos((72.0 * k as f64).to_radians());
            ops.push(
                json!({"op": "add", "id": format!("p{}", k + 1), "type": "point",
                            "at": [10.0 * c, 10.0 * sn]}),
            );
        }
        for k in 0..5 {
            ops.push(json!({"op": "add", "id": format!("l{}", k + 1), "type": "line",
                            "start": format!("p{}", k + 1), "end": format!("p{}", (k + 1) % 5 + 1)}));
        }
        call(
            "sketch.edit",
            json!({"part": "fi", "sketch": "pent", "ops": ops}),
        );
        let sides: Vec<_> = (1..=5)
            .map(|k| json!({"curve": format!("fi/pent/l{k}")}))
            .collect();
        call(
            "feature.add",
            json!({"part": "fi", "type": "fill", "id": "f5", "sides": sides}),
        );
        call(
            "feature.add",
            json!({"part": "fi", "type": "box", "id": "b",
            "params": {"x": 10, "y": 20, "z": 5}, "placement": {"origin": [30, 0, 0]}}),
        );
        let faces = faces_of(call, "fi", "b");
        call(
            "feature.add",
            json!({"part": "fi", "type": "extract", "id": "x",
            "faces": [faces[0].clone()]}),
        );
        call(
            "feature.add",
            json!({"part": "fi", "type": "extract", "id": "xall",
            "faces": faces}),
        );
    });
}

/// Trims and splits by tools (ryucad 18.C): a 20 mm planar sheet trimmed
/// by a box over its middle, its twin split both ways; a 10 mm box split
/// by a wall, its twin by another box's face; a wall cut by a box, offset
/// by 1 mm, and mirrored as a new sheet. Every body checked clean, one
/// thread and four alike; then the part as STEP in meters, binary STL,
/// 3MF and usda (each file's hash a line) with the warnings' codes.
fn trims_section(golden: &mut Golden) {
    use serde_json::json;
    let mut s = golden.section("trims");
    let dir = tempfile::tempdir().unwrap();
    ryucad::server::init(dir.path(), None).unwrap();
    let mut session = ryucad::session::Session::open(dir.path()).unwrap();
    let part = "tr";
    {
        let mut call = |m: &str, p: serde_json::Value| {
            ryucad::server::handle(
                &mut session,
                ryucad::proto::Request::from_rpc(m, Some(p)).unwrap(),
            )
            .unwrap_or_else(|e| panic!("{m}: {e}"))
        };
        let add = |call: &mut Call<'_>, f: serde_json::Value| {
            let mut f = f;
            f["part"] = json!(part);
            call("feature.add", f);
        };
        call("part.create", json!({"part": part}));
        // A sheet trimmed by a box, and its twin split both ways.
        for (k, x, keep) in [("a", 0.0, "behind"), ("b", 40.0, "both")] {
            add(
                &mut call,
                json!({"type": "sketch", "id": format!("k{k}"), "plane": "xy"}),
            );
            call(
                "sketch.edit",
                json!({"part": part, "sketch": format!("k{k}"), "ops": square_ops(x, 0.0, 20.0)}),
            );
            add(
                &mut call,
                json!({"type": "planar", "id": format!("s{k}"), "sketch": format!("k{k}")}),
            );
            add(
                &mut call,
                json!({"type": "box", "id": format!("b{k}"), "params": {"x": 10, "y": 30, "z": 10},
                       "placement": {"origin": [x + 5.0, -5, -5]}}),
            );
            add(
                &mut call,
                json!({"type": "split", "id": format!("t{k}"), "target": format!("s{k}"),
                       "tool": format!("b{k}"), "keep": keep}),
            );
        }
        // A box split by a wall, and its twin by another box's face.
        add(
            &mut call,
            json!({"type": "box", "id": "h", "params": {"x": 10, "y": 10, "z": 10},
                              "placement": {"origin": [80, 0, 0]}}),
        );
        add(
            &mut call,
            json!({"type": "sketch", "id": "kc", "plane": "xy"}),
        );
        call(
            "sketch.edit",
            json!({"part": part, "sketch": "kc", "ops": [
                {"op": "add", "id": "p1", "type": "point", "at": [84, -5]},
                {"op": "add", "id": "p2", "type": "point", "at": [84, 15]},
                {"op": "add", "id": "l1", "type": "line", "start": "p1", "end": "p2"}]}),
        );
        add(
            &mut call,
            json!({"type": "extrude", "id": "w", "sketch": "kc", "surface": true,
                              "extent": {"type": "symmetric", "length": "40 mm"}}),
        );
        add(
            &mut call,
            json!({"type": "split", "id": "hs", "target": "h", "tool": "w"}),
        );
        add(
            &mut call,
            json!({"type": "box", "id": "h2", "params": {"x": 10, "y": 10, "z": 10},
                              "placement": {"origin": [100, 0, 0]}}),
        );
        add(
            &mut call,
            json!({"type": "box", "id": "k", "params": {"x": 4, "y": 20, "z": 20},
                              "placement": {"origin": [103, -5, -5]}}),
        );
        let inspected = call("inspect", json!({"part": part, "feature": "k"}));
        let face = inspected["bodies"][0]["faces"]
            .as_array()
            .unwrap()
            .iter()
            .find(|f| {
                let fr = &f["surface"]["frame"];
                f["surface"]["type"] == "plane"
                    && fr["z"][0].as_f64().unwrap().abs() > 0.5
                    && (fr["origin"][0].as_f64().unwrap() - 0.103).abs() < 1e-9
            })
            .unwrap_or_else(|| panic!("k's face at x = 103: {inspected}"))["name"]
            .as_str()
            .unwrap()
            .to_owned();
        add(
            &mut call,
            json!({"type": "split", "id": "hk", "target": "h2",
                              "tool_faces": [format!("{part}/k/{face}")]}),
        );
        // A wall cut by a box, offset, and mirrored as a new sheet.
        add(
            &mut call,
            json!({"type": "sketch", "id": "kd", "plane": "xy"}),
        );
        call(
            "sketch.edit",
            json!({"part": part, "sketch": "kd", "ops": [
                {"op": "add", "id": "p1", "type": "point", "at": [130, 0]},
                {"op": "add", "id": "p2", "type": "point", "at": [140, 0]},
                {"op": "add", "id": "l1", "type": "line", "start": "p1", "end": "p2"}]}),
        );
        add(
            &mut call,
            json!({"type": "extrude", "id": "w2", "sketch": "kd", "surface": true,
                              "extent": {"type": "blind", "length": "20 mm"}}),
        );
        add(
            &mut call,
            json!({"type": "box", "id": "c", "params": {"x": 20, "y": 4, "z": 20},
                              "placement": {"origin": [125, -2, 10]}, "operation": "cut",
                              "targets": ["w2"]}),
        );
        add(
            &mut call,
            json!({"type": "offset", "id": "o", "target": "w2", "distance": "1 mm"}),
        );
        add(
            &mut call,
            json!({"type": "mirror", "id": "m", "solid": "w2", "plane": "zx"}),
        );
        let report = call("rebuild", json!({"part": part}));
        for f in report["parts"][0]["features"].as_array().unwrap() {
            if let Some(v) = f.get("split") {
                s.str(&format!(
                    "{} split {}",
                    f["id"],
                    ryucad::doc::canonical::to_string(v)
                ));
            }
        }
    }
    let p = session
        .project()
        .part(&Id::parse(part, "part").unwrap())
        .unwrap()
        .clone();
    let on = |n: usize| {
        rayon::ThreadPoolBuilder::new()
            .num_threads(n)
            .build()
            .unwrap()
            .install(|| rebuild_part(&p))
    };
    let (one, four) = (on(1), on(4));
    assert_eq!(one.failed(), 0, "{:?}", one.features);
    assert_eq!(one.hash, four.hash, "one thread and four");
    for (id, o) in &one.features {
        let o = o.as_ref().unwrap();
        for (solid, b) in o.solids() {
            assert_eq!(ryukei::check::check_intersections(&b.body), [], "{id}");
            s.str(&format!(
                "{id} {solid} {} {} faces {} boundaries {}",
                b.hash,
                ryucad::kind::name(&b.body),
                b.body.faces().count(),
                ryucad::kind::boundaries(&b.body)
            ));
            s.str(&b.body.dump());
        }
    }
    s.str(&one.hash);
    for (format, unit) in [
        ("step", Some("m")),
        ("stl", None),
        ("3mf", None),
        ("usda", None),
    ] {
        let ask = ryucad::export::Ask {
            part: part.into(),
            format: Some(format.into()),
            unit: unit.map(str::to_owned),
            time_stamp: Some("2026-11-09T00:00:00".into()),
            chord: (format != "step").then(|| "0.05 mm".into()),
            angle: (format != "step").then(|| "20 deg".into()),
            ..Default::default()
        };
        let a = ryucad::export::export_stamped(&mut session, ask, "0.0.0")
            .unwrap_or_else(|e| panic!("{format}: {e}"));
        let codes: Vec<String> = a.result["warnings"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|w| w["code"].as_str().unwrap_or("").to_owned())
            .collect();
        s.str(&format!(
            "{format} {:x} warnings {}",
            md(&stamp_free(format, a.binary.unwrap())),
            codes.join(",")
        ));
    }
}

/// An export's bytes as a release builds them: a STEP file's header names
/// ryustep's version, which a release stamps (`scripts/stamp-version.sh`),
/// so it is put back to `0.0.0` before hashing, as `exports` does. Every
/// other format names the version `export_stamped` was given.
fn stamp_free(format: &str, bytes: Vec<u8>) -> Vec<u8> {
    if format == "step" {
        ryukei_testkit::unversioned(std::str::from_utf8(&bytes).unwrap()).into_bytes()
    } else {
        bytes
    }
}

/// A box's faces extracted and sewn back as a solid, and as a closed
/// sheet in a second sew of the same faces' twins.
fn sews_section(golden: &mut Golden) {
    surface_part_section(golden, "sews", "se", |call| {
        use serde_json::json;
        call(
            "feature.add",
            json!({"part": "se", "type": "box", "id": "b",
            "params": {"x": 10, "y": 20, "z": 5}}),
        );
        let faces = faces_of(call, "se", "b");
        for (pre, sew, solid) in [("x", "sw", true), ("y", "sh", false)] {
            let ids: Vec<String> = (0..faces.len()).map(|k| format!("{pre}{k}")).collect();
            for (k, f) in faces.iter().enumerate() {
                call(
                    "feature.add",
                    json!({"part": "se", "type": "extract", "id": ids[k],
                    "faces": [f]}),
                );
            }
            call(
                "feature.add",
                json!({"part": "se", "type": "sew", "id": sew, "sheets": ids,
                "make_solid": solid}),
            );
        }
    });
}

/// A square planar face thickened forward, its twin both ways, and a
/// box's top thickened and joined.
fn thickens_section(golden: &mut Golden) {
    surface_part_section(golden, "thickens", "th", |call| {
        use serde_json::json;
        for (sk, x) in [("a", 0.0), ("b", 20.0)] {
            call(
                "feature.add",
                json!({"part": "th", "type": "sketch", "id": sk, "plane": "xy"}),
            );
            call(
                "sketch.edit",
                json!({"part": "th", "sketch": sk, "ops": square_ops(x, 0.0, 10.0)}),
            );
        }
        call(
            "feature.add",
            json!({"part": "th", "type": "planar", "id": "fa", "sketch": "a"}),
        );
        call(
            "feature.add",
            json!({"part": "th", "type": "planar", "id": "fb", "sketch": "b"}),
        );
        call(
            "feature.add",
            json!({"part": "th", "type": "thicken", "id": "t1", "sheet": "fa",
            "front": "2 mm"}),
        );
        call(
            "feature.add",
            json!({"part": "th", "type": "thicken", "id": "t2", "sheet": "fb",
            "front": "1 mm", "back": "1 mm"}),
        );
        call(
            "feature.add",
            json!({"part": "th", "type": "box", "id": "bx",
            "params": {"x": 10, "y": 10, "z": 10}, "placement": {"origin": [40, 0, 0]}}),
        );
        let top = call("inspect", json!({"part": "th", "feature": "bx"}))["bodies"][0]["faces"]
            .as_array()
            .unwrap()
            .iter()
            .find(|f| {
                f["surface"]["type"] == "plane"
                    && f["surface"]["frame"]["origin"][2]
                        .as_f64()
                        .is_some_and(|z| z > 0.009)
            })
            .map(|f| format!("th/bx/{}", f["name"].as_str().unwrap()))
            .unwrap();
        call(
            "feature.add",
            json!({"part": "th", "type": "thicken", "id": "tj",
            "from_faces": [top], "front": "3 mm", "operation": "join", "targets": ["bx"]}),
        );
    });
}

/// An assembly of the showcase twice and a plate, exploded: its explode
/// as `explode.list` resolves it, and renders all the way, half way, by a
/// turn, and of a named view that saved it.
fn explodes_section(golden: &mut Golden) {
    let mut s = golden.section("explodes");
    let (dir, mut session) = showcase();
    let call = |session: &mut ryucad::session::Session, m: &str, p: serde_json::Value| {
        ryucad::server::handle(
            session,
            ryucad::proto::Request::from_rpc(m, Some(p)).unwrap(),
        )
        .unwrap()
    };
    call(
        &mut session,
        "part.create",
        serde_json::json!({"part": "plate"}),
    );
    call(
        &mut session,
        "feature.add",
        serde_json::json!({"part": "plate", "type": "box", "id": "body",
                           "params": {"x": 200, "y": 80, "z": 5},
                           "placement": {"origin": [-20, -20, -5]}}),
    );
    call(
        &mut session,
        "part.create",
        serde_json::json!({"part": "rack", "kind": "assembly"}),
    );
    call(
        &mut session,
        "feature.add",
        serde_json::json!({"part": "rack", "type": "instance", "id": "base", "of": "plate"}),
    );
    for (id, x) in [("one", 0), ("two", 100)] {
        call(
            &mut session,
            "feature.add",
            serde_json::json!({"part": "rack", "type": "instance", "id": id, "of": "show",
                               "placement": {"origin": [x, 0, 0]}}),
        );
    }
    let v = call(
        &mut session,
        "explode.save",
        serde_json::json!({"part": "rack", "explode": "apart", "steps": [
            {"instances": ["one", "two"], "translate": [0, 0, 60]},
            {"instances": ["two"], "rotate": {"axis": [0, 1, 0], "angle": "45 deg"},
             "translate": [40, 0, 0]},
            {"instances": ["base"], "translate": [0, 0, -30]}
        ]}),
    );
    s.str(&ryucad::doc::canonical::to_string(&v["resolved"]));
    let views = dir.path().join("parts/rack/views");
    std::fs::create_dir_all(&views).unwrap();
    ryucad::doc::project::write_json(
        &views.join("half.json"),
        &serde_json::json!({"eye_m": [0.4, -0.5, 0.35], "explode": {"fraction": 0.5, "id": "apart"},
                            "format": 2, "fov_deg": 35, "kind": "ryucad.view",
                            "projection": "perspective", "target_m": [0.08, 0.02, 0.03],
                            "up": [0, 0, 1]}),
    )
    .unwrap();
    session.refresh().unwrap();
    renders(
        &mut s,
        dir.path(),
        session,
        vec![
            serde_json::json!({"part": "rack", "explode": "apart"}),
            serde_json::json!({"part": "rack", "explode": "apart", "fraction": 0.5}),
            serde_json::json!({"part": "rack", "explode": "apart", "fraction": 0.6,
                               "view": "front"}),
            serde_json::json!({"part": "rack", "view": "half"}),
        ],
    );
}

/// The showcase committed, then its box widened and its sphere removed:
/// renders compared with the commit, of the commit framed with the
/// working files, and of the working files framed with the commit.
fn compare_section(golden: &mut Golden) {
    let mut s = golden.section("compare");
    let (dir, mut session) = showcase();
    let git = |args: &[&str]| {
        let out = ryupdm::git_env::isolated()
            .args([
                "-c",
                "user.name=Test",
                "-c",
                "user.email=t@example.com",
                "-c",
                "commit.gpgsign=false",
            ])
            .args(args)
            .env("GIT_AUTHOR_DATE", "2026-10-21T12:00:00Z")
            .env("GIT_COMMITTER_DATE", "2026-10-21T12:00:00Z")
            .current_dir(dir.path())
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
    };
    git(&["init", "-q", "-b", "main"]);
    git(&["add", "."]);
    git(&["commit", "-q", "-m", "showcase"]);
    let call = |s: &mut ryucad::session::Session, m: &str, p: serde_json::Value| {
        ryucad::server::handle(s, ryucad::proto::Request::from_rpc(m, Some(p)).unwrap()).unwrap()
    };
    call(
        &mut session,
        "feature.edit",
        serde_json::json!({"part": "show", "id": "box", "params": {"x": 18}}),
    );
    call(
        &mut session,
        "feature.delete",
        serde_json::json!({"part": "show", "id": "sphere"}),
    );
    drop(session);
    for params in [
        serde_json::json!({"compare": "HEAD", "width": 320, "height": 240}),
        serde_json::json!({"rev": "HEAD", "frame": ["working"], "width": 320, "height": 240}),
        serde_json::json!({"frame": ["HEAD"], "compare": "HEAD", "view": "top",
                           "width": 320, "height": 240}),
    ] {
        let req = ryucad::proto::Request::from_rpc("render", Some(params)).unwrap();
        let a = ryucad::server::handle_safely(&mut None, None, None, dir.path(), req).unwrap();
        let png = a.binary.unwrap();
        let mut r = png::Decoder::new(std::io::Cursor::new(png))
            .read_info()
            .unwrap();
        let mut buf = vec![0; r.output_buffer_size().unwrap()];
        let info = r.next_frame(&mut buf).unwrap();
        s.str(&format!("{:x}", md(&buf[..info.buffer_size()])));
    }
}

/// A part with a sketch of each kind of curve, swept every way: a slot
/// with a round hole, extruded and revolved part way and all the way.
fn swept() -> (tempfile::TempDir, ryucad::session::Session) {
    let dir = tempfile::tempdir().unwrap();
    ryucad::server::init(dir.path(), None).unwrap();
    let mut s = ryucad::session::Session::open(dir.path()).unwrap();
    let call = |s: &mut ryucad::session::Session, m: &str, p: serde_json::Value| {
        ryucad::server::handle(s, ryucad::proto::Request::from_rpc(m, Some(p)).unwrap()).unwrap()
    };
    call(&mut s, "part.create", serde_json::json!({"part": "sw"}));
    call(
        &mut s,
        "param.set",
        serde_json::json!({"part": "sw", "parameters": {"len": "23.7 mm"}}),
    );
    call(
        &mut s,
        "feature.add",
        serde_json::json!({"part": "sw", "type": "sketch", "id": "slot",
                           "placement": {"origin": ["3 mm", "-2 mm", "1.5 mm"], "z": [0.2, 0.3, 1]}}),
    );
    let ops = serde_json::json!([
        {"op": "add", "id": "c1", "type": "point", "at": [8, 6]},
        {"op": "add", "id": "c2", "type": "point", "at": [30, 7]},
        {"op": "add", "id": "p1", "type": "point", "at": [8, 1]},
        {"op": "add", "id": "p2", "type": "point", "at": [30, 2]},
        {"op": "add", "id": "p3", "type": "point", "at": [30, 12]},
        {"op": "add", "id": "p4", "type": "point", "at": [8, 11]},
        {"op": "add", "id": "l1", "type": "line", "start": "p1", "end": "p2"},
        {"op": "add", "id": "a1", "type": "arc", "center": "c2", "start": "p2", "end": "p3"},
        {"op": "add", "id": "l2", "type": "line", "start": "p3", "end": "p4"},
        {"op": "add", "id": "a2", "type": "arc", "center": "c1", "start": "p4", "end": "p1"},
        {"op": "add", "id": "h", "type": "circle", "center": "c1", "r": 2},
        {"op": "add", "id": "ax", "type": "line", "construction": true, "start": "q1", "end": "q2"},
        {"op": "add", "id": "q1", "type": "point", "at": [0, -3]},
        {"op": "add", "id": "q2", "type": "point", "at": [0, 20]},
        {"op": "add", "type": "tangent", "a": "l1", "b": "a1"},
        {"op": "add", "type": "tangent", "a": "l2", "b": "a1"},
        {"op": "add", "type": "tangent", "a": "l2", "b": "a2"},
        {"op": "add", "type": "tangent", "a": "l1", "b": "a2"},
        {"op": "add", "type": "equal", "a": "a1", "b": "a2"},
        {"op": "add", "type": "radius", "a": "a1", "value": "5.25 mm"},
        {"op": "add", "type": "distance", "a": "c1", "b": "c2", "value": "len"},
        {"op": "add", "type": "angle", "a": "ax", "b": "l1", "value": "-80 deg"},
        {"op": "add", "type": "vertical", "a": "ax"},
        {"op": "add", "type": "fix", "a": "q1"},
        {"op": "add", "type": "fix", "a": "c1"}
    ]);
    // The axis's points come after the line that uses them in the batch.
    let mut ops = ops.as_array().unwrap().clone();
    let axis = ops.remove(11);
    ops.insert(13, axis);
    call(
        &mut s,
        "sketch.edit",
        serde_json::json!({"part": "sw", "sketch": "slot", "ops": ops}),
    );
    for f in [
        serde_json::json!({"type": "extrude", "id": "plate", "sketch": "slot",
                           "extent": {"type": "symmetric", "length": "4.4 mm"}}),
        serde_json::json!({"type": "extrude", "id": "boss", "sketch": "slot", "loops": ["h"],
                           "extent": {"length": "len / 3"}, "reverse": true}),
        serde_json::json!({"type": "revolve", "id": "ring", "sketch": "slot", "axis": "ax",
                           "angle": "full"}),
        serde_json::json!({"type": "revolve", "id": "arch", "sketch": "slot", "axis": "ax",
                           "angle": "137.5 deg", "symmetric": true, "loops": ["l1"]}),
    ] {
        let mut f = f;
        f["part"] = serde_json::json!("sw");
        call(&mut s, "feature.add", f);
    }
    (dir, s)
}

/// The solved sketch, every swept body bit for bit, and their display
/// meshes.
fn sweeps_section(golden: &mut Golden) {
    let mut s = golden.section("sweeps");
    let (dir, mut session) = swept();
    let text = std::fs::read_to_string(dir.path().join("parts/sw/features/slot.json")).unwrap();
    s.str(&text);
    let part = Id::parse("sw", "part").unwrap();
    let result = session.rebuilt(&part).unwrap().clone();
    assert_eq!(result.failed(), 0, "{:?}", result.features);
    for (_, o) in &result.features {
        match o.as_ref().unwrap().body() {
            Some(b) => s.str(&b.body.dump()),
            None => s.str(o.as_ref().unwrap().hash()),
        }
    }
    s.str(&result.hash);
    let meshes =
        ryucad::scene::meshes(&mut session, &part, None, ryucad::mesh::Quality::Coarse).unwrap();
    s.str(&format!("{:x}", md(&ryucad::mesh::encode(&meshes))));
}

/// A plate lettered every way (ryucad 55.B): `MERRY CHRISTMAS` embossed,
/// a part number engraved in SemiBold, a rotated two-line label, and a
/// word set tight enough that its glyphs overlap, each its own sketch on
/// the plate's top.
fn texted() -> (tempfile::TempDir, ryucad::session::Session) {
    use serde_json::json;
    let dir = tempfile::tempdir().unwrap();
    ryucad::server::init(dir.path(), None).unwrap();
    let mut s = ryucad::session::Session::open(dir.path()).unwrap();
    let call = |s: &mut ryucad::session::Session, m: &str, p: serde_json::Value| {
        ryucad::server::handle(s, ryucad::proto::Request::from_rpc(m, Some(p)).unwrap())
            .unwrap_or_else(|e| panic!("{m}: {e}"))
    };
    call(&mut s, "part.create", json!({"part": "tx"}));
    let add = |s: &mut ryucad::session::Session, f: serde_json::Value| {
        let mut f = f;
        f["part"] = json!("tx");
        call(s, "feature.add", f);
    };
    add(
        &mut s,
        json!({"type": "box", "id": "plate",
               "params": {"x": "100 mm", "y": "40 mm", "z": "5 mm"}}),
    );
    let top = json!({"origin": ["0 mm", "0 mm", "5 mm"], "x": [1, 0, 0], "z": [0, 0, 1]});
    for (id, ops) in [
        (
            "banner",
            json!([{"op": "add", "type": "text", "text": "MERRY CHRISTMAS",
                    "height": "6.3 mm", "at": [50, 30], "align": "center"}]),
        ),
        (
            "number",
            json!([{"op": "add", "type": "text", "text": "PN 0042-A",
                    "height": "2.7 mm", "at": [5, 4], "font": "Inter SemiBold"}]),
        ),
        (
            "label",
            json!([{"op": "add", "type": "text", "text": "RYU\ncad", "height": "3.1 mm",
                    "at": [70, 12], "angle": "17.5 deg", "align": "end",
                    "valign": "middle", "line_spacing": "4.4 mm"}]),
        ),
        (
            "tight",
            json!([{"op": "add", "type": "text", "text": "MERRY", "height": "5 mm",
                    "at": [20, 16], "spacing": "-1.3 mm"}]),
        ),
    ] {
        add(
            &mut s,
            json!({"type": "sketch", "id": id, "placement": top}),
        );
        call(
            &mut s,
            "sketch.edit",
            json!({"part": "tx", "sketch": id, "ops": ops}),
        );
    }
    for f in [
        json!({"type": "extrude", "id": "raised", "sketch": "banner", "operation": "join",
               "targets": ["plate"], "extent": {"type": "blind", "length": "0.8 mm"}}),
        json!({"type": "extrude", "id": "engraved", "sketch": "number", "operation": "cut",
               "targets": ["plate"], "reverse": true,
               "extent": {"type": "blind", "length": "0.4 mm"}}),
        json!({"type": "extrude", "id": "labelled", "sketch": "label", "operation": "join",
               "targets": ["plate"], "extent": {"type": "blind", "length": "0.6 mm"}}),
        json!({"type": "extrude", "id": "tightly", "sketch": "tight", "operation": "join",
               "targets": ["plate"], "extent": {"type": "blind", "length": "0.5 mm"}}),
    ] {
        add(&mut s, f);
    }
    (dir, s)
}

/// The text sketches' files, every body bit for bit, the part's hash, and
/// its display meshes.
fn text_section(golden: &mut Golden) {
    let mut s = golden.section("text");
    let (dir, mut session) = texted();
    for f in ["banner", "number", "label", "tight"] {
        s.str(
            &std::fs::read_to_string(dir.path().join(format!("parts/tx/features/{f}.json")))
                .unwrap(),
        );
    }
    let part = Id::parse("tx", "part").unwrap();
    let result = session.rebuilt(&part).unwrap().clone();
    assert_eq!(result.failed(), 0, "{:?}", result.features);
    // The tight word's glyphs overlap: its five letters unite into fewer
    // lumps, so the union's overlapping path is what this section holds.
    let (_, tight) = result
        .features
        .iter()
        .find(|(i, _)| i.as_str() == "tight")
        .unwrap();
    let (profile, _) = ryucad::profile::profile(
        &part,
        &Id::parse("tight", "feature").unwrap(),
        tight.as_ref().unwrap().sketch().unwrap(),
        &[],
    )
    .unwrap();
    assert!(profile.lumps().len() < 5, "{}", profile.lumps().len());
    for (_, o) in &result.features {
        match o.as_ref().unwrap().body() {
            Some(b) => s.str(&b.body.dump()),
            None => s.str(o.as_ref().unwrap().hash()),
        }
    }
    s.str(&result.hash);
    let meshes =
        ryucad::scene::meshes(&mut session, &part, None, ryucad::mesh::Quality::Coarse).unwrap();
    s.str(&format!("{:x}", md(&ryucad::mesh::encode(&meshes))));
}

/// A millimetre part of solids: a plate drilled through all by a
/// sketch's two circles, a boss joined to it, a cross bore through the
/// boss, and a second solid (a block cut by a sphere) united with it.
fn solid() -> (tempfile::TempDir, ryucad::session::Session) {
    use serde_json::json;
    let dir = tempfile::tempdir().unwrap();
    ryucad::server::init(dir.path(), None).unwrap();
    let mut s = ryucad::session::Session::open(dir.path()).unwrap();
    let call = |s: &mut ryucad::session::Session, m: &str, p: serde_json::Value| {
        ryucad::server::handle(s, ryucad::proto::Request::from_rpc(m, Some(p)).unwrap())
            .unwrap_or_else(|e| panic!("{m}: {e}"))
    };
    call(&mut s, "part.create", json!({"part": "so"}));
    call(
        &mut s,
        "param.set",
        json!({"part": "so", "parameters": {"t": "7.9 mm", "bore": "3.1 mm"}}),
    );
    let add = |s: &mut ryucad::session::Session, f: serde_json::Value| {
        let mut f = f;
        f["part"] = json!("so");
        call(s, "feature.add", f);
    };
    add(
        &mut s,
        json!({"type": "box", "id": "plate", "params": {"x": "41.3 mm", "y": "28.7 mm", "z": "t"}}),
    );
    add(&mut s, json!({"type": "sketch", "id": "holes"}));
    call(
        &mut s,
        "sketch.edit",
        json!({"part": "so", "sketch": "holes", "ops": [
            {"op": "add", "type": "point", "at": [7.3, 6.1]},
            {"op": "add", "type": "point", "at": [33.9, 21.7]},
            {"op": "add", "type": "fix", "a": "p1"},
            {"op": "add", "type": "fix", "a": "p2"},
            {"op": "add", "type": "circle", "center": "p1", "r": 2.2},
            {"op": "add", "type": "circle", "center": "p2", "r": 2.2},
            {"op": "add", "type": "radius", "a": "ci1", "value": "2.2 mm"},
            {"op": "add", "type": "equal", "a": "ci1", "b": "ci2"}
        ]}),
    );
    add(
        &mut s,
        json!({"type": "extrude", "id": "drill", "sketch": "holes", "operation": "cut",
               "extent": {"type": "through_all"}}),
    );
    add(
        &mut s,
        json!({"type": "cylinder", "id": "boss", "operation": "join",
               "params": {"radius": "6.35 mm", "height": "11.2 mm"},
               "placement": {"origin": ["20.6 mm", "14.3 mm", "t"]}}),
    );
    add(
        &mut s,
        json!({"type": "cylinder", "id": "cross", "operation": "cut",
               "params": {"radius": "bore / 2", "height": "30 mm"},
               "placement": {"origin": ["5.6 mm", "14.3 mm", "t + 5.5 mm"],
                             "z": [1, 0, 0], "x": [0, 1, 0]}}),
    );
    add(
        &mut s,
        json!({"type": "box", "id": "block", "params": {"x": "9 mm", "y": "9 mm", "z": "t"},
               "placement": {"origin": ["41.3 mm", "9.1 mm", 0]}}),
    );
    add(
        &mut s,
        json!({"type": "sphere", "id": "dimple", "operation": "cut", "targets": ["block"],
               "params": {"radius": "3.3 mm"},
               "placement": {"origin": ["45.8 mm", "13.6 mm", "t"]}}),
    );
    add(
        &mut s,
        json!({"type": "boolean", "id": "whole", "op": "unite", "target": "plate",
               "tools": ["block"]}),
    );
    (dir, s)
}

/// Every state of every solid bit for bit, the part's hash, and the
/// meshes of the solids as they show.
fn solids_section(golden: &mut Golden) {
    let mut s = golden.section("solids");
    let (_dir, mut session) = solid();
    let part = Id::parse("so", "part").unwrap();
    let result = session.rebuilt(&part).unwrap().clone();
    assert_eq!(result.failed(), 0, "{:?}", result.features);
    for (id, o) in &result.features {
        let o = o.as_ref().unwrap();
        s.str(id.as_str());
        for (solid, b) in o.solids() {
            s.str(solid.as_str());
            s.str(&b.body.dump());
        }
        if o.solids().is_empty() {
            s.str(o.hash());
        }
    }
    s.str(&result.hash);
    let meshes =
        ryucad::scene::meshes(&mut session, &part, None, ryucad::mesh::Quality::Coarse).unwrap();
    assert_eq!(meshes.len(), 1);
    s.str(&format!("{:x}", md(&ryucad::mesh::encode(&meshes))));
}

#[test]
fn solids_are_sound() {
    let (_dir, mut session) = solid();
    let part = Id::parse("so", "part").unwrap();
    let p = session.project().part(&part).unwrap().clone();
    let result = session.rebuilt(&part).unwrap();
    let solids = ryucad::solid::Solids::of(&p);
    for shown in result.shown(&solids) {
        let (f, b) = shown.state.unwrap();
        assert!(ryukei::check::check(&b.body).is_empty(), "{f}");
        assert_eq!(ryukei::check::check_intersections(&b.body), [], "{f}");
    }
}

/// The edge of an `inspect` body from the vertex at `a` to the one at `b`
/// (meters), as a reference into solid `solid` of part `bl`.
fn edge_between(body: &serde_json::Value, solid: &str, a: [f64; 3], b: [f64; 3]) -> String {
    let vertex = |p: [f64; 3]| {
        body["vertices"]
            .as_array()
            .unwrap()
            .iter()
            .find(|v| (0..3).all(|k| (v["point"][k].as_f64().unwrap() - p[k]).abs() < 1e-9))
            .map(|v| v["name"].as_str().unwrap().to_owned())
            .unwrap_or_else(|| panic!("no vertex at {p:?}"))
    };
    let (a, b) = (vertex(a), vertex(b));
    let e = body["edges"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| (e["start"] == a && e["end"] == b) || (e["start"] == b && e["end"] == a))
        .expect("an edge from a to b");
    format!("bl/{solid}/{}", e["name"].as_str().unwrap())
}

/// The name of the vertex of an `inspect` body at `p` (meters).
fn vertex_name(body: &serde_json::Value, p: [f64; 3]) -> String {
    body["vertices"]
        .as_array()
        .unwrap()
        .iter()
        .find(|v| (0..3).all(|k| (v["point"][k].as_f64().unwrap() - p[k]).abs() < 1e-9))
        .map(|v| v["name"].as_str().unwrap().to_owned())
        .unwrap_or_else(|| panic!("no vertex at {p:?}"))
}

/// The circle edge of an `inspect` body of radius `r` about a centre at
/// `c` (meters), as a reference into solid `solid` of part `bl`.
fn circle_at(body: &serde_json::Value, solid: &str, c: [f64; 3], r: f64) -> String {
    let e = body["edges"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| {
            let o = &e["curve"]["frame"]["origin"];
            e["curve"]["type"] == "circle"
                && (e["curve"]["radius"].as_f64().unwrap() - r).abs() < 1e-12
                && (0..3).all(|k| (o[k].as_f64().unwrap() - c[k]).abs() < 1e-12)
        })
        .unwrap_or_else(|| panic!("no circle at {c:?}"));
    format!("bl/{solid}/{}", e["name"].as_str().unwrap())
}

/// A millimetre part of blends: a block's vertical edges rounded, a boss
/// joined to it with its foot filled and its top bevelled at an angle,
/// the top rim bevelled all round from one edge, a pocket whose walls and
/// floor are rounded, and a drilled hole countersunk.
fn blended() -> (tempfile::TempDir, ryucad::session::Session) {
    use serde_json::json;
    let dir = tempfile::tempdir().unwrap();
    ryucad::server::init(dir.path(), None).unwrap();
    let mut s = ryucad::session::Session::open(dir.path()).unwrap();
    let call = |s: &mut ryucad::session::Session, m: &str, p: serde_json::Value| {
        ryucad::server::handle(s, ryucad::proto::Request::from_rpc(m, Some(p)).unwrap())
            .unwrap_or_else(|e| panic!("{m}: {e}"))
    };
    call(&mut s, "part.create", json!({"part": "bl"}));
    call(
        &mut s,
        "param.set",
        json!({"part": "bl", "parameters": {"corner": "4.1 mm", "foot": "1.3 mm"}}),
    );
    let add = |s: &mut ryucad::session::Session, f: serde_json::Value| {
        let mut f = f;
        f["part"] = json!("bl");
        call(s, "feature.add", f);
    };
    let body = |s: &mut ryucad::session::Session, f: &str| {
        call(s, "inspect", json!({"part": "bl", "feature": f}))["bodies"][0].clone()
    };
    let mm = |p: [f64; 3]| p.map(|x| x * 1e-3);
    add(
        &mut s,
        json!({"type": "box", "id": "base", "params": {"x": "40 mm", "y": "30 mm", "z": "10 mm"}}),
    );
    let b = body(&mut s, "base");
    let ups: Vec<String> = [[0.0, 0.0], [40.0, 0.0], [0.0, 30.0], [40.0, 30.0]]
        .iter()
        .map(|[x, y]| edge_between(&b, "base", mm([*x, *y, 0.0]), mm([*x, *y, 10.0])))
        .collect();
    add(
        &mut s,
        json!({"type": "fillet", "id": "corners", "radius": "corner", "edges": ups}),
    );
    add(
        &mut s,
        json!({"type": "cylinder", "id": "boss", "operation": "join",
               "params": {"radius": "6 mm", "height": "8 mm"},
               "placement": {"origin": ["20 mm", "15 mm", "10 mm"]}}),
    );
    let foot = circle_at(&body(&mut s, "boss"), "base", mm([20.0, 15.0, 10.0]), 6e-3);
    add(
        &mut s,
        json!({"type": "fillet", "id": "foot", "radius": "foot", "edges": [foot]}),
    );
    let b = body(&mut s, "foot");
    let rim = edge_between(&b, "base", mm([4.1, 0.0, 10.0]), mm([35.9, 0.0, 10.0]));
    add(
        &mut s,
        json!({"type": "chamfer", "id": "rim", "d": "0.8 mm", "edges": [rim]}),
    );
    let lid = body(&mut s, "rim")["faces"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| {
            f["surface"]["type"] == "plane"
                && (f["surface"]["frame"]["origin"][2].as_f64().unwrap() - 0.018).abs() < 1e-12
        })
        .map(|f| format!("bl/base/{}", f["name"].as_str().unwrap()))
        .expect("the boss's top");
    let top = circle_at(&body(&mut s, "rim"), "base", mm([20.0, 15.0, 18.0]), 6e-3);
    add(
        &mut s,
        json!({"type": "chamfer", "id": "cap", "form": "distance_angle", "d": "0.7 mm",
               "angle": "35 deg", "face": lid, "edges": [top]}),
    );
    add(
        &mut s,
        json!({"type": "box", "id": "pocket", "operation": "cut",
               "params": {"x": "6 mm", "y": "5 mm", "z": "4 mm"},
               "placement": {"origin": ["6 mm", "3 mm", "6 mm"]}}),
    );
    let p = body(&mut s, "pocket");
    let walls: Vec<String> = [[6.0, 3.0], [12.0, 3.0], [6.0, 8.0], [12.0, 8.0]]
        .iter()
        .map(|[x, y]| edge_between(&p, "base", mm([*x, *y, 6.0]), mm([*x, *y, 10.0])))
        .collect();
    add(
        &mut s,
        json!({"type": "fillet", "id": "walls", "radius": "1 mm", "edges": walls}),
    );
    let w = body(&mut s, "walls");
    let floor = edge_between(&w, "base", mm([7.0, 3.0, 6.0]), mm([11.0, 3.0, 6.0]));
    add(
        &mut s,
        json!({"type": "fillet", "id": "floor", "radius": "0.4 mm", "edges": [floor]}),
    );
    add(&mut s, json!({"type": "sketch", "id": "holes"}));
    call(
        &mut s,
        "sketch.edit",
        json!({"part": "bl", "sketch": "holes", "ops": [
            {"op": "add", "type": "point", "at": [32, 22]},
            {"op": "add", "type": "fix", "a": "p1"},
            {"op": "add", "type": "circle", "center": "p1", "r": 1.5},
            {"op": "add", "type": "radius", "a": "ci1", "value": "1.5 mm"}
        ]}),
    );
    add(
        &mut s,
        json!({"type": "extrude", "id": "drill", "sketch": "holes", "operation": "cut",
               "extent": {"type": "through_all"}}),
    );
    let mouth = circle_at(
        &body(&mut s, "drill"),
        "base",
        mm([32.0, 22.0, 10.0]),
        1.5e-3,
    );
    add(
        &mut s,
        json!({"type": "chamfer", "id": "sink", "d": "0.4 mm", "edges": [mouth]}),
    );
    (dir, s)
}

/// Every state of the blended part's solid bit for bit, the part's hash,
/// and its mesh.
fn blends_section(golden: &mut Golden) {
    let mut s = golden.section("blends");
    let (_dir, mut session) = blended();
    let part = Id::parse("bl", "part").unwrap();
    let result = session.rebuilt(&part).unwrap().clone();
    assert_eq!(result.failed(), 0, "{:?}", result.features);
    for (id, o) in &result.features {
        let o = o.as_ref().unwrap();
        s.str(id.as_str());
        for (solid, b) in o.solids() {
            s.str(solid.as_str());
            s.str(&b.body.dump());
        }
        if o.solids().is_empty() {
            s.str(o.hash());
        }
    }
    s.str(&result.hash);
    let meshes =
        ryucad::scene::meshes(&mut session, &part, None, ryucad::mesh::Quality::Coarse).unwrap();
    assert_eq!(meshes.len(), 1);
    s.str(&format!("{:x}", md(&ryucad::mesh::encode(&meshes))));
}

#[test]
fn blended_solids_are_sound() {
    let (_dir, mut session) = blended();
    let part = Id::parse("bl", "part").unwrap();
    let result = session.rebuilt(&part).unwrap().clone();
    assert_eq!(result.failed(), 0, "{:?}", result.features);
    // Every state is a sound body; the one shown meets itself nowhere
    // (`ryucad check` runs the intersection check, with the mesh).
    for (f, o) in &result.features {
        for (_, b) in o.as_ref().unwrap().solids() {
            assert!(ryukei::check::check(&b.body).is_empty(), "{f}");
        }
    }
    let v = ryucad::server::handle(
        &mut session,
        ryucad::proto::Request::from_rpc("check", Some(serde_json::json!({"part": "bl"}))).unwrap(),
    );
    assert!(v.is_ok(), "{v:?}");
}

/// Part `sh`: a tray (a box `tray` with its uprights rounded, shelled open
/// at its top with a thicker floor) and a cylinder `cup` shelled outwards,
/// closed. Part `of`: a box `g` grown, a box `q` whose pocket's floor is
/// raised, a cylinder `r` grown.
fn bodied() -> (tempfile::TempDir, ryucad::session::Session) {
    use serde_json::json;
    let dir = tempfile::tempdir().unwrap();
    ryucad::server::init(dir.path(), None).unwrap();
    let mut s = ryucad::session::Session::open(dir.path()).unwrap();
    let call = |s: &mut ryucad::session::Session, m: &str, p: serde_json::Value| {
        ryucad::server::handle(s, ryucad::proto::Request::from_rpc(m, Some(p)).unwrap())
            .unwrap_or_else(|e| panic!("{m}: {e}"))
    };
    let add = |s: &mut ryucad::session::Session, part: &str, f: serde_json::Value| {
        let mut f = f;
        f["part"] = json!(part);
        call(s, "feature.add", f);
    };
    let body = |s: &mut ryucad::session::Session, part: &str, f: &str| {
        call(s, "inspect", json!({"part": part, "feature": f}))["bodies"][0].clone()
    };
    // The planar face of `b` (of `solid` in `part`) facing up at `z` meters.
    let top = |b: &serde_json::Value, part: &str, solid: &str, z: f64| {
        b["faces"]
            .as_array()
            .unwrap()
            .iter()
            .find(|f| {
                let sign = if f["reversed"] == true { -1.0 } else { 1.0 };
                f["surface"]["type"] == "plane"
                    && f["surface"]["frame"]["z"][2].as_f64().unwrap() * sign == 1.0
                    && (f["surface"]["frame"]["origin"][2].as_f64().unwrap() - z).abs() < 1e-12
            })
            .map(|f| format!("{part}/{solid}/{}", f["name"].as_str().unwrap()))
            .expect("a face facing up")
    };
    let mm = |p: [f64; 3]| p.map(|x| x * 1e-3);
    call(&mut s, "part.create", json!({"part": "sh"}));
    add(
        &mut s,
        "sh",
        json!({"type": "box", "id": "tray", "params": {"x": "40 mm", "y": "30 mm", "z": "20 mm"}}),
    );
    let b = body(&mut s, "sh", "tray");
    let ups: Vec<String> = [[0.0, 0.0], [40.0, 0.0], [0.0, 30.0], [40.0, 30.0]]
        .iter()
        .map(|[x, y]| {
            edge_between(&b, "tray", mm([*x, *y, 0.0]), mm([*x, *y, 20.0])).replace("bl/", "sh/")
        })
        .collect();
    add(
        &mut s,
        "sh",
        json!({"type": "fillet", "id": "round", "radius": "5 mm", "edges": ups}),
    );
    let rim = top(&body(&mut s, "sh", "round"), "sh", "tray", 0.02);
    let floor = b["faces"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| {
            let sign = if f["reversed"] == true { -1.0 } else { 1.0 };
            f["surface"]["type"] == "plane"
                && f["surface"]["frame"]["z"][2].as_f64().unwrap() * sign == -1.0
        })
        .map(|f| format!("sh/tray/{}", f["name"].as_str().unwrap()))
        .unwrap();
    add(
        &mut s,
        "sh",
        json!({"type": "shell", "id": "hollow", "target": "tray", "thickness": "2 mm",
               "open": [rim], "faces": [{"thickness": "4 mm", "faces": [floor]}]}),
    );
    add(
        &mut s,
        "sh",
        json!({"type": "cylinder", "id": "cup", "params": {"radius": "10 mm", "height": "20 mm"},
               "placement": {"origin": ["60 mm", "0 mm", "0 mm"]}}),
    );
    add(
        &mut s,
        "sh",
        json!({"type": "shell", "id": "skin", "target": "cup", "thickness": "1.5 mm",
               "direction": "outward"}),
    );
    call(&mut s, "part.create", json!({"part": "of"}));
    add(
        &mut s,
        "of",
        json!({"type": "box", "id": "g", "params": {"x": "20 mm", "y": "10 mm", "z": "5 mm"}}),
    );
    add(
        &mut s,
        "of",
        json!({"type": "offset", "id": "grow", "target": "g", "distance": "1 mm"}),
    );
    add(
        &mut s,
        "of",
        json!({"type": "box", "id": "q", "params": {"x": "40 mm", "y": "30 mm", "z": "20 mm"},
               "placement": {"origin": ["40 mm", "0 mm", "0 mm"]}}),
    );
    add(
        &mut s,
        "of",
        json!({"type": "box", "id": "k", "operation": "cut", "targets": ["q"],
               "params": {"x": "20 mm", "y": "10 mm", "z": "30 mm"},
               "placement": {"origin": ["50 mm", "10 mm", "15 mm"]}}),
    );
    let pocket = top(&body(&mut s, "of", "k"), "of", "q", 0.015);
    add(
        &mut s,
        "of",
        json!({"type": "offset", "id": "raise", "target": "q", "distance": "0 mm",
               "faces": [{"distance": "3 mm", "faces": [pocket]}]}),
    );
    add(
        &mut s,
        "of",
        json!({"type": "cylinder", "id": "r", "params": {"radius": "5 mm", "height": "10 mm"},
               "placement": {"origin": ["100 mm", "0 mm", "0 mm"]}}),
    );
    add(
        &mut s,
        "of",
        json!({"type": "offset", "id": "fat", "target": "r", "distance": "0.5 mm"}),
    );
    // Part `mi`: half a bracket mirrored and joined about yz, a copy of it
    // about a datum 60 mm along x as a solid of its own, and a peg's
    // mirror image cut from a plate.
    call(&mut s, "part.create", json!({"part": "mi"}));
    add(
        &mut s,
        "mi",
        json!({"type": "box", "id": "half",
        "params": {"x": "20 mm", "y": "10 mm", "z": "5 mm"}}),
    );
    add(
        &mut s,
        "mi",
        json!({"type": "box", "id": "up", "operation": "join", "targets": ["half"],
        "params": {"x": "5 mm", "y": "10 mm", "z": "15 mm"},
        "placement": {"origin": ["0 mm", "0 mm", "5 mm"]}}),
    );
    add(
        &mut s,
        "mi",
        json!({"type": "mirror", "id": "m", "solid": "half", "plane": "yz"}),
    );
    add(
        &mut s,
        "mi",
        json!({"type": "plane", "id": "far", "by": "offset", "from": "yz",
        "distance": "60 mm"}),
    );
    add(
        &mut s,
        "mi",
        json!({"type": "mirror", "id": "c", "solid": "half", "plane": "mi/far",
        "operation": "new"}),
    );
    add(
        &mut s,
        "mi",
        json!({"type": "box", "id": "plate",
        "params": {"x": "40 mm", "y": "20 mm", "z": "4 mm"},
        "placement": {"origin": ["-20 mm", "30 mm", "0 mm"]}}),
    );
    add(
        &mut s,
        "mi",
        json!({"type": "cylinder", "id": "peg",
        "params": {"radius": "2 mm", "height": "10 mm"},
        "placement": {"origin": ["10 mm", "40 mm", "-3 mm"]}}),
    );
    add(
        &mut s,
        "mi",
        json!({"type": "mirror", "id": "hole", "solid": "peg", "plane": "yz",
        "operation": "cut", "targets": ["plate"]}),
    );
    // Part `sp`: a housing split at a datum into two solids, a U split into
    // a solid of two lumps, and a trim.
    call(&mut s, "part.create", json!({"part": "sp"}));
    add(
        &mut s,
        "sp",
        json!({"type": "box", "id": "h",
        "params": {"x": "40 mm", "y": "30 mm", "z": "20 mm"}}),
    );
    add(
        &mut s,
        "sp",
        json!({"type": "plane", "id": "parting", "by": "offset", "from": "xy",
        "distance": "8 mm"}),
    );
    add(
        &mut s,
        "sp",
        json!({"type": "split", "id": "s", "target": "h", "plane": "sp/parting"}),
    );
    add(
        &mut s,
        "sp",
        json!({"type": "box", "id": "u",
        "params": {"x": "40 mm", "y": "30 mm", "z": "20 mm"},
        "placement": {"origin": ["60 mm", "0 mm", "0 mm"]}}),
    );
    add(
        &mut s,
        "sp",
        json!({"type": "box", "id": "slot", "operation": "cut", "targets": ["u"],
        "params": {"x": "20 mm", "y": "40 mm", "z": "20 mm"},
        "placement": {"origin": ["70 mm", "-5 mm", "5 mm"]}}),
    );
    add(
        &mut s,
        "sp",
        json!({"type": "split", "id": "prongs", "target": "u", "plane": "sp/parting",
        "flip": true}),
    );
    add(
        &mut s,
        "sp",
        json!({"type": "plane", "id": "end", "by": "offset", "from": "yz",
        "distance": "30 mm"}),
    );
    add(
        &mut s,
        "sp",
        json!({"type": "split", "id": "trim", "target": "s", "plane": "sp/end",
        "keep": "behind"}),
    );
    // Part `sm`: a plate with rectangular reliefs by default, a tray of four
    // flanges set back 5 mm, one corner 8 mm; and a Z bent section with a
    // deduction, one flange on its top edge.
    call(&mut s, "part.create", json!({"part": "sm"}));
    add(
        &mut s,
        "sm",
        json!({"type": "sketch", "id": "s", "plane": "xy"}),
    );
    let mut ops = Vec::new();
    for (i, at) in [[0, 0], [60, 0], [60, 40], [0, 40]].into_iter().enumerate() {
        ops.push(json!({"op": "add", "id": format!("p{}", i + 1), "type": "point", "at": at}));
        ops.push(json!({"op": "add", "type": "fix", "a": format!("p{}", i + 1)}));
    }
    for i in 1..=4 {
        ops.push(json!({"op": "add", "id": format!("l{i}"), "type": "line",
                        "start": format!("p{i}"), "end": format!("p{}", i % 4 + 1)}));
    }
    call(
        &mut s,
        "sketch.edit",
        json!({"part": "sm", "sketch": "s", "ops": ops}),
    );
    add(
        &mut s,
        "sm",
        json!({"type": "base_flange", "id": "plate", "sketch": "s",
        "thickness": "1.5 mm", "radius": "1 mm", "allowance": {"k_factor": "0.44"},
        "relief": {"kind": "rectangular", "width": "1 mm", "depth": "0.5 mm"}}),
    );
    let b = body(&mut s, "sm", "plate");
    let z = 1.5;
    let c = [
        [0.0, 0.0, z],
        [60.0, 0.0, z],
        [60.0, 40.0, z],
        [0.0, 40.0, z],
    ];
    let rims: Vec<String> = (0..4)
        .map(|i| edge_between(&b, "plate", mm(c[i]), mm(c[(i + 1) % 4])).replace("bl/", "sm/"))
        .collect();
    let far = format!("sm/plate/{}", vertex_name(&b, mm(c[2])));
    add(
        &mut s,
        "sm",
        json!({"type": "flange", "id": "tray", "edges": rims, "angle": "90 deg",
        "length": "15 mm", "setback": "5 mm", "ends": [{"vertex": far, "setback": "8 mm"}]}),
    );
    add(
        &mut s,
        "sm",
        json!({"type": "sketch", "id": "zs", "plane": "xy"}),
    );
    let mut ops = Vec::new();
    for (i, at) in [[100, 0], [120, 0], [120, 25], [145, 25]]
        .into_iter()
        .enumerate()
    {
        ops.push(json!({"op": "add", "id": format!("p{}", i + 1), "type": "point", "at": at}));
        ops.push(json!({"op": "add", "type": "fix", "a": format!("p{}", i + 1)}));
    }
    for i in 1..=3 {
        ops.push(json!({"op": "add", "id": format!("l{i}"), "type": "line",
                        "start": format!("p{i}"), "end": format!("p{}", i + 1)}));
    }
    call(
        &mut s,
        "sketch.edit",
        json!({"part": "sm", "sketch": "zs", "ops": ops}),
    );
    add(
        &mut s,
        "sm",
        json!({"type": "base_flange", "id": "z", "sketch": "zs",
        "thickness": "1 mm", "radius": "2 mm", "depth": "30 mm", "allowance": {"deduction": "2.4 mm"}}),
    );
    // Face tweaks (plan 17.A): a boss slid along its plate, and a lid's
    // top made flush with a datum plane.
    call(&mut s, "part.create", json!({"part": "tw"}));
    add(
        &mut s,
        "tw",
        json!({"type": "box", "id": "plate",
        "params": {"x": "40 mm", "y": "30 mm", "z": "10 mm"}}),
    );
    add(
        &mut s,
        "tw",
        json!({"type": "box", "id": "boss", "operation": "join", "targets": ["plate"],
        "params": {"x": "10 mm", "y": "10 mm", "z": "5 mm"},
        "placement": {"origin": ["5 mm", "5 mm", "10 mm"]}}),
    );
    let j = body(&mut s, "tw", "boss");
    // The planar face of `b` whose outward normal along `axis` is `n`, at
    // `at` meters along it.
    let at = |b: &serde_json::Value, axis: usize, n: f64, at: f64| {
        b["faces"]
            .as_array()
            .unwrap()
            .iter()
            .find(|f| {
                let sign = if f["reversed"] == true { -1.0 } else { 1.0 };
                f["surface"]["type"] == "plane"
                    && f["surface"]["frame"]["z"][axis].as_f64().unwrap() * sign == n
                    && (f["surface"]["frame"]["origin"][axis].as_f64().unwrap() - at).abs() < 1e-12
            })
            .map(|f| format!("tw/plate/{}", f["name"].as_str().unwrap()))
            .expect("the boss's face")
    };
    let boss = vec![
        at(&j, 0, -1.0, 0.005),
        at(&j, 0, 1.0, 0.015),
        at(&j, 1, -1.0, 0.005),
        at(&j, 1, 1.0, 0.015),
        at(&j, 2, 1.0, 0.015),
    ];
    add(
        &mut s,
        "tw",
        json!({"type": "move_face", "id": "slide", "by": "translate",
        "direction": "x", "distance": "4 mm", "faces": boss}),
    );
    add(
        &mut s,
        "tw",
        json!({"type": "box", "id": "lid", "params": {"x": "20 mm", "y": "20 mm", "z": "8 mm"},
        "placement": {"origin": ["60 mm", "0 mm", "0 mm"]}}),
    );
    let lid_top = top(&body(&mut s, "tw", "lid"), "tw", "lid", 0.008);
    add(
        &mut s,
        "tw",
        json!({"type": "plane", "id": "level", "by": "offset", "from": "xy",
        "distance": "6 mm"}),
    );
    add(
        &mut s,
        "tw",
        json!({"type": "replace_face", "id": "flush",
        "groups": [{"with": "tw/level", "faces": [lid_top]}]}),
    );
    // Part `dr`: a box's walls drafted 2° about its bottom; a plate with a
    // boss and a bore through both, drafted 3° about the plate's top face.
    call(&mut s, "part.create", json!({"part": "dr"}));
    add(
        &mut s,
        "dr",
        json!({"type": "box", "id": "walls",
        "params": {"x": "40 mm", "y": "30 mm", "z": "20 mm"}}),
    );
    // The planar face of `b` (of `solid`) facing `n` along `axis`.
    let facing = |b: &serde_json::Value, solid: &str, axis: usize, n: f64| {
        b["faces"]
            .as_array()
            .unwrap()
            .iter()
            .find(|f| {
                let sign = if f["reversed"] == true { -1.0 } else { 1.0 };
                f["surface"]["type"] == "plane"
                    && f["surface"]["frame"]["z"][axis].as_f64().unwrap() * sign == n
            })
            .map(|f| format!("dr/{solid}/{}", f["name"].as_str().unwrap()))
            .expect("a wall")
    };
    let w = body(&mut s, "dr", "walls");
    let walls: Vec<String> = [(0, 1.0), (0, -1.0), (1, 1.0), (1, -1.0)]
        .iter()
        .map(|&(a, n)| facing(&w, "walls", a, n))
        .collect();
    add(
        &mut s,
        "dr",
        json!({"type": "draft", "id": "taper", "angle": "2 deg", "neutral": "xy",
        "faces": walls}),
    );
    add(
        &mut s,
        "dr",
        json!({"type": "box", "id": "plate",
        "params": {"x": "40 mm", "y": "40 mm", "z": "10 mm"},
        "placement": {"origin": ["60 mm", "0 mm", "0 mm"]}}),
    );
    add(
        &mut s,
        "dr",
        json!({"type": "cylinder", "id": "boss", "operation": "join", "targets": ["plate"],
        "params": {"radius": "5 mm", "height": "10 mm"},
        "placement": {"origin": ["80 mm", "20 mm", "10 mm"]}}),
    );
    add(
        &mut s,
        "dr",
        json!({"type": "cylinder", "id": "bore", "operation": "cut", "targets": ["plate"],
        "params": {"radius": "3 mm", "height": "40 mm"},
        "placement": {"origin": ["80 mm", "20 mm", "-10 mm"]}}),
    );
    let j = body(&mut s, "dr", "bore");
    let round = |r: f64| {
        j["faces"]
            .as_array()
            .unwrap()
            .iter()
            .find(|f| {
                f["surface"]["type"] == "cylinder"
                    && (f["surface"]["radius"].as_f64().unwrap() - r).abs() < 1e-12
            })
            .map(|f| format!("dr/plate/{}", f["name"].as_str().unwrap()))
            .expect("a cylinder")
    };
    let plate_top = top(&j, "dr", "plate", 0.01);
    add(
        &mut s,
        "dr",
        json!({"type": "draft", "id": "release", "angle": "3 deg", "neutral": plate_top,
        "faces": [round(0.005), round(0.003)]}),
    );
    (dir, s)
}

fn drafts_section(golden: &mut Golden) {
    bodied_section(golden, "drafts", "dr");
}

/// Each draft of part `dr` as its rebuild report gives it: its angles, its
/// pull and its neutral plane.
fn draft_reports_section(golden: &mut Golden) {
    let mut s = golden.section("draft_reports");
    let (_dir, mut session) = bodied();
    let r = ryucad::server::handle(
        &mut session,
        ryucad::proto::Request::from_rpc("rebuild", Some(serde_json::json!({"part": "dr"})))
            .unwrap(),
    )
    .unwrap();
    for f in r["parts"][0]["features"].as_array().unwrap() {
        if let Some(d) = f.get("draft") {
            s.str(f["id"].as_str().unwrap());
            s.str(&d["angles"].to_string());
            s.str(&d["pull"].to_string());
            s.str(&d["neutral"].to_string());
        }
    }
}

/// Every state of every solid of `part` bit for bit, built on one thread
/// and on four alike, each passing the self-intersection check, and the
/// part's hash.
fn bodied_section(golden: &mut Golden, name: &'static str, part: &str) {
    let mut s = golden.section(name);
    let (_dir, session) = bodied();
    let p = session
        .project()
        .part(&Id::parse(part, "part").unwrap())
        .unwrap()
        .clone();
    let on = |n: usize| {
        rayon::ThreadPoolBuilder::new()
            .num_threads(n)
            .build()
            .unwrap()
            .install(|| ryucad::rebuild::rebuild_part(&p))
    };
    let (one, four) = (on(1), on(4));
    assert_eq!(one.failed(), 0, "{:?}", one.features);
    assert_eq!(one.hash, four.hash);
    for (id, o) in &one.features {
        let o = o.as_ref().unwrap();
        s.str(id.as_str());
        for (solid, b) in o.solids() {
            s.str(solid.as_str());
            s.str(&b.body.dump());
            assert_eq!(ryukei::check::check_intersections(&b.body), [], "{id}");
        }
        if o.solids().is_empty() {
            s.str(o.hash());
        }
    }
    s.str(&one.hash);
}

fn shells_section(golden: &mut Golden) {
    bodied_section(golden, "shells", "sh");
}

fn offsets_section(golden: &mut Golden) {
    bodied_section(golden, "offsets", "of");
}

fn tweaks_section(golden: &mut Golden) {
    bodied_section(golden, "tweaks", "tw");
}

fn mirrors_section(golden: &mut Golden) {
    bodied_section(golden, "mirrors", "mi");
}

fn splits_section(golden: &mut Golden) {
    bodied_section(golden, "splits", "sp");
}

fn sheet_metal_section(golden: &mut Golden) {
    bodied_section(golden, "sheet_metal", "sm");
}

/// The sheet metal part's `sheet.get` answers for both solids, canonical.
fn sheet_metal_report_section(golden: &mut Golden) {
    let mut s = golden.section("sheet_metal_report");
    let (_dir, mut session) = bodied();
    for solid in ["plate", "z"] {
        let v = ryucad::server::handle(
            &mut session,
            ryucad::proto::Request::from_rpc(
                "sheet.get",
                Some(serde_json::json!({"part": "sm", "solid": solid})),
            )
            .unwrap(),
        )
        .unwrap();
        s.str(&ryucad::doc::canonical::to_string(&v));
    }
}

/// Part `de`: a plate with a hole deleted by its seed (capped), and a box
/// whose edge fillet is deleted and grown back. Part `tt`: a plate whose
/// boss slides over its edge (topology: change), a box whose wall is
/// drafted past its neighbour, and a box whose top rises past its fillet
/// (blends: rebuild). Part `be`: a plate whose every edge is filleted,
/// defeatured by size, and a lid whose fillet and chamfer are resized.
fn edited() -> (tempfile::TempDir, ryucad::session::Session) {
    use serde_json::json;
    let dir = tempfile::tempdir().unwrap();
    ryucad::server::init(dir.path(), None).unwrap();
    let mut s = ryucad::session::Session::open(dir.path()).unwrap();
    let call = |s: &mut ryucad::session::Session, m: &str, p: serde_json::Value| {
        ryucad::server::handle(s, ryucad::proto::Request::from_rpc(m, Some(p)).unwrap())
            .unwrap_or_else(|e| panic!("{m}: {e}"))
    };
    let add = |s: &mut ryucad::session::Session, part: &str, f: serde_json::Value| {
        let mut f = f;
        f["part"] = json!(part);
        call(s, "feature.add", f);
    };
    let body = |s: &mut ryucad::session::Session, part: &str, f: &str| {
        call(s, "inspect", json!({"part": part, "feature": f}))["bodies"][0].clone()
    };
    // Faces of `b` as `<part>/<solid>/<name>`: planes facing `n` along
    // `axis` at `at` metres, or cylinders.
    let plane = |b: &serde_json::Value, part: &str, solid: &str, axis: usize, n: f64, at: f64| {
        b["faces"]
            .as_array()
            .unwrap()
            .iter()
            .find(|f| {
                let sign = if f["reversed"] == true { -1.0 } else { 1.0 };
                f["surface"]["type"] == "plane"
                    && f["surface"]["frame"]["z"][axis].as_f64().unwrap() * sign == n
                    && (f["surface"]["frame"]["origin"][axis].as_f64().unwrap() - at).abs() < 1e-12
            })
            .map(|f| format!("{part}/{solid}/{}", f["name"].as_str().unwrap()))
            .expect("the face")
    };
    let cylinders = |b: &serde_json::Value, part: &str, solid: &str| -> Vec<String> {
        b["faces"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|f| f["surface"]["type"] == "cylinder")
            .map(|f| format!("{part}/{solid}/{}", f["name"].as_str().unwrap()))
            .collect()
    };
    let rim = |b: &serde_json::Value, part: &str, solid: &str, x: f64, z: f64| {
        let at = |p: [f64; 3]| {
            b["vertices"]
                .as_array()
                .unwrap()
                .iter()
                .find(|v| (0..3).all(|k| (v["point"][k].as_f64().unwrap() - p[k]).abs() < 1e-12))
                .map(|v| v["name"].clone())
                .unwrap()
        };
        let (a, c) = (at([x, 0.0, z]), at([x, 0.03, z]));
        b["edges"]
            .as_array()
            .unwrap()
            .iter()
            .find(|e| (e["start"] == a && e["end"] == c) || (e["start"] == c && e["end"] == a))
            .map(|e| format!("{part}/{solid}/{}", e["name"].as_str().unwrap()))
            .unwrap()
    };

    // de: a hole deleted by its seed; a fillet grown back.
    call(&mut s, "part.create", json!({"part": "de"}));
    add(
        &mut s,
        "de",
        json!({"type": "box", "id": "plate",
        "params": {"x": "40 mm", "y": "30 mm", "z": "10 mm"}}),
    );
    let top = plane(&body(&mut s, "de", "plate"), "de", "plate", 2, 1.0, 0.010);
    add(
        &mut s,
        "de",
        json!({"type": "sketch", "id": "s", "face": top}),
    );
    call(
        &mut s,
        "sketch.edit",
        json!({"part": "de", "sketch": "s", "ops": [
        {"op": "add", "type": "point", "at": [20, 15]}, {"op": "add", "type": "fix", "a": "p1"}]}),
    );
    add(
        &mut s,
        "de",
        json!({"type": "hole", "id": "h", "sketch": "s", "points": ["p1"],
        "diameter": "6 mm", "depth": "through_all", "targets": ["plate"]}),
    );
    let bore = cylinders(&body(&mut s, "de", "h"), "de", "plate");
    add(
        &mut s,
        "de",
        json!({"type": "delete_face", "id": "unhole", "seeds": [bore[0]]}),
    );
    add(
        &mut s,
        "de",
        json!({"type": "box", "id": "cube", "params": {"x": "40 mm", "y": "30 mm",
        "z": "20 mm"}, "placement": {"origin": ["60 mm", "0 mm", "0 mm"]}}),
    );
    let e = rim(&body(&mut s, "de", "cube"), "de", "cube", 0.100, 0.020);
    add(
        &mut s,
        "de",
        json!({"type": "fillet", "id": "round", "radius": "4 mm", "edges": [e]}),
    );
    let round = cylinders(&body(&mut s, "de", "round"), "de", "cube");
    add(
        &mut s,
        "de",
        json!({"type": "delete_face", "id": "unround", "target": "cube",
        "faces": round, "heal": "grow"}),
    );

    // tt: a boss slid over its plate's edge, a wall drafted past its
    // neighbour, a top raised past its fillet.
    call(&mut s, "part.create", json!({"part": "tt"}));
    add(
        &mut s,
        "tt",
        json!({"type": "box", "id": "plate",
        "params": {"x": "40 mm", "y": "40 mm", "z": "10 mm"}}),
    );
    add(
        &mut s,
        "tt",
        json!({"type": "cylinder", "id": "boss", "operation": "join",
        "targets": ["plate"], "params": {"radius": "4 mm", "height": "6 mm"},
        "placement": {"origin": ["20 mm", "20 mm", "10 mm"]}}),
    );
    let j = body(&mut s, "tt", "boss");
    let mut boss = cylinders(&j, "tt", "plate");
    boss.push(plane(&j, "tt", "plate", 2, 1.0, 0.016));
    add(
        &mut s,
        "tt",
        json!({"type": "move_face", "id": "slide", "by": "translate",
        "direction": "x", "distance": "-18 mm", "faces": boss, "tangent": false,
        "topology": "change"}),
    );
    add(
        &mut s,
        "tt",
        json!({"type": "box", "id": "wedge", "params": {"x": "40 mm",
        "y": "30 mm", "z": "20 mm"}, "placement": {"origin": ["60 mm", "0 mm", "0 mm"]}}),
    );
    let wall = plane(&body(&mut s, "tt", "wedge"), "tt", "wedge", 0, -1.0, 0.060);
    add(
        &mut s,
        "tt",
        json!({"type": "draft", "id": "lean", "target": "wedge",
        "angle": "1.3 rad", "neutral": "xy", "faces": [wall], "topology": "change"}),
    );
    add(
        &mut s,
        "tt",
        json!({"type": "box", "id": "lid", "params": {"x": "40 mm",
        "y": "30 mm", "z": "20 mm"}, "placement": {"origin": ["120 mm", "0 mm", "0 mm"]}}),
    );
    let e = rim(&body(&mut s, "tt", "lid"), "tt", "lid", 0.160, 0.020);
    add(
        &mut s,
        "tt",
        json!({"type": "fillet", "id": "lip", "radius": "4 mm", "edges": [e]}),
    );
    let lid_top = plane(&body(&mut s, "tt", "lip"), "tt", "lid", 2, 1.0, 0.020);
    add(
        &mut s,
        "tt",
        json!({"type": "move_face", "id": "raise", "target": "lid",
        "by": "translate", "direction": "z", "distance": "2 mm", "faces": [lid_top],
        "tangent": false, "blends": "rebuild"}),
    );
    // be: a rounded plate defeatured by size; a fillet and a chamfer
    // resized, the chamfer from a fillet's size to a chamfer's.
    call(&mut s, "part.create", json!({"part": "be"}));
    add(
        &mut s,
        "be",
        json!({"type": "box", "id": "plate",
        "params": {"x": "40 mm", "y": "30 mm", "z": "20 mm"}}),
    );
    let every: Vec<String> = body(&mut s, "be", "plate")["edges"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| format!("be/plate/{}", e["name"].as_str().unwrap()))
        .collect();
    add(
        &mut s,
        "be",
        json!({"type": "fillet", "id": "round", "radius": "3 mm", "edges": every}),
    );
    add(
        &mut s,
        "be",
        json!({"type": "delete_blend", "id": "unround", "below": "3.5 mm"}),
    );
    add(
        &mut s,
        "be",
        json!({"type": "box", "id": "lid", "params": {"x": "40 mm",
        "y": "30 mm", "z": "20 mm"}, "placement": {"origin": ["60 mm", "0 mm", "0 mm"]}}),
    );
    let e = rim(&body(&mut s, "be", "lid"), "be", "lid", 0.100, 0.020);
    add(
        &mut s,
        "be",
        json!({"type": "fillet", "id": "lip", "radius": "4 mm", "edges": [e]}),
    );
    let lip = cylinders(&body(&mut s, "be", "lip"), "be", "lid");
    add(
        &mut s,
        "be",
        json!({"type": "resize_blend", "id": "relip", "target": "lid",
        "groups": [{"radius": "3 mm", "faces": [lip[0]]}]}),
    );
    let e = rim(&body(&mut s, "be", "relip"), "be", "lid", 0.060, 0.020);
    add(
        &mut s,
        "be",
        json!({"type": "chamfer", "id": "bevel", "d": "2 mm", "edges": [e]}),
    );
    let bevel = body(&mut s, "be", "bevel")["faces"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| {
            let z = &f["surface"]["frame"]["z"];
            f["surface"]["type"] == "plane"
                && z[0].as_f64().unwrap() != 0.0
                && z[2].as_f64().unwrap() != 0.0
        })
        .map(|f| format!("be/lid/{}", f["name"].as_str().unwrap()))
        .unwrap();
    add(
        &mut s,
        "be",
        json!({"type": "resize_blend", "id": "rebevel", "target": "lid",
        "groups": [{"form": "equal", "d": "3 mm", "faces": [bevel]}]}),
    );
    (dir, s)
}

/// Every state of every solid of `part` of [`edited`], bit for bit, with
/// its origins and kept report, on one thread and four alike, each
/// passing the self-intersection check, and the part's hash.
fn edited_section(golden: &mut Golden, name: &'static str, part: &str) {
    let mut s = golden.section(name);
    let (_dir, session) = edited();
    let p = session
        .project()
        .part(&Id::parse(part, "part").unwrap())
        .unwrap()
        .clone();
    let on = |n: usize| {
        rayon::ThreadPoolBuilder::new()
            .num_threads(n)
            .build()
            .unwrap()
            .install(|| ryucad::rebuild::rebuild_part(&p))
    };
    let (one, four) = (on(1), on(4));
    assert_eq!(one.failed(), 0, "{:?}", one.features);
    assert_eq!(one.hash, four.hash);
    for (id, o) in &one.features {
        let o = o.as_ref().unwrap();
        s.str(id.as_str());
        for (solid, b) in o.solids() {
            s.str(solid.as_str());
            s.str(&b.body.dump());
            let origins: Vec<String> = b.origins.iter().map(|(k, v)| format!("{k}={v}")).collect();
            s.str(&origins.join(","));
            assert_eq!(ryukei::check::check_intersections(&b.body), [], "{id}");
        }
        if let ryucad::rebuild::Output::Solids(m) = o
            && let Some(r) = &m.report
        {
            s.str(&ryucad::doc::canonical::to_string(r));
        }
        if o.solids().is_empty() {
            s.str(o.hash());
        }
    }
    s.str(&one.hash);
}

/// ryukei 23.D's partial blend delete: the bridged twin
/// (`ryukei_testkit::partial_deletes`) through STEP in millimetres,
/// imported as a solid, `delete_blend --below 5mm --partial`: the result's
/// body and the kept report (its `spent` left out, so a unit's cost may
/// move without moving the section), on one thread and four alike.
fn partial_blend_delete_section(golden: &mut Golden) {
    let mut s = golden.section("partial_blend_delete");
    let files = tempfile::tempdir().unwrap();
    let bytes = ryustep::write(
        &ryustep::WriteModel {
            products: vec![ryustep::Product {
                id: "bridged".into(),
                name: "bridged".into(),
                bodies: vec![ryukei_testkit::partial_deletes::body()],
                ..Default::default()
            }],
        },
        &ryustep::WriteOptions {
            unit: ryustep::LengthUnit::Millimeter,
            time_stamp: "2026-11-23T00:00:00".into(),
            ..Default::default()
        },
    )
    .unwrap();
    let step = files.path().join("bridged.step");
    std::fs::write(&step, bytes).unwrap();
    let dir = tempfile::tempdir().unwrap();
    ryucad::server::init(dir.path(), None).unwrap();
    let mut session = ryucad::session::Session::open(dir.path()).unwrap();
    common::must(
        &mut session,
        "import",
        serde_json::json!({"path": step.to_str().unwrap(), "part": "p", "solid": true}),
    );
    common::must(
        &mut session,
        "feature.add",
        serde_json::json!({"part": "p", "type": "delete_blend", "id": "d",
            "below": "5 mm", "partial": true}),
    );
    let p = session
        .project()
        .part(&Id::parse("p", "part").unwrap())
        .unwrap()
        .clone();
    let on = |n: usize| {
        rayon::ThreadPoolBuilder::new()
            .num_threads(n)
            .build()
            .unwrap()
            .install(|| rebuild_part(&p))
    };
    let (one, four) = (on(1), on(4));
    assert_eq!(one.failed(), 0, "{:?}", one.features);
    assert_eq!(one.hash, four.hash);
    let (_, o) = one
        .features
        .iter()
        .find(|(i, _)| i.as_str() == "d")
        .unwrap();
    let o = o.as_ref().unwrap();
    for (solid, b) in o.solids() {
        s.str(solid.as_str());
        s.str(&b.body.dump());
    }
    if let ryucad::rebuild::Output::Solids(m) = o
        && let Some(r) = &m.report
    {
        let mut r = r.as_ref().clone();
        r.as_object_mut().unwrap().remove("spent");
        s.str(&ryucad::doc::canonical::to_string(&r));
    }
    s.str(&one.hash);
}

fn deletes_section(golden: &mut Golden) {
    edited_section(golden, "deletes", "de");
}

fn topology_tweaks_section(golden: &mut Golden) {
    edited_section(golden, "topology_tweaks", "tt");
}

fn blend_edits_section(golden: &mut Golden) {
    edited_section(golden, "blend_edits", "be");
}

/// Part `sf`: a tray of four flanges set back 5 mm on a 60 × 40 mm plate,
/// unfolded (`u`), a slot `c` cut across its right bend line in the flat
/// and refolded (`rf`); and a Z bent section `z`, unfolded (`uz`) and
/// left flat.
fn flattened() -> (tempfile::TempDir, ryucad::session::Session) {
    use serde_json::json;
    let dir = tempfile::tempdir().unwrap();
    ryucad::server::init(dir.path(), None).unwrap();
    let mut s = ryucad::session::Session::open(dir.path()).unwrap();
    let call = |s: &mut ryucad::session::Session, m: &str, p: serde_json::Value| {
        ryucad::server::handle(s, ryucad::proto::Request::from_rpc(m, Some(p)).unwrap())
            .unwrap_or_else(|e| panic!("{m}: {e}"))
    };
    let add = |s: &mut ryucad::session::Session, f: serde_json::Value| {
        let mut f = f;
        f["part"] = json!("sf");
        call(s, "feature.add", f);
    };
    let points = |s: &mut ryucad::session::Session, sketch: &str, at: &[[i64; 2]], closed: bool| {
        let mut ops = Vec::new();
        for (i, p) in at.iter().enumerate() {
            ops.push(json!({"op": "add", "id": format!("p{}", i + 1), "type": "point", "at": p}));
            ops.push(json!({"op": "add", "type": "fix", "a": format!("p{}", i + 1)}));
        }
        let lines = if closed { at.len() } else { at.len() - 1 };
        for i in 1..=lines {
            ops.push(json!({"op": "add", "id": format!("l{i}"), "type": "line",
                            "start": format!("p{i}"), "end": format!("p{}", i % at.len() + 1)}));
        }
        call(
            s,
            "sketch.edit",
            json!({"part": "sf", "sketch": sketch, "ops": ops}),
        );
    };
    call(&mut s, "part.create", json!({"part": "sf"}));
    add(&mut s, json!({"type": "sketch", "id": "s", "plane": "xy"}));
    points(&mut s, "s", &[[0, 0], [60, 0], [60, 40], [0, 40]], true);
    add(
        &mut s,
        json!({"type": "base_flange", "id": "plate", "sketch": "s",
        "thickness": "1.5 mm", "radius": "1 mm", "allowance": {"k_factor": "0.44"},
        "relief": {"kind": "rectangular", "width": "1 mm", "depth": "0.5 mm"}}),
    );
    let b = call(&mut s, "inspect", json!({"part": "sf", "feature": "plate"}))["bodies"][0].clone();
    let mm = |p: [f64; 3]| p.map(|x| x / 1000.0);
    let c = [
        [0.0, 0.0, 1.5],
        [60.0, 0.0, 1.5],
        [60.0, 40.0, 1.5],
        [0.0, 40.0, 1.5],
    ];
    let rims: Vec<String> = (0..4)
        .map(|i| edge_between(&b, "plate", mm(c[i]), mm(c[(i + 1) % 4])).replace("bl/", "sf/"))
        .collect();
    add(
        &mut s,
        json!({"type": "flange", "id": "tray", "edges": rims, "angle": "90 deg",
        "length": "15 mm", "setback": "5 mm"}),
    );
    // Held still about the plate: the flange all four bends meet.
    let sheet = call(&mut s, "sheet.get", json!({"part": "sf", "solid": "plate"}));
    let mut meets = std::collections::BTreeMap::<String, usize>::new();
    for b in sheet["bends"].as_array().unwrap() {
        for f in b["flanges"].as_array().unwrap() {
            *meets.entry(f.as_str().unwrap().to_owned()).or_default() += 1;
        }
    }
    let base = meets.iter().max_by_key(|(_, n)| **n).unwrap().0.clone();
    let base = sheet["flanges"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["flange"] == base)
        .unwrap();
    let fixed = base["sides"][0][0].as_str().unwrap().to_owned();
    add(
        &mut s,
        json!({"type": "unfold", "id": "u", "target": "plate", "fixed_face": fixed}),
    );
    // Across the right bend line (57.5 mm in), short of the far one.
    add(
        &mut s,
        json!({"type": "box", "id": "c", "operation": "cut", "targets": ["plate"],
        "params": {"x": "3 mm", "y": "4 mm", "z": "5 mm"},
        "placement": {"origin": ["56 mm", "18 mm", "-2 mm"]}}),
    );
    add(
        &mut s,
        json!({"type": "refold", "id": "rf", "target": "plate", "unfold": "u"}),
    );
    add(&mut s, json!({"type": "sketch", "id": "zs", "plane": "xy"}));
    points(
        &mut s,
        "zs",
        &[[100, 0], [120, 0], [120, 25], [145, 25]],
        false,
    );
    add(
        &mut s,
        json!({"type": "base_flange", "id": "z", "sketch": "zs",
        "thickness": "1 mm", "radius": "2 mm", "depth": "30 mm",
        "allowance": {"deduction": "2.4 mm"}}),
    );
    add(&mut s, json!({"type": "unfold", "id": "uz", "target": "z"}));
    (dir, s)
}

/// [`flattened`]'s every feature's bodies (as `bodied_section` gives
/// them), `sheet.get` and `flat.get` of both solids, each one's DXF and
/// a 320 × 240 `render --flat` of the tray, on one thread and four
/// alike.
fn sheet_metal_flat_section(golden: &mut Golden) {
    let mut s = golden.section("sheet_metal_flat");
    let (dir, session) = flattened();
    let p = session
        .project()
        .part(&Id::parse("sf", "part").unwrap())
        .unwrap()
        .clone();
    let on = |n: usize| {
        rayon::ThreadPoolBuilder::new()
            .num_threads(n)
            .build()
            .unwrap()
            .install(|| ryucad::rebuild::rebuild_part(&p))
    };
    let (one, four) = (on(1), on(4));
    assert_eq!(one.failed(), 0, "{:?}", one.features);
    assert_eq!(one.hash, four.hash);
    for (id, o) in &one.features {
        let o = o.as_ref().unwrap();
        s.str(id.as_str());
        for (solid, b) in o.solids() {
            s.str(solid.as_str());
            s.str(&b.body.dump());
            assert_eq!(ryukei::check::check_intersections(&b.body), [], "{id}");
        }
        if o.solids().is_empty() {
            s.str(o.hash());
        }
    }
    s.str(&one.hash);
    let mut session = Some(session);
    let mut answer = |threads: usize, m: &str, params: serde_json::Value| {
        let pool = rayon::ThreadPoolBuilder::new()
            .num_threads(threads)
            .build()
            .unwrap();
        let req = ryucad::proto::Request::from_rpc(m, Some(params)).unwrap();
        let a = pool
            .install(|| ryucad::server::answer_live(session.as_mut().unwrap(), None, None, req))
            .unwrap_or_else(|e| panic!("{m}: {e}"));
        // A fresh session for the next question, so nothing is cached.
        session = Some(ryucad::session::Session::open(dir.path()).unwrap());
        a
    };
    for solid in ["plate", "z"] {
        for m in ["sheet.get", "flat.get"] {
            let params = serde_json::json!({"part": "sf", "solid": solid});
            let (a, b) = (answer(1, m, params.clone()), answer(4, m, params));
            assert_eq!(a.result, b.result, "{m} {solid}: one thread and four");
            s.str(&ryucad::doc::canonical::to_string(&a.result));
        }
        let params = serde_json::json!({"part": "sf", "solid": solid, "format": "dxf"});
        let (a, b) = (
            answer(1, "export", params.clone()),
            answer(4, "export", params),
        );
        let (a, b) = (a.binary.unwrap(), b.binary.unwrap());
        assert_eq!(a, b, "DXF of {solid}: one thread and four");
        s.str(&format!("{:x}", md(&a)));
    }
    let params = serde_json::json!({"part": "sf", "flat": "plate", "width": 320, "height": 240});
    let png = answer(1, "render", params).binary.unwrap();
    let mut r = png::Decoder::new(std::io::Cursor::new(png))
        .read_info()
        .unwrap();
    let mut buf = vec![0; r.output_buffer_size().unwrap()];
    let info = r.next_frame(&mut buf).unwrap();
    s.str(&format!("{:x}", md(&buf[..info.buffer_size()])));
}

/// A formed plate (ryucad 42.B): a 2 mm plate with a pierced dimple
/// pressed down and a lanced bridge patterned to three, rebuilt on one
/// thread and four alike; its sheet report, flat (marks and lances),
/// forms list, CSV and DXF answered on one thread and four alike, each a
/// fresh session.
fn formed_flat_section(golden: &mut Golden) {
    use serde_json::json;
    flat_of_forms(
        golden,
        "formed_flat",
        "fm",
        &[("p1", [80, 30]), ("p2", [25, 10])],
        &[],
        &[
            json!({"type": "form", "id": "d", "sketch": "t", "points": ["p1"], "shape": "dimple",
                   "diameter": "12 mm", "depth": "2.5 mm", "hole_diameter": "3 mm", "direction": "down"}),
            json!({"type": "form", "id": "b", "sketch": "t", "points": ["p2"], "shape": "lanced_bridge",
                   "length": "25 mm", "width": "6 mm", "height": "5 mm", "ramp": {"angle": "45 deg"}}),
            json!({"type": "pattern", "id": "row", "form": "linear", "features": ["b"],
                   "direction": "y", "spacing": "20 mm", "count": 3}),
        ],
    );
}

/// A 100 × 60 × 2 mm plate (sketch `s`, base flange `plate`, sketch `t`
/// on its top with fixed `points`) in part `part`, `forms` added in
/// order; rebuilt on one thread and four alike; its sheet report, flat,
/// forms list, CSV and DXF answered on one thread and four alike, each a
/// fresh session, into section `section`.
fn flat_of_forms(
    golden: &mut Golden,
    section: &str,
    part: &str,
    points: &[(&str, [i64; 2])],
    extra: &[serde_json::Value],
    forms: &[serde_json::Value],
) {
    use serde_json::json;
    let mut s = golden.section(section);
    let dir = tempfile::tempdir().unwrap();
    ryucad::server::init(dir.path(), None).unwrap();
    let mut session = ryucad::session::Session::open(dir.path()).unwrap();
    let call = |s: &mut ryucad::session::Session, m: &str, p: serde_json::Value| {
        ryucad::server::handle(s, ryucad::proto::Request::from_rpc(m, Some(p)).unwrap())
            .unwrap_or_else(|e| panic!("{m}: {e}"))
    };
    let add = |s: &mut ryucad::session::Session, f: serde_json::Value| {
        let mut f = f;
        f["part"] = json!(part);
        call(s, "feature.add", f);
    };
    let fixed = |pts: &[(&str, [i64; 2])]| {
        let mut ops = Vec::new();
        for (id, at) in pts {
            ops.push(json!({"op": "add", "id": id, "type": "point", "at": at}));
            ops.push(json!({"op": "add", "type": "fix", "a": id}));
        }
        ops
    };
    call(&mut session, "part.create", json!({"part": part}));
    add(
        &mut session,
        json!({"type": "sketch", "id": "s", "plane": "xy"}),
    );
    let mut ops = fixed(&[
        ("q1", [0, 0]),
        ("q2", [100, 0]),
        ("q3", [100, 60]),
        ("q4", [0, 60]),
    ]);
    for i in 1..=4 {
        ops.push(json!({"op": "add", "id": format!("l{i}"), "type": "line",
                        "start": format!("q{i}"), "end": format!("q{}", i % 4 + 1)}));
    }
    call(
        &mut session,
        "sketch.edit",
        json!({"part": part, "sketch": "s", "ops": ops}),
    );
    add(
        &mut session,
        json!({"type": "base_flange", "id": "plate", "sketch": "s", "thickness": "2 mm",
               "radius": "1 mm", "allowance": {"k_factor": "0.44"}}),
    );
    add(
        &mut session,
        json!({"type": "sketch", "id": "t", "placement": {"origin": [0, 0, 2]}}),
    );
    let mut all = fixed(points);
    all.extend(extra.iter().cloned());
    call(
        &mut session,
        "sketch.edit",
        json!({"part": part, "sketch": "t", "ops": all}),
    );
    for f in forms {
        add(&mut session, f.clone());
    }
    let p = session
        .project()
        .part(&Id::parse(part, "part").unwrap())
        .unwrap()
        .clone();
    let on = |n: usize| {
        rayon::ThreadPoolBuilder::new()
            .num_threads(n)
            .build()
            .unwrap()
            .install(|| ryucad::rebuild::rebuild_part(&p))
    };
    let (one, four) = (on(1), on(4));
    assert_eq!(one.failed(), 0, "{:?}", one.features);
    assert_eq!(one.hash, four.hash);
    for (id, o) in &one.features {
        let o = o.as_ref().unwrap();
        s.str(id.as_str());
        for (solid, b) in o.solids() {
            s.str(solid.as_str());
            s.str(&b.body.dump());
        }
        if o.solids().is_empty() {
            s.str(o.hash());
        }
    }
    s.str(&one.hash);
    let mut session = Some(session);
    let mut answer = |threads: usize, m: &str, params: serde_json::Value| {
        let pool = rayon::ThreadPoolBuilder::new()
            .num_threads(threads)
            .build()
            .unwrap();
        let req = ryucad::proto::Request::from_rpc(m, Some(params)).unwrap();
        let a = pool
            .install(|| ryucad::server::answer_live(session.as_mut().unwrap(), None, None, req))
            .unwrap_or_else(|e| panic!("{m}: {e}"));
        // A fresh session for the next question, so nothing is cached.
        session = Some(ryucad::session::Session::open(dir.path()).unwrap());
        a
    };
    for (m, params) in [
        ("sheet.get", json!({"part": part, "solid": "plate"})),
        ("flat.get", json!({"part": part, "solid": "plate"})),
        ("forms.list", json!({"part": part})),
        ("forms.list", json!({"part": part, "csv": true})),
    ] {
        let (a, b) = (answer(1, m, params.clone()), answer(4, m, params));
        assert_eq!(a.result, b.result, "{m}: one thread and four");
        s.str(&ryucad::doc::canonical::to_string(&a.result));
    }
    let params = json!({"part": part, "solid": "plate", "format": "dxf"});
    let (a, b) = (
        answer(1, "export", params.clone()),
        answer(4, "export", params),
    );
    let (a, b) = (a.binary.unwrap(), b.binary.unwrap());
    assert_eq!(a, b, "DXF: one thread and four");
    assert!(String::from_utf8_lossy(&a).contains("LANCE"));
    s.str(&format!("{:x}", md(&a)));
}

/// Louvres, a one-sided bridge and a collar (ryucad 42.C): a louvre
/// patterned to two, a bridge open on the right, an extruded hole down
/// with its pilot; built and answered on one thread and four alike.
fn louvred_flat_section(golden: &mut Golden) {
    use serde_json::json;
    flat_of_forms(
        golden,
        "louvred_flat",
        "lv",
        &[("p1", [25, 15]), ("p2", [70, 15]), ("p3", [70, 45])],
        &[],
        &[
            json!({"type": "form", "id": "l", "sketch": "t", "points": ["p1"], "shape": "louvre",
                   "length": "20 mm", "width": "6 mm", "height": "3 mm", "open_side": "left"}),
            json!({"type": "form", "id": "b", "sketch": "t", "points": ["p2"], "shape": "lanced_bridge",
                   "length": "20 mm", "width": "6 mm", "height": "4 mm", "ramp": {"angle": "45 deg"},
                   "open_side": "right"}),
            json!({"type": "form", "id": "h", "sketch": "t", "points": ["p3"], "shape": "extruded_hole",
                   "diameter": "8 mm", "height": "4 mm", "direction": "down"}),
            json!({"type": "pattern", "id": "row", "form": "linear", "features": ["l"],
                   "direction": "y", "spacing": "20 mm", "count": 2}),
        ],
    );
}

/// Beads, offsets and flanged cut-outs (ryucad 42.D): an offset down
/// round a circle, a flanged cut-out round another and a round bead
/// along a line, round at both ends; built and answered on one thread
/// and four alike. The bead came in when its caps were glued (ryukei 37,
/// #1541): until then they took seconds to unite.
fn beaded_flat_section(golden: &mut Golden) {
    use serde_json::json;
    flat_of_forms(
        golden,
        "beaded_flat",
        "bf",
        &[
            ("e3", [30, 30]),
            ("e4", [75, 30]),
            ("e5", [55, 50]),
            ("e6", [88, 50]),
        ],
        &[
            json!({"op": "add", "id": "o1", "type": "circle", "center": "e3", "r": "9 mm"}),
            json!({"op": "add", "id": "o2", "type": "circle", "center": "e4", "r": "5 mm"}),
            json!({"op": "add", "id": "b1", "type": "line", "start": "e5", "end": "e6"}),
        ],
        &[
            json!({"type": "form", "id": "o", "sketch": "t", "loops": ["o1"], "shape": "offset",
                   "height": "3 mm", "ramp": {"angle": "45 deg"}, "direction": "down"}),
            json!({"type": "form", "id": "c", "sketch": "t", "loops": ["o2"],
                   "shape": "flanged_cutout", "height": "3 mm"}),
            // A round bead, round at both ends: left out for its time
            // until its caps were glued (ryukei 37, #1541).
            json!({"type": "form", "id": "b", "sketch": "t", "path": "b1", "shape": "bead",
                   "width": "6 mm", "depth": "2 mm"}),
        ],
    );
}

/// Open ends (ryucad 45.A): a round bead across the plate open at both
/// ends, and an offset strip open along its y = 0 edge, pressed down.
fn open_flat_section(golden: &mut Golden) {
    use serde_json::json;
    flat_of_forms(
        golden,
        "open_flat",
        "of",
        &[
            ("e8", [0, 45]),
            ("e9", [100, 45]),
            ("g1", [40, 0]),
            ("g2", [80, 0]),
            ("g3", [80, 17]),
            ("g5", [48, 25]),
            ("k1", [72, 17]),
            ("k2", [48, 17]),
        ],
        &[
            json!({"op": "add", "id": "l9", "type": "line", "start": "e8", "end": "e9"}),
            json!({"op": "add", "id": "g4", "type": "point", "at": [72, 25]}),
            json!({"op": "add", "id": "g6", "type": "point", "at": [40, 17]}),
            json!({"op": "add", "id": "s1", "type": "line", "start": "g1", "end": "g2"}),
            json!({"op": "add", "id": "s2", "type": "line", "start": "g2", "end": "g3"}),
            json!({"op": "add", "id": "s3", "type": "arc", "center": "k1", "start": "g3", "end": "g4"}),
            json!({"op": "add", "id": "s4", "type": "line", "start": "g4", "end": "g5"}),
            json!({"op": "add", "id": "s5", "type": "arc", "center": "k2", "start": "g5", "end": "g6"}),
            json!({"op": "add", "id": "s6", "type": "line", "start": "g6", "end": "g1"}),
        ],
        &[
            json!({"type": "form", "id": "b", "sketch": "t", "path": "l9", "shape": "bead",
                   "width": "6 mm", "depth": "2 mm", "ends": ["open", "open"]}),
            json!({"type": "form", "id": "o", "sketch": "t", "loops": ["s1"], "shape": "offset",
                   "height": "3 mm", "ramp": {"length": "3 mm"}, "open_along": ["s1"],
                   "direction": "down"}),
        ],
    );
}

/// Square and ramp ends (ryucad 45.B): a flat bead ramped at 30 deg at
/// its start and square at its end, and a round one standing down square
/// at both, flattened.
fn bead_ends_flat_section(golden: &mut Golden) {
    use serde_json::json;
    flat_of_forms(
        golden,
        "bead_ends_flat",
        "bf",
        &[
            ("k5", [30, 40]),
            ("k6", [70, 40]),
            ("k7", [30, 15]),
            ("k8", [70, 15]),
        ],
        &[
            json!({"op": "add", "id": "m1", "type": "line", "start": "k5", "end": "k6"}),
            json!({"op": "add", "id": "m2", "type": "line", "start": "k7", "end": "k8"}),
        ],
        &[
            json!({"type": "form", "id": "b", "sketch": "t", "path": "m1", "shape": "bead",
                   "profile": "flat", "width": "10 mm", "depth": "3 mm",
                   "ends": ["ramp", "square"], "ramp": {"angle": "30 deg"}}),
            json!({"type": "form", "id": "c", "sketch": "t", "path": "m2", "shape": "bead",
                   "width": "6 mm", "depth": "2 mm", "ends": ["square", "square"],
                   "direction": "down"}),
        ],
    );
}

/// How the swept part's sketch is drawn: `sketch.get` at each quality,
/// and renders with its dimensions labelled and an entity highlighted.
fn sketch_drawing_section(golden: &mut Golden) {
    let mut s = golden.section("sketch_drawing");
    let (dir, mut session) = swept();
    for q in ["coarse", "normal", "fine"] {
        let v = ryucad::server::handle(
            &mut session,
            ryucad::proto::Request::from_rpc(
                "sketch.get",
                Some(serde_json::json!({"part": "sw", "sketch": "slot", "quality": q})),
            )
            .unwrap(),
        )
        .unwrap();
        s.str(&ryucad::doc::canonical::to_string(&v));
    }
    for (view, labels) in [("iso", true), ("top", false)] {
        // The sketch on purpose, though the extrudes consume it (#1641).
        let params = serde_json::json!({"part": "sw", "view": view, "width": 320, "height": 240,
                                        "highlight": ["sw/slot/a1"], "labels": labels,
                                        "sketches": true});
        let req = ryucad::proto::Request::from_rpc("render", Some(params)).unwrap();
        let a =
            ryucad::server::handle_safely(&mut Some(session), None, None, dir.path(), req).unwrap();
        session = ryucad::session::Session::open(dir.path()).unwrap();
        let png = a.binary.unwrap();
        let mut r = png::Decoder::new(std::io::Cursor::new(png))
            .read_info()
            .unwrap();
        let mut buf = vec![0; r.output_buffer_size().unwrap()];
        let info = r.next_frame(&mut buf).unwrap();
        s.str(&format!("{:x}", md(&buf[..info.buffer_size()])));
    }
}

/// 55.C: the text sketches as `sketch.get` draws them at each quality
/// (their `polylines`), and a top render of the plate with them drawn,
/// the label highlighted.
fn text_drawing_section(golden: &mut Golden) {
    let mut s = golden.section("text_drawing");
    let (dir, mut session) = texted();
    for sketch in ["label", "tight"] {
        for q in ["coarse", "normal", "fine"] {
            let v = ryucad::server::handle(
                &mut session,
                ryucad::proto::Request::from_rpc(
                    "sketch.get",
                    Some(serde_json::json!({"part": "tx", "sketch": sketch, "quality": q})),
                )
                .unwrap(),
            )
            .unwrap();
            s.str(&ryucad::doc::canonical::to_string(&v));
        }
    }
    let params = serde_json::json!({"part": "tx", "view": "top", "width": 320, "height": 240,
                                    "highlight": ["tx/label/t1"], "sketches": true});
    let req = ryucad::proto::Request::from_rpc("render", Some(params)).unwrap();
    let a = ryucad::server::handle_safely(&mut Some(session), None, None, dir.path(), req).unwrap();
    let png = a.binary.unwrap();
    let mut r = png::Decoder::new(std::io::Cursor::new(png))
        .read_info()
        .unwrap();
    let mut buf = vec![0; r.output_buffer_size().unwrap()];
    let info = r.next_frame(&mut buf).unwrap();
    s.str(&format!("{:x}", md(&buf[..info.buffer_size()])));
}

/// The entities of `kind` of `feature`'s body in `inspect`.
fn listed(
    s: &mut ryucad::session::Session,
    part: &str,
    feature: &str,
    kind: &str,
) -> Vec<serde_json::Value> {
    let req = ryucad::proto::Request::from_rpc(
        "inspect",
        Some(serde_json::json!({"part": part, "feature": feature})),
    )
    .unwrap();
    let v = ryucad::server::handle(s, req).unwrap();
    v["bodies"][0][kind].as_array().unwrap().clone()
}

fn dot(a: &serde_json::Value, b: [f64; 3]) -> f64 {
    (0..3).map(|k| a[k].as_f64().unwrap() * b[k]).sum()
}

/// A part whose features refer to each other every way, off the axes: a
/// tilted box; a sketch on its top, placed by a corner and an edge, with
/// that corner's far neighbour and an edge projected; its extrude; a
/// cylinder's rim and the extrude's corner projected onto xy, extruded up
/// to that corner; and a sketch on zx revolved about an upright box's
/// edge.
fn referenced() -> (tempfile::TempDir, ryucad::session::Session) {
    use serde_json::json;
    let dir = tempfile::tempdir().unwrap();
    ryucad::server::init(dir.path(), None).unwrap();
    let mut s = ryucad::session::Session::open(dir.path()).unwrap();
    let call = |s: &mut ryucad::session::Session, m: &str, p: serde_json::Value| {
        ryucad::server::handle(s, ryucad::proto::Request::from_rpc(m, Some(p)).unwrap())
            .unwrap_or_else(|e| panic!("{m}: {e}"))
    };
    call(&mut s, "part.create", json!({"part": "rf"}));
    call(
        &mut s,
        "param.set",
        json!({"part": "rf", "parameters": {"w": "11.3 mm"}}),
    );
    let add = |s: &mut ryucad::session::Session, f: serde_json::Value| {
        let mut f = f;
        f["part"] = json!("rf");
        call(s, "feature.add", f);
    };
    add(
        &mut s,
        json!({"type": "box", "id": "b", "params": {"x": "31.3 mm", "y": "17.9 mm", "z": "6.1 mm"},
               "placement": {"origin": ["1 mm", "2 mm", "3 mm"], "z": [0.1, 0.2, 1]}}),
    );
    // The top: the face whose outward normal rises most; its corners and
    // edges are the points in its plane.
    let faces = listed(&mut s, "rf", "b", "faces");
    let normal = |f: &serde_json::Value| {
        let sign = if f["reversed"] == true { -1.0 } else { 1.0 };
        let z = &f["surface"]["frame"]["z"];
        [0, 1, 2].map(|k| z[k].as_f64().unwrap() * sign)
    };
    let top = faces
        .iter()
        .max_by(|a, b| normal(a)[2].total_cmp(&normal(b)[2]))
        .unwrap();
    let (n, o) = (normal(top), top["surface"]["frame"]["origin"].clone());
    let on_top = |p: &serde_json::Value| (dot(p, n) - dot(&o, n)).abs() < 1e-12;
    let mut corners: Vec<serde_json::Value> = listed(&mut s, "rf", "b", "vertices")
        .into_iter()
        .filter(|v| on_top(&v["point"]))
        .collect();
    corners.sort_by(|a, b| a["name"].as_str().cmp(&b["name"].as_str()));
    let name = |v: &serde_json::Value| v["name"].as_str().unwrap().to_owned();
    let (c0, c1) = (name(&corners[0]), name(&corners[1]));
    let mut edges: Vec<serde_json::Value> = listed(&mut s, "rf", "b", "edges")
        .into_iter()
        .filter(|e| corners.iter().any(|c| c["name"] == e["start"]))
        .filter(|e| corners.iter().any(|c| c["name"] == e["end"]))
        .collect();
    edges.sort_by(|a, b| a["name"].as_str().cmp(&b["name"].as_str()));
    let (e0, e1) = (name(&edges[0]), name(&edges[1]));
    let r = |f: &str, n: &str| format!("rf/{f}/{n}");
    add(
        &mut s,
        json!({"type": "sketch", "id": "s", "face": r("b", &name(top)),
               "face_origin": r("b", &c0), "face_x": r("b", &e0)}),
    );
    call(
        &mut s,
        "sketch.edit",
        json!({"part": "rf", "sketch": "s", "ops": [
            {"op": "add", "id": "k", "type": "point", "projected": r("b", &c1)},
            {"op": "add", "id": "rim", "type": "line", "construction": true,
             "projected": r("b", &e1)},
            {"op": "add", "type": "point", "at": [3, 3]},
            {"op": "add", "type": "point", "at": [12, 3.5]},
            {"op": "add", "type": "point", "at": [6, 9]},
            {"op": "add", "type": "line", "start": "p3", "end": "p4"},
            {"op": "add", "type": "line", "start": "p4", "end": "p5"},
            {"op": "add", "type": "line", "start": "p5", "end": "p3"},
            {"op": "add", "type": "length", "a": "l1", "value": "w"},
            {"op": "add", "type": "parallel", "a": "l1", "b": "rim"},
            {"op": "add", "type": "distance", "a": "k", "b": "p5", "value": "4.7 mm"}
        ]}),
    );
    add(
        &mut s,
        json!({"type": "extrude", "id": "e", "sketch": "s", "extent": {"length": "4.2 mm"}}),
    );
    add(
        &mut s,
        json!({"type": "cylinder", "id": "c", "params": {"radius": "3.3 mm", "height": "7.7 mm"},
               "placement": {"origin": ["60 mm", "0 mm", "0 mm"]}}),
    );
    let rim = listed(&mut s, "rf", "c", "edges")
        .into_iter()
        .find(|e| e["curve"]["type"] == "circle" && e["curve"]["frame"]["origin"][2] != 0.0)
        .unwrap();
    let peak = listed(&mut s, "rf", "e", "vertices")
        .into_iter()
        .max_by(|a, b| {
            a["point"][2]
                .as_f64()
                .unwrap()
                .total_cmp(&b["point"][2].as_f64().unwrap())
        })
        .unwrap();
    add(&mut s, json!({"type": "sketch", "id": "t"}));
    call(
        &mut s,
        "sketch.edit",
        json!({"part": "rf", "sketch": "t", "ops": [
            {"op": "add", "type": "circle", "projected": r("c", &name(&rim))},
            {"op": "add", "type": "point", "projected": r("e", &name(&peak))}
        ]}),
    );
    add(
        &mut s,
        json!({"type": "extrude", "id": "f", "sketch": "t",
               "extent": {"type": "up_to", "target": r("e", &name(&peak)), "offset": "0.3 mm"}}),
    );
    add(
        &mut s,
        json!({"type": "box", "id": "d", "params": {"x": "9 mm", "y": "4 mm", "z": "2 mm"},
               "placement": {"origin": ["-30 mm", "0 mm", "0 mm"]}}),
    );
    let along = listed(&mut s, "rf", "d", "edges")
        .into_iter()
        .find(|e| {
            e["curve"]["type"] == "line"
                && e["curve"]["dir"][0].as_f64().unwrap().abs() == 1.0
                && e["curve"]["origin"][1] == 0.0
                && e["curve"]["origin"][2] == 0.0
        })
        .unwrap();
    add(&mut s, json!({"type": "sketch", "id": "u", "plane": "zx"}));
    call(
        &mut s,
        "sketch.edit",
        json!({"part": "rf", "sketch": "u", "ops": [
            {"op": "add", "type": "point", "at": [3, -28]},
            {"op": "add", "type": "point", "at": [7.5, -28]},
            {"op": "add", "type": "point", "at": [5, -23.25]},
            {"op": "add", "type": "line", "start": "p1", "end": "p2"},
            {"op": "add", "type": "line", "start": "p2", "end": "p3"},
            {"op": "add", "type": "line", "start": "p3", "end": "p1"}
        ]}),
    );
    add(
        &mut s,
        json!({"type": "revolve", "id": "r", "sketch": "u", "axis": r("d", &name(&along)),
               "angle": "211.7 deg"}),
    );
    (dir, s)
}

/// Every sketch file as written, every body bit for bit, and their
/// display meshes.
fn references_section(golden: &mut Golden) {
    let mut s = golden.section("references");
    let (dir, mut session) = referenced();
    for f in ["s", "t", "u"] {
        let path = dir.path().join(format!("parts/rf/features/{f}.json"));
        s.str(&std::fs::read_to_string(path).unwrap());
    }
    let part = Id::parse("rf", "part").unwrap();
    let result = session.rebuilt(&part).unwrap().clone();
    assert_eq!(result.failed(), 0, "{:?}", result.features);
    assert!(result.warnings(&part).is_empty());
    for (_, o) in &result.features {
        match o.as_ref().unwrap().body() {
            Some(b) => s.str(&b.body.dump()),
            None => s.str(o.as_ref().unwrap().hash()),
        }
    }
    s.str(&result.hash);
    let meshes =
        ryucad::scene::meshes(&mut session, &part, None, ryucad::mesh::Quality::Coarse).unwrap();
    s.str(&format!("{:x}", md(&ryucad::mesh::encode(&meshes))));
}

#[test]
fn referenced_bodies_are_sound() {
    let (_dir, mut session) = referenced();
    let part = Id::parse("rf", "part").unwrap();
    let result = session.rebuilt(&part).unwrap();
    for (id, o) in &result.features {
        let Some(b) = o.as_ref().unwrap().body() else {
            continue;
        };
        assert!(ryukei::check::check(&b.body).is_empty(), "{id}");
        assert!(
            ryukei::check::check_intersections(&b.body).is_empty(),
            "{id}"
        );
    }
}

/// Every file of the referenced project and of an edit of it as textconv
/// prints them, the structural diff between them (every position listed)
/// and the model diff, bounds and all.
fn diff_section(golden: &mut Golden) {
    use serde_json::json;
    let mut s = golden.section("diff");
    let (dir, mut session) = referenced();
    let part = Id::parse("rf", "part").unwrap();
    let built = |session: &mut ryucad::session::Session| {
        let p = session.project().part(&part).unwrap().clone();
        let r = ryucad::diff::Built::of(&p, session.rebuilt(&part).unwrap());
        [("rf".to_owned(), r)].into_iter().collect()
    };
    let before = ryucad::activity::snapshot(dir.path()).unwrap();
    let from = built(&mut session);
    let call = |s: &mut ryucad::session::Session, m: &str, p: serde_json::Value| {
        ryucad::server::handle(s, ryucad::proto::Request::from_rpc(m, Some(p)).unwrap())
            .unwrap_or_else(|e| panic!("{m}: {e}"))
    };
    call(
        &mut session,
        "param.set",
        json!({"part": "rf", "parameters": {"w": "12.7 mm"}}),
    );
    call(
        &mut session,
        "feature.edit",
        json!({"part": "rf", "id": "b", "params": {"x": "33.1 mm"}}),
    );
    let after = ryucad::activity::snapshot(dir.path()).unwrap();
    let to = built(&mut session);
    for files in [&before, &after] {
        for bytes in files.values() {
            s.str(&String::from_utf8(ryucad::diff::textconv(bytes)).unwrap());
        }
    }
    let opts = ryucad::diff::Options {
        positions: true,
        ..Default::default()
    };
    let mut v = ryucad::diff::structural(&before, &after, &opts, &Default::default());
    s.str(&ryucad::doc::canonical::to_string(&v));
    ryucad::diff::model(&mut v, &from, &to, &opts);
    s.str(&ryucad::doc::canonical::to_string(&v));
}

/// A sketch: a square's corners, sides and a length, each corner moved a
/// little by `g`.
fn merge_sketch(g: &mut Lcg) -> serde_json::Value {
    use serde_json::json;
    let mut e = serde_json::Map::new();
    for (i, [x, y]) in [[0.0, 0.0], [0.01, 0.0], [0.01, 0.01], [0.0, 0.01]]
        .iter()
        .enumerate()
    {
        let m = [x + g.next_f64(-1e-3, 1e-3), y + g.next_f64(-1e-3, 1e-3)];
        e.insert(format!("p{}", i + 1), json!({"type": "point", "m": m}));
        e.insert(
            format!("l{}", i + 1),
            json!({"type": "line", "start": format!("p{}", i + 1),
                   "end": format!("p{}", (i + 1) % 4 + 1)}),
        );
    }
    json!({"format": 2, "kind": "ryucad.feature", "type": "sketch", "plane": "xy",
           "entities": e,
           "constraints": {"d1": {"type": "length", "a": "l1", "value": "10 mm"}}})
}

/// One random edit of a sketch: a point moved, a point added (one past the
/// largest, so two sides collide), a dimension changed, a side made
/// construction, or a line removed.
fn merge_edit(g: &mut Lcg, v: &mut serde_json::Value) {
    use serde_json::json;
    let n = (g.next_u64() % 4 + 1) as usize;
    match g.next_u64() % 5 {
        0 => {
            v["entities"][format!("p{n}")]["m"] =
                json!([g.next_f64(-0.02, 0.02), g.next_f64(-0.02, 0.02)])
        }
        1 => {
            let next = (1..)
                .map(|k| format!("p{k}"))
                .find(|k| v["entities"].get(k).is_none())
                .unwrap();
            v["entities"][next] = json!({"type": "point", "m": [g.next_f64(0.0, 0.02), 0.03]});
        }
        2 => v["constraints"]["d1"]["value"] = json!(format!("{} mm", decimal(g))),
        3 => v["entities"][format!("l{n}")]["construction"] = json!(true),
        _ => {
            v["entities"]
                .as_object_mut()
                .unwrap()
                .remove(&format!("l{n}"));
            if n == 1 {
                v["constraints"].as_object_mut().unwrap().remove("d1");
            }
        }
    }
}

/// Merged files: random edits of sketches, feature lists and parameters
/// on two sides, a file merged as lines, and the renumbering of a feature
/// both sides added, names mapped through two builds of it.
fn merge_section(golden: &mut Golden) {
    use ryucad::merge::bytes;
    use serde_json::json;
    let mut s = golden.section("merge");
    let text = |v: &serde_json::Value| ryucad::doc::canonical::to_string(v).into_bytes();
    let mut g = Lcg::new(0x6d65_7267);
    for _ in 0..256 {
        let base = merge_sketch(&mut g);
        let (mut ours, mut theirs) = (base.clone(), base.clone());
        for _ in 0..g.next_u64() % 4 {
            merge_edit(&mut g, &mut ours);
        }
        for _ in 0..g.next_u64() % 4 {
            merge_edit(&mut g, &mut theirs);
        }
        let (out, _) = bytes(&text(&base), &text(&ours), &text(&theirs));
        s.str(std::str::from_utf8(&out).unwrap());
    }
    for _ in 0..64 {
        let base: Vec<String> = (0..6).map(|i| format!("f{i}")).collect();
        let side = |g: &mut Lcg, prefix: &str| {
            let mut l = base.clone();
            for k in 0..g.next_u64() % 4 {
                match g.next_u64() % 3 {
                    0 if !l.is_empty() => {
                        let i = (g.next_u64() % l.len() as u64) as usize;
                        l.remove(i);
                    }
                    1 if !l.is_empty() => {
                        let i = (g.next_u64() % l.len() as u64) as usize;
                        let f = l.remove(i);
                        let at = (g.next_u64() % (l.len() as u64 + 1)) as usize;
                        l.insert(at, f);
                    }
                    _ => {
                        let at = (g.next_u64() % (l.len() as u64 + 1)) as usize;
                        l.insert(at, format!("{prefix}{k}"));
                    }
                }
            }
            json!({"features": l, "format": 1, "kind": "ryucad.part"})
        };
        let part = json!({"features": base, "format": 1, "kind": "ryucad.part"});
        let (ours, theirs) = (side(&mut g, "o"), side(&mut g, "t"));
        let (out, _) = bytes(&text(&part), &text(&ours), &text(&theirs));
        s.str(std::str::from_utf8(&out).unwrap());
        let params = |g: &mut Lcg| {
            let mut p = serde_json::Map::new();
            for i in 0..4 {
                if g.next_u64().is_multiple_of(2) {
                    p.insert(format!("p{i}"), json!(format!("{} mm", decimal(g))));
                }
            }
            json!({"format": 1, "kind": "ryucad.parameters", "parameters": p})
        };
        let (b, o, t) = (params(&mut g), params(&mut g), params(&mut g));
        let (out, _) = bytes(&text(&b), &text(&o), &text(&t));
        s.str(std::str::from_utf8(&out).unwrap());
    }
    let (out, n) = ryucad::merge::text(b"a\nb\nc\nd\n", b"a\nB\nc\nd\ne\n", b"z\na\nX\nc\nd\n");
    s.str(std::str::from_utf8(&out).unwrap());
    s.u64(n as u64);
    // Both sides add box-2; theirs sketches on its far face. Renumbered,
    // the sketch follows theirs' box by the face's new name.
    let files = |list: &[(&str, serde_json::Value)]| -> ryucad::activity::Files {
        list.iter()
            .map(|(p, v)| ((*p).to_owned(), text(v).into()))
            .collect()
    };
    let manifest = json!({"default_unit": "mm", "format": 1, "kind": "ryucad.project"});
    let boxed = |x: &str| {
        json!({"format": 1, "kind": "ryucad.feature", "type": "box",
               "params": {"x": x, "y": "10 mm", "z": "10 mm"},
               "placement": {"origin": ["0 mm", "0 mm", "0 mm"], "x": [1, 0, 0], "z": [0, 0, 1]}})
    };
    let list = |f: &[&str]| json!({"features": f, "format": 1, "kind": "ryucad.part"});
    let ours = files(&[
        ("ryucad.json", manifest.clone()),
        ("parts/p/part.json", list(&["box-2"])),
        ("parts/p/features/box-2.json", boxed("5 mm")),
    ]);
    let alone = files(&[
        ("ryucad.json", manifest.clone()),
        ("parts/p/part.json", list(&["box-2"])),
        ("parts/p/features/box-2.json", boxed("30 mm")),
    ]);
    let root = std::path::Path::new("/golden");
    let project = ryucad::doc::project::Project::load_from(root, &alone).unwrap();
    let built = rebuild_part(&project.parts[&Id::parse("p", "part").unwrap()]);
    let body = &built.features[0].1.as_ref().unwrap().body().unwrap().body;
    let far = body
        .faces()
        .find(|f| {
            let face = body.face(*f).unwrap();
            body.surface(face.surface)
                .and_then(|s| s.frame())
                .is_some_and(|frame| frame.origin().x > 0.029)
        })
        .map(|f| body.face(f).unwrap().name.to_string())
        .unwrap();
    let sketch = json!({"format": 2, "kind": "ryucad.feature", "type": "sketch",
                        "face": {"feature": "box-2", "name": far},
                        "entities": {}, "constraints": {}});
    let theirs = files(&[
        ("ryucad.json", manifest.clone()),
        ("parts/p/part.json", list(&["box-2", "on"])),
        ("parts/p/features/box-2.json", boxed("30 mm")),
        ("parts/p/features/on.json", sketch.clone()),
    ]);
    let mut working = theirs.clone();
    let m = ryucad::merge::merge(None, &boxed("5 mm"), &boxed("30 mm"));
    working.insert(
        "parts/p/features/box-2.json".into(),
        text(&m.to_json()).into(),
    );
    let c = &m.conflicts[""];
    let (r, changes) = ryucad::renumber::plan(
        root,
        &working,
        &ours,
        &theirs,
        "parts/p/features/box-2.json",
        "",
        c,
    )
    .unwrap();
    s.str(r.to());
    for ch in changes {
        s.str(&ch.path);
        s.str(&String::from_utf8(ch.content.unwrap_or_default()).unwrap());
    }
}

/// Content hashes of projects of random primitives, units and parameters,
/// written as ryucad writes them: what a release record names must be the
/// same everywhere.
fn pdm_section(golden: &mut Golden) {
    use serde_json::json;
    let mut s = golden.section("pdm");
    let text = |v: &serde_json::Value| -> ryucad::activity::Bytes {
        ryucad::doc::canonical::to_string(v).into_bytes().into()
    };
    let mut g = Lcg::new(0x7064_6d30);
    for _ in 0..64 {
        let unit = unit(&mut g);
        let mut files = ryucad::activity::Files::new();
        files.insert(
            "ryucad.json".into(),
            text(&ryucad::doc::files::Manifest::new(unit).to_json()),
        );
        let mut order = Vec::new();
        for i in 0..1 + g.next_u64() % 4 {
            let ty = PrimitiveType::ALL[(g.next_u64() % 5) as usize];
            let params = ty
                .required()
                .iter()
                .map(|n| {
                    let q = format!("{} {}", decimal(&mut g), unit.as_str());
                    (n.to_string(), Quantity::parse(&q, unit).unwrap())
                })
                .collect();
            let f = Feature::Primitive(Primitive {
                align: None,
                ty,
                params,
                placement: random_placement(&mut g),
                combine: ryucad::doc::solid::Combine::NEW,
            });
            let id = format!("f{i}");
            files.insert(format!("parts/p/features/{id}.json"), text(&f.to_json()));
            order.push(Id::parse(&id, "feature").unwrap());
        }
        files.insert(
            "parts/p/part.json".into(),
            text(&PartFile::new(order).to_json()),
        );
        if g.next_u64().is_multiple_of(2) {
            let p = json!({"format": 1, "kind": "ryucad.parameters",
                           "parameters": {"w": format!("{} mm", decimal(&mut g))}});
            files.insert("parts/p/parameters.json".into(), text(&p));
        }
        let part = Id::parse("p", "part").unwrap();
        s.str(&ryupdm::content::hash(&files, &part).unwrap());
    }
    // An attestation's canonical bytes and its signature under the test
    // key: Ed25519 is deterministic, so the tag message is the same
    // everywhere; and the verdicts on an approved, an unapproved, a
    // forged and an unknown key's message.
    {
        use ryupdm::attest::*;
        let mut g = Lcg::new(0x6174_7465);
        let hex40 = |g: &mut Lcg| {
            format!(
                "{:016x}{:016x}{:08x}",
                g.next_u64(),
                g.next_u64(),
                g.next_u64() as u32
            )
        };
        let rules = vec![ryupdm::approvals::Rule {
            priority: vec![],
            parts: vec!["*".into()],
            count: 1,
            from: vec!["alice".into(), "bob".into()],
        }];
        let commit = hex40(&mut g);
        let a = Attestation {
            approvals: vec![Approval {
                at: "2026-11-02T09:14:03Z".into(),
                commit: commit.clone(),
                github: User {
                    id: 1234567,
                    login: "alice".into(),
                },
                review: 2154874321,
                via: vec![],
                by_self: false,
            }],
            commit: commit.clone(),
            label: "B".into(),
            missing: vec![],
            outcome: Outcome::Approved,
            part: Id::parse("bracket", "part").unwrap(),
            project: ryucad::doc::id::ProjectId::parse("0123456789abcdef0123456789abcdef").unwrap(),
            proposed_by: User {
                id: 7654321,
                login: "dstonely".into(),
            },
            pull: Some(Pull {
                number: 42,
                repo: "acme/widgets".into(),
            }),
            record: format!("{}{}", hex40(&mut g), &hex40(&mut g)[..24]),
            record_kind: ryupdm::attest::RecordKind::Release,
            rules: rules.clone(),
            rules_at: hex40(&mut g),
            signed_at: "2026-11-02T09:20:11Z".into(),
        };
        s.str(&a.canonical());
        let signed = sign(&a, &TEST_SEED);
        s.str(&signed);
        let keys = std::collections::BTreeMap::from([(test_key_id(), public_key(&TEST_SEED))]);
        let expect = Expect {
            project: &a.project,
            part: &a.part,
            label: &a.label,
            kind: a.record_kind,
            commit: &a.commit,
            record: &a.record,
            rules: &rules,
            rules_at: &a.rules_at,
            keys: &keys,
            revoked: &Default::default(),
            allow_self: false,
        };
        let mut u = a.clone();
        u.outcome = Outcome::Unapproved;
        u.approvals.clear();
        u.missing = vec![ryupdm::approvals::Unmet {
            rule: rules[0].clone(),
            needed: 1,
        }];
        for m in [
            signed.clone(),
            sign(&u, &TEST_SEED),
            signed.replacen("\"alice\"", "\"bob\"", 1),
            sign(&a, &[8; 32]),
        ] {
            let v = verify_message(m.as_bytes(), &expect);
            let clause = match &v {
                Verdict::Invalid(c) => c.name(),
                _ => "",
            };
            s.str(&format!("{} {clause}", v.status()));
        }
    }
}

/// An attestation approved through a team (format 2): its canonical
/// bytes and signature under the test key, and the verdicts on it, on one
/// whose `via` names a team its rules don't, on it under a revoked key
/// (signed "years before": still revoked), and on a format 3 one.
fn pdm_teams_section(golden: &mut Golden) {
    use ryupdm::attest::*;
    let mut s = golden.section("pdm_teams");
    let rules = vec![ryupdm::approvals::Rule {
        priority: vec![],
        parts: vec!["*".into()],
        count: 2,
        from: vec!["@acme/quality".into(), "dave".into()],
    }];
    let approval = |login: &str, id: u64, via: &[&str]| Approval {
        at: "2026-11-12T09:14:03Z".into(),
        commit: "1".repeat(40),
        github: User {
            id,
            login: login.into(),
        },
        review: id * 10,
        via: via.iter().map(|t| (*t).to_owned()).collect(),
        by_self: false,
    };
    let a = Attestation {
        approvals: vec![
            approval("quinn", 11, &["@acme/quality"]),
            approval("dave", 12, &[]),
        ],
        commit: "2".repeat(40),
        label: "C".into(),
        missing: vec![],
        outcome: Outcome::Approved,
        part: Id::parse("bracket", "part").unwrap(),
        project: ryucad::doc::id::ProjectId::parse("0123456789abcdef0123456789abcdef").unwrap(),
        proposed_by: User {
            id: 7654321,
            login: "dstonely".into(),
        },
        pull: Some(Pull {
            number: 43,
            repo: "acme/widgets".into(),
        }),
        record: "3".repeat(64),
        record_kind: ryupdm::attest::RecordKind::Release,
        rules: rules.clone(),
        rules_at: "4".repeat(40),
        signed_at: "2026-11-12T09:20:11Z".into(),
    };
    s.str(&a.canonical());
    let signed = sign(&a, &TEST_SEED);
    s.str(&signed);
    let keys = std::collections::BTreeMap::from([(test_key_id(), public_key(&TEST_SEED))]);
    let none = std::collections::BTreeMap::new();
    let gone = std::collections::BTreeMap::from([(test_key_id(), "2026-11-10".to_owned())]);
    let verdict = |m: &str, revoked: &std::collections::BTreeMap<String, String>| {
        let v = verify_message(
            m.as_bytes(),
            &Expect {
                project: &a.project,
                part: &a.part,
                label: &a.label,
                kind: a.record_kind,
                commit: &a.commit,
                record: &a.record,
                rules: &rules,
                rules_at: &a.rules_at,
                keys: &keys,
                revoked,
                allow_self: false,
            },
        );
        match &v {
            Verdict::Invalid(c) => format!("invalid {}", c.name()),
            Verdict::Revoked { key, revoked } => format!("revoked {key} {revoked}"),
            Verdict::Unknown { key, format } => format!("unknown {key} {format}"),
            other => other.status().to_owned(),
        }
    };
    let mut other = a.clone();
    other.approvals[0].via = vec!["@acme/other".into()];
    let mut old = a.clone();
    old.signed_at = "2020-01-01T00:00:00Z".into();
    let mut v3 = ryucad::doc::canonical::parse(&a.canonical()).unwrap();
    // A format newer than this build reads (3 is an ECO's since ryuplm
    // 4.B).
    v3["format"] = serde_json::json!(4);
    let text3 = ryucad::doc::canonical::to_string(&v3);
    let mut signed3 = DOMAIN.to_vec();
    signed3.extend_from_slice(text3.as_bytes());
    let newer = message_of(&text3, &test_key_id(), &raw_sign(&TEST_SEED, &signed3));
    for (m, revoked) in [
        (signed.clone(), &none),
        (sign(&other, &TEST_SEED), &none),
        (sign(&old, &TEST_SEED), &gone),
        (newer, &none),
    ] {
        s.str(&verdict(&m, revoked));
    }
}

/// A tag message of canonical `text` and a signature, as [`message`]
/// writes one, for a format this build doesn't model.
fn message_of(text: &str, key: &str, ed25519: &[u8; 64]) -> String {
    use ryupdm::attest::{BEGIN, END, hex};
    format!(
        "{text}{BEGIN}\n{{\"ed25519\":\"{}\",\"key\":\"{key}\"}}\n{END}\n",
        hex(ed25519)
    )
}

/// BOMs of seeded projects of parts and assemblies (indented and flat, as
/// JSON and CSV) and where-used of each part: the same bytes everywhere,
/// since the service compares what any platform wrote.
fn boms_section(golden: &mut Golden) {
    use ryucad::doc::assembly::Rev;
    use ryucad::doc::project::Project;
    use ryupdm::bom;
    use ryupdm::structure::{Cache, Reader};
    let mut s = golden.section("boms");
    let text = |v: &serde_json::Value| ryucad::doc::canonical::to_string(v);
    let mut g = Lcg::new(0x626f_6d30);
    for _ in 0..64 {
        let bytes: Vec<u8> = (0..64).map(|_| g.next_u64() as u8).collect();
        let st = ryucad_doc::doc::fixtures::structure(&bytes);
        let project = Project::load_from(std::path::Path::new(""), &st.files).unwrap();
        let config = ryupdm::config::Config::read(&st.files).unwrap();
        let mut cache = Cache::new();
        let mut r = Reader::new(&st.files, &project, None, None, &mut cache);
        let states = std::collections::BTreeMap::new();
        for part in project.parts.keys() {
            let row = bom::tree(&mut r, part, &Rev::Working, None).unwrap();
            let rows = bom::flat(&row, &config);
            s.str(&text(&bom::row_json(&row, &states)));
            s.str(&bom::csv_tree(&row, &config));
            s.str(&bom::csv_flat(&rows, &config));
            let q = ryupdm::where_used::Query {
                part: part.clone(),
                project: None,
                rev: None,
                direct: false,
            };
            s.str(&text(&ryupdm::where_used::where_used(&mut r, &q, &config)));
        }
    }
}

/// A project of parts and assemblies: a pair of bolts, placed twice in a
/// frame, one turned, with a plate.
fn assembled() -> (tempfile::TempDir, ryucad::session::Session) {
    use serde_json::json;
    let dir = tempfile::tempdir().unwrap();
    ryucad::server::init(dir.path(), None).unwrap();
    let mut s = ryucad::session::Session::open(dir.path()).unwrap();
    let call = |s: &mut ryucad::session::Session, m: &str, p: serde_json::Value| {
        ryucad::server::handle(s, ryucad::proto::Request::from_rpc(m, Some(p)).unwrap())
            .unwrap_or_else(|e| panic!("{m}: {e}"))
    };
    call(&mut s, "part.create", json!({"part": "bolt"}));
    call(
        &mut s,
        "feature.add",
        json!({"part": "bolt", "type": "cylinder", "id": "shank",
               "params": {"radius": "3.1 mm", "height": "17.3 mm"}}),
    );
    call(
        &mut s,
        "feature.add",
        json!({"part": "bolt", "type": "cylinder", "id": "head", "operation": "join",
               "params": {"radius": "5.2 mm", "height": "4.1 mm"},
               "placement": {"origin": [0, 0, "17.3 mm"]}}),
    );
    call(&mut s, "part.create", json!({"part": "plate"}));
    call(
        &mut s,
        "feature.add",
        json!({"part": "plate", "type": "box", "id": "slab",
               "params": {"x": "61.7 mm", "y": "33.1 mm", "z": "6.3 mm"}}),
    );
    for (a, _) in [("pair", 0), ("frame", 1)] {
        call(
            &mut s,
            "part.create",
            json!({"part": a, "kind": "assembly"}),
        );
    }
    for (id, x) in [("left", "-7.9 mm"), ("right", "7.9 mm")] {
        call(
            &mut s,
            "feature.add",
            json!({"part": "pair", "type": "instance", "id": id, "of": "bolt",
                   "placement": {"origin": [x, 0, 0]}}),
        );
    }
    call(
        &mut s,
        "feature.add",
        json!({"part": "frame", "type": "instance", "id": "base", "of": "plate", "fixed": true}),
    );
    for (id, x) in [("p1", "15.4 mm"), ("p2", "46.3 mm")] {
        call(
            &mut s,
            "feature.add",
            json!({"part": "frame", "type": "instance", "id": id, "of": "pair",
                   "placement": {"origin": [x, "16.55 mm", "6.3 mm"]}}),
        );
    }
    call(
        &mut s,
        "assembly.move",
        json!({"part": "frame", "instance": "p2", "axis": [0, 0, 1], "angle": "37.3 deg"}),
    );
    (dir, s)
}

/// Every occurrence of the frame: its path, part, solids' bodies and the
/// bits of its pose; the model's and each part's rebuild hashes; and the
/// pixels of a render of the frame.
fn assemblies_section(golden: &mut Golden) {
    use ryucad::doc::assembly::Rev;
    let mut s = golden.section("assemblies");
    let (dir, mut session) = assembled();
    let frame = Id::parse("frame", "part").unwrap();
    let model = session.model(&frame, &Rev::Working).unwrap();
    assert_eq!(model.occurrences.len(), 5);
    for o in &model.occurrences {
        s.str(&ryucad::assembly::path_text(&o.path));
        s.str(o.part.as_str());
        for sd in &o.solids {
            s.str(sd.founder.as_str());
            s.str(&sd.built.hash);
        }
        let p = ryucad::assembly::rigid_pose(&o.pose);
        for x in p.origin_m.iter().chain(&p.z).chain(&p.x) {
            s.str(&format!("{:016x}", x.to_bits()));
        }
    }
    s.str(&model.hash);
    for part in ["bolt", "plate", "pair", "frame"] {
        let id = Id::parse(part, "part").unwrap();
        s.str(&session.rebuilt(&id).unwrap().hash);
    }
    let params = serde_json::json!({"part": "frame", "width": 320, "height": 240});
    let req = ryucad::proto::Request::from_rpc("render", Some(params)).unwrap();
    let a = ryucad::server::handle_safely(&mut Some(session), None, None, dir.path(), req).unwrap();
    let png = a.binary.unwrap();
    let mut r = png::Decoder::new(std::io::Cursor::new(png))
        .read_info()
        .unwrap();
    let mut buf = vec![0; r.output_buffer_size().unwrap()];
    let info = r.next_frame(&mut buf).unwrap();
    s.str(&format!("{:x}", md(&buf[..info.buffer_size()])));
}

/// Measurement over the assembled frame: the mass properties of a bolt,
/// the plate and the whole frame in steel and brass, the frame's
/// clearances, and the distance and angle between two occurrences, each
/// answer whole on one thread and on four.
fn measure_section(golden: &mut Golden) {
    use serde_json::json;
    let mut s = golden.section("measure");
    let call = |s: &mut ryucad::session::Session, m: &str, p: serde_json::Value| {
        ryucad::server::handle(s, ryucad::proto::Request::from_rpc(m, Some(p)).unwrap())
            .unwrap_or_else(|e| panic!("{m}: {e}"))
    };
    let (_dir, mut session) = assembled();
    call(
        &mut session,
        "materials.set",
        json!({"name": "steel", "density": "7850 kg/m^3", "default": true}),
    );
    call(
        &mut session,
        "materials.set",
        json!({"name": "brass", "density": "8.5 g/cm^3"}),
    );
    std::fs::write(
        session.root().join("parts/bolt/properties.json"),
        ryucad::doc::canonical::to_string(
            &json!({"format": 1, "kind": "ryupdm.properties", "material": "brass"}),
        ),
    )
    .unwrap();
    let mut answers = Vec::new();
    for threads in [1, 4] {
        let pool = rayon::ThreadPoolBuilder::new()
            .num_threads(threads)
            .build()
            .unwrap();
        let mut fresh = ryucad::session::Session::open(session.root()).unwrap();
        let got = pool.install(|| {
            let mut out = Vec::new();
            for of in ["bolt", "plate", "frame", "frame/p2"] {
                out.push(call(&mut fresh, "mass", json!({"of": of})));
            }
            out.push(call(
                &mut fresh,
                "clearance",
                json!({"part": "frame", "below": "50 mm"}),
            ));
            out.push(call(
                &mut fresh,
                "measure",
                json!({"entities": ["frame/p1/left", "frame/p2/right"]}),
            ));
            out.push(call(
                &mut fresh,
                "measure",
                json!({"entities": ["bolt/shank"]}),
            ));
            out
        });
        answers.push(got);
    }
    assert_eq!(answers[0], answers[1], "one thread and four");
    assert!(answers[0][2]["mass"]["kg"].as_f64().unwrap() > 0.0);
    for v in &answers[0] {
        let mut v = v.clone();
        v.as_object_mut().unwrap().remove("revision");
        s.str(&ryucad::doc::canonical::to_string(&v));
    }
}

/// [`assembled`]'s frame, with one more bolt sunk into the plate and
/// leaning into the first pair, and the interference report on one
/// thread and on four: every pair's paths, the bits of its volume and
/// box, and the faces it touches; the pairs that touch or can't be
/// checked.
fn interference_section(golden: &mut Golden) {
    use serde_json::json;
    let mut s = golden.section("interference");
    let (_dir, mut session) = assembled();
    let req = ryucad::proto::Request::from_rpc(
        "feature.add",
        Some(
            json!({"part": "frame", "type": "instance", "id": "sunk", "of": "bolt",
                    "placement": {"origin": ["11.3 mm", "13.7 mm", "2.9 mm"],
                                  "z": [0.21, -0.13, 1], "x": [1, 0, 0]}}),
        ),
    )
    .unwrap();
    ryucad::server::handle(&mut session, req).unwrap();
    let mut reports = Vec::new();
    for threads in [1, 4] {
        let pool = rayon::ThreadPoolBuilder::new()
            .num_threads(threads)
            .build()
            .unwrap();
        let mut fresh = ryucad::session::Session::open(session.root()).unwrap();
        let v = pool.install(|| ryucad::interference::run(&mut fresh, "frame", &[], None).unwrap());
        reports.push(v);
    }
    assert_eq!(reports[0], reports[1], "one thread and four");
    let v = &reports[0];
    let found = v["interferences"].as_array().unwrap();
    assert!(found.len() >= 2, "{v}");
    for i in found {
        s.str(i["a"].as_str().unwrap());
        s.str(i["b"].as_str().unwrap());
        s.str(&format!(
            "{:016x}",
            i["volume_m3"].as_f64().unwrap().to_bits()
        ));
        for k in ["min_m", "max_m"] {
            for x in i["box"][k].as_array().unwrap() {
                s.str(&format!("{:016x}", x.as_f64().unwrap().to_bits()));
            }
        }
        for side in ["a", "b"] {
            for f in i["faces"][side].as_array().unwrap() {
                s.str(f.as_str().unwrap());
            }
        }
    }
    for k in ["touching", "unchecked"] {
        s.str(&v[k].to_string());
    }
    s.str(&v["pairs"].to_string());
}

/// [`assembled`]'s frame (a pair of bolts placed twice, one turned),
/// [`blended`]'s part and [`swept`]'s, each exported as AP242 in
/// millimetres and AP214 in meters, on one thread and on four: the files'
/// digests.
fn exports_section(golden: &mut Golden) {
    type Fixture = fn() -> (tempfile::TempDir, ryucad::session::Session);
    let mut s = golden.section("exports");
    let fixtures: [(Fixture, &str); 3] = [(assembled, "frame"), (blended, "bl"), (swept, "sw")];
    for (make, part) in fixtures {
        let (_dir, mut session) = make();
        for (schema, unit) in [("ap242", "mm"), ("ap214", "m")] {
            let mut files = Vec::new();
            for threads in [1, 4] {
                let pool = rayon::ThreadPoolBuilder::new()
                    .num_threads(threads)
                    .build()
                    .unwrap();
                let params = serde_json::json!({"part": part, "schema": schema, "unit": unit,
                                                "time_stamp": "2026-10-27T00:00:00",
                                                "file_name": format!("{part}.step")});
                let req = ryucad::proto::Request::from_rpc("export", Some(params)).unwrap();
                let a = pool
                    .install(|| ryucad::server::answer_live(&mut session, None, None, req))
                    .unwrap_or_else(|e| panic!("{part} {schema}: {e}"));
                files.push(a.binary.unwrap());
            }
            assert_eq!(files[0], files[1], "{part} {schema}: one thread and four");
            s.str(&format!(
                "{:x}",
                md(ryukei_testkit::unversioned(std::str::from_utf8(&files[0]).unwrap()).as_bytes())
            ));
        }
    }
}

/// The frame of [`assembled`] (a plate and a pair of bolts placed twice,
/// the pair a subassembly) with its first pair repeated by an instance
/// pattern.
fn patterned() -> (tempfile::TempDir, ryucad::session::Session) {
    let (dir, mut s) = assembled();
    let req = ryucad::proto::Request::from_rpc(
        "feature.add",
        Some(
            serde_json::json!({"part": "frame", "type": "instance_pattern", "id": "row",
                                "form": "linear", "instances": ["p1"], "direction": "y",
                                "spacing": "41.3 mm", "count": 2}),
        ),
    )
    .unwrap();
    ryucad::server::handle(&mut s, req).unwrap();
    (dir, s)
}

/// A project of one part imported from a file OCCT wrote: a spline
/// revolved, which USD writes as a NURBS.
fn imported() -> (tempfile::TempDir, ryucad::session::Session) {
    let dir = tempfile::tempdir().unwrap();
    ryucad::server::init(dir.path(), None).unwrap();
    let mut s = ryucad::session::Session::open(dir.path()).unwrap();
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../ryustep/tests/data/occt/spline_revolve.stp");
    let req = ryucad::proto::Request::from_rpc(
        "import",
        Some(serde_json::json!({"solid": true, "path": path})),
    )
    .unwrap();
    ryucad::server::handle(&mut s, req).unwrap();
    (dir, s)
}

/// Every format but STEP (whose bytes `exports` pins) of an assembly with
/// a subassembly and an instance pattern, a blended part, a swept part
/// and an imported one: binary and ASCII STL, 3MF, usda, usdc and usdz,
/// each project built and exported on one thread and on four. The
/// version the files name is fixed (`export_stamped`), so a release's
/// stamp moves nothing; the chord is coarse so a debug build is quick.
fn formats_section(golden: &mut Golden) {
    type Fixture = fn() -> (tempfile::TempDir, ryucad::session::Session);
    let mut s = golden.section("formats");
    let fixtures: [(Fixture, &str); 4] = [
        (patterned, "frame"),
        (blended, "bl"),
        (swept, "sw"),
        // The import names its one part.
        (imported, ""),
    ];
    let asks: [(&str, bool); 6] = [
        ("stl", false),
        ("stl", true),
        ("3mf", false),
        ("usda", false),
        ("usdc", false),
        ("usdz", false),
    ];
    for (make, part) in fixtures {
        let mut runs = Vec::new();
        for threads in [1, 4] {
            let pool = rayon::ThreadPoolBuilder::new()
                .num_threads(threads)
                .build()
                .unwrap();
            let (_dir, mut session) = pool.install(make);
            let part = match part {
                "" => session.project().parts.keys().next().unwrap().to_string(),
                p => p.to_owned(),
            };
            let mut files = Vec::new();
            for (format, ascii) in asks {
                let ask = ryucad::export::Ask {
                    part: part.clone(),
                    format: Some(format.into()),
                    time_stamp: Some("2026-10-30T00:00:00".into()),
                    chord: Some("0.05 mm".into()),
                    angle: Some("20 deg".into()),
                    ascii,
                    ..Default::default()
                };
                let meshes_only = ryucad::export::Ask {
                    brep: Some(false),
                    ..ask.clone()
                };
                match pool.install(|| ryucad::export::export_stamped(&mut session, ask, "0.0.0")) {
                    Ok(a) => files.push(a.binary.unwrap()),
                    // A face a BrepArray can't describe (none now: the
                    // blended part's rolled corner and the swept arch until
                    // #247, OCCT's spline revolution until #470): the
                    // refusal as it stands, and the stage with meshes alone.
                    Err(e) if e.code == ryucad::error::Code::ExportUnrepresentable => {
                        files.push(format!("{e}").into_bytes());
                        let a = pool
                            .install(|| {
                                ryucad::export::export_stamped(&mut session, meshes_only, "0.0.0")
                            })
                            .unwrap_or_else(|e| panic!("{part} {format} meshes: {e}"));
                        files.push(a.binary.unwrap());
                    }
                    Err(e) => panic!("{part} {format}: {e}"),
                }
            }
            runs.push(files);
        }
        assert!(runs[0] == runs[1], "{part:?}: one thread and four");
        for f in &runs[0] {
            s.str(&format!("{:x}", md(f)));
        }
    }
}

/// Files OCCT wrote (ryustep's `tests/data/occt`), each imported into one
/// project: every import feature's body, names and all, and where the
/// assembly file's assembly places its parts, built on one thread and on
/// four.
fn imports_section(golden: &mut Golden) {
    use ryucad::doc::assembly::Rev;
    let mut s = golden.section("imports");
    let files = [
        "box_ap214.stp",
        "cylinder.stp",
        "torus.stp",
        "plate_hole.stp",
        "nurbs_cylinder.stp",
        "spline_revolve.stp",
        "assembly.stp",
    ];
    let mut runs = Vec::new();
    for threads in [1, 4] {
        let pool = rayon::ThreadPoolBuilder::new()
            .num_threads(threads)
            .build()
            .unwrap();
        let dir = tempfile::tempdir().unwrap();
        ryucad::server::init(dir.path(), None).unwrap();
        let mut session = ryucad::session::Session::open(dir.path()).unwrap();
        let mut out = Vec::new();
        for f in files {
            let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../ryustep/tests/data/occt")
                .join(f);
            let params = serde_json::json!({"solid": true, "path": path});
            let req = ryucad::proto::Request::from_rpc("import", Some(params)).unwrap();
            pool.install(|| ryucad::server::handle(&mut session, req))
                .unwrap_or_else(|e| panic!("{f}: {e}"));
        }
        let parts: Vec<Id> = session.project().parts.keys().cloned().collect();
        for part in &parts {
            let r = pool.install(|| session.rebuilt(part).unwrap().clone());
            assert_eq!(r.failed(), 0, "{part}: {:?}", r.features);
            out.push(part.to_string());
            for (id, o) in &r.features {
                out.push(id.to_string());
                for (solid, b) in o.as_ref().unwrap().solids() {
                    out.push(solid.to_string());
                    out.push(b.body.dump());
                }
            }
            let model = session.model(part, &Rev::Working).unwrap();
            for o in &model.occurrences {
                out.push(ryucad::assembly::path_text(&o.path));
                let p = ryucad::assembly::rigid_pose(&o.pose);
                for x in p.origin_m.iter().chain(&p.z).chain(&p.x) {
                    out.push(format!("{:016x}", x.to_bits()));
                }
            }
        }
        runs.push(out);
    }
    assert_eq!(runs[0], runs[1], "one thread and four");
    for x in &runs[0] {
        s.str(x);
    }
}

/// Files OCCT wrote and the committed corpus's smallest NIST body, each
/// imported as a reference (design 364): every reference's body hash,
/// counts, its report's counts, its faces' names; its STEP export (the
/// file's own representation passed through) and binary STL; `mass` of
/// the closed ones and `measure` of each. Built on one thread and on four.
/// The larger NIST bodies are left out: a debug build references them in
/// seconds each.
fn reference_imports_section(golden: &mut Golden) {
    let mut s = golden.section("reference_imports");
    let files = [
        "../ryustep/tests/data/occt/box_ap214.stp",
        "../ryustep/tests/data/occt/cylinder.stp",
        "../ryustep/tests/data/occt/torus.stp",
        "../ryustep/tests/data/occt/plate_hole.stp",
        "../ryustep/tests/data/occt/nurbs_cylinder.stp",
        "../ryustep/tests/data/occt/spline_revolve.stp",
        "../ryustep/tests/corpus/nist_ctc_01_asme1_rd.stp",
    ];
    let mut runs = Vec::new();
    for threads in [1, 4] {
        let pool = rayon::ThreadPoolBuilder::new()
            .num_threads(threads)
            .build()
            .unwrap();
        let dir = tempfile::tempdir().unwrap();
        ryucad::server::init(dir.path(), None).unwrap();
        let mut session = ryucad::session::Session::open(dir.path()).unwrap();
        let call = |session: &mut ryucad::session::Session, m: &str, p: serde_json::Value| {
            let req = ryucad::proto::Request::from_rpc(m, Some(p)).unwrap();
            pool.install(|| ryucad::server::handle(session, req))
        };
        call(
            &mut session,
            "materials.set",
            serde_json::json!({"name": "steel", "density": "7850 kg/m^3", "default": true}),
        )
        .unwrap();
        let mut out = Vec::new();
        for f in files {
            let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(f);
            call(&mut session, "import", serde_json::json!({"path": path}))
                .unwrap_or_else(|e| panic!("{f}: {e}"));
        }
        let parts: Vec<Id> = session.project().parts.keys().cloned().collect();
        for part in &parts {
            let r = pool.install(|| session.rebuilt(part).unwrap().clone());
            assert_eq!(r.failed(), 0, "{part}: {:?}", r.features);
            out.push(part.to_string());
            for (id, o) in &r.features {
                let o = o.as_ref().unwrap();
                out.push(id.to_string());
                if let ryucad::rebuild::Output::Solids(m) = o
                    && let Some(rep) = &m.report
                {
                    out.push(rep["reference"].to_string());
                }
                for (solid, b) in o.solids() {
                    assert!(b.reference, "{part}/{solid}");
                    out.push(solid.to_string());
                    out.push(b.hash.clone());
                    let c = b.body.counts();
                    out.push(format!("{} {} {}", c.faces, c.edges, c.vertices));
                    let mut names: Vec<String> = b
                        .body
                        .faces()
                        .map(|f| b.body.face(f).unwrap().name.to_string())
                        .collect();
                    names.sort();
                    out.push(format!("{:x}", md(names.join(",").as_bytes())));
                    let of = format!("{part}/{solid}");
                    let v = call(
                        &mut session,
                        "measure",
                        serde_json::json!({"entities": [of]}),
                    )
                    .unwrap();
                    out.push(v["area"].to_string());
                    match call(&mut session, "mass", serde_json::json!({"of": of})) {
                        Ok(v) => out.push(format!("{} {}", v["volume"], v["mass"])),
                        Err(e) => out.push(format!("{:?} {}", e.code, e.details["reason"])),
                    }
                }
            }
            for format in ["step", "stl"] {
                let ask = ryucad::export::Ask {
                    part: part.to_string(),
                    format: Some(format.into()),
                    time_stamp: Some("2026-11-06T00:00:00".into()),
                    chord: (format == "stl").then(|| "0.05 mm".into()),
                    angle: (format == "stl").then(|| "20 deg".into()),
                    ..Default::default()
                };
                let a = pool
                    .install(|| ryucad::export::export_stamped(&mut session, ask, "0.0.0"))
                    .unwrap_or_else(|e| panic!("{part} {format}: {e}"));
                out.push(format!("{:x}", md(&stamp_free(format, a.binary.unwrap()))));
            }
        }
        runs.push(out);
    }
    assert_eq!(runs[0], runs[1], "one thread and four");
    for x in &runs[0] {
        s.str(x);
    }
}

/// Interference over references, judged on meshes: an assembly placing a
/// reference of OCCT's box twice overlapping, once touching a healed copy
/// and once apart: every verdict, one thread and four alike.
fn reference_interference_section(golden: &mut Golden) {
    use serde_json::json;
    let mut s = golden.section("reference_interference");
    let file = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../ryustep/tests/data/occt/box_ap214.stp");
    let mut runs = Vec::new();
    for threads in [1, 4] {
        let pool = rayon::ThreadPoolBuilder::new()
            .num_threads(threads)
            .build()
            .unwrap();
        let dir = tempfile::tempdir().unwrap();
        ryucad::server::init(dir.path(), None).unwrap();
        let mut session = ryucad::session::Session::open(dir.path()).unwrap();
        let call = |session: &mut ryucad::session::Session, m: &str, p: serde_json::Value| {
            let req = ryucad::proto::Request::from_rpc(m, Some(p)).unwrap();
            pool.install(|| ryucad::server::handle(session, req))
        };
        call(&mut session, "import", json!({"path": file, "part": "r"})).unwrap();
        call(
            &mut session,
            "import",
            json!({"path": file, "part": "h", "solid": true}),
        )
        .unwrap();
        // The box's length along x, so the places don't depend on the file.
        let v = call(&mut session, "inspect", json!({"part": "r"})).unwrap();
        let b = &v["bodies"][0]["bounds"];
        let len = 1000.0 * (b["max"][0].as_f64().unwrap() - b["min"][0].as_f64().unwrap());
        call(
            &mut session,
            "part.create",
            json!({"part": "rig", "kind": "assembly"}),
        )
        .unwrap();
        // `a` and `b` overlap by half; `c` (healed) touches `b`; `d` apart.
        for (id, of, x) in [
            ("a", "r", 0.0),
            ("b", "r", len / 2.0),
            ("c", "h", 1.5 * len),
            ("d", "r", 10.0 * len),
        ] {
            call(
                &mut session,
                "feature.add",
                json!({"part": "rig", "type": "instance", "id": id, "of": of, "fixed": true,
                       "placement": {"origin": [format!("{x} mm"), "0 mm", "0 mm"]}}),
            )
            .unwrap();
        }
        let v = call(&mut session, "interference", json!({"part": "rig"})).unwrap();
        runs.push(v.to_string());
    }
    assert_eq!(runs[0], runs[1], "one thread and four");
    s.str(&runs[0]);
}

/// OCCT's nested assembly flattened as references: the part's features
/// (IDs, products, places), each body's hash and counts, and its STEP and
/// STL exports' bytes, one thread and four alike. Each body is its file
/// body healed once under its shape key, its names derived again under
/// its feature's key (the names ryucad 0.9 gave), and its STL is that
/// body's mesh moved where its place puts it, the block's two copies from
/// one mesh (#813, plan 33.C): the body hashes (entities ordered and
/// sensed as the shape key's ties set) and the STL bytes moved then, the
/// names, STEP bytes and counts didn't.
fn flatten_section(golden: &mut Golden) {
    use serde_json::json;
    let mut s = golden.section("flatten");
    let file = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../ryustep/tests/data/occt/assembly.stp");
    let mut runs = Vec::new();
    for threads in [1, 4] {
        let pool = rayon::ThreadPoolBuilder::new()
            .num_threads(threads)
            .build()
            .unwrap();
        let dir = tempfile::tempdir().unwrap();
        ryucad::server::init(dir.path(), None).unwrap();
        let mut session = ryucad::session::Session::open(dir.path()).unwrap();
        let req = ryucad::proto::Request::from_rpc(
            "import",
            Some(json!({"path": file, "flatten": true, "part": "board"})),
        )
        .unwrap();
        pool.install(|| ryucad::server::handle(&mut session, req))
            .unwrap();
        let mut out = Vec::new();
        let part = Id::parse("board", "part").unwrap();
        let text = std::fs::read_to_string(dir.path().join("parts/board/part.json")).unwrap();
        out.push(text);
        let r = pool.install(|| session.rebuilt(&part).unwrap().clone());
        assert_eq!(r.failed(), 0, "{:?}", r.features);
        for (id, o) in &r.features {
            let f =
                std::fs::read_to_string(dir.path().join(format!("parts/board/features/{id}.json")))
                    .unwrap();
            out.push(f);
            for (solid, b) in o.as_ref().unwrap().solids() {
                assert!(b.reference, "{solid}");
                out.push(solid.to_string());
                out.push(b.hash.clone());
                let c = b.body.counts();
                out.push(format!("{} {} {}", c.faces, c.edges, c.vertices));
            }
        }
        for format in ["step", "stl"] {
            let ask = ryucad::export::Ask {
                part: "board".into(),
                format: Some(format.into()),
                time_stamp: Some("2026-11-09T00:00:00".into()),
                chord: (format == "stl").then(|| "0.05 mm".into()),
                angle: (format == "stl").then(|| "20 deg".into()),
                ..Default::default()
            };
            let a = pool
                .install(|| ryucad::export::export_stamped(&mut session, ask, "0.0.0"))
                .unwrap_or_else(|e| panic!("{format}: {e}"));
            out.push(format!("{:x}", md(&stamp_free(format, a.binary.unwrap()))));
        }
        runs.push(out);
    }
    assert_eq!(runs[0], runs[1], "one thread and four");
    for x in &runs[0] {
        s.str(x);
    }
}

/// The planar face of `part`'s solid `solid` whose outward normal is `n`.
fn face_along(s: &mut ryucad::session::Session, part: &str, solid: &str, n: [f64; 3]) -> String {
    let req = ryucad::proto::Request::from_rpc(
        "inspect",
        Some(serde_json::json!({"part": part, "feature": solid})),
    )
    .unwrap();
    let v = ryucad::server::handle(s, req).unwrap();
    v["bodies"][0]["faces"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| {
            let z = &f["surface"]["frame"]["z"];
            let sign = if f["reversed"] == true { -1.0 } else { 1.0 };
            f["surface"]["type"] == "plane"
                && (0..3).all(|k| (z[k].as_f64().unwrap() * sign - n[k]).abs() < 1e-12)
        })
        .map(|f| f["name"].as_str().unwrap().to_owned())
        .expect("a face along n")
}

/// An assembly of mates, built through the protocol, each write keeping
/// it current: a plate fixed, a bolt on a revolute through its top driven
/// to 25°, three copies of it round the plate's z, a cap fastened up the
/// second copy, and a block on a planar mate on the plate's top.
fn mated() -> (tempfile::TempDir, ryucad::session::Session) {
    use serde_json::json;
    let dir = tempfile::tempdir().unwrap();
    ryucad::server::init(dir.path(), None).unwrap();
    let mut s = ryucad::session::Session::open(dir.path()).unwrap();
    let call = |s: &mut ryucad::session::Session, m: &str, p: serde_json::Value| {
        ryucad::server::handle(s, ryucad::proto::Request::from_rpc(m, Some(p)).unwrap())
            .unwrap_or_else(|e| panic!("{m}: {e}"))
    };
    for (part, ty, id, params) in [
        (
            "plate",
            "box",
            "slab",
            json!({"x": "93.1 mm", "y": "51.7 mm", "z": "6.3 mm"}),
        ),
        (
            "bolt",
            "cylinder",
            "shank",
            json!({"radius": "3.1 mm", "height": "17.3 mm"}),
        ),
        (
            "block",
            "box",
            "cube",
            json!({"x": "9.7 mm", "y": "11.3 mm", "z": "7.1 mm"}),
        ),
    ] {
        call(&mut s, "part.create", json!({"part": part}));
        call(
            &mut s,
            "feature.add",
            json!({"part": part, "type": ty, "id": id, "params": params}),
        );
    }
    call(
        &mut s,
        "part.create",
        json!({"part": "frame", "kind": "assembly"}),
    );
    for (id, of, at, fixed) in [
        ("base", "plate", ["0 mm", "0 mm", "0 mm"], true),
        ("pin", "bolt", ["53.3 mm", "-7.1 mm", "11.9 mm"], false),
        ("cap", "bolt", ["0 mm", "0 mm", "71.3 mm"], false),
        ("slide", "block", ["-11.3 mm", "4.4 mm", "23.1 mm"], false),
    ] {
        call(
            &mut s,
            "feature.add",
            json!({"part": "frame", "type": "instance", "id": id, "of": of, "fixed": fixed,
                   "placement": {"origin": at}}),
        );
    }
    let top = face_along(&mut s, "plate", "slab", [0.0, 0.0, 1.0]);
    let foot = face_along(&mut s, "bolt", "shank", [0.0, 0.0, -1.0]);
    let under = face_along(&mut s, "block", "cube", [0.0, 0.0, -1.0]);
    let add = |s: &mut ryucad::session::Session, f: serde_json::Value| {
        let mut f = f;
        f["part"] = json!("frame");
        call(s, "feature.add", f);
    };
    add(
        &mut s,
        json!({"type": "mate", "id": "m1", "form": "revolute", "angle": "25 deg",
               "a": format!("frame/base/slab/{top}"),
               "a_offset": {"origin": ["21.7 mm", "13.1 mm", "0 mm"]},
               "b": format!("frame/pin/shank/{foot}"), "b_offset": {"flip": true}}),
    );
    add(
        &mut s,
        json!({"type": "instance_pattern", "id": "ring", "instances": ["pin"], "axis": "z",
               "count": 4, "angle": "360 deg"}),
    );
    add(
        &mut s,
        json!({"type": "mate", "id": "m2", "form": "fastened", "a": "frame/ring:2/pin",
               "a_offset": {"origin": ["0 mm", "0 mm", "23.9 mm"], "rotate": "15 deg"},
               "b": "frame/cap"}),
    );
    add(
        &mut s,
        json!({"type": "mate", "id": "m3", "form": "planar",
               "a": format!("frame/base/slab/{top}"), "b": format!("frame/slide/cube/{under}"),
               "b_offset": {"flip": true}}),
    );
    (dir, s)
}

/// Every occurrence of the mated assembly with its pose's bits, every
/// instance file as stored (solver state), the solve's report, and the
/// rebuild's hash.
fn mates_section(golden: &mut Golden) {
    use ryucad::doc::assembly::Rev;
    let mut s = golden.section("mates");
    let (dir, mut session) = mated();
    let frame = Id::parse("frame", "part").unwrap();
    let r = session.rebuilt(&frame).unwrap().clone();
    assert_eq!(r.failed(), 0, "{:?}", r.features);
    let solve = r.solve.as_ref().unwrap();
    assert!(solve.report.converged && !solve.stale());
    s.str(&solve.to_json().to_string());
    let model = session.model(&frame, &Rev::Working).unwrap();
    assert_eq!(model.occurrences.len(), 7);
    for o in &model.occurrences {
        s.str(&ryucad::assembly::path_text(&o.path));
        let p = ryucad::assembly::rigid_pose(&o.pose);
        for x in p.origin_m.iter().chain(&p.z).chain(&p.x) {
            s.str(&format!("{:016x}", x.to_bits()));
        }
    }
    for f in ["pin", "cap", "slide"] {
        let path = dir.path().join(format!("parts/frame/features/{f}.json"));
        s.str(&std::fs::read_to_string(path).unwrap());
    }
    s.str(&model.hash);
    s.str(&r.hash);
}

/// The mated assembly with its planar block made a slider along the
/// plate's x, and its cap stood on its side by a quarter turn about y
/// then 15° about z (ryucad 43.A): the solve's report, every occurrence's
/// pose bits, the two mates' files as stored, and the hashes.
fn mate_frames_section(golden: &mut Golden) {
    use ryucad::doc::assembly::Rev;
    use serde_json::json;
    let mut s = golden.section("mate_frames");
    let (dir, mut session) = mated();
    let call = |s: &mut ryucad::session::Session, m: &str, p: serde_json::Value| {
        ryucad::server::handle(s, ryucad::proto::Request::from_rpc(m, Some(p)).unwrap())
            .unwrap_or_else(|e| panic!("{m}: {e}"))
    };
    call(
        &mut session,
        "feature.edit",
        json!({"part": "frame", "id": "m3", "form": "slider", "axis": "x",
               "distance": "7.5 mm"}),
    );
    call(
        &mut session,
        "feature.edit",
        json!({"part": "frame", "id": "m2",
               "a_offset": {"origin": ["0 mm", "0 mm", "23.9 mm"],
                            "rotate": [{"about": "y", "angle": "90 deg"},
                                       {"about": "z", "angle": "15 deg"}]}}),
    );
    let frame = Id::parse("frame", "part").unwrap();
    let r = session.rebuilt(&frame).unwrap().clone();
    assert_eq!(r.failed(), 0, "{:?}", r.features);
    let solve = r.solve.as_ref().unwrap();
    assert!(solve.report.converged);
    s.str(&solve.to_json().to_string());
    let model = session.model(&frame, &Rev::Working).unwrap();
    for o in &model.occurrences {
        s.str(&ryucad::assembly::path_text(&o.path));
        let p = ryucad::assembly::rigid_pose(&o.pose);
        for x in p.origin_m.iter().chain(&p.z).chain(&p.x) {
            s.str(&format!("{:016x}", x.to_bits()));
        }
    }
    for f in ["m2", "m3"] {
        let path = dir.path().join(format!("parts/frame/features/{f}.json"));
        s.str(&std::fs::read_to_string(path).unwrap());
    }
    s.str(&model.hash);
    s.str(&r.hash);
}

/// The mated assembly with its hinge freed and stopped, -10° to 35°, then
/// turned 40°: settled at its stop. The solve's report, each mate's values
/// and stops, every occurrence's pose bits, the files as stored, and the
/// rebuild's hash.
fn limits_section(golden: &mut Golden) {
    use ryucad::doc::assembly::Rev;
    use serde_json::json;
    let mut s = golden.section("limits");
    let (dir, mut session) = mated();
    let call = |s: &mut ryucad::session::Session, m: &str, p: serde_json::Value| {
        ryucad::server::handle(s, ryucad::proto::Request::from_rpc(m, Some(p)).unwrap())
            .unwrap_or_else(|e| panic!("{m}: {e}"))
    };
    call(
        &mut session,
        "feature.edit",
        json!({"part": "frame", "id": "m1", "angle": "",
         "limits": {"angle": {"min": "-10 deg", "max": "35 deg"}}}),
    );
    call(
        &mut session,
        "assembly.move",
        json!({"part": "frame", "instance": "pin", "axis": [0, 0, 1], "angle": "40 deg"}),
    );
    let frame = Id::parse("frame", "part").unwrap();
    let r = session.rebuilt(&frame).unwrap().clone();
    assert_eq!(r.failed(), 0, "{:?}", r.features);
    let solve = r.solve.as_ref().unwrap();
    assert!(solve.report.converged && !solve.stale());
    s.str(&solve.to_json().to_string());
    s.str(&solve.values_json(ryucad::units::Unit::Mm).to_string());
    let model = session.model(&frame, &Rev::Working).unwrap();
    for o in &model.occurrences {
        s.str(&ryucad::assembly::path_text(&o.path));
        let p = ryucad::assembly::rigid_pose(&o.pose);
        for x in p.origin_m.iter().chain(&p.z).chain(&p.x) {
            s.str(&format!("{:016x}", x.to_bits()));
        }
    }
    for f in ["pin", "cap", "slide", "m1"] {
        let path = dir.path().join(format!("parts/frame/features/{f}.json"));
        s.str(&std::fs::read_to_string(path).unwrap());
    }
    s.str(&model.hash);
    s.str(&r.hash);
}

/// The battery tray of #547 (Task 8's `places::tests::tray`): part
/// `tray` with a 3 by 2 hole grid (one skipped) and a hole at a sketch's
/// free points, part `screw`, and assembly `pack` with `lid` of the tray
/// and three seeds.
fn tray_for_patterns() -> (tempfile::TempDir, ryucad::session::Session) {
    use serde_json::json;
    let must = |s: &mut ryucad::session::Session, m: &str, p: serde_json::Value| {
        ryucad::server::handle(s, ryucad::proto::Request::from_rpc(m, Some(p)).unwrap())
            .unwrap_or_else(|e| panic!("{m}: {e}"))
    };
    let dir = tempfile::tempdir().unwrap();
    ryucad::server::init(dir.path(), None).unwrap();
    let mut s = ryucad::session::Session::open(dir.path()).unwrap();
    let add = |s: &mut ryucad::session::Session, f: serde_json::Value| must(s, "feature.add", f);
    must(&mut s, "part.create", json!({"part": "tray"}));
    add(
        &mut s,
        json!({"part": "tray", "type": "box", "id": "plate",
                           "params": {"x": 60, "y": 40, "z": 5},
                           "placement": {"origin": [0, 0, -5]}}),
    );
    add(
        &mut s,
        json!({"part": "tray", "type": "sketch", "id": "seat", "plane": "xy"}),
    );
    must(
        &mut s,
        "sketch.edit",
        json!({"part": "tray", "sketch": "seat",
             "ops": [{"op": "add", "type": "point", "at": [10, 10]}]}),
    );
    add(
        &mut s,
        json!({"part": "tray", "type": "hole", "id": "h", "sketch": "seat",
                           "diameter": 3, "depth": "through_all"}),
    );
    add(
        &mut s,
        json!({"part": "tray", "type": "pattern", "id": "grid", "features": ["h"],
                           "direction": "x", "spacing": 20, "count": 3,
                           "direction2": "y", "spacing2": 20, "count2": 2, "skip": [[2, 1]]}),
    );
    add(
        &mut s,
        json!({"part": "tray", "type": "sketch", "id": "layout", "plane": "xy"}),
    );
    must(
        &mut s,
        "sketch.edit",
        json!({"part": "tray", "sketch": "layout", "ops": [
            {"op": "add", "id": "p1", "type": "point", "at": [5, 35]},
            {"op": "add", "id": "p2", "type": "point", "at": [25, 35]},
            {"op": "add", "id": "p3", "type": "point", "at": [2, 2]},
            {"op": "add", "id": "p4", "type": "point", "at": [8, 2]},
            {"op": "add", "id": "p5", "type": "point", "at": [45, 35]},
            {"op": "add", "type": "line", "start": "p3", "end": "p4"}]}),
    );
    add(
        &mut s,
        json!({"part": "tray", "type": "hole", "id": "row", "sketch": "layout",
                           "diameter": 3, "depth": "through_all"}),
    );
    must(&mut s, "part.create", json!({"part": "screw"}));
    add(
        &mut s,
        json!({"part": "screw", "type": "cylinder", "id": "shank",
                           "params": {"radius": 1.4, "height": 8}}),
    );
    must(
        &mut s,
        "part.create",
        json!({"part": "pack", "kind": "assembly"}),
    );
    for (i, of, at) in [
        ("lid", "tray", [100, 0, 0]),
        ("screw-0", "screw", [110, 10, 0]),
        ("bolt-0", "screw", [105, 35, 0]),
        ("pin-0", "screw", [105, 35, 0]),
    ] {
        add(
            &mut s,
            json!({"part": "pack", "type": "instance", "id": i, "of": of,
                               "placement": {"origin": at}}),
        );
    }
    (dir, s)
}

/// The tray with `screws` on `grid`, `bolts` on `row` and `pins` on
/// `layout` (points p1, p5), the lid turned 30° about z.
fn instance_tray() -> (tempfile::TempDir, ryucad::session::Session) {
    use serde_json::json;
    let (dir, mut s) = tray_for_patterns();
    let call = |s: &mut ryucad::session::Session, m: &str, p: serde_json::Value| {
        ryucad::server::handle(s, ryucad::proto::Request::from_rpc(m, Some(p)).unwrap())
            .unwrap_or_else(|e| panic!("{m}: {e}"))
    };
    for (pid, seed, form, on, points) in [
        ("screws", "screw-0", "feature", "pack/lid/grid", None),
        ("bolts", "bolt-0", "feature", "pack/lid/row", None),
        (
            "pins",
            "pin-0",
            "points",
            "pack/lid/layout",
            Some(json!(["p1", "p5"])),
        ),
    ] {
        let mut f = json!({"part": "pack", "type": "instance_pattern", "id": pid,
                           "instances": [seed], "form": form, "on": on});
        if let Some(p) = points {
            f["points"] = p;
        }
        call(&mut s, "feature.add", f);
    }
    call(
        &mut s,
        "assembly.move",
        json!({"part": "pack", "instance": "lid",
                                          "axis": [0, 0, 1], "angle": "30 deg"}),
    );
    (dir, s)
}

/// Instance patterns that follow a part (design 521): the tray's pack
/// with a grid-driven, a hole-driven and a points pattern, the lid turned
/// 30° about z; every copy's path and pose bits, the solve, the files as
/// stored, the model's and the rebuild's hashes.
fn instance_patterns_section(golden: &mut Golden) {
    use ryucad::doc::assembly::Rev;
    let mut s = golden.section("instance_patterns");
    let (dir, mut session) = instance_tray();
    let pack = Id::parse("pack", "part").unwrap();
    let r = session.rebuilt(&pack).unwrap().clone();
    assert_eq!(r.failed(), 0, "{:?}", r.features);
    s.str(&r.solve.as_ref().unwrap().to_json().to_string());
    let model = session.model(&pack, &Rev::Working).unwrap();
    for o in &model.occurrences {
        s.str(&ryucad::assembly::path_text(&o.path));
        let p = ryucad::assembly::rigid_pose(&o.pose);
        for x in p.origin_m.iter().chain(&p.z).chain(&p.x) {
            s.str(&format!("{:016x}", x.to_bits()));
        }
    }
    for f in ["screws", "bolts", "pins"] {
        s.str(
            &std::fs::read_to_string(dir.path().join(format!("parts/pack/features/{f}.json")))
                .unwrap(),
        );
    }
    s.str(&model.hash);
    s.str(&model.places_hash);
    s.str(&r.hash);
}

/// The mated assembly swept: its revolute `m1` (on the seed of `ring`,
/// so the copies follow) driven from 0° to 90° in 19 steps with
/// interference, clearance and poses; and `slide` moved 20 mm along x on
/// its planar mate, held, with `m1` free. Each answer as canonical JSON.
fn motions_section(golden: &mut Golden) {
    use serde_json::json;
    let mut s = golden.section("motions");
    let (_dir, mut session) = mated();
    let call = |s: &mut ryucad::session::Session, m: &str, p: serde_json::Value| {
        ryucad::server::handle(s, ryucad::proto::Request::from_rpc(m, Some(p)).unwrap())
            .unwrap_or_else(|e| panic!("{m}: {e}"))
    };
    let turned = call(
        &mut session,
        "assembly.sweep",
        json!({"part": "frame", "mate": "m1", "from": "0 deg", "to": "90 deg", "steps": 19,
               "interference": true, "clearance": true, "poses": true}),
    );
    assert!(
        turned["steps"]
            .as_array()
            .unwrap()
            .iter()
            .all(|st| st["state"] == "holds"),
        "{turned}"
    );
    s.str(&ryucad::doc::canonical::to_string(&turned));
    let slid = call(
        &mut session,
        "assembly.sweep",
        json!({"part": "frame", "steps": 5, "interference": true, "poses": true,
               "drives": [{"instances": ["slide"], "translate":
                   {"direction": "x", "from": "0 mm", "to": "20 mm"}}]}),
    );
    s.str(&ryucad::doc::canonical::to_string(&slid));
}

/// An arm turned 45° about z into a block (26.B's `swing`): the frames
/// of its saved motion, and renders of it a quarter and half of the way,
/// the half with what collides there painted.
fn motion_renders_section(golden: &mut Golden) {
    use serde_json::json;
    let mut s = golden.section("motion_renders");
    let dir = tempfile::tempdir().unwrap();
    ryucad::server::init(dir.path(), None).unwrap();
    let mut session = ryucad::session::Session::open(dir.path()).unwrap();
    let call = |s: &mut ryucad::session::Session, m: &str, p: serde_json::Value| {
        ryucad::server::handle(s, ryucad::proto::Request::from_rpc(m, Some(p)).unwrap())
            .unwrap_or_else(|e| panic!("{m}: {e}"))
    };
    for (part, x, y, z) in [("arm", 50, 4, 4), ("block", 10, 10, 4)] {
        call(&mut session, "part.create", json!({"part": part}));
        call(
            &mut session,
            "feature.add",
            json!({"part": part, "type": "box", "id": "body", "params":
                {"x": format!("{x} mm"), "y": format!("{y} mm"), "z": format!("{z} mm")}}),
        );
    }
    call(
        &mut session,
        "part.create",
        json!({"part": "swing", "kind": "assembly"}),
    );
    call(
        &mut session,
        "feature.add",
        json!({"part": "swing", "type": "instance", "id": "arm", "of": "arm"}),
    );
    call(
        &mut session,
        "feature.add",
        json!({"part": "swing", "type": "instance", "id": "block", "of": "block",
               "fixed": true, "placement": {"origin": ["30 mm", "20 mm", "0 mm"]}}),
    );
    call(
        &mut session,
        "motion.save",
        json!({"part": "swing", "motion": "turn", "steps": 46, "drives": [{"instances": ["arm"],
               "rotate": {"axis": {"origin": ["0 mm", "0 mm", "0 mm"], "direction": "z"},
                          "from": "0 deg", "to": "45 deg"}}]}),
    );
    let frames = call(
        &mut session,
        "motion.frames",
        json!({"part": "swing", "motion": "turn", "frames": 9}),
    );
    s.str(&ryucad::doc::canonical::to_string(&frames));
    renders(
        &mut s,
        dir.path(),
        session,
        vec![
            json!({"part": "swing", "view": "top", "motion": "turn", "fraction": 0.25}),
            json!({"part": "swing", "view": "top", "motion": "turn", "fraction": 0.5,
                   "interference": true}),
            json!({"part": "swing", "view": "iso", "motion": "turn", "fraction": 1.0}),
        ],
    );
}

/// A millimetre part of holes and patterns: a plate drilled at a
/// sketch's points (a counterbore with a drill point, a countersink
/// through all, a plain blind hole), a grid of the
/// counterbore with an instance skipped, a boss with a bolt circle of
/// holes about its side, an instance skipped, and a pocket mirrored.
/// `holes_only` stops after the holes.
fn drilled(holes_only: bool) -> (tempfile::TempDir, ryucad::session::Session) {
    use serde_json::json;
    let dir = tempfile::tempdir().unwrap();
    ryucad::server::init(dir.path(), None).unwrap();
    let mut s = ryucad::session::Session::open(dir.path()).unwrap();
    let call = |s: &mut ryucad::session::Session, m: &str, p: serde_json::Value| {
        ryucad::server::handle(s, ryucad::proto::Request::from_rpc(m, Some(p)).unwrap())
            .unwrap_or_else(|e| panic!("{m}: {e}"))
    };
    call(&mut s, "part.create", json!({"part": "hp"}));
    call(
        &mut s,
        "param.set",
        json!({"part": "hp", "parameters": {"bore": "3.3 mm", "n": "6"}}),
    );
    let add = |s: &mut ryucad::session::Session, f: serde_json::Value| {
        let mut f = f;
        f["part"] = json!("hp");
        call(s, "feature.add", f);
    };
    add(
        &mut s,
        json!({"type": "box", "id": "plate", "params": {"x": "60 mm", "y": "40 mm", "z": "10 mm"},
               "placement": {"origin": ["-30 mm", "-20 mm", "0 mm"]}}),
    );
    let top =
        call(&mut s, "inspect", json!({"part": "hp", "feature": "plate"}))["bodies"][0]["faces"]
            .as_array()
            .unwrap()
            .iter()
            .find(|f| {
                let sign = if f["reversed"] == true { -1.0 } else { 1.0 };
                f["surface"]["type"] == "plane"
                    && f["surface"]["frame"]["z"][2].as_f64().unwrap() * sign == 1.0
            })
            .map(|f| format!("hp/plate/{}", f["name"].as_str().unwrap()))
            .unwrap();
    add(
        &mut s,
        json!({"type": "sketch", "id": "spots", "face": top}),
    );
    call(
        &mut s,
        "sketch.edit",
        json!({"part": "hp", "sketch": "spots", "ops": [
            {"op": "add", "type": "point", "at": [-24, -14]},
            {"op": "add", "type": "fix", "a": "p1"},
            {"op": "add", "type": "point", "at": [24, -14]},
            {"op": "add", "type": "fix", "a": "p2"},
            {"op": "add", "type": "point", "at": [24, 14]},
            {"op": "add", "type": "fix", "a": "p3"}
        ]}),
    );
    add(
        &mut s,
        json!({"type": "hole", "id": "cb", "sketch": "spots", "points": ["p1"],
               "form": "counterbore", "diameter": "bore",
               "counterbore": {"diameter": "6 mm", "depth": "3 mm"},
               "depth": {"blind": "7 mm"}, "bottom": {"drill": "118 deg"}}),
    );
    add(
        &mut s,
        json!({"type": "hole", "id": "cs", "sketch": "spots", "points": ["p2"],
               "form": "countersink", "diameter": "4 mm",
               "countersink": {"diameter": "8 mm", "angle": "90 deg"},
               "depth": "through_all"}),
    );
    add(
        &mut s,
        json!({"type": "hole", "id": "up", "sketch": "spots", "points": ["p3"],
               "diameter": "2.5 mm", "depth": {"blind": "4 mm"}}),
    );
    if holes_only {
        return (dir, s);
    }
    add(
        &mut s,
        json!({"type": "pattern", "id": "grid", "features": ["cb"], "direction": "x",
               "spacing": "8 mm", "count": 3, "direction2": "y", "spacing2": "8 mm",
               "count2": 2, "skip": [[2, 1]]}),
    );
    add(
        &mut s,
        json!({"type": "cylinder", "id": "boss", "operation": "join", "targets": ["plate"],
               "params": {"radius": "5 mm", "height": "4 mm"},
               "placement": {"origin": ["10 mm", "2 mm", "10 mm"]}}),
    );
    call(
        &mut s,
        "sketch.edit",
        json!({"part": "hp", "sketch": "spots", "ops": [
            {"op": "add", "type": "point", "at": [19, 2]},
            {"op": "add", "type": "fix", "a": "p4"}
        ]}),
    );
    add(
        &mut s,
        json!({"type": "hole", "id": "bolt", "sketch": "spots", "points": ["p4"],
               "diameter": "2 mm", "depth": {"blind": "5 mm"}}),
    );
    let side =
        call(&mut s, "inspect", json!({"part": "hp", "feature": "bolt"}))["bodies"][0]["faces"]
            .as_array()
            .unwrap()
            .iter()
            .find(|f| {
                f["surface"]["type"] == "cylinder"
                    && (f["surface"]["radius"].as_f64().unwrap() - 0.005).abs() < 1e-12
            })
            .map(|f| format!("hp/plate/{}", f["name"].as_str().unwrap()))
            .unwrap();
    add(
        &mut s,
        json!({"type": "pattern", "id": "circle", "features": ["bolt"], "axis": side,
               "count": "n", "angle": "360 deg", "skip": [3]}),
    );
    add(
        &mut s,
        json!({"type": "box", "id": "pocket", "operation": "cut", "targets": ["plate"],
               "params": {"x": "6 mm", "y": "8 mm", "z": "3 mm"},
               "placement": {"origin": ["-2 mm", "-16 mm", "7 mm"]}}),
    );
    add(
        &mut s,
        json!({"type": "pattern", "id": "mirror", "features": ["pocket"], "plane": "zx"}),
    );
    (dir, s)
}

/// Every state of a drilled part's solid bit for bit, the part's hash,
/// and its mesh.
fn drilled_section(golden: &mut Golden, name: &str, holes_only: bool) {
    let mut s = golden.section(name);
    let (_dir, mut session) = drilled(holes_only);
    let part = Id::parse("hp", "part").unwrap();
    let result = session.rebuilt(&part).unwrap().clone();
    assert_eq!(result.failed(), 0, "{:?}", result.features);
    for (id, o) in &result.features {
        let o = o.as_ref().unwrap();
        s.str(id.as_str());
        for (solid, b) in o.solids() {
            s.str(solid.as_str());
            s.str(&b.body.dump());
        }
        if o.solids().is_empty() {
            s.str(o.hash());
        }
    }
    s.str(&result.hash);
    let meshes =
        ryucad::scene::meshes(&mut session, &part, None, ryucad::mesh::Quality::Coarse).unwrap();
    assert_eq!(meshes.len(), 1);
    s.str(&format!("{:x}", md(&ryucad::mesh::encode(&meshes))));
}

/// Part `hs`: holes with intent in a 60 × 40 × 16 mm plate at x 0 to
/// 60: tapped through, blind with a split wall, unified left-hand; a
/// clearance hole from a made-up house table; a fitted bore; a 3 × 3
/// pattern of the first; and the plate's mirror image about yz, a solid
/// of its own.
fn hole_specs_project() -> (tempfile::TempDir, ryucad::session::Session) {
    use serde_json::json;
    let dir = tempfile::tempdir().unwrap();
    ryucad::server::init(dir.path(), None).unwrap();
    // Made-up house values.
    ryucad::doc::project::write_json(
        &dir.path().join("hole_standards.json"),
        &json!({
            "format": 1, "kind": "ryucad.hole_standards",
            "fasteners": {
                "house_cap": {"M5": {"clearance": {"close": "5.4 mm", "normal": "5.6 mm",
                                                   "loose": "6.1 mm"},
                                     "counterbore": {"diameter": "9.7 mm", "depth": "5.3 mm"}}}
            }
        }),
    )
    .unwrap();
    let mut s = ryucad::session::Session::open(dir.path()).unwrap();
    let call = |s: &mut ryucad::session::Session, m: &str, p: serde_json::Value| {
        ryucad::server::handle(s, ryucad::proto::Request::from_rpc(m, Some(p)).unwrap())
            .unwrap_or_else(|e| panic!("{m}: {e}"))
    };
    call(&mut s, "part.create", json!({"part": "hs"}));
    let add = |s: &mut ryucad::session::Session, f: serde_json::Value| {
        let mut f = f;
        f["part"] = json!("hs");
        call(s, "feature.add", f);
    };
    add(
        &mut s,
        json!({"type": "box", "id": "plate", "params": {"x": "60 mm", "y": "40 mm", "z": "16 mm"},
               "placement": {"origin": ["0 mm", "-20 mm", "0 mm"]}}),
    );
    let top =
        call(&mut s, "inspect", json!({"part": "hs", "feature": "plate"}))["bodies"][0]["faces"]
            .as_array()
            .unwrap()
            .iter()
            .find(|f| {
                let sign = if f["reversed"] == true { -1.0 } else { 1.0 };
                f["surface"]["type"] == "plane"
                    && f["surface"]["frame"]["z"][2].as_f64().unwrap() * sign == 1.0
            })
            .map(|f| format!("hs/plate/{}", f["name"].as_str().unwrap()))
            .unwrap();
    add(
        &mut s,
        json!({"type": "sketch", "id": "spots", "face": top}),
    );
    let mut ops = Vec::new();
    for (i, at) in [[6, -16], [30, -12], [45, -12], [20, 10], [45, 10]]
        .iter()
        .enumerate()
    {
        ops.push(json!({"op": "add", "type": "point", "at": at}));
        ops.push(json!({"op": "add", "type": "fix", "a": format!("p{}", i + 1)}));
    }
    call(
        &mut s,
        "sketch.edit",
        json!({"part": "hs", "sketch": "spots", "ops": ops}),
    );
    for (id, point, spec) in [
        ("m6", "p1", "M6x1.0-6H THRU"),
        ("m8", "p2", "M8x1.0-5H 10 DEEP, DRILL 14 DEEP 118DEG"),
        ("unc", "p3", "1/4-20 UNC-2B-LH THRU"),
        ("cap", "p4", "CBORE HOUSE_CAP M5 THRU"),
        ("fit", "p5", "DIA 6 H7 THRU"),
    ] {
        add(
            &mut s,
            json!({"type": "hole", "id": id, "sketch": "spots", "points": [point],
                   "spec": spec}),
        );
    }
    add(
        &mut s,
        json!({"type": "pattern", "id": "grid", "features": ["m6"], "direction": "x",
               "spacing": "6 mm", "count": 3, "direction2": "y", "spacing2": "6 mm",
               "count2": 3}),
    );
    add(
        &mut s,
        json!({"type": "mirror", "id": "m", "solid": "plate", "plane": "yz",
               "operation": "new"}),
    );
    (dir, s)
}

/// Holes with intent: their bodies bit for bit, the part's hash, every
/// hole's JSON and every cosmetic thread.
fn hole_specs_section(golden: &mut Golden) {
    let mut s = golden.section("hole_specs");
    let (_dir, mut session) = hole_specs_project();
    let part = Id::parse("hs", "part").unwrap();
    let result = session.rebuilt(&part).unwrap().clone();
    assert_eq!(result.failed(), 0, "{:?}", result.features);
    for (id, o) in &result.features {
        let o = o.as_ref().unwrap();
        s.str(id.as_str());
        for (solid, b) in o.solids() {
            s.str(solid.as_str());
            s.str(&b.body.dump());
        }
        if o.solids().is_empty() {
            s.str(o.hash());
        }
    }
    s.str(&result.hash);
    let holes = ryucad::holes::list(&mut session, &part, None).unwrap();
    // Five holes, eight more from the grid, and the copy's 13.
    assert_eq!(holes.rows.len(), 26);
    for r in &holes.rows {
        s.str(&ryucad::doc::canonical::to_string(&r.to_json(Unit::Mm)));
    }
    for t in ryucad::thread::of(&holes) {
        s.str(&ryucad::doc::canonical::to_string(&t.to_json()));
    }
}

/// A project of one part `id`, with a call helper.
fn hole_project(id: &str) -> (tempfile::TempDir, ryucad::session::Session) {
    use serde_json::json;
    let dir = tempfile::tempdir().unwrap();
    ryucad::server::init(dir.path(), None).unwrap();
    let mut s = ryucad::session::Session::open(dir.path()).unwrap();
    ryucad::server::handle(
        &mut s,
        ryucad::proto::Request::from_rpc("part.create", Some(json!({"part": id}))).unwrap(),
    )
    .unwrap();
    (dir, s)
}

fn hole_call(s: &mut ryucad::session::Session, m: &str, p: serde_json::Value) -> serde_json::Value {
    ryucad::server::handle(s, ryucad::proto::Request::from_rpc(m, Some(p)).unwrap())
        .unwrap_or_else(|e| panic!("{m}: {e}"))
}

/// Part `hg` (ryucad 28.B): a 60 x 40 x 16 mm plate with a 30 x 40 x 8 mm
/// step joined under its left half, drilled with every new form, depth
/// and bottom; a far-sided hole at two points over different exits and a
/// pattern of it; through_next; and a stud with a cosmetic thread.
fn hole_geometry_section(golden: &mut Golden) {
    use serde_json::json;
    let mut g = golden.section("hole_geometry");
    let (_dir, mut s) = hole_project("hg");
    let add = |s: &mut ryucad::session::Session, f: serde_json::Value| {
        let mut f = f;
        f["part"] = json!("hg");
        hole_call(s, "feature.add", f)
    };
    add(
        &mut s,
        json!({"type": "box", "id": "plate", "params": {"x": 60, "y": 40, "z": 16}}),
    );
    add(
        &mut s,
        json!({"type": "box", "id": "step", "operation": "join", "targets": ["plate"],
               "params": {"x": 30, "y": 40, "z": 8}, "placement": {"origin": [0, 0, -8]}}),
    );
    add(
        &mut s,
        json!({"type": "sketch", "id": "top", "placement": {"origin": [0, 0, 16]}}),
    );
    let points = [
        [8, 8],
        [22, 8],
        [38, 8],
        [52, 8],
        [15, 26],
        [45, 26],
        [52, 18],
    ];
    let mut ops = Vec::new();
    for (i, at) in points.iter().enumerate() {
        ops.push(json!({"op": "add", "type": "point", "at": at}));
        ops.push(json!({"op": "add", "type": "fix", "a": format!("p{}", i + 1)}));
    }
    hole_call(
        &mut s,
        "sketch.edit",
        json!({"part": "hg", "sketch": "top", "ops": ops}),
    );
    for (id, pts, spec) in [
        ("cd", vec!["p1"], "DIA 5 THRU, CDRILL 9 3 DEEP"),
        ("sf", vec!["p2"], "DIA 5 THRU, SPOTFACE 12 0.5 DEEP, NEAR 6"),
        ("tp", vec!["p3"], "DIA 5 10 DEEP TIP 118DEG"),
        ("bl", vec!["p4"], "DIA 6 8 DEEP BALL"),
        ("fh", vec!["p5", "p6"], "DIA 4 THRU, FAR CBORE 7 1 DEEP"),
        ("nx", vec!["p7"], "DIA 4 THRU NEXT"),
    ] {
        add(
            &mut s,
            json!({"type": "hole", "id": id, "sketch": "top", "points": pts, "spec": spec,
                   "targets": ["plate"]}),
        );
    }
    add(
        &mut s,
        json!({"type": "pattern", "id": "fp", "features": ["fh"], "direction": "y",
               "spacing": "8 mm", "count": 2}),
    );
    add(
        &mut s,
        json!({"type": "cylinder", "id": "stud", "params": {"radius": 5, "height": 20},
               "placement": {"origin": [100, 0, 0]}}),
    );
    let side = hole_call(&mut s, "inspect", json!({"part": "hg", "feature": "stud"}))["bodies"][0]
        ["faces"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["surface"]["type"] == "cylinder")
        .map(|f| format!("hg/stud/{}", f["name"].as_str().unwrap()))
        .unwrap();
    add(
        &mut s,
        json!({"type": "cosmetic_thread", "id": "ct", "faces": [side],
               "thread": "iso_metric:M10"}),
    );
    let part = Id::parse("hg", "part").unwrap();
    let result = s.rebuilt(&part).unwrap().clone();
    assert_eq!(result.failed(), 0, "{:?}", result.features);
    for (id, o) in &result.features {
        let o = o.as_ref().unwrap();
        g.str(id.as_str());
        for (solid, b) in o.solids() {
            g.str(solid.as_str());
            g.str(&b.body.dump());
        }
        if o.solids().is_empty() {
            g.str(o.hash());
        }
    }
    g.str(&result.hash);
    let holes = ryucad::holes::list(&mut s, &part, None).unwrap();
    // Six holes, one at two points, and the pattern's two copies.
    assert_eq!(holes.rows.len(), 9);
    for r in &holes.rows {
        g.str(&ryucad::doc::canonical::to_string(&r.to_json(Unit::Mm)));
    }
    let threads = ryucad::thread::of(&holes);
    assert_eq!(threads.len(), 1);
    for t in threads {
        g.str(&ryucad::doc::canonical::to_string(&t.to_json()));
    }
}

/// Part `hp` (ryucad 28.C): holes at every kind of place, and a fill of
/// hole seeds clipped to a face, with a skip; every body, the rebuild's
/// hash and every hole's row.
fn hole_places_section(golden: &mut Golden) {
    use serde_json::json;
    let mut g = golden.section("hole_places");
    let (_dir, mut s) = hole_project("hp");
    let add = |s: &mut ryucad::session::Session, f: serde_json::Value| {
        let mut f = f;
        f["part"] = json!("hp");
        hole_call(s, "feature.add", f)
    };
    add(
        &mut s,
        json!({"type": "box", "id": "plate", "params": {"x": 80, "y": 50, "z": 12}}),
    );
    add(
        &mut s,
        json!({"type": "cylinder", "id": "tube", "params": {"radius": 10, "height": 30},
               "placement": {"origin": [120, 0, 0]}}),
    );
    add(
        &mut s,
        json!({"type": "cylinder", "id": "bore", "operation": "cut", "targets": ["tube"],
               "params": {"radius": 7, "height": 30}, "placement": {"origin": [120, 0, 0]}}),
    );
    let body = |s: &mut ryucad::session::Session, f: &str| -> serde_json::Value {
        hole_call(s, "inspect", json!({"part": "hp", "feature": f}))["bodies"][0].clone()
    };
    let plate = body(&mut s, "plate");
    let top = plate["faces"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| {
            let sign = if f["reversed"] == true { -1.0 } else { 1.0 };
            f["surface"]["type"] == "plane"
                && f["surface"]["frame"]["z"][2].as_f64().unwrap() * sign == 1.0
        })
        .map(|f| format!("hp/plate/{}", f["name"].as_str().unwrap()))
        .unwrap();
    let point = |name: &serde_json::Value| -> [f64; 3] {
        let v = plate["vertices"]
            .as_array()
            .unwrap()
            .iter()
            .find(|v| v["name"] == *name)
            .unwrap();
        [0, 1, 2].map(|k| v["point"][k].as_f64().unwrap())
    };
    // The top's edge along x = 0 (axis 0) or along y = 0 (axis 1).
    let edge = |axis: usize| -> String {
        plate["edges"]
            .as_array()
            .unwrap()
            .iter()
            .find(|e| {
                let (a, b) = (point(&e["start"]), point(&e["end"]));
                a[2] == 0.012 && b[2] == 0.012 && a[axis] == 0.0 && b[axis] == 0.0
            })
            .map(|e| format!("hp/plate/{}", e["name"].as_str().unwrap()))
            .unwrap()
    };
    let tube = body(&mut s, "tube");
    let outer = tube["faces"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["surface"]["type"] == "cylinder")
        .map(|f| format!("hp/tube/{}", f["name"].as_str().unwrap()))
        .unwrap();
    for (id, at) in [
        ("q1", ["8 mm", "8 mm", "12 mm"]),
        ("q2", ["130 mm", "0 mm", "15 mm"]),
    ] {
        add(
            &mut s,
            json!({"type": "point", "id": id, "by": "coordinates", "coordinates": at}),
        );
    }
    add(
        &mut s,
        json!({"type": "hole", "id": "at", "spec": "M6x1.0-6H THRU",
               "targets": ["plate"], "places": {"a": {"at": "hp/q1"}}}),
    );
    add(
        &mut s,
        json!({"type": "hole", "id": "ed", "spec": "DIA 5 8 DEEP", "targets": ["plate"],
               "places": {"a": {"face": top, "from": [{"edge": edge(0), "distance": 76},
                                                      {"edge": edge(1), "distance": 3}]}}}),
    );
    add(
        &mut s,
        json!({"type": "hole", "id": "rd", "spec": "DIA 3 THRU NEXT", "targets": ["tube"],
               "places": {"a": {"at": "hp/q2", "face": outer}}}),
    );
    add(
        &mut s,
        json!({"type": "pattern", "id": "fl", "features": ["at"], "form": "fill",
               "face": top, "direction": "x", "spacing": 15, "spacing2": 12,
               "margin": 2, "skip": [[1, 1]]}),
    );
    let part = Id::parse("hp", "part").unwrap();
    let result = s.rebuilt(&part).unwrap().clone();
    assert_eq!(result.failed(), 0, "{:?}", result.features);
    for (id, o) in &result.features {
        let o = o.as_ref().unwrap();
        g.str(id.as_str());
        for (solid, b) in o.solids() {
            g.str(solid.as_str());
            g.str(&b.body.dump());
        }
        if o.solids().is_empty() {
            g.str(o.hash());
        }
    }
    g.str(&result.hash);
    let holes = ryucad::holes::list(&mut s, &part, None).unwrap();
    for r in &holes.rows {
        g.str(&ryucad::doc::canonical::to_string(&r.to_json(Unit::Mm)));
    }
}

/// Part `hx` (ryucad 28.D): a 60 × 40 × 10 mm plate with a tapped M6
/// pair, a fitted bore, a counterdrilled hole and a far-sided one,
/// mirrored into itself, and datum point `o`; drawing `d` of it (a top
/// view, a front view with hidden lines, a callout of each hole, a hole
/// table from `o`) as `drawing.get` gives it with every item; and its
/// STEP export in AP242 mm and AP214 m, on one thread and on four.
fn hole_exchange_section(golden: &mut Golden) {
    use serde_json::json;
    let mut g = golden.section("hole_exchange");
    let (_dir, mut s) = hole_project("hx");
    let add = |s: &mut ryucad::session::Session, f: serde_json::Value| {
        let mut f = f;
        f["part"] = json!("hx");
        hole_call(s, "feature.add", f)
    };
    add(
        &mut s,
        json!({"type": "box", "id": "b", "params": {"x": 60, "y": 40, "z": 10}}),
    );
    add(
        &mut s,
        json!({"type": "sketch", "id": "t", "placement": {"origin": [0, 0, 10]}}),
    );
    let mut ops = Vec::new();
    for (i, at) in [[8, 8], [30, 20], [48, 10], [48, 30]].iter().enumerate() {
        ops.push(json!({"op": "add", "type": "point", "at": at}));
        ops.push(json!({"op": "add", "type": "fix", "a": format!("p{}", i + 1)}));
    }
    hole_call(
        &mut s,
        "sketch.edit",
        json!({"part": "hx", "sketch": "t", "ops": ops}),
    );
    for (id, point, spec) in [
        ("m6", "p1", "M6x1.0-6H THRU"),
        ("dw", "p2", "DIA 6 H7 THRU"),
        ("cd", "p3", "DIA 5 THRU, CDRILL 9 3 DEEP"),
        ("fc", "p4", "DIA 4 THRU, FAR CSK 8 90DEG"),
    ] {
        add(
            &mut s,
            json!({"type": "hole", "id": id, "sketch": "t", "points": [point], "spec": spec}),
        );
    }
    add(
        &mut s,
        json!({"type": "pattern", "id": "row", "features": ["m6"], "direction": "y",
               "spacing": 24, "count": 2}),
    );
    add(
        &mut s,
        json!({"type": "mirror", "id": "m", "solid": "b", "plane": "yz"}),
    );
    add(
        &mut s,
        json!({"type": "point", "id": "o", "by": "coordinates",
               "coordinates": ["0 mm", "0 mm", "10 mm"]}),
    );
    hole_call(
        &mut s,
        "drawing.create",
        json!({"part": "hx", "drawing": "d", "name": "Exchange"}),
    );
    let mut ops = vec![
        json!({"op": "set", "id": "s1", "fields": {"scale": "1:2"}}),
        json!({"op": "add", "kind": "view", "value": {"type": "base", "sheet": "s1", "orient": "top"}}),
        json!({"op": "add", "kind": "view", "value": {"type": "base", "sheet": "s1", "orient": "front",
            "at": ["150 mm", "60 mm"], "hidden": "dashed"}}),
    ];
    let holes = hole_call(&mut s, "holes.list", json!({"part": "hx"}));
    let mut called = std::collections::BTreeSet::new();
    for h in holes["holes"].as_array().unwrap() {
        if !called.insert(h["feature"].as_str().unwrap().to_owned()) {
            continue;
        }
        let f = &h["faces"]["wall"];
        let wall = f.as_str().or(f[0].as_str()).unwrap();
        ops.push(
            json!({"op": "add", "kind": "annotation", "value": {"type": "hole_callout",
            "view": "v1", "of": wall.split_once('/').unwrap().1}}),
        );
    }
    ops.push(json!({"op": "add", "kind": "annotation",
        "value": {"type": "hole_table", "view": "v1", "origin": "o", "at": ["148 mm", "10 mm"]}}));
    hole_call(
        &mut s,
        "drawing.edit",
        json!({"part": "hx", "drawing": "d", "ops": ops}),
    );
    let got = hole_call(
        &mut s,
        "drawing.get",
        json!({"part": "hx", "drawing": "d", "items": true}),
    );
    g.str(&ryucad::doc::canonical::to_string(&got));
    for (schema, unit) in [("ap242", "mm"), ("ap214", "m")] {
        let mut files = Vec::new();
        for threads in [1, 4] {
            let pool = rayon::ThreadPoolBuilder::new()
                .num_threads(threads)
                .build()
                .unwrap();
            let params = json!({"part": "hx", "schema": schema, "unit": unit,
                                "time_stamp": "2026-11-14T00:00:00", "file_name": "hx.step"});
            let req = ryucad::proto::Request::from_rpc("export", Some(params)).unwrap();
            let a = pool
                .install(|| ryucad::server::answer_live(&mut s, None, None, req))
                .unwrap_or_else(|e| panic!("hx {schema}: {e}"));
            files.push(a.binary.unwrap());
        }
        assert_eq!(files[0], files[1], "hx {schema}: one thread and four");
        g.str(&format!(
            "{:x}",
            md(ryukei_testkit::unversioned(std::str::from_utf8(&files[0]).unwrap()).as_bytes())
        ));
    }
}

/// ryumfg's seeded parts that a mill makes (ryumfg 1.A), judged by each
/// built-in profile: the canonical answer of `mfg.check`, the same on one
/// thread and on four.
fn mfg_section(golden: &mut Golden) {
    use serde_json::json;
    let mut g = golden.section("mfg");
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/corpus/mfg-parts");
    let run = |threads: usize| -> Vec<String> {
        let pool = rayon::ThreadPoolBuilder::new()
            .num_threads(threads)
            .build()
            .unwrap();
        let mut s = ryucad::session::Session::open(&root).unwrap();
        let mut out = Vec::new();
        for part in ["block-bad", "holes-bad", "holes-good"] {
            for profile in ["generic", "jlccnc"] {
                let ask = json!({"part": part, "process": "cnc", "profile": profile, "all": true});
                let v = pool.install(|| hole_call(&mut s, "mfg.check", ask));
                out.push(ryucad::doc::canonical::to_string(&v));
            }
        }
        out
    };
    let one = run(1);
    assert_eq!(one, run(4));
    for v in one {
        g.str(&v);
    }
}

/// Part `hc` (ryucad 28.B): one of each hole check's findings in a 60 x
/// 40 x 12 mm plate; the canonical answer of `holes.check`.
fn hole_checks_section(golden: &mut Golden) {
    use serde_json::json;
    let mut g = golden.section("hole_checks");
    let (_dir, mut s) = hole_project("hc");
    let add = |s: &mut ryucad::session::Session, f: serde_json::Value| {
        let mut f = f;
        f["part"] = json!("hc");
        hole_call(s, "feature.add", f)
    };
    add(
        &mut s,
        json!({"type": "box", "id": "pl", "params": {"x": 60, "y": 40, "z": 12}}),
    );
    add(
        &mut s,
        json!({"type": "sketch", "id": "t", "placement": {"origin": [0, 0, 12]}}),
    );
    let mut ops = Vec::new();
    for (i, at) in [[10, 10], [3, 30], [50, 10], [30, 20]].iter().enumerate() {
        ops.push(json!({"op": "add", "type": "point", "at": at}));
        ops.push(json!({"op": "add", "type": "fix", "a": format!("p{}", i + 1)}));
    }
    hole_call(
        &mut s,
        "sketch.edit",
        json!({"part": "hc", "sketch": "t", "ops": ops}),
    );
    for (id, point, spec) in [
        ("past", "p1", "M6x1.0-6H 15 DEEP, DRILL 18 DEEP"),
        ("edge", "p2", "DIA 4 THRU"),
        ("short", "p3", "M3x0.5-6H 1.5 DEEP, DRILL 2.52 6 DEEP"),
        ("v", "p4", "DIA 4 10 DEEP"),
    ] {
        add(
            &mut s,
            json!({"type": "hole", "id": id, "sketch": "t", "points": [point], "spec": spec,
                   "targets": ["pl"]}),
        );
    }
    add(
        &mut s,
        json!({"type": "sketch", "id": "side",
               "placement": {"origin": [60, 0, 0], "x": [0, 1, 0], "z": [1, 0, 0]}}),
    );
    hole_call(
        &mut s,
        "sketch.edit",
        json!({"part": "hc", "sketch": "side", "ops": [
            {"op": "add", "type": "point", "at": [20, 6]},
            {"op": "add", "type": "fix", "a": "p1"}]}),
    );
    add(
        &mut s,
        json!({"type": "hole", "id": "x", "sketch": "side", "spec": "DIA 4 35 DEEP",
               "targets": ["pl"]}),
    );
    let v = hole_call(&mut s, "holes.check", json!({"part": "hc"}));
    let codes: std::collections::BTreeSet<&str> = v["findings"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["code"].as_str().unwrap())
        .collect();
    for c in [
        "hole_breakout",
        "hole_breaks_through",
        "hole_thread_past_material",
        "hole_edge_distance",
        "hole_thread_engagement",
        "hole_tap_drill_nonstandard",
    ] {
        assert!(codes.contains(c), "{c}: {v}");
    }
    g.str(&ryucad::doc::canonical::to_string(&v));
}

#[test]
fn drilled_solids_are_sound() {
    let (_dir, mut session) = drilled(false);
    let part = Id::parse("hp", "part").unwrap();
    let result = session.rebuilt(&part).unwrap().clone();
    assert_eq!(result.failed(), 0, "{:?}", result.features);
    for (f, o) in &result.features {
        for (_, b) in o.as_ref().unwrap().solids() {
            assert!(ryukei::check::check(&b.body).is_empty(), "{f}");
        }
    }
    let v = ryucad::server::handle(
        &mut session,
        ryucad::proto::Request::from_rpc("check", Some(serde_json::json!({"part": "hp"}))).unwrap(),
    );
    assert!(v.is_ok(), "{v:?}");
}

/// The library and project [`deps_section`] and [`deps_structure_section`]
/// read: a library repository (its bolt released as A, then thicker as B)
/// and a project placing A twice and B once, fetched and locked. Both
/// projects have fixed IDs, so what names them hashes alike.
fn deps_projects() -> (tempfile::TempDir, tempfile::TempDir) {
    use serde_json::json;
    let git = |dir: &std::path::Path, args: &[&str]| {
        let out = ryupdm::git_env::isolated()
            .args(["-c", "user.name=Test", "-c", "user.email=t@example.com"])
            .args(["-c", "commit.gpgsign=false"])
            .args(args)
            .env("GIT_AUTHOR_DATE", "2026-10-29T12:00:00Z")
            .env("GIT_COMMITTER_DATE", "2026-10-29T12:00:00Z")
            .current_dir(dir)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
    };
    let call = |s: &mut ryucad::session::Session, m: &str, p: serde_json::Value| {
        ryucad::server::handle(s, ryucad::proto::Request::from_rpc(m, Some(p)).unwrap())
            .unwrap_or_else(|e| panic!("{m}: {e}"))
    };
    let fixed = |dir: &std::path::Path, id: u8| {
        let m = json!({"default_unit": "mm", "format": 2, "kind": "ryucad.project",
                       "project": ryucad::doc::id::ProjectId::from_bytes([id; 16])});
        ryucad::doc::project::write_json(&dir.join("ryucad.json"), &m).unwrap();
    };
    let lib = tempfile::tempdir().unwrap();
    git(lib.path(), &["init", "-q", "-b", "main"]);
    ryucad::server::init(lib.path(), None).unwrap();
    fixed(lib.path(), 1);
    let mut l = ryucad::session::Session::open(lib.path()).unwrap();
    call(&mut l, "part.create", json!({"part": "bolt"}));
    call(
        &mut l,
        "feature.add",
        json!({"part": "bolt", "type": "cylinder", "id": "shank",
                                        "params": {"radius": 3, "height": 20}}),
    );
    call(
        &mut l,
        "props.set",
        json!({"part": "bolt", "properties": {"number": "B-6"}}),
    );
    git(lib.path(), &["add", "."]);
    git(lib.path(), &["commit", "-q", "-m", "bolt"]);
    call(&mut l, "release.propose", json!({"part": "bolt"}));
    git(lib.path(), &["add", "."]);
    git(lib.path(), &["commit", "-q", "-m", "bolt A"]);
    call(
        &mut l,
        "feature.edit",
        json!({"part": "bolt", "id": "shank", "params": {"radius": 4}}),
    );
    call(&mut l, "release.propose", json!({"part": "bolt"}));
    git(lib.path(), &["add", "."]);
    git(lib.path(), &["commit", "-q", "-m", "bolt B"]);
    let dir = tempfile::tempdir().unwrap();
    ryucad::server::init(dir.path(), None).unwrap();
    fixed(dir.path(), 2);
    let mut session = ryucad::session::Session::open(dir.path()).unwrap();
    session.set_deps_cache(ryupdm::deps::Cache::new(dir.path().join("cache")));
    let url = format!("file://{}", lib.path().display());
    call(
        &mut session,
        "deps.add",
        json!({"url": url, "name": "fasteners"}),
    );
    call(
        &mut session,
        "part.create",
        json!({"part": "frame", "kind": "assembly"}),
    );
    for (id, rev, x) in [
        ("a1", "A", "0 mm"),
        ("a2", "A", "20 mm"),
        ("b1", "B", "40 mm"),
    ] {
        call(
            &mut session,
            "feature.add",
            json!({"part": "frame", "type": "instance", "id": id,
            "of": "fasteners:bolt", "rev": rev, "placement": {"origin": [x, "0 mm", "0 mm"]}}),
        );
    }
    (lib, dir)
}

/// Release packages (design 436): a part with a drawing released at A and
/// an assembly placing it there, each packaged on one thread and four.
/// Every file's bytes but the record's, and the manifest with what names
/// commits left out: a record names the build that made it, so commits
/// differ between a development and a stamped build.
/// ryucad 50.D: BOM workbooks' bytes: each seeded structure's Indented and
/// Flat sheets (the boms section's seeds), then one priced workbook with
/// a JLCMC sheet, from a cache written here (no network).
fn bom_xlsx_section(golden: &mut Golden) {
    use ryucad::components::cache::{Break, Model, Series, write_series};
    use ryucad::doc::assembly::Rev;
    use ryucad::doc::project::Project;
    use ryupdm::bom::{self, xlsx};
    use ryupdm::structure::{Cache, Reader};
    use serde_json::{Value, json};
    let mut s = golden.section("bom_xlsx");
    let mut g = Lcg::new(0x626f_6d30);
    for _ in 0..64 {
        let bytes: Vec<u8> = (0..64).map(|_| g.next_u64() as u8).collect();
        let st = ryucad_doc::doc::fixtures::structure(&bytes);
        let project = Project::load_from(std::path::Path::new(""), &st.files).unwrap();
        let config = ryupdm::config::Config::read(&st.files).unwrap();
        let mut cache = Cache::new();
        let mut r = Reader::new(&st.files, &project, None, None, &mut cache);
        for part in project.parts.keys() {
            let row = bom::tree(&mut r, part, &Rev::Working, None).unwrap();
            let rows = bom::flat(&row, &config);
            let book = xlsx::write(&[
                xlsx::tree(&row, &config, None),
                xlsx::flat(&rows, &config, None),
            ])
            .unwrap();
            s.bytes(&book);
        }
    }
    let call = |s: &mut ryucad::session::Session, m: &str, p: Value| {
        ryucad::server::handle(s, ryucad::proto::Request::from_rpc(m, Some(p)).unwrap())
            .unwrap_or_else(|e| panic!("{m}: {e}"))
    };
    let dir = tempfile::tempdir().unwrap();
    ryucad::server::init(dir.path(), None).unwrap();
    let m = json!({"default_unit": "mm", "format": 2, "kind": "ryucad.project",
                   "project": ryucad::doc::id::ProjectId::from_bytes([7; 16])});
    ryucad::doc::project::write_json(&dir.path().join("ryucad.json"), &m).unwrap();
    ryucad::doc::project::write_json(
        &dir.path().join("components.json"),
        &json!({"format": 1, "kind": "ryucad.components", "series": {
            "EDLA": {"family": "socket_head_screw", "sizes": {"M3": {
                "head_diameter": "5.5 mm", "head_height": "3 mm",
                "socket_across_flats": "2.5 mm", "socket_depth": "1.3 mm"}}}}}),
    )
    .unwrap();
    let cache = tempfile::tempdir().unwrap();
    let model = |mpn: &str, unit: &str| Model {
        mpn: mpn.into(),
        code: "EDLA-S1".into(),
        params: Default::default(),
        prices: vec![Break {
            quantity: 1,
            unit: unit.into(),
        }],
    };
    write_series(
        cache.path(),
        &Series {
            source: "jlcmc".into(),
            series: "EDLA".into(),
            title: "Socket head".into(),
            category: "E02".into(),
            url: "https://jlcmc.com/product/s/E02/EDLA/x".into(),
            datasheet: String::new(),
            currency: "USD".into(),
            fetched_at: 0,
            attributes: Default::default(),
            models: vec![
                model("EDLA-S1-M3-L8", "0.0105"),
                model("EDLA-S1-M3-L12", "0.0120"),
            ],
        },
    )
    .unwrap();
    let mut session = ryucad::session::Session::open(dir.path()).unwrap();
    session.set_components_root(cache.path().to_path_buf());
    call(
        &mut session,
        "part.create",
        json!({"part": "frame", "kind": "assembly"}),
    );
    for (mpn, id) in [
        ("EDLA-S1-M3-L8", "a"),
        ("EDLA-S1-M3-L8", "b"),
        ("EDLA-S1-M3-L12", "c"),
    ] {
        call(
            &mut session,
            "components.place",
            json!({"source": mpn, "into": "frame", "id": id}),
        );
    }
    let a = ryucad::bom::workbook_answer(
        &mut session,
        &ryucad::bom::Ask {
            part: Some("frame"),
            rev: None,
            flat: false,
            depth: None,
            format: Some("xlsx"),
            prices: true,
        },
        None,
    )
    .unwrap();
    assert_eq!(
        a.result["prices"]["total"],
        json!({"USD": "0.033"}),
        "{}",
        a.result
    );
    s.bytes(&a.binary.unwrap());
}

fn packages_section(golden: &mut Golden) {
    use serde_json::{Value, json};
    let mut s = golden.section("packages");
    let git = |dir: &std::path::Path, args: &[&str]| {
        let out = ryupdm::git_env::isolated()
            .args(["-c", "user.name=Test", "-c", "user.email=t@example.com"])
            .args(["-c", "commit.gpgsign=false"])
            .args(args)
            .env("GIT_AUTHOR_DATE", "2026-11-10T12:00:00Z")
            .env("GIT_COMMITTER_DATE", "2026-11-10T12:00:00Z")
            .current_dir(dir)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
    };
    let call = |s: &mut ryucad::session::Session, m: &str, p: Value| {
        ryucad::server::handle(s, ryucad::proto::Request::from_rpc(m, Some(p)).unwrap())
            .unwrap_or_else(|e| panic!("{m}: {e}"))
    };
    let dir = tempfile::tempdir().unwrap();
    git(dir.path(), &["init", "-q", "-b", "main"]);
    ryucad::server::init(dir.path(), None).unwrap();
    let m = json!({"default_unit": "mm", "format": 2, "kind": "ryucad.project",
                   "project": ryucad::doc::id::ProjectId::from_bytes([7; 16])});
    ryucad::doc::project::write_json(&dir.path().join("ryucad.json"), &m).unwrap();
    let mut session = ryucad::session::Session::open(dir.path()).unwrap();
    call(&mut session, "part.create", json!({"part": "bracket"}));
    call(
        &mut session,
        "feature.add",
        json!({"part": "bracket", "type": "box", "id": "b",
        "params": {"x": 40, "y": 20, "z": 5}}),
    );
    call(
        &mut session,
        "feature.add",
        json!({"part": "bracket", "type": "cylinder", "id": "c",
        "params": {"radius": 4, "height": 5}, "placement": {"origin": [20, 10, 5]}}),
    );
    call(
        &mut session,
        "props.set",
        json!({"part": "bracket", "properties": {"number": "100-0042"}}),
    );
    call(
        &mut session,
        "drawing.create",
        json!({"part": "bracket", "drawing": "d", "views": "standard"}),
    );
    call(
        &mut session,
        "pdm.configure",
        json!({"package_formats": ["bom", "dxf", "pdf", "render", "step"]}),
    );
    call(&mut session, "release.propose", json!({"part": "bracket"}));
    git(dir.path(), &["add", "."]);
    git(dir.path(), &["commit", "-q", "-m", "bracket A"]);
    call(
        &mut session,
        "part.create",
        json!({"part": "frame", "kind": "assembly"}),
    );
    for (id, x) in [("b1", "0 mm"), ("b2", "60 mm")] {
        call(
            &mut session,
            "feature.add",
            json!({"part": "frame", "type": "instance", "id": id,
            "of": "bracket", "rev": "A", "placement": {"origin": [x, "0 mm", "0 mm"]}}),
        );
    }
    call(
        &mut session,
        "props.set",
        json!({"part": "frame", "properties": {"number": "200-0001"}}),
    );
    call(&mut session, "release.propose", json!({"part": "frame"}));
    git(dir.path(), &["add", "."]);
    git(dir.path(), &["commit", "-q", "-m", "frame A"]);
    let built = ryupdm::package::BuiltWith::ryucad("0.10.0", "0123456789ab");
    let mut runs = Vec::new();
    for threads in [1, 4] {
        let pool = rayon::ThreadPoolBuilder::new()
            .num_threads(threads)
            .build()
            .unwrap();
        let mut fresh = ryucad::session::Session::open(dir.path()).unwrap();
        let lines: Vec<String> = pool.install(|| {
            let mut lines = Vec::new();
            for part in ["bracket", "frame"] {
                let ask = ryucad::package::Ask {
                    part: part.into(),
                    ..Default::default()
                };
                let a = ryucad::package::package_stamped(&mut fresh, ask, &built).unwrap();
                let (m, files) = ryupdm::package::verify::files(&a.binary.unwrap()).unwrap();
                for (path, bytes) in &files {
                    if path == ryupdm::package::RECORD {
                        continue;
                    }
                    // A BOM's rows name their labels' official commits, which
                    // depend on the build (its records name it): left out.
                    let bytes = if path.ends_with(".step") {
                        ryukei_testkit::unversioned(std::str::from_utf8(bytes).unwrap())
                            .into_bytes()
                    } else if path.ends_with(".json") {
                        let mut v: serde_json::Value = serde_json::from_slice(bytes).unwrap();
                        uncommitted(&mut v);
                        ryucad::doc::canonical::to_string(&v).into_bytes()
                    } else {
                        bytes.clone()
                    };
                    lines.push(format!("{part} {path} {} {:x}", bytes.len(), md(&bytes)));
                }
                let mut v = m.to_json();
                for k in ["commit", "content", "record"] {
                    v[k] = json!("-");
                }
                for f in v["files"].as_array_mut().unwrap() {
                    // The record and a BOM's JSON name commits, the STEP its
                    // build: hashed above without them, so left out here.
                    if f["path"] == ryupdm::package::RECORD
                        || f["path"].as_str().unwrap().ends_with(".step")
                        || f["path"].as_str().unwrap().ends_with(".json")
                    {
                        f["blake3"] = json!("-");
                        f["size"] = json!("-");
                    }
                }
                lines.push(format!("{part} {}", ryucad::doc::canonical::to_string(&v)));
            }
            lines
        });
        runs.push(lines);
    }
    assert_eq!(runs[0], runs[1], "one thread and four");
    for l in &runs[0] {
        s.str(l);
    }
}

/// Manufacturing packages (ryucad 50.C): one per process, a machined
/// block (tapped, a drawing), a sheet bracket and a printed box, each on
/// one thread and four. Every file's bytes, the STEP without its
/// version.
fn manufacture_section(golden: &mut Golden) {
    use serde_json::{Value, json};
    let mut s = golden.section("manufacture");
    let call = |s: &mut ryucad::session::Session, m: &str, p: Value| {
        ryucad::server::handle(s, ryucad::proto::Request::from_rpc(m, Some(p)).unwrap())
            .unwrap_or_else(|e| panic!("{m}: {e}"))
    };
    let dir = tempfile::tempdir().unwrap();
    ryucad::server::init(dir.path(), None).unwrap();
    let mut session = ryucad::session::Session::open(dir.path()).unwrap();
    // The block: tapped twice, a drawing, a material.
    call(&mut session, "part.create", json!({"part": "block"}));
    call(
        &mut session,
        "feature.add",
        json!({"part": "block", "type": "box", "id": "b",
                                             "params": {"x": 40, "y": 30, "z": 10}}),
    );
    for (i, x) in [10, 30].into_iter().enumerate() {
        call(
            &mut session,
            "feature.add",
            json!({"part": "block", "type": "point",
            "id": format!("c{i}"), "by": "coordinates", "coordinates": [x, 15, 10]}),
        );
        call(
            &mut session,
            "feature.add",
            json!({"part": "block", "type": "hole",
            "id": format!("h{i}"), "spec": "M6x1.0-6H THRU", "targets": ["b"],
            "places": {"a": {"at": format!("block/c{i}")}}}),
        );
    }
    call(
        &mut session,
        "drawing.create",
        json!({"part": "block", "drawing": "d", "views": "standard"}),
    );
    call(
        &mut session,
        "materials.set",
        json!({"name": "6061-T6", "density": "2700 kg/m^3"}),
    );
    call(
        &mut session,
        "props.set",
        json!({"part": "block", "properties":
        {"number": "100-0001", "material": "6061-T6"}}),
    );
    call(
        &mut session,
        "manufacture.set",
        json!({"part": "block", "finish": "anodized"}),
    );
    // The bracket: an L base flange, one bend.
    call(&mut session, "part.create", json!({"part": "bracket"}));
    call(
        &mut session,
        "feature.add",
        json!({"part": "bracket", "type": "sketch", "id": "l", "plane": "xy"}),
    );
    let mut ops = Vec::new();
    for (i, at) in [[40.0, 0.0], [0.0, 0.0], [0.0, 30.0]]
        .into_iter()
        .enumerate()
    {
        ops.push(json!({"op": "add", "id": format!("p{}", i + 1), "type": "point", "at": at}));
        ops.push(json!({"op": "add", "type": "fix", "a": format!("p{}", i + 1)}));
    }
    for i in 0..2 {
        ops.push(
            json!({"op": "add", "id": format!("e{}", i + 1), "type": "line",
                        "start": format!("p{}", i + 1), "end": format!("p{}", i + 2)}),
        );
    }
    call(
        &mut session,
        "sketch.edit",
        json!({"part": "bracket", "sketch": "l", "ops": ops}),
    );
    call(
        &mut session,
        "feature.add",
        json!({"part": "bracket", "type": "base_flange", "id": "bl",
        "sketch": "l", "thickness": "1.5 mm", "radius": "1 mm", "depth": "20 mm",
        "allowance": {"k_factor": "0.44"}}),
    );
    call(
        &mut session,
        "props.set",
        json!({"part": "bracket", "properties": {"number": "200-0001"}}),
    );
    // The housing: a box to print.
    call(&mut session, "part.create", json!({"part": "housing"}));
    call(
        &mut session,
        "feature.add",
        json!({"part": "housing", "type": "box", "id": "b",
                                             "params": {"x": 30, "y": 30, "z": 20}}),
    );
    let mut runs = Vec::new();
    for threads in [1, 4] {
        let pool = rayon::ThreadPoolBuilder::new()
            .num_threads(threads)
            .build()
            .unwrap();
        let mut fresh = ryucad::session::Session::open(dir.path()).unwrap();
        let lines: Vec<String> = pool.install(|| {
            let mut lines = Vec::new();
            for (part, service) in [
                ("block", "jlccnc"),
                ("bracket", "jlccnc"),
                ("housing", "jlc3dp"),
            ] {
                let ask = ryucad::manufacture::Ask {
                    part: part.into(),
                    service: service.into(),
                    ..Default::default()
                };
                let b = ryucad::manufacture::build(&mut fresh, &ask, "0.10.0").unwrap();
                for (path, bytes) in &b.files {
                    let bytes = if path.ends_with(".step") {
                        ryukei_testkit::unversioned(std::str::from_utf8(bytes).unwrap())
                            .into_bytes()
                    } else {
                        bytes.clone()
                    };
                    lines.push(format!("{part} {path} {} {:x}", bytes.len(), md(&bytes)));
                }
            }
            lines
        });
        runs.push(lines);
    }
    assert_eq!(runs[0], runs[1], "one thread and four");
    for l in &runs[0] {
        s.str(l);
    }
}

/// Every `commit` in a JSON value made `-`.
fn uncommitted(v: &mut serde_json::Value) {
    match v {
        serde_json::Value::Object(o) => {
            for (k, x) in o.iter_mut() {
                match k == "commit" {
                    true => *x = serde_json::json!("-"),
                    false => uncommitted(x),
                }
            }
        }
        serde_json::Value::Array(a) => a.iter_mut().for_each(uncommitted),
        _ => {}
    }
}

/// An assembly placing another project's releases: a library repository
/// (its bolt released as A, then thicker as B) and a project placing A
/// twice and B once, fetched and locked. Each occurrence's bodies, and the
/// assembly exported as STEP, on one thread and four. Commits aren't
/// hashed: a record names the build that made it.
fn deps_section(golden: &mut Golden) {
    use serde_json::json;
    let mut s = golden.section("deps");
    let (_lib, dir) = deps_projects();
    let mut runs = Vec::new();
    for threads in [1, 4] {
        let pool = rayon::ThreadPoolBuilder::new()
            .num_threads(threads)
            .build()
            .unwrap();
        let frame = ryucad::doc::id::Id::parse("frame", "part").unwrap();
        let mut fresh = ryucad::session::Session::open(dir.path()).unwrap();
        fresh.set_deps_cache(ryupdm::deps::Cache::new(dir.path().join("cache")));
        let (bodies, step) = pool.install(|| {
            let m = fresh
                .model(&frame, &ryucad::doc::assembly::Rev::Working)
                .unwrap();
            let bodies: Vec<String> = m
                .occurrences
                .iter()
                .flat_map(|o| o.solids.iter().map(|x| x.built.hash.clone()))
                .collect();
            let params = json!({"part": "frame", "schema": "ap242", "unit": "mm",
                                "time_stamp": "2026-10-29T00:00:00", "file_name": "frame.step"});
            let req = ryucad::proto::Request::from_rpc("export", Some(params)).unwrap();
            let a = ryucad::server::answer_live(&mut fresh, None, None, req).unwrap();
            (bodies, a.binary.unwrap())
        });
        runs.push((bodies, step));
    }
    assert_eq!(runs[0], runs[1], "one thread and four");
    for b in &runs[0].0 {
        s.str(b);
    }
    let step = std::str::from_utf8(&runs[0].1).unwrap();
    s.str(&format!(
        "{:x}",
        md(ryukei_testkit::unversioned(step).as_bytes())
    ));
}

/// [`deps_projects`]' frame through ryupdm: its indented and flat BOMs as
/// JSON and CSV, where the library's bolt is used, and what the project
/// places from other projects (`deps uses`), on one thread and four.
/// Commits are left out: a record names the build that made it.
fn deps_structure_section(golden: &mut Golden) {
    use serde_json::{Value, json};
    let mut s = golden.section("deps_structure");
    let (_lib, dir) = deps_projects();
    let mut runs = Vec::new();
    for threads in [1, 4] {
        let pool = rayon::ThreadPoolBuilder::new()
            .num_threads(threads)
            .build()
            .unwrap();
        let mut fresh = ryucad::session::Session::open(dir.path()).unwrap();
        fresh.set_deps_cache(ryupdm::deps::Cache::new(dir.path().join("cache")));
        let answers: Vec<Value> = pool.install(|| {
            [
                ("bom.get", json!({"part": "frame"})),
                ("bom.get", json!({"part": "frame", "flat": true})),
                ("bom.get", json!({"part": "frame", "format": "csv"})),
                (
                    "bom.get",
                    json!({"part": "frame", "flat": true, "format": "csv"}),
                ),
                (
                    "bom.where_used",
                    json!({"part": "fasteners:bolt", "no_dependents": true}),
                ),
                ("deps.uses", json!({})),
            ]
            .into_iter()
            .map(|(m, p)| {
                let req = ryucad::proto::Request::from_rpc(m, Some(p)).unwrap();
                let mut v =
                    ryucad::server::handle(&mut fresh, req).unwrap_or_else(|e| panic!("{m}: {e}"));
                uncommitted(&mut v);
                v
            })
            .collect()
        });
        runs.push(answers);
    }
    assert_eq!(runs[0], runs[1], "one thread and four");
    for v in &runs[0] {
        s.str(&ryucad::doc::canonical::to_string(v));
    }
}

/// Proposals over the showcase, stacked: each one's captured writes, and
/// each `annotation:` revision's rebuild, on one thread and on four.
fn annotations_section(golden: &mut Golden) {
    let mut s = golden.section("annotations");
    let run = || {
        let (_dir, mut session) = showcase();
        let call = |session: &mut ryucad::session::Session, m: &str, p: serde_json::Value| {
            ryucad::server::handle(
                session,
                ryucad::proto::Request::from_rpc(m, Some(p)).unwrap(),
            )
            .unwrap()
        };
        let mut out = Vec::new();
        for (method, params) in [
            (
                "feature.edit",
                serde_json::json!({"part": "show", "id": "box", "params": {"y": 24}}),
            ),
            (
                "feature.edit",
                serde_json::json!({"part": "show", "id": "box", "params": {"z": 35}}),
            ),
            (
                "feature.add",
                serde_json::json!({"part": "show", "type": "cylinder", "id": "peg",
                                                "params": {"radius": 2, "height": 8},
                                                "placement": {"origin": [5, 10, 30]}}),
            ),
            (
                "param.set",
                serde_json::json!({"part": "show", "parameters": {"k": "3 mm"}}),
            ),
        ] {
            let v = call(
                &mut session,
                "annotation.propose",
                serde_json::json!({"request": {"method": method, "params": params}}),
            );
            let a = &v["annotation"];
            out.push(ryucad::doc::canonical::to_string(&a["change"]["writes"]));
            out.push(ryucad::doc::canonical::to_string(&a["change"]["base"]));
            out.push(format!(
                "after {}",
                a["change"]["after"].as_array().unwrap().len()
            ));
            let rev = format!("annotation:{}", a["id"].as_str().unwrap());
            let r = call(
                &mut session,
                "rebuild",
                serde_json::json!({"part": "show", "rev": rev}),
            );
            out.push(ryucad::doc::canonical::to_string(&r["parts"][0]["hash"]));
        }
        out
    };
    let on = |n: usize| {
        rayon::ThreadPoolBuilder::new()
            .num_threads(n)
            .build()
            .unwrap()
            .install(run)
    };
    let (one, four) = (on(1), on(4));
    assert_eq!(one, four);
    for line in &one {
        s.str(line);
    }
}

/// Redline marks (design 423) over the showcase from a corner: an arrow
/// from the box's top to the sphere, an ellipse round the cone, a face
/// stroke along the box's top, a text: the marks as the file keeps them
/// with their touches, `annotation.show`'s words for them, and
/// `render --annotation`'s pixels, on one thread and on four.
fn redlines_section(golden: &mut Golden) {
    use serde_json::json;
    let mut s = golden.section("redlines");
    let run = || {
        let (dir, mut session) = showcase();
        let call = |session: &mut ryucad::session::Session, m: &str, p: serde_json::Value| {
            ryucad::server::handle(
                session,
                ryucad::proto::Request::from_rpc(m, Some(p)).unwrap(),
            )
            .unwrap()
        };
        let camera = ryucad::view::Camera {
            eye: [0.16, -0.14, 0.12],
            target: [0.03, 0.02, 0.012],
            up: [0.0, 0.0, 1.0],
            projection: ryucad::view::Projection::Orthographic { height: 0.11 },
        };
        let plane = ryucad::redline::Plane::of(&camera);
        let (top, ball, cone) = (
            plane.xy([0.005, 0.01, 0.03]),
            plane.xy([0.0, 0.04, 0.01]),
            plane.xy([0.06, 0.0, 0.01]),
        );
        let a = call(
            &mut session,
            "annotation.create",
            json!({
            "comment": "move the ball here, and round this",
            "camera": {"eye": ["160 mm", "-140 mm", "120 mm"], "target": ["30 mm", "20 mm", "12 mm"],
                       "up": [0, 0, 1], "projection": {"orthographic": {"height": "110 mm"}}},
            "marks": {"part": "show", "list": [
                {"kind": "arrow", "in": "view", "xy_m": [ball, top]},
                {"kind": "ellipse", "in": "view", "xy_m": [[cone[0] - 0.012, cone[1] - 0.012], [cone[0] + 0.012, cone[1] + 0.012]]},
                {"kind": "stroke", "in": "face", "on": "show/box",
                 "points_m": [[0.001, 0.005, 0.03], [0.005, 0.01, 0.03], [0.009, 0.015, 0.03]]},
                {"kind": "text", "in": "view", "xy_m": [[0.02, 0.03]], "text": "R2"}]}}),
        );
        let id = a["annotation"]["id"].as_str().unwrap().to_owned();
        let file: serde_json::Value = serde_json::from_slice(
            &std::fs::read(dir.path().join(format!("annotations/{id}.json"))).unwrap(),
        )
        .unwrap();
        let mut out = vec![ryucad::doc::canonical::to_string(&file["marks"])];
        let shown = call(&mut session, "annotation.show", json!({"id": id}));
        // Each touch's `now` is `inspect`'s, which other sections pin.
        let mut words = shown["marks"].clone();
        for m in words.as_array_mut().unwrap() {
            for t in m["touches"].as_array_mut().unwrap() {
                t.as_object_mut().unwrap().remove("now");
            }
        }
        out.push(ryucad::doc::canonical::to_string(&words));
        let req = ryucad::proto::Request::from_rpc(
            "render",
            Some(json!({"annotation": id, "width": 320, "height": 240})),
        )
        .unwrap();
        let png = ryucad::server::handle_safely(&mut Some(session), None, None, dir.path(), req)
            .unwrap()
            .binary
            .unwrap();
        let mut r = png::Decoder::new(std::io::Cursor::new(png))
            .read_info()
            .unwrap();
        let mut buf = vec![0; r.output_buffer_size().unwrap()];
        let info = r.next_frame(&mut buf).unwrap();
        out.push(format!("{:x}", md(&buf[..info.buffer_size()])));
        out
    };
    let on = |n: usize| {
        rayon::ThreadPoolBuilder::new()
            .num_threads(n)
            .build()
            .unwrap()
            .install(run)
    };
    let (one, four) = (on(1), on(4));
    assert_eq!(one, four);
    for line in &one {
        s.str(line);
    }
}

/// The showcase drawn (design 417, plan 9.A): its standard views, and
/// the top view with hidden lines dashed, laid out by ryucad on an ANSI B
/// sheet, and an ISO drawing in first angle: each drawing's
/// `drawing.get` with its items, and its PDF, its sheet's SVG and PNG,
/// built from nothing on one thread and on four.
fn drawings_section(golden: &mut Golden) {
    use serde_json::json;
    let mut s = golden.section("drawings");
    let mut answers = Vec::new();
    for threads in [1, 4] {
        let pool = rayon::ThreadPoolBuilder::new()
            .num_threads(threads)
            .build()
            .unwrap();
        answers.push(pool.install(|| {
            let (dir, session) = showcase();
            let mut session = Some(session);
            let call = |s: &mut Option<ryucad::session::Session>, m: &str, p: serde_json::Value| {
                ryucad::server::handle_safely(
                    s,
                    None,
                    None,
                    dir.path(),
                    ryucad::proto::Request::from_rpc(m, Some(p)).unwrap(),
                )
                .unwrap_or_else(|e| panic!("{m}: {e}"))
            };
            call(
                &mut session,
                "drawing.create",
                json!({"part": "show", "drawing": "main", "name": "Showcase", "views": "standard"}),
            );
            call(
                &mut session,
                "drawing.edit",
                json!({"part": "show", "drawing": "main",
                       "ops": [{"op": "set", "id": "v2", "fields": {"hidden": "dashed"}}]}),
            );
            call(
                &mut session,
                "drawing.create",
                json!({"part": "show", "drawing": "iso", "size": "iso_a3", "views": "standard"}),
            );
            call(
                &mut session,
                "drawing.edit",
                json!({"part": "show", "drawing": "iso",
                       "ops": [{"op": "set", "fields": {"standard": "iso"}}]}),
            );
            let mut lines = Vec::new();
            for d in ["main", "iso"] {
                let get = call(
                    &mut session,
                    "drawing.get",
                    json!({"part": "show", "drawing": d, "items": true}),
                );
                let mut get = get.result;
                get.as_object_mut().unwrap().remove("revision");
                dump(d, "json", ryucad::doc::canonical::to_string(&get).as_bytes());
                lines.push(format!(
                    "{d} get {:x}",
                    md(ryucad::doc::canonical::to_string(&get).as_bytes())
                ));
                for (what, params) in [
                    (
                        "pdf",
                        json!({"part": "show", "drawing": d, "format": "pdf"}),
                    ),
                    (
                        "svg",
                        json!({"part": "show", "drawing": d, "format": "svg"}),
                    ),
                ] {
                    let a = call(&mut session, "drawing.export", params);
                    let b = a.binary.unwrap();
                    dump(d, what, &b);
                    lines.push(format!("{d} {what} {:x}", md(&b)));
                }
                let a = call(
                    &mut session,
                    "drawing.render",
                    json!({"part": "show", "drawing": d, "scale": 1.0}),
                );
                lines.push(format!("{d} png {:x}", md(&a.binary.unwrap())));
            }
            lines
        }));
    }
    assert_eq!(answers[0], answers[1], "one thread and four");
    for l in &answers[0] {
        s.str(l);
    }
}

/// The golden file every section's line is in.
const GOLDEN: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/golden/rebuild.txt");

/// Section and detail views (plan 9.B): a section through the showcase's
/// tilted cylinder hatched, a detail of it, and every sheet's bytes, DXF
/// in millimetres and inches too; one thread and four. (Offset sections
/// are `tests/drawings.rs`' and the unit tests': here they doubled the
/// section's time.)
fn drawing_sections_section(golden: &mut Golden) {
    use serde_json::json;
    let mut s = golden.section("drawing_sections");
    let mut answers = Vec::new();
    for threads in [1, 4] {
        let pool = rayon::ThreadPoolBuilder::new()
            .num_threads(threads)
            .build()
            .unwrap();
        answers.push(pool.install(|| {
            let (dir, session) = showcase();
            let mut session = Some(session);
            let call = |s: &mut Option<ryucad::session::Session>, m: &str, p: serde_json::Value| {
                ryucad::server::handle_safely(
                    s,
                    None,
                    None,
                    dir.path(),
                    ryucad::proto::Request::from_rpc(m, Some(p)).unwrap(),
                )
                .unwrap_or_else(|e| panic!("{m}: {e}"))
            };
            call(
                &mut session,
                "drawing.create",
                json!({"part": "show", "drawing": "cuts", "name": "Cuts"}),
            );
            call(
                &mut session,
                "drawing.edit",
                json!({"part": "show", "drawing": "cuts", "ops": [
                    {"op": "add", "kind": "view", "value": {"type": "base", "sheet": "s1", "orient": "front"}},
                    {"op": "add", "kind": "view", "value": {"type": "section", "sheet": "s1", "from": "v1",
                        "cut": {"origin": ["30 mm", 0, 0], "normal": [1, 0, 0]}}},
                    {"op": "add", "kind": "view", "value": {"type": "detail", "sheet": "s1", "from": "v2",
                        "centre": ["30 mm", 0, "10 mm"], "radius": "8 mm"}}
                ]}),
            );
            let mut lines = Vec::new();
            let get = call(
                &mut session,
                "drawing.get",
                json!({"part": "show", "drawing": "cuts", "items": true}),
            );
            let mut get = get.result;
            get.as_object_mut().unwrap().remove("revision");
            dump("cuts", "json", ryucad::doc::canonical::to_string(&get).as_bytes());
            lines.push(format!(
                "cuts get {:x}",
                md(ryucad::doc::canonical::to_string(&get).as_bytes())
            ));
            for (what, params) in [
                ("pdf", json!({"format": "pdf"})),
                ("svg", json!({"format": "svg"})),
                ("dxf", json!({"format": "dxf"})),
                ("dxf_in", json!({"format": "dxf", "unit": "in"})),
            ] {
                let mut p = params;
                p["part"] = json!("show");
                p["drawing"] = json!("cuts");
                let a = call(&mut session, "drawing.export", p);
                let b = a.binary.unwrap();
                dump("cuts", what, &b);
                lines.push(format!("cuts {what} {:x}", md(&b)));
            }
            let a = call(
                &mut session,
                "drawing.render",
                json!({"part": "show", "drawing": "cuts", "scale": 1.0}),
            );
            lines.push(format!("cuts png {:x}", md(&a.binary.unwrap())));
            lines
        }));
    }
    assert_eq!(answers[0], answers[1], "one thread and four");
    for l in &answers[0] {
        s.str(l);
    }
}

/// Dimensions and annotations (plan 9.C): a drilled plate's drawing with
/// every dimension type, a hole callout, a centre mark, a note with a
/// field, a datum feature, a feature control frame and a surface finish,
/// its lint, and every sheet's bytes; one thread and four.
fn drawing_annotations_section(golden: &mut Golden) {
    use serde_json::{Value, json};
    let mut s = golden.section("drawing_annotations");
    let mut answers = Vec::new();
    for threads in [1, 4] {
        let pool = rayon::ThreadPoolBuilder::new()
            .num_threads(threads)
            .build()
            .unwrap();
        answers.push(pool.install(|| {
            let dir = tempfile::tempdir().unwrap();
            ryucad::server::init(dir.path(), None).unwrap();
            let mut session = Some(ryucad::session::Session::open(dir.path()).unwrap());
            let call = |s: &mut Option<ryucad::session::Session>, m: &str, p: Value| {
                ryucad::server::handle_safely(
                    s,
                    None,
                    None,
                    dir.path(),
                    ryucad::proto::Request::from_rpc(m, Some(p)).unwrap(),
                )
                .unwrap_or_else(|e| panic!("{m}: {e}"))
            };
            call(&mut session, "part.create", json!({"part": "p"}));
            call(&mut session, "feature.add",
                json!({"part": "p", "type": "box", "id": "b", "params": {"x": 40, "y": 30, "z": 10}}));
            let body = |s: &mut Option<ryucad::session::Session>| {
                call(s, "inspect", json!({"part": "p"})).result["bodies"][0].clone()
            };
            let b = body(&mut session);
            let face = |b: &Value, pick: &dyn Fn(&Value) -> bool| -> String {
                b["faces"].as_array().unwrap().iter().find(|f| pick(f)).unwrap()["name"]
                    .as_str().unwrap().to_owned()
            };
            let plane = |n: [f64; 3]| move |f: &Value| {
                let sign = if f["reversed"] == true { -1.0 } else { 1.0 };
                f["surface"]["type"] == "plane"
                    && (0..3).all(|i| (f["surface"]["frame"]["z"][i].as_f64().unwrap() * sign - n[i]).abs() < 1e-12)
            };
            let top = face(&b, &plane([0.0, 0.0, 1.0]));
            call(&mut session, "feature.add",
                json!({"part": "p", "type": "sketch", "id": "s", "face": format!("p/b/{top}")}));
            call(&mut session, "sketch.edit", json!({"part": "p", "sketch": "s", "ops": [
                {"op": "add", "type": "point", "at": [10, 15]}, {"op": "add", "type": "fix", "a": "p1"},
                {"op": "add", "type": "point", "at": [30, 15]}, {"op": "add", "type": "fix", "a": "p2"}]}));
            call(&mut session, "feature.add", json!({"part": "p", "type": "hole", "id": "h", "sketch": "s",
                "diameter": "6 mm", "depth": "through_all", "targets": ["b"]}));
            let b = body(&mut session);
            let left = face(&b, &plane([-1.0, 0.0, 0.0]));
            let right = face(&b, &plane([1.0, 0.0, 0.0]));
            let top = face(&b, &plane([0.0, 0.0, 1.0]));
            let wall = face(&b, &|f: &Value| f["surface"]["type"] == "cylinder");
            let vertex = |p: [f64; 3]| -> String {
                b["vertices"].as_array().unwrap().iter()
                    .find(|v| (0..3).all(|i| (v["point"][i].as_f64().unwrap() * 1000.0 - p[i]).abs() < 1e-9))
                    .unwrap()["name"].as_str().unwrap().to_owned()
            };
            let edge = |a: [f64; 3], c: [f64; 3]| -> String {
                let (va, vc) = (vertex(a), vertex(c));
                b["edges"].as_array().unwrap().iter()
                    .find(|e| (e["start"] == va.as_str() && e["end"] == vc.as_str())
                        || (e["start"] == vc.as_str() && e["end"] == va.as_str()))
                    .unwrap()["name"].as_str().unwrap().to_owned()
            };
            let (v0, v1) = (vertex([0.0, 0.0, 0.0]), vertex([0.0, 0.0, 10.0]));
            let vf = vertex([40.0, 30.0, 10.0]);
            let (ex, ey) = (edge([0.0, 0.0, 10.0], [40.0, 0.0, 10.0]), edge([0.0, 0.0, 10.0], [0.0, 30.0, 10.0]));
            call(&mut session, "drawing.create", json!({"part": "p", "drawing": "d", "name": "Plate"}));
            let ann = |v: Value| json!({"op": "add", "kind": "annotation", "value": v});
            call(&mut session, "drawing.edit", json!({"part": "p", "drawing": "d", "ops": [
                {"op": "set", "id": "s1", "fields": {"scale": "2:1"}},
                {"op": "set", "fields": {"general_tolerance": "ISO 2768-m"}},
                {"op": "add", "kind": "view", "value": {"type": "base", "sheet": "s1", "orient": "top"}},
                {"op": "add", "kind": "view", "value": {"type": "projected", "sheet": "s1", "from": "v1", "side": "bottom"}},
                ann(json!({"type": "linear", "view": "v1", "a": format!("b/{left}"), "b": format!("b/{right}"),
                    "along": "horizontal", "tolerance": {"symmetric": "0.1 mm"}})),
                ann(json!({"type": "linear", "view": "v1", "a": format!("b/{ey}"), "along": "vertical",
                    "tolerance": {"deviation": ["0.1 mm", "0 mm"]}})),
                ann(json!({"type": "diameter", "view": "v1", "of": format!("b/{wall}"), "tolerance": {"fit": "H7"}})),
                ann(json!({"type": "radius", "view": "v1", "of": format!("b/{wall}"), "tolerance": {"reference": true}})),
                ann(json!({"type": "angular", "view": "v1", "a": format!("b/{ex}"), "b": format!("b/{ey}")})),
                ann(json!({"type": "ordinate", "view": "v1", "datum": format!("b/{v1}"), "of": format!("b/{vf}"), "along": "horizontal"})),
                ann(json!({"type": "hole_callout", "view": "v1", "of": format!("b/{wall}")})),
                ann(json!({"type": "linear", "view": "v2", "a": format!("b/{v0}"), "b": format!("b/{v1}"),
                    "along": "vertical", "tolerance": {"limits": ["0.05 mm", "-0.05 mm"]}})),
                ann(json!({"type": "centre_mark", "view": "v1", "of": format!("b/{wall}")})),
                ann(json!({"type": "note", "sheet": "s1", "text": "BREAK ALL EDGES\nPART {number}"})),
                ann(json!({"type": "datum_feature", "view": "v2", "letter": "A", "on": format!("b/{top}")})),
                ann(json!({"type": "feature_control_frame", "view": "v1", "on": format!("b/{wall}"),
                    "characteristic": "position", "rows": [{"tolerance": "0.1 mm", "diameter": true,
                    "condition": "m", "datums": ["A"]}]})),
                ann(json!({"type": "surface_finish", "view": "v2", "on": format!("b/{top}"), "ra": "1.6 um",
                    "process": "removal"}))
            ]}));
            let mut lines = Vec::new();
            let get = call(&mut session, "drawing.get", json!({"part": "p", "drawing": "d", "items": true}));
            let mut get = get.result;
            get.as_object_mut().unwrap().remove("revision");
            lines.push(format!("plate get {:x}", md(ryucad::doc::canonical::to_string(&get).as_bytes())));
            let lint = call(&mut session, "drawing.lint", json!({"part": "p", "drawing": "d"}));
            lines.push(format!("plate lint {:x}", md(ryucad::doc::canonical::to_string(&lint.result).as_bytes())));
            for (what, params) in [
                ("pdf", json!({"format": "pdf"})),
                ("svg", json!({"format": "svg"})),
                ("dxf", json!({"format": "dxf"})),
            ] {
                let mut p = params;
                p["part"] = json!("p");
                p["drawing"] = json!("d");
                let a = call(&mut session, "drawing.export", p);
                lines.push(format!("plate {what} {:x}", md(&a.binary.unwrap())));
            }
            let a = call(&mut session, "drawing.render", json!({"part": "p", "drawing": "d", "scale": 1.0}));
            lines.push(format!("plate png {:x}", md(&a.binary.unwrap())));
            lines
        }));
    }
    assert_eq!(answers[0], answers[1], "one thread and four");
    for l in &answers[0] {
        s.str(l);
    }
}

/// Builds, in a pool of `threads`, a project through the protocol by
/// `make`, then each of `parts` from nothing over its files (the parts it
/// inserts first): each shown solid's key, the feature showing it, its
/// hash and its body's dump, and the part's hash.
fn inserted_lines(
    threads: usize,
    parts: &[&str],
    make: impl Fn(&mut ryucad::session::Session) + Sync,
) -> Vec<String> {
    use ryucad::assembly::{Pins, Rebuild, Store};
    rayon::ThreadPoolBuilder::new()
        .num_threads(threads)
        .build()
        .unwrap()
        .install(|| {
            let dir = tempfile::tempdir().unwrap();
            ryucad::server::init(dir.path(), None).unwrap();
            let mut session = ryucad::session::Session::open(dir.path()).unwrap();
            make(&mut session);
            let project = session.project().clone();
            let pins = Pins::new();
            let mut r = Rebuild::new(&project, &pins, Store::default());
            let mut out = Vec::new();
            for part in parts {
                let id = Id::parse(part, "part").unwrap();
                let result = r.result(&id).unwrap().clone();
                let p = project.part(&id).unwrap();
                let solids = ryucad::solid::Solids::of(p);
                for shown in result.shown(&solids) {
                    out.push(shown.solid.to_string());
                    if let Some((f, b)) = shown.state {
                        out.push(f.to_string());
                        out.push(b.hash.clone());
                        out.push(b.body.dump());
                    }
                }
                out.push(result.hash.clone());
            }
            out
        })
}

/// Calls `method` on `s`, panicking on an error.
fn must_call(s: &mut ryucad::session::Session, method: &str, params: serde_json::Value) {
    ryucad::server::handle(
        s,
        ryucad::proto::Request::from_rpc(method, Some(params.clone())).unwrap(),
    )
    .unwrap_or_else(|e| panic!("{method} {params}: {e:?}"));
}

/// pcb: a board and a part on it.
fn pcb(s: &mut ryucad::session::Session) {
    use serde_json::json;
    must_call(s, "part.create", json!({"part": "pcb"}));
    must_call(
        s,
        "feature.add",
        json!({"part": "pcb", "type": "box", "id": "board",
               "params": {"x": "30 mm", "y": "20 mm", "z": "1.6 mm"}}),
    );
    must_call(
        s,
        "feature.add",
        json!({"part": "pcb", "type": "cylinder", "id": "u1",
               "params": {"radius": "2 mm", "height": "5 mm"},
               "placement": {"origin": ["8 mm", "6 mm", "1.6 mm"]}}),
    );
}

/// Inserts (design 521): a board of two solids inserted twice, once
/// turned about z off the identity, a boolean taking one inserted solid as
/// its tool, a fillet on another's rim, and an insert of a part that
/// inserts; each shown solid's key, its body's dump and the part's hash,
/// on 1 and 4 threads.
fn inserts_section(golden: &mut Golden) {
    use serde_json::json;
    let mut s = golden.section("inserts");
    let make = |s: &mut ryucad::session::Session| {
        pcb(s);
        must_call(s, "part.create", json!({"part": "mid"}));
        must_call(
            s,
            "feature.add",
            json!({"part": "mid", "type": "box", "id": "base",
                   "params": {"x": "40 mm", "y": "30 mm", "z": "6 mm"},
                   "placement": {"origin": ["-5 mm", "-5 mm", "-4 mm"]}}),
        );
        must_call(
            s,
            "feature.add",
            json!({"part": "mid", "type": "insert", "id": "a", "of": "pcb", "rev": "working"}),
        );
        must_call(
            s,
            "feature.add",
            json!({"part": "mid", "type": "insert", "id": "t", "of": "pcb", "rev": "working",
                   "placement": {"origin": ["60 mm", "3 mm", "1 mm"], "z": [0, 0, 1], "x": [0, 1, 0]}}),
        );
        must_call(
            s,
            "feature.add",
            json!({"part": "mid", "type": "boolean", "id": "cut", "op": "subtract",
                   "target": "base", "tools": ["a/u1"]}),
        );
        must_call(s, "part.create", json!({"part": "top"}));
        must_call(
            s,
            "feature.add",
            json!({"part": "top", "type": "insert", "id": "m", "of": "mid", "rev": "working",
                   "placement": {"origin": ["0 mm", "0 mm", "20 mm"]}}),
        );
    };
    let one = inserted_lines(1, &["mid", "top"], make);
    let four = inserted_lines(4, &["mid", "top"], make);
    assert_eq!(one, four, "1 thread vs 4");
    for l in &one {
        s.str(l);
    }
}

/// Deletes of bodies: a founder, an inserted solid by key and a whole
/// insert; the shown keys and the part's hash.
fn body_deletes_section(golden: &mut Golden) {
    use serde_json::json;
    let mut s = golden.section("body_deletes");
    let make = |s: &mut ryucad::session::Session| {
        pcb(s);
        must_call(s, "part.create", json!({"part": "p"}));
        for (id, x) in [("a", "0 mm"), ("b", "20 mm")] {
            must_call(
                s,
                "feature.add",
                json!({"part": "p", "type": "box", "id": id,
                       "params": {"x": "5 mm", "y": "5 mm", "z": "5 mm"},
                       "placement": {"origin": [x, "40 mm", "0 mm"]}}),
            );
        }
        for id in ["i", "j"] {
            must_call(
                s,
                "feature.add",
                json!({"part": "p", "type": "insert", "id": id, "of": "pcb", "rev": "working"}),
            );
        }
        must_call(
            s,
            "feature.add",
            json!({"part": "p", "type": "delete_body", "id": "d",
                   "solids": ["b", "i/u1", "j"]}),
        );
    };
    let one = inserted_lines(1, &["p"], make);
    let four = inserted_lines(4, &["p"], make);
    assert_eq!(one, four, "1 thread vs 4");
    for l in &one {
        s.str(l);
    }
}

/// Mirrors that drop their source (#1517): pcb inserted, its board
/// mirrored about yz as a new copy that doesn't keep it, and a founder
/// `a` mirrored about zx likewise; the shown keys (u1, and the two
/// copies), their dumps and the part's hash, on 1 and 4 threads.
fn mirror_drops_section(golden: &mut Golden) {
    use serde_json::json;
    let mut s = golden.section("mirror_drops");
    let make = |s: &mut ryucad::session::Session| {
        pcb(s);
        must_call(s, "part.create", json!({"part": "p"}));
        must_call(
            s,
            "feature.add",
            json!({"part": "p", "type": "box", "id": "a",
                   "params": {"x": "5 mm", "y": "5 mm", "z": "5 mm"},
                   "placement": {"origin": ["0 mm", "40 mm", "0 mm"]}}),
        );
        must_call(
            s,
            "feature.add",
            json!({"part": "p", "type": "insert", "id": "i", "of": "pcb", "rev": "working"}),
        );
        for (id, solid, plane) in [("rb", "i/board", "yz"), ("ra", "a", "zx")] {
            must_call(
                s,
                "feature.add",
                json!({"part": "p", "type": "mirror", "id": id, "solid": solid,
                       "plane": plane, "operation": "new", "keep": false}),
            );
        }
    };
    let one = inserted_lines(1, &["p"], make);
    let four = inserted_lines(4, &["p"], make);
    assert_eq!(one, four, "1 thread vs 4");
    for l in &one {
        s.str(l);
    }
}

/// One test per section (`section::<name>`), each checking only its own
/// line of the golden file, so no one test runs long and they run in
/// parallel (issue #441); `section::listed` keeps the file to these
/// sections. `UPDATE_GOLDEN=1` rewrites each test's line in place.
macro_rules! sections {
    ($golden:ident; $($name:ident => $make:expr),* $(,)?) => {
        mod section {
            use super::*;
            $(
                #[test]
                fn $name() {
                    let mut $golden = Golden::new(GOLDEN);
                    $make;
                    $golden.finish_part();
                }
            )*

            #[test]
            fn listed() {
                Golden::check_names(GOLDEN, &[$(stringify!($name)),*]);
            }
        }
    };
}

/// The transfer report (design 448): OCCT's assembly and NIST CTC 01
/// imported (references, as an agent imports them), each answer's and
/// `import.report --detail`'s `transfer`; the OCCT-style external
/// assembly's refusal; the assembly exported, its `transfer`. Canonical
/// JSON, on one thread and on four.
fn transfer_section(golden: &mut Golden) {
    let mut s = golden.section("transfer");
    let data = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../ryustep/tests");
    let files = [
        data.join("data/occt/assembly.stp"),
        data.join("corpus/nist_ctc_01_asme1_rd.stp"),
    ];
    let mut runs = Vec::new();
    for threads in [1, 4] {
        let pool = rayon::ThreadPoolBuilder::new()
            .num_threads(threads)
            .build()
            .unwrap();
        let dir = tempfile::tempdir().unwrap();
        ryucad::server::init(dir.path(), None).unwrap();
        let mut session = ryucad::session::Session::open(dir.path()).unwrap();
        let mut out = Vec::new();
        let mut root = None;
        for f in &files {
            let req = |m: &str, p: serde_json::Value| {
                ryucad::proto::Request::from_rpc(m, Some(p)).unwrap()
            };
            let v = pool
                .install(|| {
                    ryucad::server::handle(
                        &mut session,
                        req("import", serde_json::json!({"path": f})),
                    )
                })
                .unwrap();
            out.push(ryucad::doc::canonical::to_string(&v["transfer"]));
            if root.is_none() {
                root = v["parts"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .find(|p| p["kind"] == "assembly")
                    .map(|p| p["part"].as_str().unwrap().to_owned());
            }
            let stored = v["file"]["path"].as_str().unwrap().to_owned();
            let r = pool
                .install(|| {
                    ryucad::server::handle(
                        &mut session,
                        req(
                            "import.report",
                            serde_json::json!({"file": stored, "detail": true}),
                        ),
                    )
                })
                .unwrap();
            out.push(ryucad::doc::canonical::to_string(&r["transfer"]));
        }
        let ext = serde_json::json!({"path": data.join("data/external/occt_style.stp")});
        let req = ryucad::proto::Request::from_rpc("import", Some(ext)).unwrap();
        let e = pool
            .install(|| ryucad::server::handle(&mut session, req))
            .unwrap_err();
        // Where the fixture is differs from machine to machine.
        let mut details = e.details.clone();
        details["path"] = serde_json::json!("occt_style.stp");
        details["transfer"]["file"] = serde_json::json!("occt_style.stp");
        for m in details["missing"].as_array_mut().into_iter().flatten() {
            m["referenced_by"] = serde_json::json!("occt_style.stp");
            m["searched"] = serde_json::json!(["."]);
        }
        out.push(ryucad::doc::canonical::to_string(&details));
        let params = serde_json::json!({"part": root.expect("an assembly"),
                                        "time_stamp": "2026-10-27T00:00:00", "file_name": "a.step"});
        let req = ryucad::proto::Request::from_rpc("export", Some(params)).unwrap();
        let a = pool
            .install(|| ryucad::server::answer_live(&mut session, None, None, req))
            .unwrap();
        out.push(ryucad::doc::canonical::to_string(&a.result["transfer"]));
        runs.push(out);
    }
    assert_eq!(runs[0], runs[1], "one thread and four");
    for x in &runs[0] {
        s.str(x);
    }
}

/// A skipped export's transfer (ryucad 37.A, #593): a box with a cut
/// that empties it (`body_emptied`; a cut that misses no longer fails,
/// #816), exported as STEP with `skip_failing`; the answer's `skipped`
/// and `transfer`, which holds the `features` entry, canonical, on one
/// thread and four.
fn transfer_skipped_section(golden: &mut Golden) {
    let mut s = golden.section("transfer_skipped");
    let mut runs = Vec::new();
    for threads in [1, 4] {
        let pool = rayon::ThreadPoolBuilder::new()
            .num_threads(threads)
            .build()
            .unwrap();
        let dir = tempfile::tempdir().unwrap();
        ryucad::server::init(dir.path(), None).unwrap();
        let mut session = ryucad::session::Session::open(dir.path()).unwrap();
        {
            let mut call = |m: &str, p: serde_json::Value| {
                let req = ryucad::proto::Request::from_rpc(m, Some(p)).unwrap();
                ryucad::server::handle(&mut session, req).unwrap_or_else(|e| panic!("{m}: {e}"));
            };
            call("part.create", serde_json::json!({"part": "p"}));
            call(
                "feature.add",
                serde_json::json!({"part": "p", "type": "box", "id": "b",
                                   "params": {"x": 10, "y": 20, "z": 5}}),
            );
            call(
                "feature.add",
                serde_json::json!({"part": "p", "type": "box", "id": "miss", "operation": "cut",
                                   "targets": ["b"], "params": {"x": 100, "y": 100, "z": 100},
                                   "placement": {"origin": [-50, -50, -50]}}),
            );
        }
        let params = serde_json::json!({"part": "p", "skip_failing": true,
                                        "time_stamp": "2026-12-07T00:00:00", "file_name": "p.step"});
        let req = ryucad::proto::Request::from_rpc("export", Some(params)).unwrap();
        let a = pool
            .install(|| ryucad::server::answer_live(&mut session, None, None, req))
            .unwrap();
        assert_eq!(a.result["skipped"][0]["code"], "body_emptied");
        assert!(
            a.result["transfer"]["omitted"]
                .as_array()
                .unwrap()
                .iter()
                .any(|o| o["what"] == "features"),
            "{}",
            a.result
        );
        let mut skipped = a.result["skipped"].clone();
        // The message's wording isn't the golden's subject.
        for x in skipped.as_array_mut().into_iter().flatten() {
            x.as_object_mut().unwrap().remove("message");
        }
        runs.push(vec![
            ryucad::doc::canonical::to_string(&skipped),
            ryucad::doc::canonical::to_string(&a.result["transfer"]),
        ]);
    }
    assert_eq!(runs[0], runs[1], "one thread and four");
    for x in &runs[0] {
        s.str(x);
    }
}

/// External-reference assemblies (design 448, plan 24.D): the committed
/// set imported as references (an agent's default) and flattened; each
/// answer's parts, instances and `external` lines without the machine's
/// paths, and every body's hash. One thread and four. The flattened
/// bodies are healed under their shape keys, their names derived again
/// under their features' (#813, plan 33.C): the box's hash and dump moved
/// then (its entities ordered and sensed as the shape key's ties set, the
/// same names), the pins' didn't.
fn external_imports_section(golden: &mut Golden) {
    let mut s = golden.section("external_imports");
    let set = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../ryustep/tests/data/external/set/asm.stp");
    let mut runs = Vec::new();
    for threads in [1, 4] {
        let pool = rayon::ThreadPoolBuilder::new()
            .num_threads(threads)
            .build()
            .unwrap();
        let dir = tempfile::tempdir().unwrap();
        ryucad::server::init(dir.path(), None).unwrap();
        let mut session = ryucad::session::Session::open(dir.path()).unwrap();
        let mut out = Vec::new();
        for params in [
            serde_json::json!({"path": set}),
            serde_json::json!({"path": set, "flatten": true, "part": "rig"}),
        ] {
            let req = ryucad::proto::Request::from_rpc("import", Some(params)).unwrap();
            let mut v = pool
                .install(|| ryucad::server::handle(&mut session, req))
                .unwrap();
            for x in v["external"].as_array_mut().unwrap() {
                x["source"] = serde_json::json!("…");
            }
            out.push(ryucad::doc::canonical::to_string(&v["parts"]));
            out.push(ryucad::doc::canonical::to_string(&v["external"]));
            out.push(ryucad::doc::canonical::to_string(&v["file"]));
        }
        let parts: Vec<ryucad::doc::id::Id> = session.project().parts.keys().cloned().collect();
        for part in &parts {
            let r = pool.install(|| session.rebuilt(part).unwrap().clone());
            assert_eq!(r.failed(), 0, "{part}: {:?}", r.features);
            out.push(part.to_string());
            for (id, o) in &r.features {
                out.push(id.to_string());
                for (solid, b) in o.as_ref().unwrap().solids() {
                    out.push(solid.to_string());
                    out.push(b.body.dump());
                }
            }
        }
        runs.push(out);
    }
    assert_eq!(runs[0], runs[1], "one thread and four");
    for x in &runs[0] {
        s.str(x);
    }
}

/// Appearance exchange (design 448, plan 24.B): ryustep's painted
/// fixtures imported (the block; the rack as an assembly and flattened),
/// each part's `appearance.get` solids; the showcase coloured as the
/// `appearance` section colours it, exported to STEP, its bytes hashed.
/// On one thread and on four.
fn styles_section(golden: &mut Golden) {
    use serde_json::json;
    let mut s = golden.section("styles");
    let data =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../ryustep/tests/data/styles");
    let mut runs = Vec::new();
    for threads in [1, 4] {
        let pool = rayon::ThreadPoolBuilder::new()
            .num_threads(threads)
            .build()
            .unwrap();
        let req =
            |m: &str, p: serde_json::Value| ryucad::proto::Request::from_rpc(m, Some(p)).unwrap();
        let mut out = Vec::new();
        for (file, flatten) in [
            ("painted.stp", false),
            ("painted_assembly.stp", false),
            ("painted_assembly.stp", true),
        ] {
            let dir = tempfile::tempdir().unwrap();
            ryucad::server::init(dir.path(), None).unwrap();
            let mut session = ryucad::session::Session::open(dir.path()).unwrap();
            let v = pool
                .install(|| {
                    ryucad::server::handle(
                        &mut session,
                        req(
                            "import",
                            json!({"path": data.join(file), "solid": true, "flatten": flatten}),
                        ),
                    )
                })
                .unwrap();
            out.push(ryucad::doc::canonical::to_string(&v["transfer"]));
            for p in v["parts"].as_array().unwrap() {
                let a = pool
                    .install(|| {
                        ryucad::server::handle(
                            &mut session,
                            req("appearance.get", json!({"part": p["part"]})),
                        )
                    })
                    .unwrap();
                out.push(ryucad::doc::canonical::to_string(&a["solids"]));
            }
        }
        let (_dir, mut session) = showcase();
        for (entities, look) in [
            (json!(["show"]), json!({"colour": "#4a78c2"})),
            (json!(["show/sphere"]), json!({"opacity": 0.35})),
        ] {
            let mut p = look;
            p["entities"] = entities;
            ryucad::server::handle(&mut session, req("appearance.set", p)).unwrap();
        }
        let params = json!({"part": "show", "time_stamp": "2026-11-11T00:00:00",
                            "file_name": "show.step"});
        let a = pool
            .install(|| {
                ryucad::server::answer_live(&mut session, None, None, req("export", params))
            })
            .unwrap();
        out.push(format!(
            "{:x}",
            md(
                ryukei_testkit::unversioned(std::str::from_utf8(&a.binary.unwrap()).unwrap())
                    .as_bytes()
            )
        ));
        runs.push(out);
    }
    assert_eq!(runs[0], runs[1], "one thread and four");
    for x in &runs[0] {
        s.str(x);
    }
}

/// Materials and properties (design 448, plan 24.C): the vendor's file
/// imported into a project declaring three of its attributes, with a
/// library whose density differs; then its next version over it, a
/// person's edit between; then the part exported. The transfer, the
/// warnings, the properties, the file properties and the export's bytes,
/// the same on one thread and four.
fn properties_section(golden: &mut Golden) {
    let mut s = golden.section("properties");
    let data =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../ryustep/tests/data/properties");
    let mut runs = Vec::new();
    for threads in [1, 4] {
        let pool = rayon::ThreadPoolBuilder::new()
            .num_threads(threads)
            .build()
            .unwrap();
        let dir = tempfile::tempdir().unwrap();
        ryucad::server::init(dir.path(), None).unwrap();
        let mut session = ryucad::session::Session::open(dir.path()).unwrap();
        let mut h = |m: &str, p: serde_json::Value| {
            let req = ryucad::proto::Request::from_rpc(m, Some(p)).unwrap();
            pool.install(|| ryucad::server::handle(&mut session, req))
                .unwrap()
        };
        h(
            "pdm.configure",
            serde_json::json!({"properties": {
                "supplier": {"type": "string"},
                "batch_size": {"type": "integer"},
                "wall_thickness": {"type": "quantity", "dim": "length"}
            }}),
        );
        h(
            "materials.set",
            serde_json::json!({"name": "6061-T6", "density": "2650 kg/m^3"}),
        );
        let mut out = Vec::new();
        let v = h(
            "import",
            serde_json::json!({"path": data.join("vendor.stp"), "solid": true}),
        );
        let part = v["parts"][0]["part"].clone();
        let stored = v["file"]["path"].clone();
        out.push(ryucad::doc::canonical::to_string(&v["transfer"]));
        out.push(ryucad::doc::canonical::to_string(&v["warnings"]));
        let props = |h: &mut dyn FnMut(&str, serde_json::Value) -> serde_json::Value| {
            let g = h("props.get", serde_json::json!({"part": part}));
            ryucad::doc::canonical::to_string(&serde_json::json!([g["properties"], g["file"]]))
        };
        out.push(props(&mut h));
        h(
            "props.set",
            serde_json::json!({"part": part, "properties": {"wall_thickness": "4 mm"}}),
        );
        let u = h(
            "import",
            serde_json::json!({"path": data.join("vendor_v2.stp"), "update": stored}),
        );
        out.push(ryucad::doc::canonical::to_string(&u["warnings"]));
        out.push(props(&mut h));
        drop(h);
        let params = serde_json::json!({"part": part, "time_stamp": "2026-11-11T00:00:00", "file_name": "v.step"});
        let req = ryucad::proto::Request::from_rpc("export", Some(params)).unwrap();
        let a = pool
            .install(|| ryucad::server::answer_live(&mut session, None, None, req))
            .unwrap();
        out.push(format!(
            "{:x}",
            md(
                ryukei_testkit::unversioned(std::str::from_utf8(&a.binary.unwrap()).unwrap())
                    .as_bytes()
            )
        ));
        runs.push(out);
    }
    assert_eq!(runs[0], runs[1], "one thread and four");
    for x in &runs[0] {
        s.str(x);
    }
}

/// Every export fixture of the `exports` section, its parts coloured: the
/// STEP file with its appearance holds every instance the file without it
/// has, numbered as it numbers them (design 448: geometry never moves).
#[test]
fn styles_move_no_geometry_instance() {
    type Fixture = fn() -> (tempfile::TempDir, ryucad::session::Session);
    let fixtures: [(Fixture, &str); 3] = [(assembled, "frame"), (blended, "bl"), (swept, "sw")];
    for (make, part) in fixtures {
        let (_dir, mut session) = make();
        let parts: Vec<String> = session
            .project()
            .parts
            .iter()
            .filter(|(_, p)| {
                !p.file
                    .as_ref()
                    .is_ok_and(|f| f.kind == ryucad::doc::files::PartKind::Assembly)
            })
            .map(|(id, _)| id.to_string())
            .collect();
        for p in &parts {
            let req = ryucad::proto::Request::from_rpc(
                "appearance.set",
                Some(serde_json::json!({"entities": [p], "colour": "#808080", "opacity": 0.75})),
            )
            .unwrap();
            ryucad::server::handle(&mut session, req).unwrap();
        }
        let export = |session: &mut ryucad::session::Session, appearance: bool| {
            let params = serde_json::json!({"part": part, "time_stamp": "2026-10-27T00:00:00",
                                            "file_name": "x.step", "appearance": appearance});
            let req = ryucad::proto::Request::from_rpc("export", Some(params)).unwrap();
            ryucad::server::answer_live(session, None, None, req)
                .unwrap()
                .binary
                .unwrap()
        };
        let plain = ryustep::part21::parse(&export(&mut session, false)).unwrap();
        let styled = ryustep::part21::parse(&export(&mut session, true)).unwrap();
        assert!(styled.instances.len() > plain.instances.len(), "{part}");
        assert_eq!(
            format!("{:?}", &styled.instances[..plain.instances.len()]),
            format!("{:?}", plain.instances),
            "{part}"
        );
    }
}

/// Every export fixture of the `exports` section, its parts given a
/// material and a property: the STEP file with them holds every instance
/// the file without them has, numbered as it numbers them (design 448,
/// plan 24.C: geometry never moves).
#[test]
fn properties_move_no_geometry_instance() {
    type Fixture = fn() -> (tempfile::TempDir, ryucad::session::Session);
    let fixtures: [(Fixture, &str); 3] = [(assembled, "frame"), (blended, "bl"), (swept, "sw")];
    let call = |session: &mut ryucad::session::Session, method: &str, params: serde_json::Value| {
        let req = ryucad::proto::Request::from_rpc(method, Some(params)).unwrap();
        ryucad::server::handle(session, req).unwrap();
    };
    for (make, part) in fixtures {
        let (_dir, mut session) = make();
        call(
            &mut session,
            "pdm.configure",
            serde_json::json!({"properties": {"finish": {"type": "string"}}}),
        );
        call(
            &mut session,
            "materials.set",
            serde_json::json!({"name": "Steel", "density": "7850 kg/m^3"}),
        );
        let parts: Vec<String> = session
            .project()
            .parts
            .iter()
            .filter(|(_, p)| {
                !p.file
                    .as_ref()
                    .is_ok_and(|f| f.kind == ryucad::doc::files::PartKind::Assembly)
            })
            .map(|(id, _)| id.to_string())
            .collect();
        for p in &parts {
            call(
                &mut session,
                "props.set",
                serde_json::json!({"part": p, "properties": {"material": "Steel", "finish": "red"}}),
            );
        }
        let export = |session: &mut ryucad::session::Session, properties: bool| {
            let params = serde_json::json!({"part": part, "time_stamp": "2026-10-27T00:00:00",
                                            "file_name": "x.step", "properties": properties});
            let req = ryucad::proto::Request::from_rpc("export", Some(params)).unwrap();
            ryucad::server::answer_live(session, None, None, req)
                .unwrap()
                .binary
                .unwrap()
        };
        let plain = ryustep::part21::parse(&export(&mut session, false)).unwrap();
        let with = ryustep::part21::parse(&export(&mut session, true)).unwrap();
        assert!(with.instances.len() > plain.instances.len(), "{part}");
        assert_eq!(
            format!("{:?}", &with.instances[..plain.instances.len()]),
            format!("{:?}", plain.instances),
            "{part}"
        );
    }
}

/// Design 603's `script` section: the scripted project (8 leaves, 24
/// instances) built by one batch of ensures and, over a copy of the same
/// empty project, request by request: the same files, byte for byte,
/// whose parts' files and rebuild hashes are hashed.
fn script_section(golden: &mut Golden) {
    use std::collections::BTreeMap;
    fn files(root: &std::path::Path, rel: &str, out: &mut BTreeMap<String, Vec<u8>>) {
        for e in std::fs::read_dir(root.join(rel)).unwrap() {
            let e = e.unwrap();
            let name = e.file_name().to_string_lossy().into_owned();
            if name.starts_with('.') {
                continue;
            }
            let r = if rel.is_empty() {
                name
            } else {
                format!("{rel}/{name}")
            };
            if e.file_type().unwrap().is_dir() {
                files(root, &r, out);
            } else {
                out.insert(r, std::fs::read(e.path()).unwrap());
            }
        }
    }
    fn copy(from: &std::path::Path, to: &std::path::Path) {
        std::fs::create_dir_all(to).unwrap();
        for e in std::fs::read_dir(from).unwrap() {
            let e = e.unwrap();
            if e.file_type().unwrap().is_dir() {
                copy(&e.path(), &to.join(e.file_name()));
            } else {
                std::fs::copy(e.path(), to.join(e.file_name())).unwrap();
            }
        }
    }
    let mut s = golden.section("script");
    let script = common::scripted::Script::new(8, 24);
    let dir = tempfile::tempdir().unwrap();
    let (a_root, b_root) = (dir.path().join("a"), dir.path().join("b"));
    std::fs::create_dir(&a_root).unwrap();
    ryucad::server::init(&a_root, None).unwrap();
    {
        let mut a = ryucad::session::Session::open(&a_root).unwrap();
        common::must(&mut a, "pdm.init", serde_json::json!({}));
    }
    copy(&a_root, &b_root);
    let mut a = ryucad::session::Session::open(&a_root).unwrap();
    let mut b = ryucad::session::Session::open(&b_root).unwrap();
    common::must(&mut a, "batch", script.batch());
    for (m, p) in script.singles() {
        common::must(&mut b, &m, p);
    }
    let (mut fa, mut fb) = (BTreeMap::new(), BTreeMap::new());
    files(&a_root, "", &mut fa);
    files(&b_root, "", &mut fb);
    assert_eq!(fa.keys().collect::<Vec<_>>(), fb.keys().collect::<Vec<_>>());
    for (k, v) in &fa {
        assert!(fb[k] == *v, "{k} differs between the batch and one by one");
    }
    for p in &script.parts {
        let id = Id::parse(&p.id, "part").unwrap();
        s.str(&p.id);
        for (k, v) in fa.range(format!("parts/{}/", p.id)..format!("parts/{}0", p.id)) {
            s.str(k);
            s.bytes(v);
        }
        let (ha, hb) = (
            a.rebuilt(&id).unwrap().hash.clone(),
            b.rebuilt(&id).unwrap().hash.clone(),
        );
        assert_eq!(ha, hb, "{}", p.id);
        s.str(&ha);
    }
}

sections! {
    golden;
    units => units_section(&mut golden),
    expressions => expressions_section(&mut golden),
    placement => placement_section(&mut golden),
    rebuild => rebuild_section(&mut golden),
    display => display_section(&mut golden),
    render => render_section(&mut golden),
    compare => compare_section(&mut golden),
    sweeps => sweeps_section(&mut golden),
    text => text_section(&mut golden),
    references => references_section(&mut golden),
    solids => solids_section(&mut golden),
    blends => blends_section(&mut golden),
    shells => shells_section(&mut golden),
    offsets => offsets_section(&mut golden),
    tweaks => tweaks_section(&mut golden),
    drafts => drafts_section(&mut golden),
    deletes => deletes_section(&mut golden),
    inserts => inserts_section(&mut golden),
    body_deletes => body_deletes_section(&mut golden),
    topology_tweaks => topology_tweaks_section(&mut golden),
    blend_edits => blend_edits_section(&mut golden),
    partial_blend_delete => partial_blend_delete_section(&mut golden),
    draft_reports => draft_reports_section(&mut golden),
    mirrors => mirrors_section(&mut golden),
    mirror_drops => mirror_drops_section(&mut golden),
    splits => splits_section(&mut golden),
    sheet_metal => sheet_metal_section(&mut golden),
    sheet_metal_report => sheet_metal_report_section(&mut golden),
    sheet_metal_flat => sheet_metal_flat_section(&mut golden),
    formed_flat => formed_flat_section(&mut golden),
    louvred_flat => louvred_flat_section(&mut golden),
    beaded_flat => beaded_flat_section(&mut golden),
    open_flat => open_flat_section(&mut golden),
    bead_ends_flat => bead_ends_flat_section(&mut golden),
    holes => drilled_section(&mut golden, "holes", true),
    patterns => drilled_section(&mut golden, "patterns", false),
    hole_specs => hole_specs_section(&mut golden),
    hole_geometry => hole_geometry_section(&mut golden),
    hole_checks => hole_checks_section(&mut golden),
    mfg => mfg_section(&mut golden),
    hole_places => hole_places_section(&mut golden),
    hole_exchange => hole_exchange_section(&mut golden),
    sketch_drawing => sketch_drawing_section(&mut golden),
    text_drawing => text_drawing_section(&mut golden),
    diff => diff_section(&mut golden),
    merge => merge_section(&mut golden),
    pdm => pdm_section(&mut golden),
    pdm_teams => pdm_teams_section(&mut golden),
    boms => boms_section(&mut golden),
    bom_xlsx => bom_xlsx_section(&mut golden),
    assemblies => assemblies_section(&mut golden),
    mates => mates_section(&mut golden),
    limits => limits_section(&mut golden),
    mate_frames => mate_frames_section(&mut golden),
    motions => motions_section(&mut golden),
    motion_renders => motion_renders_section(&mut golden),
    instance_patterns => instance_patterns_section(&mut golden),
    interference => interference_section(&mut golden),
    measure => measure_section(&mut golden),
    imports => imports_section(&mut golden),
    reference_imports => reference_imports_section(&mut golden),
    reference_interference => reference_interference_section(&mut golden),
    flatten => flatten_section(&mut golden),
    exports => exports_section(&mut golden),
    transfer => transfer_section(&mut golden),
    transfer_skipped => transfer_skipped_section(&mut golden),
    external_imports => external_imports_section(&mut golden),
    styles => styles_section(&mut golden),
    properties => properties_section(&mut golden),
    formats => formats_section(&mut golden),
    views => views_section(&mut golden),
    appearance => appearance_section(&mut golden),
    sections => sections_section(&mut golden),
    xray => xray_section(&mut golden),
    explodes => explodes_section(&mut golden),
    cache => cache_section(&mut golden),
    deps => deps_section(&mut golden),
    packages => packages_section(&mut golden),
    manufacture => manufacture_section(&mut golden),
    deps_structure => deps_structure_section(&mut golden),
    datums => datums_section(&mut golden),
    coordinate_systems => coordinate_systems_section(&mut golden),
    components => components_section(&mut golden),
    fasteners => fasteners_section(&mut golden),
    fields => fields_section(&mut golden),
    paths => paths_section(&mut golden),
    sweeps_along => sweeps_along_section(&mut golden),
    lofts => lofts_section(&mut golden),
    surfaces => surfaces_section(&mut golden),
    fills => fills_section(&mut golden),
    sews => sews_section(&mut golden),
    trims => trims_section(&mut golden),
    thickens => thickens_section(&mut golden),
    annotations => annotations_section(&mut golden),
    redlines => redlines_section(&mut golden),
    drawings => drawings_section(&mut golden),
    drawing_sections => drawing_sections_section(&mut golden),
    drawing_annotations => drawing_annotations_section(&mut golden),
    script => script_section(&mut golden),
    pcba => pcba_section(&mut golden),
    envelope => envelope_section(&mut golden),
}

/// The enclosure plate's envelope (ryueda 9.C): a 32 × 26 × 1.6 mm plate
/// with four ⌀3.2 holes 3.5 mm in from its corners, a 3 × 6 mm notch in
/// its left edge, one corner rounded 2 mm and a keepout sketch `lid`
/// (6 × 4 mm, `lid:top@2mm`), alike on one thread and four. Its text, with
/// the version and project ID taken out, is golden, and is ryueda's
/// fixture `crates/ryueda/tests/data/envelope/plate.envelope.json`:
/// written under `UPDATE_GOLDEN=1`, held to otherwise (ryueda's tests
/// can't run ryucad, as ryucad's can't run ryueda: 9.B's buck the other
/// way).
fn envelope_section(golden: &mut Golden) {
    use serde_json::json;
    let mut s = golden.section("envelope");
    let mut texts = Vec::new();
    for threads in [1, 4] {
        let text = rayon::ThreadPoolBuilder::new()
            .num_threads(threads)
            .build()
            .unwrap()
            .install(|| {
                let dir = tempfile::tempdir().unwrap();
                ryucad::server::init(dir.path(), None).unwrap();
                let mut m = ryucad::session::Session::open(dir.path()).unwrap();
                let mut must = |method: &str, p: serde_json::Value| common::must(&mut m, method, p);
                must("part.create", json!({"part": "plate"}));
                must("feature.add", json!({"part": "plate", "type": "box", "id": "b",
                                          "params": {"x": 32, "y": 26, "z": 1.6}}));
                must("feature.add", json!({"part": "plate", "type": "box", "id": "notch",
                                          "params": {"x": 4, "y": 6, "z": 4}, "operation": "cut",
                                          "targets": ["b"], "placement": {"origin": [-1, 10, -1]}}));
                let top_sketch = |must: &mut dyn FnMut(&str, serde_json::Value) -> serde_json::Value,
                                  id: &str,
                                  ops: serde_json::Value| {
                    must("feature.add", json!({"part": "plate", "type": "sketch", "id": id,
                        "placement": {"origin": [0, 0, 1.6], "x": [1, 0, 0], "z": [0, 0, 1]}}));
                    must("sketch.edit", json!({"part": "plate", "sketch": id, "ops": ops}));
                };
                top_sketch(&mut must, "holes", json!([
                    {"op": "add", "id": "p1", "type": "point", "at": [3.5, 3.5]},
                    {"op": "add", "id": "p2", "type": "point", "at": [28.5, 3.5]},
                    {"op": "add", "id": "p3", "type": "point", "at": [28.5, 22.5]},
                    {"op": "add", "id": "p4", "type": "point", "at": [3.5, 22.5]},
                    {"op": "add", "type": "fix", "a": "p1"}, {"op": "add", "type": "fix", "a": "p2"},
                    {"op": "add", "type": "fix", "a": "p3"}, {"op": "add", "type": "fix", "a": "p4"}]));
                must("feature.add", json!({"part": "plate", "type": "hole", "id": "h", "sketch": "holes",
                    "points": ["p1", "p2", "p3", "p4"], "diameter": 3.2, "depth": "through_all"}));
                let body = must("inspect", json!({"part": "plate", "feature": "h"}))["bodies"][0].clone();
                let named = |kind: &str, pick: &dyn Fn(&serde_json::Value) -> bool| -> String {
                    body[kind].as_array().unwrap().iter().find(|e| pick(e)).unwrap()["name"]
                        .as_str().unwrap().to_owned()
                };
                let near = |v: &serde_json::Value, p: [f64; 3]| {
                    (0..3).all(|k| (v["point"][k].as_f64().unwrap() - p[k]).abs() < 1e-9)
                };
                let lo = named("vertices", &|v| near(v, [0.032, 0.026, 0.0]));
                let hi = named("vertices", &|v| near(v, [0.032, 0.026, 0.0016]));
                let edge = named("edges", &|e| {
                    (e["start"] == lo.as_str() && e["end"] == hi.as_str())
                        || (e["start"] == hi.as_str() && e["end"] == lo.as_str())
                });
                must("feature.add", json!({"part": "plate", "type": "fillet", "id": "round",
                    "radius": 2, "edges": [format!("plate/b/{edge}")]}));
                top_sketch(&mut must, "lid", json!([
                    {"op": "add", "id": "p1", "type": "point", "at": [13, 11]},
                    {"op": "add", "id": "p2", "type": "point", "at": [19, 11]},
                    {"op": "add", "id": "p3", "type": "point", "at": [19, 15]},
                    {"op": "add", "id": "p4", "type": "point", "at": [13, 15]},
                    {"op": "add", "id": "l1", "type": "line", "start": "p1", "end": "p2"},
                    {"op": "add", "id": "l2", "type": "line", "start": "p2", "end": "p3"},
                    {"op": "add", "id": "l3", "type": "line", "start": "p3", "end": "p4"},
                    {"op": "add", "id": "l4", "type": "line", "start": "p4", "end": "p1"},
                    {"op": "add", "type": "fix", "a": "p1"}, {"op": "add", "type": "fix", "a": "p2"},
                    {"op": "add", "type": "fix", "a": "p3"}, {"op": "add", "type": "fix", "a": "p4"}]));
                let body = must("inspect", json!({"part": "plate", "feature": "round"}))["bodies"][0].clone();
                let top = body["faces"].as_array().unwrap().iter().find(|f| {
                    let sign = if f["reversed"] == true { -1.0 } else { 1.0 };
                    f["surface"]["type"] == "plane"
                        && f["surface"]["frame"]["z"][2].as_f64().unwrap() * sign > 0.5
                }).unwrap()["name"].as_str().unwrap().to_owned();
                let v = must("envelope", json!({"part": "plate", "face": format!("plate/b/{top}"),
                                               "keepouts": ["lid:top@2mm"]}));
                let mut d = ryu_mcad::envelope::read(v["document"].as_str().unwrap().as_bytes()).unwrap();
                d.source.ryucad = "0.0.0".into();
                d.source.project = "0".repeat(32);
                ryu_mcad::envelope::to_text(&d)
            });
        texts.push(text);
    }
    assert_eq!(texts[0], texts[1], "one thread and four");
    let text = &texts[0];
    let d = ryu_mcad::envelope::read(text.as_bytes()).unwrap();
    assert_eq!(d.circles.len(), 4, "{text}");
    assert_eq!(d.keepouts.len(), 1, "{text}");
    s.str(text);
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../ryueda/tests/data/envelope/plate.envelope.json");
    if std::env::var_os("UPDATE_GOLDEN").is_some() {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, text).unwrap();
    } else {
        let have = std::fs::read_to_string(&path).unwrap_or_default();
        let first = have
            .lines()
            .zip(text.lines())
            .find(|(a, b)| a != b)
            .map(|(a, b)| format!("committed {a:?}, written {b:?}"))
            .unwrap_or_else(|| "a line added or removed".to_owned());
        assert!(
            have == *text,
            "{} is stale ({first}): regenerate with UPDATE_GOLDEN=1",
            path.display()
        );
    }
}

/// The buck's PCBA (ryueda 9.B, `tests/data/pcba/buck.pcba.json`, which
/// ryueda writes): imported on one thread and four alike, its blank's
/// body hash, every instance's pose, and the assembly's STEP with its
/// time stamp fixed.
fn pcba_section(golden: &mut Golden) {
    use serde_json::json;
    let mut s = golden.section("pcba");
    let here = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let text = std::fs::read(here.join("tests/data/pcba/buck.pcba.json")).unwrap();
    let out = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(out.path().join("models")).unwrap();
    for e in std::fs::read_dir(here.join("../ryueda/tests/data/models")).unwrap() {
        let p = e.unwrap().path();
        if p.extension().is_some_and(|x| x == "step") {
            let b = std::fs::read(&p).unwrap();
            let b3 = blake3::hash(&b).to_hex().to_string();
            std::fs::write(out.path().join(format!("models/{b3}.step")), b).unwrap();
        }
    }
    let doc = out.path().join("buck.pcba.json");
    std::fs::write(&doc, &text).unwrap();
    let mut answers = Vec::new();
    for threads in [1, 4] {
        let lines = rayon::ThreadPoolBuilder::new()
            .num_threads(threads)
            .build()
            .unwrap()
            .install(|| {
                let dir = tempfile::tempdir().unwrap();
                ryucad::server::init(dir.path(), None).unwrap();
                let mut session = ryucad::session::Session::open(dir.path()).unwrap();
                let v = common::must(&mut session, "import", json!({"path": doc, "solid": true}));
                let asm = Id::parse(v["pcba"]["assembly"].as_str().unwrap(), "part").unwrap();
                let board = Id::parse(v["pcba"]["board"].as_str().unwrap(), "part").unwrap();
                let mut lines = Vec::new();
                let r = session.rebuilt(&board).unwrap().clone();
                for (id, o) in &r.features {
                    for (solid, b) in o.as_ref().unwrap().solids() {
                        lines.push(format!("blank {id} {solid} {}", b.hash));
                    }
                }
                let p = session.project().part(&asm).unwrap().clone();
                for fid in p.order() {
                    if let Some(Ok(Feature::Instance(i))) = p.features.get(fid) {
                        lines.push(format!(
                            "instance {fid} {} {}",
                            i.part,
                            ryucad::doc::canonical::to_string(&i.pose.to_json())
                        ));
                    }
                }
                let stp = dir.path().join("buck.stp");
                let req = ryucad::proto::Request::from_rpc(
                    "export",
                    Some(
                        json!({"part": asm, "out": stp, "unit": "mm", "schema": "ap214",
                                "time_stamp": "2026-01-01T00:00:00"}),
                    ),
                )
                .unwrap();
                if let Err(e) = ryucad::server::answer_live(&mut session, None, None, req) {
                    panic!("export: {e}");
                }
                let bytes = stamp_free("step", std::fs::read(&stp).unwrap());
                lines.push(format!("step {}", blake3::hash(&bytes).to_hex()));
                lines
            });
        answers.push(lines);
    }
    assert_eq!(answers[0], answers[1], "one thread and four");
    for l in &answers[0] {
        s.str(l);
    }
}

fn dump(d: &str, what: &str, bytes: &[u8]) {
    if let Ok(dir) = std::env::var("R61_DUMP") {
        std::fs::write(format!("{dir}/{d}.{what}"), bytes).unwrap();
    }
}
