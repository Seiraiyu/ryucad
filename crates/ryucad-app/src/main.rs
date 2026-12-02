//! `ryucad-app [DIR]`: the desktop app, on the project in `DIR` or on its
//! start window. `--help` says so, `--version` (or `-V`) prints the build in
//! the CLI's envelope; `--smoke [DIR]` loads the project and draws one frame
//! offscreen, for release checks. Anything else is a usage error, never a
//! folder.

// A release build on Windows opens no console window.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

use ryucad_app::core::link::find_ryucad;
use ryucad_app::ui::app::App;
use ryucad_app::ui::platform;
use std::path::PathBuf;
use std::process::ExitCode;

/// The system's allocator, which writes to the trace when an allocation
/// fails, before Rust's runtime aborts (#799).
#[global_allocator]
static ALLOC: ryucad_app::ui::exits::TracedAlloc = ryucad_app::ui::exits::TracedAlloc;

/// Windows runs an executable's TLS callbacks as the process detaches
/// (`ExitProcess`, which `std::process::exit` calls), after every other
/// thread has gone: the trace says so if `main` didn't end it (#799).
#[cfg(windows)]
#[used]
#[unsafe(link_section = ".CRT$XLY")]
static ON_DETACH: unsafe extern "system" fn(*mut std::ffi::c_void, u32, *mut std::ffi::c_void) =
    on_detach;

#[cfg(windows)]
unsafe extern "system" fn on_detach(
    _: *mut std::ffi::c_void,
    reason: u32,
    _: *mut std::ffi::c_void,
) {
    // DLL_PROCESS_DETACH.
    if reason == 0 {
        ryucad_app::ui::exits::win::detaching();
    }
}

const USAGE: &str = "Usage: ryucad-app [DIR]

Opens the ryucad project in or above DIR, or the start window without one.

Options:
  --version      Print the build, as JSON
  --smoke [DIR]  Load the project and draw one frame offscreen (release checks)
  -h, --help     Print this help";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "--version" || a == "-V") {
        // The CLI's envelope, as `ryucad version` prints it.
        let v = serde_json::json!({
            "ok": true,
            "result": ryucad::proto::VersionInfo::current(),
            "warnings": [],
        });
        println!("{v}");
        return ExitCode::SUCCESS;
    }
    // How the app started and ended, in the runtime folder (#799).
    platform::begin_trace(&args.join(" "));
    #[cfg(debug_assertions)]
    if let Some(how) = std::env::var_os("RYUCAD_APP_FAIL") {
        platform::crash_reports();
        ryucad_app::ui::exits::fail_for_tests(&how.to_string_lossy());
    }
    if args.first().is_some_and(|a| a == "--smoke") {
        let dir = args
            .get(1)
            .map_or_else(|| PathBuf::from("."), PathBuf::from);
        let (doc, code) = match ryucad_app::ui::smoke::run(&dir) {
            Ok(r) => (
                serde_json::json!({"ok": true, "result": r}),
                ExitCode::SUCCESS,
            ),
            Err(e) => (
                serde_json::json!({"ok": false, "error": e}),
                ExitCode::FAILURE,
            ),
        };
        platform::trace(&format!(
            "exited: {}",
            doc["error"]["code"].as_str().unwrap_or("ok")
        ));
        println!("{doc}");
        return code;
    }
    if args.iter().any(|a| a == "--help" || a == "-h") {
        println!("{USAGE}");
        platform::trace("exited: help");
        return ExitCode::SUCCESS;
    }
    // A flag it doesn't know, or more than one folder, is a mistake, not
    // a folder to open.
    if args.len() > 1 || args.first().is_some_and(|a| a.starts_with('-')) {
        eprintln!(
            "ryucad-app: unexpected argument '{}'\n\n{USAGE}",
            args.join(" ")
        );
        platform::trace("exited: usage");
        return ExitCode::from(2);
    }
    // Before winit opens the display, and before any thread starts.
    #[cfg(all(unix, not(target_os = "macos")))]
    if let Some(m) = platform::x_modifiers(std::env::var_os("RYUCAD_XIM").is_some()) {
        // SAFETY: nothing else runs yet to read the environment.
        unsafe { std::env::set_var("XMODIFIERS", m) };
    }
    platform::crash_reports();
    // A project to open; the start window without one.
    let dir = args.first().map(PathBuf::from);
    let daemon = match find_ryucad() {
        Ok(d) => d,
        Err(e) => {
            platform::trace(&format!("exited: {}", e.message));
            platform::fatal("ryucad can't start", &e.message);
            return ExitCode::FAILURE;
        }
    };
    // On native Wayland the desktop's Large Text reaches the window only
    // if it applies it itself, as XWayland's DPI does for it (#1026).
    #[cfg(target_os = "linux")]
    if let Some(f) = platform::wayland_text_scale() {
        ryucad_app::ui::app::set_desktop_text_scale(f);
    }
    // The size the last window was left at (`app.window`), else 1280×800.
    let saved = ryucad_app::ui::app::saved_geometry();
    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_title("ryucad")
            .with_inner_size(saved.map_or([1280.0, 800.0], |g| g.size))
            .with_maximized(saved.is_some_and(|g| g.maximized)),
        renderer: eframe::Renderer::Wgpu,
        wgpu_options: platform::wgpu_options(),
        // eframe's loop returns here when it ends, never calling
        // `process::exit` itself: every end gets its trace line (#799).
        run_and_return: true,
        ..Default::default()
    };
    // On macOS, Open With and a folder dropped on the Dock icon (#1022).
    ryucad_app::ui::opened::listen();
    // `alive: …` in the trace while the window runs (#799).
    ryucad_app::ui::exits::heartbeat();
    // The window may open a SpaceMouse; tests and `--smoke` never do (#1307).
    ryucad_app::ui::spacemouse::allow_hardware();
    let run = eframe::run_native(
        "ryucad",
        options,
        Box::new(move |cc| {
            if let Some(gpu) = &cc.wgpu_render_state {
                ryucad_app::ui::exits::watch_device(&gpu.device);
            }
            Ok(Box::new(App::open(&cc.egui_ctx, dir.as_deref(), &daemon)))
        }),
    );
    match run {
        Ok(()) => {
            platform::trace("exited: the window closed");
            ExitCode::SUCCESS
        }
        Err(e) => {
            platform::trace(&format!("exited: {e}"));
            // No display, or no adapter: each said once (#740).
            let (title, message) = platform::cant_run(&e.to_string());
            platform::fatal(title, &message);
            ExitCode::FAILURE
        }
    }
}
