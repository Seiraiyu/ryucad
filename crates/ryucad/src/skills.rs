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
