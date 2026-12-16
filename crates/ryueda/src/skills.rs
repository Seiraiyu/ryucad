//! The agent skills this binary ships (ryueda 15.F): `crates/ryueda/skills`,
//! embedded by build.rs. `ryu_doc::skills` renders, lists and installs
//! them; `ryueda docs`, `ryueda skills` and the installers use this.

mod generated {
    include!(concat!(env!("OUT_DIR"), "/skills.rs"));
}

/// This build's skills, version and commit.
pub fn shipped() -> ryu_doc::skills::Shipped {
    ryu_doc::skills::Shipped {
        product: "ryueda",
        version: env!("CARGO_PKG_VERSION"),
        commit: env!("RYUEDA_COMMIT"),
        files: generated::FILES,
        hash: generated::HASH,
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_shipped_tree_is_sorted_checked_and_hashed() {
        let s = super::shipped();
        assert!(!s.files.is_empty());
        let paths: Vec<&str> = s.files.iter().map(|(p, _)| *p).collect();
        let mut sorted = paths.clone();
        sorted.sort();
        assert_eq!(paths, sorted);
        assert!(paths.iter().all(|p| !p.contains('\\')), "{paths:?}");
        assert!(paths.contains(&"ryueda-start/SKILL.md"));
        assert_eq!(s.hash.len(), 12);
        let faults = ryu_doc::skills::check(s.files, s.product);
        assert!(faults.is_empty(), "{faults:#?}");
    }
}
