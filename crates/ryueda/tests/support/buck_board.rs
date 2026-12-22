//! The buck supply's board (design 924, plan 7.G): the board writes
//! agent round `buck-1` gave through the CLI, in order, as
//! `scripts/board-round/fixture.py` took them from its call log (undone
//! writes left out, every ID the round was answered pinned with `--id`).
//! Replayed after `buck::script()` and `buck_parts::script()`, the board
//! is four layers on `jlc-4l` with a ground plane and pours, DRC clean,
//! and exports. U1's five thermal vias in its exposed pad were
//! drc_via_in_pad (#1475: written with --allow-errors and waived, appended
//! by hand) until ryueda 16.A, whose `filled` default on jlc-4l lets vias
//! wholly in a pad in; the waivers went, and the manifest lists the vias. Change it by running a round again, not
//! by hand.
//! Ryueda 16.B (silk rules): where a designator then sat on a pad, a via,
//! another's silk, the outline or under a part, the board's last writes
//! move it to the first fix `board drc` gave (one at a time, checked
//! again after each), or hide it where DRC found no room; writes it
//! refused before those moves take `--allow-errors`.
//! Its designators are 1 mm, jlc-4l's least height (`silk_text_small`):
//! the round wrote 0.8 mm.

#![allow(dead_code)]

/// The board's ID.
pub const BOARD: &str = "mi637mewmf";

/// The board's commands, in the order the round gave them.
pub fn script() -> Vec<Vec<String>> {
    let commands: &[&[&str]] = &[
        &[
            "board",
            "create",
            "--design",
            "supply",
            "--preset",
            "jlc-4l",
            "--rect",
            "32,26",
            "buck",
            "--id",
            "mi637mewmf",
        ],
        &[
            "board",
            "rules",
            "set",
            "buck",
            "--class",
            "power",
            "track_width=1mm",
            "clearance=0.2mm",
        ],
        // 16.B: a designator sits on a pad until the moves at the end (silk_over_pad)
        &[
            "board",
            "place",
            "buck",
            "--ops",
            "[{\"ref\": \"U1\", \"at\": [\"14mm\", \"9mm\"], \"rotation\": \"0\"}, {\"ref\": \"C7\", \"at\": [\"14mm\", \"12.3mm\"], \"rotation\": \"0\", \"constraints\": [{\"near\": \"U1/1\", \"within\": \"3mm\"}]}, {\"ref\": \"D1\", \"at\": [\"15.5mm\", \"14.4mm\"], \"rotation\": \"180\"}, {\"ref\": \"L1\", \"at\": [\"22.6mm\", \"11.3mm\"], \"rotation\": \"0\"}, {\"ref\": \"C3\", \"at\": [\"9.4mm\", \"11.6mm\"], \"rotation\": \"270\"}, {\"ref\": \"C2\", \"at\": [\"7.4mm\", \"11.6mm\"], \"rotation\": \"90\"}, {\"ref\": \"C1\", \"at\": [\"5.3mm\", \"11.6mm\"], \"rotation\": \"90\"}, {\"ref\": \"C4\", \"at\": [\"8.3mm\", \"6.5mm\"], \"rotation\": \"0\"}, {\"ref\": \"R22\", \"at\": [\"8.3mm\", \"8.0mm\"], \"rotation\": \"0\"}, {\"ref\": \"J5\", \"at\": [\"2mm\", \"9mm\"], \"rotation\": \"0\"}, {\"ref\": \"C6\", \"at\": [\"19.4mm\", \"7.3mm\"], \"rotation\": \"0\"}, {\"ref\": \"C5\", \"at\": [\"22.4mm\", \"7.3mm\"], \"rotation\": \"0\"}, {\"ref\": \"R9\", \"at\": [\"16.6mm\", \"4.8mm\"], \"rotation\": \"90\", \"constraints\": [{\"near\": \"U1/5\", \"within\": \"3.5mm\"}]}, {\"ref\": \"R8\", \"at\": [\"19.4mm\", \"4.8mm\"], \"rotation\": \"0\", \"constraints\": [{\"near\": \"U1/5\", \"within\": \"4mm\"}]}, {\"ref\": \"R7\", \"at\": [\"22.4mm\", \"4.8mm\"], \"rotation\": \"0\"}, {\"ref\": \"R1\", \"at\": [\"25.0mm\", \"7.0mm\"], \"rotation\": \"90\"}, {\"ref\": \"C8\", \"at\": [\"27.6mm\", \"11.0mm\"], \"rotation\": \"270\"}, {\"ref\": \"C9\", \"at\": [\"30.0mm\", \"11.0mm\"], \"rotation\": \"270\"}, {\"ref\": \"J4\", \"at\": [\"30.4mm\", \"5.0mm\"], \"rotation\": \"0\", \"constraints\": [{\"edge\": \"right\", \"within\": \"1mm\"}]}, {\"ref\": \"TP3\", \"at\": [\"2.5mm\", \"2.5mm\"], \"rotation\": \"0\"}]",
            "--allow-errors",
        ],
        &[
            "board",
            "edit",
            "buck",
            "--outline",
            "{\"start\":[\"0mm\",\"0mm\"],\"edges\":[{\"type\":\"line\",\"to\":[\"32mm\",\"0mm\"]},{\"type\":\"line\",\"to\":[\"32mm\",\"17mm\"]},{\"type\":\"line\",\"to\":[\"0mm\",\"17mm\"]},{\"type\":\"line\",\"to\":[\"0mm\",\"0mm\"]}]}",
        ],
        &[
            "board",
            "pour",
            "add",
            "buck",
            "--ops",
            "[{\"id\":\"gnd_in1\",\"net\":\"rail:gnd\",\"layer\":\"in1\",\"whole\":true,\"priority\":0},{\"id\":\"gnd_top\",\"net\":\"rail:gnd\",\"layer\":\"top\",\"whole\":true,\"priority\":0},{\"id\":\"v5v_top\",\"net\":\"rail:v5v\",\"layer\":\"top\",\"priority\":2,\"connect\":\"solid\",\"rect\":[\"4.3mm\",\"8.95mm\",\"12.25mm\",\"11.4mm\"]},{\"id\":\"ph_top\",\"net\":\"ph\",\"layer\":\"top\",\"priority\":2,\"connect\":\"solid\",\"contour\":{\"start\":[\"14.3mm\",\"11.7mm\"],\"edges\":[{\"type\":\"line\",\"to\":[\"15.7mm\",\"11.7mm\"]},{\"type\":\"line\",\"to\":[\"15.7mm\",\"10.45mm\"]},{\"type\":\"line\",\"to\":[\"21.8mm\",\"10.45mm\"]},{\"type\":\"line\",\"to\":[\"21.8mm\",\"15.4mm\"]},{\"type\":\"line\",\"to\":[\"15.0mm\",\"15.4mm\"]},{\"type\":\"line\",\"to\":[\"15.0mm\",\"13.1mm\"]},{\"type\":\"line\",\"to\":[\"14.3mm\",\"13.1mm\"]},{\"type\":\"line\",\"to\":[\"14.3mm\",\"11.7mm\"]}]}},{\"id\":\"v3v3_top\",\"net\":\"rail:v3v3\",\"layer\":\"top\",\"priority\":2,\"connect\":\"solid\",\"contour\":{\"start\":[\"23.4mm\",\"13.9mm\"],\"edges\":[{\"type\":\"line\",\"to\":[\"26.2mm\",\"13.9mm\"]},{\"type\":\"line\",\"to\":[\"26.2mm\",\"10.4mm\"]},{\"type\":\"line\",\"to\":[\"31.7mm\",\"10.4mm\"]},{\"type\":\"line\",\"to\":[\"31.7mm\",\"1.2mm\"]},{\"type\":\"line\",\"to\":[\"22.75mm\",\"1.2mm\"]},{\"type\":\"line\",\"to\":[\"22.75mm\",\"5.45mm\"]},{\"type\":\"line\",\"to\":[\"26.0mm\",\"5.45mm\"]},{\"type\":\"line\",\"to\":[\"26.0mm\",\"8.6mm\"]},{\"type\":\"line\",\"to\":[\"23.4mm\",\"8.6mm\"]},{\"type\":\"line\",\"to\":[\"23.4mm\",\"13.9mm\"]}]}}]",
        ],
        &[
            "board",
            "pour",
            "edit",
            "buck",
            "gnd_top",
            "--connect",
            "solid",
        ],
        &[
            "board",
            "via",
            "add",
            "buck",
            "--net",
            "buck_en",
            "--at",
            "10.05,8.2",
            "--diameter",
            "0.6mm",
            "--drill",
            "0.3mm",
            "--id",
            "i3qp7lu3n5",
        ],
        &[
            "board",
            "track",
            "add",
            "buck",
            "--ops",
            "[{\"net\":\"boot\",\"layer\":\"top\",\"width\":\"0.25mm\",\"path\":[\"U1/1\",[\"12.4mm\",\"10.905mm\"],[\"13.225mm\",\"11.73mm\"],\"C7/1\"],\"id\":\"bjp6knfuuh\"},{\"net\":\"ss\",\"layer\":\"top\",\"width\":\"0.25mm\",\"path\":[\"U1/4\",[\"10.2mm\",\"7.095mm\"],\"C4/2\"],\"id\":\"ne6fzro7zc\"},{\"net\":\"buck_en\",\"layer\":\"top\",\"width\":\"0.25mm\",\"path\":[\"U1/3\",[\"10.05mm\",\"8.2mm\"],\"R22/2\"],\"id\":\"uflewxgnlt\"},{\"net\":\"comp\",\"layer\":\"top\",\"width\":\"0.25mm\",\"path\":[\"U1/6\",[\"18.0mm\",\"8.365mm\"],[\"18.3mm\",\"8.15mm\"],[\"20.175mm\",\"8.15mm\"],\"C6/2\",\"C5/1\"],\"id\":\"5d5zfq2aya\"},{\"net\":\"n_c5_2\",\"layer\":\"top\",\"width\":\"0.25mm\",\"path\":[\"C5/2\",[\"24.5mm\",\"7.3mm\"],\"R1/2\"],\"id\":\"ci42iw6dgi\"},{\"net\":\"vsns\",\"layer\":\"top\",\"width\":\"0.25mm\",\"path\":[\"U1/5\",[\"16.6mm\",\"6.5mm\"],\"R9/2\",\"R8/1\"],\"id\":\"oi325vewri\"},{\"net\":\"n_r7_1\",\"layer\":\"top\",\"width\":\"0.25mm\",\"path\":[\"R8/2\",\"R7/1\"],\"id\":\"m4nmut3ikf\"},{\"net\":\"rail:gnd\",\"layer\":\"top\",\"width\":\"1mm\",\"path\":[\"U1/7\",\"U1/9\"],\"id\":\"onzvuzygf4\"},{\"net\":\"buck_en\",\"layer\":\"bottom\",\"width\":\"0.25mm\",\"path\":[[\"10.05mm\",\"8.2mm\"],[\"9.1mm\",\"7.25mm\"],[\"3.2mm\",\"7.25mm\"],\"J5/2\"],\"id\":\"yimbvohl26\"}]",
        ],
        &[
            "board",
            "via",
            "add",
            "buck",
            // Thermal vias in U1's exposed pad: drc_via_in_pad (#1475), waived
            // at the end; without --allow-errors the write is refused.
            "--allow-errors",
            "--ops",
            "[{\"net\":\"rail:gnd\",\"at\":[\"14mm\",\"9mm\"],\"id\":\"s2nprkujsp\"},{\"net\":\"rail:gnd\",\"at\":[\"13.4mm\",\"9.8mm\"],\"id\":\"rbnbbhnugk\"},{\"net\":\"rail:gnd\",\"at\":[\"14.6mm\",\"9.8mm\"],\"id\":\"cuf6bddyt2\"},{\"net\":\"rail:gnd\",\"at\":[\"13.4mm\",\"8.2mm\"],\"id\":\"qrceihqibd\"},{\"net\":\"rail:gnd\",\"at\":[\"14.6mm\",\"8.2mm\"],\"id\":\"zbwyrzvgke\"},{\"net\":\"rail:gnd\",\"at\":[\"5.3mm\",\"13.6mm\"],\"id\":\"eqp436vur5\"},{\"net\":\"rail:gnd\",\"at\":[\"7.4mm\",\"13.6mm\"],\"id\":\"5qoffkni6n\"},{\"net\":\"rail:gnd\",\"at\":[\"9.4mm\",\"13.5mm\"],\"id\":\"76in73x754\"},{\"net\":\"rail:gnd\",\"at\":[\"11.5mm\",\"14.4mm\"],\"id\":\"h4azrrzccd\"},{\"net\":\"rail:gnd\",\"at\":[\"11.5mm\",\"13.4mm\"],\"id\":\"posurogaqo\"},{\"net\":\"rail:gnd\",\"at\":[\"6.4mm\",\"6.5mm\"],\"id\":\"wpvbgjqi3y\"},{\"net\":\"rail:gnd\",\"at\":[\"6.4mm\",\"8.0mm\"],\"id\":\"2cakkkl6es\"},{\"net\":\"rail:gnd\",\"at\":[\"18.6mm\",\"6.25mm\"],\"id\":\"avlfvwikyv\"},{\"net\":\"rail:gnd\",\"at\":[\"16.6mm\",\"3.0mm\"],\"id\":\"yhtpzuwyfc\"},{\"net\":\"rail:gnd\",\"at\":[\"24.0mm\",\"6.2mm\"],\"id\":\"6cmvz32tur\"},{\"net\":\"rail:gnd\",\"at\":[\"27.6mm\",\"14.0mm\"],\"id\":\"duagghvoak\"},{\"net\":\"rail:gnd\",\"at\":[\"30.0mm\",\"14.0mm\"],\"id\":\"mz4bbfdfwu\"},{\"net\":\"rail:gnd\",\"at\":[\"4.0mm\",\"2.5mm\"],\"id\":\"2gpn6wvatz\"}]",
        ],
        &[
            "board",
            "edit",
            "buck",
            "--outline",
            "{\"start\":[\"0mm\",\"0mm\"],\"edges\":[{\"type\":\"line\",\"to\":[\"32mm\",\"0mm\"]},{\"type\":\"line\",\"to\":[\"32mm\",\"16mm\"]},{\"type\":\"line\",\"to\":[\"0mm\",\"16mm\"]},{\"type\":\"line\",\"to\":[\"0mm\",\"0mm\"]}]}",
        ],
        &[
            "board",
            "place",
            "buck",
            "C1",
            "--ref-at",
            "0,3.2mm",
            "--ref-rotation",
            "0",
        ],
        // 16.B: a designator sits on a pad until the moves at the end (silk_over_pad)
        &[
            "board",
            "place",
            "buck",
            "--ops",
            "[{\"ref\": \"C1\", \"fields\": {\"reference\": {\"at\": [\"3.2mm\", \"0.0mm\"], \"rotation\": \"270\", \"size\": [\"1mm\", \"1mm\"]}}}, {\"ref\": \"C2\", \"fields\": {\"reference\": {\"at\": [\"3.2mm\", \"0.0mm\"], \"rotation\": \"270\", \"size\": [\"1mm\", \"1mm\"]}}}, {\"ref\": \"C3\", \"fields\": {\"reference\": {\"at\": [\"-3.2mm\", \"-0.0mm\"], \"rotation\": \"90\", \"size\": [\"1mm\", \"1mm\"]}}}, {\"ref\": \"R22\", \"fields\": {\"reference\": {\"at\": [\"0.0mm\", \"1.1mm\"], \"rotation\": \"0\", \"size\": [\"1mm\", \"1mm\"]}}}, {\"ref\": \"C4\", \"fields\": {\"reference\": {\"at\": [\"0.0mm\", \"-1.2mm\"], \"rotation\": \"0\", \"size\": [\"1mm\", \"1mm\"]}}}, {\"ref\": \"U1\", \"fields\": {\"reference\": {\"at\": [\"0.0mm\", \"-3.1mm\"], \"rotation\": \"0\", \"size\": [\"1mm\", \"1mm\"]}}}, {\"ref\": \"C7\", \"fields\": {\"reference\": {\"at\": [\"-2.2mm\", \"0.2mm\"], \"rotation\": \"0\", \"size\": [\"1mm\", \"1mm\"]}}}, {\"ref\": \"D1\", \"fields\": {\"reference\": {\"at\": [\"0.0mm\", \"-0.0mm\"], \"rotation\": \"180\", \"size\": [\"1mm\", \"1mm\"]}}}, {\"ref\": \"R8\", \"fields\": {\"reference\": {\"at\": [\"0.0mm\", \"-1.1mm\"], \"rotation\": \"0\", \"size\": [\"1mm\", \"1mm\"]}}}, {\"ref\": \"R7\", \"fields\": {\"reference\": {\"at\": [\"0.0mm\", \"-1.1mm\"], \"rotation\": \"0\", \"size\": [\"1mm\", \"1mm\"]}}}, {\"ref\": \"R9\", \"fields\": {\"reference\": {\"at\": [\"-0.0mm\", \"1.4mm\"], \"rotation\": \"270\", \"size\": [\"1mm\", \"1mm\"]}}}, {\"ref\": \"C6\", \"fields\": {\"reference\": {\"at\": [\"0.5mm\", \"-1.2mm\"], \"rotation\": \"0\", \"size\": [\"1mm\", \"1mm\"]}}}, {\"ref\": \"C5\", \"fields\": {\"reference\": {\"at\": [\"0.0mm\", \"-1.2mm\"], \"rotation\": \"0\", \"size\": [\"1mm\", \"1mm\"]}}}, {\"ref\": \"R1\", \"fields\": {\"reference\": {\"at\": [\"0.0mm\", \"-1.4mm\"], \"rotation\": \"270\", \"size\": [\"1mm\", \"1mm\"]}}}, {\"ref\": \"C8\", \"fields\": {\"reference\": {\"at\": [\"-4.1mm\", \"-0.0mm\"], \"rotation\": \"90\", \"size\": [\"1mm\", \"1mm\"]}}}, {\"ref\": \"C9\", \"fields\": {\"reference\": {\"at\": [\"-4.1mm\", \"-0.0mm\"], \"rotation\": \"90\", \"size\": [\"1mm\", \"1mm\"]}}}, {\"ref\": \"J4\", \"fields\": {\"reference\": {\"at\": [\"-2.0mm\", \"-1.3mm\"], \"rotation\": \"0\", \"size\": [\"1mm\", \"1mm\"]}}}, {\"ref\": \"TP3\", \"fields\": {\"reference\": {\"at\": [\"0.0mm\", \"1.5mm\"], \"rotation\": \"0\", \"size\": [\"1mm\", \"1mm\"]}}}, {\"ref\": \"J5\", \"fields\": {\"reference\": {\"at\": [\"0.2mm\", \"2.3mm\"], \"rotation\": \"0\", \"size\": [\"1mm\", \"1mm\"]}}}, {\"ref\": \"L1\", \"fields\": {\"reference\": {\"at\": [\"0.0mm\", \"3.3mm\"], \"rotation\": \"0\", \"size\": [\"1mm\", \"1mm\"]}}}]",
            "--allow-errors",
        ],
        &[
            "board",
            "place",
            "buck",
            "--ops",
            "[{\"ref\": \"C1\", \"fields\": {\"reference\": {\"at\": [\"3.2mm\", \"0.5mm\"], \"rotation\": \"270\", \"size\": [\"1mm\", \"1mm\"]}}}, {\"ref\": \"C2\", \"fields\": {\"reference\": {\"at\": [\"3.2mm\", \"0.0mm\"], \"rotation\": \"270\", \"size\": [\"1mm\", \"1mm\"]}}}, {\"ref\": \"C3\", \"fields\": {\"reference\": {\"at\": [\"-3.2mm\", \"0.6mm\"], \"rotation\": \"90\", \"size\": [\"1mm\", \"1mm\"]}}}, {\"ref\": \"R22\", \"fields\": {\"reference\": {\"at\": [\"0.0mm\", \"1.1mm\"], \"rotation\": \"0\", \"size\": [\"1mm\", \"1mm\"]}}}, {\"ref\": \"C4\", \"fields\": {\"reference\": {\"at\": [\"0.0mm\", \"-1.2mm\"], \"rotation\": \"0\", \"size\": [\"1mm\", \"1mm\"]}}}, {\"ref\": \"U1\", \"fields\": {\"reference\": {\"at\": [\"-0.4mm\", \"-3.0mm\"], \"rotation\": \"0\", \"size\": [\"1mm\", \"1mm\"]}}}, {\"ref\": \"C7\", \"fields\": {\"reference\": {\"at\": [\"-2.2mm\", \"0.2mm\"], \"rotation\": \"0\", \"size\": [\"1mm\", \"1mm\"]}}}, {\"ref\": \"D1\", \"fields\": {\"reference\": {\"at\": [\"0.0mm\", \"-0.0mm\"], \"rotation\": \"180\", \"size\": [\"1mm\", \"1mm\"]}}}, {\"ref\": \"R8\", \"fields\": {\"reference\": {\"at\": [\"0.0mm\", \"-1.1mm\"], \"rotation\": \"0\", \"size\": [\"1mm\", \"1mm\"]}}}, {\"ref\": \"R7\", \"fields\": {\"reference\": {\"at\": [\"0.0mm\", \"-1.1mm\"], \"rotation\": \"0\", \"size\": [\"1mm\", \"1mm\"]}}}, {\"ref\": \"R9\", \"fields\": {\"reference\": {\"at\": [\"-0.2mm\", \"1.7mm\"], \"rotation\": \"270\", \"size\": [\"1mm\", \"1mm\"]}}}, {\"ref\": \"C6\", \"fields\": {\"reference\": {\"at\": [\"0.5mm\", \"-1.2mm\"], \"rotation\": \"0\", \"size\": [\"1mm\", \"1mm\"]}}}, {\"ref\": \"C5\", \"fields\": {\"reference\": {\"at\": [\"0.0mm\", \"-1.2mm\"], \"rotation\": \"0\", \"size\": [\"1mm\", \"1mm\"]}}}, {\"ref\": \"R1\", \"fields\": {\"reference\": {\"at\": [\"0.0mm\", \"-1.4mm\"], \"rotation\": \"270\", \"size\": [\"1mm\", \"1mm\"]}}}, {\"ref\": \"C8\", \"fields\": {\"reference\": {\"at\": [\"-4.1mm\", \"-0.0mm\"], \"rotation\": \"90\", \"size\": [\"1mm\", \"1mm\"]}}}, {\"ref\": \"C9\", \"fields\": {\"reference\": {\"at\": [\"-4.1mm\", \"-0.0mm\"], \"rotation\": \"90\", \"size\": [\"1mm\", \"1mm\"]}}}, {\"ref\": \"J4\", \"fields\": {\"reference\": {\"at\": [\"-2.0mm\", \"-1.3mm\"], \"rotation\": \"0\", \"size\": [\"1mm\", \"1mm\"]}}}, {\"ref\": \"TP3\", \"fields\": {\"reference\": {\"at\": [\"0.0mm\", \"1.5mm\"], \"rotation\": \"0\", \"size\": [\"1mm\", \"1mm\"]}}}, {\"ref\": \"J5\", \"fields\": {\"reference\": {\"at\": [\"0.2mm\", \"2.3mm\"], \"rotation\": \"0\", \"size\": [\"1mm\", \"1mm\"]}}}, {\"ref\": \"L1\", \"fields\": {\"reference\": {\"at\": [\"0.0mm\", \"3.3mm\"], \"rotation\": \"0\", \"size\": [\"1mm\", \"1mm\"]}}}]",
        ],
        // U1/9's thermal vias lie wholly in the exposed pad, which jlc-4l
        // fills and caps (ryueda 16.A's `via_in_pad` rule, `filled`): no
        // finding, nothing to waive; the export's manifest lists them.
        // 16.B: each designator DRC found on a pad, a via, another's silk,
        // the outline or under a part, moved by the first of its fixes
        // (`board drc`'s `details.fixes[0]`), one at a time.
        &[
            "board",
            "place",
            "buck",
            "C6",
            "--ref-at",
            "5.337501,-3.900001",
            "--ref-rotation",
            "0",
        ],
        &[
            "board",
            "place",
            "buck",
            "C5",
            "--ref-at",
            "3.837501,-2.400001",
            "--ref-rotation",
            "0",
        ],
        &[
            "board",
            "place",
            "buck",
            "C4",
            "--ref-at",
            "0,-1.400001",
            "--ref-rotation",
            "0",
        ],
        &[
            "board",
            "place",
            "buck",
            "C7",
            "--ref-at",
            "2.8375,0",
            "--ref-rotation",
            "0",
        ],
        &[
            "board",
            "place",
            "buck",
            "R1",
            "--ref-at",
            "0,-1.9625",
            "--ref-rotation",
            "270",
        ],
        &[
            "board",
            "place",
            "buck",
            "R22",
            "--ref-at",
            "2.900001,-3.525",
            "--ref-rotation",
            "90",
        ],
        &[
            "board",
            "place",
            "buck",
            "R7",
            "--ref-at",
            "0,-2.0875",
            "--ref-rotation",
            "90",
        ],
        &[
            "board",
            "place",
            "buck",
            "R8",
            "--ref-at",
            "0,-1.400001",
            "--ref-rotation",
            "0",
        ],
        &[
            "board",
            "place",
            "buck",
            "R9",
            "--ref-at",
            "0,2.0875",
            "--ref-rotation",
            "270",
        ],
        &[
            "board",
            "place",
            "buck",
            "C3",
            "--ref-at",
            "4.400001,-4.337501",
            "--ref-rotation",
            "90",
        ],
        &[
            "board",
            "place",
            "buck",
            "D1",
            "--ref-at",
            "5.2375,0",
            "--ref-rotation",
            "180",
        ],
        &[
            "board",
            "place",
            "buck",
            "C9",
            "--ref-at",
            "2.975001,0",
            "--ref-rotation",
            "90",
        ],
        // 16.D (smd_entry, smd_to_corner): each track that met its pad at
        // an angle, or bent within 0.2 mm of it, re-pathed to leave along
        // the pad's axis and bend 0.2 mm or more out.
        &[
            "board",
            "track",
            "edit",
            "buck",
            "ne6fzro7zc",
            "--path",
            "U1/4",
            "10.2,7.095",
            "9.8,6.5",
            "C4/2",
        ],
        &[
            "board",
            "track",
            "edit",
            "buck",
            "uflewxgnlt",
            "--path",
            "R22/2",
            "9.85,8",
            "10.05,8.2",
            "10.25,8.365",
            "U1/3",
        ],
        &[
            "board",
            "track",
            "edit",
            "buck",
            "oi325vewri",
            "--path",
            "U1/5",
            "16.65,6.5",
            "16.6,6.45",
            "R9/2",
            "17.4,5.625",
            "17.775,5.25",
            "17.775,4.8",
            "R8/1",
        ],
        &[
            "board",
            "track",
            "edit",
            "buck",
            "ci42iw6dgi",
            "--path",
            "C5/2",
            "24,7.3",
            "24.4,6.9",
            "25,6.9",
            "R1/2",
        ],
        &[
            "board",
            "track",
            "edit",
            "buck",
            "bjp6knfuuh",
            "--path",
            "U1/1",
            "12.505,10.905",
            "13.225,11.625",
            "C7/1",
        ],
        // 16.D (smd_neck): the 1 mm GND track from U1/7 (a 0.6 mm pin
        // between U1/6 and U1/8, which class power's 1 mm can't enter
        // without a neck) to the exposed pad, redundant with the top pour
        // that joins U1/7 already: deleted. It held 22.B's off-centre
        // warning; the RP2040's and the breakout's still give one.
        &["board", "track", "delete", "buck", "onzvuzygf4"],
        // 16.D (smd_to_plane): a filled via in each ground capacitor's own
        // pad, which jlc-4l fills and caps as it does U1's exposed pad.
        &[
            "board",
            "via",
            "add",
            "buck",
            "--net",
            "rail:gnd",
            "--at",
            "5.3,12.55",
            "--id",
            "c1padvia",
        ],
        &[
            "board",
            "via",
            "add",
            "buck",
            "--net",
            "rail:gnd",
            "--at",
            "7.4,12.55",
            "--id",
            "c2padvia",
        ],
        &[
            "board",
            "via",
            "add",
            "buck",
            "--net",
            "rail:gnd",
            "--at",
            "9.4,12.375",
            "--id",
            "c3padvia",
        ],
        &[
            "board",
            "via",
            "add",
            "buck",
            "--net",
            "rail:gnd",
            "--at",
            "7.525,6.5",
            "--id",
            "c4padvia",
        ],
        &[
            "board",
            "via",
            "add",
            "buck",
            "--net",
            "rail:gnd",
            "--at",
            "18.625,7.3",
            "--id",
            "c6padvia",
        ],
        &[
            "board",
            "via",
            "add",
            "buck",
            "--net",
            "rail:gnd",
            "--at",
            "27.6,12.475",
            "--id",
            "c8padvia",
        ],
        &[
            "board",
            "via",
            "add",
            "buck",
            "--net",
            "rail:gnd",
            "--at",
            "30,12.475",
            "--id",
            "c9padvia",
        ],
    ];
    commands
        .iter()
        .map(|c| c.iter().map(|s| (*s).to_owned()).collect())
        .collect()
}

/// The buck edited after a commit (plan 14.B), for the diff and compare
/// goldens and the window's compare tests: TP3 moved 2 mm right, the boot
/// track widened, a ground via added and the enable via removed. Each is
/// an agent's command; [`pour_net_edit`] is the one edit no command makes.
pub fn edits() -> Vec<Vec<String>> {
    let commands: &[&[&str]] = &[
        // 15.A: via 2gpn6wvatz in TP3/1 until TP3 moves on (drc_via_in_pad)
        &[
            "board",
            "place",
            BOARD,
            "TP3",
            "--at",
            "4.5,2.5",
            "--allow-errors",
        ],
        &[
            "board",
            "track",
            "edit",
            BOARD,
            "bjp6knfuuh",
            "--width",
            "0.3mm",
        ],
        &[
            "board", "via", "add", BOARD, "--net", "rail:gnd", "--at", "3,14",
        ],
        &["board", "via", "delete", BOARD, "i3qp7lu3n5"],
    ];
    commands
        .iter()
        .map(|c| c.iter().map(|s| (*s).to_owned()).collect())
        .collect()
}

/// The `v3v3_top` pour's net changed to `rail:v5v`, written to its file
/// as a hand edit would (no command edits a pour's net).
pub fn pour_net_edit(project: &std::path::Path) {
    let path = project.join(format!("boards/{BOARD}/pours/v3v3_top.json"));
    let mut v: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&path).expect("the buck's v3v3_top pour"))
            .expect("a pour's JSON");
    v["net"] = serde_json::json!("rail:v5v");
    std::fs::write(&path, ryueda::canonical::to_string(&v)).unwrap();
}

/// Two branches' edits to the buck's board that clash once merged (plan
/// 14.C), `(ours, theirs)`: theirs runs an SS track along the bottom
/// edge and another SS track just right of TP3; ours runs a VSNS track
/// 0.05 mm from theirs' first and moves TP3 3 mm right, onto the second
/// (and clear of the ground via at 4, 2.5: a via in its pad is an error
/// since #1475).
pub fn sides() -> (Vec<Vec<String>>, Vec<Vec<String>>) {
    let s = |x: &[&str]| x.iter().map(|y| (*y).to_owned()).collect::<Vec<_>>();
    let ours = vec![
        s(&[
            "board",
            "track",
            "add",
            BOARD,
            "--ops",
            r#"[{"net":"vsns","layer":"top","width":"0.25mm","path":[["10mm","1.3mm"],["16mm","1.3mm"]],"id":"tvs"}]"#,
        ]),
        s(&["board", "place", BOARD, "TP3", "--at", "5.5,2.5"]),
    ];
    let theirs = vec![s(&[
        "board",
        "track",
        "add",
        BOARD,
        "--ops",
        r#"[{"net":"ss","layer":"top","width":"0.25mm","path":[["10mm","1mm"],["16mm","1mm"]],"id":"tss"},{"net":"ss","layer":"top","width":"0.25mm","path":[["4mm","3.35mm"],["8mm","3.35mm"]],"id":"tss2"}]"#,
    ])];
    (ours, theirs)
}

/// The buck's power intent for power integrity (ryueda 12.E): the 3V3
/// rail delivers 3 A to J4 from L1, the 5V rail 1 A to U1's VIN (its
/// power-input pin, the default load) from C1, the input's bulk capacitor
/// (the board has no 5V connector).
pub fn pi() -> Vec<Vec<String>> {
    let commands: &[&[&str]] = &[
        &["rail", "edit", "v3v3", "--current", "3 A"],
        &["rail", "edit", "v5v", "--current", "1 A"],
        &[
            "board",
            "rules",
            "set",
            BOARD,
            "pi.sources=L1/2,C1/1",
            "pi.loads=J4/2",
        ],
    ];
    commands
        .iter()
        .map(|c| c.iter().map(|s| (*s).to_owned()).collect())
        .collect()
}

/// [`pi`]'s faults, seeded: the 3V3 pour cut across, joined again only by
/// a 1 mm track (`neck`, past IPC-2221's 2.39 A at a 10 °C rise), under a
/// drop budget of 0.3 %; and C1 moved below the 5V pour, joined to it by
/// a track, so its loop to U1's VIN is past 10 mm.
pub fn pi_faults() -> Vec<Vec<String>> {
    let commands: &[&[&str]] = &[
        &[
            "board",
            "pour",
            "edit",
            BOARD,
            "v3v3_top",
            "--cutouts",
            r#"[{"start":["26mm","7mm"],"edges":[{"type":"line","to":["31.8mm","7mm"]},{"type":"line","to":["31.8mm","8mm"]},{"type":"line","to":["26mm","8mm"]},{"type":"line","to":["26mm","7mm"]}]}]"#,
        ],
        &[
            "board",
            "track",
            "add",
            BOARD,
            "--net",
            "rail:v3v3",
            "--layer",
            "top",
            "--width",
            "1mm",
            "--path",
            "28.5mm,6.4mm",
            "28.5mm,8.6mm",
            "--id",
            "neck",
        ],
        &["board", "rules", "set", BOARD, "pi.drop_max=0.3%"],
        // 16.B: C1 moves under TP3's designator, which first takes DRC's
        // fix for it there (silk_over_pad).
        &[
            "board",
            "place",
            BOARD,
            "TP3",
            "--ref-at",
            "0,-1.675001",
            "--ref-rotation",
            "0",
        ],
        &[
            "board",
            "place",
            BOARD,
            "C1",
            "--at",
            "5.2,4.5",
            "--rotation",
            "270",
        ],
        &[
            "board",
            "track",
            "add",
            BOARD,
            "--net",
            "rail:v5v",
            "--layer",
            "top",
            "--width",
            "1mm",
            "--path",
            "C1/1",
            "5.2mm,9.5mm",
            "--id",
            "c1feed",
        ],
    ];
    commands
        .iter()
        .map(|c| c.iter().map(|s| (*s).to_owned()).collect())
        .collect()
}
