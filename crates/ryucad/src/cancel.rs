//! The CLI's side of long requests: the token it sends, `--progress` as
//! text on stderr, and Ctrl+C. The first Ctrl+C cancels the request (a
//! `request.cancel` on a connection of its own, or the job's flag in
//! process) and waits up to [`CANCEL_WAIT`] for its answer; the second
//! exits at once.

pub use ryu_session::interrupt::{
    CANCEL_WAIT, Cancel, INTERRUPTED, in_daemon, in_process, install, local_flag, writing,
};
use ryu_session::job::Ask;
use serde_json::{Value, json};
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// How often `--progress` prints a line.
pub const PRINT_EVERY: Duration = Duration::from_secs(1);

/// A token for one CLI request: its process and the time, unique enough
/// among one participant's requests.
pub fn token() -> String {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.subsec_nanos());
    format!("cli-{}-{nanos:08x}", std::process::id())
}

/// What the CLI asks of a long request: always a token, and progress
/// with `--progress`.
pub fn ask(progress: bool) -> Ask {
    Ask {
        progress,
        token: Some(token()),
    }
}

/// One line of `--progress` text for a `progress` notification's params:
/// `rebuild: 12/40 features (p/fillet1)`.
pub fn text(method: &str, p: &Value) -> String {
    let item = p["item"].as_str().unwrap_or_default();
    let item = if item.is_empty() {
        String::new()
    } else {
        format!(" ({item})")
    };
    format!(
        "{method}: {}/{} {}{item}",
        p["done"],
        p["total"],
        p["unit"].as_str().unwrap_or_default()
    )
}

/// Prints progress to stderr at most once a [`PRINT_EVERY`], and the end
/// always.
pub struct Printer {
    method: String,
    last: Mutex<Option<Instant>>,
}

impl Printer {
    pub fn new(method: &str) -> Printer {
        Printer {
            method: method.to_owned(),
            last: Mutex::new(None),
        }
    }

    /// The line to print for `p` now, if one is due.
    pub fn due(&self, p: &Value, now: Instant) -> Option<String> {
        let mut last = self.last.lock().unwrap_or_else(|e| e.into_inner());
        let end = p["end"] == json!(true);
        if !end && last.is_some_and(|t| now.duration_since(t) < PRINT_EVERY) {
            return None;
        }
        *last = Some(now);
        Some(text(&self.method, p))
    }

    pub fn print(&self, p: &Value) {
        if let Some(line) = self.due(p, Instant::now()) {
            eprintln!("{line}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn progress_reads_as_one_line() {
        let p = json!({"done": 12, "total": 40, "unit": "features", "item": "p/fillet1"});
        assert_eq!(text("rebuild", &p), "rebuild: 12/40 features (p/fillet1)");
        let p = json!({"done": 0, "total": 3, "unit": "pairs", "item": ""});
        assert_eq!(text("interference", &p), "interference: 0/3 pairs");
    }

    #[test]
    fn progress_prints_once_a_second_and_the_end_always() {
        let printer = Printer::new("check");
        let t0 = Instant::now();
        let p = json!({"done": 1, "total": 9, "unit": "parts", "item": "a"});
        assert!(printer.due(&p, t0).is_some());
        assert!(printer.due(&p, t0 + Duration::from_millis(400)).is_none());
        assert!(printer.due(&p, t0 + Duration::from_millis(1000)).is_some());
        let end = json!({"done": 9, "total": 9, "unit": "parts", "item": "i", "end": true});
        assert!(
            printer
                .due(&end, t0 + Duration::from_millis(1100))
                .is_some()
        );
    }

    #[test]
    fn tokens_fit_the_protocol() {
        let t = token();
        assert!(t.starts_with("cli-") && t.len() <= ryu_session::job::TOKEN_MAX);
    }
}
