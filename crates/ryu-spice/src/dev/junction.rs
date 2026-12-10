//! What the semiconductor devices share: SPICE3's physical constants,
//! the thermal voltage and silicon's band gap, the temperature scaling
//! of a junction's potential and capacitance, the depletion charge with
//! its forward-bias linearisation, Meyer's gate capacitances and the
//! Newton step limits (SPICE3f5's `devsup.c`: `DEVpnjlim`, `DEVfetlim`,
//! `DEVlimvds`, `DEVqmeyer`; Nagel 1975, §5; Quarles 1989).

use crate::Error;
use crate::circuit::{Flat, ModelParams};

/// Boltzmann's constant, J/K, as SPICE3 writes it (`CONSTboltz`).
pub const BOLTZMANN: f64 = 1.3806226e-23;

/// The electron's charge, C (`CHARGE`).
pub const CHARGE: f64 = 1.6021918e-19;

/// `k/q`, V/K (`CONSTKoverQ`).
pub const K_OVER_Q: f64 = BOLTZMANN / CHARGE;

/// The temperature SPICE3 refers band gaps and potentials to, K
/// (`REFTEMP`, 27 °C).
pub const REFTEMP: f64 = 300.15;

/// The permittivity of free space, F/m.
pub const EPS0: f64 = 8.854214871e-12;

/// Silicon's permittivity, F/m (`EPSSIL`).
pub const EPSSIL: f64 = 11.7 * EPS0;

/// Silicon dioxide's permittivity, F/m.
pub const EPSOX: f64 = 3.9 * EPS0;

/// Silicon's intrinsic carrier density at 300 K, per m³ (SPICE3's
/// 1.45e16 per cm³).
pub const NI: f64 = 1.45e16;

/// Converts °C to kelvin.
pub const CELSIUS: f64 = 273.15;

/// The temperatures a device is built for, kelvin: the circuit's, and
/// the nominal one its model's parameters were measured at unless the
/// model gives its own `tnom`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Temps {
    pub temp: f64,
    pub tnom: f64,
}

impl Temps {
    /// The circuit's temperatures (`.temp`, `.options tnom=`).
    pub fn of(flat: &Flat) -> Temps {
        Temps {
            temp: flat.temp + CELSIUS,
            tnom: flat.tnom + CELSIUS,
        }
    }

    /// The model's nominal temperature: its `tnom` (°C) when given.
    pub fn tnom_of(&self, model: &ModelParams) -> f64 {
        model.get("tnom").map_or(self.tnom, |c| c + CELSIUS)
    }
}

/// `kT/q` at `t` kelvin.
pub fn thermal_voltage(t: f64) -> f64 {
    K_OVER_Q * t
}

/// Silicon's band gap at `t` kelvin, eV: `1.16 − 7.02e-4·T²/(T + 1108)`
/// (SPICE3's `egfet`, after Thurmond 1975).
pub fn egap(t: f64) -> f64 {
    1.16 - (7.02e-4 * t * t) / (t + 1108.0)
}

/// SPICE3's `pbfact` at `t`: how a junction's built-in potential moves
/// from `REFTEMP` to `t`, `−2·vt·(1.5·ln(T/Tref) + q·arg)` with
/// `arg = −Eg(T)/(2kT) + Eg(Tref)/(2k·Tref)` (1.1150877 eV is
/// `egap(REFTEMP)`).
pub fn pbfact(t: f64) -> f64 {
    let vt = thermal_voltage(t);
    let arg = -egap(t) / (2.0 * BOLTZMANN * t) + 1.1150877 / (BOLTZMANN * (REFTEMP + REFTEMP));
    -2.0 * vt * (1.5 * ryu_math::ln(t / REFTEMP) + CHARGE * arg)
}

/// A junction's potential at `t` and the factor its zero-bias
/// capacitance takes from `tnom` to `t`, for grading coefficient `m`
/// and potential `pot` at `tnom` (SPICE3's `DIOtemp`, `BJTtemp` and
/// `MOS1temp`): the potential is referred to `REFTEMP` (`pbo`), moved to
/// `t`, and the capacitance follows `1 + m·(4e-4·(T − Tref) − (pb − pbo)/pbo)`.
pub fn junction_at(pot: f64, m: f64, tnom: f64, t: f64) -> (f64, f64) {
    let fact1 = tnom / REFTEMP;
    let fact2 = t / REFTEMP;
    let pbo = (pot - pbfact(tnom)) / fact1;
    let gmaold = (pot - pbo) / pbo;
    let mut capfact = 1.0 / (1.0 + m * (4e-4 * (tnom - REFTEMP) - gmaold));
    let tpot = fact2 * pbo + pbfact(t);
    let gmanew = (tpot - pbo) / pbo;
    capfact *= 1.0 + m * (4e-4 * (t - REFTEMP) - gmanew);
    (tpot, capfact)
}

/// `x^-m` for `x > 0`, through `exp(−m·ln x)` as SPICE3 writes it.
pub fn pow_neg(x: f64, m: f64) -> f64 {
    ryu_math::exp(-m * ryu_math::ln(x))
}

/// A junction's depletion charge: `cz·pb·(1 − (1 − v/pb)^(1−m))/(1 − m)`
/// below `fc·pb`, and above it the charge of the capacitance continued
/// linearly from `fc·pb` (SPICE2's forward-bias linearisation; Nagel
/// 1975, §4.2): `cz·f1 + cz/f2·(f3·(v − fc·pb) + m/(2pb)·(v² − (fc·pb)²))`
/// with `f1 = pb·(1 − (1 − fc)^(1−m))/(1 − m)`, `f2 = (1 − fc)^(1+m)`,
/// `f3 = 1 − fc·(1 + m)`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Depletion {
    /// Zero-bias capacitance, F.
    pub cz: f64,
    /// Built-in potential, V.
    pub pot: f64,
    /// Grading coefficient, below 1.
    pub m: f64,
    /// `fc·pot`, where the linear continuation starts.
    pub depcap: f64,
    f1: f64,
    f2: f64,
    f3: f64,
}

impl Depletion {
    /// The depletion of a junction of zero-bias capacitance `cz`,
    /// potential `pot`, grading `m` (below 1) and forward-bias
    /// coefficient `fc` (below 1).
    pub fn new(cz: f64, pot: f64, m: f64, fc: f64) -> Depletion {
        let xfc = ryu_math::ln(1.0 - fc);
        Depletion {
            cz,
            pot,
            m,
            depcap: fc * pot,
            f1: pot * (1.0 - ryu_math::exp((1.0 - m) * xfc)) / (1.0 - m),
            f2: ryu_math::exp((1.0 + m) * xfc),
            f3: 1.0 - fc * (1.0 + m),
        }
    }

    /// The charge and the capacitance at `v`.
    pub fn at(&self, v: f64) -> (f64, f64) {
        if self.cz == 0.0 {
            return (0.0, 0.0);
        }
        let (cz, pot, m) = (self.cz, self.pot, self.m);
        if v < self.depcap {
            let arg = 1.0 - v / pot;
            let sarg = pow_neg(arg, m);
            (pot * cz * (1.0 - arg * sarg) / (1.0 - m), cz * sarg)
        } else {
            let czf2 = cz / self.f2;
            let d = self.depcap;
            (
                cz * self.f1 + czf2 * (self.f3 * (v - d) + (m / (pot + pot)) * (v * v - d * d)),
                czf2 * (self.f3 + m * v / pot),
            )
        }
    }
}

/// SPICE3's `DEVpnjlim`: limits a junction's new voltage `vnew` against
/// its last `vold` where the exponential is steep (above `vcrit`, by
/// more than `2·vt`), stepping it logarithmically. The voltage, and
/// whether it was limited.
pub fn pnjlim(vnew: f64, vold: f64, vt: f64, vcrit: f64) -> (f64, bool) {
    if vnew > vcrit && (vnew - vold).abs() > vt + vt {
        let v = if vold > 0.0 {
            let arg = 1.0 + (vnew - vold) / vt;
            if arg > 0.0 {
                vold + vt * ryu_math::ln(arg)
            } else {
                vcrit
            }
        } else {
            vt * ryu_math::ln(vnew / vt)
        };
        (v, true)
    } else {
        (vnew, false)
    }
}

/// A junction's critical voltage: where its current's curvature is
/// largest, `vte·ln(vte/(√2·is))` (SPICE3's `tVcrit`).
pub fn vcrit(vte: f64, is: f64) -> f64 {
    vte * ryu_math::ln(vte / (std::f64::consts::SQRT_2 * is))
}

/// SPICE3's `DEVfetlim`: limits a FET's new gate voltage `vnew` against
/// its last `vold` around the threshold `vto`, so one Newton step
/// neither jumps across the threshold nor far beyond it.
pub fn fetlim(vnew: f64, vold: f64, vto: f64) -> f64 {
    let vtsthi = (2.0 * (vold - vto)).abs() + 2.0;
    let vtstlo = vtsthi / 2.0 + 2.0;
    let vtox = vto + 3.5;
    let delv = vnew - vold;
    let mut v = vnew;
    if vold >= vto {
        if vold >= vtox {
            if delv <= 0.0 {
                // Going off.
                if vnew >= vtox {
                    if -delv > vtstlo {
                        v = vold - vtstlo;
                    }
                } else {
                    v = vnew.max(vto + 2.0);
                }
            } else if delv >= vtsthi {
                // Staying on.
                v = vold + vtsthi;
            }
        } else if delv <= 0.0 {
            // The middle region, decreasing.
            v = vnew.max(vto - 0.5);
        } else {
            // The middle region, increasing.
            v = vnew.min(vto + 4.0);
        }
    } else if delv <= 0.0 {
        // Off, going further off.
        if -delv > vtsthi {
            v = vold - vtsthi;
        }
    } else {
        // Off, turning on.
        let vtemp = vto + 0.5;
        if vnew <= vtemp {
            if delv > vtstlo {
                v = vold + vtstlo;
            }
        } else {
            v = vtemp;
        }
    }
    v
}

/// SPICE3's `DEVlimvds`: limits a FET's new drain-source voltage against
/// its last.
pub fn limvds(vnew: f64, vold: f64) -> f64 {
    if vold >= 3.5 {
        if vnew > vold {
            vnew.min(3.0 * vold + 2.0)
        } else if vnew < 3.5 {
            vnew.max(2.0)
        } else {
            vnew
        }
    } else if vnew > vold {
        vnew.min(4.0)
    } else {
        vnew.max(-0.5)
    }
}

/// Meyer's gate capacitances (SPICE3's `DEVqmeyer`; Meyer 1971), each
/// half its value as SPICE3 stores it, so the average of two time
/// points' halves is the capacitance over the step: `(cgs, cgd, cgb)`
/// for gate-source `vgs`, gate-drain `vgd`, threshold `von`, saturation
/// voltage `vdsat`, surface potential `phi` and gate oxide capacitance
/// `cox` (F, the whole gate's). In saturation `cgs` is `cox/3`, so the
/// capacitance is `2/3·cox`.
pub fn qmeyer(vgs: f64, vgd: f64, von: f64, vdsat: f64, phi: f64, cox: f64) -> (f64, f64, f64) {
    let vgst = vgs - von;
    if vgst <= -phi {
        (0.0, 0.0, cox / 2.0)
    } else if vgst <= -phi / 2.0 {
        (0.0, 0.0, -vgst * cox / (2.0 * phi))
    } else if vgst <= 0.0 {
        (
            vgst * cox / (1.5 * phi) + cox / 3.0,
            0.0,
            -vgst * cox / (2.0 * phi),
        )
    } else {
        let vds = vgs - vgd;
        if vdsat <= vds {
            (cox / 3.0, 0.0, 0.0)
        } else {
            let vddif = 2.0 * vdsat - vds;
            let vddif1 = vdsat - vds;
            let vddif2 = vddif * vddif;
            (
                cox * (1.0 - vddif1 * vddif1 / vddif2) / 3.0,
                cox * (1.0 - vdsat * vdsat / vddif2) / 3.0,
                0.0,
            )
        }
    }
}

/// `Error::Invalid` for `element`.
pub fn invalid(element: &str, message: String) -> Error {
    Error::Invalid {
        element: element.to_owned(),
        message,
    }
}

/// The model parameter `name` (else `default`), refused as
/// `Error::Invalid` for `element` unless `ok` holds for it.
pub fn param(
    element: &str,
    model: &ModelParams,
    name: &str,
    default: f64,
    ok: fn(f64) -> bool,
    what: &str,
) -> Result<f64, Error> {
    let v = model.or(name, default);
    if v.is_finite() && ok(v) {
        Ok(v)
    } else {
        Err(invalid(
            element,
            format!("model {}'s {name} = {v} must be {what}", model.name),
        ))
    }
}

/// A finite value above zero.
pub fn positive(v: f64) -> bool {
    v > 0.0
}

/// A finite value not below zero.
pub fn non_negative(v: f64) -> bool {
    v >= 0.0
}

/// A grading coefficient: in `[0, 1)`.
pub fn grading(v: f64) -> bool {
    (0.0..1.0).contains(&v)
}

/// Anything finite.
pub fn any(_: f64) -> bool {
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_thermal_voltage_at_room_temperature_is_25_9_millivolts() {
        // kT/q at 300.15 K with SPICE3's constants.
        let vt = thermal_voltage(REFTEMP);
        assert!((vt - 0.025864).abs() < 1e-6, "{vt}");
        // The band gap SPICE3 refers to: 1.1150877 eV at 300.15 K.
        assert!(
            (egap(REFTEMP) - 1.1150877).abs() < 1e-7,
            "{}",
            egap(REFTEMP)
        );
    }

    #[test]
    fn a_junction_at_its_nominal_temperature_is_unchanged() {
        let (pot, fact) = junction_at(0.8, 0.5, 300.15, 300.15);
        assert!((pot - 0.8).abs() < 1e-15 && (fact - 1.0).abs() < 1e-15);
        // Hotter: the potential falls, about 1.6 mV/K at 0.8 V in
        // silicon, and the capacitance rises.
        let (hot, f) = junction_at(0.8, 0.5, 300.15, 350.15);
        let slope = (hot - 0.8) / 50.0;
        assert!((-2.0e-3..-1.2e-3).contains(&slope), "{slope}");
        assert!(f > 1.0);
    }

    #[test]
    fn the_depletion_charge_is_continuous_and_its_derivative_is_the_capacitance() {
        let d = Depletion::new(1e-12, 0.7, 0.4, 0.5);
        // Across fc·pb the charge and the capacitance are continuous.
        let (q1, c1) = d.at(0.35 - 1e-12);
        let (q2, c2) = d.at(0.35);
        // (The step of 1e-12 V moves the charge by c·1e-12 ≈ 1.3e-24 C.)
        assert!((q1 - q2).abs() < 1e-23 && (c1 - c2).abs() < 1e-20);
        // The capacitance is dq/dv, by central differences (error
        // O(h²·q''') ≈ 1e-12 relative at h = 1e-6).
        for v in [-3.0, -0.5, 0.0, 0.2, 0.34, 0.36, 0.6, 1.0] {
            let h = 1e-6;
            let dq = (d.at(v + h).0 - d.at(v - h).0) / (2.0 * h);
            let c = d.at(v).1;
            assert!((dq - c).abs() < 1e-8 * c, "{v}: {dq} {c}");
        }
        // Reverse biased: cz/(1 − v/pb)^m exactly.
        let want = 1e-12 / ryu_math::pow(1.0 + 2.0 / 0.7, 0.4);
        assert!((d.at(-2.0).1 - want).abs() < 1e-14 * want);
    }

    #[test]
    fn pnjlim_steps_logarithmically_above_the_critical_voltage() {
        let vt = 0.025;
        // Below vcrit: untouched.
        assert_eq!(pnjlim(0.5, 0.0, vt, 0.6), (0.5, false));
        // From 0.6 asking 5 V: vold + vt·ln(1 + Δ/vt).
        let (v, lim) = pnjlim(5.0, 0.6, vt, 0.6);
        assert!(lim);
        assert_eq!(v, 0.6 + vt * ryu_math::ln(1.0 + 4.4 / vt));
        // From reverse bias: vt·ln(vnew/vt).
        assert_eq!(pnjlim(5.0, -1.0, vt, 0.6).0, vt * ryu_math::ln(5.0 / vt));
        // A small step above vcrit isn't limited.
        assert_eq!(pnjlim(0.7, 0.69, vt, 0.6), (0.7, false));
    }

    #[test]
    fn fetlim_holds_the_gate_near_the_threshold() {
        // Off, turning far on: held at vto + 0.5.
        assert_eq!(fetlim(10.0, 0.0, 1.0), 1.5);
        // In the middle region, increasing: at most vto + 4.
        assert_eq!(fetlim(10.0, 2.0, 1.0), 5.0);
        // Well on, a large rise: vold + |2(vold − vto)| + 2.
        assert_eq!(fetlim(20.0, 5.0, 1.0), 15.0);
        // Well on, going off below vto + 3.5: held at vto + 2.
        assert_eq!(fetlim(0.0, 5.0, 1.0), 3.0);
        // A small step is untouched.
        assert_eq!(fetlim(5.1, 5.0, 1.0), 5.1);
    }

    #[test]
    fn limvds_bounds_the_drain_step() {
        assert_eq!(limvds(10.0, 0.0), 4.0);
        assert_eq!(limvds(-3.0, 0.0), -0.5);
        assert_eq!(limvds(30.0, 4.0), 14.0);
        assert_eq!(limvds(0.0, 4.0), 2.0);
        assert_eq!(limvds(3.7, 4.0), 3.7);
    }

    #[test]
    fn meyer_gives_two_thirds_of_the_oxide_in_saturation() {
        // Saturation: cgs = cox/3 (half of 2/3·cox), cgd = cgb = 0.
        assert_eq!(
            qmeyer(3.0, 0.0, 1.0, 2.0, 0.6, 3e-15),
            (3e-15 / 3.0, 0.0, 0.0)
        );
        // At vds = 0 in strong inversion: cgs = cgd = cox/4 (half of cox/2).
        let (cgs, cgd, cgb) = qmeyer(3.0, 3.0, 1.0, 2.0, 0.6, 4e-15);
        assert!((cgs - 1e-15).abs() < 1e-30 && (cgd - 1e-15).abs() < 1e-30 && cgb == 0.0);
        // Accumulation: all to the bulk.
        assert_eq!(qmeyer(-5.0, -5.0, 1.0, 0.0, 0.6, 2e-15), (0.0, 0.0, 1e-15));
    }
}
