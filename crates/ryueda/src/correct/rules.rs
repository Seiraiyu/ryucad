//! The twelve correctness rules: their table and their judges.

use super::{Cx, Hit};
use ryusch::lint::Rule;

/// Every rule's hits over the design, in the table's order.
pub fn all(cx: &Cx) -> Vec<Hit> {
    let _ = cx;
    Vec::new()
}

pub const RULES: [Rule; 12] = [
    Rule {
        code: "sch_input_floating",
        weight: 10,
        unit: "an input pin",
        what: "An input pin is on no net, or on a net that nothing drives: no output, no rail, no pull resistor, no connector pin.",
        why: "A floating CMOS input drifts between the thresholds, draws shoot-through current and can oscillate; the part behaves differently from board to board.",
        fix: "Tie the input to a rail, a pull resistor or the output that should drive it (connect), or mark it not connected if its datasheet allows.",
        evidence: "CMOS inputs left floating drift, draw shoot-through current and oscillate (TI SCBA004, 'Implications of slow or floating CMOS inputs'); every logic family's datasheet asks that unused inputs be tied.",
    },
    Rule {
        code: "sch_decoupling_missing",
        weight: 5,
        unit: "a part",
        what: "A part's supply pins have fewer bypass capacitors between their rail and ground than its decoupling parameter asks for (one per supply rail when it has none).",
        why: "Without local bypassing a digital part's switching current comes through the rail's inductance: its supply rings, its outputs jitter and it may reset.",
        fix: "Add a capacitor (100 nF unless the datasheet says otherwise) from each supply rail of the part to ground, drawn beside it.",
        evidence: "Every digital IC's datasheet asks for a bypass capacitor at each supply pin (the RP2040 datasheet §2.9 asks for 100 nF on each IOVDD).",
    },
    Rule {
        code: "sch_pull_missing",
        weight: 5,
        unit: "a net",
        what: "An open-drain or open-collector output, or a reset, enable or boot pin, is on a net with no pull resistor to a rail.",
        why: "An open-drain net with no pull-up never goes high; a reset, enable or boot pin with no pull sits at whatever it floats to at power-up.",
        fix: "Add a resistor (a few kilohms) from the net to the rail its level should rest at.",
        evidence: "I²C (NXP UM10204 §7.1) and every open-drain output's datasheet need an external pull-up; reset and boot-strap pins' datasheets name the pull they need at power-up.",
    },
    Rule {
        code: "sch_level_mismatch",
        weight: 8,
        unit: "an input pin",
        what: "An input's high threshold is above, or within ten percent under, the level of the output that drives its net.",
        why: "A driver whose high level doesn't clear the receiver's VIH by a margin reads as low or as noise: the link works on the bench and fails hot, cold or on another batch.",
        fix: "Add a level shifter, power both parts from the same rail, or choose a receiver whose VIH the driver clears.",
        evidence: "Logic families' VIH/VOH tables (TI SCYA051 'Logic Guide'): a 3.3 V CMOS VOH misses a 5 V CMOS VIH of 0.7·VDD (3.5 V).",
    },
    Rule {
        code: "sch_input_overvoltage",
        weight: 10,
        unit: "an input pin",
        what: "A pin's net sits more than 0.3 V above the pin's limit: its tolerant voltage, or its domain's supply when it has none.",
        why: "A pin driven past its supply forward-biases its protection diode: current flows into the part's rail, back-powering it, and in time destroys the pin.",
        fix: "Add a divider, a series resistor and clamp or a level shifter, or choose a part whose pin is tolerant of the level.",
        evidence: "Absolute maximum ratings put an I/O pin at VDD + 0.3 V unless the pin is marked tolerant (RP2040 datasheet §5.5.1; STM32 'FT' pins).",
    },
    Rule {
        code: "sch_cap_rating",
        weight: 5,
        unit: "a capacitor",
        what: "A capacitor's voltage rating is under 1.5 times the voltage across it, from its two nets' levels.",
        why: "Ceramic capacitors lose most of their capacitance near their rating (DC bias), and any capacitor run at its rating ages fast and fails short.",
        fix: "Choose a capacitor rated at least 1.5 times the voltage across it (set its voltage_rating, or its library component's).",
        evidence: "Manufacturers' DC bias curves (Murata, TDK) and derating guides (KEMET, AVX) put ceramic and tantalum capacitors at 50% of their rating or less.",
    },
    Rule {
        code: "sch_resistor_power",
        weight: 5,
        unit: "a resistor",
        what: "A resistor between two nets of known level dissipates more than half its power rating.",
        why: "A resistor run near its rating runs hot, drifts and shortens its life; its neighbours on the board heat with it.",
        fix: "Choose a larger package or a resistor with a higher power_rating, or raise its resistance.",
        evidence: "Resistor manufacturers' derating curves (Vishay, Yageo) and IPC-9592 put resistors at 50% of rated power.",
    },
    Rule {
        code: "sch_regulator_input",
        weight: 10,
        unit: "a regulator",
        what: "A regulator's input pin is on a net whose level is above the regulator's max_input_voltage.",
        why: "A regulator past its input rating breaks down at power-up or the first transient, and takes its load with it.",
        fix: "Choose a regulator rated for the input's level, or feed it from a lower rail.",
        evidence: "Every regulator's datasheet gives an absolute maximum input voltage (e.g. AP2112 6.5 V); the design's rail level is known from its voltage.",
    },
    Rule {
        code: "sch_connector_unprotected",
        weight: 3,
        unit: "a connector pin",
        what: "A connector's signal pin is on a net with no TVS or ESD diode to a rail or ground.",
        why: "A connector is where people and cables touch the board: an ESD strike there reaches the parts behind it unless something clamps it first.",
        fix: "Add a TVS or ESD protection diode from the net to ground beside the connector, or waive it for an internal connector.",
        evidence: "IEC 61000-4-2 contact discharge (±8 kV) at a product's external connectors; protection parts' application notes (Nexperia, TI SLVA680) place the clamp at the connector.",
    },
    Rule {
        code: "sch_testpoint_missing",
        weight: 1,
        unit: "a net",
        what: "A rail, or a net a debug or programming connector reaches, has no test point on it.",
        why: "A net with no test point can't be probed in bring-up or on a bed of nails in production.",
        fix: "Add a test point (category test_point, prefix TP) on the net.",
        evidence: "Design-for-test guides ask for a probe point on every rail and programming net (IPC-2221 §9.2, flying-probe and ICT vendors' DFT rules). Off by default: not every design is tested on fixtures.",
    },
    Rule {
        code: "sch_name_convention",
        weight: 2,
        unit: "a name",
        what: "A net's, rail's or component's name doesn't follow the project's naming convention in standards.json.",
        why: "Names are how a reader, a layout and an agent find a net; a design that mixes conventions hides which nets are the same kind.",
        fix: "Rename it as the convention asks (net edit --name, rail edit --name, component edit --refdes), or change the convention.",
        evidence: "A drafting convention: the project's own standards.json names it (IEEE 315 and ASME Y14.44 ask for consistent reference designators and signal names).",
    },
    Rule {
        code: "sch_part_sourcing",
        weight: 2,
        unit: "a part",
        what: "A part's library component has no MPN, or the parts cache says it is out of stock, at end of life or not recommended.",
        why: "A part that can't be bought stops the build when it is ordered, not when it is drawn.",
        fix: "Give the library component a buyable MPN, or choose an alternate (parts refresh, then libcomp edit).",
        evidence: "The parts cache's distributor data (stock and lifecycle); ERC's part_unsourced and the supply codes say the same for check.",
    },
];
