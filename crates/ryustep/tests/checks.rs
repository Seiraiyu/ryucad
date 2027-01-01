//! Every body ryustep heals from a committed file passes the
//! self-intersection check: no faces crossing or overlapping, and no pair
//! it can't check. The files are the OCCT ones (`tests/data/occt`) and
//! the committed corpus (`tests/corpus`), real models whose fillets are
//! splines, tori and spheres. A body read twice from one file (a second
//! representation of the same solid) is checked once.
//!
//! Release only, in CI (`cargo test -p ryustep --release --test checks`):
//! every body checked on one thread, design 296's 30 s bar asserted with
//! `RYUKEI_BARS=1` and the times printed otherwise, the whole file about
//! half a minute on cox-worker-2's Ryzen 7 9700X since plan 15.C (it was about three, most of it
//! `nist_ctc_05_asme1_rd.stp`, whose spline fillets roll on cylinders,
//! tori and spheres split into several faces). Plan 8.F settled the 25
//! pairs it couldn't check, so none is left out.

use ryukei::check::{Fault, check_intersections};
use ryukei::name::OpKey;
use ryukei::topo::{Body, FaceId};
use ryustep::{ReadOptions, read};
use std::path::{Path, PathBuf};

/// Held by every test of this file, so a test timing its check on one
/// thread doesn't share the machine with its siblings' checks.
static SERIAL: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn serial() -> std::sync::MutexGuard<'static, ()> {
    SERIAL
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Whether the time bars are asserted: only with `RYUKEI_BARS=1`, on the
/// machine they are recorded on. A check's time varies 15 to 160 times
/// between CPUs (`ftc_10` #6468 1.7 s on a Ryzen 7 9700X, about 280 s on
/// an Opteron 6380), so no wall-clock limit is safe on every machine
/// otherwise; the times are always printed.
fn bars() -> bool {
    std::env::var("RYUKEI_BARS").as_deref() == Ok("1")
}

fn files(dir: &str) -> Vec<PathBuf> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join(dir);
    let mut out: Vec<PathBuf> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|e| e == "stp"))
        .collect();
    out.sort();
    out
}

/// Each distinct body healed from the file, with its representation.
fn bodies(path: &Path) -> Vec<(u64, Body)> {
    bodies_keyed(path, OpKey(7))
}

/// [`bodies`] healed under `key`.
fn bodies_keyed(path: &Path, key: OpKey) -> Vec<(u64, Body)> {
    let opts = ReadOptions {
        key,
        heal: Default::default(),
    };
    let model = read(&std::fs::read(path).unwrap(), &opts).unwrap();
    let mut seen: Vec<String> = Vec::new();
    let mut out: Vec<(u64, Body)> = Vec::new();
    for b in model.bodies {
        if let Ok((body, _, _)) = b.result {
            let dump = body.dump_unnamed();
            if !seen.contains(&dump) {
                seen.push(dump);
                out.push((b.representation, body));
            }
        }
    }
    out
}

/// The faults' faces by name, each pair in name order.
fn named(body: &Body, faults: &[Fault]) -> Vec<(String, u128, u128)> {
    let name = |f: FaceId| body.face(f).unwrap().name.to_u128();
    let mut out: Vec<(String, u128, u128)> = faults
        .iter()
        .map(|f| {
            let (kind, a, b) = match *f {
                Fault::CannotCheck { a, b } => ("cannot_check", a, b),
                Fault::FacesCross { a, b } => ("faces_cross", a, b),
                Fault::FacesOverlap { a, b } => ("faces_overlap", a, b),
                ref f => panic!("{f:?}"),
            };
            let (a, b) = (name(a), name(b));
            (kind.to_string(), a.min(b), a.max(b))
        })
        .collect();
    out.sort();
    out
}

/// Design 296's real-file bar (plan 15.C): every body's check under 30 s
/// on one thread, asserted with `RYUKEI_BARS=1`.
const BAR: f64 = 30.0;

/// The work units `nist_ctc_05`'s check may spend: about 1,444,000
/// since its tangent pairs are traced under a cap before their largest
/// searches apart (#302; units are the same on every machine). Searching
/// first spent 1,721,702 (plan 15.C's review), and fitting its coincident
/// pair onto the cylinder would add 276,024.
const CTC_05_UNITS: u64 = 1_600_000;

/// Checks every body of `files`, which must number `count`, each on one
/// thread and under the bar.
fn check_clean(files: &[PathBuf], count: usize) {
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(1)
        .build()
        .unwrap();
    let mut checked = 0;
    for path in files {
        let file = path.file_name().unwrap().to_string_lossy().to_string();
        for (rep, body) in bodies(path) {
            let t = std::time::Instant::now();
            let faults = pool.install(|| check_intersections(&body));
            let s = t.elapsed().as_secs_f64();
            eprintln!("{file} #{rep}: {s:.1} s");
            assert_eq!(named(&body, &faults), [], "{file} #{rep}");
            assert!(!bars() || s < BAR, "{file} #{rep}: {s:.1} s");
            checked += 1;
        }
    }
    assert_eq!(checked, count);
}

#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "minutes in a debug build: CI runs it in release"
)]
fn imported_bodies_check_clean() {
    let _serial = serial();
    let all: Vec<PathBuf> = files("tests/data/occt")
        .into_iter()
        .chain(files("tests/corpus"))
        .collect();
    // The OCCT files' 19 bodies (24.B's colours.stp and
    // colour_assembly.stp and 24.C's material.stp among them) and the
    // corpus files' 10.
    check_clean(&all, 29);
}

/// Faces tangent along a shared edge are certified apart on whichever
/// face keeps off the other's surface, without exhausting the other
/// first (#301): ftc_06's five cylinder pairs each spent 32,768 parts
/// on the face that runs on before the other passed in 9.
#[test]
#[cfg_attr(debug_assertions, ignore = "release only")]
fn tangent_pairs_pass_on_the_face_that_keeps_off() {
    let _serial = serial();
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/corpus/nist_ftc_06_asme1_rd.stp");
    let (_, body) = bodies(&path).remove(0);
    let work = ryukei::work::Work::unlimited();
    let faults = ryukei::check::check_intersections_with(&body, &work).unwrap();
    assert_eq!(named(&body, &faults), []);
    // 954,610 units on main; the ladder spends about 793,000.
    assert!(work.spent() < 850_000, "{}", work.spent());
}

/// Faces touching at vertices they share but no edge are traced in the
/// wider region, under a cap, before the search apart outside the
/// vertices' balls (#303): ftc_10's ten fillet tori and the cylinders
/// they round failed that search after its whole budget, 65,536 units
/// and 2.5 s a pair on a Xeon E5-2650, then the trace settled each in
/// about 19,000.
#[test]
#[cfg_attr(debug_assertions, ignore = "release only")]
fn vertex_touching_pairs_are_traced_before_searched_apart() {
    let _serial = serial();
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/corpus/nist_ftc_10_asme1_rb.stp");
    let (_, body) = bodies(&path).remove(0);
    let work = ryukei::work::Work::unlimited();
    let faults = ryukei::check::check_intersections_with(&body, &work).unwrap();
    assert_eq!(named(&body, &faults), []);
    // About 2,340,000 units on main; tracing first spends about 1,680,000.
    eprintln!("ftc_10: {} units", work.spent());
    assert!(work.spent() < 1_800_000, "{}", work.spent());
}

/// ctc_05's NURBS fillets against the analytic faces they don't touch
/// traced for minutes to `Uncertain` before `faces_apart` certified them
/// apart in a unit (#302): 300 s on one thread, now under a minute.
#[test]
#[cfg_attr(debug_assertions, ignore = "release only")]
fn ctc_05_checks_in_under_a_minute() {
    let _serial = serial();
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/corpus/nist_ctc_05_asme1_rd.stp");
    let (_, body) = bodies(&path).remove(0);
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(1)
        .build()
        .unwrap();
    let t = std::time::Instant::now();
    let faults = pool.install(|| check_intersections(&body));
    assert_eq!(named(&body, &faults), []);
    eprintln!("ctc_05: {:?}", t.elapsed());
    assert!(
        !bars() || t.elapsed().as_secs_f64() < 60.0,
        "{:?}",
        t.elapsed()
    );
}

/// Two faces on one cylinder sharing two spline edges (ctc_05's `e538…`
/// and `b76b…`): their rims come from their own exact pcurves, not from
/// fits onto the cylinder (276,024 units, 23 to 35 s on one pair). The
/// body's whole check is held in work units, the same on every machine:
/// under [`CTC_05_UNITS`], which fitting that pair alone would pass.
#[test]
#[cfg_attr(debug_assertions, ignore = "release only")]
fn coincident_faces_use_their_own_pcurves() {
    let _serial = serial();
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/corpus/nist_ctc_05_asme1_rd.stp");
    let (_, body) = bodies(&path).remove(0);
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(1)
        .build()
        .unwrap();
    let w = ryukei::work::Work::unlimited();
    let faults = pool
        .install(|| ryukei::check::check_intersections_with(&body, &w))
        .unwrap();
    assert_eq!(named(&body, &faults), []);
    eprintln!("ctc_05's check: {} units", w.spent());
    assert!(w.spent() < CTC_05_UNITS, "{} units", w.spent());
}

/// A file of the pinned corpus (`scripts/fetch-corpus.sh`). A missing one
/// fails: only ignored tests read these, so whoever runs one asked for it,
/// and a pass would say it was checked (#2168).
fn pinned(name: &str) -> PathBuf {
    let dir = std::env::var_os("RYUCAD_CORPUS")
        .map(PathBuf::from)
        .unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/corpus"));
    let path = dir.join(name);
    assert!(
        path.exists(),
        "{} missing: run scripts/fetch-corpus.sh",
        path.display()
    );
    path
}

/// #264: ftc_06's AP242 edition splits tori and spheres into halves on
/// one surface (turned copies a few ulps apart) sharing two edges along
/// meridians, each face's fin carrying its own fitted pcurve. The shared
/// edge was crossed with itself, two fits that can't be certified to
/// overlap: eight pairs `CannotCheck`. An edge both faces use cuts itself
/// only at its ends, so it isn't crossed with itself.
#[test]
#[ignore = "needs the pinned corpus (scripts/fetch-corpus.sh)"]
fn coincident_halves_sharing_their_meridians_check() {
    let _serial = serial();
    let path = pinned("NIST-PMI-STEP-Files/nist_ftc_06_asme1_ap242-e2.stp");
    let (rep, body) = bodies(&path).remove(0);
    assert_eq!(rep, 2155);
    assert_eq!(named(&body, &check_intersections(&body)), []);
}

/// KiCad's 3D models, fetched by `scripts/fetch-kicad.sh` (CC-BY-SA-4.0
/// with KiCad's exception: never committed). A missing one fails, as
/// [`pinned`]'s does.
fn kicad(name: &str) -> PathBuf {
    let dir = std::env::var_os("RYUEDA_KICAD_CORPUS")
        .map(PathBuf::from)
        .unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/kicad"));
    let path = dir.join("kicad-packages3D-9.0.9").join(name);
    assert!(
        path.exists(),
        "{} missing: run scripts/fetch-kicad.sh",
        path.display()
    );
    path
}

/// #302: KiCad's CP_Radial_D12.5mm can. Its rim spline is tangent to the
/// wall's cylinder along the rim's edge with the wall's other sector,
/// sharing one vertex with the wall (four pairs), and its bottom rounds
/// are sectors of one torus written as revolutions turned and mirrored
/// about the axis (three pairs): seven `CannotCheck` pairs on main, none
/// now, in under 30 s on one thread with `RYUKEI_BARS=1`.
#[test]
#[ignore = "needs the KiCad corpus (scripts/fetch-kicad.sh)"]
fn cp_radial_rims_and_rounds_check() {
    let _serial = serial();
    let path = kicad("Capacitor_THT.3dshapes/CP_Radial_D12.5mm_P5.00mm.step");
    // Healed as ryucad imports it (part `body`, feature `body`), as
    // step-hunt found it; it heals alike under `OpKey(7)` (#693,
    // `cp_radial_heals_alike_under_both_keys`).
    let key = OpKey::from_bytes(b"ryucad.feature\0body\0body");
    let (_, body) = bodies_keyed(&path, key).remove(0);
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(1)
        .build()
        .unwrap();
    let t = std::time::Instant::now();
    let faults = pool.install(|| check_intersections(&body));
    eprintln!("CP_Radial_D12.5mm: {:?}", t.elapsed());
    assert_eq!(named(&body, &faults), []);
    assert!(
        !bars() || t.elapsed().as_secs_f64() < 30.0,
        "{:?}",
        t.elapsed()
    );
}

/// #693: CP_Radial_D12.5mm healed under `OpKey(7)` refused
/// `FacesOverlap` where ryucad's key healed it. Since ryukei 16.A to 16.C
/// both heal the can to the same 53 faces, checking clean: the outcome
/// doesn't hang on the key that names it. (The faces are stored in
/// another order, some with their surfaces the other way round, so the
/// surfaces are compared by kind.)
#[test]
#[ignore = "needs the KiCad corpus (scripts/fetch-kicad.sh)"]
fn cp_radial_heals_alike_under_both_keys() {
    let _serial = serial();
    let path = kicad("Capacitor_THT.3dshapes/CP_Radial_D12.5mm_P5.00mm.step");
    let ryucad = OpKey::from_bytes(b"ryucad.feature\0body\0body");
    let mut kinds = Vec::new();
    for key in [OpKey(7), ryucad] {
        let bodies = bodies_keyed(&path, key);
        assert_eq!(bodies.len(), 1, "{key:?}");
        let body = &bodies[0].1;
        assert_eq!(body.faces().count(), 53, "{key:?}");
        assert_eq!(named(body, &check_intersections(body)), [], "{key:?}");
        let mut k: Vec<String> = body
            .faces()
            .map(|f| {
                let s = body.surface(body.face(f).unwrap().surface).unwrap();
                format!("{s:?}").split('(').next().unwrap().to_owned()
            })
            .collect();
        k.sort();
        kinds.push(k);
    }
    assert_eq!(kinds[0], kinds[1]);
}

/// #322: KiCad's two CP_Radial_D8.0mm cans. Their top is a ring of
/// torus sectors (`SURFACE_OF_REVOLUTION`s of one circle) whose healed
/// corners leave gaps of a few nanometres between pcurves; a ray from a
/// neighbour's rim slipped through one, so healing read sectors that only
/// abut as overlapping and its self-union failed (`FacesOverlap`). Now
/// each heals as one solid, without a repair, and checks clean in under
/// 30 s on one thread with `RYUKEI_BARS=1`.
#[test]
#[ignore = "needs the KiCad corpus (scripts/fetch-kicad.sh)"]
fn cp_radial_d8_cans_heal_and_check() {
    let _serial = serial();
    let key = OpKey::from_bytes(b"ryucad.feature\0body\0body");
    for name in [
        "Capacitor_THT.3dshapes/CP_Radial_D8.0mm_P2.50mm.step",
        "Capacitor_THT.3dshapes/CP_Radial_D8.0mm_P5.00mm.step",
    ] {
        let path = kicad(name);
        let bodies = bodies_keyed(&path, key);
        assert_eq!(bodies.len(), 1, "{name}");
        let body = &bodies[0].1;
        let pool = rayon::ThreadPoolBuilder::new()
            .num_threads(1)
            .build()
            .unwrap();
        let t = std::time::Instant::now();
        let faults = pool.install(|| check_intersections(body));
        eprintln!("{name}: {:?}", t.elapsed());
        assert_eq!(named(body, &faults), [], "{name}");
        assert!(
            !bars() || t.elapsed().as_secs_f64() < 30.0,
            "{name}: {:?}",
            t.elapsed()
        );
    }
}

/// #598: KiCad's Coilcraft SQ coils, as references (ryucad's import key),
/// meshed at ryucad's normal quality: each wire end is two plane slivers
/// 0.2 to 0.6 µm wide whose sides cross, which never meshed, so every
/// round meshed the coil's 1,288-pole face again (146 s to a 300 s
/// timeout on an Opteron 6380). Drawn as strips, each meshes whole, in
/// under 30 s on one thread with `RYUKEI_BARS=1`.
#[test]
#[ignore = "needs the KiCad corpus (scripts/fetch-kicad.sh)"]
fn coilcraft_coils_mesh_whole_as_references() {
    let _serial = serial();
    let dir = kicad("Inductor_SMD.3dshapes");
    let mut coils: Vec<PathBuf> = std::fs::read_dir(&dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with("L_Coilcraft_") && n.contains("SQ-"))
        })
        .collect();
    coils.sort();
    assert_eq!(coils.len(), 16, "{coils:?}");
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(1)
        .build()
        .unwrap();
    let opts = ReadOptions {
        key: OpKey::from_bytes(b"ryucad.feature\0ref\0ref"),
        heal: Default::default(),
    };
    for path in coils {
        let opened = ryustep::open(&std::fs::read(&path).unwrap()).unwrap();
        let (body, _) = pool.install(|| opened.reference(0, &opts)).result.unwrap();
        let diagonal = body
            .faces()
            .map(|f| ryukei::intersect::face_box(&body, f))
            .reduce(|a, b| a.union(&b))
            .map(|b| (b.max() - b.min()).length())
            .unwrap();
        let params = ryukei::mesh::MeshParams::new(diagonal * 5e-4, core::f64::consts::PI / 12.0);
        let t = std::time::Instant::now();
        let mesh = pool
            .install(|| ryukei::mesh::tessellate(&body, &params))
            .unwrap();
        let secs = t.elapsed().as_secs_f64();
        eprintln!(
            "{}: {} triangles in {secs:.1} s",
            path.file_name().unwrap().to_string_lossy(),
            mesh.triangles.len()
        );
        assert_eq!(mesh.faults, [], "{}", path.display());
        assert_eq!(
            ryukei::mesh::check_mesh(&body, &mesh),
            Ok(()),
            "{}",
            path.display()
        );
        assert!(!bars() || secs < 30.0, "{}: {secs:.1} s", path.display());
    }
}

/// #303: KiCad's MSOP-8-1EP. Four NURBS–NURBS pairs sharing an edge, not
/// tangent, spent 1.8M to 2M units each in the general trace (45 s, 8.2M
/// units, on main before ryukei 28.A); they turn tangent beside the edge,
/// and are now certified piece by piece, crossing or touching (13.6 s,
/// 4.1M units in planning). Under 30 s on one thread with
/// `RYUKEI_BARS=1`, step-hunt's mark.
#[test]
#[ignore = "needs the KiCad corpus (scripts/fetch-kicad.sh)"]
fn msop_8_1ep_checks_in_time() {
    let _serial = serial();
    let path = kicad("Package_SO.3dshapes/MSOP-8-1EP_3x3mm_P0.65mm_EP2.5x3mm_Mask1.73x2.36mm.step");
    let key = OpKey::from_bytes(b"ryucad.feature\0body\0body");
    let (_, body) = bodies_keyed(&path, key).remove(0);
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(1)
        .build()
        .unwrap();
    let work = ryukei::work::Work::unlimited();
    let t = std::time::Instant::now();
    let faults = pool
        .install(|| ryukei::check::check_intersections_with(&body, &work))
        .unwrap();
    let secs = t.elapsed().as_secs_f64();
    eprintln!("MSOP-8-1EP: {secs:.1} s, {} units", work.spent());
    assert_eq!(named(&body, &faults), []);
    assert!(!bars() || secs < 30.0, "{secs:.1} s");
}

/// #303: one body of each family of KiCad's ledgered slow checks, whose
/// time was in pairs of a NURBS face and another face crossing along an
/// edge they share (ryukei 27's census and design 1345's): DirectFET_ST
/// (cylinder and NURBS pairs, 204 s on main), CP_Radial_Tantal D8.0 P2.50
/// (NURBS against NURBS and spheres, 64 s), a DIP-24 SMD socket (NURBS
/// pairs, 11 s), and Murata's OKI-78SR (tangent pairs, 38 s; Task 9).
/// Each is certified piece by piece (crossing or touching, ryukei 28.A):
/// no new fault, under 30 s on one thread with `RYUKEI_BARS=1`, and the
/// units printed.
#[test]
#[ignore = "needs the KiCad corpus (scripts/fetch-kicad.sh)"]
fn kicads_shared_edge_bodies_check_in_time() {
    let _serial = serial();
    let key = OpKey::from_bytes(b"ryucad.feature\0body\0body");
    // Each body with the faults it is known to have: Murata's OKI-78SR
    // (tangent cylinder and torus pairs, settled by the section plane
    // first, 38 s to 2.4 s) has four pairs crossing, which #1428 (plan
    // 28.C) judges against OCCT.
    for (name, crossings) in [
        ("Package_DirectFET.3dshapes/DirectFET_ST.step", 0),
        (
            "Capacitor_THT.3dshapes/CP_Radial_Tantal_D8.0mm_P2.50mm.step",
            0,
        ),
        ("Package_DIP.3dshapes/DIP-24_W7.62mm_SMDSocket.step", 0),
        (
            "Converter_DCDC.3dshapes/Converter_DCDC_Murata_OKI-78SR_Vertical.step",
            4,
        ),
    ] {
        let path = kicad(name);
        let (_, body) = bodies_keyed(&path, key).remove(0);
        let pool = rayon::ThreadPoolBuilder::new()
            .num_threads(1)
            .build()
            .unwrap();
        let work = ryukei::work::Work::unlimited();
        let t = std::time::Instant::now();
        let faults = pool
            .install(|| ryukei::check::check_intersections_with(&body, &work))
            .unwrap();
        let secs = t.elapsed().as_secs_f64();
        eprintln!("{name}: {secs:.1} s, {} units", work.spent());
        assert_eq!(
            faults.len(),
            crossings,
            "{name}: {:?}",
            named(&body, &faults)
        );
        assert!(
            faults.iter().all(|f| matches!(f, Fault::FacesCross { .. })),
            "{name}: {:?}",
            named(&body, &faults)
        );
        assert!(!bars() || secs < 30.0, "{name}: {secs:.1} s");
    }
}

/// #550: KiCad's L_Wurth_WE-HCFT-2012 inductor. Its four solids overlap,
/// so ryustep heals each alone and unites them; one face pair (the coil's
/// spline face against a lead's cylinder) traced 23.5M units in 25 s on
/// main before the union refused (26 to 31 s in all). Under the union
/// scope's cap (`1 << 24` units a pair) the import answers in 19.9 s on
/// one thread on cox-worker-2 (AMD Ryzen 7 9700X, load 2): the file's own
/// `FacesOverlap`, or a solid that checks clean. With `RYUKEI_BARS=1` it
/// is asserted under 25 s; design 444's 10 s bar is left to 16.D's
/// record, the cap keeping the caps' rule (plan 16.B, question 495).
#[test]
#[ignore = "needs the KiCad corpus (scripts/fetch-kicad.sh)"]
fn the_wurth_inductors_union_refuses_in_bounded_time() {
    let _serial = serial();
    let path = kicad("Inductor_THT_Wurth.3dshapes/L_Wurth_WE-HCFT-2012_LeadDiameter1.5mm.step");
    let opts = ReadOptions {
        key: OpKey::from_bytes(b"ryucad.feature\0body\0body"),
        heal: Default::default(),
    };
    let bytes = std::fs::read(&path).unwrap();
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(1)
        .build()
        .unwrap();
    let t = std::time::Instant::now();
    let model = pool.install(|| read(&bytes, &opts)).unwrap();
    let secs = t.elapsed().as_secs_f64();
    eprintln!("L_Wurth_WE-HCFT-2012: {secs:.1} s");
    assert_eq!(model.bodies.len(), 1);
    match &model.bodies[0].result {
        Ok((body, _, _)) => assert_eq!(named(body, &check_intersections(body)), []),
        Err(ryustep::ImportError::Heal(ryukei::HealError::FacesOverlap { .. })) => {}
        Err(e) => panic!("{e:?}"),
    }
    assert!(!bars() || secs < 25.0, "{secs:.1} s");
}

/// #264: ftc_07's AP242 edition. Four planes, each tangent to a fillet
/// torus at a saddle of its tube (a critical value of 2.6e-13 m), at the
/// one vertex they share: the trace fails on the cells there. Traced
/// outside a cube round the vertex within the touch reach, they settle.
#[test]
#[ignore = "needs the pinned corpus (scripts/fetch-corpus.sh)"]
fn saddle_tangencies_at_shared_vertices_check() {
    let _serial = serial();
    let path = pinned("NIST-PMI-STEP-Files/nist_ftc_07_asme1_ap242-e2.stp");
    let (rep, body) = bodies(&path).remove(0);
    assert_eq!(rep, 13541);
    assert_eq!(named(&body, &check_intersections(&body)), []);
}

/// #264: ctc_02's AP242 edition. Its cylinder and cone are tangent at
/// the one vertex they share, a saddle whose trace fails beside 3–5 µm
/// fillet edges; the tangent-vertex cover (design 1454, ryukei 30.A)
/// settles the boxes it can't trace, and every body of the file checks
/// clean.
#[test]
#[ignore = "needs the pinned corpus (scripts/fetch-corpus.sh)"]
fn ctc_02s_saddle_contact_checks() {
    let _serial = serial();
    let path = pinned("NIST-PMI-STEP-Files/nist_ctc_02_asme1_ap242-e2.stp");
    for (rep, body) in bodies(&path) {
        assert_eq!(named(&body, &check_intersections(&body)), [], "#{rep}");
    }
}

/// ftc_07's planes against its spline faces enclosed the same patches
/// again and again (61% of `jet_box` calls repeated): through the
/// operation's table its check takes under 8 s on one thread.
#[test]
#[cfg_attr(debug_assertions, ignore = "release only")]
fn ftc_07_encloses_each_patch_once() {
    let _serial = serial();
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/corpus/nist_ftc_07_asme1_rd.stp");
    let (_, body) = bodies(&path).remove(0);
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(1)
        .build()
        .unwrap();
    let t = std::time::Instant::now();
    let faults = pool.install(|| check_intersections(&body));
    assert_eq!(named(&body, &faults), []);
    eprintln!("ftc_07: {:?}", t.elapsed());
    assert!(
        !bars() || t.elapsed().as_secs_f64() < 8.0,
        "{:?}",
        t.elapsed()
    );
}

/// #1428: KiCad 9.0.9's AAVID 573300 heatsink checks clean (its one
/// crossing was a stretch placed by its middle in a grazing corner's
/// sliver), and the Murata OKI-78SR keeps its four crossings, which OCCT
/// finds too (ryukei-bench's `occt_judges_1428s_kicad_bodies`). Read from
/// `scripts/fetch-kicad.sh`'s library (`$RYUEDA_KICAD_CORPUS`, else
/// `target/kicad`), never committed; skipped where it isn't fetched,
/// unless `RYUSTEP_REQUIRE_KICAD=1`.
#[test]
#[cfg_attr(debug_assertions, ignore = "release only")]
fn kicads_1428_bodies_check_as_occt_judges_them() {
    let lib = std::env::var_os("RYUEDA_KICAD_CORPUS")
        .map(PathBuf::from)
        .unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/kicad"))
        .join("kicad-packages3D-9.0.9");
    let key = OpKey::from_bytes(b"ryucad.feature\0body\0body");
    let _serial = serial();
    for (file, crossings) in [
        (
            "Heatsink.3dshapes/Heatsink_AAVID_573300D00010G_TO-263.step",
            0,
        ),
        (
            "Converter_DCDC.3dshapes/Converter_DCDC_Murata_OKI-78SR_Vertical.step",
            4,
        ),
    ] {
        let path = lib.join(file);
        if !path.exists() {
            assert!(
                std::env::var_os("RYUSTEP_REQUIRE_KICAD").is_none(),
                "{} missing: run scripts/fetch-kicad.sh",
                path.display()
            );
            eprintln!("skipped: {} missing", path.display());
            return;
        }
        let faults: Vec<Fault> = bodies_keyed(&path, key)
            .iter()
            .flat_map(|(_, b)| check_intersections(b))
            .collect();
        assert!(
            faults.iter().all(|f| matches!(f, Fault::FacesCross { .. })),
            "{file}: {faults:?}"
        );
        assert_eq!(faults.len(), crossings, "{file}: {faults:?}");
    }
}

/// #585: Voron 2.4r2's molex body (representation 11774) heals, its two
/// lumps united, and checks clean. Their glued faces' rims ended within
/// 12 µm of each other at a spline's corner, and were clustered at the
/// faces' widest tolerance (30 µm, at a vertex elsewhere): one 42 µm vertex
/// where kept pieces of five faces met in two fans, refused
/// `PiecesTouch` (ryukei 30.B). The healed body holds what the file's
/// lumps hold, by the reference's winding number on a grid. Read from
/// the pinned corpus (`scripts/fetch-corpus.sh`, `$RYUCAD_CORPUS`, else
/// `target/corpus`); skipped where it isn't fetched, unless
/// `RYUSTEP_REQUIRE_VORON=1`.
#[test]
#[cfg_attr(debug_assertions, ignore = "release only")]
fn vorons_molex_body_heals_and_checks() {
    use ryukei::geom::Point3;
    use ryukei::intersect::{Inclusion, point_in_body, winding};
    let path = std::env::var_os("RYUCAD_CORPUS")
        .map(PathBuf::from)
        .unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/corpus"))
        .join("voron/Voron_2.4r2_Assembly.step");
    if !path.exists() {
        assert!(
            std::env::var_os("RYUSTEP_REQUIRE_VORON").is_none(),
            "{} missing: run scripts/fetch-corpus.sh",
            path.display()
        );
        eprintln!("skipped: {} missing", path.display());
        return;
    }
    let _serial = serial();
    let bytes = std::fs::read(&path).unwrap();
    let opened = ryustep::open(&bytes).unwrap();
    let opts = ReadOptions {
        key: OpKey::from_bytes(b"ryucad.feature\0body\0body"),
        heal: Default::default(),
    };
    let k = (0..opened.held.len())
        .find(|&k| opened.held[k].representation == 11774)
        .expect("the molex body's representation");
    let one = rayon::ThreadPoolBuilder::new()
        .num_threads(1)
        .build()
        .unwrap();
    let t = std::time::Instant::now();
    let (body, _, _) = one
        .install(|| opened.body(k, &opts))
        .result
        .unwrap_or_else(|e| panic!("#585: {e:?}"));
    eprintln!("molex: healed in {:.1} s", t.elapsed().as_secs_f64());
    let faults = one.install(|| check_intersections(&body));
    assert!(faults.is_empty(), "{faults:?}");
    let (reference, _) = opened.reference(k, &opts).result.unwrap();
    let b = ryukei::intersect::face_box(&body, body.faces().next().unwrap());
    let b = body
        .faces()
        .map(|f| ryukei::intersect::face_box(&body, f))
        .fold(b, |x, y| x.union(&y));
    let (lo, hi) = (b.min(), b.max());
    let mut tried = 0;
    for i in 0..16 {
        for j in 0..16 {
            for l in 0..16 {
                let at = |n: i32, a: f64, z: f64| a + (z - a) * (f64::from(n) + 0.5123) / 16.0;
                let p = Point3::new(at(i, lo.x, hi.x), at(j, lo.y, hi.y), at(l, lo.z, hi.z));
                let (Ok(w), Ok(inc)) = (winding(&reference, p), point_in_body(&body, p)) else {
                    continue;
                };
                if inc == Inclusion::Boundary {
                    continue;
                }
                tried += 1;
                assert_eq!(inc == Inclusion::Inside, w >= 1, "{p:?}: winding {w}");
            }
        }
    }
    assert!(tried > 3000, "{tried}");
}

/// A cone cut into a flat face at `at`, its tip `r` into the material,
/// which lies along `into` from there, and its rim of radius `r` on the
/// face. `turn` takes the z axis to `into`.
fn countersunk(
    body: &Body,
    at: ryukei::geom::Point3,
    into: ryukei::geom::Vector3,
    turn: ryukei::geom::Rigid,
    r: f64,
) -> Result<Body, ryukei::Error> {
    use ryukei::boolean::{BooleanOp, Tool, ToolKey, boolean};
    use ryukei::geom::{Point3, Rigid};
    let cone = ryukei::primitive::cone(OpKey(1), 1.5 * r, 1.5 * r, &Rigid::IDENTITY)
        .unwrap()
        .0;
    let base = at - into * (0.5 * r);
    let tool = Tool {
        key: ToolKey(1),
        body: &cone,
        place: Rigid::translation(base - Point3::ORIGIN).then_after(&turn),
    };
    boolean(OpKey(9), BooleanOp::Subtract, body, &[tool]).map(|(b, _)| b)
}

/// #2803: a flat face whose outline crosses itself as it came, in KiCad's
/// SSO-4. Edges the cut left alone are let be where they can't be told
/// from each other, not where they surely cross: a cone cut in the face is
/// still refused.
#[test]
#[ignore = "needs KiCad's 3D models (scripts/fetch-kicad.sh)"]
fn a_countersink_in_a_crossed_face_stays_refused() {
    use ryukei::geom::{Point3, Rigid, UnitVector3, Vector3};
    use ryukei::{BooleanError, Error};
    let _serial = serial();
    let path = kicad("Package_SO.3dshapes/SSO-4_6.7x5.1mm_P2.54mm_Clearance8mm.step");
    let (_, body) = bodies(&path).remove(0);
    // Two flat faces do, among the file's other faults.
    let crossed = check_intersections(&body);
    let outlines = crossed
        .iter()
        .filter(|f| matches!(f, Fault::OutlineCrossesItself { .. }));
    assert_eq!(outlines.count(), 2, "{crossed:?}");
    let turn = Rigid::rotation(UnitVector3::X, core::f64::consts::PI);
    for (x, y) in [(-0.672e-3, -0.938e-3), (1.861e-3, 1.032e-3)] {
        let at = Point3::new(x, y, 3.73e-3);
        let got = countersunk(&body, at, Vector3::new(0.0, 0.0, -1.0), turn, 0.13e-3);
        let got = got.map(|b| b.faces().count());
        assert!(
            matches!(
                got,
                Err(Error::InvalidBoolean(BooleanError::Uncertain { .. }))
            ),
            "{x} {y}: {got:?}"
        );
    }
}

/// #2803: ctc_02's large flat face is bounded by two splines, the halves of
/// one smooth loop, which the search can't tell apart from each other where
/// they join. Every cone cut in the face was refused for them, however far
/// off it was. Away from them a countersink is cut, and removes its cone.
/// One that cuts into either of them is still refused: they can't be told
/// from each other, and the cut has changed one.
#[test]
#[ignore = "needs the pinned corpus (scripts/fetch-corpus.sh)"]
fn a_countersink_away_from_an_undecided_outline_is_cut() {
    use ryukei::geom::{Point3, Rigid, UnitVector3, Vector3};
    use ryukei::{BooleanError, Error};
    let _serial = serial();
    let path = pinned("NIST-PMI-STEP-Files/AP203 geometry only/nist_ctc_02_asme1_rc.stp");
    let (rep, body) = bodies(&path).remove(0);
    assert_eq!(rep, 20754);
    // The part lies below the face x = 265 mm.
    let (r, into) = (3.6e-3, Vector3::new(-1.0, 0.0, 0.0));
    let turn = Rigid::rotation(UnitVector3::Y, -core::f64::consts::FRAC_PI_2);
    let cut = |at: Point3| countersunk(&body, at, into, turn, r);
    let volume = |b: &Body| {
        let m = ryukei::measure::mass(b, 1.0, &Default::default()).unwrap();
        m.volume.value()
    };
    let removed = core::f64::consts::PI * r * r * r / 3.0;
    for (y, z) in [(0.14, -0.155), (0.26, -0.255), (0.23, -0.135)] {
        let made = cut(Point3::new(0.265, y, z)).unwrap();
        assert_eq!(ryukei::check::check(&made), [], "{y} {z}");
        let off = volume(&body) - volume(&made) - removed;
        assert!(off.abs() < 1e-5 * removed, "{y} {z}: {off:e}");
    }
    // The two halves: from one end of the loop to the other.
    let ends = [-0.095, -0.275].map(|z| Point3::new(0.265, 0.2, z));
    let halves: Vec<Point3> = body
        .edges()
        .map(|e| body.edge(e).unwrap())
        .filter(|e| {
            let [p, q] = [e.start, e.end].map(|v| body.vertex(v).unwrap().point);
            let near = |a: Point3, b: Point3| a.distance(b) < 1e-7;
            (near(p, ends[0]) && near(q, ends[1])) || (near(p, ends[1]) && near(q, ends[0]))
        })
        .map(|e| {
            let middle = (e.interval[0] + e.interval[1]) / 2.0;
            body.curve(e.curve).unwrap().point(middle)
        })
        .collect();
    assert_eq!(halves.len(), 2);
    for at in halves {
        let got = cut(at).map(|b| b.faces().count());
        assert!(
            matches!(
                got,
                Err(Error::InvalidBoolean(BooleanError::Uncertain { .. }))
            ),
            "{at:?}: {got:?}"
        );
    }
}
