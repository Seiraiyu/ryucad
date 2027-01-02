//! The dogfood board (ryueda 16.K, #1577): four layers with a split
//! supply plane, a microcontroller, a buffer, an LDO, a Tag-Connect and
//! their passives, made up for this test and laid with the 39 faults of
//! the kinds #1577 and its sub-issues describe, which DRC once let
//! through, and #2753's two; nine of them, vias 0.1 mm from a pad, are
//! lint's to say. [`script`] lays the board as it was, [`repairs`] mends it.

#![allow(dead_code)]

use serde_json::json;

/// The board's ID.
pub const BOARD: &str = "lights";

/// Its outline, parts, rules, planes and silk text. A placement gives the
/// designator's place where its footprint's isn't used.
const LAID: &[&str] = &[
    "create --design lights --rect 42,30 Lights --id lights --preset jlc-4l",
    "place lights U1 --at 14,14 --ref-at-board 14,18.5 --ref-rotation 180",
    "place lights U2 --at 28,14.325",
    "place lights U3 --at 8,25",
    "place lights C1 --at 13,25 --rotation 90",
    "place lights C2 --at 3.5,25 --rotation 90",
    "place lights C6 --at 21,20 --rotation 90 --ref-at-board 19.3,20 --ref-rotation 180",
    "place lights C3 --at 20.5,13.1 --rotation 90 --ref-at-board 19.9,11.5 --ref-rotation 270",
    "place lights C4 --at 7.6,13.7",
    "place lights C7 --at 6.5,17 --ref-at-board 6.5,18.4 --ref-rotation 180",
    "place lights R1 --at 6.5,20 --ref-at-board 5.4,20.85",
    "place lights C5 --at 34,16.4 --rotation 90 --ref-at-board 34.5,18.6 --ref-rotation 270",
    "place lights J1 --at 15,5 --ref-at-board 18.4,8.2",
    "place lights J2 --at 39,15",
    "place lights R2 --at 25.4,19.2 --rotation 180 --ref-at-board 28.6,19.6 --ref-rotation 180",
    "place lights R3 --at 25.4,8.6 --rotation 180 --ref-at-board 28.6,8.2 --ref-rotation 180",
    "pour add lights --net rail:gnd --layer in1 --whole --clearance 0.15 --id gnd1",
    r#"pour add lights --net rail:v5v --layer in2 --clearance 0.15 --id p5 --contour '{"start":["11.1","30"],"edges":[{"type":"line","to":["11.1","23.3"]},{"type":"line","to":["24.3","23.3"]},{"type":"line","to":["24.3","0"]},{"type":"line","to":["42","0"]},{"type":"line","to":["42","30"]},{"type":"line","to":["11.1","30"]}]}'"#,
    r#"pour add lights --net rail:v3v3 --layer in2 --clearance 0.15 --id p3 --contour '{"start":["0","0"],"edges":[{"type":"line","to":["24","0"]},{"type":"line","to":["24","23"]},{"type":"line","to":["10.8","23"]},{"type":"line","to":["10.8","30"]},{"type":"line","to":["0","30"]},{"type":"line","to":["0","0"]}]}'"#,
    "pour add lights --net rail:gnd --layer bottom --whole --clearance 0.15 --id gndb",
    "pour add lights --net rail:gnd --layer top --whole --clearance 0.2 --connect solid --min-width 0.5 --id gndt",
    "text add lights --layer silk.top --at 33,27.5 --text Lights --size 1.5 --thickness 0.2 --id name",
    r#"text add lights --layer silk.top --at 33,3 --text "Rev A" --size 1.2 --thickness 0.2 --id rev"#,
];

/// Its vias: ID, net, place. `s` and `t` stitch the ground planes.
const VIAS: &[(&str, &str, &str)] = &[
    ("v_u1_5", "rail:v3v3", "8.375,12.2"),
    ("g_c4", "rail:gnd", "5.6,13.7"),
    ("g_c7", "rail:gnd", "5.025,17"),
    ("g_r1", "rail:gnd", "4.875,20"),
    ("v_nrst", "nrst", "8.8,16"),
    ("n1", "nrst", "7.275,18.3"),
    ("n2", "nrst", "8,28.4"),
    ("n3", "nrst", "8,22.6"),
    ("v_nrst1", "nrst", "14.05,0.8"),
    ("v_swdio", "swdio", "13.2,16.275"),
    ("v_swdio1", "swdio", "10.4,6"),
    ("v_swclk", "swclk", "15.2,16.925"),
    ("v_swclk1", "swclk", "14.05,9.2"),
    ("v_j1", "rail:v3v3", "11.2,4"),
    ("g_j1", "rail:gnd", "18.8,5"),
    ("g_u1", "rail:gnd", "18,13.675"),
    ("v_c3", "rail:v3v3", "21.225,13.875"),
    ("g_c3", "rail:gnd", "21.225,12.325"),
    ("v_c6", "rail:v3v3", "21.975,19.05"),
    ("g_c6", "rail:gnd", "21.975,20.95"),
    ("g_u2_1", "rail:gnd", "26.275,16.275"),
    ("g_u2_4", "rail:gnd", "26.275,14.325"),
    ("g_u2_7", "rail:gnd", "26.275,12.375"),
    ("v_led15", "led1_5v", "27.7,14.975"),
    ("v_led15b", "led1_5v", "27.7,19.2"),
    ("v_led25", "led2_5v", "27.7,13.025"),
    ("v_led25b", "led2_5v", "27.7,8.6"),
    ("g_u2_9", "rail:gnd", "32.6,13.025"),
    ("v_u2_10", "rail:v5v", "33.4,13.675"),
    ("g_u2_12", "rail:gnd", "32.6,14.975"),
    ("v_u2_14", "rail:v5v", "32,16.275"),
    ("v_c5", "rail:v5v", "34.875,15.625"),
    ("g_c5", "rail:gnd", "34.875,17.175"),
    ("v_c1", "rail:v5v", "13.975,24.05"),
    ("g_c1", "rail:gnd", "13.975,25.95"),
    ("g_u3", "rail:gnd", "5.925,25.95"),
    ("v_c2", "rail:v3v3", "3.5,22.3"),
    ("g_c2", "rail:gnd", "3.5,26.7"),
    ("s0", "rail:gnd", "0.8,0.8"),
    ("s1", "rail:gnd", "0.8,5"),
    ("s2", "rail:gnd", "0.8,9.5"),
    ("s3", "rail:gnd", "0.8,14"),
    ("s4", "rail:gnd", "0.8,18.5"),
    ("s5", "rail:gnd", "0.8,23"),
    ("s6", "rail:gnd", "0.8,29.2"),
    ("s7", "rail:gnd", "7,29.2"),
    ("s8", "rail:gnd", "11.5,29.2"),
    ("s9", "rail:gnd", "16,29.2"),
    ("s10", "rail:gnd", "20.5,29.2"),
    ("s11", "rail:gnd", "25,29.2"),
    ("s12", "rail:gnd", "29.5,29.2"),
    ("s13", "rail:gnd", "37,29.2"),
    ("s14", "rail:gnd", "41.2,29.2"),
    ("s15", "rail:gnd", "41.2,24.5"),
    ("s16", "rail:gnd", "41.2,20.5"),
    ("s17", "rail:gnd", "41.2,9"),
    ("s18", "rail:gnd", "41.2,5"),
    ("s19", "rail:gnd", "41.2,0.8"),
    ("s20", "rail:gnd", "37,0.8"),
    ("s21", "rail:gnd", "33,0.8"),
    ("s22", "rail:gnd", "28.5,0.8"),
    ("s23", "rail:gnd", "24,0.8"),
    ("s24", "rail:gnd", "19.5,0.8"),
    ("s25", "rail:gnd", "5,0.8"),
    ("t0", "rail:gnd", "0.8,26"),
    ("t1", "rail:gnd", "4,29.2"),
    ("t2", "rail:gnd", "33.2,29.2"),
    ("t3", "rail:gnd", "41.2,13"),
    ("t4", "rail:gnd", "41.2,16.8"),
    ("t5", "rail:gnd", "7.7,0.8"),
    ("t6", "rail:gnd", "16.8,0.8"),
    ("t8", "rail:gnd", "20,8.5"),
    ("t9", "rail:gnd", "30.5,10.3"),
    ("t10", "rail:gnd", "17,20"),
    ("t11", "rail:gnd", "13.5,20.5"),
    ("t12", "rail:gnd", "27.5,24.5"),
    ("t13", "rail:gnd", "32,24.5"),
    ("t14", "rail:gnd", "21.5,25"),
    ("t15", "rail:gnd", "17.8,24"),
];

/// Its tracks: ID, net, layer, width in millimetres, path. `a1` to `a10`
/// are what deleted vias left behind.
const TRACKS: &[(&str, &str, &str, &str, &str)] = &[
    ("c4_v3", "rail:v3v3", "top", "0.3", "C4/2 8.375,12.2"),
    (
        "u1_5",
        "rail:v3v3",
        "top",
        "0.3",
        "C4/2 9.1,13.7 9.725,14.325 U1/5",
    ),
    ("c4_g", "rail:gnd", "top", "0.3", "C4/1 5.6,13.7"),
    ("c7_g", "rail:gnd", "top", "0.3", "C7/1 5.025,17"),
    ("r1_g", "rail:gnd", "top", "0.3", "R1/1 4.875,20"),
    (
        "boot0",
        "boot0",
        "top",
        "0.2",
        "R1/2 8.6,20 9.2,19.4 9.2,17.525 9.8,16.925 U1/1",
    ),
    ("nrst", "nrst", "top", "0.2", "C7/2 7.275,18.3"),
    (
        "nrstb",
        "nrst",
        "bottom",
        "0.2",
        "7.275,18.3 6.8,18.775 6.8,27.8 7.4,28.4 8,28.4",
    ),
    ("nrstc", "nrst", "top", "0.2", "8,28.4 8,22.6"),
    ("nrstd", "nrst", "bottom", "0.2", "8,22.6 8,16.8 8.8,16"),
    (
        "nrst1",
        "nrst",
        "top",
        "0.2",
        "8.8,16 8.8,15.575 9.4,14.975 U1/4",
    ),
    (
        "nrst2",
        "nrst",
        "bottom",
        "0.2",
        "8.8,16 9.3,15.5 9.3,1.5 10,0.8 14.05,0.8",
    ),
    ("nrst3", "nrst", "top", "0.2", "14.05,0.8 14.05,3.415 J1/3"),
    ("swdio", "swdio", "top", "0.2", "U1/19 13.2,16.275"),
    (
        "swdio1",
        "swdio",
        "bottom",
        "0.2",
        "13.2,16.275 13.2,11.6 10.4,8.8 10.4,6",
    ),
    (
        "swdio2",
        "swdio",
        "top",
        "0.2",
        "10.4,6 12.77,6 13.135,5.635 J1/2",
    ),
    ("swclk", "swclk", "top", "0.2", "U1/20 15.2,16.925"),
    (
        "swclk1",
        "swclk",
        "bottom",
        "0.2",
        "15.2,16.925 14.05,15.775 14.05,9.2",
    ),
    (
        "swclk2",
        "swclk",
        "top",
        "0.2",
        "14.05,9.2 14.05,6.585 J1/4",
    ),
    (
        "j1_v3",
        "rail:v3v3",
        "top",
        "0.2",
        "11.2,4 12.77,4 13.135,4.365 J1/1",
    ),
    ("j1_g", "rail:gnd", "top", "0.2", "J1/5 16.905,5 18.8,5"),
    ("u1_g", "rail:gnd", "top", "0.3", "U1/15 18,13.675"),
    (
        "u1_16",
        "rail:v3v3",
        "top",
        "0.3",
        "U1/16 19.2,14.325 19.65,13.875 C3/2",
    ),
    ("c3_v3", "rail:v3v3", "top", "0.3", "C3/2 21.225,13.875"),
    ("c3_g", "rail:gnd", "top", "0.3", "C3/1 21.225,12.325"),
    ("c6_v3", "rail:v3v3", "top", "0.4", "C6/1 21.975,19.05"),
    ("c6_g", "rail:gnd", "top", "0.4", "C6/2 21.975,20.95"),
    ("led1", "led1", "top", "0.2", "U1/18 U2/2"),
    (
        "led2",
        "led2",
        "top",
        "0.2",
        "U1/17 22.2,14.975 23.5,13.675 U2/5",
    ),
    ("u2_1", "rail:gnd", "top", "0.3", "U2/1 26.275,16.275"),
    ("u2_4", "rail:gnd", "top", "0.3", "U2/4 26.275,14.325"),
    ("u2_7", "rail:gnd", "top", "0.3", "U2/7 26.275,12.375"),
    ("led15", "led1_5v", "top", "0.2", "U2/3 27.7,14.975"),
    (
        "led15b",
        "led1_5v",
        "bottom",
        "0.2",
        "27.7,14.975 27.7,16.6 27.1,17.2 23.3,17.2 22.9,17.6 22.9,17.9 23.3,18.3 27.3,18.3 27.7,18.7 27.7,19.2",
    ),
    ("led15c", "led1_5v", "top", "0.2", "27.7,19.2 R2/1"),
    ("led25", "led2_5v", "top", "0.2", "U2/6 27.7,13.025"),
    ("led25b", "led2_5v", "bottom", "0.2", "27.7,13.025 27.7,8.6"),
    ("led25c", "led2_5v", "top", "0.2", "27.7,8.6 R3/1"),
    (
        "out1",
        "out1",
        "top",
        "0.2",
        "R2/2 25.65,20.275 25.65,21.1 26.475,21.925 36.4,21.925 37,21.325 37,14.33 37.6,13.73 J2/3",
    ),
    (
        "out2",
        "out2",
        "top",
        "0.2",
        "R3/2 24.575,6.5 25.2,5.875 36.4,5.875 37,6.475 37,10.59 37.6,11.19 J2/4",
    ),
    ("u2_9", "rail:gnd", "top", "0.3", "U2/9 32.6,13.025"),
    ("u2_10", "rail:v5v", "top", "0.3", "U2/10 33.4,13.675"),
    ("u2_12", "rail:gnd", "top", "0.3", "U2/12 32.6,14.975"),
    ("u2_13", "rail:v5v", "top", "0.3", "U2/13 C5/1"),
    ("u2_14", "rail:v5v", "top", "0.3", "U2/14 32,16.275"),
    ("c5_v5", "rail:v5v", "top", "0.3", "C5/1 34.875,15.625"),
    ("c5_g", "rail:gnd", "top", "0.3", "C5/2 34.875,17.175"),
    (
        "u3_3",
        "rail:v5v",
        "top",
        "0.4",
        "U3/3 11,25 11.95,24.05 C1/1",
    ),
    ("c1_v5", "rail:v5v", "top", "0.4", "C1/1 13.975,24.05"),
    ("c1_g", "rail:gnd", "top", "0.4", "C1/2 13.975,25.95"),
    ("u3_1", "rail:gnd", "top", "0.4", "U3/1 5.925,25.95"),
    ("u3_2", "rail:v3v3", "top", "0.4", "U3/2 C2/1"),
    ("c2_v3", "rail:v3v3", "top", "0.4", "C2/1 3.5,22.3"),
    ("c2_g", "rail:gnd", "top", "0.4", "C2/2 3.5,26.7"),
    ("a1", "swdio", "top", "0.2", "U1/19 18.6,16.275"),
    ("a2", "swclk", "top", "0.2", "U1/20 18.6,16.925"),
    ("a3", "boot0", "top", "0.2", "U1/1 12.6,16.925"),
    ("a4", "nrst", "top", "0.2", "U1/4 12.6,14.975"),
    ("a5", "rail:v3v3", "top", "0.2", "U1/5 12.6,14.325"),
    ("a6", "led2", "top", "0.2", "U1/17 15.4,14.975"),
    ("a7", "led1", "top", "0.2", "U1/18 15.4,15.625"),
    ("a8", "led1_5v", "top", "0.2", "R2/1 26.225,17.6"),
    ("a9", "led2_5v", "top", "0.2", "R3/1 26.225,10.2"),
    ("a10", "out2", "top", "0.2", "R3/2 24.575,10.2"),
];

/// The faults mended, one `board` command each where DRC's own fix gives
/// one: the vias moved off, the designators where DRC says there is room,
/// NRST round U3, LED1_5V over one plane, OUT1 into its pad straight, the
/// stubs deleted, and three capacitors moved nearer the pins they serve.
const REPAIRS: &[&str] = &[
    "via move lights g_c7 --to 4.5,17",
    "via move lights g_r1 --to 4.5,20",
    "via move lights g_u1 --to 18.4,13.675",
    "via move lights v_c3 --to 21.9,13.875",
    "via move lights g_c3 --to 21.9,12.325",
    "via move lights v_c6 --to 22.7,19.05",
    "via move lights g_c6 --to 22.7,20.95",
    "via move lights g_u2_1 --to 26.9,16.275",
    "via move lights g_u2_4 --to 26.9,14.325",
    "via move lights g_u2_7 --to 26.9,12.375",
    "via move lights v_u2_14 --to 32.6,16.275",
    "via move lights v_c5 --to 35.4,15.625",
    "via move lights g_c5 --to 35.4,17.175",
    "via move lights v_c1 --to 14.7,24.05",
    "via move lights g_c1 --to 14.7,25.95",
    "via move lights g_u3 --to 5.5,25.95",
    "via move lights g_c2 --to 3.5,27.2",
    "place lights J2 --ref-at 0,-5.585001 --ref-rotation 0",
    "place lights U3 --ref-at 2.600001,2.862501 --ref-rotation 90",
    "place lights C6 --ref-at 0,2.337501 --ref-rotation 270",
    "place lights C7 --ref-at 2.8375,1.400001 --ref-rotation 0",
    "place lights U1 --ref-at 0,4.050001 --ref-rotation 0",
    "place lights C3 --ref-at 2.150001,0 --ref-rotation 270",
    "place lights R1 --ref-at 0,1.4 --ref-rotation 0",
    "place lights R2 --ref-at 0,1.400001 --ref-rotation 180",
    "place lights R3 --ref-at 0,1.400001 --ref-rotation 180",
    "track delete lights nrst nrstb nrstc nrstd",
    "via delete lights n1 n2 n3",
    "track add lights --net nrst --layer top --width 0.2mm --path C7/2 8.2,17 8.8,16.4 8.8,16 --id nrst",
    "track edit lights led15b --path 27.7,14.975 27.7,19.2",
    "track edit lights out1 --path R2/2 24.575,21.3 25.2,21.925 36.4,21.925 37,21.325 37,14.33 37.6,13.73 J2/3",
    "track delete lights a1 a2 a3 a4 a5 a6 a7 a8 a9 a10",
    // Two capacitors nearer the pins they serve, for lint (#2787).
    "place lights C3 --at 20.1,13.1",
    "via move lights g_c3 --to 21.5,12.325",
    "track edit lights c3_g --path C3/1 21.5,12.325",
    "track edit lights c3_v3 --path C3/2 21.9,13.875",
    "track edit lights u1_16 --path U1/16 18.8,14.325 19.25,13.875 C3/2",
    "place lights C1 --at 12.2,25",
    "via move lights v_c1 --to 13.5,24.05",
    "via move lights g_c1 --to 13.5,25.95",
    "track edit lights c1_v5 --path C1/1 13.5,24.05",
    "track edit lights c1_g --path C1/2 13.5,25.95",
    "track edit lights u3_3 --path U3/3 10.3,25 11.25,24.05 C1/1",
    // The buffer's own beside its pin, on one layer. C6's loop stays too
    // long for lint: the pin it serves has C3 beside it (#2872).
    "track edit lights u2_13 --path U2/13 32.25,15.625 32.6,15.975 32.6,16.275",
    "via move lights v_c5 --to 35.4,16.275",
    "via move lights g_c5 --to 35.4,17.825",
    "place lights C5 --at 34,17.05 --ref-at 2.7,0",
    "track edit lights c5_v5 --path C5/1 35.4,16.275",
    "track edit lights c5_g --path C5/2 35.4,17.825",
    "track edit lights u2_14 --path U2/14 32.6,16.275 C5/1",
];

/// A line's words, `'` and `"` holding one together.
fn words(line: &str) -> Vec<String> {
    let mut out = vec!["board".to_owned()];
    let (mut word, mut quote) = (String::new(), None);
    for c in line.chars() {
        match quote {
            Some(q) if c == q => quote = None,
            None if c == '\'' || (c == '"' && word.is_empty()) => quote = Some(c),
            None if c == ' ' => out.push(std::mem::take(&mut word)),
            _ => word.push(c),
        }
    }
    out.push(word);
    out
}

fn point(p: &str) -> serde_json::Value {
    match p.split_once(',') {
        Some((x, y)) => json!([x, y]),
        None => json!(p),
    }
}

/// The board with its faults, after `dogfood::script()`. Its errors need
/// `--allow-errors`, which `dogfood::made` gives.
pub fn script() -> Vec<Vec<String>> {
    let mut out = placed();
    let vias: Vec<_> = (VIAS.iter())
        .map(|(id, net, at)| json!({"id": id, "net": net, "at": point(at)}))
        .collect();
    let tracks: Vec<_> = (TRACKS.iter())
        .map(|(id, net, layer, width, path)| {
            json!({"id": id, "net": net, "layer": layer, "width": width,
                "path": path.split(' ').map(point).collect::<Vec<_>>()})
        })
        .collect();
    for (what, ops) in [("via", json!(vias)), ("track", json!(tracks))] {
        out.push(words(&format!("{what} add {BOARD} --ops '{ops}'")));
    }
    out
}

/// The board with its parts, planes and text and no via or track.
pub fn placed() -> Vec<Vec<String>> {
    LAID.iter().map(|l| words(l)).collect()
}

/// The commands that mend it, none needing `--allow-errors`.
pub fn repairs() -> Vec<Vec<String>> {
    REPAIRS.iter().map(|l| words(l)).collect()
}
