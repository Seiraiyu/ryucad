//! What About ryuplm says (ryueda 19.B, #1578): `ryu_app::about`'s
//! window, shared with ryucad-app and ryueda-app.

use ryuplm::proto::VersionInfo;
use std::path::Path;

/// About's lines, one each: the app's build (what `ryuplm version`
/// prints), the daemon's when it differs, the catalogue and where the
/// preferences live.
pub fn about_lines(app: &VersionInfo, daemon: &VersionInfo, root: &Path) -> Vec<(String, String)> {
    let mut lines = vec![
        ("ryuplm".to_owned(), app.ryuplm.clone()),
        ("Commit".into(), app.commit.clone()),
        ("Target".into(), app.target.clone()),
        ("Protocol".into(), app.protocol.to_string()),
        ("Output schema".into(), app.schema_outputs.to_string()),
    ];
    if serde_json::json!(daemon) != serde_json::json!(app) {
        lines.push((
            "Daemon".into(),
            format!(
                "ryuplm {} ({}, {})",
                daemon.ryuplm, daemon.commit, daemon.target
            ),
        ));
    }
    lines.push(("Catalogue".into(), root.display().to_string()));
    lines.push((
        "Preferences".into(),
        ryu_session::prefs::config_dir::<ryuplm::Plm>()
            .map_or_else(|e| e.message, |p| p.display().to_string()),
    ));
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
            format!("https://github.com/Seiraiyu/ryucad/releases/tag/ryuplm-v{version}"),
        ),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn about_names_the_build_and_the_catalogue() {
        let app = VersionInfo::current();
        let lines = about_lines(&app, &app, Path::new("/work/cat"));
        let names: Vec<&str> = lines.iter().map(|(w, _)| w.as_str()).collect();
        assert_eq!(
            names,
            [
                "ryuplm",
                "Commit",
                "Target",
                "Protocol",
                "Output schema",
                "Catalogue",
                "Preferences"
            ]
        );
        assert!(lines.iter().all(|(_, v)| !v.is_empty()));
        let other = VersionInfo {
            commit: "0000000".into(),
            ..app.clone()
        };
        assert!(
            about_lines(&app, &other, Path::new("/w"))
                .iter()
                .any(|(w, v)| w == "Daemon" && v.contains("0000000"))
        );
        assert!(links("0.3.0")[1].1.ends_with("/releases/tag/ryuplm-v0.3.0"));
    }
}
