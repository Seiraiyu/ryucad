//! A KiCad project from bytes (ryueda 11.B): a root sheet placing a child
//! sheet twice, the child, a board, a `.kicad_pro` and a `.kicad_dru`
//! (ryueda 16.J), templates of our
//! own (not KiCad's files) whose values are tokens the bytes choose, or
//! one file replaced by the bytes themselves. Written to a folder of the
//! process's own and read by `kicad::project::read_project`, the design
//! import's reader: the schematics, the hierarchy, the board joined to it.
//! Each is a model or a typed refusal. Any panic is a bug.

#![no_main]

use libfuzzer_sys::fuzz_target;
use ryu_session::job::Job;

const LIB: &str = r##"(lib_symbols
  (symbol "Device:R" (property "Reference" "R") (property "Value" "R")
    (symbol "R_0_1" (rectangle (start -1.016 -2.54) (end 1.016 2.54)))
    (symbol "R_1_1"
      (pin passive line (at 0 3.81 270) (length 1.27) (name "~") (number "1"))
      (pin @ line (at 0 -3.81 @) (length 1.27) (name "~") (number "@"))))
  (symbol "power:GND" (power) (property "Reference" "#PWR") (property "Value" "@")
    (symbol "GND_1_1" (pin power_in line (at 0 0 270) (length 0) (hide yes) (name "GND") (number "1")))))"##;

const ROOT: &str = r##"(kicad_sch (version @) (uuid "r") LIB
  (symbol (lib_id "Device:R") (at @ 50 @) (unit 1) (uuid "u1")
    (property "Reference" "R1" (at 0 0 0)) (property "Value" "@" (at 0 0 0))
    (instances (project "demo" (path "/r" (reference "@") (unit 1)))))
  (symbol (lib_id "power:GND") (at 50 53.81 0) (unit 1) (uuid "p1")
    (property "Reference" "#PWR01" (at 0 0 0)) (property "Value" "GND" (at 0 0 0)))
  (wire (pts (xy 50 46.19) (xy @ 45)))
  (global_label "@" (shape @) (at 70 46.19 0))
  (label "@" (at @ 45 0))
  (junction (at @ @))
  (no_connect (at @ 53.81))
  (sheet (at 100 40) (size 20 10) (uuid "sa")
    (property "Sheetname" "A" (at 0 0 0)) (property "Sheetfile" "chan.kicad_sch" (at 0 0 0))
    (pin "@" input (at 100 45 180)))
  (sheet (at 100 60) (size 20 10) (uuid "sb")
    (property "Sheetname" "B" (at 0 0 0)) (property "Sheetfile" "@" (at 0 0 0))
    (pin "IN" @ (at 100 65 180))))"##;

const CHAN: &str = r#"(kicad_sch (version 20250114) (uuid "c") LIB
  (symbol (lib_id "Device:R") (at 20 20 0) (unit @) (uuid "u10")
    (property "Reference" "R10" (at 0 0 0)) (property "Value" "@" (at 0 0 0))
    (instances (project "demo" (path "/r/sa" (reference "R10") (unit 1)) (path "/r/@" (reference "@") (unit 1)))))
  (hierarchical_label "IN" (shape input) (at 20 16.19 0))
  (global_label "@" (shape bidirectional) (at @ 16.19 0))
  (bus (pts (xy 0 0) (xy @ 0)))
  (bus_alias "@" (members "@" "B[0..@]")))"#;

const BOARD: &str = r#"(kicad_pcb (version @)
  (layers (0 "F.Cu" signal) (@ "In1.Cu" signal) (2 "B.Cu" signal) (25 "Edge.Cuts" user))
  (setup (stackup (layer "F.Cu" (type "copper") (thickness @)) (layer "dielectric 1" (type "core") (thickness @) (epsilon_r @))))
  (net 0 "") (net 1 "@") (net 2 "GND")
  (footprint "Lib:R" (layer "@") (uuid "f1") (at @ 10 @)
    (property "Reference" "R1" (at 0 -1 0) (layer "F.SilkS") (effects (font (size 1 1) (thickness 0.15))))
    (path "/@") (attr @)
    (fp_line (start @ -1) (end -10 @) (layer "Edge.Cuts"))
    (pad "1" smd @ (at -0.5 0) (size 0.5 @) (layers "@") (net 1 "@"))
    (pad "@" smd custom (at 0.5 0) (size 0.5 0.5) (layers "F.Cu") (net 2 "GND")
      (primitives (gr_poly (pts (xy @ @) (xy 1 0) (xy 1 1) (xy @ @)) (width 0.01) (fill yes)))))
  (gr_line (start 0 0) (end @ 0) (layer "Edge.Cuts"))
  (gr_line (start 40 0) (end 40 @) (layer "Edge.Cuts"))
  (gr_line (start 40 20) (end 0 20) (layer "@"))
  (gr_arc (start 0 20) (mid @ 10) (end 0 0) (layer "Edge.Cuts"))
  (gr_text "@" (at 5 5 0) (layer "@") (effects (font (size @ 1) (thickness 0.15))))
  (segment (start 1 1) (end @ 1) (width @) (layer "@") (net @) (uuid "t1"))
  (arc (start 1 2) (mid 2 @) (end 3 2) (width 0.2) (layer "F.Cu") (net 1) (uuid "a1"))
  (via @ (at 5 5) (size @) (drill 0.3) (layers "F.Cu" "@") (net 2) (uuid "v1"))
  (zone (net @) (net_name "GND") (layers "@") (uuid "z1") (attr (teardrop (type @)))
    (connect_pads @ (clearance @)) (min_thickness @)
    (fill yes (thermal_gap @) (thermal_bridge_width 0.4) (island_removal_mode @))
    (polygon (pts (xy 1 1) (xy @ 1) (xy 9 @) (xy 1 9))))
  (zone (net 0) (net_name "") (layers "F.Cu") (uuid "k1")
    (keepout (tracks @) (vias allowed) (pads allowed) (copperpour @) (footprints allowed))
    (polygon (pts (xy 20 2) (xy 25 2) (xy 25 @)))))"#;

const PRO: &str = r#"{"board": {"design_settings": {"rules": {"min_track_width": @, "min_clearance": @, "solder_mask_to_copper_clearance": @}}},
  "net_settings": {"classes": [{"name": "Default", "clearance": @, "track_width": @},
    {"name": "@", "track_width": @, "diff_pair_width": @, "diff_pair_gap": @}],
   "netclass_patterns": [{"netclass": "@", "pattern": "@"}]}}"#;

const DRU: &str = r#"(version 1)
(rule "@" (layer @) (condition "A.@ == '@' && (B.@ != '@' || !A.@('@'))") (severity @)
  (constraint @ (min @mm) (opt @) (max @mil)))
(rule plain (constraint clearance (min @mm)) (constraint disallow @ @) (constraint zone_connection @))
(rule last (condition "@") (constraint via_count (max @)) (constraint assertion "@"))"#;

/// What a rule's text is made of (ryueda 16.J): fields, functions, kinds.
const RULE_TOKENS: [&str; 32] = [
    "NetClass", "NetName", "Type", "Pad_Type", "Layer", "Reference", "Via", "Pad", "Track", "Zone",
    "SMD", "*", "D?", "intersectsCourtyard", "insideArea", "enclosedByArea", "memberOfFootprint",
    "memberOfGroup", "inDiffPair", "existsOnLayer", "outer", "inner", "F.Cu", "clearance",
    "track_width", "length", "physical_clearance", "skew", "0.2", "3", "error", "solid",
];

const TOKENS: [&str; 32] = [
    "0", "1", "-1", "0.5", "1.27", "-2.54", "1e3", "0.0000005", "90", "45", "270", "20250114",
    "20241229", "29999999", "yes", "no", "input", "passive", "bidirectional", "F.Cu", "B.Cu",
    "*.Cu", "In1.Cu", "In3.Cu", "Edge.Cuts", "smd", "board_only", "blind", "micro", "SDA", "sb", "",
];

/// The template with each `@` replaced by a token the next byte picks, or
/// by a byte as text when the high bit is set.
fn fill(template: &str, tokens: &[&str; 32], bytes: &[u8], at: &mut usize) -> String {
    let mut out = String::new();
    for c in template.chars() {
        if c != '@' {
            out.push(c);
            continue;
        }
        let b = bytes.get(*at).copied().unwrap_or(0);
        *at += 1;
        if b & 0x80 == 0 {
            out.push_str(tokens[usize::from(b) % tokens.len()]);
        } else {
            out.push(char::from(b & 0x7f).max(' '));
        }
    }
    out
}

fuzz_target!(|data: &[u8]| {
    let Some((&mode, rest)) = data.split_first() else {
        return;
    };
    let dir = std::env::temp_dir().join(format!("ryueda-fuzz-kicad-project-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let lib = |t: &str| t.replace("LIB", LIB);
    let mut at = 0;
    let mut files = [
        ("demo.kicad_sch", fill(&lib(ROOT), &TOKENS, rest, &mut at)),
        ("chan.kicad_sch", fill(&lib(CHAN), &TOKENS, rest, &mut at)),
        ("demo.kicad_pcb", fill(BOARD, &TOKENS, rest, &mut at)),
        ("demo.kicad_pro", fill(PRO, &TOKENS, rest, &mut at)),
        ("demo.kicad_dru", fill(DRU, &RULE_TOKENS, rest, &mut at)),
    ];
    // One file the bytes themselves, now and then.
    if mode & 0x80 != 0 {
        files[usize::from(mode) % 5].1 = String::from_utf8_lossy(rest).into_owned();
    }
    for (name, text) in &files {
        std::fs::write(dir.join(name), text).unwrap();
    }
    let _ = ryueda::kicad::project::read_project(&dir.join("demo.kicad_pro"), &Job::default());
});
