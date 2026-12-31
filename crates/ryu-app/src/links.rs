//! A window's links, opened by the app itself (#1967). eframe is built
//! without its `links` feature, which would add a crate, so egui-winit
//! drops every link clicked: each app takes them off its frame's output
//! instead and opens them through `ryu_session::browse`.

use egui::OutputCommand;

/// The links clicked this frame, taken off `ctx`'s output; what else it
/// holds is left.
pub fn clicked(ctx: &egui::Context) -> Vec<String> {
    ctx.output_mut(|o| take_urls(&mut o.commands))
}

fn take_urls(commands: &mut Vec<OutputCommand>) -> Vec<String> {
    let mut urls = Vec::new();
    commands.retain(|c| match c {
        OutputCommand::OpenUrl(u) => {
            urls.push(u.url.clone());
            false
        }
        _ => true,
    });
    urls
}

/// Opens links with `ryu_session::browse` (http and https URLs only,
/// never through a shell), `variable` naming the browser when set. A
/// refusal or failure is said on stderr as `app`'s.
pub fn opener(app: &'static str, variable: &'static str) -> Box<dyn FnMut(&str)> {
    Box::new(move |url| {
        if let Err(e) = ryu_session::browse::open(url, variable) {
            eprintln!("{app}: not opening {url:?}: {e}");
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn urls_are_taken_and_other_commands_kept() {
        let mut c = vec![
            OutputCommand::CopyText("x".into()),
            OutputCommand::OpenUrl(egui::OpenUrl::new_tab("https://e.com/a.pdf")),
        ];
        assert_eq!(take_urls(&mut c), ["https://e.com/a.pdf"]);
        assert!(matches!(c.as_slice(), [OutputCommand::CopyText(_)]));
    }
}
