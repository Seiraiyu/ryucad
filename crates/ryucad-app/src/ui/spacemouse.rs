//! Reading a 3Dconnexion SpaceMouse (#1276, design 1087) on a thread of
//! its own: spacenavd's UNIX socket on Linux (protocol 0, plain Rust, no
//! libspnav), raw HID through `hidapi` on Windows and macOS. Its events
//! reach the window through a channel and wake it; nothing here moves a
//! camera (`core::spacemouse` and `Nav::device` do). A device that can't
//! be opened, a socket that refuses or a report that doesn't decode never
//! fails the window: the status says why, and motion stops.

use crate::core::link::Wake;
use crate::core::spacemouse::Event;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// How often a backend looks again for a device it hasn't found.
pub const RETRY: Duration = Duration::from_secs(2);

/// Whether this process may open real devices (#1307). Only the window
/// `main` runs says so: tests and offscreen frames build the app too, and
/// on a headless macOS runner hidapi's start over IOKit trapped a test
/// process (SIGTRAP). Off by default, so nothing opens a device unless
/// asked.
static HARDWARE: AtomicBool = AtomicBool::new(false);

/// Lets [`Devices::start`] open real devices: the window's `main` only.
pub fn allow_hardware() {
    HARDWARE.store(true, Ordering::Relaxed);
}

/// Why a backend that wasn't allowed to start reads nothing.
pub const NOT_STARTED: &str = "not started (tests and offscreen frames open no devices)";

/// What the backend has found, for About and the status note.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Status {
    /// `input.spacemouse` is off.
    #[default]
    Off,
    /// Looking, and why nothing is found yet.
    Searching { backend: &'static str, why: String },
    /// Reading the named device.
    Found { backend: &'static str, name: String },
    /// A device is there but can't be read (3DxWare holding it).
    Unreadable {
        backend: &'static str,
        name: String,
        why: String,
    },
}

impl Status {
    /// About's line.
    pub fn text(&self) -> String {
        match self {
            Status::Off => "off (input.spacemouse)".into(),
            Status::Searching { backend, why } => format!("none found ({backend}: {why})"),
            Status::Found { backend, name } => format!("{name} ({backend})"),
            Status::Unreadable { backend, name, why } => {
                format!("{name} can't be read ({backend}: {why})")
            }
        }
    }
}

/// The running backend: its events, its status, and a flag that stops it
/// when these are dropped.
pub struct Devices {
    rx: Receiver<Event>,
    status: Arc<Mutex<Status>>,
    stop: Arc<AtomicBool>,
}

impl Devices {
    /// Starts the platform's backend; `wake` repaints the window when an
    /// event arrives.
    pub fn start(wake: Wake) -> Devices {
        let (tx, rx) = channel();
        if !HARDWARE.load(Ordering::Relaxed) {
            let status = Status::Searching {
                backend: BACKEND,
                why: NOT_STARTED.into(),
            };
            return Devices {
                rx,
                status: Arc::new(Mutex::new(status)),
                stop: Arc::new(AtomicBool::new(false)),
            };
        }
        let status = Arc::new(Mutex::new(Status::Searching {
            backend: BACKEND,
            why: "starting".into(),
        }));
        let stop = Arc::new(AtomicBool::new(false));
        let (s, k) = (status.clone(), stop.clone());
        let _ = std::thread::Builder::new()
            .name("spacemouse".into())
            .spawn(move || backend(&tx, &s, &k, &*wake));
        Devices { rx, status, stop }
    }

    /// Devices fed by hand (tests), and what feeds them.
    pub fn fake() -> (Devices, Sender<Event>) {
        let (tx, rx) = channel();
        let status = Status::Found {
            backend: "fake",
            name: "Test SpaceMouse".into(),
        };
        let d = Devices {
            rx,
            status: Arc::new(Mutex::new(status)),
            stop: Arc::new(AtomicBool::new(false)),
        };
        (d, tx)
    }

    /// The events that arrived since last asked.
    pub fn take(&self) -> Vec<Event> {
        self.rx.try_iter().collect()
    }

    pub fn status(&self) -> Status {
        self.status.lock().map(|s| s.clone()).unwrap_or_default()
    }
}

impl Drop for Devices {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

fn set(status: &Mutex<Status>, s: Status) {
    if let Ok(mut g) = status.lock() {
        *g = s;
    }
}

#[cfg(all(unix, not(target_os = "macos")))]
const BACKEND: &str = "spacenavd";
#[cfg(any(windows, target_os = "macos"))]
const BACKEND: &str = "HID";
#[cfg(not(any(unix, windows)))]
const BACKEND: &str = "none";

#[cfg(all(unix, not(target_os = "macos")))]
fn backend(
    tx: &Sender<Event>,
    status: &Mutex<Status>,
    stop: &AtomicBool,
    wake: &(dyn Fn() + Send + Sync),
) {
    spnav::run(&spnav::paths(), tx, status, stop, wake);
}

#[cfg(any(windows, target_os = "macos"))]
fn backend(
    tx: &Sender<Event>,
    status: &Mutex<Status>,
    stop: &AtomicBool,
    wake: &(dyn Fn() + Send + Sync),
) {
    hid::run(tx, status, stop, wake);
}

#[cfg(not(any(unix, windows)))]
fn backend(
    _: &Sender<Event>,
    status: &Mutex<Status>,
    _: &AtomicBool,
    _: &(dyn Fn() + Send + Sync),
) {
    set(
        status,
        Status::Searching {
            backend: BACKEND,
            why: "no backend on this platform".into(),
        },
    );
}

/// spacenavd (Linux and the BSDs; built on every Unix so its test runs on
/// macOS too).
#[cfg(unix)]
pub mod spnav {
    use super::*;
    use std::io::Read;
    use std::os::unix::net::UnixStream;
    use std::path::PathBuf;

    const B: &str = "spacenavd";

    /// Where spacenavd listens: `$XDG_RUNTIME_DIR/spnav.sock`, then
    /// `/var/run/spnav.sock`.
    pub fn paths() -> Vec<PathBuf> {
        let mut out = Vec::new();
        if let Some(d) = std::env::var_os("XDG_RUNTIME_DIR").filter(|d| !d.is_empty()) {
            out.push(PathBuf::from(d).join("spnav.sock"));
        }
        out.push(PathBuf::from("/var/run/spnav.sock"));
        out
    }

    /// Reads the first of `paths` that answers until it closes, then looks
    /// again every [`RETRY`], until `stop`.
    pub fn run(
        paths: &[PathBuf],
        tx: &Sender<Event>,
        status: &Mutex<Status>,
        stop: &AtomicBool,
        wake: &(dyn Fn() + Send + Sync),
    ) {
        while !stop.load(Ordering::Relaxed) {
            let Some(mut s) = paths.iter().find_map(|p| UnixStream::connect(p).ok()) else {
                let tried: Vec<String> = paths.iter().map(|p| p.display().to_string()).collect();
                let why = format!("no socket at {}", tried.join(" or "));
                set(status, Status::Searching { backend: B, why });
                std::thread::sleep(RETRY);
                continue;
            };
            set(
                status,
                Status::Found {
                    backend: B,
                    name: "a device".into(),
                },
            );
            // Waking now and then to see `stop`.
            let _ = s.set_read_timeout(Some(Duration::from_millis(500)));
            let (mut buf, mut got) = ([0u8; 32], 0);
            loop {
                if stop.load(Ordering::Relaxed) {
                    return;
                }
                match s.read(&mut buf[got..]) {
                    Ok(0) => break,
                    Ok(n) => {
                        got += n;
                        if got < buf.len() {
                            continue;
                        }
                        got = 0;
                        let e: [i32; 8] = std::array::from_fn(|k| {
                            i32::from_ne_bytes(buf[4 * k..4 * k + 4].try_into().expect("4 bytes"))
                        });
                        if let Some(ev) = crate::core::spacemouse::spnav(e) {
                            if tx.send(ev).is_err() {
                                return;
                            }
                            wake();
                        }
                    }
                    Err(e)
                        if matches!(
                            e.kind(),
                            std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                        ) => {}
                    Err(_) => break,
                }
            }
            // Motion stops with the socket.
            if tx.send(Event::Motion(Default::default())).is_err() {
                return;
            }
            wake();
        }
    }
}

/// Raw HID through hidapi (Windows and macOS).
#[cfg(any(windows, target_os = "macos"))]
pub mod hid {
    use super::*;

    const B: &str = "HID";
    /// 3Dconnexion's vendor IDs: Logitech's for the older models, its own
    /// since.
    pub const VENDORS: [u16; 2] = [0x046d, 0x256f];
    /// HID's Generic Desktop page and its Multi-axis Controller usage.
    const PAGE: u16 = 0x01;
    const MULTI_AXIS: u16 = 0x08;

    /// Finds a device every [`RETRY`] until one opens, reads it until it
    /// fails, and looks again, until `stop`.
    pub fn run(
        tx: &Sender<Event>,
        status: &Mutex<Status>,
        stop: &AtomicBool,
        wake: &(dyn Fn() + Send + Sync),
    ) {
        let mut api = match hidapi::HidApi::new() {
            Ok(a) => a,
            Err(e) => {
                set(
                    status,
                    Status::Searching {
                        backend: B,
                        why: e.to_string(),
                    },
                );
                return;
            }
        };
        while !stop.load(Ordering::Relaxed) {
            let _ = api.refresh_devices();
            let found = api
                .device_list()
                .find(|d| {
                    VENDORS.contains(&d.vendor_id())
                        && d.usage_page() == PAGE
                        && d.usage() == MULTI_AXIS
                })
                .map(|d| {
                    (
                        d.path().to_owned(),
                        d.product_string().unwrap_or("SpaceMouse").to_owned(),
                    )
                });
            let Some((path, name)) = found else {
                set(
                    status,
                    Status::Searching {
                        backend: B,
                        why: "no 3Dconnexion device".into(),
                    },
                );
                std::thread::sleep(RETRY);
                continue;
            };
            let dev = match api.open_path(&path) {
                Ok(d) => d,
                Err(e) => {
                    set(
                        status,
                        Status::Unreadable {
                            backend: B,
                            name,
                            why: e.to_string(),
                        },
                    );
                    std::thread::sleep(RETRY);
                    continue;
                }
            };
            set(
                status,
                Status::Found {
                    backend: B,
                    name: name.clone(),
                },
            );
            let mut decoder = crate::core::spacemouse::Hid::default();
            let mut buf = [0u8; 64];
            loop {
                if stop.load(Ordering::Relaxed) {
                    return;
                }
                match dev.read_timeout(&mut buf, 500) {
                    Ok(0) => {}
                    Ok(n) => {
                        for ev in decoder.report(&buf[..n]) {
                            if tx.send(ev).is_err() {
                                return;
                            }
                        }
                        wake();
                    }
                    Err(e) => {
                        set(
                            status,
                            Status::Unreadable {
                                backend: B,
                                name: name.clone(),
                                why: e.to_string(),
                            },
                        );
                        break;
                    }
                }
            }
            // Motion stops with the device.
            if tx.send(Event::Motion(Default::default())).is_err() {
                return;
            }
            wake();
            std::thread::sleep(RETRY);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A fake spacenavd: what it writes reaches the window, and its
    /// absence is said, then looked for again.
    #[cfg(unix)]
    #[test]
    fn spacenavd_s_events_reach_the_window_and_its_absence_is_said() {
        use std::io::Write;
        use std::sync::atomic::AtomicUsize;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("spnav.sock");
        let (tx, rx) = channel();
        let status = Arc::new(Mutex::new(Status::Off));
        let stop = Arc::new(AtomicBool::new(false));
        let woken = Arc::new(AtomicUsize::new(0));
        let run = {
            let (p, s, k, w) = (
                vec![path.clone()],
                status.clone(),
                stop.clone(),
                woken.clone(),
            );
            std::thread::spawn(move || {
                spnav::run(&p, &tx, &s, &k, &move || {
                    w.fetch_add(1, Ordering::Relaxed);
                })
            })
        };
        let until = |f: &dyn Fn() -> bool| {
            let t = std::time::Instant::now();
            while !f() {
                assert!(t.elapsed() < Duration::from_secs(10), "timed out");
                std::thread::sleep(Duration::from_millis(10));
            }
        };
        let now = || status.lock().unwrap().clone();
        // Nothing listening: it says so, naming where it looked.
        until(&|| matches!(now(), Status::Searching { .. }));
        assert!(now().text().contains("spnav.sock"), "{}", now().text());
        // A motion, then a press, as protocol 0 writes them.
        let listener = std::os::unix::net::UnixListener::bind(&path).unwrap();
        let (mut conn, _) = listener.accept().unwrap();
        let ev = |v: [i32; 8]| v.iter().flat_map(|x| x.to_ne_bytes()).collect::<Vec<u8>>();
        conn.write_all(&ev([0, 10, 20, 30, 0, 0, 0, 16])).unwrap();
        conn.write_all(&ev([1, 3, 0, 0, 0, 0, 0, 0])).unwrap();
        let got: Vec<Event> = rx.iter().take(2).collect();
        assert_eq!(
            got,
            [
                Event::Motion(crate::core::spacemouse::Motion {
                    t: [10.0, 20.0, -30.0],
                    r: [0.0; 3]
                }),
                Event::Button {
                    n: 3,
                    pressed: true
                },
            ]
        );
        assert!(matches!(
            now(),
            Status::Found {
                backend: "spacenavd",
                ..
            }
        ));
        until(&|| woken.load(Ordering::Relaxed) >= 2);
        // Gone: motion stops, and it looks again.
        drop(conn);
        drop(listener);
        std::fs::remove_file(&path).unwrap();
        assert_eq!(
            rx.recv_timeout(Duration::from_secs(5)).unwrap(),
            Event::Motion(Default::default())
        );
        until(&|| matches!(now(), Status::Searching { .. }));
        stop.store(true, Ordering::Relaxed);
        run.join().unwrap();
    }

    /// Nothing here allows hardware, as no test or offscreen frame does:
    /// the backend isn't started, and says so (#1307).
    #[test]
    fn devices_stay_closed_unless_the_window_allows_them() {
        let woken = Arc::new(AtomicBool::new(false));
        let w = woken.clone();
        let d = Devices::start(Arc::new(move || w.store(true, Ordering::Relaxed)));
        assert_eq!(
            d.status(),
            Status::Searching {
                backend: BACKEND,
                why: NOT_STARTED.into()
            }
        );
        std::thread::sleep(Duration::from_millis(50));
        assert_eq!(
            d.status().text(),
            format!("none found ({BACKEND}: {NOT_STARTED})")
        );
        assert!(d.take().is_empty());
        assert!(!woken.load(Ordering::Relaxed));
    }

    #[test]
    fn devices_fed_by_hand_say_what_they_are() {
        let (d, tx) = Devices::fake();
        tx.send(Event::Button {
            n: 1,
            pressed: true,
        })
        .unwrap();
        assert_eq!(
            d.take(),
            [Event::Button {
                n: 1,
                pressed: true
            }]
        );
        assert!(d.take().is_empty());
        assert_eq!(d.status().text(), "Test SpaceMouse (fake)");
        assert_eq!(Status::Off.text(), "off (input.spacemouse)");
    }
}
