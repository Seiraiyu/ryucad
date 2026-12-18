//! ryucad reads PCBA documents through `ryu-mcad` alone (ryueda 9.B,
//! design 1037): ryueda is never its dependency. Of ryueda's part data it
//! takes only the product-neutral pieces design 1404 names (ryucad 46.E):
//! fetching, a call's cancel, exact decimals and dates.

fn deps() -> Vec<&'static str> {
    let toml = include_str!("../Cargo.toml");
    toml.split("\n[dependencies]\n")
        .nth(1)
        .unwrap()
        .split("\n[")
        .next()
        .unwrap()
        .lines()
        .filter_map(|l| l.split_whitespace().next())
        .filter(|w| !w.starts_with('#'))
        .collect()
}

#[test]
fn ryucad_reads_pcbas_through_ryu_mcad_alone() {
    let deps = deps();
    assert!(deps.contains(&"ryu-mcad"), "{deps:?}");
    assert!(!deps.contains(&"ryueda"), "ryueda in {deps:?}");
}

/// Every `ryueda_parts::` path in ryucad's source names one of the
/// neutral modules, and `source` only for `Call`.
#[test]
fn ryucad_takes_only_ryueda_parts_neutral_pieces() {
    const NEUTRAL: [&str; 4] = ["fetch", "dec", "source", "time"];
    fn walk(dir: &std::path::Path, out: &mut Vec<(String, String)>) {
        for e in std::fs::read_dir(dir).unwrap() {
            let p = e.unwrap().path();
            if p.is_dir() {
                walk(&p, out);
            } else if p.extension().is_some_and(|x| x == "rs") {
                let text = std::fs::read_to_string(&p).unwrap();
                for (i, _) in text.match_indices("ryueda_parts::") {
                    let rest = &text[i + "ryueda_parts::".len()..];
                    let end = rest
                        .find(|c: char| !(c.is_alphanumeric() || c == '_' || c == ':'))
                        .unwrap_or(rest.len());
                    out.push((p.display().to_string(), rest[..end].to_owned()));
                }
            }
        }
    }
    let mut uses = Vec::new();
    walk(
        &std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src"),
        &mut uses,
    );
    assert!(
        !uses.is_empty(),
        "ryucad fetches through ryueda_parts::fetch"
    );
    for (file, path) in &uses {
        let module = path.split("::").next().unwrap();
        assert!(NEUTRAL.contains(&module), "{file}: ryueda_parts::{path}");
        if module == "source" {
            assert_eq!(path, "source::Call", "{file}: ryueda_parts::{path}");
        }
    }
}
