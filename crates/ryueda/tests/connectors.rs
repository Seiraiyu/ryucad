//! jlc and digikey are connectors: outside its own module, only its table
//! names each (`catalogue::CONNECTORS`, `distributor::DISTRIBUTORS`; the
//! owner, on plan 387's question 248: no hard commitment to any one
//! supplier). Tests and comments may; a supplier's name in an offer is
//! the agent's data, not code.

fn rust_files(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
    for e in std::fs::read_dir(dir).unwrap().flatten() {
        let p = e.path();
        if p.is_dir() {
            let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
            if !["jlc", "digikey"].contains(&name) {
                rust_files(&p, out);
            }
        } else if p.extension() == Some(std::ffi::OsStr::new("rs")) {
            out.push(p);
        }
    }
}

#[test]
fn no_file_outside_a_connector_names_it() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let mut files = Vec::new();
    for c in ["ryueda/src", "ryueda-parts/src"] {
        rust_files(&root.join(c), &mut files);
    }
    assert!(files.len() > 20, "{files:?}");
    let mut hits = Vec::new();
    // Besides the table: the connector's module declared, and KiCad
    // import's spellings of suppliers' columns (6.A: an offer names its
    // supplier, as files write it; that is data, not a connector).
    let allowed = [
        "catalogue.rs",
        "distributor.rs",
        "ryueda-parts/src/lib.rs",
        "kicad/import.rs",
        // A fabricator's process (design 732's board preset), not a
        // parts connector.
        "board/preset.rs",
        // The same presets as earlier versions held them (#2266).
        "pdm/rules.rs",
    ];
    for f in files.iter().filter(|f| {
        !allowed
            .iter()
            .any(|a| f.to_string_lossy().replace('\\', "/").ends_with(a))
    }) {
        let text = std::fs::read_to_string(f).unwrap();
        // Code only: a file's tests module is left out.
        let code = text.split("#[cfg(test)]").next().unwrap_or("");
        for (i, line) in code.lines().enumerate() {
            let l = line.to_ascii_lowercase();
            if l.trim_start().starts_with("//") {
                continue;
            }
            // `jlcpcb` is the assembly house (`parts.json`'s `assembly`),
            // not the catalogue.
            let l = l.replace("jlcpcb", "");
            if ["jlc", "lcsc", "digikey", "digi-key", "mouser"]
                .iter()
                .any(|n| l.contains(n))
            {
                hits.push(format!("{}:{}: {}", f.display(), i + 1, line.trim()));
            }
        }
    }
    assert!(
        hits.is_empty(),
        "named outside the connector:\n{}",
        hits.join("\n")
    );
}
