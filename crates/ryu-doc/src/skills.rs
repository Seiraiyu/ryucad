//! Agent skills a product's binary ships (ryueda 15.F, ryucad 49): the
//! Agent Skills format (`<name>/SKILL.md` with `name` and `description`
//! frontmatter, and `<name>/references/*.md`), embedded by the product's
//! build script as `FILES` and `HASH`, printed by `<product> docs` and
//! installed by `<product> skills install`. Product neutral and std only:
//! the hash is the build script's, so this crate gains no dependency.

/// What a binary ships.
#[derive(Clone, Copy, Debug)]
pub struct Shipped {
    /// `ryueda`, `ryucad`: the skills' prefix and the marker's name.
    pub product: &'static str,
    pub version: &'static str,
    pub commit: &'static str,
    /// Paths relative to the skills folder, always with `/`, sorted, and
    /// each file's text: `ryueda-start/SKILL.md`,
    /// `ryueda-start/references/loop.md`. A top-level file starting with
    /// `_` (`_agents.md`) is a template, not a skill.
    pub files: &'static [(&'static str, &'static str)],
    /// The first 12 hex digits of SHA-256 over the sorted paths and bytes,
    /// a 0 byte between path and contents and between entries (build.rs).
    pub hash: &'static str,
}

/// The template variables [`render`] substitutes; any other `{{…}}` is a
/// fault [`check`] reports.
pub const VARIABLES: [&str; 3] = ["version", "commit", "pip_version"];

/// `version` in PEP 440's form, as `scripts/stamp-version.sh` writes it:
/// `X.Y.Z-pre.N` is `X.Y.ZrcN`, `X.Y.Z` itself; a build from a checkout
/// (`0.0.0`, `0.0.0-dev`) has none.
pub fn pip_version(version: &str) -> Option<String> {
    if version == "0.0.0" || version.starts_with("0.0.0-") {
        return None;
    }
    match version.split_once("-pre.") {
        Some((v, n)) => Some(format!("{v}rc{n}")),
        None if !version.contains('-') => Some(version.to_owned()),
        None => None,
    }
}

/// `text` with `{{version}}`, `{{commit}}` and `{{pip_version}}` filled in.
pub fn render(text: &str, s: &Shipped) -> String {
    text.replace("{{version}}", s.version)
        .replace("{{commit}}", s.commit)
        .replace(
            "{{pip_version}}",
            &pip_version(s.version).unwrap_or_default(),
        )
}

/// Every `{{name}}` in `text` that isn't one of [`VARIABLES`].
pub fn unknown_variables(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = text;
    while let Some(i) = rest.find("{{") {
        let after = &rest[i + 2..];
        let Some(j) = after.find("}}") else { break };
        let name = &after[..j];
        if !VARIABLES.contains(&name) {
            out.push(name.to_owned());
        }
        rest = &after[j + 2..];
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    pub(super) static FILES: &[(&str, &str)] = &[
        (
            "_agents.md",
            "# AGENTS\n\nThis is a demo {{version}} project.\n",
        ),
        (
            "demo-board/SKILL.md",
            "---\nname: demo-board\ndescription: Use when laying out a demo board.\n---\n\n# Board\n\nSee [routing](references/routing.md).\n",
        ),
        (
            "demo-board/references/routing.md",
            "# Routing by intent\n\nBody.\n",
        ),
        (
            "demo-start/SKILL.md",
            "---\nname: demo-start\ndescription: Use when starting demo work.\n---\n\n# Demo\n\nRun `demo {{version}}` ({{commit}}); pip {{pip_version}}.\nSee [the loop](references/loop.md).\n",
        ),
        (
            "demo-start/references/loop.md",
            "# The loop: write, check, look\n\nBody.\n",
        ),
    ];

    pub(super) fn shipped(version: &'static str) -> Shipped {
        Shipped {
            product: "demo",
            version,
            commit: "0123456789ab",
            files: FILES,
            hash: "abcdefabcdef",
        }
    }

    #[test]
    fn templates_take_the_version_commit_and_pip_version() {
        let s = shipped("1.2.0-pre.3");
        assert_eq!(
            render("v{{version}} c{{commit}} p{{pip_version}}", &s),
            "v1.2.0-pre.3 c0123456789ab p1.2.0rc3"
        );
        assert_eq!(render("{{pip_version}}", &shipped("1.2.0")), "1.2.0");
        assert_eq!(render("[{{pip_version}}]", &shipped("0.0.0")), "[]");
        assert_eq!(render("[{{pip_version}}]", &shipped("0.0.0-dev")), "[]");
    }

    #[test]
    fn unknown_template_variables_are_found() {
        assert_eq!(
            unknown_variables("a {{version}} b {{nope}} {{ x }}"),
            vec!["nope".to_owned(), " x ".to_owned()]
        );
        assert!(unknown_variables("{{version}}{{commit}}{{pip_version}}").is_empty());
    }
}
