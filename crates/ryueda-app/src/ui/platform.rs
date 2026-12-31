//! What the window says when it can't run: on stderr, and in a dialog
//! when there is a display to show one.

use std::sync::OnceLock;
use std::time::{Duration, Instant};

/// What `--smoke` and the tests say when no adapter draws.
pub const NO_ADAPTER: &str = "No graphics adapter: ryueda-app needs Vulkan, Metal or DirectX 12 (or a software one such as lavapipe); `ryueda render` draws sheets without it";

/// Advice for eframe's error.
pub fn cant_run(error: &str) -> String {
    let lower = error.to_lowercase();
    if lower.contains("adapter") || lower.contains("wgpu") {
        format!("{NO_ADAPTER} ({error})")
    } else if lower.contains("display") || lower.contains("wayland") || lower.contains("x11") {
        format!(
            "No display to open a window on; `ryueda render` draws sheets without one ({error})"
        )
    } else {
        error.to_owned()
    }
}

/// Says `message` on stderr, and in a message box: a window started
/// from a desktop entry has no terminal to say it on. `RYUEDA_NO_DIALOG`
/// keeps to stderr (scripts, CI), and so does `ryueda open` while it
/// still watches the window it started: it says the reason itself, and a
/// dialog would keep this process from exiting (#1904).
pub fn fatal(title: &str, message: &str) {
    eprintln!("ryueda-app: {message}");
    if dialog(
        std::env::var_os("RYUEDA_NO_DIALOG").is_some(),
        std::env::var_os(ryueda::client::OPENED_BY_VAR).is_some(),
        started().elapsed(),
    ) {
        let _ = rfd::MessageDialog::new()
            .set_title(title)
            .set_description(message)
            .set_level(rfd::MessageLevel::Error)
            .show();
    }
}

/// When this process started, as far as it knows: `main` calls it first.
pub fn started() -> Instant {
    static AT: OnceLock<Instant> = OnceLock::new();
    *AT.get_or_init(Instant::now)
}

/// Whether [`fatal`] shows a dialog: never when told `quiet`, nor within
/// a second and a half of being `opened` by `ryueda open`, which watches
/// for two.
fn dialog(quiet: bool, opened: bool, age: Duration) -> bool {
    !quiet && !(opened && age < Duration::from_millis(1500))
}

/// The URLs a frame asked to open (a datasheet link), taken out of its
/// output so egui-winit, built without its `links` feature, doesn't
/// refuse them (#1967); every other command stays.
pub fn take_urls(commands: &mut Vec<eframe::egui::OutputCommand>) -> Vec<String> {
    let mut urls = Vec::new();
    commands.retain(|c| match c {
        eframe::egui::OutputCommand::OpenUrl(u) => {
            urls.push(u.url.clone());
            false
        }
        _ => true,
    });
    urls
}

/// Opens `url` in the browser, not waiting for it, as `ryueda libcomp
/// datasheet --open` does (`ryueda::browse`: http and https URLs only,
/// never through a shell). A refusal or failure is said on stderr.
pub fn open_url(url: &str) {
    if let Err(e) = ryueda::browse::open(url) {
        eprintln!("ryueda-app: not opening {url:?}: {e}");
    }
}

#[cfg(test)]
mod url_tests {
    use super::*;

    #[test]
    fn no_dialog_while_open_waits() {
        let (young, old) = (Duration::from_millis(1499), Duration::from_millis(1500));
        assert!(!dialog(false, true, young), "open still listens");
        assert!(dialog(false, true, old));
        assert!(dialog(false, false, young), "a desktop entry's start");
        assert!(!dialog(true, false, old) && !dialog(true, true, old));
    }

    #[test]
    fn urls_are_taken_and_other_commands_kept() {
        let mut c = vec![
            eframe::egui::OutputCommand::CopyText("x".into()),
            eframe::egui::OutputCommand::OpenUrl(eframe::egui::OpenUrl::new_tab(
                "https://e.com/a.pdf",
            )),
        ];
        assert_eq!(take_urls(&mut c), ["https://e.com/a.pdf"]);
        assert!(matches!(
            c.as_slice(),
            [eframe::egui::OutputCommand::CopyText(_)]
        ));
    }
}
