//! Resistors, capacitors and inductors: SPICE3's `RESload`, `CAPload`
//! and `INDload` (Quarles 1989; Nagel 1975, ch. 3), with their AC
//! admittances (`RESacLoad`, `CAPacLoad`, `INDacLoad`).

use crate::Error;
use crate::circuit::Node;
use crate::core::{AcLoad, C64, Device, Load};

fn invalid(element: &str, message: String) -> Error {
    Error::Invalid {
        element: element.to_owned(),
        message,
    }
}

/// A linear resistor: a conductance `1/r` between its nodes, in every
/// analysis. A negative resistance is allowed, as SPICE allows it.
#[derive(Clone, Debug)]
pub struct Resistor {
    name: String,
    a: Node,
    b: Node,
    g: f64,
}

impl Resistor {
    /// A resistor of `r` ohms from `a` to `b`; zero or not finite is
    /// `Error::Invalid`.
    pub fn new(name: &str, a: Node, b: Node, r: f64) -> Result<Resistor, Error> {
        if r == 0.0 || !r.is_finite() {
            return Err(invalid(
                name,
                format!("resistance {r} must be finite and non-zero"),
            ));
        }
        Ok(Resistor {
            name: name.to_owned(),
            a,
            b,
            g: 1.0 / r,
        })
    }

    /// Its conductance, siemens.
    pub fn conductance(&self) -> f64 {
        self.g
    }
}

impl Device for Resistor {
    fn name(&self) -> &str {
        &self.name
    }

    fn load(&self, ctx: &mut Load) {
        ctx.conductance(self.a, self.b, self.g);
    }

    fn ac_load(&self, ctx: &mut AcLoad) {
        ctx.conductance(self.a, self.b, C64::real(self.g));
    }
}
