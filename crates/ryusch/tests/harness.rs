//! Harnesses on a sheet (plan 18.C): a line between the pins that carry
//! a harness whole (a block symbol's harness pin, a connector's), wider
//! than a bus and in the harness role, under every hard rule.

use ryusch::engine::lay_out;
use ryusch::paint::{HARNESS_WIDTH, Item};
use ryusch::style::{Look, Role, Theme};
use ryusch::testing::{harness_sheet, harness_sheet_split};

#[test]
fn a_harness_runs_between_its_pin_and_its_connector() {
    for (b, entries) in [
        (harness_sheet(), vec!["SPI", "LED1"]),
        (harness_sheet_split(), vec!["SPI.SCK", "SPI.MOSI", "LED1"]),
    ] {
        let out = lay_out(&b).unwrap();
        let by_sheet = out
            .layout
            .harnesses
            .get("harness:io")
            .unwrap_or_else(|| panic!("not drawn: {:#?}", out.notes));
        assert_eq!(by_sheet.len(), 1);
        let (sid, h) = by_sheet.iter().next().unwrap();
        assert!(!h.trunk.is_empty());
        let ons: Vec<&str> = h.pins.iter().map(|p| p.on.as_str()).collect();
        assert_eq!(
            ons,
            ["b1/1", &format!("harness:io/1/{}", entries.len() + 1)]
        );
        let conn = b.part("harness:io/1").unwrap();
        let names: Vec<&str> = b.parts[conn]
            .pins
            .iter()
            .filter(|p| p.harness.is_none())
            .map(|p| p.name.as_str())
            .collect();
        assert_eq!(names, entries);
        let broken = ryusch::rules::check(&b, &out.layout);
        assert!(broken.is_empty(), "{broken:#?}");
        let look = Look::builtin(Theme::Light);
        let painted = ryusch::paint::sheet_in(&b, &out.layout, sid, &look);
        let colour = look.role(Role::Harness);
        assert!(painted.items.iter().any(|i| matches!(
            i,
            Item::Bus { width, stroke, .. }
                if *width > HARNESS_WIDTH && *stroke == colour
        )));
    }
}

#[test]
fn a_harness_laid_out_over_itself_stays() {
    let b = harness_sheet();
    let first = lay_out(&b).unwrap();
    let mut again = b.clone();
    again.previous = Some(first.layout.clone());
    let second = lay_out(&again).unwrap();
    assert_eq!(
        first.layout.harnesses, second.layout.harnesses,
        "the line is kept where it still fits"
    );
}
