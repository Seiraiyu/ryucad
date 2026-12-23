//! Testbenches (design 1144, 12.C): `sims/<id>.json`, kind `ryueda.sim`,
//! format 1, in a design project. A testbench names a design, the net its
//! circuit's ground is, the stimulus (sources), extra loads, extra model
//! files, the analyses to run, what to probe and what to measure, each
//! measure with its unit and limits. It never holds results: a run's
//! answer is derived data, cached by the session and never written to
//! the project.
//!
//! Net references are the flattened netlist's stable IDs (`netlist`):
//! a net by its ID through instances (`sda`, `s1/mid`), a rail
//! (`rail:gnd`), a port no net holds (`s1/port:sda`). They may carry the
//! design's prefix (`board:sda`), which is dropped as the file is
//! written, as a board's net references are. A renamed net keeps its ID,
//! so a testbench survives a rename.
//!
//! Values are text in their unit, as a component's value is
//! (`sim::value::read`): `3.3 V`, `10 ns`, `4k7`, `1 kHz`, or a bare
//! number in the SI unit (`10n`). Measures' limits are numbers in the
//! measure's own `unit`.
//!
//! [`judge`] checks a testbench on its own (the file's shape: IDs,
//! values, which measure reads which analysis); [`judge_in`] against the
//! project (its design, net references, pins, scope and model files).

use crate::error::{Code, Result};
use crate::fault::Fault;
use crate::id::Id;
use crate::library::Loaded;
use crate::source::{Kind, Source, join};
use ryu_doc::units::Dim;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

/// The op schema, as `sim create --help` and `sim edit --help` print it
/// (round sim-1): every member, field and form, so an agent writes a
/// valid testbench without trial and error. The measures' table is
/// checked against [`takes`].
pub const OPS_HELP: &str = r#"Ops (a JSON list, applied in order, all or nothing):
  {"op": "add", "<member>": "<id>", <fields>}   add a member
  {"op": "set", "<member>": "<id>", <fields>}   change the fields given;
                                               null removes an optional one
  {"op": "remove", "<member>": "<id>"}          remove it
  {"op": "set", "name"|"ground"|"scope"|"limits": ...}   the testbench's own
<member> is one of node, source, load, model (named by its file),
analysis, probe, measure. Net references are the netlist's IDs (sda,
rail:gnd, s1/port:sda; `ryueda sim nets` lists them as a testbench
writes them), or node:<id>, a node of the testbench's own. Values are text with their
units ("3.3 V", "10 ns", "100 pF", "4k7", "1 kHz"); a bare number is in
the SI unit ("10n"). IDs are 1 to 63 of a-z, 0-9, _ and -.

Testbench's own fields:
  "ground"   the net that is SPICE's node 0 (rail:gnd): required, never
             guessed
  "scope"    a block occurrence's instance path (s1): only its parts run
  "limits"   caps on a run: {"time_points", "freq_points",
             "sweep_points", "elements"}, positive integers

node: a node of the testbench's own, between the design's nets, for a
  fixture: a driver behind its resistance, a filter on a probe. Written
  node:<id> wherever a net is taken (a source's or load's "at", a
  probe's "net"); never "ground". At least two sources or loads touch it.
  "description"  what it is, optional
  An open-drain driver behind 25 ohm: {"op": "add", "node": "drv"},
  {"op": "add", "source": "pull", "kind": "v", "at": ["node:drv",
  "rail:gnd"], "wave": {"pulse": ["3.3 V", "0", "0", "1 ns", "1 ns",
  "1 us", "2 us"]}}, {"op": "add", "load": "rdrv", "kind": "r", "at":
  ["node:drv", "sda"], "value": "25 ohm"}

source: an independent source between two nets
  "kind"     "v" or "i"
  "at"       [plus net, minus net]; a current flows from plus through the
             source to minus
  "dc"       its DC value ("3.3 V", "1 mA"); a dc analysis sweeps it.
             Absent: 0, or with a wave the wave's value at t = 0
  "ac"       AC magnitude for an ac analysis ("1 V")
  "ac_phase" AC phase in degrees, a number (needs "ac")
  "wave"     its transient waveform, an object with one key:
    {"pulse": [v1, v2, delay, rise, fall, width, period]}
    {"sin":   [offset, amplitude, frequency, delay, damping, phase]}
              damping in 1/s ("100 Hz"), phase in degrees ("90")
    {"exp":   [v1, v2, rise delay, rise tau, fall delay, fall tau]}
              each a list of text values: at least the first two, the
              rest SPICE's defaults; v1, v2, offset and amplitude in the
              source's unit, the rest times
    {"pwl":   [[time, value], ...]}  pairs of text, at least one, times
              not decreasing: {"pwl": [["0 s", "0 V"], ["1 us", "3.3 V"]]}

load: a part the design lacks, between two nets
  "kind"     "r", "c" or "l", or "s", a switch the clock drives
  "at"       [net, net]
  "value"    "4k7", "100 pF", "10 uH" (r, c and l; a switch takes none)
  A switch ("s") is closed from "on" until "off", open otherwise: an
  open-drain driver letting go is {"kind": "s", "at": ["sda",
  "rail:gnd"], "off": "1 us", "ron": "10 ohm"}, closed from the start
  until 1 us. Its fields:
  "on"       a time it closes ("0 s" when only "off" is given: closed
             from the start)
  "off"      a time it opens (absent: it stays closed once on); at least
             one of on and off; off before on opens first, then closes
  "ron"      its resistance closed (1 ohm by default)
  "roff"     its resistance open ("1000 Gohm", 1e12 ohm, by default); ron <
             roff

model: an extra SPICE file, included before the parts' own
  "model": "<file>"  x.lib (library/spice/x.lib) or lib/<alias>/spice/x.lib;
             the file holds it as {"file": "<file>"}, with no other field

analysis: run in the order written
  "kind"     "op"   the operating point; no other fields
             "dc"   "source" (a source's ID), "from", "to", "step" in its
                    unit, all required
             "ac"   "from", "to" (frequencies, from > 0), and
                    "points_per_decade" (an integer), all required
             "tran" "stop" (a time, or "auto") required; with "auto",
                    "max" (the latest time) required: it stops at the
                    first print point after which every measure on it
                    has a value and every probe has stayed within 0.1 %
                    of its range so far for the last quarter of the time
                    since the last source breakpoint; "start" (the first
                    time kept), "step" (the printing step) and "max_step"
                    (the largest step taken) optional

probe: exactly one of
  "net"      a net reference: its voltage against ground
  "pin"      <occurrence>/<pin number> (r1/1, s1/u1/3): the current into
             the part at that pin
  "source"   a source's ID: the current through it, plus to minus

measure:
  "of"       the probe it reads (required)
  "what"     what it computes (required; below)
  "analysis" the analysis it reads (required)
  "unit"     its value's and limits' unit (required): s ms us ns ps,
             V mV uV, A mA uA nA, Hz kHz MHz GHz, dB, deg, %
  "limits"   {"min": n, "max": n}, numbers in "unit", either optional.
             Verdicts: "pass" within them, "fail" outside (a sim_measure
             finding that fails the run), "report" when it has no limits
             (the value only), "unmeasured" when there is no value (a
             sim_measure finding with its reason)
  "from", "to"  the window, in the analysis's sweep unit (times for tran,
             a dc source's unit, frequencies for ac); the whole sweep when
             absent
  "at"       a sweep value: a time (tran), a source value (dc), a
             frequency (ac)
  "level"    a level in the probe's unit ("1.65 V")
  "edge"     "rise", "fall" or "either" (the default)
  "band"     a fraction of the step, a number (0.02 is 2 %)
  "reference"  another probe's ID
  "low", "high"  rise_time and fall_time's thresholds: both bare numbers,
             fractions of the window's range from its least to its
             greatest value (0.1 and 0.9 when absent), or both levels with
             units, absolute ("0.99 V", "2.31 V": I2C's 30 % and 70 % of a
             3.3 V VDD); never one of each
Each what: the analyses it reads; the fields it requires; the fields it
takes (any other is refused); its unit's quantity:
  value_at       op dc tran; requires at (none on op); takes at;
                 the probe's
  min, max, average, rms
                 op dc tran; requires none; takes from, to; the probe's
  rise_time, fall_time
                 tran; requires none; takes from, to, low, high; a time.
                 From the first crossing of low to the next of high
                 (going down for fall_time)
  delay          tran; requires reference; takes from, to, level, edge,
                 reference; a time. From reference's first crossing of
                 level to this probe's next (each probe's mid-range when
                 no level)
  overshoot      tran; requires none; takes from, to; a %. How far the
                 peak passes the final value, of the step
  settling       tran; requires band; takes from, to, band; a time. Until
                 the value last enters band of its final value
  gain_at, phase_at
                 ac; requires at; takes at, reference; dB or deg. Of the
                 probe, or the probe over reference
  bandwidth_3db  ac; requires none; takes reference; a frequency. Where
                 the magnitude first falls 3 dB below its first value
  crossing       dc ac tran; requires level; takes from, to, level, edge;
                 the sweep's unit. The first sweep value the probe
                 crosses level at
Example: {"op": "add", "measure": "rise", "of": "sda", "what":
"rise_time", "analysis": "tran", "unit": "ns", "from": "1 us", "low":
"0.99 V", "high": "2.31 V", "limits": {"max": 1000}}"#;

/// The folder testbenches live in, below the project's root.
pub const SIMS: &str = "sims";
/// A testbench's kind and format.
pub const KIND: &str = "ryueda.sim";
/// The newest format read: 2 holds what 22.E brings (`nodes`, a
/// transient's `stop: "auto"` and `max`). A file is written at 1 unless
/// it holds them ([`needs_2`]), so a ryueda before 22.E reads every
/// other, and answers `format_too_new` for these rather than
/// `invalid_document`.
pub const FORMAT: u64 = 2;

/// The prefix of a testbench node's reference: `node:drv` (22.E). No
/// design net's reference takes it: a design-local net ID holds no `:`
/// but as `rail:`, and a reference with a design's prefix is localised
/// unless it starts with `node:`.
pub const NODE: &str = "node:";

/// The testbench node `text` names (`node:drv` is `drv`), if it names
/// one.
pub fn bench_node(text: &str) -> Option<&str> {
    text.strip_prefix(NODE)
}

/// A transient's `stop` that runs until the probes settle (22.E).
pub const AUTO: &str = "auto";

/// Whether testbench `v` (its JSON) holds what format 2 brings: nodes,
/// or a transient stopped automatically or with a `max`.
pub fn needs_2(v: &serde_json::Value) -> bool {
    v.get("nodes").is_some()
        || v["analyses"].as_array().is_some_and(|a| {
            a.iter()
                .any(|x| x.get("max").is_some() || x["stop"] == AUTO)
        })
}

/// A testbench's path: `sims/<id>.json`.
pub fn path_of(id: &Id) -> String {
    join(SIMS, &format!("{id}.json"))
}

/// A testbench.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Bench {
    /// What people call it (`I2C rise`); IDs name it in commands too.
    pub name: String,
    /// The design it simulates, by ID.
    pub design: Id,
    /// The net SPICE's node 0 is (`rail:gnd`). Required: nothing is
    /// inferred from a rail's name.
    pub ground: String,
    /// The block occurrence it simulates, by its instance path (`s1`,
    /// `s1/x2`): only the parts under it are in the circuit, and its
    /// ports' nets are the testbench's nodes. The whole design when
    /// absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scope: Option<String>,
    /// Nodes of its own (22.E), between design nets: a driver's output
    /// behind its resistance, an RC filter's middle. Written `node:<id>`
    /// wherever a net reference is taken; the circuit's `bench_<id>`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub nodes: Vec<BenchNode>,
    /// The stimulus, in the order written.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sources: Vec<SourceDef>,
    /// Parts the design doesn't have, between its nets: a bus's trace
    /// capacitance, a load resistor.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub loads: Vec<Load>,
    /// Extra model files, included before the parts' own.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub models: Vec<ModelFile>,
    /// The analyses, run in the order written.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub analyses: Vec<Analysis>,
    /// What a run keeps of its waveforms: voltages of nets and currents
    /// of pins and sources.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub probes: Vec<Probe>,
    /// What a run judges, each against its limits.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub measures: Vec<Measure>,
    /// Caps on a run's work beside the engine's defaults
    /// (`ryu_spice::core::Limits`); each absent cap is the default.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limits: Option<Caps>,
}

/// A testbench's own node (22.E).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BenchNode {
    pub id: Id,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
}

/// A source's kind: a voltage or a current.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum SourceKind {
    V,
    I,
}

impl SourceKind {
    /// The dimension of its values.
    pub fn dim(self) -> Dim {
        match self {
            SourceKind::V => Dim::VOLTAGE,
            SourceKind::I => Dim::CURRENT,
        }
    }
}

/// An independent source between two nets.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SourceDef {
    pub id: Id,
    pub kind: SourceKind,
    /// The plus net, then the minus net. A current source drives its
    /// current from plus through itself to minus, as SPICE's does.
    pub at: [String; 2],
    /// Its DC value (`3.3 V`). When absent, 0, or with a wave the wave's
    /// value at 0 (the card then writes no `dc`, as ngspice reads it). A
    /// `dc` analysis sweeps it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dc: Option<String>,
    /// Its AC magnitude (`1 V`) for an `ac` analysis; none when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ac: Option<String>,
    /// Its AC phase, in degrees (0 when absent).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ac_phase: Option<f64>,
    /// Its transient waveform; its DC value throughout when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wave: Option<Wave>,
}

/// A transient waveform, as SPICE's independent sources take them. Each
/// value is text in its unit; trailing values may be left out and take
/// SPICE's defaults.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "lowercase", deny_unknown_fields)]
pub enum Wave {
    /// `[v1, v2, delay, rise, fall, width, period]`: at least `v1` and `v2`.
    Pulse(Vec<String>),
    /// `[offset, amplitude, frequency, delay, damping, phase]`: at least
    /// the offset and amplitude; damping in 1/s, phase in degrees.
    Sin(Vec<String>),
    /// `[v1, v2, rise delay, rise tau, fall delay, fall tau]`: at least
    /// `v1` and `v2`.
    Exp(Vec<String>),
    /// `[time, value]` pairs, times not decreasing: at least one.
    Pwl(Vec<[String; 2]>),
}

/// A load's kind.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum LoadKind {
    R,
    C,
    L,
    /// A switch the clock drives: closed from `on` until `off`.
    S,
}

impl LoadKind {
    /// The dimension of its value.
    pub fn dim(self) -> Dim {
        match self {
            LoadKind::R => Dim::RESISTANCE,
            LoadKind::C => Dim::CAPACITANCE,
            LoadKind::L => Dim::INDUCTANCE,
            LoadKind::S => Dim::RESISTANCE,
        }
    }
}

/// A switch's resistance closed, by default: 1 Ω.
pub const SWITCH_RON: &str = "1 ohm";
/// A switch's resistance open, by default: 1e12 Ω (`1/gmin`).
pub const SWITCH_ROFF: &str = "1000 Gohm";

/// A resistor, capacitor or inductor between two nets, or a switch the
/// clock drives (`s`): closed from `on` until `off` (`on` 0 s when only
/// `off` is given; `off` absent, closed from `on` on), `ron` closed and
/// `roff` open, as SPICE's voltage-controlled switch driven by a pulse.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Load {
    /// Shares the sources' IDs: no load may take a source's.
    pub id: Id,
    pub kind: LoadKind,
    pub at: [String; 2],
    /// `100 pF`, `4k7`: an r, c or l's value; a switch takes none.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub value: String,
    /// A switch's time it closes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub on: Option<String>,
    /// A switch's time it opens.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub off: Option<String>,
    /// A switch's resistance closed (`SWITCH_RON` when absent).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ron: Option<String>,
    /// A switch's resistance open (`SWITCH_ROFF` when absent).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub roff: Option<String>,
}

/// An extra model file: `x.lib` names `library/spice/x.lib` of the
/// project's own library, `lib/<alias>/spice/x.lib` an alias's.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ModelFile {
    pub file: String,
}

/// An analysis's kind.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum AnalysisKind {
    /// The operating point.
    Op,
    /// A DC sweep of one source: `source`, `from`, `to`, `step`.
    Dc,
    /// A small-signal sweep in frequency: `from`, `to`,
    /// `points_per_decade`.
    Ac,
    /// A transient: `stop`, and optionally `start` (the first time
    /// kept), `step` (the printing step) and `max_step`.
    Tran,
}

/// An analysis. Fields its kind doesn't take must be absent.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Analysis {
    /// What measures name it by (`tran`).
    pub id: Id,
    pub kind: AnalysisKind,
    /// `dc`: the source swept, by ID.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<Id>,
    /// `dc`: the sweep's first value, in the source's unit; `ac`: the
    /// first frequency.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
    /// `dc`: the sweep's last value; `ac`: the last frequency.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<String>,
    /// `dc`: the sweep's step, in the source's unit; `tran`: the printing
    /// step (`(stop − start)/50` bounds the step when absent).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub step: Option<String>,
    /// `ac`: points per decade, logarithmically spaced.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub points_per_decade: Option<u32>,
    /// `tran`: the last time.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stop: Option<String>,
    /// `tran`: the first time kept (0 when absent).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start: Option<String>,
    /// `tran`: the largest step taken.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_step: Option<String>,
    /// The latest a transient with `stop: "auto"` runs to (22.E):
    /// required with `auto`, refused without it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max: Option<String>,
}

/// What a probe keeps: exactly one of a net's voltage (to ground), a
/// placed pin's current, or a source's current.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Probe {
    pub id: Id,
    /// A net reference: the voltage of the net against `ground`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub net: Option<String>,
    /// A placed part's pin, `<occurrence>/<pin number>` (`r1/1`,
    /// `s1/u1/3`): the current into the part at that pin.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pin: Option<String>,
    /// One of the testbench's sources, by ID: the current through it,
    /// from plus to minus.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<Id>,
}

impl Probe {
    /// Whether it keeps a voltage (else a current).
    pub fn is_voltage(&self) -> bool {
        self.net.is_some()
    }

    /// The dimension of its values.
    pub fn dim(&self) -> Dim {
        if self.is_voltage() {
            Dim::VOLTAGE
        } else {
            Dim::CURRENT
        }
    }
}

/// What a measure computes from its probe's waveform. Values between a
/// run's points are interpolated linearly (in log frequency for `ac`),
/// and the value is rounded once, to its unit's grid, before its limits
/// judge it.
#[derive(
    Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, schemars::JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum What {
    /// The value at `at` (an `op` has one value and takes no `at`).
    ValueAt,
    /// The least value over the window.
    Min,
    /// The greatest value over the window.
    Max,
    /// The mean over the window, by the trapezoidal rule.
    Average,
    /// The root mean square over the window, by the trapezoidal rule.
    Rms,
    /// The time from the first crossing of `low` to the next crossing of
    /// `high` going up ([`Threshold`]): both fractions of the window's
    /// range (its least to its greatest value), 0.1 and 0.9 unless given,
    /// or both levels in the probe's unit (`"0.99 V"`).
    RiseTime,
    /// The same going down, from `high` to `low`.
    FallTime,
    /// The time from `reference`'s first crossing of `level` (half each
    /// probe's range when absent) to this probe's next, on `edge`.
    Delay,
    /// How far the greatest value passes the final one, as a percentage
    /// of the step from the window's first value to its last.
    Overshoot,
    /// The time from the window's start until the value last enters, and
    /// stays within, `band` (a fraction of the step) of its final value.
    Settling,
    /// The magnitude at frequency `at`, in dB: of the probe, or of the
    /// probe over `reference`.
    GainAt,
    /// The phase at frequency `at`, in degrees, likewise.
    PhaseAt,
    /// The first frequency at which the magnitude falls 3 dB below its
    /// value at the sweep's first frequency, likewise.
    #[serde(rename = "bandwidth_3db")]
    Bandwidth3db,
    /// The first sweep value (a time, a frequency, a swept source's
    /// value) at which the probe crosses `level` on `edge`.
    Crossing,
}

/// Which way a crossing goes.
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema,
)]
#[serde(rename_all = "lowercase")]
pub enum Edge {
    Rise,
    Fall,
    #[default]
    Either,
}

/// A measure's limits, in its unit; either may be absent, and a measure
/// with neither only reports its value.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Limits {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max: Option<f64>,
}

impl Limits {
    fn is_empty(&self) -> bool {
        self.min.is_none() && self.max.is_none()
    }
}

/// A measure: what of which probe in which analysis, its unit and
/// limits, and the parameters its `what` takes ([`What`]; [`takes`]).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Measure {
    pub id: Id,
    /// The probe it reads.
    pub of: Id,
    pub what: What,
    /// The analysis it reads, by ID.
    pub analysis: Id,
    /// The unit of its value and limits ([`UNITS`]): a time for times, a
    /// voltage or current as its probe is, `dB`, `deg`, `%`, a frequency.
    pub unit: String,
    #[serde(default, skip_serializing_if = "Limits::is_empty")]
    pub limits: Limits,
    /// `value_at`: the sweep value (a time, a source's value) read at;
    /// `gain_at`, `phase_at`: the frequency.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<String>,
    /// The window's start and end, in the analysis's sweep unit; the
    /// whole sweep when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<String>,
    /// `rise_time`, `fall_time`: the thresholds ([`Threshold`]), both
    /// bare numbers, fractions of the window's range from its least to its
    /// greatest value (0.1 and 0.9 when absent), or both levels in the
    /// probe's unit (`"0.99 V"`, `"2.31 V"`: I²C's 30 % and 70 % of a 3.3 V
    /// VDD, which UM10204 defines rise time against).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub low: Option<Threshold>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub high: Option<Threshold>,
    /// `crossing`, `delay`: the level crossed, in the probe's unit.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub level: Option<String>,
    /// `crossing`, `delay`: which crossings count (`either` when absent).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub edge: Option<Edge>,
    /// `settling`: the band, a fraction of the step (0.02 is 2 %).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub band: Option<f64>,
    /// `delay`: the probe the delay is measured from; `gain_at`,
    /// `phase_at`, `bandwidth_3db`: the probe divided by (an input).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reference: Option<Id>,
}

/// A rise or fall time's threshold: a bare number is a fraction of the
/// window's range, from its least to its greatest value (0.3 is 30 % of
/// the way up the waveform's own swing); text with a unit is that level
/// in the probe's unit (`"0.99 V"`, `"2 mA"`), absolute, as a standard
/// defines a rise time against a supply. A measure's `low` and `high` are
/// both of one form.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Threshold {
    Fraction(f64),
    Level(String),
}

/// A run's caps, each beside the engine's default when absent.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Caps {
    /// Transient time points (1,000,000).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub time_points: Option<u64>,
    /// AC frequency points (100,001).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub freq_points: Option<u64>,
    /// DC sweep points (100,001).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sweep_points: Option<u64>,
    /// Elements after flattening (1,000,000).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub elements: Option<u64>,
}

/// What a measure's value is: its unit names one of these.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Quantity {
    Time,
    Voltage,
    Current,
    Frequency,
    Decibel,
    Degree,
    Percent,
}

/// Every unit a measure may give, with its quantity and its power of
/// ten against the SI unit.
pub const UNITS: [(&str, Quantity, i32); 19] = [
    ("s", Quantity::Time, 0),
    ("ms", Quantity::Time, -3),
    ("us", Quantity::Time, -6),
    ("ns", Quantity::Time, -9),
    ("ps", Quantity::Time, -12),
    ("V", Quantity::Voltage, 0),
    ("mV", Quantity::Voltage, -3),
    ("uV", Quantity::Voltage, -6),
    ("A", Quantity::Current, 0),
    ("mA", Quantity::Current, -3),
    ("uA", Quantity::Current, -6),
    ("nA", Quantity::Current, -9),
    ("Hz", Quantity::Frequency, 0),
    ("kHz", Quantity::Frequency, 3),
    ("MHz", Quantity::Frequency, 6),
    ("GHz", Quantity::Frequency, 9),
    ("dB", Quantity::Decibel, 0),
    ("deg", Quantity::Degree, 0),
    ("%", Quantity::Percent, 0),
];

/// A unit's quantity and power of ten.
pub fn unit(name: &str) -> Option<(Quantity, i32)> {
    UNITS
        .iter()
        .find(|(n, _, _)| *n == name)
        .map(|(_, q, e)| (*q, *e))
}

/// The quantity of a dimension a probe or sweep has.
fn quantity_of(dim: Dim) -> Quantity {
    if dim == Dim::TIME {
        Quantity::Time
    } else if dim == Dim::FREQUENCY {
        Quantity::Frequency
    } else if dim == Dim::CURRENT {
        Quantity::Current
    } else {
        Quantity::Voltage
    }
}

/// Measure parameters: what each `what` takes beside `id`, `of`, `what`,
/// `analysis`, `unit` and `limits`.
const PARAMS: [&str; 9] = [
    "at",
    "from",
    "to",
    "low",
    "high",
    "level",
    "edge",
    "band",
    "reference",
];

/// The analyses a `what` reads, the parameters it requires, and those it
/// may take.
pub fn takes(
    what: What,
) -> (
    &'static [AnalysisKind],
    &'static [&'static str],
    &'static [&'static str],
) {
    use AnalysisKind::*;
    match what {
        What::ValueAt => (&[Op, Dc, Tran], &[], &["at"]),
        What::Min | What::Max | What::Average | What::Rms => {
            (&[Op, Dc, Tran], &[], &["from", "to"])
        }
        What::RiseTime | What::FallTime => (&[Tran], &[], &["from", "to", "low", "high"]),
        What::Delay => (
            &[Tran],
            &["reference"],
            &["from", "to", "level", "edge", "reference"],
        ),
        What::Overshoot => (&[Tran], &[], &["from", "to"]),
        What::Settling => (&[Tran], &["band"], &["from", "to", "band"]),
        What::GainAt | What::PhaseAt => (&[Ac], &["at"], &["at", "reference"]),
        What::Bandwidth3db => (&[Ac], &[], &["reference"]),
        What::Crossing => (
            &[Dc, Ac, Tran],
            &["level"],
            &["from", "to", "level", "edge"],
        ),
    }
}

impl Measure {
    /// Whether a parameter of [`PARAMS`] is given.
    fn has(&self, param: &str) -> bool {
        match param {
            "at" => self.at.is_some(),
            "from" => self.from.is_some(),
            "to" => self.to.is_some(),
            "low" => self.low.is_some(),
            "high" => self.high.is_some(),
            "level" => self.level.is_some(),
            "edge" => self.edge.is_some(),
            "band" => self.band.is_some(),
            "reference" => self.reference.is_some(),
            _ => false,
        }
    }
}

impl Bench {
    /// The analysis named `id`.
    pub fn analysis(&self, id: &Id) -> Option<&Analysis> {
        self.analyses.iter().find(|a| &a.id == id)
    }

    /// The probe named `id`.
    pub fn probe(&self, id: &Id) -> Option<&Probe> {
        self.probes.iter().find(|p| &p.id == id)
    }

    /// The source named `id`.
    pub fn source(&self, id: &Id) -> Option<&SourceDef> {
        self.sources.iter().find(|s| &s.id == id)
    }

    /// The dimension of an analysis's sweep: a time, a frequency, the
    /// swept source's; `None` for an operating point.
    pub fn sweep_dim(&self, a: &Analysis) -> Option<Dim> {
        match a.kind {
            AnalysisKind::Op => None,
            AnalysisKind::Tran => Some(Dim::TIME),
            AnalysisKind::Ac => Some(Dim::FREQUENCY),
            AnalysisKind::Dc => Some(
                a.source
                    .as_ref()
                    .and_then(|s| self.source(s))
                    .map_or(Dim::VOLTAGE, |s| s.kind.dim()),
            ),
        }
    }

    /// Every net reference it writes, with its pointer: `ground`, each
    /// source's and load's `at`, each voltage probe's `net`.
    pub fn net_refs(&self) -> Vec<(String, &str)> {
        let mut out = vec![("/ground".to_owned(), self.ground.as_str())];
        for (i, s) in self.sources.iter().enumerate() {
            for (k, n) in s.at.iter().enumerate() {
                out.push((format!("/sources/{i}/at/{k}"), n.as_str()));
            }
        }
        for (i, l) in self.loads.iter().enumerate() {
            for (k, n) in l.at.iter().enumerate() {
                out.push((format!("/loads/{i}/at/{k}"), n.as_str()));
            }
        }
        for (i, p) in self.probes.iter().enumerate() {
            if let Some(n) = &p.net {
                out.push((format!("/probes/{i}/net"), n.as_str()));
            }
        }
        out
    }

    /// Its net references without the design's prefix (`board:sda` is
    /// `sda`), as it is written.
    pub fn localised(mut self) -> Bench {
        let local = |s: &mut String, d: &Id| {
            if bench_node(s).is_none() {
                *s = crate::board::occ::local(d, s);
            }
        };
        let d = self.design.clone();
        local(&mut self.ground, &d);
        for s in &mut self.sources {
            s.at.iter_mut().for_each(|n| local(n, &d));
        }
        for l in &mut self.loads {
            l.at.iter_mut().for_each(|n| local(n, &d));
        }
        for p in &mut self.probes {
            if let Some(n) = &mut p.net {
                local(n, &d);
            }
            if let Some(n) = &mut p.pin {
                local(n, &d);
            }
        }
        self
    }
}

/// A fault of a testbench's shape, at `pointer`.
fn shape(pointer: &str, reason: &str, message: impl Into<String>) -> Fault {
    Fault::error(Code::InvalidDocument, message)
        .with("pointer", pointer)
        .with("reason", reason)
}

/// Whether `text` reads as a value of `dim`.
fn reads(text: &str, dim: Dim) -> bool {
    super::value::read(text, dim).is_some()
}

/// A value's fault when it doesn't read in `dim`.
fn value_fault(out: &mut Vec<Fault>, pointer: String, text: &str, dim: Dim) {
    if !reads(text, dim) {
        out.push(shape(
            &pointer,
            "bad_value",
            format!("{text:?} at {pointer} isn't a {}", dim.name()),
        ));
    }
}

/// A load's faults: an r, c or l's value in its unit and no switch
/// fields; a switch's times and resistances, at least one of `on` and
/// `off`, `ron` below `roff`, and no value.
fn judge_load(out: &mut Vec<Fault>, i: usize, l: &Load) {
    let at = |k: &str| format!("/loads/{i}/{k}");
    let switch_fields = [
        ("on", &l.on),
        ("off", &l.off),
        ("ron", &l.ron),
        ("roff", &l.roff),
    ];
    if l.kind != LoadKind::S {
        value_fault(out, at("value"), &l.value, l.kind.dim());
        for (k, v) in switch_fields {
            if v.is_some() {
                out.push(shape(
                    &at(k),
                    "not_taken",
                    format!("load {} is no switch: it takes no {k}", l.id),
                ));
            }
        }
        return;
    }
    if !l.value.is_empty() {
        out.push(shape(
            &at("value"),
            "not_taken",
            format!(
                "load {} is a switch: it takes no value, but on, off, ron and roff",
                l.id
            ),
        ));
    }
    if l.on.is_none() && l.off.is_none() {
        out.push(shape(
            &at("on"),
            "missing_param",
            format!(
                "switch {} needs on or off (or both): the times it closes and opens",
                l.id
            ),
        ));
    }
    for (k, v) in [("on", &l.on), ("off", &l.off)] {
        if let Some(t) = v {
            value_fault(out, at(k), t, Dim::TIME);
        }
    }
    let ron = l.ron.as_deref().unwrap_or(SWITCH_RON);
    let roff = l.roff.as_deref().unwrap_or(SWITCH_ROFF);
    let read = |k: &str, t: &str, out: &mut Vec<Fault>| match super::value::read(t, Dim::RESISTANCE)
    {
        Some(v) if v.mantissa() > 0 => Some(v),
        Some(_) => {
            out.push(shape(
                &at(k),
                "bad_value",
                format!("{k} of switch {} must be positive", l.id),
            ));
            None
        }
        None => {
            value_fault(out, at(k), t, Dim::RESISTANCE);
            None
        }
    };
    let (a, b) = (read("ron", ron, out), read("roff", roff, out));
    if let (Some(a), Some(b)) = (a, b)
        && a >= b
    {
        out.push(shape(
            &at("ron"),
            "reversed",
            format!(
                "switch {}'s ron ({ron}) must be below its roff ({roff})",
                l.id
            ),
        ));
    }
}

/// The faults of IDs given twice in `ids`, under `what`.
fn duplicates<'a>(out: &mut Vec<Fault>, ids: impl Iterator<Item = (String, &'a Id)>, what: &str) {
    let mut seen = BTreeSet::new();
    for (pointer, id) in ids {
        if !seen.insert(id) {
            out.push(
                Fault::error(Code::DuplicateId, format!("two {what} are called {id}"))
                    .with("id", id)
                    .with("pointer", pointer),
            );
        }
    }
}

/// The faults of a testbench on its own: IDs given twice (sources and
/// loads share theirs), values that don't read in their units, analyses'
/// fields their kind doesn't take or lacks, probes that aren't exactly
/// one thing, measures naming a probe or analysis it lacks, reading an
/// analysis their `what` can't, missing or extra parameters, a unit of
/// the wrong quantity, limits or thresholds the wrong way round. Pointers
/// are into the file; the caller adds its path.
pub fn judge(b: &Bench) -> Vec<Fault> {
    let mut out = Vec::new();
    if b.name.trim().is_empty() {
        out.push(shape("/name", "empty", "a testbench needs a name"));
    }
    duplicates(
        &mut out,
        b.sources
            .iter()
            .enumerate()
            .map(|(i, s)| (format!("/sources/{i}/id"), &s.id))
            .chain(
                b.loads
                    .iter()
                    .enumerate()
                    .map(|(i, l)| (format!("/loads/{i}/id"), &l.id)),
            ),
        "sources or loads",
    );
    duplicates(
        &mut out,
        b.nodes
            .iter()
            .enumerate()
            .map(|(i, n)| (format!("/nodes/{i}/id"), &n.id)),
        "nodes",
    );
    judge_nodes(&mut out, b);
    duplicates(
        &mut out,
        b.analyses
            .iter()
            .enumerate()
            .map(|(i, a)| (format!("/analyses/{i}/id"), &a.id)),
        "analyses",
    );
    duplicates(
        &mut out,
        b.probes
            .iter()
            .enumerate()
            .map(|(i, p)| (format!("/probes/{i}/id"), &p.id)),
        "probes",
    );
    duplicates(
        &mut out,
        b.measures
            .iter()
            .enumerate()
            .map(|(i, m)| (format!("/measures/{i}/id"), &m.id)),
        "measures",
    );
    for (i, s) in b.sources.iter().enumerate() {
        judge_source(&mut out, i, s);
    }
    for (i, l) in b.loads.iter().enumerate() {
        judge_load(&mut out, i, l);
    }
    let mut files = BTreeSet::new();
    for (i, m) in b.models.iter().enumerate() {
        if model_path(&m.file).is_none() {
            out.push(
                Fault::error(
                    Code::SimModelPath,
                    format!(
                        "model file {} isn't a name in library/spice/ or lib/<alias>/spice/<name>",
                        m.file
                    ),
                )
                .with("file", &m.file)
                .with("pointer", format!("/models/{i}/file")),
            );
        }
        if !files.insert(m.file.as_str()) {
            out.push(shape(
                &format!("/models/{i}/file"),
                "listed_twice",
                format!("model file {} is listed twice", m.file),
            ));
        }
    }
    for (i, a) in b.analyses.iter().enumerate() {
        judge_analysis(&mut out, b, i, a);
    }
    for (i, p) in b.probes.iter().enumerate() {
        let given = [p.net.is_some(), p.pin.is_some(), p.source.is_some()];
        if given.iter().filter(|g| **g).count() != 1 {
            out.push(shape(
                &format!("/probes/{i}"),
                "exactly_one",
                format!("probe {} names exactly one of net, pin or source", p.id),
            ));
        }
        if let Some(s) = &p.source
            && b.source(s).is_none()
        {
            out.push(unknown(
                format!("/probes/{i}/source"),
                "source",
                s,
                b.sources.iter().map(|s| &s.id),
            ));
        }
    }
    for (i, m) in b.measures.iter().enumerate() {
        judge_measure(&mut out, b, i, m);
    }
    if let Some(c) = &b.limits {
        for (k, v) in [
            ("time_points", c.time_points),
            ("freq_points", c.freq_points),
            ("sweep_points", c.sweep_points),
            ("elements", c.elements),
        ] {
            if v == Some(0) {
                out.push(shape(
                    &format!("/limits/{k}"),
                    "bad_value",
                    format!("a cap of 0 {k} allows no run"),
                ));
            }
        }
    }
    out
}

/// The faults of a testbench's own nodes (22.E): `ground` naming one (a
/// fixture is grounded where the design is), a `node:` reference to a
/// node it doesn't declare (`sim_net_not_found`, its `forms` the nodes
/// it has), and a node no element or one element only touches, which
/// would leave the circuit's matrix singular.
fn judge_nodes(out: &mut Vec<Fault>, b: &Bench) {
    if bench_node(&b.ground).is_some() {
        out.push(shape(
            "/ground",
            "ground_bench_node",
            format!(
                "ground {} is a testbench node; a testbench is grounded at one of its design's nets",
                b.ground
            ),
        ));
    }
    let forms: Vec<String> = b.nodes.iter().map(|n| format!("{NODE}{}", n.id)).collect();
    for (pointer, text) in b.net_refs() {
        if let Some(id) = bench_node(text)
            && pointer != "/ground"
            && !b.nodes.iter().any(|n| n.id.as_str() == id)
        {
            out.push(
                Fault::error(
                    Code::SimNetNotFound,
                    format!("the testbench has no node {id}; its nodes are {forms:?}"),
                )
                .with("net", text)
                .with("forms", &forms)
                .with("pointer", pointer),
            );
        }
    }
    for (i, n) in b.nodes.iter().enumerate() {
        let me = format!("{NODE}{}", n.id);
        let touches = b.sources.iter().filter(|s| s.at.contains(&me)).count()
            + b.loads.iter().filter(|l| l.at.contains(&me)).count();
        if touches < 2 {
            out.push(shape(
                &format!("/nodes/{i}"),
                "node_dangling",
                format!(
                    "testbench node {} is touched by {touches} source or load; it needs two, or the circuit has no solution",
                    n.id
                ),
            ));
        }
    }
}

/// Up to three of `nets` nearest `text` by edit distance, nearest
/// first, then by name (22.E).
pub(crate) fn closest<'a>(nets: impl Iterator<Item = &'a String>, text: &str) -> Vec<String> {
    let mut scored: Vec<(usize, &String)> =
        nets.map(|n| (crate::refs::distance(text, n), n)).collect();
    scored.sort();
    scored.dedup();
    scored.into_iter().take(3).map(|(_, n)| n.clone()).collect()
}

/// The fault of a name the testbench doesn't have, listing those it has.
fn unknown<'a>(
    pointer: String,
    what: &str,
    name: &Id,
    known: impl Iterator<Item = &'a Id>,
) -> Fault {
    let known: Vec<&Id> = known.collect();
    shape(
        &pointer,
        &format!("unknown_{what}"),
        format!("the testbench has no {what} {name}"),
    )
    .with("known", known)
}

fn judge_source(out: &mut Vec<Fault>, i: usize, s: &SourceDef) {
    let amp = s.kind.dim();
    let at = |k: &str| format!("/sources/{i}/{k}");
    if let Some(v) = &s.dc {
        value_fault(out, at("dc"), v, amp);
    }
    if let Some(v) = &s.ac {
        value_fault(out, at("ac"), v, amp);
    }
    if let Some(p) = s.ac_phase
        && !p.is_finite()
    {
        out.push(shape(
            &at("ac_phase"),
            "bad_value",
            "the AC phase must be finite",
        ));
    }
    if s.ac_phase.is_some() && s.ac.is_none() {
        out.push(shape(
            &at("ac_phase"),
            "extra_param",
            format!("source {} has an AC phase and no AC magnitude", s.id),
        ));
    }
    let Some(w) = &s.wave else { return };
    let (name, values, dims): (&str, &[String], &[Dim]) = match w {
        Wave::Pulse(v) => (
            "pulse",
            v,
            &[
                amp,
                amp,
                Dim::TIME,
                Dim::TIME,
                Dim::TIME,
                Dim::TIME,
                Dim::TIME,
            ],
        ),
        Wave::Sin(v) => (
            "sin",
            v,
            &[
                amp,
                amp,
                Dim::FREQUENCY,
                Dim::TIME,
                Dim::FREQUENCY,
                Dim::NUMBER,
            ],
        ),
        Wave::Exp(v) => (
            "exp",
            v,
            &[amp, amp, Dim::TIME, Dim::TIME, Dim::TIME, Dim::TIME],
        ),
        Wave::Pwl(pairs) => {
            if pairs.is_empty() {
                out.push(shape(&at("wave/pwl"), "bad_value", "a PWL needs a point"));
            }
            let mut last: Option<ryueda_parts::dec::Dec> = None;
            for (k, [t, v]) in pairs.iter().enumerate() {
                value_fault(out, at(&format!("wave/pwl/{k}/0")), t, Dim::TIME);
                value_fault(out, at(&format!("wave/pwl/{k}/1")), v, amp);
                if let Some(t) = super::value::read(t, Dim::TIME) {
                    if last.as_ref().is_some_and(|l| t < *l) {
                        out.push(shape(
                            &at(&format!("wave/pwl/{k}/0")),
                            "decreasing",
                            "a PWL's times may not decrease",
                        ));
                    }
                    last = Some(t);
                }
            }
            return;
        }
    };
    if values.len() < 2 || values.len() > dims.len() {
        out.push(shape(
            &at(&format!("wave/{name}")),
            "bad_value",
            format!(
                "a {name} takes 2 to {} values, not {}",
                dims.len(),
                values.len()
            ),
        ));
    }
    for (k, (v, d)) in values.iter().zip(dims).enumerate() {
        value_fault(out, at(&format!("wave/{name}/{k}")), v, *d);
    }
}

fn judge_analysis(out: &mut Vec<Fault>, b: &Bench, i: usize, a: &Analysis) {
    let at = |k: &str| format!("/analyses/{i}/{k}");
    let given: [(&str, bool); 9] = [
        ("source", a.source.is_some()),
        ("from", a.from.is_some()),
        ("to", a.to.is_some()),
        ("step", a.step.is_some()),
        ("points_per_decade", a.points_per_decade.is_some()),
        ("stop", a.stop.is_some()),
        ("start", a.start.is_some()),
        ("max_step", a.max_step.is_some()),
        ("max", a.max.is_some()),
    ];
    let (required, allowed): (&[&str], &[&str]) = match a.kind {
        AnalysisKind::Op => (&[], &[]),
        AnalysisKind::Dc => (
            &["source", "from", "to", "step"],
            &["source", "from", "to", "step"],
        ),
        AnalysisKind::Ac => (
            &["from", "to", "points_per_decade"],
            &["from", "to", "points_per_decade"],
        ),
        AnalysisKind::Tran => (&["stop"], &["stop", "start", "step", "max_step", "max"]),
    };
    let auto = a.kind == AnalysisKind::Tran && a.stop.as_deref() == Some(AUTO);
    for (k, g) in given {
        // `max` is judged with `stop` below.
        if k == "max" && a.kind == AnalysisKind::Tran {
            continue;
        }
        if g && !allowed.contains(&k) {
            out.push(
                shape(
                    &at(k),
                    "extra_param",
                    format!("analysis {} ({:?}) takes no {k}", a.id, a.kind).to_lowercase(),
                )
                .with("known", allowed),
            );
        }
        if !g && required.contains(&k) {
            out.push(shape(
                &at(k),
                "missing_param",
                format!("analysis {} needs {k}", a.id),
            ));
        }
    }
    if let Some(s) = &a.source
        && b.source(s).is_none()
    {
        out.push(unknown(
            at("source"),
            "source",
            s,
            b.sources.iter().map(|s| &s.id),
        ));
    }
    let dim = b.sweep_dim(a);
    if let Some(d) = dim {
        for (k, v) in [("from", &a.from), ("to", &a.to), ("step", &a.step)] {
            if let Some(v) = v
                && allowed.contains(&k)
            {
                value_fault(out, at(k), v, d);
            }
        }
    }
    if a.kind == AnalysisKind::Tran {
        if auto && a.max.is_none() {
            out.push(shape(
                &at("max"),
                "missing_param",
                format!(
                    "analysis {} stops automatically and needs max, the latest it runs to",
                    a.id
                ),
            ));
        }
        if !auto && a.max.is_some() {
            out.push(
                shape(
                    &at("max"),
                    "extra_param",
                    format!("analysis {} takes max only with stop \"auto\"", a.id),
                )
                .with("known", ["stop", "start", "step", "max_step"]),
            );
        }
    }
    for (k, v) in [
        ("stop", &a.stop),
        ("start", &a.start),
        ("max_step", &a.max_step),
        ("max", &a.max),
    ] {
        if let Some(v) = v
            && allowed.contains(&k)
            && !(k == "stop" && auto)
        {
            value_fault(out, at(k), v, Dim::TIME);
        }
    }
    if a.points_per_decade == Some(0) {
        out.push(shape(
            &at("points_per_decade"),
            "bad_value",
            "an AC sweep needs at least one point per decade",
        ));
    }
    let value = |v: &Option<String>, d: Dim| v.as_deref().and_then(|t| super::value::read(t, d));
    if a.kind == AnalysisKind::Ac
        && let (Some(f), Some(t)) = (value(&a.from, Dim::FREQUENCY), value(&a.to, Dim::FREQUENCY))
        && (f <= ryueda_parts::dec::Dec::ZERO || t < f)
    {
        out.push(shape(
            &at("to"),
            "reversed",
            "an AC sweep goes from a positive frequency up",
        ));
    }
    let end = if auto { &a.max } else { &a.stop };
    if a.kind == AnalysisKind::Tran
        && let (Some(stop), start) = (value(end, Dim::TIME), value(&a.start, Dim::TIME))
        && stop <= start.unwrap_or(ryueda_parts::dec::Dec::ZERO)
    {
        out.push(shape(
            &at(if auto { "max" } else { "stop" }),
            "reversed",
            "a transient stops after it starts",
        ));
    }
}

fn judge_measure(out: &mut Vec<Fault>, b: &Bench, i: usize, m: &Measure) {
    let at = |k: &str| format!("/measures/{i}/{k}");
    let probe = b.probe(&m.of);
    if probe.is_none() {
        out.push(unknown(
            at("of"),
            "probe",
            &m.of,
            b.probes.iter().map(|p| &p.id),
        ));
    }
    if let Some(r) = &m.reference
        && b.probe(r).is_none()
    {
        out.push(unknown(
            at("reference"),
            "probe",
            r,
            b.probes.iter().map(|p| &p.id),
        ));
    }
    let analysis = b.analysis(&m.analysis);
    if analysis.is_none() {
        out.push(unknown(
            at("analysis"),
            "analysis",
            &m.analysis,
            b.analyses.iter().map(|a| &a.id),
        ));
    }
    let (kinds, required, allowed) = takes(m.what);
    if let Some(a) = analysis
        && !kinds.contains(&a.kind)
    {
        out.push(
            shape(
                &at("analysis"),
                "wrong_analysis",
                format!(
                    "measure {} ({}) can't read analysis {} ({})",
                    m.id,
                    serde_json::json!(m.what).as_str().unwrap_or_default(),
                    a.id,
                    serde_json::json!(a.kind).as_str().unwrap_or_default()
                ),
            )
            .with("known", kinds),
        );
    }
    for p in PARAMS {
        let has = m.has(p);
        if has && !allowed.contains(&p) {
            out.push(
                shape(
                    &at(p),
                    "extra_param",
                    format!(
                        "measure {} ({}) takes no {p}",
                        m.id,
                        serde_json::json!(m.what).as_str().unwrap_or_default()
                    ),
                )
                .with("known", allowed),
            );
        }
        if !has && required.contains(&p) {
            out.push(shape(
                &at(p),
                "missing_param",
                format!("measure {} needs {p}", m.id),
            ));
        }
    }
    // An operating point has one value: `value_at` there takes no `at`,
    // and everywhere else needs one.
    let op = analysis.is_some_and(|a| a.kind == AnalysisKind::Op);
    if m.what == What::ValueAt && m.at.is_none() && !op && analysis.is_some() {
        out.push(shape(
            &at("at"),
            "missing_param",
            format!("measure {} needs at", m.id),
        ));
    }
    if op && (m.at.is_some() || m.from.is_some() || m.to.is_some()) {
        out.push(shape(
            &at("at"),
            "extra_param",
            "an operating point has one value: no at, from or to",
        ));
    }
    // A sweep's values are judged only against an analysis the measure
    // can read.
    let sweep = analysis
        .filter(|a| kinds.contains(&a.kind))
        .and_then(|a| b.sweep_dim(a));
    if let Some(d) = sweep {
        for (k, v) in [("at", &m.at), ("from", &m.from), ("to", &m.to)] {
            if let Some(v) = v {
                value_fault(out, at(k), v, d);
            }
        }
        let read = |v: &Option<String>| v.as_deref().and_then(|t| super::value::read(t, d));
        if let (Some(f), Some(t)) = (read(&m.from), read(&m.to))
            && t <= f
        {
            out.push(shape(
                &at("to"),
                "reversed",
                "a window ends after it starts",
            ));
        }
    }
    if let (Some(v), Some(p)) = (&m.level, probe) {
        value_fault(out, at("level"), v, p.dim());
    }
    thresholds(out, m, probe, &at);
    if let Some(band) = m.band
        && !(band > 0.0 && band < 1.0)
    {
        out.push(shape(
            &at("band"),
            "bad_value",
            "a settling band is a fraction between 0 and 1",
        ));
    }
    if let (Some(lo), Some(hi)) = (m.limits.min, m.limits.max)
        && lo > hi
    {
        out.push(shape(
            &at("limits"),
            "reversed",
            "a measure's min limit is above its max",
        ));
    }
    let fraction = |t: &Option<Threshold>| match t {
        Some(Threshold::Fraction(f)) => Some(*f),
        _ => None,
    };
    if [
        m.limits.min,
        m.limits.max,
        fraction(&m.low),
        fraction(&m.high),
        m.band,
    ]
    .iter()
    .flatten()
    .any(|v| !v.is_finite())
    {
        out.push(shape(
            &at("limits"),
            "bad_value",
            "limits and fractions are finite",
        ));
    }
    // The unit's quantity is what the measure gives.
    let want = match m.what {
        What::ValueAt | What::Min | What::Max | What::Average | What::Rms => {
            probe.map(|p| quantity_of(p.dim()))
        }
        What::RiseTime | What::FallTime | What::Delay | What::Settling => Some(Quantity::Time),
        What::Overshoot => Some(Quantity::Percent),
        What::GainAt => Some(Quantity::Decibel),
        What::PhaseAt => Some(Quantity::Degree),
        What::Bandwidth3db => Some(Quantity::Frequency),
        What::Crossing => sweep.map(quantity_of),
    };
    match unit(&m.unit) {
        None => out.push(
            shape(
                &at("unit"),
                "bad_unit",
                format!("{} isn't a measure's unit", m.unit),
            )
            .with(
                "known",
                UNITS.iter().map(|(n, _, _)| *n).collect::<Vec<_>>(),
            ),
        ),
        Some((q, _)) => {
            if let Some(w) = want
                && w != q
            {
                let known: Vec<&str> = UNITS
                    .iter()
                    .filter(|(_, x, _)| *x == w)
                    .map(|(n, _, _)| *n)
                    .collect();
                out.push(
                    shape(
                        &at("unit"),
                        "bad_unit",
                        format!("measure {} gives {w:?}, not {}", m.id, m.unit).to_lowercase(),
                    )
                    .with("known", known),
                );
            }
        }
    }
}

/// The faults of a rise or fall time's thresholds: both fractions of the
/// window's range with 0 < low < high < 1, or both levels in the probe's
/// unit with low below high; never one of each.
fn thresholds(
    out: &mut Vec<Fault>,
    m: &Measure,
    probe: Option<&Probe>,
    at: &dyn Fn(&str) -> String,
) {
    use Threshold::{Fraction, Level};
    match (&m.low, &m.high) {
        (None | Some(Fraction(_)), None | Some(Fraction(_))) => {
            let f = |t: &Option<Threshold>, or: f64| match t {
                Some(Fraction(f)) => *f,
                _ => or,
            };
            let (low, high) = (f(&m.low, 0.1), f(&m.high, 0.9));
            if !(low > 0.0 && low < high && high < 1.0) {
                out.push(shape(
                    &at(if m.low.is_some() { "low" } else { "high" }),
                    "bad_value",
                    "thresholds as bare numbers are fractions of the window's range (from its \
                     least to its greatest value) with 0 < low < high < 1; levels carry their \
                     unit (\"0.99 V\")",
                ));
            }
        }
        (Some(Level(lo)), Some(Level(hi))) => {
            let Some(p) = probe else { return };
            let d = p.dim();
            value_fault(out, at("low"), lo, d);
            value_fault(out, at("high"), hi, d);
            if let (Some(l), Some(h)) = (super::value::read(lo, d), super::value::read(hi, d))
                && h <= l
            {
                out.push(shape(
                    &at("high"),
                    "reversed",
                    "a measure's high threshold must be above its low one",
                ));
            }
        }
        _ => out.push(shape(
            &at("high"),
            "bad_value",
            format!(
                "measure {}'s low and high are both fractions of the window's range (bare \
                 numbers) or both levels in the probe's unit (\"0.99 V\"), not one of each",
                m.id
            ),
        )),
    }
}

/// A model file's library alias and name: `x.lib` is `self`'s,
/// `lib/<alias>/spice/x.lib` the alias's. `None` for any other shape (a
/// folder, `..`).
pub fn model_path(file: &str) -> Option<(&str, &str)> {
    let plain = |n: &str| !n.is_empty() && !n.contains(['/', '\\', ':']) && n != "." && n != "..";
    match file.split('/').collect::<Vec<_>>().as_slice() {
        [name] if plain(name) => Some((crate::project::SELF, name)),
        ["lib", alias, "spice", name] if plain(alias) && plain(name) => Some((alias, name)),
        _ => None,
    }
}

/// The faults of a testbench against its project: a design it doesn't
/// have, model files no library holds, and, when the design's netlist
/// reads, net references (`sim_net_not_found`), pins and a scope it
/// doesn't have. A netlist that doesn't read is the design's fault, not
/// the testbench's: those checks wait for it.
pub fn judge_in(p: &crate::project::Project, b: &Bench) -> Vec<Fault> {
    let mut out = Vec::new();
    for (i, m) in b.models.iter().enumerate() {
        let Some((alias, name)) = model_path(&m.file) else {
            continue;
        };
        let held = p
            .libraries
            .get(alias)
            .and_then(|l| l.as_ref().ok())
            .is_some_and(|l| l.spice.contains_key(name));
        if !held {
            out.push(
                Fault::error(
                    Code::SimModelNotFound,
                    format!("no library holds model file {}", m.file),
                )
                .with("file", &m.file)
                .with("pointer", format!("/models/{i}/file")),
            );
        }
    }
    if !p.conn.designs.contains_key(&b.design) {
        out.push(
            Fault::error(Code::NotFound, format!("there is no design {}", b.design))
                .with("design", &b.design)
                .with("pointer", "/design"),
        );
        return out;
    }
    let Ok(n) = crate::netlist::flatten(p, &b.design) else {
        return out;
    };
    let d = &b.design;
    let nets: BTreeSet<String> = n
        .nets
        .iter()
        .map(|x| crate::board::occ::local(d, &x.id))
        .collect();
    let index = crate::netref::Index::of(&n);
    for (pointer, text) in b.net_refs() {
        // A testbench node is judged with the file (`judge_nodes`).
        if bench_node(text).is_some() {
            continue;
        }
        // By ID, else by name (ryueda 18.B); a shared name is its own
        // fault.
        let named = match index.find(text) {
            Ok(x) => x.is_some(),
            Err(e) => {
                out.push(
                    Fault::error(e.code, e.message.clone())
                        .with("reference", text)
                        .with("design", d)
                        .with("pointer", pointer),
                );
                continue;
            }
        };
        if !named && !nets.contains(&crate::board::occ::local(d, text)) {
            out.push(
                Fault::error(
                    Code::SimNetNotFound,
                    format!(
                        "design {d} has no net {text}; `ryueda sim nets` lists them as a testbench writes them"
                    ),
                )
                .with("net", text)
                .with("design", d)
                .with("closest", closest(nets.iter(), text))
                .with("pointer", pointer),
            );
        }
    }
    let pins: BTreeSet<String> = n
        .occurrences
        .iter()
        .flat_map(|o| {
            let r = crate::board::occ::local(d, &o.reference);
            o.pins.iter().map(move |pin| format!("{r}/{}", pin.number))
        })
        .collect();
    for (i, pr) in b.probes.iter().enumerate() {
        if let Some(pin) = &pr.pin
            && !pins.contains(&crate::board::occ::local(d, pin))
        {
            out.push(
                Fault::error(
                    Code::PinNotFound,
                    format!("design {d} has no placed pin {pin}"),
                )
                .with("pin", pin)
                .with("pointer", format!("/probes/{i}/pin")),
            );
        }
    }
    if let Some(scope) = &b.scope {
        let prefix = format!("{scope}/");
        let found = n
            .occurrences
            .iter()
            .any(|o| crate::board::occ::local(d, &o.reference).starts_with(&prefix));
        if !found {
            out.push(
                Fault::error(
                    Code::NotFound,
                    format!("design {d} has no block occurrence {scope} with parts"),
                )
                .with("reference", scope)
                .with("pointer", "/scope"),
            );
        }
    }
    out
}

/// A project's testbenches, by ID, each its testbench (with
/// [`judge`]'s faults) or why it can't be read; and the faults of what
/// doesn't belong in `sims/`.
#[allow(clippy::type_complexity)]
pub fn load(src: &dyn Source) -> Result<(BTreeMap<Id, Loaded<Bench>>, Vec<Fault>)> {
    let mut out = BTreeMap::new();
    let mut faults = Vec::new();
    for (file, kind) in src.list(SIMS)? {
        let path = join(SIMS, &file);
        let id = file
            .strip_suffix(".json")
            .and_then(|s| Id::parse(s, "sim").ok());
        let (Kind::File, Some(id)) = (kind, id) else {
            faults.push(
                Fault::warning(
                    Code::UnknownFile,
                    format!("{path} isn't a testbench (sims/<id>.json)"),
                )
                .with("path", &path),
            );
            continue;
        };
        let Some(bytes) = src.read(&path)? else {
            continue;
        };
        let loaded = match crate::doc::read::<Bench>(&bytes, &path, KIND, FORMAT) {
            Ok(b) => Loaded {
                faults: judge(&b)
                    .into_iter()
                    .map(|f| f.with("path", &path))
                    .collect(),
                item: Ok(b),
            },
            Err(e) => Loaded {
                item: Err(e.with("path", &path)),
                faults: Vec::new(),
            },
        };
        out.insert(id, loaded);
    }
    Ok((out, faults))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use serde_json::{Value, json};

    /// The I²C testbench of the breakout (design 1144), as a file holds it.
    pub(crate) fn i2c() -> Value {
        json!({
            "kind": KIND, "format": 1, "name": "I2C rise", "design": "board", "ground": "rail:gnd",
            "sources": [{"id": "vdd", "kind": "v", "at": ["rail:v3v3", "rail:gnd"], "dc": "3.3 V"},
                        {"id": "sda_drv", "kind": "v", "at": ["sda", "rail:gnd"],
                         "wave": {"pulse": ["0 V", "3.3 V", "1 us", "1 ns", "1 ns", "4 us", "10 us"]}}],
            "loads": [{"id": "cbus", "kind": "c", "at": ["sda", "rail:gnd"], "value": "50 pF"}],
            "analyses": [{"id": "tran", "kind": "tran", "stop": "20 us", "max_step": "10 ns"}],
            "probes": [{"id": "sda", "net": "sda"}, {"id": "isup", "source": "vdd"}],
            "measures": [{"id": "rise", "of": "sda", "what": "rise_time", "analysis": "tran",
                          "unit": "ns", "low": 0.3, "high": 0.7, "limits": {"max": 1000}}]
        })
    }

    fn bench(v: Value) -> Bench {
        crate::doc::from_value(v, "sims/x.json", KIND, FORMAT).unwrap()
    }

    fn reasons(b: &Bench) -> Vec<(String, String)> {
        judge(b)
            .iter()
            .map(|f| {
                (
                    f.error.details["pointer"]
                        .as_str()
                        .unwrap_or_default()
                        .to_owned(),
                    f.error.details["reason"]
                        .as_str()
                        .unwrap_or(
                            serde_json::to_value(f.error.code)
                                .unwrap()
                                .as_str()
                                .unwrap(),
                        )
                        .to_owned(),
                )
            })
            .collect()
    }

    #[test]
    fn the_i2c_testbench_reads_and_writes_back_the_same() {
        let b = bench(i2c());
        assert_eq!(judge(&b), vec![]);
        let written = crate::doc::to_string(&serde_json::to_value(&b).unwrap(), KIND, FORMAT);
        // Written and read again, it is the same testbench, and written
        // again the same bytes.
        let again: Bench =
            crate::doc::read(written.as_bytes(), "sims/x.json", KIND, FORMAT).unwrap();
        assert_eq!(again, b);
        assert_eq!(
            crate::doc::to_string(&serde_json::to_value(&again).unwrap(), KIND, FORMAT),
            written
        );
        assert_eq!(b.measures[0].what, What::RiseTime);
        assert_eq!(b.measures[0].limits.max, Some(1000.0));
    }

    /// Round sim-1: the help's measure table says, for every `what`, the
    /// analyses it reads and the fields it requires and takes, as
    /// [`takes`] does.
    #[test]
    fn the_ops_help_holds_what_each_measure_takes() {
        // The table's rows: a line indented by two spaces starts one, its
        // names before a wide gap (or the whole line), the rest its body.
        let table = &OPS_HELP[OPS_HELP.find("Each what:").unwrap()..];
        let table = table.split("\nExample:").next().unwrap();
        let mut rows: Vec<(Vec<String>, String)> = Vec::new();
        for line in table.lines().skip(2) {
            if line.starts_with("  ") && !line.starts_with("   ") {
                let line = line.trim();
                let (names, body) = line.split_once("  ").unwrap_or((line, ""));
                let names = names.split(", ").map(str::to_owned).collect();
                rows.push((names, body.trim().to_owned()));
            } else {
                let row = rows.last_mut().unwrap();
                row.1 = format!("{} {}", row.1, line.trim()).trim().to_owned();
            }
        }
        let mut seen = 0;
        for what in [
            What::ValueAt,
            What::Min,
            What::Max,
            What::Average,
            What::Rms,
            What::RiseTime,
            What::FallTime,
            What::Delay,
            What::Overshoot,
            What::Settling,
            What::GainAt,
            What::PhaseAt,
            What::Bandwidth3db,
            What::Crossing,
        ] {
            let name = json!(what).as_str().unwrap().to_owned();
            let (kinds, required, allowed) = takes(what);
            let kinds: Vec<String> = kinds
                .iter()
                .map(|k| json!(k).as_str().unwrap().to_owned())
                .collect();
            // `value_at` needs `at` everywhere but on an operating point,
            // which `judge` checks beside `takes`.
            let required = if what == What::ValueAt {
                "at (none on op)".to_owned()
            } else if required.is_empty() {
                "none".to_owned()
            } else {
                required.join(", ")
            };
            let want = format!(
                "{}; requires {required}; takes {};",
                kinds.join(" "),
                allowed.join(", ")
            );
            let (_, body) = rows
                .iter()
                .find(|(names, _)| names.contains(&name))
                .unwrap_or_else(|| panic!("the help has no row for {name}: {rows:?}"));
            assert!(body.starts_with(&want), "{name}: {body:?} against {want:?}");
            seen += 1;
        }
        assert_eq!(seen, 14);
    }

    #[test]
    fn every_what_reads_by_its_name() {
        for (what, name) in [
            (What::ValueAt, "value_at"),
            (What::Min, "min"),
            (What::Max, "max"),
            (What::Average, "average"),
            (What::Rms, "rms"),
            (What::RiseTime, "rise_time"),
            (What::FallTime, "fall_time"),
            (What::Delay, "delay"),
            (What::Overshoot, "overshoot"),
            (What::Settling, "settling"),
            (What::GainAt, "gain_at"),
            (What::PhaseAt, "phase_at"),
            (What::Bandwidth3db, "bandwidth_3db"),
            (What::Crossing, "crossing"),
        ] {
            assert_eq!(json!(what), json!(name));
        }
    }

    #[test]
    fn unknown_fields_and_a_missing_ground_are_refused() {
        let mut v = i2c();
        v.as_object_mut().unwrap().remove("ground");
        let e = crate::doc::from_value::<Bench>(v, "sims/x.json", KIND, FORMAT).unwrap_err();
        assert_eq!(e.code, Code::InvalidDocument);
        assert!(e.message.contains("ground"), "{}", e.message);
        let mut v = i2c();
        v["measures"][0]["window"] = json!("1 us");
        let e = crate::doc::from_value::<Bench>(v, "sims/x.json", KIND, FORMAT).unwrap_err();
        assert_eq!(e.code, Code::InvalidDocument);
        let mut v = i2c();
        v["format"] = json!(3);
        let e = crate::doc::from_value::<Bench>(v, "sims/x.json", KIND, FORMAT).unwrap_err();
        assert_eq!(e.code, Code::FormatTooNew);
    }

    #[test]
    fn measures_name_what_the_testbench_has() {
        let mut v = i2c();
        v["measures"] = json!([
            {"id": "a", "of": "scl", "what": "max", "analysis": "tran", "unit": "V"},
            {"id": "b", "of": "sda", "what": "max", "analysis": "ac", "unit": "V"},
            {"id": "c", "of": "sda", "what": "gain_at", "analysis": "tran", "unit": "dB", "at": "1 kHz"},
            {"id": "d", "of": "sda", "what": "rise_time", "analysis": "tran", "unit": "V"},
            {"id": "e", "of": "sda", "what": "settling", "analysis": "tran", "unit": "ns"},
            {"id": "f", "of": "sda", "what": "max", "analysis": "tran", "unit": "V", "band": 0.1},
            {"id": "g", "of": "sda", "what": "max", "analysis": "tran", "unit": "V",
             "limits": {"min": 3, "max": 1}},
            {"id": "h", "of": "sda", "what": "rise_time", "analysis": "tran", "unit": "ns",
             "low": 0.8, "high": 0.2},
            {"id": "h", "of": "sda", "what": "value_at", "analysis": "tran", "unit": "furlong"},
            {"id": "i", "of": "isup", "what": "average", "analysis": "tran", "unit": "mA",
             "from": "10 us", "to": "1 us"}
        ]);
        let got = reasons(&bench(v));
        let want: Vec<(String, String)> = [
            ("/measures/8/id", "duplicate_id"),
            ("/measures/0/of", "unknown_probe"),
            ("/measures/1/analysis", "unknown_analysis"),
            ("/measures/2/analysis", "wrong_analysis"),
            ("/measures/3/unit", "bad_unit"),
            ("/measures/4/band", "missing_param"),
            ("/measures/5/band", "extra_param"),
            ("/measures/6/limits", "reversed"),
            ("/measures/7/low", "bad_value"),
            ("/measures/8/at", "missing_param"),
            ("/measures/8/unit", "bad_unit"),
            ("/measures/9/to", "reversed"),
        ]
        .iter()
        .map(|(a, b)| (a.to_string(), b.to_string()))
        .collect();
        assert_eq!(got, want);
    }

    /// Round sim-1: `low` and `high` are both fractions of the window's
    /// range (bare numbers) or both levels in the probe's unit (`"0.99
    /// V"`), never one of each, and the message says what a fraction is
    /// of.
    #[test]
    fn thresholds_are_both_fractions_or_both_levels() {
        let mut v = i2c();
        let m = |extra: Value| {
            let mut m = json!({"id": "m", "of": "sda", "what": "rise_time",
                               "analysis": "tran", "unit": "ns"});
            for (k, x) in extra.as_object().unwrap() {
                m[k] = x.clone();
            }
            m
        };
        v["measures"] = json!([
            m(json!({"low": "0.99 V", "high": "2.31 V"})),
            m(json!({"low": 0.3, "high": "2.31 V"})),
            m(json!({"low": "0.99 V"})),
            m(json!({"low": "0.99 A", "high": "2.31 V"})),
            m(json!({"low": "2.31 V", "high": "0.99 V"})),
            m(json!({"low": 0.3, "high": 0.7})),
            {"id": "i", "of": "isup", "what": "fall_time", "analysis": "tran", "unit": "ns",
             "low": "1 mA", "high": "5 mA"}
        ]);
        for (i, x) in v["measures"].as_array_mut().unwrap().iter_mut().enumerate() {
            x["id"] = json!(format!("m{i}"));
        }
        let b = bench(v);
        let got = reasons(&b);
        let want: Vec<(String, String)> = [
            ("/measures/1/high", "bad_value"),
            ("/measures/2/high", "bad_value"),
            ("/measures/3/low", "bad_value"),
            ("/measures/4/high", "reversed"),
        ]
        .iter()
        .map(|(a, b)| (a.to_string(), b.to_string()))
        .collect();
        assert_eq!(got, want);
        let mixed = &judge(&b)[0].error.message;
        assert!(
            mixed.contains("both fractions") && mixed.contains("both levels"),
            "{mixed}"
        );
        assert_eq!(b.measures[0].low, Some(Threshold::Level("0.99 V".into())));
        assert_eq!(b.measures[5].low, Some(Threshold::Fraction(0.3)));
        // Written, a fraction stays a number and a level its text.
        let w = serde_json::to_value(&b.measures[0]).unwrap();
        assert_eq!(
            (&w["low"], &w["high"]),
            (&json!("0.99 V"), &json!("2.31 V"))
        );
        let w = serde_json::to_value(&b.measures[5]).unwrap();
        assert_eq!((&w["low"], &w["high"]), (&json!(0.3), &json!(0.7)));
        // A fraction outside (0, 1) says what it is a fraction of.
        let mut v = i2c();
        v["measures"][0]["low"] = json!(0.99);
        v["measures"][0]["high"] = json!(2.31);
        let f = judge(&bench(v));
        assert!(
            f[0].error.message.contains("of the window's range"),
            "{}",
            f[0].error.message
        );
    }

    #[test]
    fn sources_analyses_and_probes_are_judged_by_their_kind() {
        let mut v = i2c();
        v["sources"][0]["dc"] = json!("3.3 A");
        v["sources"][1]["wave"] = json!({"pulse": ["0 V"]});
        v["loads"][0]["id"] = json!("vdd");
        v["analyses"] = json!([
            {"id": "tran", "kind": "tran", "max_step": "10 ns"},
            {"id": "op", "kind": "op", "stop": "1 s"},
            {"id": "ac", "kind": "ac", "from": "10 kHz", "to": "1 Hz", "points_per_decade": 10},
            {"id": "dc", "kind": "dc", "source": "nope", "from": "0", "to": "1", "step": "0.1"}
        ]);
        v["probes"] = json!([{"id": "sda", "net": "sda", "source": "vdd"}, {"id": "isup"}]);
        v["measures"] = json!([]);
        let got = reasons(&bench(v));
        let want: Vec<(String, String)> = [
            ("/loads/0/id", "duplicate_id"),
            ("/sources/0/dc", "bad_value"),
            ("/sources/1/wave/pulse", "bad_value"),
            ("/analyses/0/stop", "missing_param"),
            ("/analyses/1/stop", "extra_param"),
            ("/analyses/2/to", "reversed"),
            ("/analyses/3/source", "unknown_source"),
            ("/probes/0", "exactly_one"),
            ("/probes/1", "exactly_one"),
        ]
        .iter()
        .map(|(a, b)| (a.to_string(), b.to_string()))
        .collect();
        assert_eq!(got, want);
    }

    #[test]
    fn model_files_are_plain_names_or_an_aliass() {
        assert_eq!(model_path("ryu_i2c.lib"), Some(("self", "ryu_i2c.lib")));
        assert_eq!(
            model_path("lib/passives/spice/r.lib"),
            Some(("passives", "r.lib"))
        );
        for bad in [
            "../x.lib",
            "spice/x.lib",
            "lib/a/models/x.lib",
            "",
            "C:x.lib",
        ] {
            assert_eq!(model_path(bad), None, "{bad}");
        }
    }

    #[test]
    fn net_references_lose_the_designs_prefix_as_written() {
        let mut v = i2c();
        v["ground"] = json!("board:rail:gnd");
        v["probes"][0]["net"] = json!("board:sda");
        let b = bench(v).localised();
        assert_eq!(b.ground, "rail:gnd");
        assert_eq!(b.probes[0].net.as_deref(), Some("sda"));
        assert_eq!(b.net_refs().len(), 8);
    }

    /// The open-drain driver of #1532: a pulse into `node:drv`, 25 Ω
    /// from there to `sda`.
    pub(crate) fn with_driver() -> Value {
        let mut v = i2c();
        v["format"] = json!(2);
        v["nodes"] = json!([{"id": "drv", "description": "the driver's output"}]);
        v["sources"][1]["at"] = json!(["node:drv", "rail:gnd"]);
        v["loads"]
            .as_array_mut()
            .unwrap()
            .push(json!({"id": "rdrv", "kind": "r", "at": ["node:drv", "sda"], "value": "25 ohm"}));
        v
    }

    /// `stop: "auto"` needs `max`, and `max` needs `auto` (22.E).
    #[test]
    fn an_automatic_stop_needs_its_max() {
        let mut v = i2c();
        v["analyses"][0]["stop"] = json!("auto");
        assert_eq!(
            reasons(&bench(v.clone())),
            [("/analyses/0/max".into(), "missing_param".into())]
        );
        v["analyses"][0]["max"] = json!("100 us");
        assert_eq!(reasons(&bench(v.clone())), []);
        v["analyses"][0]["stop"] = json!("20 us");
        assert_eq!(
            reasons(&bench(v)),
            [("/analyses/0/max".into(), "extra_param".into())]
        );
    }

    /// Testbench nodes (22.E, #1532): read and written back at format
    /// 2, never localised, judged clean with two elements on them.
    #[test]
    fn a_testbench_node_reads_and_is_judged_clean() {
        let b = bench(with_driver());
        assert_eq!(b.nodes[0].id.as_str(), "drv");
        assert_eq!(reasons(&b), []);
        let mut d = with_driver();
        d["design"] = json!("node");
        let b = bench(d).localised();
        assert_eq!(
            b.sources[1].at[0], "node:drv",
            "node: is never a design's prefix"
        );
        let text = crate::doc::to_string(&b, KIND, crate::conn::format_of(KIND, &json!(b)));
        assert!(text.contains("\"format\": 2"), "{text}");
        let plain = bench(i2c());
        let text = crate::doc::to_string(&plain, KIND, crate::conn::format_of(KIND, &json!(plain)));
        assert!(
            text.contains("\"format\": 1"),
            "a bench without nodes stays at 1: {text}"
        );
    }

    /// A node touched by one element, an undeclared `node:`, a node as
    /// ground and a node declared twice are each refused at their
    /// pointer.
    #[test]
    fn testbench_nodes_are_judged() {
        let mut v = with_driver();
        v["loads"].as_array_mut().unwrap().pop();
        assert_eq!(
            reasons(&bench(v)),
            [("/nodes/0".into(), "node_dangling".into())]
        );
        let mut v = with_driver();
        v["probes"][0]["net"] = json!("node:drw");
        let b = bench(v);
        let f = judge(&b);
        assert_eq!(f.len(), 1, "{f:?}");
        assert_eq!(f[0].error.code, Code::SimNetNotFound);
        assert_eq!(f[0].error.details["pointer"], "/probes/0/net");
        assert_eq!(f[0].error.details["forms"], json!(["node:drv"]));
        let mut v = with_driver();
        v["ground"] = json!("node:drv");
        assert!(reasons(&bench(v)).contains(&("/ground".into(), "ground_bench_node".into())));
        let mut v = with_driver();
        v["nodes"]
            .as_array_mut()
            .unwrap()
            .push(json!({"id": "drv"}));
        assert!(reasons(&bench(v)).contains(&("/nodes/1/id".into(), "duplicate_id".into())),);
    }
}
