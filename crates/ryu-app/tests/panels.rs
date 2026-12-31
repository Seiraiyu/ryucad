//! Design 1835's rule for panels: plain text is never clickable. A panel
//! picks with `ryu_app::panel`'s choices and tables, and acts with
//! buttons. This reads each window's sources, counts what is clickable
//! text in each file, and holds it to the list below, so another one
//! needs a line there that someone sees.

use std::collections::BTreeMap;
use std::path::Path;

/// What may keep it, and why: the file and how many times text is
/// clickable in it.
const ALLOWED: [(&str, usize, &str); 11] = [
    (
        "ryucad-app/src/ui/deps.rs",
        2,
        "the insert dialog's two lists",
    ),
    (
        "ryucad-app/src/ui/dialogs.rs",
        7,
        "Settings' and Export's lists that drop down",
    ),
    (
        "ryucad-app/src/ui/feedback.rs",
        1,
        "a toast's links, drawn in the buttons' colour",
    ),
    ("ryucad-app/src/ui/palette.rs", 2, "the command palette"),
    (
        "ryucad-app/src/ui/panels.rs",
        5,
        "the compare bar's toggles and the status line",
    ),
    ("ryucad-app/src/ui/view.rs", 2, "the Views menu"),
    (
        "ryueda-app/src/ui/board_tile.rs",
        4,
        "the board's toolbar: sides, presets and layers that are on or off",
    ),
    (
        "ryueda-app/src/ui/canvas.rs",
        1,
        "the sheet's toolbar: which side a compare shows",
    ),
    (
        "ryueda-app/src/ui/library.rs",
        2,
        "the Library, a browser of its own (design 1835 leaves it)",
    ),
    (
        "ryueda-app/src/ui/tiles.rs",
        7,
        "the Navigator's tree (design 1835 leaves it)",
    ),
    (
        "ryuplm-app/src/ui/tiles.rs",
        4,
        "the navigator's filters (design 1835 leaves it)",
    ),
];

/// What makes text clickable. Lists that drop down are drawn with
/// `selectable_value`, which isn't here.
const CLICKABLE: [&str; 7] = [
    "selectable_label(",
    ".link(",
    "hyperlink",
    "sense(egui::Sense::click())",
    "sense(Sense::click())",
    "interact(egui::Sense::click())",
    "interact(Sense::click())",
];

fn clickable(source: &str) -> usize {
    (source.lines())
        .filter(|l| !l.trim_start().starts_with("//"))
        .map(|l| {
            CLICKABLE
                .iter()
                .map(|c| l.matches(c).count())
                .sum::<usize>()
        })
        .sum()
}

/// What is wrong with a window's file that has `found` clickable texts.
fn fault(file: &str, found: usize, listed: Option<usize>) -> Option<String> {
    match listed {
        Some(n) if found == n => None,
        Some(n) if found < n => Some(format!(
            "{file} has {found} clickable texts, fewer than the {n} listed: lower its line in {}",
            file!()
        )),
        None if found == 0 => None,
        _ => Some(format!(
            "{file} has {found} clickable texts, {} listed: in a panel, pick with \
             ryu_app::panel's choice or table, or use a button",
            listed.unwrap_or(0)
        )),
    }
}

fn read(dir: &Path, base: &Path, out: &mut BTreeMap<String, usize>) {
    for e in std::fs::read_dir(dir).unwrap() {
        let path = e.unwrap().path();
        if path.is_dir() {
            read(&path, base, out);
        } else if path.extension().is_some_and(|x| x == "rs") {
            let parts = path.strip_prefix(base).unwrap().components();
            let name: Vec<_> = parts.map(|c| c.as_os_str().to_str().unwrap()).collect();
            let source = std::fs::read_to_string(&path).unwrap();
            out.insert(name.join("/"), clickable(&source));
        }
    }
}

#[test]
fn plain_text_is_never_clickable_in_a_panel() {
    let base = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let mut found = BTreeMap::new();
    for app in ["ryucad-app", "ryueda-app", "ryuplm-app"] {
        read(&base.join(app).join("src/ui"), base, &mut found);
    }
    assert!(found.len() > 40, "only {} files read", found.len());
    let listed: BTreeMap<&str, usize> = ALLOWED.iter().map(|(f, n, _)| (*f, *n)).collect();
    let mut faults: Vec<String> = (found.iter())
        .filter_map(|(f, n)| fault(f, *n, listed.get(f.as_str()).copied()))
        .collect();
    let gone = listed.keys().filter(|f| !found.contains_key(**f));
    faults.extend(gone.map(|f| format!("{f} is listed and isn't there")));
    assert!(faults.is_empty(), "{}", faults.join("\n"));
}

#[test]
fn clickable_text_is_found_and_the_list_only_shrinks() {
    let source = "// ui.selectable_label(a, b)\n\
                  if ui.selectable_label(on, name).clicked() {}\n\
                  ui.add(egui::Label::new(b).sense(egui::Sense::click()));\n\
                  ui.selectable_value(&mut v, a, b); ui.button(\"Remove\");\n";
    assert_eq!(clickable(source), 2);
    assert!(fault("a.rs", 2, None).unwrap().contains("use a button"));
    assert!(fault("a.rs", 2, Some(1)).unwrap().contains("1 listed"));
    assert!(
        fault("a.rs", 1, Some(2))
            .unwrap()
            .contains("lower its line")
    );
    assert_eq!(fault("a.rs", 2, Some(2)), None);
    assert_eq!(fault("a.rs", 0, None), None);
}
