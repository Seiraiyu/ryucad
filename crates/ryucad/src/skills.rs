//! ryucad's agent skills (design 1436): the tree under
//! `crates/ryucad/skills/`, embedded by build.rs as `FILES` and `HASH`.
//! `ryu_doc::skills` (shared with ryueda) renders, lists and installs
//! them; `ryucad docs`, `ryucad skills`, `version`, doctor and `init` use
//! this.

mod generated {
    include!(concat!(env!("OUT_DIR"), "/skills.rs"));
}

pub use generated::{FILES, HASH};

/// The product name in markers and stamps.
pub const PRODUCT: &str = "ryucad";

/// This build's skills, version and commit.
pub fn shipped() -> ryu_doc::skills::Shipped {
    ryu_doc::skills::Shipped {
        product: PRODUCT,
        version: env!("CARGO_PKG_VERSION"),
        commit: env!("RYUCAD_COMMIT"),
        files: FILES,
        hash: HASH,
    }
}

use crate::error::{Code, Error, Result};
use ryu_doc::skills as shared;

/// `ryucad docs`: the list of topics, or one, rendered, as Markdown.
pub fn docs(topic: Option<&str>) -> Result<String> {
    let s = shipped();
    let Some(name) = topic else {
        return Ok(index());
    };
    match shared::topic(&s, name)? {
        Some(text) => Ok(text),
        None => {
            let mut known: Vec<String> =
                shared::topics(FILES).into_iter().map(|t| t.name).collect();
            known.push("agents-md".to_owned());
            Err(Error::new(
                Code::NotFound,
                format!("no docs topic {name}; `ryucad docs` lists them"),
            )
            .with("topic", name)
            .with("known", known))
        }
    }
}

/// The list `ryucad docs` prints with no topic.
fn index() -> String {
    let all = shared::topics(FILES);
    let mut out = format!(
        "# ryucad {} docs\n\nPrint one with `ryucad docs <topic>`: a skill (`ryucad-parts`, or `parts`), \
         one of its references (`parts/holes`), or a reference's own name (`holes`). \
         `ryucad skills install` installs them as agent skills, in ~/.claude/skills.\n",
        env!("CARGO_PKG_VERSION")
    );
    for t in all.iter().filter(|t| !t.name.contains('/')) {
        out.push_str(&format!("\n## {}\n\n{}\n\n", t.name, t.description));
        let prefix = format!("{}/", t.name);
        for r in all.iter().filter(|r| r.name.starts_with(&prefix)) {
            out.push_str(&format!("- `{}`: {}\n", r.name, r.description));
        }
    }
    out.push_str("\n## Other\n\n- `agents-md`: the AGENTS.md `ryucad init` writes\n");
    out
}

/// `skills list`: the embedded skills, and the state of each in the
/// default folder: installed (this version), stale (another), missing,
/// or foreign (a folder of that name ryucad didn't write).
pub fn list() -> serde_json::Value {
    use serde_json::json;
    let s = shipped();
    let dir = shared::default_dir();
    let mine = dir
        .as_deref()
        .map(|d| shared::installed(d, PRODUCT))
        .unwrap_or_default();
    let topics = shared::topics(FILES);
    let names = s.skills();
    let skills: Vec<serde_json::Value> = names
        .iter()
        .map(|name| {
            let description = topics
                .iter()
                .find(|t| &t.name == name)
                .map(|t| t.description.clone());
            let prefix = format!("{name}/");
            let files: Vec<&str> = FILES
                .iter()
                .filter(|(p, _)| p.starts_with(&prefix))
                .map(|(p, _)| *p)
                .collect();
            json!({"name": name, "description": description, "files": files})
        })
        .collect();
    let installed: Vec<serde_json::Value> = names
        .iter()
        .map(|name| {
            let at = mine.iter().find(|i| &i.name == name);
            let state = match (at, &dir) {
                (Some(i), _) if i.version == s.version => "installed",
                (Some(_), _) => "stale",
                (None, Some(d)) if d.join(name).exists() => "foreign",
                _ => "missing",
            };
            json!({"name": name, "state": state, "version": at.map(|i| i.version.clone())})
        })
        .collect();
    json!({"skills": skills, "dir": dir, "installed": installed, "hash": HASH})
}

/// `skills install [--dir]`: every skill into `dir`, else the default
/// folder; a foreign folder skipped is a warning.
pub fn install(
    dir: Option<&std::path::Path>,
    warnings: &mut Vec<String>,
) -> Result<serde_json::Value> {
    use serde_json::json;
    let dir = match dir {
        Some(d) => d.to_owned(),
        None => shared::default_dir().ok_or_else(|| {
            Error::new(
                Code::Io,
                "no home folder to install into (HOME, or USERPROFILE on Windows); give --dir",
            )
        })?,
    };
    let r = shared::install(&dir, &shipped())?;
    for (name, why) in &r.skipped {
        warnings.push(format!("skill {name} skipped: {why}"));
    }
    let skipped: Vec<serde_json::Value> = r
        .skipped
        .iter()
        .map(|(n, w)| json!({"name": n, "reason": w}))
        .collect();
    Ok(json!({
        "dir": r.dir,
        "installed": r.installed,
        "removed": r.removed,
        "skipped": skipped,
        "version": env!("CARGO_PKG_VERSION"),
    }))
}

/// doctor's warning when the default folder holds ryucad skills of
/// another version than this binary's; None when none are installed.
pub fn stale_warning() -> Option<String> {
    let dir = shared::default_dir()?;
    let v = env!("CARGO_PKG_VERSION");
    let mine = shared::installed(&dir, PRODUCT);
    let old = mine.iter().find(|i| i.version != v)?;
    Some(format!(
        "skills_stale: the ryucad skills in {} are ryucad {}'s and this is {v}; run `ryucad skills install`",
        dir.display(),
        old.version
    ))
}

/// `init`'s AGENTS.md and CLAUDE.md (one line, `@AGENTS.md`, since Claude
/// Code reads CLAUDE.md): each written when absent, kept when present, or
/// left out. Answers each one's word: written, kept or left_out.
pub fn agents_md(root: &std::path::Path, write: bool) -> Result<(&'static str, &'static str)> {
    if !write {
        return Ok(("left_out", "left_out"));
    }
    let text = FILES
        .iter()
        .find(|(p, _)| *p == "_agents.md")
        .map_or("", |(_, t)| *t);
    let one = |name: &str, body: &str| -> Result<&'static str> {
        let path = root.join(name);
        if path.exists() {
            return Ok("kept");
        }
        // no session: init writes the guide beside the project it makes, before any session.
        std::fs::write(&path, body).map_err(|e| Error::io(&path, &e))?;
        Ok("written")
    };
    let a = one("AGENTS.md", &shared::render(text, &shipped()))?;
    let c = one("CLAUDE.md", "@AGENTS.md\n")?;
    Ok((a, c))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_tree_is_embedded_sorted_with_its_hash() {
        let paths: Vec<&str> = FILES.iter().map(|(p, _)| *p).collect();
        assert!(paths.contains(&"ryucad-start/SKILL.md"));
        assert!(paths.windows(2).all(|w| w[0] < w[1]), "{paths:?}");
        assert!(paths.iter().all(|p| !p.contains('\\')), "{paths:?}");
        assert_eq!(HASH.len(), 12);
        assert!(HASH.bytes().all(|b| b.is_ascii_hexdigit()));
        let faults = ryu_doc::skills::check(FILES, PRODUCT);
        assert!(faults.is_empty(), "{faults:#?}");
    }
}
