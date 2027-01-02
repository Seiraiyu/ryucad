//! Design 1384's frame bar (ryucad 44): the real window (`App`, through
//! `egui_kittest` on the hardware adapter) against real daemons, each
//! frame timed by its phases (`core::clock`), in the scenarios behind
//! #1503-#1506, #1514 and #1515. It prints each phase's median, 95th
//! percentile and worst per scenario; a frame past `STALL` stops its
//! scenario as stalled. 44.A asserted no time; 44.B asserts scenarios 2
//! (Zoom to fit), 3 (framing), 4 and 5, 44.C scenarios 1, 2 (idle) and
//! 3 (Activity), on the frame outside the viewport, and 44.D the whole
//! frame in 1 and 2, one occurrence moving every frame in 2, the motion
//! in 6 and #1514's repro in 7: design 1384's bars. Scenario 8 is a large
//! selection (#2428), 9 X-ray (design 1838) and 10 the Explode panel over a
//! thousand steps (design 1835), 11 a thousand annotations, 12 five
//! thousand equations, 13 a BOM of a thousand lines and 14 a thousand
//! branches, each scrolled; 15 is a scene too heavy on purpose, which must
//! miss (#2607), and 16 opens one large assembly after another and goes
//! Back (#2403). A whole frame's worst is until the graphics card has drawn
//! it. The bars are under `RYUCAD_BARS=1`
//! (ten times looser without; a software adapter is refused). Ignored by
//! default: it means something only on hardware.
//!
//! ```text
//! cargo test -p ryucad-app --release --test frame_bar -- --ignored --nocapture --test-threads=1
//! ```

mod common;

use common::{Project, ryucad};
use eframe::egui;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use ryucad::bench::scale::{self, Spec, Summary};
use ryucad_app::core::clock::{self, Frame, PHASES};
use ryucad_app::core::workspace::Workspace;
use ryucad_app::ui::app::App;
use std::path::Path;
use std::time::{Duration, Instant};

/// A frame this long stops its scenario.
const STALL: Duration = Duration::from_secs(5);
/// How long a project may take to load.
const LOAD: Duration = Duration::from_secs(1800);

fn strict() -> bool {
    std::env::var_os("RYUCAD_BARS").is_some()
}

/// A bar of design 1384's, in milliseconds: as written under
/// `RYUCAD_BARS`, ten times looser otherwise.
fn bar(ms: f64) -> f64 {
    if strict() { ms } else { ms * 10.0 }
}

/// The `q` quantile of `v` (0.99: the 99th percentile), in its units.
fn quantile(mut v: Vec<f64>, q: f64) -> f64 {
    v.sort_by(f64::total_cmp);
    v.get(((v.len().max(1) - 1) as f64 * q).round() as usize)
        .copied()
        .unwrap_or(0.0)
}

/// One phase's own time in every frame of `run`, in milliseconds.
fn phase(run: &Run, name: &str) -> Vec<f64> {
    run.frames.iter().map(|f| ms(f.own(name))).collect()
}

/// A hardware adapter, else false (and a failure under `RYUCAD_BARS`).
fn hardware() -> bool {
    let Some((adapter, ..)) = common::gpu() else {
        return false;
    };
    let info = adapter.get_info();
    if strict() {
        assert_ne!(
            info.device_type,
            eframe::wgpu::DeviceType::Cpu,
            "the bar is for hardware: {} is software",
            info.name
        );
    }
    eprintln!("adapter: {} ({:?})", info.name, info.backend);
    true
}

thread_local! {
    /// The device this test's window draws on ([`window`]), and its queue.
    static DEVICE: std::cell::RefCell<Option<(eframe::wgpu::Device, eframe::wgpu::Queue)>> =
        const { std::cell::RefCell::new(None) };
}

/// One frame, then a wait until the graphics card has drawn it: the
/// frame's own times, and how long the card still took. Without the wait
/// the frames, made faster than a slow card draws them, queue up, and now
/// and then one waits in `render` for the queue to empty, which a window
/// drawing at its screen's rate never does (#2607). `more` is called
/// between the two, to queue more work on the card.
fn stepped(h: &mut Harness<'static, App>, more: &impl Fn()) -> (Frame, Duration) {
    h.step();
    let frame = clock::last();
    let t = Instant::now();
    more();
    DEVICE.with(|d| {
        let d = d.borrow();
        let (device, _) = d.as_ref().expect("`window` made the window");
        let all = eframe::wgpu::PollType::Wait {
            submission_index: None,
            timeout: Some(Duration::from_secs(30)),
        };
        device.poll(all).expect("the card draws the frame");
    });
    (frame, t.elapsed())
}

/// Work for the graphics card besides the window's: 64 MiB copied from
/// one buffer to another, `n` times when called.
fn card_work() -> impl Fn(usize) {
    use eframe::wgpu;
    const SIZE: u64 = 64 << 20;
    let (device, queue) = DEVICE.with(|d| d.borrow().clone().expect("`window` made the window"));
    let buffer = || {
        device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("card work"),
            size: SIZE,
            usage: wgpu::BufferUsages::COPY_SRC | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        })
    };
    let (a, b) = (buffer(), buffer());
    move |n| {
        let mut encoder = device.create_command_encoder(&Default::default());
        for _ in 0..n {
            encoder.copy_buffer_to_buffer(&a, 0, &b, 0, SIZE);
        }
        queue.submit([encoder.finish()]);
    }
}

/// The window at the mockups' size on `p`, its tiles the default, on
/// the adapter the window itself would choose (`platform::wgpu_options`).
/// egui_kittest's own `.wgpu()` prefers a software adapter, so before
/// 44.D the scene was drawn by lavapipe here (#1515).
fn window(p: &Project) -> Harness<'static, App> {
    p.ok(&["--no-daemon", "config", "set", "ui.layout", "{}"]);
    let root = p.root.clone();
    let rs = egui_kittest::wgpu::create_render_state(
        ryucad_app::ui::platform::wgpu_options().wgpu_setup,
        eframe::egui_wgpu::RendererOptions::PREDICTABLE,
    );
    let info = rs.adapter.get_info();
    if strict() {
        assert_ne!(
            info.device_type,
            eframe::wgpu::DeviceType::Cpu,
            "the window draws with {}, a software adapter",
            info.name
        );
    }
    eprintln!("window adapter: {} ({:?})", info.name, info.backend);
    DEVICE.with(|d| *d.borrow_mut() = Some((rs.device.clone(), rs.queue.clone())));
    Harness::builder()
        .with_size(egui::vec2(1600.0, 1000.0))
        .renderer(egui_kittest::wgpu::WgpuTestRenderer::from_render_state(rs))
        .build_eframe(move |cc| App::open(&cc.egui_ctx, Some(&root), ryucad()))
}

/// Steps until `done`, at most [`LOAD`].
fn wait_for(h: &mut Harness<'static, App>, what: &str, done: impl Fn(&App) -> bool) {
    let t = Instant::now();
    while !done(h.state()) {
        assert!(t.elapsed() < LOAD, "{what}: not in {LOAD:?}");
        h.step();
        std::thread::sleep(Duration::from_millis(10));
    }
    eprintln!("{what}: {:.1} s", t.elapsed().as_secs_f64());
}

/// How long the model must stay the same before a scenario starts.
const SETTLE: Duration = Duration::from_secs(3);

/// The model's shape: parts loaded, meshes held, bodies drawn.
fn shape(a: &App) -> (usize, usize, usize) {
    let m = &a.opened().ws.model;
    (m.parts.len(), m.meshes.len(), m.drawn().count())
}

/// Whether the window is idle with nothing asked.
fn quiet(a: &App) -> bool {
    let o = a.opened();
    o.ws.idle() && o.ws.model.asked.is_empty()
}

/// Steps until `ready`, then until the model has settled: idle, nothing
/// asked, and its parts, meshes and drawn bodies unchanged for
/// [`SETTLE`]. At most [`LOAD`]. (A window answers `drawn` before every
/// mesh has come: idle between rounds of asks.)
fn until(h: &mut Harness<'static, App>, what: &str, ready: impl Fn(&App) -> bool) {
    let t = Instant::now();
    let mut same: Option<((usize, usize, usize), Instant)> = None;
    loop {
        assert!(t.elapsed() < LOAD, "{what}: not in {LOAD:?}");
        h.step();
        std::thread::sleep(Duration::from_millis(10));
        let a = h.state();
        if !(ready(a) && quiet(a)) {
            same = None;
            continue;
        }
        let now = shape(a);
        match same {
            Some((s, since)) if s == now => {
                if since.elapsed() >= SETTLE {
                    break;
                }
            }
            _ => same = Some((now, Instant::now())),
        }
    }
    let (parts, meshes, drawn) = shape(h.state());
    eprintln!(
        "{what}: {:.1} s ({parts} parts, {meshes} meshes, {drawn} drawn)",
        t.elapsed().as_secs_f64()
    );
}

/// Whether at least `n` bodies are drawn.
fn drawn(a: &App, n: usize) -> bool {
    a.opened().ws.model.drawn().count() >= n
}

/// Whether every part of a generated project is listed.
fn listed(a: &App, s: &Summary) -> bool {
    a.opened().ws.model.listed.len() >= s.parts
}

/// Every frame of a scenario, how long the graphics card still took after
/// each, and whether it stalled.
#[derive(Default)]
struct Run {
    frames: Vec<Frame>,
    card: Vec<Duration>,
    stalled: bool,
}

/// `n` frames, `each` before each one (moving the pointer, pacing);
/// stops after a frame past [`STALL`].
fn measure(
    h: &mut Harness<'static, App>,
    n: usize,
    each: impl FnMut(&mut Harness<'static, App>, usize),
) -> Run {
    measure_with(h, n, each, || {})
}

/// [`measure`], with `more` queued on the graphics card behind each frame.
fn measure_with(
    h: &mut Harness<'static, App>,
    n: usize,
    mut each: impl FnMut(&mut Harness<'static, App>, usize),
    more: impl Fn(),
) -> Run {
    let mut run = Run::default();
    for i in 0..n {
        each(h, i);
        let (f, card) = stepped(h, &more);
        let stall = f.total > STALL;
        run.frames.push(f);
        run.card.push(card);
        if stall {
            run.stalled = true;
            break;
        }
    }
    run
}

fn ms(d: Duration) -> f64 {
    d.as_secs_f64() * 1e3
}

/// Each frame's time outside the viewport, in milliseconds: what the
/// tiles and the rest of the window cost. 44.C's bars are on it; 44.D's
/// are on the whole frame ([`frame_bar`]).
fn outside_viewport(run: &Run) -> Vec<f64> {
    run.frames
        .iter()
        .map(|f| ms(f.total.saturating_sub(f.inclusive("viewport"))))
        .collect()
}

/// Each frame until the graphics card has drawn it, in milliseconds: its
/// own time and what the card still took after. What a person waits for,
/// so a scene too heavy for the card is as late as one too heavy for the
/// processor (#2607).
fn drawn_in(run: &Run) -> Vec<f64> {
    assert_eq!(run.frames.len(), run.card.len(), "every frame waited for");
    (run.frames.iter().zip(&run.card))
        .map(|(f, card)| ms(f.total + *card))
        .collect()
}

/// Whether `run` meets a bar of design 1384's on its whole frames: their
/// median, in milliseconds (44.D), and the worst until the card has drawn
/// it. What misses, if it doesn't.
fn judged(run: &Run, median: f64, worst: f64) -> Result<(), String> {
    let (m, ..) = stats(run.frames.iter().map(|f| ms(f.total)).collect());
    let (.., w) = stats(drawn_in(run));
    if !run.stalled && m <= bar(median) && w <= bar(worst) {
        return Ok(());
    }
    Err(format!(
        "the frame's median {m:.2} ms (bar {}), worst until the card has drawn it {w:.2} ms (bar {})",
        bar(median),
        bar(worst)
    ))
}

/// Asserts [`judged`].
fn frame_bar(what: &str, run: &Run, median: f64, worst: f64) {
    if let Err(e) = judged(run, median, worst) {
        panic!("{what}: {e}");
    }
}

/// The median, 95th percentile and worst of `v`, in milliseconds.
fn stats(mut v: Vec<f64>) -> (f64, f64, f64) {
    v.sort_by(f64::total_cmp);
    if v.is_empty() {
        return (0.0, 0.0, 0.0);
    }
    let at = |q: f64| v[((v.len() - 1) as f64 * q).round() as usize];
    (at(0.5), at(0.95), v[v.len() - 1])
}

/// Prints the run: the whole frame, then each phase anything was spent
/// in (a top-level one with the phases under it), median, p95 and worst,
/// what the graphics card still took after the frame, and the two
/// together, whose worst [`frame_bar`] judges. Returns the whole frame's.
fn report(name: &str, run: &Run) -> (f64, f64, f64) {
    let total = stats(run.frames.iter().map(|f| ms(f.total)).collect());
    eprintln!(
        "\n== {name}: {} frames{}",
        run.frames.len(),
        if run.stalled { ", STALLED" } else { "" }
    );
    eprintln!(
        "   {:<14} {:>8} {:>8} {:>8}",
        "phase", "median", "p95", "worst"
    );
    eprintln!(
        "   {:<14} {:>8.2} {:>8.2} {:>8.2}",
        "frame", total.0, total.1, total.2
    );
    for (phase, parent) in PHASES {
        let times: Vec<f64> = run
            .frames
            .iter()
            .map(|f| {
                ms(if parent.is_none() {
                    f.inclusive(phase)
                } else {
                    f.own(phase)
                })
            })
            .collect();
        if times.iter().all(|t| *t < 0.05) {
            continue;
        }
        let s = stats(times);
        let name = match parent {
            Some(_) => format!("  {phase}"),
            None => (*phase).to_owned(),
        };
        eprintln!("   {name:<14} {:>8.2} {:>8.2} {:>8.2}", s.0, s.1, s.2);
    }
    let card = run.card.iter().copied().map(ms).collect();
    for (name, v) in [("(card, after)", card), ("frame and card", drawn_in(run))] {
        let s = stats(v);
        eprintln!("   {name:<14} {:>8.2} {:>8.2} {:>8.2}", s.0, s.1, s.2);
    }
    total
}

#[test]
fn a_frame_the_card_draws_late_misses_the_bar() {
    let run = |frame: u64, card: u64| Run {
        frames: vec![
            Frame {
                total: Duration::from_millis(frame),
                own: Vec::new(),
            };
            3
        ],
        card: vec![Duration::from_millis(card); 3],
        stalled: false,
    };
    // Past the bars whether or not they are ten times looser.
    let late = bar(16.0) as u64 + 1;
    assert_eq!(judged(&run(2, 3), 6.0, 16.0), Ok(()));
    assert!(judged(&run(2, late), 6.0, 16.0).is_err());
    assert!(judged(&run(late, 0), 16.0, 16.0).is_err());
}

/// The process's CPU time so far (user and system), on Linux.
fn cpu() -> Option<Duration> {
    let s = std::fs::read_to_string("/proc/self/stat").ok()?;
    let f: Vec<&str> = s[s.rfind(')')? + 2..].split(' ').collect();
    // utime and stime, fields 14 and 15: 11 and 12 after the name.
    let ticks: u64 = f.get(11)?.parse::<u64>().ok()? + f.get(12)?.parse::<u64>().ok()?;
    Some(Duration::from_millis(ticks * 10))
}

/// Design 192's generator at 450 parts (4,500 occurrences), written into
/// `p` at once, as an import's one commit writes them.
fn generate_into(p: &Project) -> Summary {
    let stage = tempfile::tempdir().unwrap();
    let spec = Spec {
        races: false,
        ..Spec::parts(450)
    };
    let summary = scale::write(stage.path(), &spec, &[]);
    common::copy_project(stage.path(), &p.root);
    summary
}

/// NIST CTC 04, the committed STEP corpus's largest file: the densest
/// imported body the repository holds, as #1514's power supply was.
fn dense_step() -> String {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../ryustep/tests/corpus/nist_ctc_04_asme1_rd.stp")
        .display()
        .to_string()
}

#[test]
#[ignore = "a bar for hardware adapters: run with --ignored where it is recorded"]
fn s1_pins_idle_with_the_default_tiles() {
    if !hardware() {
        return;
    }
    let p = common::pins();
    p.ok(&["focus", "asm"]);
    let mut h = window(&p);
    until(&mut h, "pins drawn", |a| drawn(a, common::PINS + 1));
    // Repaints with nothing changed: a notification's, a progress line's.
    let run = measure(&mut h, 300, |_, _| {});
    report("1. pins, idle, default tiles", &run);
    // 44.C's bar (#1503): the frame outside the viewport.
    let (median, _, worst) = stats(outside_viewport(&run));
    eprintln!("   outside the viewport: median {median:.2} ms, worst {worst:.2} ms");
    assert!(
        median <= bar(3.0) && worst <= bar(16.0),
        "pins idle, outside the viewport: median {median:.2} ms (bar {}), worst {worst:.2} ms (bar {})",
        bar(3.0),
        bar(16.0)
    );
    // 44.D's (#1515): the whole frame.
    frame_bar("pins idle", &run, 3.0, 16.0);
}

#[test]
#[ignore = "a bar for hardware adapters: run with --ignored where it is recorded"]
fn s2_thousands_expanded_then_zoom_to_fit() {
    if !hardware() {
        return;
    }
    let p = Project::named("frame-bar-gen");
    let summary = generate_into(&p);
    let mut h = window(&p);
    until(&mut h, "4,500 occurrences drawn", |a| listed(a, &summary));
    common::expand_all(&mut h);
    // Expand all's loads settle first: the bar is the idle repaint's.
    until(&mut h, "Expand all's loads", |a| listed(a, &summary));
    let run = measure(&mut h, 120, |_, _| {});
    report("2. 4,500 occurrences, expanded, idle", &run);
    // 44.C's bar (#1503): the frame outside the viewport.
    let (median, _, worst) = stats(outside_viewport(&run));
    eprintln!("   outside the viewport: median {median:.2} ms, worst {worst:.2} ms");
    assert!(
        median <= bar(6.0) && worst <= bar(16.0),
        "4,500 expanded, idle, outside the viewport: median {median:.2} ms (bar {}), worst {worst:.2} ms (bar {})",
        bar(6.0),
        bar(16.0)
    );
    // 44.D's (#1515): the whole frame.
    frame_bar("4,500 expanded, idle", &run, 6.0, 16.0);
    // One occurrence moved on every frame, as a playing motion moves its
    // instances: the tree builds nothing, the picker is re-posed (#1515).
    let (asm, path) = {
        let m = &h.state().opened().ws.model;
        let (name, a) = (m.parts.iter())
            .filter(|(_, p)| p.assembly)
            .max_by_key(|(_, p)| p.occurrences.len())
            .expect("the generator's assembly");
        (name.clone(), a.occurrences[0].path.clone())
    };
    let builds = h.state().opened().ws.tree_builds();
    let moving = measure(&mut h, 120, |h, i| {
        let step = ryucad::explode::Step::from_json(&serde_json::json!({
            "occurrences": [path.clone()],
            "translate_m": [0.001 * (i + 1) as f64, 0.0, 0.0],
            "centre_m": [0.0, 0.0, 0.0]}))
        .expect("a step");
        let offsets = ryucad::explode::offsets(&[step], 1.0);
        let ws = &mut h.state_mut().opened_mut().ws;
        ws.model.explode(Some((asm.clone(), offsets)));
    });
    report("2. 4,500 expanded, one occurrence moving", &moving);
    assert_eq!(
        h.state().opened().ws.tree_builds(),
        builds,
        "a pose built the tree's rows"
    );
    frame_bar("4,500 expanded, one occurrence moving", &moving, 3.0, 16.0);
    h.state_mut().opened_mut().ws.model.explode(None);
    // Zoom to fit, from a new direction each time, so every body's points
    // are framed again.
    let mut fits = Vec::new();
    for k in 0..10 {
        let o = h.state_mut().opened_mut();
        let c = o.view.nav.camera.clone();
        o.view.nav.camera = ryucad::view::orbit(&c, c.target, 0.3 * (k + 1) as f64, 0.0);
        let t = Instant::now();
        o.view.fit(&mut o.ws, None);
        fits.push(ms(t.elapsed()));
    }
    let s = stats(fits);
    eprintln!("   zoom to fit: median {:.2} ms, worst {:.2} ms", s.0, s.2);
    // 44.B's bar (#1505): the median, and no fit past one frame at
    // 60 Hz (the first fit after idle wakes the pool).
    assert!(
        s.0 <= bar(5.0) && s.2 <= bar(16.0),
        "zoom to fit at 4,500: median {:.2} ms (bar {}), worst {:.2} ms (bar {})",
        s.0,
        bar(5.0),
        s.2,
        bar(16.0)
    );
}

#[test]
#[ignore = "a bar for hardware adapters: run with --ignored where it is recorded"]
fn s3_a_burst_lands_then_activity_idles() {
    if !hardware() {
        return;
    }
    let p = Project::named("frame-bar-burst");
    let mut h = window(&p);
    wait_for(&mut h, "the empty project open", quiet);
    let summary = generate_into(&p);
    // While it lands: every frame until it has settled, as `until` judges.
    let mut landing = Run::default();
    let t = Instant::now();
    let mut same: Option<((usize, usize, usize), Instant)> = None;
    loop {
        let (f, card) = stepped(&mut h, &|| {});
        let stall = f.total > STALL;
        landing.frames.push(f);
        landing.card.push(card);
        let a = h.state();
        let settled = if listed(a, &summary) && quiet(a) {
            let now = shape(a);
            match same {
                Some((s, since)) if s == now => since.elapsed() >= SETTLE,
                _ => {
                    same = Some((now, Instant::now()));
                    false
                }
            }
        } else {
            same = None;
            false
        };
        if settled || stall || t.elapsed() > LOAD {
            landing.stalled = stall;
            break;
        }
    }
    eprintln!("landed in {:.1} s", t.elapsed().as_secs_f64());
    report("3. 4,500 occurrences landing in an open window", &landing);
    // 44.B's bar (#1505): framing on every frame.
    let worst = quantile(phase(&landing, "framing"), 1.0);
    assert!(
        worst <= bar(5.0),
        "framing while 4,500 land: worst {worst:.2} ms, over {} ms",
        bar(5.0)
    );
    // The Activity tab shown, nothing changing.
    h.get_by_label("Activity").click();
    h.step();
    let run = measure(&mut h, 120, |_, _| {});
    report("3. idle after the burst, Activity shown", &run);
    // 44.C's bar (#1504): the Activity tile on every frame.
    let worst = quantile(phase(&run, "activity"), 1.0);
    assert!(
        worst <= bar(0.5),
        "the Activity tile idle after the burst: worst {worst:.2} ms, over {} ms",
        bar(0.5)
    );
}

/// The pointer along a pass across the viewport's middle third, `i` of
/// `n`, there and back.
fn along(r: egui::Rect, i: usize, n: usize) -> egui::Pos2 {
    let t = (i % n) as f32 / n as f32;
    let t = if t < 0.5 { t * 2.0 } else { 2.0 - t * 2.0 };
    egui::pos2(
        r.left() + r.width() * (0.2 + 0.6 * t),
        r.top() + r.height() * (0.45 + 0.1 * (t * 7.0).sin()),
    )
}

/// The hover's scenarios on a loaded window: at rest over the model's
/// middle, then moving. The pointer's first frame over the model (its
/// meshes' trees built) is printed apart. Returns the runs, at rest and
/// moving, having asserted that the one at rest picked nothing (44.B).
fn hovers(h: &mut Harness<'static, App>, name: &str) -> (Run, Run) {
    use ryucad_app::core::pick;
    let r = h.state().opened().view.rect;
    h.hover_at(r.center());
    h.step();
    eprintln!(
        "\n== {name}: the first hover: {:.2} ms",
        ms(clock::last().own("hover"))
    );
    let picks = pick::picks();
    let rest = measure(h, 300, |_, _| {});
    report(&format!("{name}: pointer at rest"), &rest);
    let picked = pick::picks() - picks;
    assert_eq!(
        picked, 0,
        "{name}: the pointer at rest picked {picked} times"
    );
    let moving = measure(h, 300, |h, i| h.hover_at(along(r, i, 150)));
    report(&format!("{name}: pointer moving"), &moving);
    let p99 = quantile(phase(&moving, "hover"), 0.99);
    eprintln!("   hover p99: {p99:.2} ms");
    (rest, moving)
}

#[test]
#[ignore = "a bar for hardware adapters: run with --ignored where it is recorded"]
fn s4_the_radial_engines_hover() {
    if !hardware() {
        return;
    }
    let p = common::corpus("radial-engine");
    p.ok(&["focus", "engine"]);
    let mut h = window(&p);
    until(&mut h, "the engine drawn", |a| drawn(a, 1));
    let (_, moving) = hovers(&mut h, "4. radial engine");
    // 44.B's bar (#1506).
    let p99 = quantile(phase(&moving, "hover"), 0.99);
    assert!(
        p99 <= bar(3.0),
        "the radial engine's hover, moving: p99 {p99:.2} ms, over {} ms",
        bar(3.0)
    );
}

#[test]
#[ignore = "a bar for hardware adapters: run with --ignored where it is recorded"]
fn s5_a_dense_import_seen_from_afar() {
    if !hardware() {
        return;
    }
    let p = Project::named("frame-bar-dense");
    p.ok(&["import", &dense_step(), "--part", "psu"]);
    p.ok(&["config", "set", "display.quality", "fine"]);
    p.ok(&["focus", "psu"]);
    let mut h = window(&p);
    until(&mut h, "the import drawn", |a| drawn(a, 1));
    // From afar: the model a few hundred pixels across, its edges dense.
    {
        let o = h.state_mut().opened_mut();
        let c = o.view.nav.camera.clone();
        o.view.nav.camera = ryucad::view::zoom(&c, 4.0, None);
    }
    h.step();
    let (rest, moving) = hovers(&mut h, "5. dense import from afar");
    p.ok(&["config", "set", "display.quality", "normal"]);
    // 44.B's bar (#1506, #1514's cause).
    let worst = quantile(phase(&rest, "hover"), 1.0).max(quantile(phase(&moving, "hover"), 1.0));
    assert!(
        worst <= bar(8.0),
        "the dense import's hover: worst {worst:.2} ms, over {} ms",
        bar(8.0)
    );
}

/// #1515's shape: an assembly with a dense import, 30 fixed plates and
/// three free arms, each turned by a motion's `rotate` drive about its
/// own axis.
fn motion_project() -> Project {
    let p = Project::named("frame-bar-motion");
    p.ok(&["import", &dense_step(), "--part", "psu"]);
    p.ok(&["part", "create", "plate"]);
    p.ok(&[
        "feature", "add", "plate", "box", "--id", "slab", "--param", "x=40", "--param", "y=40",
        "--param", "z=4",
    ]);
    p.ok(&["part", "create", "arm"]);
    p.ok(&[
        "feature", "add", "arm", "box", "--id", "bar", "--param", "x=30", "--param", "y=4",
        "--param", "z=4",
    ]);
    p.ok(&["part", "create", "rig", "--assembly"]);
    p.ok(&[
        "feature", "add", "rig", "instance", "--id", "psu", "--of", "psu", "--fixed",
    ]);
    for i in 0..30 {
        let id = format!("pl{i}");
        let at = format!("{},{},-50", 50 * (i % 6), 50 * (i / 6));
        p.ok(&[
            "feature", "add", "rig", "instance", "--id", &id, "--of", "plate", "--fixed",
            "--origin", &at,
        ]);
    }
    for i in 0..3 {
        let (id, at) = (format!("s{i}"), format!("{},0,0", 300 + 60 * i));
        p.ok(&[
            "feature", "add", "rig", "instance", "--id", &id, "--of", "arm", "--origin", &at,
        ]);
    }
    save_servos(&p);
    p.ok(&["focus", "rig"]);
    p
}

/// The rig's motion: the three arms each turned half a turn about its
/// own z, 21 steps (`motion_project`'s, and again after a rebuild).
fn save_servos(p: &Project) {
    let drives: Vec<serde_json::Value> = (0..3)
        .map(|i| {
            let x = 300 + 60 * i;
            serde_json::json!({"instances": [format!("s{i}")],
                "rotate": {"axis": {"origin": [format!("{x} mm"), "0 mm", "0 mm"], "direction": "z"},
                           "from": "0 deg", "to": "180 deg"}})
        })
        .collect();
    p.ok(&[
        "motion",
        "save",
        "rig",
        "servos",
        "--steps",
        "21",
        "--drives",
        &serde_json::Value::Array(drives).to_string(),
    ]);
}

/// `n` frames paced as a 60 Hz display drives them, and the share of a
/// core the process used meanwhile.
fn paced(
    h: &mut Harness<'static, App>,
    n: usize,
    mut each: impl FnMut(&mut Harness<'static, App>, usize),
) -> (Run, Option<f64>) {
    let tick = Duration::from_micros(16_667);
    let (c0, t0) = (cpu(), Instant::now());
    let run = measure(h, n, |h, i| {
        each(h, i);
        if let Some(d) = (t0 + tick * i as u32).checked_duration_since(Instant::now()) {
            std::thread::sleep(d);
        }
    });
    let used = cpu().zip(c0).map(|(a, b)| ms(a - b) / ms(t0.elapsed()));
    (run, used)
}

#[test]
#[ignore = "a bar for hardware adapters: run with --ignored where it is recorded"]
fn s6_a_motion_playing() {
    if !hardware() {
        return;
    }
    let p = motion_project();
    let mut h = window(&p);
    until(&mut h, "the rig drawn", |a| drawn(a, 34));
    p.ok(&["motion", "show", "servos", "--part", "rig", "--play"]);
    wait_for(&mut h, "the motion playing", |a| {
        a.opened().ws.assembly.motions.playing()
    });
    let (run, used) = paced(&mut h, 300, |_, _| {});
    report("6. motion playing", &run);
    // 44.D's bars (#1515): the frame, and the process's CPU.
    frame_bar("motion playing", &run, 3.0, 16.0);
    processor("motion playing", used, 0.5);
    let r = h.state().opened().view.rect;
    let (run, used) = paced(&mut h, 300, |h, i| h.hover_at(along(r, i, 60)));
    report("6. motion playing, pointer moving over it", &run);
    frame_bar("motion playing, pointer moving", &run, 3.0, 16.0);
    processor("motion playing, pointer moving", used, 0.5);
    p.ok(&["motion", "show", "--off"]);
}

/// Prints the process's CPU over a paced run, a share of one core, and
/// asserts it is at most `share` (44.D).
fn processor(what: &str, used: Option<f64>, share: f64) {
    let Some(u) = used else {
        eprintln!("   process CPU: not read on this platform");
        return;
    };
    eprintln!("   process CPU: {:.0}% of a core", u * 100.0);
    assert!(
        u <= bar(share),
        "{what}: the process at {:.0}% of a core (bar {:.0}%)",
        u * 100.0,
        bar(share) * 100.0
    );
}

/// #1514's rebuild: one batch that deletes every part the rig is made of,
/// and the rig, and makes them again, as the script in that session did
/// (its motion goes with the rig). Round `k` makes the plates `4 + k` mm
/// thick, so each round changes the model (the same bytes again would
/// change nothing).
fn rebuild_ops(k: u32) -> serde_json::Value {
    use serde_json::json;
    let mut ops = vec![
        json!({"method": "part.delete", "params": {"part": "rig"}}),
        json!({"method": "part.delete", "params": {"part": "plate"}}),
        json!({"method": "part.delete", "params": {"part": "arm"}}),
        json!({"method": "part.create", "params": {"part": "plate"}}),
        json!({"method": "feature.add", "params": {"part": "plate", "type": "box", "id": "slab",
            "params": {"x": 40, "y": 40, "z": 4 + k}}}),
        json!({"method": "part.create", "params": {"part": "arm"}}),
        json!({"method": "feature.add", "params": {"part": "arm", "type": "box", "id": "bar",
            "params": {"x": 30, "y": 4, "z": 4}}}),
        json!({"method": "part.create", "params": {"part": "rig", "kind": "assembly"}}),
        json!({"method": "feature.add", "params": {"part": "rig", "type": "instance", "id": "psu",
            "of": "psu", "fixed": true}}),
    ];
    for i in 0..30 {
        let at = [50 * (i % 6), 50 * (i / 6), -50].map(|v| format!("{v} mm"));
        ops.push(
            json!({"method": "feature.add", "params": {"part": "rig", "type": "instance",
            "id": format!("pl{i}"), "of": "plate", "fixed": true, "placement": {"origin": at}}}),
        );
    }
    for i in 0..3 {
        let at = [format!("{} mm", 300 + 60 * i), "0 mm".into(), "0 mm".into()];
        ops.push(
            json!({"method": "feature.add", "params": {"part": "rig", "type": "instance",
            "id": format!("s{i}"), "of": "arm", "placement": {"origin": at}}}),
        );
    }
    json!({ "ops": ops })
}

#[test]
#[ignore = "a bar for hardware adapters: run with --ignored where it is recorded"]
fn s7_a_motion_and_the_pointer_after_three_rebuilds() {
    // #1514's repro: a window that has taken three whole-project rebuilds,
    // then a motion playing with the pointer working over it, two minutes.
    if !hardware() {
        return;
    }
    let p = motion_project();
    let mut h = window(&p);
    until(&mut h, "the rig drawn", |a| drawn(a, 34));
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("rebuild.json");
    for k in 1..=3 {
        std::fs::write(&file, rebuild_ops(k).to_string()).unwrap();
        let logged = h.state().opened().ws.activity.entries.len();
        p.ok(&["batch", file.to_str().unwrap()]);
        // Its activity entry has come, and the rig is drawn again.
        until(&mut h, &format!("rebuild {k}"), |a| {
            a.opened().ws.activity.entries.len() > logged && drawn(a, 34)
        });
    }
    save_servos(&p);
    p.ok(&["motion", "show", "servos", "--part", "rig", "--play"]);
    wait_for(&mut h, "the motion playing", |a| {
        a.opened().ws.assembly.motions.playing()
    });
    let r = h.state().opened().view.rect;
    let (run, used) = paced(&mut h, 7200, |h, i| h.hover_at(along(r, i, 60)));
    report("7. after three rebuilds, motion and pointer, 2 min", &run);
    processor("after three rebuilds, motion and pointer", used, 0.5);
    // Design 1384's bar: no frame over 50 ms in two minutes.
    let worst = stats(drawn_in(&run)).2;
    assert!(
        !run.stalled && worst <= bar(50.0),
        "after three rebuilds, motion and pointer: worst {worst:.2} ms (bar {})",
        bar(50.0)
    );
    p.ok(&["motion", "show", "--off"]);
}

/// #2428: the window at rest and turning with much of a large assembly
/// selected: ryucad 61.A's bars, scenario 2's for the same assembly.
/// Before 61.A a frame's median was 7 to 15 ms with 2,500 selected and
/// 43 ms with a hundred instances each named. A mostly idle card may sit
/// at a low clock and take twice as long, so compare several runs.
#[test]
#[ignore = "a bar for hardware adapters: run with --ignored where it is recorded"]
fn s8_a_large_selection_at_rest() {
    if !hardware() {
        return;
    }
    let p = Project::named("frame-bar-sel");
    let summary = generate_into(&p);
    let mut h = window(&p);
    until(&mut h, "4,500 occurrences drawn", |a| listed(a, &summary));
    let paths: Vec<(String, Vec<String>)> = {
        let m = &h.state().opened().ws.model;
        let (name, a) = (m.parts.iter())
            .filter(|(_, p)| p.assembly)
            .max_by_key(|(_, p)| p.occurrences.len())
            .expect("the generator's assembly");
        let split = |t: &str| t.split('/').map(str::to_owned).collect();
        (a.occurrences.iter())
            .map(|o| (name.to_string(), split(&o.path)))
            .collect()
    };
    // What the first `n` steps of the paths name: a module, or subassemblies.
    let at = |n: usize| -> Vec<String> {
        let all: std::collections::BTreeSet<String> = (paths.iter())
            .map(|(a, p)| format!("{a}/{}", p[..n.min(p.len())].join("/")))
            .collect();
        all.into_iter().collect()
    };
    let subs = at(2);
    let cases = [
        ("nothing", Vec::new()),
        ("one instance", vec![at(9)[0].clone()]),
        ("one subassembly", subs[..1].to_vec()),
        ("five subassemblies", subs[..5].to_vec()),
        ("the module", at(1)),
        ("a hundred instances, each named", at(9)[..100].to_vec()),
    ];
    let camera = h.state().opened().view.nav.camera.clone();
    let mut runs = Vec::new();
    for ((what, refs), expected) in cases.into_iter().zip([0, 1, 500, 2500, 4500, 100]) {
        let count = (paths.iter())
            .filter(|(a, p)| {
                let t = format!("{a}/{}", p.join("/"));
                refs.iter()
                    .any(|r| t == *r || t.starts_with(&format!("{r}/")))
            })
            .count();
        assert_eq!(count, expected, "{what}: {:?}", refs.first());
        let want = refs.clone();
        h.state_mut()
            .opened_mut()
            .ws
            .select(refs.clone(), ryucad::live::SelectMode::Replace);
        wait_for(&mut h, what, move |a| {
            let mine = a.opened().ws.myself().map(|m| m.selection.clone());
            mine.is_some_and(|s| s.len() == want.len() && want.iter().all(|r| s.contains(r)))
        });
        measure(&mut h, 10, |_, _| {});
        let run = measure(&mut h, 120, |_, _| {});
        report(
            &format!("8. {what} selected, {count} occurrences {:?}", refs.first()),
            &run,
        );
        let turning = measure(&mut h, 120, |h, _| {
            let nav = &mut h.state_mut().opened_mut().view.nav;
            let c = nav.camera.clone();
            nav.camera = ryucad::view::orbit(&c, c.target, 0.02, 0.0);
        });
        report(&format!("8. {what} selected, turning"), &turning);
        h.state_mut().opened_mut().view.nav.camera = camera.clone();
        runs.push((format!("{what} selected"), run));
        runs.push((format!("{what} selected, turning"), turning));
    }
    // Every case is printed before any is judged.
    for (what, run) in &runs {
        frame_bar(what, run, 6.0, 16.0);
    }
}

/// Design 1838: 4,500 instances in X-ray at rest and turning, with nothing
/// and with a subassembly of 500 selected, and X pressed ten times:
/// 61.B's bars. Pressing X uploads nothing.
#[test]
#[ignore = "a bar for hardware adapters: run with --ignored where it is recorded"]
fn s9_x_ray() {
    if !hardware() {
        return;
    }
    let p = Project::named("frame-bar-xray");
    let summary = generate_into(&p);
    let mut h = window(&p);
    until(&mut h, "4,500 occurrences drawn", |a| listed(a, &summary));
    let sub = {
        let m = &h.state().opened().ws.model;
        let (name, a) = (m.parts.iter())
            .filter(|(_, p)| p.assembly)
            .max_by_key(|(_, p)| p.occurrences.len())
            .expect("the generator's assembly");
        let first = (a.occurrences.iter().map(|o| o.path.as_str()).min()).expect("one");
        let of: Vec<&str> = first.split('/').take(2).collect();
        let sub = format!("{name}/{}", of.join("/"));
        let under = m.occurrence_bodies(&sub).len();
        assert!((500..1000).contains(&under), "{under} bodies in {sub}");
        sub
    };
    let camera = h.state().opened().view.nav.camera.clone();
    let mut runs = Vec::new();
    let mut both = |h: &mut Harness<'static, App>, what: &str| {
        measure(h, 10, |_, _| {});
        let rest = measure(h, 120, |_, _| {});
        report(&format!("9. {what}"), &rest);
        let turning = measure(h, 120, |h, _| {
            let nav = &mut h.state_mut().opened_mut().view.nav;
            let c = nav.camera.clone();
            nav.camera = ryucad::view::orbit(&c, c.target, 0.02, 0.0);
        });
        report(&format!("9. {what}, turning"), &turning);
        h.state_mut().opened_mut().view.nav.camera = camera.clone();
        runs.push((what.to_owned(), rest));
        runs.push((format!("{what}, turning"), turning));
    };
    both(&mut h, "X-ray off, nothing selected");
    // The turn's own levels are in before the uploads are counted.
    until(&mut h, "the levels turning asked for", |_| true);
    let was = h.state().opened().view.uploads();
    // On, off, on...: each press's frame and the five after it.
    let presses = measure(&mut h, 60, |h, i| {
        if i % 6 == 0 {
            let ws = &mut h.state_mut().opened_mut().ws;
            let on = !ws.model.xray;
            ws.set_xray(on);
        }
    });
    report("9. X pressed ten times", &presses);
    assert_eq!(h.state().opened().view.uploads(), was, "X uploads nothing");
    h.state_mut().opened_mut().ws.set_xray(true);
    wait_for(&mut h, "X-ray", |a| a.opened().ws.idle());
    both(&mut h, "X-ray, nothing selected");
    let one = vec![sub];
    (h.state_mut().opened_mut().ws).select(one.clone(), ryucad::live::SelectMode::Replace);
    wait_for(&mut h, "500 selected", move |a| {
        (a.opened().ws.myself()).is_some_and(|m| m.selection == one)
    });
    both(&mut h, "X-ray, 500 selected");
    assert!(h.state().opened().ws.model.xray);
    // Every case is printed before any is judged.
    for (what, run) in &runs {
        frame_bar(what, run, 6.0, 16.0);
    }
    frame_bar("X pressed", &presses, 16.0, 16.0);
}

/// The bars catch a scene too heavy for the graphics card (#2607): X-ray
/// over 4,500 instances is drawn in a larger and larger window, until the card
/// alone needs longer than a frame may take, and that run misses the bar.
#[test]
#[ignore = "a bar for hardware adapters: run with --ignored where it is recorded"]
fn s15_a_scene_too_heavy_for_the_card_misses() {
    if !hardware() {
        return;
    }
    let p = Project::named("frame-bar-heavy");
    let summary = generate_into(&p);
    let mut h = window(&p);
    until(&mut h, "4,500 occurrences drawn", |a| listed(a, &summary));
    h.state_mut().opened_mut().ws.set_xray(true);
    wait_for(&mut h, "X-ray", |a| a.opened().ws.idle());
    let mut first = 0.0;
    for k in [1.0, 2.0, 3.0, 4.0, 5.0] {
        // The window's size, not its scale: the app sets that itself.
        h.set_size(egui::vec2(1600.0, 1000.0) * k);
        until(&mut h, "drawn at the new size", |_| true);
        measure(&mut h, 10, |_, _| {});
        let run = measure(&mut h, 60, |_, _| {});
        let r = h.state().opened().view.rect;
        let pixels = r.area() * h.ctx.pixels_per_point().powi(2);
        if k == 1.0 {
            first = pixels;
        }
        assert!(
            pixels >= 0.99 * k * k * first,
            "{pixels} pixels, from {first}"
        );
        let size = format!("{:.0}x{:.0}", r.width(), r.height());
        report(&format!("15. X-ray, a viewport of {size}"), &run);
        if late(&run) {
            return;
        }
    }
    // A card that draws even that in time gets more to do behind each
    // frame (before it, the frame itself can wait for the work).
    let work = card_work();
    for n in (0..14).map(|k| 1 << k) {
        let run = measure_with(&mut h, 60, |_, _| {}, || work(n));
        report(&format!("15. the same, and {n} copies of 64 MiB"), &run);
        if late(&run) {
            return;
        }
    }
    panic!("nothing here keeps this card busy past the bar: give it more");
}

/// Whether the card's median alone is past a whole frame's worst; the bar
/// must then refuse the run.
fn late(run: &Run) -> bool {
    let card = stats(run.card.iter().copied().map(ms).collect()).0;
    if card <= bar(16.0) {
        return false;
    }
    let e = judged(run, 6.0, 16.0).expect_err("a scene too heavy passes");
    eprintln!("   misses, as it should: {e}");
    true
}

/// Design 1835: an explode of 1,000 steps over 4,500 instances shown, the
/// Explode panel at rest, scrolled, and with the pointer resting on the
/// step that moves them all: 59.C's bars.
#[test]
#[ignore = "a bar for hardware adapters: run with --ignored where it is recorded"]
fn s10_a_thousand_steps() {
    const STEPS: usize = 1_000;
    if !hardware() {
        return;
    }
    let p = Project::named("frame-bar-steps");
    let summary = generate_into(&p);
    let mut h = window(&p);
    until(&mut h, "4,500 occurrences drawn", |a| listed(a, &summary));
    let (asm, paths) = {
        let m = &h.state().opened().ws.model;
        let (name, a) = (m.parts.iter())
            .filter(|(_, p)| p.assembly)
            .max_by_key(|(_, p)| p.occurrences.len())
            .expect("the generator's assembly");
        let paths: Vec<String> = a.occurrences.iter().map(|o| o.path.clone()).collect();
        (name.clone(), paths)
    };
    assert_eq!(paths.len(), 4_500);
    // The first moves them all, by the instances the assembly itself
    // places; each of the others one more.
    let tops: std::collections::BTreeSet<&str> =
        (paths.iter()).filter_map(|p| p.split('/').next()).collect();
    let mut steps = vec![serde_json::json!({"instances": tops, "translate": [0, 0, 40]})];
    for k in 1..STEPS {
        steps.push(serde_json::json!({
            "instances": [paths[k * 4]],
            "translate": [0, k % 7 * 10, 10 + k % 5],
        }));
    }
    let steps = serde_json::Value::Array(steps).to_string();
    p.ok(&["explode", "save", &asm, "apart", "--steps", &steps]);
    h.state_mut().opened_mut().ws.wants_tile = Some("explode");
    wait_for(&mut h, "the explode listed", |a| {
        let x = &a.opened().ws.assembly.explodes;
        a.opened().ws.idle() && x.list.first().is_some_and(|e| e.resolved.len() == STEPS)
    });
    (h.state_mut().opened_mut().ws).show_explode(Some("apart"), Some(1.0), false);
    let on = asm.clone();
    until(&mut h, "the explode shown", move |a| {
        a.opened().ws.assembly.explodes.current(&on).is_some()
    });
    h.event(egui::Event::PointerGone);
    measure(&mut h, 10, |_, _| {});
    let built = h.state().opened().kept.explode.built;
    let rest = measure(&mut h, 120, |_, _| {});
    report("10. the Explode panel, 1,000 steps, at rest", &rest);
    let all = h.get_by_label_contains(", 4500, Z +40").rect().center();
    h.event(egui::Event::PointerMoved(all));
    measure(&mut h, 10, |_, _| {});
    assert_eq!(h.state().opened().ws.model.lit.len(), 4_500);
    let pointed = measure(&mut h, 120, |_, _| {});
    report("10. the pointer on the step that moves all 4,500", &pointed);
    let scrolled = measure(&mut h, 120, |h, _| {
        h.event(egui::Event::MouseWheel {
            source: egui::MouseWheelSource::Wheel,
            unit: egui::MouseWheelUnit::Point,
            delta: egui::vec2(0.0, -200.0),
            phase: egui::TouchPhase::Move,
            modifiers: egui::Modifiers::NONE,
        });
    });
    report("10. the panel scrolled", &scrolled);
    let kept = &h.state().opened().kept.explode;
    assert_eq!(kept.built, built, "the lines are kept");
    // Every case is printed before any is judged.
    frame_bar("the Explode panel at rest", &rest, 6.0, 16.0);
    frame_bar("a step of all 4,500 pointed at", &pointed, 6.0, 16.0);
    frame_bar("the Explode panel scrolled", &scrolled, 6.0, 16.0);
}

/// `n` frames of the wheel turning down with the pointer at `over`.
fn scrolling(h: &mut Harness<'static, App>, over: egui::Pos2, n: usize) -> Run {
    h.event(egui::Event::PointerMoved(over));
    measure(h, 10, |_, _| {});
    measure(h, n, |h, _| {
        h.event(egui::Event::MouseWheel {
            source: egui::MouseWheelSource::Wheel,
            unit: egui::MouseWheelUnit::Point,
            delta: egui::vec2(0.0, -200.0),
            phase: egui::TouchPhase::Move,
            modifiers: egui::Modifiers::NONE,
        });
    })
}

/// The window in Direct edit, where a panel's rows have fields.
fn editing(p: &Project) -> Harness<'static, App> {
    use ryucad_app::core::modes::Mode;
    let mut h = window(p);
    wait_for(&mut h, "the project opened", |a| a.opened().ws.idle());
    h.state_mut().opened_mut().ws.set_mode(Mode::Edit);
    wait_for(&mut h, "Direct edit", |a| {
        a.opened().ws.session.mode == Mode::Edit
    });
    h
}

/// Holds a panel's frames, but for the viewport's part of them, to 6 ms
/// and none past 16 (ryucad 59.D).
fn panel_bar(what: &str, run: &Run) {
    let (m, _, w) = stats(outside_viewport(run));
    eprintln!("   {what}, outside the viewport: median {m:.2} ms, worst {w:.2} ms");
    assert!(
        !run.stalled && m <= bar(6.0) && w <= bar(16.0),
        "{what}, outside the viewport: median {m:.2} ms (bar {}), worst {w:.2} ms (bar {})",
        bar(6.0),
        bar(16.0)
    );
}

#[test]
#[ignore = "a bar for hardware adapters: run with --ignored where it is recorded"]
fn s11_a_thousand_annotations() {
    const MANY: usize = 1_000;
    if !hardware() {
        return;
    }
    let p = Project::named("frame-bar-annotations").with_part();
    let body = "Round this one, it catches on the cable when the lid is closed.";
    let face = format!("p/base/{}", common::face_up(&p, "p", "base", 1.0));
    let made = p.ok(&["annotations", "add", &face, "--comment", body]);
    let id = made["annotation"]["id"].as_str().unwrap().to_owned();
    p.ok(&["annotations", "reply", &id, "1 mm or 2 mm?"]);
    let folder = p.root.join("annotations");
    let first = std::fs::read_to_string(folder.join(format!("{id}.json"))).unwrap();
    // The rest are that one under IDs of their own, as a pull brings them.
    let letters: Vec<char> = "abcdefghijklmnopqrstuvwxyz234567".chars().collect();
    for k in 1..MANY {
        let other = format!("zzzzzzzz{}{}", letters[k / 32], letters[k % 32]);
        let text = first.replace(&id, &other);
        std::fs::write(folder.join(format!("{other}.json")), text).unwrap();
    }
    let mut h = editing(&p);
    until(&mut h, "the annotations read", |a| {
        a.opened().ws.annotations.all.len() == MANY
    });
    h.state_mut().opened_mut().ws.wants_tile = Some("annotations");
    measure(&mut h, 30, |_, _| {});
    let over = h.get_by_label("Mine").rect().center() + egui::vec2(0.0, 80.0);
    let rest = measure(&mut h, 120, |_, _| {});
    report(
        "11. the Annotations panel, 1,000 annotations, at rest",
        &rest,
    );
    let scrolled = scrolling(&mut h, over, 120);
    report("11. the panel scrolled", &scrolled);
    assert!(
        h.query_by_label("Mine")
            .is_none_or(|n| n.rect().bottom() < over.y - 80.0),
        "the panel didn't scroll"
    );
    panel_bar("the Annotations panel at rest", &rest);
    panel_bar("the Annotations panel scrolled", &scrolled);
}

#[test]
#[ignore = "a bar for hardware adapters: run with --ignored where it is recorded"]
fn s12_five_thousand_equations() {
    const MANY: usize = 5_000;
    if !hardware() {
        return;
    }
    let p = Project::named("frame-bar-equations").with_part();
    let sets: Vec<String> = (0..MANY)
        .map(|k| format!("size_{k:04}={k} mm + 1 mm"))
        .collect();
    let mut args = vec!["param", "set", "p"];
    args.extend(sets.iter().map(String::as_str));
    p.ok(&args);
    let mut h = editing(&p);
    until(&mut h, "the part drawn", |a| drawn(a, 1));
    h.state_mut().opened_mut().ws.wants_tile = Some("equations");
    wait_for(&mut h, "the equations listed", |a| {
        let ws = &a.opened().ws;
        ws.idle() && (ws.parameters.equations.as_ref()).is_some_and(|e| e.rows.len() >= MANY)
    });
    measure(&mut h, 30, |_, _| {});
    let over = h.get_by_label("p size_0000").rect().center();
    let rest = measure(&mut h, 120, |_, _| {});
    report("12. the Equations panel, 5,000 rows, at rest", &rest);
    let scrolled = scrolling(&mut h, over, 120);
    report("12. the panel scrolled", &scrolled);
    assert!(
        h.query_by_label("p size_0000").is_none(),
        "the panel didn't scroll"
    );
    panel_bar("the Equations panel at rest", &rest);
    panel_bar("the Equations panel scrolled", &scrolled);
}

#[test]
#[ignore = "a bar for hardware adapters: run with --ignored where it is recorded"]
fn s13_a_bom_of_a_thousand_lines() {
    use serde_json::json;
    const MANY: usize = 1_000;
    if !hardware() {
        return;
    }
    let p = Project::named("frame-bar-bom");
    // None has a part number, so each is found wanting.
    p.ok(&["pdm", "init"]);
    let mut ops = vec![json!({"method": "part.create",
        "params": {"part": "frame", "kind": "assembly"}})];
    for k in 0..MANY {
        let part = format!("part_{k:04}");
        ops.push(json!({"method": "part.create", "params": {"part": part}}));
        ops.push(json!({"method": "feature.add", "params": {"part": "frame",
            "type": "instance", "id": format!("i{k}"), "of": part}}));
    }
    let file = p.root.parent().unwrap().join("bom.json");
    std::fs::write(&file, json!({"ops": ops}).to_string()).unwrap();
    p.ok(&["batch", file.to_str().unwrap()]);
    let mut h = editing(&p);
    h.state_mut().opened_mut().ws.wants_tile = Some("bom");
    wait_for(&mut h, "the BOM listed", |a| {
        a.opened().ws.idle() && a.opened().ws.pdm.bom.tree.len() == MANY
    });
    measure(&mut h, 30, |_, _| {});
    let first = "BOM line 1: part_0000";
    let over = h.get_by_label(first).rect().center();
    h.event(egui::Event::PointerMoved(over));
    let rest = measure(&mut h, 120, |_, _| {});
    report("13. the BOM panel, 1,000 lines, one pointed at", &rest);
    let scrolled = scrolling(&mut h, over, 120);
    report("13. the panel scrolled", &scrolled);
    assert!(h.query_by_label(first).is_none(), "the panel didn't scroll");
    panel_bar("the BOM panel at rest", &rest);
    panel_bar("the BOM panel scrolled", &scrolled);
}

#[test]
#[ignore = "a bar for hardware adapters: run with --ignored where it is recorded"]
fn s14_a_thousand_branches() {
    const MANY: usize = 1_000;
    if !hardware() {
        return;
    }
    let p = Project::named("frame-bar-branches").with_part().committed();
    let head = std::fs::read_to_string(p.root.join(".git/refs/heads/main")).unwrap();
    let mut packed = "# pack-refs with: peeled fully-peeled sorted \n".to_owned();
    for k in 0..MANY {
        packed += &format!("{} refs/heads/branch-{k:04}\n", head.trim());
    }
    std::fs::write(p.root.join(".git/packed-refs"), packed).unwrap();
    let mut h = editing(&p);
    h.state_mut().opened_mut().ws.wants_tile = Some("branches");
    wait_for(&mut h, "the branches listed", |a| {
        a.opened().ws.idle() && a.opened().ws.branches.branches().len() > MANY
    });
    measure(&mut h, 30, |_, _| {});
    let first = "Branch branch-0000";
    let over = h.get_by_label(first).rect().center();
    let rest = measure(&mut h, 120, |_, _| {});
    report("14. the Branches panel, 1,000 branches, at rest", &rest);
    let scrolled = scrolling(&mut h, over, 120);
    report("14. the panel scrolled", &scrolled);
    assert!(h.query_by_label(first).is_none(), "the panel didn't scroll");
    panel_bar("the Branches panel at rest", &rest);
    panel_bar("the Branches panel scrolled", &scrolled);
}

/// Frames from opening something until ten after it shows, onto `run`.
fn opening(h: &mut Harness<'static, App>, run: &mut Run, name: &str) {
    let mut after = 0;
    let t = Instant::now();
    while after < 10 {
        assert!(t.elapsed() < LOAD, "{name} never opened");
        let (f, card) = stepped(h, &|| {});
        let stall = f.total > STALL;
        run.frames.push(f);
        run.card.push(card);
        if stall {
            run.stalled = true;
            return;
        }
        if h.state().opened().ws.model.shown() == [name] {
            after += 1;
        }
        std::thread::sleep(Duration::from_millis(1));
    }
}

#[test]
#[ignore = "a bar for hardware adapters: run with --ignored where it is recorded"]
fn s16_one_assembly_after_another_and_back() {
    if !hardware() {
        return;
    }
    let p = Project::named("frame-bar-opens");
    let summary = generate_into(&p);
    let mut h = window(&p);
    until(&mut h, "4,500 occurrences drawn", |a| listed(a, &summary));
    let ws = |h: &mut Harness<'static, App>, f: &dyn Fn(&mut Workspace)| {
        f(&mut h.state_mut().opened_mut().ws)
    };
    // The root places one module, which places everything: both 4,500.
    let root = h.state().opened().ws.model.shown()[0].to_owned();
    let module = {
        let f = &h.state().opened().ws.model.parts[&root].features;
        let placed = f.iter().find_map(|f| f.instance.as_ref());
        placed.expect("the root's module").part.clone()
    };
    ws(&mut h, &|ws| ws.load_part(&module));
    until(&mut h, "the module loaded", |a| {
        (a.opened().ws.part(&module)).is_some_and(|m| m.occurrences.len() == 4500)
    });
    // Each opened once before the clock starts: their meshes are held.
    for part in [&module, &root] {
        ws(&mut h, &|ws| ws.open_part(Some(part.clone()), None));
        until(&mut h, part, |a| a.opened().ws.model.shown() == [part]);
    }
    let mut run = Run::default();
    for _ in 0..10 {
        ws(&mut h, &|ws| ws.open_part(Some(module.clone()), None));
        opening(&mut h, &mut run, &module);
        ws(&mut h, &|ws| ws.open_part(Some(root.clone()), None));
        opening(&mut h, &mut run, &root);
        ws(&mut h, &|ws| ws.go_back());
        opening(&mut h, &mut run, &module);
    }
    report("16. one 4,500 opened after another, and Back", &run);
    let (median, _, worst) = stats(outside_viewport(&run));
    eprintln!("   outside the viewport: median {median:.2} ms, worst {worst:.2} ms");
    assert!(
        !run.stalled && median <= bar(6.0) && worst <= bar(16.0),
        "opening, outside the viewport: median {median:.2} ms (bar {}), worst {worst:.2} ms (bar {})",
        bar(6.0),
        bar(16.0)
    );
}
