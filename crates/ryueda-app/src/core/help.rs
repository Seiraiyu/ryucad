//! What the Help menu's windows say (ryueda 19.B, #1578): About ryueda
//! (`ryu_app::about`'s window), the keyboard shortcuts, and Driving ryueda
//! from an agent.

use ryueda::proto::VersionInfo;
use std::path::Path;

/// About's lines, one each: the app's build (what `ryueda version`
/// prints), the daemon's when it differs, the project, the adapter, and
/// where the preferences and caches live.
pub fn about_lines(
    app: &VersionInfo,
    daemon: &VersionInfo,
    root: &Path,
    adapter: &str,
) -> Vec<(String, String)> {
    let path = |p: ryu_doc::error::Result<std::path::PathBuf>| {
        p.map_or_else(|e| e.message, |p| p.display().to_string())
    };
    let mut lines = vec![
        ("ryueda".to_owned(), app.ryueda.clone()),
        ("Commit".into(), app.commit.clone()),
        ("Target".into(), app.target.clone()),
        ("Protocol".into(), app.protocol.to_string()),
        ("Output schema".into(), app.schema_outputs.to_string()),
    ];
    if serde_json::json!(daemon) != serde_json::json!(app) {
        lines.push((
            "Daemon".into(),
            format!(
                "ryueda {} ({}, {})",
                daemon.ryueda, daemon.commit, daemon.target
            ),
        ));
    }
    lines.extend([
        ("Project".into(), root.display().to_string()),
        (
            "Adapter".into(),
            if adapter.is_empty() {
                "none yet".into()
            } else {
                adapter.to_owned()
            },
        ),
        (
            "Preferences".into(),
            path(ryu_session::prefs::config_dir::<ryueda::Eda>()),
        ),
        ("Parts cache".into(), path(ryueda::parts::cache_root())),
    ]);
    lines
}

/// The docs, and the release notes of `version`'s release.
pub fn links(version: &str) -> Vec<(String, String)> {
    vec![
        (
            "Docs".into(),
            "https://github.com/Seiraiyu/ryucad#readme".into(),
        ),
        (
            format!("Release notes for {version}"),
            format!("https://github.com/Seiraiyu/ryucad/releases/tag/ryueda-v{version}"),
        ),
    ]
}

/// What the agents window says above its lines.
pub const AGENTS: &str = "Agents drive ryueda through its CLI: every command prints one JSON \
document, and everything this window does is a command too. An agent lists the open requests \
at the start of a session (`ryueda comments --open --type request`) and watches for new ones \
(`ryueda watch --topic comments`), claims one before working on it (`ryueda comment claim ID`), \
and resolves it naming the write that settled it (`ryueda comment resolve ID --change SEQ`).";

/// The lines an agent runs for the project at `root`.
pub fn agent_lines(root: &Path) -> String {
    let dir = root.display().to_string();
    let dir = if dir.contains(char::is_whitespace) {
        format!("\"{dir}\"")
    } else {
        dir
    };
    format!("cd {dir}\nryueda check\nryueda comments --open\nryueda --help")
}

/// Every command with a key, as the shortcuts window lists them: its
/// menu, title and keys, by menu then title.
pub fn shortcuts(keymap: &crate::core::keys::Keymap) -> Vec<(String, String, String)> {
    let mut out: Vec<(String, String, String)> = crate::core::command::COMMANDS
        .iter()
        .filter_map(|c| {
            let keys: Vec<String> = keymap.chords(c.id).iter().map(|k| k.text()).collect();
            (!keys.is_empty()).then(|| {
                (
                    c.category.title().to_owned(),
                    c.title.to_owned(),
                    keys.join(", "),
                )
            })
        })
        .collect();
    out.sort();
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn about_names_the_build_and_where_things_live() {
        let app = VersionInfo::current();
        let lines = about_lines(&app, &app, Path::new("/work/buck"), "");
        let names: Vec<&str> = lines.iter().map(|(w, _)| w.as_str()).collect();
        assert_eq!(
            names,
            [
                "ryueda",
                "Commit",
                "Target",
                "Protocol",
                "Output schema",
                "Project",
                "Adapter",
                "Preferences",
                "Parts cache"
            ]
        );
        assert!(lines.iter().all(|(_, v)| !v.is_empty()));
        assert!(lines.contains(&("Adapter".to_owned(), "none yet".to_owned())));
        // A daemon of another build is named: its target made from this
        // one's, so it differs on every runner.
        let other = VersionInfo {
            target: format!("other-{}", app.target),
            ..app.clone()
        };
        let lines = about_lines(&app, &other, Path::new("/work/buck"), "RTX (Vulkan)");
        assert!(
            lines
                .iter()
                .any(|(w, v)| w == "Daemon" && v.contains(&format!("other-{}", app.target)))
        );
        assert!(lines.contains(&("Adapter".to_owned(), "RTX (Vulkan)".to_owned())));
        assert!(links("0.4.0")[1].1.ends_with("/releases/tag/ryueda-v0.4.0"));
    }

    #[test]
    fn the_agent_lines_name_the_project_and_the_comments() {
        assert_eq!(
            agent_lines(Path::new("/work/buck")),
            "cd /work/buck\nryueda check\nryueda comments --open\nryueda --help"
        );
        assert!(agent_lines(Path::new("/my work/b")).starts_with("cd \"/my work/b\""));
        for word in ["comments --open", "claim", "--change"] {
            assert!(AGENTS.contains(word), "{word}");
        }
    }

    #[test]
    fn shortcuts_list_every_keyed_command() {
        let k = crate::core::keys::Keymap::new((), &serde_json::Value::Null);
        let s = shortcuts(&k);
        assert!(
            s.iter()
                .any(|(m, t, keys)| m == "Edit" && t == "Undo" && keys.contains('Z'))
        );
        assert!(s.iter().all(|(_, _, keys)| !keys.is_empty()));
    }
}
