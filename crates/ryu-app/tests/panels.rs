//! Design 1835's rule for panels: plain text is never clickable. A panel
//! picks with `ryu_app::panel`'s choices and tables, and acts with
//! buttons. This reads each window's sources, counts what is clickable
//! text in each file, and holds it to the list below, which only shrinks:
//! a panel moved onto the pieces takes its lines out of `YET`.

use std::collections::BTreeMap;
use std::path::Path;

/// Panels not moved yet: the file, how many times text is clickable in
/// it, and the plan that moves it. 59.F leaves none.
const YET: [(&str, usize, &str); 20] = [
    ("ryucad-app/src/ui/bom.rs", 1, "59.E"),
    ("ryucad-app/src/ui/tiles/activity.rs", 1, "59.E"),
    ("ryucad-app/src/ui/tiles/annotations.rs", 1, "59.D"),
    ("ryucad-app/src/ui/tiles/assumptions.rs", 1, "59.D"),
    ("ryucad-app/src/ui/tiles/branches.rs", 3, "59.E"),
    ("ryucad-app/src/ui/tiles/drawings.rs", 2, "59.E"),
    ("ryucad-app/src/ui/tiles/explode.rs", 1, "59.C"),
    ("ryucad-app/src/ui/tiles/history.rs", 1, "59.E"),
    ("ryucad-app/src/ui/tiles/motion.rs", 1, "59.C"),
    ("ryucad-app/src/ui/tiles/part.rs", 1, "59.D"),
    ("ryucad-app/src/ui/tiles/section.rs", 1, "59.C"),
    ("ryueda-app/src/ui/board_tile.rs", 4, "59.F"),
    ("ryueda-app/src/ui/comments.rs", 1, "59.F"),
    ("ryueda-app/src/ui/documents.rs", 3, "59.F"),
    ("ryueda-app/src/ui/library.rs", 2, "59.F"),
    ("ryueda-app/src/ui/rules.rs", 1, "59.F"),
    ("ryueda-app/src/ui/stackup.rs", 1, "59.F"),
    ("ryueda-app/src/ui/tiles.rs", 10, "59.F"),
    ("ryueda-app/src/ui/canvas.rs", 1, "59.F"),
    ("ryuplm-app/src/ui/tiles.rs", 5, "59.F"),
];

/// What isn't a panel, and may keep it.
const ALLOWED: [(&str, usize, &str); 6] = [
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
    let listed: BTreeMap<&str, usize> = (YET.iter().chain(&ALLOWED))
        .map(|(f, n, _)| (*f, *n))
        .collect();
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
