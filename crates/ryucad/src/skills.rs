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
            let mut known: Vec<String> = shared::topics(FILES).into_iter().map(|t| t.name).collect();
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
