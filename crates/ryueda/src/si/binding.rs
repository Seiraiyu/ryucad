//! A component's `si` binding against its symbol and its library's
//! Touchstone files (ryueda 12.D): the file found and read, one port
//! listed per port it has, each at a symbol pin, no pin and side twice,
//! as many ports facing `a` as `b`. A file that reads is judged for
//! passivity and causality (`si_not_passive`, `si_not_causal`, warnings).

use crate::error::Code;
use crate::fault::Fault;
use crate::libcomp::{LibComp, Side};
use crate::library::{Library, TOUCHSTONE, TouchstoneFile};
use crate::symbol::Symbol;
use std::collections::BTreeSet;

/// The project path of a Touchstone file of `lib`.
pub fn path(lib: &Library, file: &str) -> String {
    crate::source::join(
        &crate::source::join(&lib.base, crate::library::DIR),
        &crate::source::join(TOUCHSTONE, file),
    )
}

/// The refusal reading a Touchstone file gave, as a fault naming it.
pub fn read_fault(e: &ryu_si::Error, file: &str) -> Fault {
    use ryu_si::Error as E;
    match e {
        E::Parse { line, message } => Fault::error(Code::SiTouchstoneParse, format!("{file}: {e}"))
            .with("file", file)
            .with("line", *line)
            .with("message", message),
        E::Unsupported { line, what } => {
            Fault::error(Code::SiTouchstoneUnsupported, format!("{file}: {e}"))
                .with("file", file)
                .with("line", *line)
                .with("what", what)
        }
        E::CapExceeded { cap, limit } => Fault::error(Code::SiCapExceeded, format!("{file}: {e}"))
            .with("cap", *cap)
            .with("limit", *limit),
        _ => Fault::error(Code::SiNetworkInvalid, format!("{file}: {e}"))
            .with("file", file)
            .with("reason", e.to_string()),
    }
}

/// What a file's network says of itself: passivity and causality, as
/// warnings, once per file.
pub fn file_faults(f: &TouchstoneFile, file: &str) -> Vec<Fault> {
    let Ok(r) = &f.read else {
        return vec![read_fault(f.read.as_ref().unwrap_err(), file)];
    };
    let mut out = Vec::new();
    let p = ryu_si::checks::passivity(&r.network);
    if !p.passive() {
        out.push(
            Fault::warning(
                Code::SiNotPassive,
                format!(
                    "{file} isn't passive: its largest singular value is {:.4} at {} Hz",
                    p.worst, p.freq
                ),
            )
            .with("file", file)
            .with("freq_hz", p.freq)
            .with("value", p.worst),
        );
    }
    if let Ok(c) = ryu_si::checks::causality(&r.network)
        && !c.causal()
    {
        let entry = format!("S{}{}", c.entry.0 + 1, c.entry.1 + 1);
        out.push(
            Fault::warning(
                Code::SiNotCausal,
                format!(
                    "{file} may not be causal: {entry}'s Kramers-Kronig residual is {:.3} at {} Hz",
                    c.worst, c.freq
                ),
            )
            .with("file", file)
            .with("freq_hz", c.freq)
            .with("residual", c.worst)
            .with("entry", entry),
        );
    }
    out
}

fn port_map(msg: String, pointer: String) -> Fault {
    Fault::error(Code::SiPortMap, msg).with("pointer", pointer)
}

/// What a component's binding finds; nothing without one.
pub fn check(c: &LibComp, symbol: Option<&Symbol>, lib: &Library) -> Vec<Fault> {
    let Some(si) = &c.si else {
        return Vec::new();
    };
    let mut out = Vec::new();
    let Some(f) = lib.touchstone.get(&si.file) else {
        return vec![
            port_map(
                format!("no Touchstone file {} in library/touchstone/", si.file),
                "/si/file".into(),
            )
            .with("file", &si.file),
        ];
    };
    let file = path(lib, &si.file);
    out.extend(
        file_faults(f, &file)
            .into_iter()
            .map(|x| x.with("pointer", "/si/file")),
    );
    if si.ports.len() != f.ports {
        out.push(
            port_map(
                format!(
                    "{} ports listed for a {}-port file",
                    si.ports.len(),
                    f.ports
                ),
                "/si/ports".into(),
            )
            .with("file", &file)
            .with("ports", f.ports),
        );
    }
    let mut seen = BTreeSet::new();
    for (i, port) in si.ports.iter().enumerate() {
        let missing = symbol.is_some_and(|s| !s.pins.contains_key(&port.pin));
        if missing || !seen.insert((port.pin.clone(), port.side)) {
            let side = match port.side {
                Side::A => "a",
                Side::B => "b",
            };
            out.push(
                port_map(
                    if missing {
                        format!("the symbol has no pin {}", port.pin)
                    } else {
                        format!("pin {} side {side} is listed twice", port.pin)
                    },
                    format!("/si/ports/{i}"),
                )
                .with("pin", &port.pin)
                .with("file", &file),
            );
        }
    }
    let a = si.ports.iter().filter(|p| p.side == Side::A).count();
    if a * 2 != si.ports.len() {
        out.push(
            port_map(
                format!(
                    "{a} of {} ports face side a: a part in a channel has as many facing each side",
                    si.ports.len()
                ),
                "/si/ports".into(),
            )
            .with("file", &file),
        );
    }
    out
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::libcomp::{Si, SiPort, tests::r_100k};
    use crate::library::tests::{STEP, files};

    /// The test library with Touchstone files beside it.
    pub(crate) fn lib_with(extra: &[(&str, &str)]) -> Library {
        let mut fs = files(STEP);
        for (p, b) in extra {
            fs.insert((*p).to_owned(), b.as_bytes().to_vec());
        }
        crate::library::load(&fs, "self", "").unwrap()
    }

    fn thru() -> String {
        // A matched 50 Ω through, delayed 10 ps, as a v1 two-port.
        let mut t = String::from("# Hz S RI R 50\n");
        for k in 0..=100 {
            let f = k as f64 * 1e8;
            let ph = -2.0 * std::f64::consts::PI * f * 1e-11;
            let (s, c) = ryu_math::sin_cos(ph);
            t.push_str(&format!("{f:e} 0 0 {c:e} {s:e} {c:e} {s:e} 0 0\n"));
        }
        t
    }

    fn bound(ports: &[(&str, Side)]) -> LibComp {
        let mut c = r_100k();
        c.si = Some(Si {
            file: "r.s2p".into(),
            ports: ports
                .iter()
                .map(|(p, s)| SiPort {
                    pin: (*p).into(),
                    side: *s,
                })
                .collect(),
        });
        c
    }

    #[test]
    fn a_fitting_binding_finds_nothing() {
        let lib = lib_with(&[("library/touchstone/r.s2p", &thru())]);
        let c = bound(&[("1", Side::A), ("2", Side::B)]);
        assert_eq!(check(&c, None, &lib), Vec::new());
        assert!(check(&r_100k(), None, &lib).is_empty());
    }

    #[test]
    fn a_missing_file_a_wrong_count_and_a_one_sided_map_are_faults() {
        let lib = lib_with(&[("library/touchstone/r.s2p", &thru())]);
        let mut c = bound(&[("1", Side::A)]);
        let f = check(&c, None, &lib);
        assert!(f.iter().all(|x| x.error.code == Code::SiPortMap), "{f:?}");
        assert_eq!(f.len(), 2, "{f:?}");
        c.si.as_mut().unwrap().file = "x.s2p".into();
        let f = check(&c, None, &lib);
        assert_eq!(f[0].error.details["pointer"], "/si/file");
        let c = bound(&[("1", Side::A), ("1", Side::A)]);
        let f = check(&c, None, &lib);
        assert!(
            f.iter()
                .any(|x| x.error.details["pointer"] == "/si/ports/1"),
            "{f:?}"
        );
    }

    #[test]
    fn a_file_that_does_not_read_or_gains_says_so() {
        let lib = lib_with(&[
            ("library/touchstone/r.s2p", "# Hz S RI\n1 0.5\n"),
            ("library/touchstone/x.s1p", "# Hz S RI\n1 1.5 0\n2 1.5 0\n"),
        ]);
        let c = bound(&[("1", Side::A), ("2", Side::B)]);
        let f = check(&c, None, &lib);
        assert_eq!(f[0].error.code, Code::SiTouchstoneParse);
        assert_eq!(f[0].error.details["line"], 2);
        let g = file_faults(&lib.touchstone["x.s1p"], "library/touchstone/x.s1p");
        assert_eq!(g[0].error.code, Code::SiNotPassive);
        assert_eq!(g[0].error.details["freq_hz"], 1.0);
    }

    #[test]
    fn touchstone_names_give_their_port_counts() {
        use crate::library::touchstone_ports;
        assert_eq!(touchstone_ports("usb_c.s4p"), Some(4));
        assert_eq!(touchstone_ports("X.S2P"), Some(2));
        assert_eq!(touchstone_ports("a.s0p"), None);
        assert_eq!(touchstone_ports("a.s65p"), None);
        assert_eq!(touchstone_ports(".s2p"), None);
        assert_eq!(touchstone_ports("a b.s2p"), None);
        assert_eq!(touchstone_ports("a.ts"), None);
    }
}
