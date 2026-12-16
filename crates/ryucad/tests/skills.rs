//! The skills can't drift from the binary (design 1436): their format,
//! the topics and error codes they name, one issue per pitfall, and
//! (`skills_run`) every example run against the binary. The commands'
//! parse is cli.rs's `skills_parse_against_the_cli`, where the parser is.

use ryu_doc::skills::{self, testing};
use ryucad::skills::{FILES, PRODUCT, shipped};

#[test]
fn the_skills_keep_the_format() {
    let faults = skills::check(FILES, PRODUCT);
    assert!(faults.is_empty(), "{faults:#?}");
    assert_eq!(
        shipped().skills(),
        [
            "ryucad-assemblies",
            "ryucad-deliver",
            "ryucad-parts",
            "ryucad-python",
            "ryucad-start"
        ]
    );
}

#[test]
fn every_docs_topic_they_name_exists() {
    let s = shipped();
    for (path, text) in FILES {
        for (i, _) in text.match_indices("`ryucad docs ") {
            let rest = &text[i + "`ryucad docs ".len()..];
            let name = &rest[..rest.find('`').unwrap()];
            if name.starts_with('<') {
                continue;
            }
            assert!(
                matches!(skills::topic(&s, name), Ok(Some(_))),
                "{path}: `ryucad docs {name}` names no topic"
            );
        }
    }
}

#[test]
fn the_codes_they_name_exist() {
    let known: Vec<String> = ryucad::error::Code::ALL
        .iter()
        .map(|c| serde_json::to_value(c).unwrap().as_str().unwrap().to_owned())
        .collect();
    let mut seen = 0;
    for (path, text) in FILES {
        let mut named = Vec::new();
        if path.ends_with("/errors.md") {
            named.extend(testing::codes(text));
        }
        for b in testing::blocks(text) {
            if let Some(c) = b.attrs.get("expect-error") {
                named.push(c.clone());
            }
        }
        for c in named {
            seen += 1;
            assert!(known.contains(&c), "{path}: no error code {c}");
        }
    }
    assert!(seen >= 8, "only {seen} codes named");
}

#[test]
fn every_pitfall_names_its_issue() {
    let text = FILES
        .iter()
        .find(|(p, _)| *p == "ryucad-start/references/pitfalls.md")
        .unwrap()
        .1;
    let lines: Vec<&str> = text.lines().filter(|l| l.starts_with("- ")).collect();
    assert!(lines.len() >= 6, "{text}");
    for line in lines {
        assert!(line.starts_with("- **"), "{line}");
        assert_eq!(
            testing::issues(line).len(),
            1,
            "one (#NNNN) per pitfall: {line}"
        );
    }
}

#[test]
fn the_recipes_have_blocks_that_run() {
    for (path, text) in FILES.iter().filter(|(p, _)| {
        p.starts_with("ryucad-parts/references/") || *p == "ryucad-python/SKILL.md"
    }) {
        assert!(
            testing::blocks(text)
                .iter()
                .any(|b| b.attrs.contains_key("run")),
            "{path} has no run= block"
        );
    }
}
