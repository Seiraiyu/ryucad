//! The breakout's I²C bus simulated (ryueda 12.C, design 1144): an
//! overlay replayed after `breakout::script()` only where testbenches
//! are tested, so the breakout's own goldens never see it.
//!
//! It adds models written for this repo (no vendor data:
//! `library/spice/ryu_i2c.lib`, [`files`]), binds the breakout's
//! library components to them ([`bindings`]), adds a 47 kΩ resistor for
//! the pull-ups too weak to meet the bus's rise time ([`weak`]), and
//! writes the testbench `i2c` ([`bench`]).
//!
//! The testbench stands for one edge of the bus: the open-drain driver
//! holds SDA and SCL at 0 V and lets them go at 1 µs, and each line rises
//! through its pull-up into the bus's capacitance: both pins' and the
//! trace's. Every part on the lines is linear (the pull-ups, the pins'
//! capacitance and leakage, the trace), so a line's rise after the
//! release is its response, from a discharged bus, to the pull-ups'
//! supply stepping from 0 V to 3.3 V at that instant: the PULSE source
//! `release` on the 3V3 rail stands for the driver. (A testbench's
//! sources sit between the design's nets, and the bus has no net between
//! a driver and its line for a switch.) The LDO is left out (its output
//! is `release`), and the host's 5 V is a DC source.
//!
//! Its measures are I²C's rise time (UM10204's bus-line characteristics:
//! `t_r` from 30 % to 70 % of VDD, at most 1000 ns in standard mode): of
//! each line, over the window from the release on, against 1000 ns. The
//! thresholds are levels, 0.99 V and 2.31 V (30 % and 70 % of 3.3 V), as
//! the standard defines them, not fractions of the line's own swing,
//! which the leakage leaves short of 3.3 V.

#![allow(dead_code)]

use serde_json::json;

fn args(list: &[&str]) -> Vec<String> {
    list.iter().map(|s| (*s).to_owned()).collect()
}

/// The bus's trace and cable capacitance on each line, a stated number
/// (question 8 of 12.C's plan: a load in the testbench, not one derived
/// from the routed board): 100 pF, a breakout on a short cable to its
/// host.
pub const TRACE: &str = "100 pF";

/// The models, written for this repo from no vendor's data. A pin is its
/// input capacitance and its leakage to ground: 10 pF, the most I²C
/// allows an I/O pin (UM10204's I/O-stage `C_i`), since the BME280's
/// datasheet states none (an assumption), and 3.3 MΩ, 1 µA at 3.3 V, the
/// order of a CMOS input's leakage (an assumption too; UM10204 allows
/// 10 µA). The host is the far end of the connector: a controller's two
/// I²C pins, the same.
pub const RYU_I2C: &str = "\
* Models of the breakout's I2C pins, written for ryueda's tests (12.C):
* no vendor data. A pin is its input capacitance and its leakage.
* BME280_PINS: the sensor's SDI (SDA) and SCK (SCL); 10 pF each, the
* most I2C allows an I/O pin (UM10204's C_i), an assumption since the
* BME280's datasheet gives none; 1 uA at 3.3 V of leakage, an assumption.
.subckt BME280_PINS sda scl gnd
c_sda sda gnd 10p
c_scl scl gnd 10p
r_sda sda gnd 3.3e6
r_scl scl gnd 3.3e6
.ends BME280_PINS
* HOST_I2C: the host's SDA and SCL at the far end of the connector, the
* same.
.subckt HOST_I2C sda scl gnd
c_sda sda gnd 10p
c_scl scl gnd 10p
r_sda sda gnd 3.3e6
r_scl scl gnd 3.3e6
.ends HOST_I2C
";

/// The overlay's files, by path within the project.
pub fn files() -> Vec<(String, String)> {
    vec![("library/spice/ryu_i2c.lib".to_owned(), RYU_I2C.to_owned())]
}

/// The library's bindings and the weak pull-up: the BME280's SDI, SCK
/// and GND (pins 3, 4, 1) and the connector's SDA, SCL and GND (4, 3, 2)
/// on their models, the pull-ups a built-in resistor of their value, the
/// LDO left out; the capacitors are inferred from their values.
pub fn bindings() -> Vec<Vec<String>> {
    vec![
        args(&[
            "libcomp",
            "sim",
            "set",
            "bme280",
            "--model",
            "ryu_i2c.lib:BME280_PINS",
            "--pins",
            "3,4,1",
        ]),
        args(&[
            "libcomp",
            "sim",
            "set",
            "conn4",
            "--model",
            "ryu_i2c.lib:HOST_I2C",
            "--pins",
            "4,3,2",
        ]),
        args(&["libcomp", "sim", "set", "r_4k7", "--builtin", "r"]),
        args(&["libcomp", "sim", "set", "ap2112k", "--exclude"]),
        args(&[
            "libcomp",
            "create",
            "R 47k",
            "--symbol",
            "r",
            "--prefix",
            "R",
            "--value",
            "47k",
            "--footprint",
            "r_0402",
            "--manufacturer",
            "Yageo",
            "--mpn",
            "RC0402FR-0747KL",
        ]),
        args(&["libcomp", "sim", "set", "r_47k", "--builtin", "r"]),
    ]
}

/// I²C's thresholds on a 3.3 V bus: 30 % and 70 % of VDD (UM10204), as
/// the testbench writes them and in volts.
pub const V_LOW: &str = "0.99 V";
pub const V_HIGH: &str = "2.31 V";
pub const LEVELS: (f64, f64) = (0.99, 2.31);

/// The testbench's ops: the supplies, the trace's capacitance on each
/// line, a transient of 40 µs (seven time constants of the weak
/// pull-ups' bus), both lines probed and their rise times measured.
pub fn ops() -> String {
    let rise = |id: &str, of: &str| {
        json!({"op": "add", "measure": id, "of": of, "what": "rise_time", "analysis": "tran",
               "unit": "ns", "from": "1 us", "low": V_LOW, "high": V_HIGH, "limits": {"max": 1000}})
    };
    json!([
        {"op": "add", "source": "vin", "kind": "v", "at": ["rail:vin", "rail:gnd"], "dc": "5 V"},
        {"op": "add", "source": "release", "kind": "v", "at": ["rail:v3v3", "rail:gnd"],
         "wave": {"pulse": ["0", "3.3 V", "1 us", "10 ns", "10 ns", "1 s", "2 s"]}},
        {"op": "add", "load": "c_sda", "kind": "c", "at": ["sda", "rail:gnd"], "value": TRACE},
        {"op": "add", "load": "c_scl", "kind": "c", "at": ["scl", "rail:gnd"], "value": TRACE},
        {"op": "add", "analysis": "tran", "kind": "tran", "stop": "40 us", "max_step": "10 ns"},
        {"op": "add", "probe": "sda", "net": "sda"},
        {"op": "add", "probe": "scl", "net": "scl"},
        rise("sda_rise", "sda"),
        rise("scl_rise", "scl")
    ])
    .to_string()
}

/// The command writing the testbench `i2c`.
pub fn bench() -> Vec<String> {
    args(&[
        "sim",
        "create",
        "I2C rise",
        "--design",
        "board",
        "--ground",
        "rail:gnd",
        "--id",
        "i2c",
        "--ops",
        &ops(),
    ])
}

/// The pull-ups swapped to 47 kΩ: too weak for the bus.
pub fn weak() -> Vec<Vec<String>> {
    ["breakout/r1", "breakout/r2"]
        .iter()
        .map(|r| args(&["component", "edit", r, "--of", "r_47k"]))
        .collect()
}

/// The pull-ups back on 4.7 kΩ.
pub fn strong() -> Vec<Vec<String>> {
    ["breakout/r1", "breakout/r2"]
        .iter()
        .map(|r| args(&["component", "edit", r, "--of", "r_4k7"]))
        .collect()
}

/// The overlay after the breakout's script: the bindings and the
/// testbench (the files are [`files`]).
pub fn script() -> Vec<Vec<String>> {
    let mut out = bindings();
    out.push(bench());
    out
}

/// Each line's capacitance: both pins' and the trace's, in farads.
pub const LINE_C: f64 = 120e-12;

/// Each line's leakage to ground: both pins', 3.3 MΩ each, in ohms.
pub const LINE_LEAK: f64 = 1.65e6;

/// The bus's supply, in volts.
pub const VDD: f64 = 3.3;

/// A line's rise time from 0.99 V to 2.31 V (30 % and 70 % of VDD)
/// through a pull-up of `r` ohms, in seconds. The pull-up and the
/// leakage are a Thévenin source of `V = VDD·L/(r + L)` behind
/// `R = r·L/(r + L)`, so from a discharged bus the line is
/// `v(t) = V·(1 − e^(−t/τ))`, `τ = R·C`, and crosses `v` at
/// `−τ·ln(1 − v/V)`: the rise is `τ·ln((V − 0.99)/(V − 2.31))`. At 4.7 kΩ,
/// `V` = 3.2906 V and `τ` = 562.4 ns, so 479.6 ns (476.5 ns were 30 % to
/// 70 % of the line's own swing, `τ·ln(7/3)`); at 47 kΩ, `V` = 3.2086 V
/// and `τ` = 5.484 µs, so 4956 ns.
pub fn rise_time(r: f64) -> f64 {
    let v = VDD * LINE_LEAK / (r + LINE_LEAK);
    let tau = r * LINE_LEAK / (r + LINE_LEAK) * LINE_C;
    tau * ryu_math::ln((v - LEVELS.0) / (v - LEVELS.1))
}
