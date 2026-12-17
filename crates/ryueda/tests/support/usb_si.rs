//! The RP2040's USB channel (ryueda 12.D): the USB-C receptacle's
//! Touchstone file, written for this repo (an ideal-plus-parasitic model:
//! no vendor data), its binding, and the channel. Each of D+ and D- is a
//! π of 0.2 pF, 1.0 nH and 0.2 pF (50 Ω, 20 ps), uncoupled, from 50 MHz
//! to 6 GHz every 50 MHz, against 50 Ω. Ports 1 and 2 face the cable
//! (D+, D-, side `a`), 3 and 4 the board (side `b`).

#![allow(dead_code)]

use ryu_si::elements::Abcd;
use ryu_si::touchstone::{Version, write};
use ryu_si::{C64, Mat, Network};

/// The receptacle's file name in library/touchstone/.
pub const FILE: &str = "usb_c_4105.s4p";
/// Its library component.
pub const LIBCOMP: &str = "usb_c_usb_c_2_0";

/// The file's text.
pub fn s4p() -> String {
    let freqs: Vec<f64> = (1..=120).map(|k| k as f64 * 50e6).collect();
    let (c, l) = (0.4e-12, 1.0e-9);
    let s = freqs
        .iter()
        .map(|f| {
            let w = 2.0 * std::f64::consts::PI * f;
            let half = Abcd::shunt(C64::new(0.0, w * c / 2.0));
            let line = half
                .then(Abcd::series(C64::new(0.0, w * l)))
                .then(half)
                .to_s(50.0);
            let mut m = Mat::zeros(4);
            for (a, b) in [(0, 2), (1, 3)] {
                m[(a, a)] = line[(0, 0)];
                m[(a, b)] = line[(0, 1)];
                m[(b, a)] = line[(1, 0)];
                m[(b, b)] = line[(1, 1)];
            }
            m
        })
        .collect();
    let n = Network::new(freqs, vec![50.0; 4], s).unwrap();
    write(
        &n,
        Version::V2,
        &[
            "USB-C receptacle (GCT USB4105), D+ and D-: a pi of 0.2 pF, 1.0 nH and 0.2 pF per line.",
            "An ideal-plus-parasitic model written for ryueda's corpus (ryueda 12.D), not vendor data.",
            "Ports: 1 D+ cable, 2 D- cable, 3 D+ board (pin B6), 4 D- board (pin B7).",
        ],
    )
    .unwrap()
}

/// The finding IDs of the two branches the micro-B receptacle J6 hangs
/// on the USB-C's pair (the reference design puts both connectors on one
/// D+ and D-): `si_stub` on `dpdown-0` and `dmback-0`, waived.
pub const J6_STUBS: [&str; 2] = ["72f43ab81c89ff86", "d80cdf7d736acff7"];

/// The files to write before [`script`]: the receptacle's Touchstone file.
pub fn files() -> Vec<(String, String)> {
    vec![(format!("library/touchstone/{FILE}"), s4p())]
}

/// The commands, after the RP2040's board script: the receptacle bound;
/// channel `usb`, D+ and D- from the USB-C (as its Touchstone file, closed
/// by 45 Ω each, a host's 90 Ω) to R5 and R6 (45 Ω: the series 27 Ω and
/// the RP2040's driver), DC to 5 GHz in 2,001 points; J6's two stubs
/// waived; and every other controlled pair's channel (`n_r5_2`: R5 and R6
/// to the RP2040's pins), run to 20 GHz, where its 10.5 mm run resolves.
pub fn script(board: &str) -> Vec<Vec<String>> {
    let s = |l: &[&str]| l.iter().map(|x| (*x).to_owned()).collect::<Vec<_>>();
    let mut out = vec![
        s(&[
            "libcomp", "si", "set", LIBCOMP, FILE, "--port", "B6:a", "--port", "B7:a", "--port",
            "B6:b", "--port", "B7:b",
        ]),
        s(&[
            "board",
            "si",
            "channel",
            "add",
            board,
            "--pair",
            "usb_dp",
            "--from",
            "J2/B6,J2/B7",
            "--from-model",
            "--from-termination",
            "45 ohm",
            "--to",
            "R5/1,R6/1",
            "--to-termination",
            "45 ohm",
            "--band",
            r#"{"to": "5 GHz", "points": 2001}"#,
            "--limits",
            r#"{"impedance_tolerance_ppm": 150000}"#,
            "--id",
            "usb",
        ]),
    ];
    for id in J6_STUBS {
        out.push(s(&[
            "board",
            "waive",
            board,
            id,
            "--reason",
            "the micro-B J6 shares D+ and D- with the USB-C, as the reference design does",
        ]));
    }
    out.push(s(&[
        "board",
        "si",
        "channel",
        "add",
        board,
        "--all-controlled",
    ]));
    out.push(s(&[
        "board",
        "si",
        "channel",
        "edit",
        board,
        "n_r5_2",
        "--band",
        r#"{"to": "20 GHz", "points": 2001}"#,
    ]));
    out
}
