//! Quitting on a Mac (#2628): Cmd+Q, the menu's Quit and the Dock's send
//! `terminate:`, which asks no window to close. The real window, on the
//! main thread of a process of its own (so no test harness), quit while
//! another process has the catalogue's lock: it waits for its edit.

#[cfg(target_os = "macos")]
mod common;

#[cfg(not(target_os = "macos"))]
fn main() {}

#[cfg(target_os = "macos")]
fn main() {
    if let Ok(given) = std::env::var(mac::CHILD) {
        return mac::window(&given);
    }
    let mut failed = false;
    for (name, way) in [
        ("keys", "keys"),
        ("dock", "dock"),
        ("dock-minimized", "hidden"),
    ] {
        let said = mac::quits(name, way);
        println!("quit by {name}: {said:?}");
        failed |= said != (true, true, true);
    }
    assert!(!failed, "(waited, closed by itself, saved)");
}

#[cfg(target_os = "macos")]
mod mac {
    use crate::common::{agent, catalogue, cli, daemon, shared};
    use eframe::egui;
    use objc2::rc::Retained;
    use objc2::runtime::AnyObject;
    use objc2::{class, msg_send};
    use objc2_foundation::{NSPoint, NSString};
    use ryuplm_app::ui::app::App;
    use serde_json::json;
    use std::io::BufRead;
    use std::path::Path;
    use std::process::{Command, Stdio};
    use std::time::{Duration, Instant};

    pub const CHILD: &str = "RYUPLM_TEST_QUIT";

    /// The window, which undoes the last change once it can.
    struct Undoes {
        app: App,
        way: String,
        undone: Option<Instant>,
        ready: bool,
    }

    impl Undoes {
        fn drive(&mut self, ctx: &egui::Context) {
            if self.ready {
                return;
            }
            ctx.request_repaint_after(Duration::from_millis(20));
            let Some(at) = self.undone else {
                let can = self
                    .app
                    .opened()
                    .and_then(|w| w.activity.value.as_ref())
                    .is_some_and(|e| e.iter().any(|e| e.undo));
                if can {
                    self.app.opened_mut().unwrap().undo();
                    self.undone = Some(Instant::now());
                    if self.way == "hidden" {
                        ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true));
                    }
                }
                return;
            };
            // Long enough for the daemon to have it, and for the window
            // to be in the Dock.
            if at.elapsed() < Duration::from_secs(2) {
                return;
            }
            let hidden = ctx.input(|i| i.viewport().visible()) == Some(false);
            assert_eq!(hidden, self.way == "hidden");
            self.ready = true;
            if self.way == "keys" {
                command_q();
            }
            println!("\nready");
        }
    }

    impl eframe::App for Undoes {
        fn logic(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
            self.app.logic(ctx, frame);
            self.drive(ctx);
        }
        fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
            self.app.ui(ui, frame);
        }
        fn on_exit(&mut self) {
            self.app.on_exit();
        }
    }

    /// Cmd+Q pressed in this app, as the keyboard's events come.
    fn command_q() {
        let q = NSString::from_str("q");
        // SAFETY: on the main thread, with AppKit's documented signatures;
        // the window is open, and the queue keeps the event.
        unsafe {
            let app: Retained<AnyObject> = msg_send![class!(NSApplication), sharedApplication];
            let window: Option<Retained<AnyObject>> = msg_send![&*app, mainWindow];
            let number: isize = window.map_or(0, |w| msg_send![&*w, windowNumber]);
            let event: Retained<AnyObject> = msg_send![
                class!(NSEvent),
                keyEventWithType: 10usize,
                location: NSPoint::new(0.0, 0.0),
                modifierFlags: 1usize << 20,
                timestamp: 0.0f64,
                windowNumber: number,
                context: None::<&AnyObject>,
                characters: &*q,
                charactersIgnoringModifiers: &*q,
                isARepeat: false,
                keyCode: 12u16,
            ];
            let _: () = msg_send![&*app, postEvent: &*event, atStart: false];
        }
    }

    pub fn window(given: &str) {
        let [root, run, way] = given.split('\n').collect::<Vec<_>>()[..] else {
            panic!("{given}");
        };
        shared();
        // SAFETY: before any thread of this process's own reads it.
        unsafe { std::env::set_var("RYUPLM_RUNTIME_DIR", run) };
        let (root, way) = (Path::new(root).to_owned(), way.to_owned());
        let options = eframe::NativeOptions {
            renderer: eframe::Renderer::Wgpu,
            ..Default::default()
        };
        eframe::run_native(
            "ryuplm",
            options,
            Box::new(move |cc| {
                let mut app = App::open(&cc.egui_ctx, &root, daemon());
                ryu_app::shell::open(&ryuplm_app::ui::tiles::SPEC, &mut app.tree, "activity");
                Ok(Box::new(Undoes {
                    app,
                    way,
                    undone: None,
                    ready: false,
                }))
            }),
        )
        .unwrap();
    }

    /// Whether the window waited, closed by itself once the lock was free,
    /// and its undo was made.
    pub fn quits(name: &str, way: &str) -> (bool, bool, bool) {
        shared();
        let root = ryuplm_app::core::link::find_root(&catalogue(name, 30)).unwrap();
        let rows = cli(&root, &["item", "list"]);
        let id = rows["items"][0]["id"].as_str().unwrap().to_owned();
        let named = || cli(&root, &["item", "show", &id])["item"]["name"].clone();
        let was = named();
        agent(&root, "item.edit", json!({"item": id, "name": "Changed"}));
        assert_eq!(named(), "Changed");
        let held = ryu_session::lock::try_take::<ryuplm::Plm>(&root, "import.run").unwrap();
        let held = held.expect("nobody else has it");
        let run = std::env::var("RYUPLM_RUNTIME_DIR").unwrap();
        let mut child = Command::new(std::env::current_exe().unwrap())
            .env(CHILD, format!("{}\n{run}\n{way}", root.display()))
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut lines = std::io::BufReader::new(child.stdout.take().unwrap()).lines();
        let ready = lines.any(|l| l.unwrap() == "ready");
        assert!(ready, "the window never had its undo");
        if way != "keys" {
            // What the Dock's Quit sends.
            let js = format!(
                "ObjC.import('AppKit'); \
                 $.NSRunningApplication.runningApplicationWithProcessIdentifier({}).terminate",
                child.id()
            );
            let out = Command::new("osascript")
                .args(["-l", "JavaScript", "-e", &js])
                .output()
                .unwrap();
            println!("{}", String::from_utf8_lossy(&out.stdout));
            assert!(out.status.success(), "{out:?}");
        }
        // Past the message, which comes after 2 s.
        std::thread::sleep(Duration::from_secs(4));
        let waited = child.try_wait().unwrap().is_none();
        drop(held);
        let end = Instant::now() + Duration::from_secs(20);
        let mut closed = false;
        while !closed && Instant::now() < end {
            closed = child.try_wait().unwrap().is_some_and(|s| s.success());
            std::thread::sleep(Duration::from_millis(50));
        }
        let _ = child.kill();
        let _ = child.wait();
        std::thread::sleep(Duration::from_secs(1));
        (waited, closed, named() == was)
    }
}
