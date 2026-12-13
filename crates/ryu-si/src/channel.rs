//! A channel: elements in a chain, each turned into S-parameters on one
//! common grid and cascaded. A single-ended channel is a chain of
//! two-ports; a pair's is a chain of four-ports, ports `(p, n)` in then
//! `(p, n)` out. Each element's matrices are computed per frequency in
//! parallel (each point on its own, collected in grid order), and the
//! chain is cascaded in order, so the answer has the same bits on any
//! thread count.

use crate::complex::C64;
use crate::connect::{cascade, connect, innerconnect, side_by_side};
use crate::elements::Abcd;
use crate::error::Error;
use crate::line;
use crate::network::Network;
use crate::time::resample;
use crate::via::Via;
use rayon::prelude::*;
use ryu_board::impedance::{Geometry, Loss};

#[derive(Clone, Debug, PartialEq)]
pub enum Element {
    /// A single line: `w` wide, `len` long (metres).
    Line {
        geometry: Geometry,
        w: f64,
        len: f64,
        loss: Loss,
    },
    /// A pair's coupled run: a four-port.
    Coupled {
        geometry: Geometry,
        w: f64,
        s: f64,
        len: f64,
        loss: Loss,
    },
    Via(Via),
    /// A branch off the path, open at its end: a shunt admittance where
    /// it leaves.
    Stub {
        geometry: Geometry,
        w: f64,
        len: f64,
        loss: Loss,
    },
    /// A part's network: its ports ordered as the chain's (in, then out).
    Block(Network),
    /// A pair's legs, each a chain of single-ended elements (`p`, then
    /// `n`); an empty chain is a through.
    Legs(Vec<Element>, Vec<Element>),
}

impl Element {
    /// How many conductors it carries: 1, or 2 for a pair.
    pub fn width(&self) -> usize {
        match self {
            Element::Coupled { .. } | Element::Legs(..) => 2,
            Element::Block(n) => n.ports() / 2,
            _ => 1,
        }
    }

    /// Its one-way delay: a line's from its static εeff, a coupled run's
    /// odd mode's, a via's `√(LC)`, a stub's none (it hangs off the
    /// path), a block's from its first through-trace's phase slope over
    /// its first two frequencies, legs' the `p` leg's.
    pub fn delay(&self) -> f64 {
        match self {
            Element::Line {
                geometry, w, len, ..
            } => line::delay(geometry, *w, *len),
            Element::Coupled {
                geometry,
                w,
                s,
                len,
                ..
            } => {
                let c = geometry.coupled(*w, *s);
                len * ryu_math::sqrt(c.eeff_odd) / ryu_board::impedance::C0
            }
            Element::Via(v) => v.delay(),
            Element::Stub { .. } => 0.0,
            Element::Block(n) => block_delay(n),
            Element::Legs(p, _) => p.iter().map(Element::delay).sum(),
        }
    }

    /// Its network on `freqs` against `z0` at every port.
    pub fn network(&self, freqs: &[f64], z0: f64) -> Result<Network, Error> {
        let two = |f: &(dyn Fn(f64) -> Abcd + Sync)| {
            let s = freqs.par_iter().map(|x| f(*x).to_s(z0)).collect();
            Network::new(freqs.to_vec(), vec![z0; 2], s)
        };
        match self {
            Element::Line {
                geometry,
                w,
                len,
                loss,
            } => two(&|f| line::abcd(&geometry.rlgc(*w, loss, f), *len, f)),
            Element::Stub {
                geometry,
                w,
                len,
                loss,
            } => two(&|f| {
                if f == 0.0 {
                    return Abcd::shunt(C64::ZERO);
                }
                // An open line's input admittance: C/A of its ABCD.
                let a = line::abcd(&geometry.rlgc(*w, loss, f), *len, f);
                Abcd::shunt(a.c / a.a)
            }),
            Element::Via(v) => two(&|f| v.abcd(f)),
            Element::Coupled {
                geometry,
                w,
                s,
                len,
                loss,
            } => {
                let m = freqs
                    .par_iter()
                    .map(|f| line::coupled(geometry, *w, *s, *len, loss, *f, z0))
                    .collect();
                Network::new(freqs.to_vec(), vec![z0; 4], m)
            }
            Element::Block(n) => {
                if n.ports() % 2 != 0 {
                    return Err(Error::invalid(format!(
                        "a {}-port block can't sit in a chain: it needs as many ports out as in",
                        n.ports()
                    )));
                }
                let r = if n.freqs() == freqs {
                    n.clone()
                } else {
                    resample(n, freqs)?
                };
                r.renormalize(&vec![z0; r.ports()])
            }
            Element::Legs(p, n) => {
                if p.iter().chain(n).any(|e| e.width() != 1) {
                    return Err(Error::invalid("a leg is a chain of single-ended elements"));
                }
                let leg = |chain: &[Element]| -> Result<Network, Error> {
                    if chain.is_empty() {
                        let through = crate::Mat::from_rows(&[
                            vec![C64::ZERO, C64::ONE],
                            vec![C64::ONE, C64::ZERO],
                        ]);
                        return Network::new(
                            freqs.to_vec(),
                            vec![z0; 2],
                            vec![through; freqs.len()],
                        );
                    }
                    build(chain, freqs, z0)
                };
                // Side by side: (p_in, p_out, n_in, n_out) → (p_in, n_in, p_out, n_out).
                side_by_side(&leg(p)?, &leg(n)?)?.reorder(&[0, 2, 1, 3])
            }
        }
    }
}

/// A chain's network: `2·width` ports, in then out.
pub fn build(elements: &[Element], freqs: &[f64], z0: f64) -> Result<Network, Error> {
    let first = elements
        .first()
        .ok_or_else(|| Error::invalid("a channel needs an element"))?;
    let k = first.width();
    if let Some(e) = elements.iter().find(|e| e.width() != k) {
        return Err(Error::invalid(format!(
            "a {}-wide element in a {k}-wide channel",
            e.width()
        )));
    }
    let nets = elements
        .iter()
        .map(|e| e.network(freqs, z0))
        .collect::<Result<Vec<_>, _>>()?;
    if k == 1 {
        return cascade(&nets);
    }
    let mut acc = nets[0].clone();
    for n in &nets[1..] {
        acc = chain(&acc, n, k)?;
    }
    Ok(acc)
}

/// Two `2k`-ports in a chain: `a`'s outs into `b`'s ins.
pub fn chain(a: &Network, b: &Network, k: usize) -> Result<Network, Error> {
    // Labels follow the ports through each join: (which, index).
    let mut labels: Vec<(u8, usize)> = (0..2 * k)
        .map(|i| (0, i))
        .chain((0..2 * k).map(|i| (1, i)))
        .collect();
    let mut net = connect(a, k, b, 0)?;
    labels.retain(|l| *l != (0, k) && *l != (1, 0));
    for i in 1..k {
        let p = labels
            .iter()
            .position(|l| *l == (0, k + i))
            .expect("a's out");
        let q = labels.iter().position(|l| *l == (1, i)).expect("b's in");
        net = innerconnect(&net, p, q)?;
        labels.retain(|l| *l != (0, k + i) && *l != (1, i));
    }
    let order: Vec<usize> = (0..k)
        .map(|i| (0u8, i))
        .chain((0..k).map(|i| (1u8, k + i)))
        .map(|want| labels.iter().position(|l| *l == want).expect("kept"))
        .collect();
    net.reorder(&order)
}

/// A port closed by an impedance to ground: the network with port `p`
/// terminated, its other ports in order.
pub fn terminate(net: &Network, p: usize, z: C64) -> Result<Network, Error> {
    let load = Network::from_fn(net.freqs(), &[net.z0()[p]], |_| {
        crate::elements::termination(z, net.z0()[p])
    })?;
    connect(net, p, &load, 0)
}

fn block_delay(n: &Network) -> f64 {
    let k = n.ports() / 2;
    let f = n.freqs();
    let t = n.trace(k, 0);
    let pts: Vec<usize> = (0..f.len()).filter(|i| f[*i] > 0.0).take(2).collect();
    if pts.len() < 2 {
        return 0.0;
    }
    let (a, b) = (pts[0], pts[1]);
    let mut d = t[b].arg() - t[a].arg();
    let pi = std::f64::consts::PI;
    while d > pi {
        d -= 2.0 * pi;
    }
    while d <= -pi {
        d += 2.0 * pi;
    }
    (-d / (2.0 * pi * (f[b] - f[a]))).max(0.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::time::{delay, tdr, tdt, uniform};
    use ryu_board::impedance::COPPER_SIGMA;

    fn micro() -> Geometry {
        Geometry::Microstrip {
            h: 0.2e-3,
            t: 35e-6,
            er: 4.4,
        }
    }

    fn loss() -> Loss {
        Loss {
            sigma: COPPER_SIGMA,
            rough_rms: 0.0,
            tan_d: 0.02,
            at_hz: None,
        }
    }

    fn line(len: f64) -> Element {
        Element::Line {
            geometry: micro(),
            w: 0.35e-3,
            len,
            loss: Loss::NONE,
        }
    }

    #[test]
    fn a_chain_of_lines_is_one_line_and_its_delay_is_theirs() {
        let f = uniform(10e9, 501).unwrap();
        let z0 = micro().line(0.35e-3).z0;
        let a = build(&[line(0.01), line(0.02)], &f, z0).unwrap();
        let b = build(&[line(0.03)], &f, z0).unwrap();
        for (x, y) in a.s().iter().zip(b.s()) {
            assert!((x[(1, 0)] - y[(1, 0)]).abs() < 1e-12);
        }
        let d = delay(&tdt(&a, 1, 0).unwrap()).unwrap();
        let want = line(0.01).delay() + line(0.02).delay();
        assert!((d - want).abs() < 1e-13, "{d} {want}");
    }

    #[test]
    fn a_narrow_stretch_reads_high_on_the_tdr_where_it_lies() {
        let f = uniform(20e9, 2001).unwrap();
        let z0 = 50.0;
        let w50 = 0.38e-3; // about 50 Ω on this stackup
        let seg = |w: f64, len: f64| Element::Line {
            geometry: micro(),
            w,
            len,
            loss: loss(),
        };
        let ch = [seg(w50, 0.02), seg(0.1e-3, 0.01), seg(w50, 0.02)];
        let net = build(&ch, &f, z0).unwrap();
        let z = tdr(&net, 0).unwrap();
        let t1 = 2.0 * ch[0].delay();
        let t2 = t1 + 2.0 * ch[1].delay();
        let mid = z.values[((t1 + t2) / 2.0 / z.dt) as usize];
        let narrow = micro().line(0.1e-3).z0;
        assert!((mid - narrow).abs() < 2.0, "{mid} against {narrow}");
        let before = z.values[(t1 / 2.0 / z.dt) as usize];
        assert!((before - micro().line(w50).z0).abs() < 1.5, "{before}");
    }

    #[test]
    fn a_pair_chain_of_legs_and_a_coupled_run_keeps_its_ports_in_order() {
        let f = uniform(5e9, 201).unwrap();
        let legs = Element::Legs(vec![line(0.005)], vec![line(0.003), line(0.004)]);
        let run = Element::Coupled {
            geometry: micro(),
            w: 0.2e-3,
            s: 0.15e-3,
            len: 0.02,
            loss: loss(),
        };
        let net = build(&[legs.clone(), run, legs], &f, 50.0).unwrap();
        assert_eq!(net.ports(), 4);
        // The n leg is 4 mm longer in all: its delay through is longer.
        let dp = delay(&tdt(&net, 2, 0).unwrap()).unwrap();
        let dn = delay(&tdt(&net, 3, 1).unwrap()).unwrap();
        let extra = line(0.004).delay();
        assert!(
            (dn - dp - extra).abs() < 2e-12,
            "{} against {extra}",
            dn - dp
        );
        // Reciprocal.
        for m in net.s() {
            assert!((m[(2, 0)] - m[(0, 2)]).abs() < 1e-12);
        }
    }

    #[test]
    fn a_block_on_its_own_grid_is_resampled_and_its_delay_estimated() {
        let coarse: Vec<f64> = (1..=100).map(|k| k as f64 * 1e8).collect();
        let blk = line(0.01).network(&coarse, 50.0).unwrap();
        let e = Element::Block(blk);
        assert!((e.delay() - line(0.01).delay()).abs() < 1e-14);
        let f = uniform(1e10, 101).unwrap();
        let a = build(&[e], &f, 50.0).unwrap();
        let b = build(&[line(0.01)], &f, 50.0).unwrap();
        for (x, y) in a.s().iter().zip(b.s()) {
            assert!((x[(1, 0)] - y[(1, 0)]).abs() < 1e-3);
        }
    }

    #[test]
    fn a_stub_and_a_terminated_end() {
        let f = uniform(10e9, 401).unwrap();
        let stub = Element::Stub {
            geometry: micro(),
            w: 0.35e-3,
            len: 0.005,
            loss: Loss::NONE,
        };
        let net = build(&[line(0.01), stub.clone(), line(0.01)], &f, 50.0).unwrap();
        // A quarter wave of 5 mm: the notch.
        let f0 = 1.0 / (4.0 * line(0.005).delay());
        let k = (f0 / f[1]).round() as usize;
        assert!(
            net.s()[k][(1, 0)].abs() < 0.1,
            "{}",
            net.s()[k][(1, 0)].abs()
        );
        let one = terminate(&net, 1, C64::real(50.0)).unwrap();
        assert_eq!(one.ports(), 1);
        assert_eq!(stub.delay(), 0.0);
    }

    #[test]
    fn a_mixed_width_chain_is_refused() {
        let f = [1e9];
        let legs = Element::Legs(vec![line(0.01)], vec![]);
        assert!(build(&[line(0.01), legs], &f, 50.0).is_err());
        assert!(build(&[], &f, 50.0).is_err());
    }
}
