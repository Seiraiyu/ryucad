//! `catalogue.json`: every check the spike named, and no limit without
//! the page it came from.

use serde_json::Value;
use std::collections::BTreeSet;

fn checks() -> Vec<Value> {
    let v: Value = serde_json::from_str(include_str!("../catalogue.json")).unwrap();
    assert_eq!(v["kind"], "ryumfg.catalogue");
    v["checks"].as_array().unwrap().clone()
}

fn text<'a>(v: &'a Value, k: &str) -> &'a str {
    v[k].as_str().unwrap_or_else(|| panic!("no {k} in {v}"))
}

/// `2026-12-28`, and nothing looser.
fn is_date(s: &str) -> bool {
    s.len() == 10
        && s.bytes().enumerate().all(|(i, b)| match i {
            4 | 7 => b == b'-',
            _ => b.is_ascii_digit(),
        })
}

#[test]
fn all_42_checks_are_here() {
    let named: Vec<String> = checks()
        .iter()
        .map(|c| format!("{}/{}", text(c, "process"), text(c, "check")))
        .collect();
    let want = [
        (
            "sheet_metal",
            "bend_radius flange_length flange_between_bends hole_to_bend cutout_to_bend hole_diameter hole_spacing hole_to_edge relief channel_width sheet_stock form_distance flat_overlap",
        ),
        (
            "cnc",
            "inner_corner_radius hole_depth_ratio hole_bottom_angle drill_diameter thread_depth slot_width slot_depth_ratio wall_thickness tool_reach",
        ),
        (
            "print",
            "wall_thickness pin_diameter snap_thickness hole_diameter closed_cavities fit_clearance printed_thread overhang_angle",
        ),
        (
            "molding",
            "draft wall_uniformity undercut rib_ratio boss_wall inner_corner parting_line",
        ),
        (
            "assembly",
            "part_count fastener_variety insertion_direction fastener_tool_access symmetry",
        ),
    ];
    let want: Vec<String> = want
        .iter()
        .flat_map(|(p, cs)| cs.split(' ').map(move |c| format!("{p}/{c}")))
        .collect();
    assert_eq!(want.len(), 42);
    assert_eq!(named, want);
}

#[test]
fn no_limit_is_without_its_page_and_date() {
    for c in checks() {
        let sources = c["sources"].as_array().unwrap();
        let limits = c["limits"].as_array().unwrap();
        let mut pages = BTreeSet::new();
        for s in sources {
            assert!(text(s, "url").starts_with("https://"), "{s}");
            assert!(is_date(text(s, "read")), "{s}");
            assert!(!text(s, "shop").is_empty() && !text(s, "value").is_empty());
            pages.insert((text(s, "url"), text(s, "read")));
        }
        for l in limits {
            // The limit's page is one of the check's own.
            assert!(
                pages.contains(&(text(l, "source"), text(l, "read"))),
                "{}: {l}",
                c["check"]
            );
            assert!(["generic", "jlccnc", "jlc3dp"].contains(&text(l, "profile")));
            assert!(["least", "advised"].contains(&text(l, "level")), "{l}");
            assert!(["min", "max", "one_of"].contains(&text(l, "bound")), "{l}");
            // No single shop refuses a part for a generic limit.
            if l["profile"] == "generic" {
                assert_eq!(l["level"], "advised", "{l}");
            }
        }
        // The held processes' names, and the two checks no page gives.
        let unsourced = ["molding", "assembly"].contains(&text(&c, "process"))
            || ["form_distance", "flat_overlap"].contains(&text(&c, "check"));
        assert_eq!(sources.is_empty(), unsourced, "{}", c["check"]);
    }
}

/// A cutter's size says nothing of what a shop refuses, so a source that
/// gives only that backs no limit.
#[test]
fn no_limit_cites_a_page_for_a_tools_size() {
    let mut sizes = 0;
    for c in checks() {
        for s in c["sources"].as_array().unwrap() {
            let Some(gives) = s.get("gives") else {
                continue;
            };
            assert!(gives == "limit" || gives == "tool_size", "{s}");
            if gives == "tool_size" {
                sizes += 1;
                for l in c["limits"].as_array().unwrap() {
                    assert_ne!(text(l, "source"), text(s, "url"), "{}: {l}", c["check"]);
                }
            }
        }
    }
    assert_eq!(sizes, 3);
}
