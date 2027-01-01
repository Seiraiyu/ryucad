//! `ryueda-app [DIR] [--document BOARD/DOCUMENT]`: ryueda's window on the
//! project in or above DIR, and on one of its boards' documents.
//! `--version` prints the build in the CLI's envelope; `--smoke [DIR]`
//! draws one frame offscreen, for release checks.

#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

use ryueda_app::core::link::find_ryueda;
use ryueda_app::ui::app::App;
use ryueda_app::ui::platform;
use std::path::PathBuf;
use std::process::ExitCode;

const USAGE: &str = "Usage: ryueda-app [DIR] [--document BOARD/DOCUMENT]

Opens the ryueda project in or above DIR (this folder by default).

Options:
  --document BOARD/DOCUMENT
                 Show this board document first
  --version      Print the build, as JSON
  --smoke [DIR]  Load the project and draw one frame offscreen (release checks)
  -h, --help     Print this help";

/// The folder and the board document (board, document) `args` name; the
/// arguments back when they aren't understood.
fn opened(args: &[String]) -> Result<(PathBuf, Option<(String, String)>), String> {
    let (mut dir, mut document) = (None, None);
    let mut rest = args.iter();
    while let Some(a) = rest.next() {
        if a == "--document" && document.is_none() {
            let named = rest.next().and_then(|d| d.split_once('/'));
            let (b, d) = named.ok_or_else(|| args.join(" "))?;
            document = Some((b.to_owned(), d.to_owned()));
        } else if a.starts_with('-') || dir.is_some() {
            return Err(args.join(" "));
        } else {
            dir = Some(PathBuf::from(a));
        }
    }
    Ok((dir.unwrap_or_else(|| PathBuf::from(".")), document))
}

fn main() -> ExitCode {
    platform::started();
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "--version" || a == "-V") {
        let v = serde_json::json!({"ok": true, "result": ryueda::proto::VersionInfo::current(), "warnings": []});
        println!("{v}");
        return ExitCode::SUCCESS;
    }
    if args.first().is_some_and(|a| a == "--smoke") {
        let dir = args
            .get(1)
            .map_or_else(|| PathBuf::from("."), PathBuf::from);
        let (doc, code) = match ryueda_app::ui::smoke::run(&dir) {
            Ok(r) => (
                serde_json::json!({"ok": true, "result": r}),
                ExitCode::SUCCESS,
            ),
            Err(e) => (
                serde_json::json!({"ok": false, "error": e}),
                ExitCode::FAILURE,
            ),
        };
        println!("{doc}");
        return code;
    }
    if args.iter().any(|a| a == "--help" || a == "-h") {
        println!("{USAGE}");
        return ExitCode::SUCCESS;
    }
    let (dir, document) = match opened(&args) {
        Ok(o) => o,
        Err(said) => {
            eprintln!("ryueda-app: unexpected argument '{said}'\n\n{USAGE}");
            return ExitCode::from(2);
        }
    };
    let daemon = match find_ryueda() {
        Ok(d) => d,
        Err(e) => {
            platform::fatal("ryueda can't start", &e.message);
            return ExitCode::FAILURE;
        }
    };
    let saved = ryueda_app::core::prefs::get("app.window");
    let size = saved["size"]
        .as_array()
        .and_then(|s| Some([s.first()?.as_f64()? as f32, s.get(1)?.as_f64()? as f32]))
        .unwrap_or([1280.0, 800.0]);
    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_title("ryueda")
            .with_inner_size(size),
        renderer: eframe::Renderer::Wgpu,
        ..Default::default()
    };
    let run = eframe::run_native(
        "ryueda",
        options,
        Box::new(move |cc| {
            let mut app = App::open(&cc.egui_ctx, &dir, &daemon);
            if let (Some(w), Some((b, d))) = (app.opened_mut(), &document) {
                w.show_document(b, d);
            }
            Ok(Box::new(app))
        }),
    );
    match run {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            platform::fatal(
                "ryueda can't open its window",
                &platform::cant_run(&e.to_string()),
            );
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::opened;
    use std::path::PathBuf;

    #[test]
    fn a_folder_and_a_document_are_read_in_either_order() {
        let of = |args: &[&str]| opened(&args.iter().map(|a| (*a).to_owned()).collect::<Vec<_>>());
        let fab = Some(("buck".to_owned(), "fab".to_owned()));
        let is = |dir: &str, d: &Option<(String, String)>| Ok((PathBuf::from(dir), d.clone()));
        assert_eq!(of(&[]), is(".", &None));
        assert_eq!(of(&["p"]), is("p", &None));
        assert_eq!(of(&["p", "--document", "buck/fab"]), is("p", &fab));
        assert_eq!(of(&["--document", "buck/fab", "p"]), is("p", &fab));
        for bad in [
            &["p", "q"][..],
            &["--other"],
            &["--document"],
            &["--document", "fab"],
        ] {
            assert_eq!(of(bad), Err(bad.join(" ")));
        }
    }
}
