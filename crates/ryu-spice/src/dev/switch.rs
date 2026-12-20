//! Switches: SPICE3's voltage-controlled `S` (`SWload`) and
//! current-controlled `W` (`CSWload`) (Quarles 1989; Vladimirescu,
//! *The SPICE Book*, §2.6). A switch is a conductance `1/ron` when on
//! and `1/roff` when off, with hysteresis: it turns on when its control
//! passes `vt + vh` (`it + ih`), off when it falls below `vt − vh`
//! (`it − ih`), and keeps its state between.
//!
//! Its one state is 1 (on) or 0 (off). The state it compares with is
//! the previous iterate's in `Dc` and `TranOp` (so a DC sweep's points
//! follow one another through the band), the last accepted time
//! point's (`state1`) in `Tran` (so a rejected step leaves no trace),
//! and its initial state (`on`, else off) until an operating point's
//! iterations first converge (`Init::Junction` and `Init::Fix`, as
//! `SWload` does under `MODEINITJCT` and `MODEINITFIX`), so a control
//! inside the band leaves it where its keyword put it, whatever the
//! first iterate was. A change from the previous iterate's
//! state marks the iteration unconverged. Like SPICE3, nothing else is
//! done when a switch changes state inside a time step: the step's
//! Newton runs again with the new conductance, and the step is then
//! judged by the truncation error of the circuit's charges like any
//! other (a capacitor whose current jumps asks for a shorter step).

use crate::Error;
use crate::circuit::{ModelParams, Node};
use crate::core::{AcLoad, C64, Device, Init, Load, Mode, Trunc, Var};

/// What controls a switch.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Control {
    /// `v(cp) − v(cn)` (`S`).
    Voltage(Node, Node),
    /// A branch current (`W`).
    Current(Var),
}

/// A switch's model: threshold, hysteresis and resistances.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SwitchModel {
    /// `vt` or `it`.
    pub threshold: f64,
    /// `vh` or `ih`, not negative.
    pub hysteresis: f64,
    pub ron: f64,
    pub roff: f64,
}

impl SwitchModel {
    /// Read from a `sw` model (`vt vh ron roff`) or a `csw` one
    /// (`it ih ron roff`), with SPICE3's defaults: threshold and
    /// hysteresis 0, `ron` 1 Ω, `roff` 1/gmin = 1e12 Ω. `element` is the
    /// switch, named by a refusal: a model of the other kind, a
    /// negative hysteresis (ngspice's smooth switch, not taken), a
    /// resistance that isn't finite and positive, or a value that isn't
    /// finite, are `Error::Invalid`.
    pub fn read(element: &str, model: &ModelParams, current: bool) -> Result<SwitchModel, Error> {
        let bad = |message: String| Error::Invalid {
            element: element.to_owned(),
            message,
        };
        let (kind, t, h) = if current {
            ("csw", "it", "ih")
        } else {
            ("sw", "vt", "vh")
        };
        if model.kind != kind {
            return Err(bad(format!(
                "model {} is a {} model, not {kind}",
                model.name, model.kind
            )));
        }
        let m = SwitchModel {
            threshold: model.or(t, 0.0),
            hysteresis: model.or(h, 0.0),
            ron: model.or("ron", 1.0),
            roff: model.or("roff", 1e12),
        };
        if !(m.threshold.is_finite() && m.hysteresis.is_finite()) {
            return Err(bad(format!(
                "model {}'s {t} and {h} must be finite",
                model.name
            )));
        }
        if m.hysteresis < 0.0 {
            return Err(bad(format!(
                "model {}'s {h} {} is negative (a smooth switch, which isn't taken)",
                model.name, m.hysteresis
            )));
        }
        for (p, r) in [("ron", m.ron), ("roff", m.roff)] {
            if !(r.is_finite() && r > 0.0) {
                return Err(bad(format!(
                    "model {}'s {p} {r} must be finite and positive",
                    model.name
                )));
            }
        }
        Ok(m)
    }

    /// The state after seeing `control`, from `previous` (true is on).
    pub fn decide(&self, control: f64, previous: bool) -> bool {
        if control > self.threshold + self.hysteresis {
            true
        } else if control < self.threshold - self.hysteresis {
            false
        } else {
            previous
        }
    }
}

/// A voltage- or current-controlled switch between `p` and `n`.
#[derive(Clone, Debug)]
pub struct Switch {
    name: String,
    p: Node,
    n: Node,
    control: Control,
    model: SwitchModel,
    initial: bool,
    s: usize,
}

impl Switch {
    /// A switch from `p` to `n` controlled by `control`; `on` its
    /// initial state (`None` is off, as SPICE3 starts it).
    pub fn new(
        name: &str,
        p: Node,
        n: Node,
        control: Control,
        model: SwitchModel,
        on: Option<bool>,
    ) -> Switch {
        Switch {
            name: name.to_owned(),
            p,
            n,
            control,
            model,
            initial: on.unwrap_or(false),
            s: 0,
        }
    }

    fn conductance(&self, on: bool) -> f64 {
        1.0 / if on { self.model.ron } else { self.model.roff }
    }
}

impl Device for Switch {
    fn name(&self) -> &str {
        &self.name
    }

    fn states(&self) -> usize {
        2
    }

    fn set_states(&mut self, first: usize) {
        self.s = first;
    }

    fn load(&self, ctx: &mut Load) {
        let control = match self.control {
            Control::Voltage(cp, cn) => ctx.vd(cp, cn),
            Control::Current(br) => ctx.v(br),
        };
        let last = ctx.state0[self.s] != 0.0;
        let previous = if ctx.init != Init::Float {
            self.initial
        } else if ctx.mode == Mode::Tran {
            ctx.state1[self.s] != 0.0
        } else {
            last
        };
        let on = self.model.decide(control, previous);
        if ctx.init != Init::Junction && on != last {
            ctx.unconverged(&self.name);
        }
        ctx.state0[self.s] = if on { 1.0 } else { 0.0 };
        ctx.state0[self.s + 1] = control;
        ctx.conductance(self.p, self.n, self.conductance(on));
    }

    fn trunc(&self, ctx: &Trunc) -> f64 {
        let [s0, s1, ..] = ctx.states;
        let control = s0[self.s + 1];
        let change = control - s1[self.s + 1];
        let margin = match self.control {
            Control::Voltage(..) => 0.05,
            Control::Current(_) => 5e-5,
        };
        let on = s0[self.s] != 0.0;
        let m = self.model;
        if !on {
            let to = m.threshold + m.hysteresis;
            if control < to && change > 0.0 {
                return ((to - control) * 0.75 + margin) / change * ctx.deltas[0];
            }
        } else {
            let to = m.threshold - m.hysteresis;
            if control > to && change < 0.0 {
                return ((to - control) * 0.75 - margin) / change * ctx.deltas[0];
            }
        }
        f64::INFINITY
    }

    fn ac_load(&self, ctx: &mut AcLoad) {
        let on = ctx.state0[self.s] != 0.0;
        ctx.conductance(self.p, self.n, C64::real(self.conductance(on)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn model(kind: &str, values: &[(&str, f64)]) -> ModelParams {
        ModelParams {
            name: "m".into(),
            kind: kind.into(),
            values: values.iter().map(|(k, v)| (k.to_string(), *v)).collect(),
            line: 1,
        }
    }

    #[test]
    fn a_switch_takes_spice3s_defaults() {
        let m = SwitchModel::read("s1", &model("sw", &[]), false).unwrap();
        assert_eq!(
            m,
            SwitchModel {
                threshold: 0.0,
                hysteresis: 0.0,
                ron: 1.0,
                roff: 1e12
            }
        );
        let c =
            SwitchModel::read("w1", &model("csw", &[("it", 1e-3), ("ih", 2e-4)]), true).unwrap();
        assert_eq!((c.threshold, c.hysteresis), (1e-3, 2e-4));
    }

    #[test]
    fn hysteresis_keeps_the_state_inside_the_band() {
        let m = SwitchModel {
            threshold: 1.0,
            hysteresis: 0.5,
            ron: 1.0,
            roff: 1e6,
        };
        assert!(m.decide(1.6, false));
        assert!(!m.decide(0.4, true));
        assert!(m.decide(1.2, true) && m.decide(0.6, true));
        assert!(!m.decide(1.4, false));
    }

    #[test]
    fn a_model_a_switch_cannot_take_is_invalid() {
        for (kind, values, current) in [
            ("csw", vec![], false),
            ("sw", vec![("ron", 0.0)], false),
            ("sw", vec![("roff", -1.0)], false),
            ("sw", vec![("vh", -0.1)], false),
            ("csw", vec![("it", f64::NAN)], true),
        ] {
            assert!(
                matches!(
                    SwitchModel::read("s1", &model(kind, &values), current),
                    Err(Error::Invalid { element, .. }) if element == "s1"
                ),
                "{kind} {values:?}"
            );
        }
    }
    use crate::core::Options;

    /// The step `SWtrunc` allows, from states `[on, control]` now and a
    /// step `delta` back.
    fn allowed(s: &Switch, now: [f64; 2], before: [f64; 2], delta: f64) -> f64 {
        let o = Options::default();
        let none = [0.0; 2];
        s.trunc(&Trunc {
            states: [&now, &before, &none, &none],
            deltas: [delta; 4],
            integration: crate::core::Integration::default(),
            options: &o,
        })
    }

    /// `SWtrunc` by hand (vt 1, vh 0.5: on at 1.5, off at 0.5). Off with
    /// the control rising 0.1 V a 10 µs step from 1.4 V, it may go
    /// `(0.1·0.75 + 0.05)/0.1` steps, 12.5 µs. On and falling from
    /// 0.6 V, the same. A control moving away from its threshold, or
    /// past it, doesn't limit the step. A current-controlled switch's
    /// margin is 5e-5 A.
    #[test]
    fn the_step_stops_short_of_the_next_threshold() {
        let m = SwitchModel {
            threshold: 1.0,
            hysteresis: 0.5,
            ron: 10.0,
            roff: 1e6,
        };
        let s = Switch::new("s1", 1, 0, Control::Voltage(2, 0), m, None);
        let near = |a: f64, b: f64| (a - b).abs() <= 1e-12 * b;
        assert!(near(allowed(&s, [0.0, 1.4], [0.0, 1.3], 1e-5), 1.25e-5));
        assert!(near(allowed(&s, [1.0, 0.6], [1.0, 0.7], 1e-5), 1.25e-5));
        assert_eq!(allowed(&s, [0.0, 1.3], [0.0, 1.4], 1e-5), f64::INFINITY);
        assert_eq!(allowed(&s, [1.0, 1.6], [1.0, 1.4], 1e-5), f64::INFINITY);
        let m = SwitchModel {
            threshold: 1e-3,
            hysteresis: 0.0,
            ron: 10.0,
            roff: 1e6,
        };
        let w = Switch::new("w1", 1, 0, Control::Current(3), m, None);
        assert!(near(
            allowed(&w, [0.0, 0.9e-3], [0.0, 0.8e-3], 1e-5),
            1.25e-5
        ));
    }

    /// The control's value is kept beside the state, every load.
    #[test]
    fn the_control_is_kept_beside_the_state() {
        let m = SwitchModel {
            threshold: 1.0,
            hysteresis: 0.5,
            ron: 10.0,
            roff: 1e6,
        };
        let s = Switch::new("s1", 1, 0, Control::Voltage(2, 0), m, None);
        assert_eq!(s.states(), 2);
        let states = crate::dev::testing::settle(&s, &[0.0, 0.0, 1.7]);
        assert_eq!(states, [1.0, 1.7]);
    }
}
