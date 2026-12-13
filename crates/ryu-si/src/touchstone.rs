//! Touchstone files, versions 1.1 and 2.0 (the IBIS Open Forum's
//! specifications), read and written.
//!
//! Read: the option line (`# <unit> <parameter> <format> R <n>`, every
//! field optional, defaults `GHz S MA R 50`); S, Y and Z parameters (Z and
//! Y normalized to `R` in 1.1, in ohms and siemens in 2.0) in RI, MA or
//! DB; 1.1's two-port order (`S11 S21 S12 S22`) and its port count from
//! the caller (the file's extension); 2.0's keywords `[Version]`,
//! `[Number of Ports]`, `[Two-Port Data Order]`, `[Number of
//! Frequencies]`, `[Number of Noise Frequencies]`, `[Reference]`,
//! `[Matrix Format]` (full, lower, upper), `[Network Data]`, `[Noise
//! Data]`, `[Begin Information]`…`[End Information]` and `[End]`.
//! Noise data is skipped: a network is its S-parameters. G and H
//! parameters, mixed-mode data and 2.1's keywords are refused as
//! `si_touchstone_unsupported`, naming the line.
//!
//! Written: Hz, RI, every number in Rust's shortest form that reads back
//! to the same bits, so a file written and read again is the same network
//! bit for bit, and the same network gives the same bytes everywhere.
//! Version 2.0 always when the references differ by port.

use crate::complex::C64;
use crate::error::Error;
use crate::matrix::Mat;
use crate::network::{MAX_POINTS, MAX_PORTS, Network};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Version {
    V1,
    V2,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Param {
    S,
    Y,
    Z,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Form {
    Ri,
    Ma,
    Db,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Shape {
    Full,
    Lower,
    Upper,
}

/// What a file says about itself besides its network.
#[derive(Clone, Debug, PartialEq)]
pub struct Read {
    pub network: Network,
    pub version: Version,
    /// The comment lines (`!` and after), in order, without the `!`.
    pub comments: Vec<String>,
}

/// Reads a Touchstone file. `ports` is the port count from the file's
/// extension (`.s4p` is 4); a 2.0 file's `[Number of Ports]` must agree
/// with it when both are given, and a 1.1 file needs it.
pub fn read(text: &str, ports: Option<usize>) -> Result<Read, Error> {
    let mut unit = 1e9;
    let mut param = Param::S;
    let mut form = Form::Ma;
    let mut r = 50.0;
    let mut option_seen = false;
    let mut version = Version::V1;
    let mut n_ports = ports;
    let mut two_port_21_12 = true;
    let mut n_freqs: Option<usize> = None;
    let mut refs: Option<Vec<f64>> = None;
    let mut refs_open = false;
    let mut shape = Shape::Full;
    let mut in_info = false;
    let mut in_noise = false;
    let mut ended = false;
    let mut comments = Vec::new();
    let mut nums: Vec<(f64, usize)> = Vec::new();

    for (i, raw) in text.lines().enumerate() {
        let line = i + 1;
        let (body, comment) = match raw.find('!') {
            Some(k) => (&raw[..k], Some(&raw[k + 1..])),
            None => (raw, None),
        };
        if let Some(c) = comment {
            comments.push(c.trim_end().to_string());
        }
        let body = body.trim();
        if body.is_empty() || ended {
            continue;
        }
        if let Some(rest) = body.strip_prefix('[') {
            refs_open = false;
            let close = rest.find(']').ok_or_else(|| Error::Parse {
                line,
                message: "a keyword without its closing ]".into(),
            })?;
            let key = rest[..close].trim().to_ascii_lowercase();
            let arg = rest[close + 1..].trim();
            if in_info && key != "end information" {
                continue;
            }
            match key.as_str() {
                "version" => {
                    if arg != "2.0" {
                        return Err(Error::Unsupported {
                            line,
                            what: format!("version {arg}"),
                        });
                    }
                    version = Version::V2;
                }
                "number of ports" => {
                    let n = parse_count(arg, line)?;
                    if let Some(p) = ports
                        && p != n
                    {
                        return Err(Error::Parse {
                            line,
                            message: format!("{n} ports in a file named for {p}"),
                        });
                    }
                    n_ports = Some(n);
                }
                "two-port data order" => {
                    two_port_21_12 = match arg {
                        "21_12" => true,
                        "12_21" => false,
                        _ => {
                            return Err(Error::Parse {
                                line,
                                message: format!("two-port data order {arg}"),
                            });
                        }
                    }
                }
                "number of frequencies" => n_freqs = Some(parse_count(arg, line)?),
                "number of noise frequencies" => {}
                "reference" => {
                    let mut v = Vec::new();
                    for t in arg.split_whitespace() {
                        v.push(parse_num(t, line)?);
                    }
                    refs = Some(v);
                    refs_open = true;
                }
                "matrix format" => {
                    shape = match arg.to_ascii_lowercase().as_str() {
                        "full" => Shape::Full,
                        "lower" => Shape::Lower,
                        "upper" => Shape::Upper,
                        _ => {
                            return Err(Error::Parse {
                                line,
                                message: format!("matrix format {arg}"),
                            });
                        }
                    }
                }
                "network data" => in_noise = false,
                "noise data" => in_noise = true,
                "begin information" => in_info = true,
                "end information" => in_info = false,
                "end" => ended = true,
                _ => {
                    return Err(Error::Unsupported {
                        line,
                        what: format!("[{}]", &rest[..close]),
                    });
                }
            }
            continue;
        }
        if in_info {
            continue;
        }
        if let Some(rest) = body.strip_prefix('#') {
            if option_seen {
                continue; // 1.1: every option line after the first is ignored.
            }
            option_seen = true;
            let mut toks = rest.split_whitespace();
            while let Some(t) = toks.next() {
                match t.to_ascii_lowercase().as_str() {
                    "hz" => unit = 1.0,
                    "khz" => unit = 1e3,
                    "mhz" => unit = 1e6,
                    "ghz" => unit = 1e9,
                    "s" => param = Param::S,
                    "y" => param = Param::Y,
                    "z" => param = Param::Z,
                    "g" | "h" => {
                        return Err(Error::Unsupported {
                            line,
                            what: format!("{t} parameters"),
                        });
                    }
                    "ri" => form = Form::Ri,
                    "ma" => form = Form::Ma,
                    "db" => form = Form::Db,
                    "r" => {
                        let v = toks.next().ok_or_else(|| Error::Parse {
                            line,
                            message: "R without its resistance".into(),
                        })?;
                        r = parse_num(v, line)?;
                    }
                    _ => {
                        return Err(Error::Parse {
                            line,
                            message: format!("option {t}"),
                        });
                    }
                }
            }
            continue;
        }
        if refs_open {
            let v = refs.as_mut().expect("open");
            for t in body.split_whitespace() {
                v.push(parse_num(t, line)?);
            }
            continue;
        }
        if in_noise {
            continue;
        }
        for t in body.split_whitespace() {
            nums.push((parse_num(t, line)?, line));
            if nums.len() > MAX_POINTS * 8 {
                return Err(Error::CapExceeded {
                    cap: "points",
                    limit: MAX_POINTS as u64,
                });
            }
        }
    }

    let n = n_ports.ok_or(Error::Parse {
        line: 1,
        message: "no port count: name the file .sNp or give [Number of Ports]".into(),
    })?;
    if n == 0 || n > MAX_PORTS {
        return Err(Error::CapExceeded {
            cap: "ports",
            limit: MAX_PORTS as u64,
        });
    }
    if version == Version::V1 && r <= 0.0 {
        return Err(Error::Parse {
            line: 1,
            message: format!("reference {r} isn't positive"),
        });
    }
    let z0 = match (&refs, version) {
        (Some(v), Version::V2) => {
            if v.len() != n {
                return Err(Error::Parse {
                    line: 1,
                    message: format!("{} references for {n} ports", v.len()),
                });
            }
            v.clone()
        }
        _ => vec![r; n],
    };
    let per = match shape {
        Shape::Full => n * n,
        _ => n * (n + 1) / 2,
    };
    let width = 1 + 2 * per;
    // 1.1 two-ports may be followed by noise data, whose frequencies start
    // again at or below the last: everything from there is skipped.
    let mut cut = nums.len();
    if version == Version::V1 && n == 2 {
        let mut k = width;
        while k < nums.len() && nums[k].0 > nums[k - width].0 {
            k += width;
        }
        if k < nums.len() {
            cut = k;
        }
    }
    let data = &nums[..cut];
    if !data.len().is_multiple_of(width) {
        let line = data.last().map(|x| x.1).unwrap_or(1);
        return Err(Error::Parse {
            line,
            message: format!(
                "{} numbers don't make whole frequencies of {width} ({n} ports)",
                data.len()
            ),
        });
    }
    let count = data.len() / width;
    if let Some(m) = n_freqs
        && m != count
    {
        return Err(Error::Parse {
            line: data.last().map(|x| x.1).unwrap_or(1),
            message: format!("[Number of Frequencies] says {m}, the data has {count}"),
        });
    }
    let mut freqs = Vec::with_capacity(count);
    let mut mats = Vec::with_capacity(count);
    for rec in data.chunks(width) {
        let line = rec[0].1;
        let f = rec[0].0 * unit;
        if !f.is_finite() {
            return Err(Error::Parse {
                line,
                message: format!(
                    "frequency {} in its unit isn't a finite frequency",
                    rec[0].0
                ),
            });
        }
        if let Some(prev) = freqs.last()
            && f <= *prev
        {
            return Err(Error::Parse {
                line,
                message: format!("frequency {f} Hz doesn't follow {prev} Hz"),
            });
        }
        let vals: Vec<C64> = rec[1..]
            .chunks(2)
            .map(|p| pair(form, p[0].0, p[1].0))
            .collect();
        let mut m = Mat::zeros(n);
        let mut vals = vals.into_iter();
        for i in 0..n {
            for j in 0..n {
                let (i, j) = if n == 2 && two_port_21_12 && shape == Shape::Full {
                    (j, i) // S11 S21 S12 S22: column by column.
                } else {
                    (i, j)
                };
                match shape {
                    Shape::Full => m[(i, j)] = vals.next().expect("counted"),
                    Shape::Lower | Shape::Upper if (j <= i) == (shape == Shape::Lower) => {
                        let v = vals.next().expect("counted");
                        m[(i, j)] = v;
                        m[(j, i)] = v;
                    }
                    _ => {}
                }
            }
        }
        let s = match param {
            Param::S => Some(m),
            Param::Z => z_to_s(&m, &z0, version == Version::V1),
            Param::Y => y_to_s(&m, &z0, version == Version::V1),
        }
        .ok_or(Error::Parse {
            line,
            message: "parameters with no S-parameters (singular)".into(),
        })?;
        // A finite number can still give an infinite one (a magnitude of
        // 10⁶ dB, a Z near its singular point): refused, never kept.
        if (0..n).any(|i| (0..n).any(|j| !(s[(i, j)].re.is_finite() && s[(i, j)].im.is_finite()))) {
            return Err(Error::Parse {
                line,
                message: "its values give an S-parameter that isn't finite".into(),
            });
        }
        freqs.push(f);
        mats.push(s);
    }
    let network = Network::new(freqs, z0, mats).map_err(|e| match e {
        Error::Invalid { message } => Error::Parse { line: 1, message },
        e => e,
    })?;
    Ok(Read {
        network,
        version,
        comments,
    })
}

/// Writes a network as Touchstone. `V1` needs one reference for every
/// port. `comments` are written first, each as a `!` line.
pub fn write(net: &Network, version: Version, comments: &[&str]) -> Result<String, Error> {
    let n = net.ports();
    let r = net.z0()[0];
    if version == Version::V1 && net.z0().iter().any(|z| *z != r) {
        return Err(Error::invalid(
            "Touchstone 1.1 has one reference for every port; write 2.0",
        ));
    }
    let mut out = String::new();
    for c in comments {
        for l in c.lines() {
            out.push('!');
            if !l.is_empty() {
                out.push(' ');
                out.push_str(l);
            }
            out.push('\n');
        }
    }
    if version == Version::V2 {
        out.push_str("[Version] 2.0\n");
    }
    out.push_str(&format!("# Hz S RI R {}\n", num(r)));
    if version == Version::V2 {
        out.push_str(&format!("[Number of Ports] {n}\n"));
        if n == 2 {
            out.push_str("[Two-Port Data Order] 21_12\n");
        }
        out.push_str(&format!("[Number of Frequencies] {}\n", net.freqs().len()));
        out.push_str("[Reference]");
        for z in net.z0() {
            out.push(' ');
            out.push_str(&num(*z));
        }
        out.push('\n');
        out.push_str("[Network Data]\n");
    }
    for (f, m) in net.freqs().iter().zip(net.s()) {
        out.push_str(&num(*f));
        let order: Vec<(usize, usize)> = if n == 2 {
            vec![(0, 0), (1, 0), (0, 1), (1, 1)]
        } else {
            (0..n).flat_map(|i| (0..n).map(move |j| (i, j))).collect()
        };
        for (k, (i, j)) in order.iter().enumerate() {
            // A row of a 3-port or wider starts a line, and a line holds
            // at most four pairs (1.1's rule, which 2.0 reads too).
            if n > 2 && k > 0 && (k.is_multiple_of(n) || (k % n).is_multiple_of(4)) {
                out.push('\n');
            }
            let v = m[(*i, *j)];
            out.push(' ');
            out.push_str(&num(v.re));
            out.push(' ');
            out.push_str(&num(v.im));
        }
        out.push('\n');
    }
    if version == Version::V2 {
        out.push_str("[End]\n");
    }
    Ok(out)
}

/// Rust's shortest form that reads back to the same bits, with `-0`
/// written as `0`.
fn num(x: f64) -> String {
    if x == 0.0 {
        return "0".into();
    }
    format!("{x:e}")
}

fn pair(form: Form, a: f64, b: f64) -> C64 {
    match form {
        Form::Ri => C64::new(a, b),
        Form::Ma => C64::polar_deg(a, b),
        Form::Db => C64::polar_deg(ryu_math::exp(a / 20.0 * std::f64::consts::LN_10), b),
    }
}

fn parse_num(t: &str, line: usize) -> Result<f64, Error> {
    let v: f64 = t.parse().map_err(|_| Error::Parse {
        line,
        message: format!("{t} isn't a number"),
    })?;
    if !v.is_finite() {
        return Err(Error::Parse {
            line,
            message: format!("{t} isn't a finite number"),
        });
    }
    Ok(v)
}

fn parse_count(t: &str, line: usize) -> Result<usize, Error> {
    t.parse().map_err(|_| Error::Parse {
        line,
        message: format!("{t} isn't a count"),
    })
}

/// `S = (Zn − I)(Zn + I)⁻¹` with `Zn = D⁻¹·Z·D⁻¹`, `D = diag(√z0)`;
/// `normalized` when Z is already divided by the reference (1.1).
fn z_to_s(z: &Mat, z0: &[f64], normalized: bool) -> Option<Mat> {
    let n = z.n();
    let mut zn = z.clone();
    if !normalized {
        for i in 0..n {
            for j in 0..n {
                zn[(i, j)] = z[(i, j)].scale(1.0 / ryu_math::sqrt(z0[i] * z0[j]));
            }
        }
    }
    let id = Mat::identity(n);
    // S·(Zn + I) = Zn − I  ⇔  (Zn + I)ᵀ·Sᵀ = (Zn − I)ᵀ.
    Some(
        zn.add(&id)
            .transpose()
            .solve(&zn.sub(&id).transpose())?
            .transpose(),
    )
}

/// `S = (I − Yn)(I + Yn)⁻¹` with `Yn = D·Y·D`.
fn y_to_s(y: &Mat, z0: &[f64], normalized: bool) -> Option<Mat> {
    let n = y.n();
    let mut yn = y.clone();
    if !normalized {
        for i in 0..n {
            for j in 0..n {
                yn[(i, j)] = y[(i, j)].scale(ryu_math::sqrt(z0[i] * z0[j]));
            }
        }
    }
    let id = Mat::identity(n);
    Some(
        id.add(&yn)
            .transpose()
            .solve(&id.sub(&yn).transpose())?
            .transpose(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_one_port_in_every_form_reads_the_same() {
        let ri = read("# MHz S RI R 50\n100 0.6 0.8\n", Some(1)).unwrap();
        let ma = read("# MHz S MA R 50\n100 1 53.13010235415598\n", Some(1)).unwrap();
        let db = read("# MHz S DB R 50\n100 0 53.13010235415598\n", Some(1)).unwrap();
        for r in [&ri, &ma, &db] {
            assert_eq!(r.network.freqs(), &[1e8]);
            assert!((r.network.s()[0][(0, 0)] - C64::new(0.6, 0.8)).abs() < 1e-12);
        }
    }

    #[test]
    fn the_defaults_are_ghz_s_ma_and_fifty_ohms() {
        let r = read("!a comment\n#\n2 0.5 180\n", Some(1)).unwrap();
        assert_eq!(r.network.freqs(), &[2e9]);
        assert_eq!(r.network.z0(), &[50.0]);
        assert!((r.network.s()[0][(0, 0)] - C64::real(-0.5)).abs() < 1e-15);
        assert_eq!(r.comments, vec!["a comment"]);
    }

    #[test]
    fn a_v1_two_port_is_s11_s21_s12_s22_and_its_noise_is_skipped() {
        let t = "# Hz S RI R 50\n1 0.1 0 0.2 0 0.3 0 0.4 0\n2 0.1 0 0.2 0 0.3 0 0.4 0\n1 2 0.5 10 0.1\n";
        let r = read(t, Some(2)).unwrap();
        let m = &r.network.s()[0];
        assert_eq!(r.network.freqs(), &[1.0, 2.0]);
        assert_eq!(
            (m[(0, 0)].re, m[(1, 0)].re, m[(0, 1)].re, m[(1, 1)].re),
            (0.1, 0.2, 0.3, 0.4)
        );
    }

    #[test]
    fn a_v1_four_port_wraps_its_rows_and_reads_row_by_row() {
        let mut t = String::from("# GHz S RI R 50\n1");
        for k in 0..16 {
            t.push_str(&format!(" {k} 0"));
            if k % 4 == 3 {
                t.push('\n');
            }
        }
        let r = read(&t, Some(4)).unwrap();
        assert_eq!(r.network.s()[0][(2, 1)].re, 9.0);
    }

    #[test]
    fn a_v2_file_takes_per_port_references_and_a_lower_matrix() {
        let t = "[Version] 2.0\n# Hz S RI R 50\n[Number of Ports] 3\n[Number of Frequencies] 1\n\
                 [Reference] 50 75\n 100\n[Matrix Format] Lower\n[Network Data]\n\
                 5 1 0\n 2 0 3 0\n 4 0 5 0 6 0\n[End]\n";
        let r = read(t, Some(3)).unwrap();
        assert_eq!(r.version, Version::V2);
        assert_eq!(r.network.z0(), &[50.0, 75.0, 100.0]);
        let m = &r.network.s()[0];
        assert_eq!(
            (m[(0, 1)].re, m[(1, 0)].re, m[(2, 1)].re, m[(1, 2)].re),
            (2.0, 2.0, 5.0, 5.0)
        );
    }

    #[test]
    fn a_v2_two_port_follows_its_data_order() {
        let base = "[Version] 2.0\n# Hz S RI\n[Number of Ports] 2\n[Two-Port Data Order] ORDER\n[Network Data]\n1 1 0 2 0 3 0 4 0\n[End]\n";
        let a = read(&base.replace("ORDER", "12_21"), None).unwrap();
        let b = read(&base.replace("ORDER", "21_12"), None).unwrap();
        assert_eq!(a.network.s()[0][(0, 1)].re, 2.0);
        assert_eq!(b.network.s()[0][(1, 0)].re, 2.0);
    }

    #[test]
    fn z_and_y_become_s() {
        // A 1-port of 150 Ω: Γ = 0.5 against 50 Ω; in 1.1 Z is normalized.
        let z1 = read("# Hz Z RI R 50\n1 3 0\n", Some(1)).unwrap();
        let z2 = read(
            "[Version] 2.0\n# Hz Z RI R 50\n[Number of Ports] 1\n[Network Data]\n1 150 0\n[End]\n",
            None,
        )
        .unwrap();
        let y2 = read("[Version] 2.0\n# Hz Y RI R 50\n[Number of Ports] 1\n[Network Data]\n1 0.0066666666666666671 0\n[End]\n", None).unwrap();
        for r in [z1, z2, y2] {
            assert!((r.network.s()[0][(0, 0)] - C64::real(0.5)).abs() < 1e-14);
        }
    }

    #[test]
    fn every_refusal_names_its_line() {
        let e = read("# Hz S RI\n1 0.5\n", Some(1)).unwrap_err();
        assert_eq!(
            (e.code(), e.to_string().starts_with("line 2")),
            ("si_touchstone_parse", true)
        );
        let e = read("# Hz H RI\n", Some(2)).unwrap_err();
        assert_eq!(e.code(), "si_touchstone_unsupported");
        let e = read("[Version] 2.1\n", None).unwrap_err();
        assert_eq!(e.code(), "si_touchstone_unsupported");
        let e = read("[Version] 2.0\n[Begin Model]\n", None).unwrap_err();
        assert_eq!(e.to_string(), "line 2: [Begin Model] isn't supported");
        assert!(read("# Hz S RI\n1 nan 0\n", Some(1)).is_err());
        assert!(read("# Hz S RI\n2 0 0\n1 0 0\n", Some(1)).is_err());
        assert!(read("[Version] 2.0\n[Number of Ports] 2\n", Some(4)).is_err());
        assert!(read("# Hz S RI\n1 0 0\n", None).is_err());
        // Finite numbers whose values aren't (the fuzz target's first find).
        let e = read("# Hz S DB\n1 58888888 0\n", Some(1)).unwrap_err();
        assert_eq!(
            e.to_string(),
            "line 2: its values give an S-parameter that isn't finite"
        );
        assert!(read("# GHz S RI\n1e300 0 0\n", Some(1)).is_err());
    }

    #[test]
    fn written_and_read_back_is_the_same_network_bit_for_bit() {
        let mut x = 3u64;
        let mut next = || {
            x = x
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            ((x >> 11) as f64 / (1u64 << 53) as f64) * 2.0 - 1.0
        };
        for ports in 1..=5 {
            let freqs: Vec<f64> = (0..7).map(|k| k as f64 * 1.37e8 + 1e6).collect();
            let z0: Vec<f64> = (0..ports).map(|p| 25.0 + 12.5 * p as f64).collect();
            let s = (0..7)
                .map(|_| {
                    let mut m = Mat::zeros(ports);
                    for i in 0..ports {
                        for j in 0..ports {
                            m[(i, j)] = C64::new(next(), next());
                        }
                    }
                    m
                })
                .collect();
            let net = Network::new(freqs, z0.clone(), s).unwrap();
            let t = write(&net, Version::V2, &["written by ryu-si"]).unwrap();
            let back = read(&t, Some(ports)).unwrap();
            assert_eq!(back.network, net, "{ports} ports");
            assert_eq!(
                write(&back.network, Version::V2, &["written by ryu-si"]).unwrap(),
                t
            );
            if ports == 1 || z0.iter().all(|z| *z == z0[0]) {
                let t1 = write(&net, Version::V1, &[]).unwrap();
                assert_eq!(read(&t1, Some(ports)).unwrap().network, net);
            } else {
                assert!(write(&net, Version::V1, &[]).is_err());
            }
        }
    }

    #[test]
    fn the_writer_gives_these_bytes() {
        let m = Mat::from_rows(&[
            vec![C64::new(0.1, -0.2), C64::new(0.9, 0.0)],
            vec![C64::new(0.9, 0.0), C64::new(-0.0, 0.25)],
        ]);
        let net = Network::new(vec![1e9], vec![50.0, 50.0], vec![m]).unwrap();
        assert_eq!(
            write(&net, Version::V2, &["a line"]).unwrap(),
            "! a line\n[Version] 2.0\n# Hz S RI R 5e1\n[Number of Ports] 2\n\
             [Two-Port Data Order] 21_12\n[Number of Frequencies] 1\n[Reference] 5e1\n 5e1\n\
             [Network Data]\n1e9 1e-1 -2e-1 9e-1 0 9e-1 0 0 2.5e-1\n[End]\n"
                .replace("\n 5e1", " 5e1")
        );
    }
}
