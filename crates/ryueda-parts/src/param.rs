//! The part vocabulary (design 347): parameter names with a type, read
//! from the text a library component keeps (its `parameters` stay text as
//! written). Names outside it stay text, compared exactly. Ratios and
//! temperatures are kinds of the vocabulary, not `ryu-doc` dimensions:
//! temperature in °C is affine, so it isn't one.

use crate::dec::Dec;
use crate::error::{Code, Error};
use ryu_doc::units::{Dim, Quantity};
use serde::Serialize;

/// What a vocabulary name's values are.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// An electrical quantity of one dimension.
    Quantity(Dim),
    /// A ratio (`1%`, `100 ppm`) or a quantity (`±0.25 pF`).
    Tolerance,
    /// A ratio per kelvin (`100 ppm/K`, `100 ppm/°C`).
    TemperatureCoefficient,
    /// One of [`DIELECTRICS`] (`NP0` is `C0G`).
    Dielectric,
    /// Text compared without regard to case (`0402`, `SOT-23-5`).
    Package,
    /// A range in °C (`-55 °C to 125 °C`), or one temperature.
    Temperature,
    /// `smd`, `through` or `other`.
    Mounting,
}

/// The vocabulary: each name, its kind and an example of its values.
/// Later stages add names; these never change.
pub const VOCABULARY: [(&str, Kind, &str); 17] = [
    ("resistance", Kind::Quantity(Dim::RESISTANCE), "4.7 kOhm"),
    ("capacitance", Kind::Quantity(Dim::CAPACITANCE), "100 nF"),
    ("inductance", Kind::Quantity(Dim::INDUCTANCE), "2.2 uH"),
    ("voltage_rating", Kind::Quantity(Dim::VOLTAGE), "16 V"),
    ("current_rating", Kind::Quantity(Dim::CURRENT), "3 A"),
    ("power_rating", Kind::Quantity(Dim::POWER), "62.5 mW"),
    ("frequency", Kind::Quantity(Dim::FREQUENCY), "12 MHz"),
    ("tolerance", Kind::Tolerance, "1%"),
    (
        "temperature_coefficient",
        Kind::TemperatureCoefficient,
        "100 ppm/K",
    ),
    ("dielectric", Kind::Dielectric, "X7R"),
    ("package", Kind::Package, "0402"),
    (
        "operating_temperature",
        Kind::Temperature,
        "-55 °C to 125 °C",
    ),
    ("mounting", Kind::Mounting, "smd"),
    // Design review (ryueda 12.F): a crystal's load, an LED's forward
    // voltage, a regulator's feedback reference.
    (
        "load_capacitance",
        Kind::Quantity(Dim::CAPACITANCE),
        "20 pF",
    ),
    ("forward_voltage", Kind::Quantity(Dim::VOLTAGE), "2 V"),
    ("reference_voltage", Kind::Quantity(Dim::VOLTAGE), "0.8 V"),
    // Correctness (ryueda 18.E): the most a regulator takes at its input.
    ("max_input_voltage", Kind::Quantity(Dim::VOLTAGE), "6 V"),
];

/// How sources spell each vocabulary name, letters and digits only in
/// lower case (`Voltage - Rated` is `voltagerated`). One table for KiCad
/// import and every adapter, so a part from any source has the same
/// names. Bare `voltage`, `current` and `power` are left out: on a
/// regulator they mean its output, not a rating.
const SPELLINGS: [(&str, &[&str]); 17] = [
    ("resistance", &["resistance"]),
    ("capacitance", &["capacitance"]),
    ("inductance", &["inductance"]),
    (
        "voltage_rating",
        &[
            "voltagerating",
            "voltagerated",
            "ratedvoltage",
            "voltageratingdc",
        ],
    ),
    (
        "current_rating",
        &["currentrating", "currentrated", "ratedcurrent"],
    ),
    (
        "power_rating",
        &["powerrating", "powerrated", "ratedpower", "powerwatts"],
    ),
    ("frequency", &["frequency"]),
    ("tolerance", &["tolerance"]),
    (
        "temperature_coefficient",
        &["temperaturecoefficient", "tempco"],
    ),
    (
        "dielectric",
        &[
            "dielectric",
            "dielectricmaterial",
            "temperaturecharacteristic",
        ],
    ),
    ("package", &["package", "packagecase", "casepackage"]),
    (
        "operating_temperature",
        &[
            "operatingtemperature",
            "operatingtemperaturerange",
            "temperaturerange",
        ],
    ),
    ("mounting", &["mounting", "mountingtype"]),
    ("load_capacitance", &["loadcapacitance"]),
    (
        "forward_voltage",
        &["forwardvoltage", "voltageforward", "voltageforwardvfmax"],
    ),
    (
        "reference_voltage",
        &["referencevoltage", "feedbackvoltage", "voltagereference"],
    ),
    (
        "max_input_voltage",
        &["maxinputvoltage", "inputvoltagemax", "vinmax"],
    ),
];

/// The vocabulary name a source's parameter name stands for, if any.
pub fn name_for(source_name: &str) -> Option<&'static str> {
    let squashed: String = source_name
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .map(|c| c.to_ascii_lowercase())
        .collect();
    SPELLINGS
        .iter()
        .find(|(_, s)| s.contains(&squashed.as_str()))
        .map(|(n, _)| *n)
}

pub const DIELECTRICS: [&str; 8] = ["C0G", "X5R", "X6S", "X7R", "X7S", "X8R", "Y5V", "Z5U"];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Mounting {
    Smd,
    Through,
    Other,
}

/// A value as its kind reads it. Quantities are SI values, ratios
/// fractions (`1%` is 0.01), temperatures °C.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Value {
    Quantity { dim: Dim, si: Dec },
    Ratio(Dec),
    Absolute { dim: Dim, si: Dec },
    PerKelvin(Dec),
    Dielectric(&'static str),
    Package(String),
    Range { low: Dec, high: Dec },
    Mounting(Mounting),
}

/// Every vocabulary name, in the vocabulary's order.
pub fn names() -> Vec<&'static str> {
    VOCABULARY.iter().map(|(n, _, _)| *n).collect()
}

/// The kind of a vocabulary name.
pub fn kind_of(name: &str) -> Option<Kind> {
    VOCABULARY
        .iter()
        .find(|(n, _, _)| *n == name)
        .map(|(_, k, _)| *k)
}

/// An electrical quantity's exact SI value, from `ryu-doc`'s reading of it:
/// `100nF`, `0.1 uF` and `100 nF` alike. `None` for text that isn't a
/// quantity of `dim`.
pub fn quantity(text: &str, dim: Dim) -> Option<Dec> {
    let canonical = Quantity::electrical(text, dim).ok()?.text();
    let (number, unit) = canonical.split_once(' ')?;
    let (_, _, symbol) = Dim::ELECTRICAL.iter().find(|(_, d, _)| *d == dim)?;
    let prefix = match unit.strip_suffix(symbol)? {
        "p" => -12,
        "n" => -9,
        "u" => -6,
        "m" => -3,
        "" => 0,
        "k" => 3,
        "M" => 6,
        "G" => 9,
        _ => return None,
    };
    Dec::parse(number)?.shift(prefix)
}

/// An SI value of `dim` as the text [`quantity`] reads back to the same
/// value: the float rounded to 15 significant digits (#1485), then the prefix that leaves 1 to
/// 999 before the point (`1e-7` F is `100 nF`), `p` and `G` at the ends.
/// `None` for a value that isn't finite or a dimension that isn't
/// electrical.
pub fn si_text(si: f64, dim: Dim) -> Option<String> {
    if !si.is_finite() {
        return None;
    }
    dec_text(decimal(si)?, dim)
}

/// The digits a float's text is rounded to (#1485): every f64 holds 15.
const FLOAT_DIGITS: u32 = 15;

/// A float as an exact decimal of [`FLOAT_DIGITS`], so `1e-7 × (1 + ε)`
/// is `1e-7`.
fn decimal(x: f64) -> Option<Dec> {
    Some(Dec::parse(&format!("{x:e}"))?.round(FLOAT_DIGITS))
}

/// An exact SI value of `dim` as [`si_text`] writes it.
fn dec_text(v: Dec, dim: Dim) -> Option<String> {
    let (_, _, symbol) = Dim::ELECTRICAL.iter().find(|(_, d, _)| *d == dim)?;
    if v == Dec::ZERO {
        return Some(format!("0 {symbol}"));
    }
    // The power of ten of the leading digit.
    let lead = v.exp() + v.mantissa().unsigned_abs().to_string().len() as i32 - 1;
    let (prefix, by) = match lead.div_euclid(3) * 3 {
        p if p <= -12 => ("p", -12),
        -9 => ("n", -9),
        -6 => ("u", -6),
        -3 => ("m", -3),
        0 => ("", 0),
        3 => ("k", 3),
        6 => ("M", 6),
        _ => ("G", 9),
    };
    Some(format!("{} {prefix}{symbol}", v.shift(-by)?))
}

/// A vocabulary quantity's text as [`si_text`] writes it, when stored text
/// differs (#1485: caches synced before ryueda 0.3.2 hold
/// `100.00000000000001 nF`). `None` when there's nothing to tidy.
pub fn tidy(name: &str, text: &str) -> Option<String> {
    let Kind::Quantity(dim) = kind_of(name)? else {
        return None;
    };
    let exact = quantity(text, dim)?;
    let round = exact.round(FLOAT_DIGITS);
    if round == exact {
        return None;
    }
    dec_text(round, dim)
}

/// A fraction as a percentage (`0.01` is `1%`).
pub fn percent_text(fraction: f64) -> Option<String> {
    if !fraction.is_finite() {
        return None;
    }
    Some(format!("{}%", decimal(fraction)?.shift(2)?))
}

/// A range in °C as the vocabulary writes it.
pub fn range_text(low: f64, high: f64) -> Option<String> {
    if !(low.is_finite() && high.is_finite()) {
        return None;
    }
    let (a, b) = (decimal(low)?, decimal(high)?);
    (a <= b).then(|| format!("{a} °C to {b} °C"))
}

/// A vocabulary parameter's value: `None` for a name outside the
/// vocabulary, else the value or `parameter_invalid` naming the
/// parameter and the text.
pub fn read(name: &str, text: &str) -> Option<Result<Value, Error>> {
    let (name, kind, example) = VOCABULARY.iter().find(|(n, _, _)| *n == name)?;
    Some(read_kind(*kind, text).ok_or_else(|| {
        Error::new(
            Code::ParameterInvalid,
            format!(
                "{name} is {} such as {example:?}; {text:?} isn't one",
                describe(*kind)
            ),
        )
        .with("parameter", *name)
        .with("value", text)
    }))
}

/// A source's value for a vocabulary parameter as an import keeps it
/// (#2151): its name and text, `None` when the source left it blank (``,
/// `-`, `~`, `*`). Text that reads is kept as written. Otherwise a list of
/// one value's forms (`0.1W, 1/10W`) is its first, `Surface Mount` is
/// `smd` and `Through Hole` `through`, and a temperature coefficient that
/// is a dielectric (`X7R`) is the `dielectric`. What still doesn't read is
/// kept, for `parameter_invalid` to name.
pub fn imported(name: &'static str, text: &str) -> Option<(&'static str, String)> {
    if matches!(text.trim(), "" | "-" | "~" | "*") {
        return None;
    }
    let read_as = |n: &'static str| {
        let kind = kind_of(n)?;
        if read_kind(kind, text).is_some() {
            return Some((n, text.to_owned()));
        }
        // A comma and a space: `4,7k` isn't a list.
        let mut forms = text.split(", ").map(|t| form(kind, t.trim()));
        let first = forms.next()?;
        let value = read_kind(kind, first)?;
        // Two values (`16V, 25V`) aren't two forms of one.
        forms
            .filter_map(|t| read_kind(kind, t))
            .all(|v| v == value)
            .then(|| (n, first.to_owned()))
    };
    let found = read_as(name).or_else(|| {
        (name == "temperature_coefficient")
            .then(|| read_as("dielectric"))
            .flatten()
    });
    Some(found.unwrap_or_else(|| (name, text.to_owned())))
}

/// One of a list's forms as the vocabulary writes it: a mounting's words.
fn form(kind: Kind, text: &str) -> &str {
    if kind != Kind::Mounting {
        return text;
    }
    let l = text.to_ascii_lowercase().replace('-', " ");
    match l.as_str() {
        "surface mount" => "smd",
        "through hole" => "through",
        _ => text,
    }
}

fn describe(k: Kind) -> String {
    match k {
        Kind::Quantity(d) => format!("a {}", d.name()),
        Kind::Tolerance => "a tolerance (a percentage, ppm or a quantity)".into(),
        Kind::TemperatureCoefficient => "a temperature coefficient".into(),
        Kind::Dielectric => format!("a dielectric ({})", DIELECTRICS.join(", ")),
        Kind::Package => "a package".into(),
        Kind::Temperature => "a temperature range in °C".into(),
        Kind::Mounting => "a mounting (smd, through or other)".into(),
    }
}

/// `text` as a value of `kind`, if it reads.
pub fn read_kind(kind: Kind, text: &str) -> Option<Value> {
    let t = text.trim();
    match kind {
        Kind::Quantity(dim) => Some(Value::Quantity {
            dim,
            // Text a cache stored with a float's error (#1485) reads as
            // the value it stands for.
            si: quantity(t, dim)?.round(FLOAT_DIGITS),
        }),
        Kind::Tolerance => tolerance(t),
        Kind::TemperatureCoefficient => per_kelvin(t),
        Kind::Dielectric => dielectric(t).map(Value::Dielectric),
        Kind::Package => (!t.is_empty()).then(|| Value::Package(t.to_lowercase())),
        Kind::Temperature => range(t),
        Kind::Mounting => match t.to_ascii_lowercase().as_str() {
            "smd" => Some(Value::Mounting(Mounting::Smd)),
            "through" => Some(Value::Mounting(Mounting::Through)),
            "other" => Some(Value::Mounting(Mounting::Other)),
            _ => None,
        },
    }
}

/// `t` less a `±`, `+/-` or `+-` before it, and whether it had one.
fn unsigned(t: &str) -> (&str, bool) {
    for p in ["±", "+/-", "+-"] {
        if let Some(r) = t.strip_prefix(p) {
            return (r.trim_start(), true);
        }
    }
    (t, false)
}

fn compact(t: &str) -> String {
    t.chars().filter(|c| !c.is_whitespace()).collect()
}

fn tolerance(t: &str) -> Option<Value> {
    let (m, _) = unsigned(t);
    let c = compact(m);
    if let Some(n) = c.strip_suffix('%') {
        return Some(Value::Ratio(Dec::parse(n)?.abs().shift(-2)?));
    }
    if let Some(n) = c.strip_suffix("ppm") {
        return Some(Value::Ratio(Dec::parse(n)?.abs().shift(-6)?));
    }
    Dim::ELECTRICAL.iter().find_map(|(_, dim, _)| {
        Some(Value::Absolute {
            dim: *dim,
            si: quantity(m, *dim)?.abs(),
        })
    })
}

fn per_kelvin(t: &str) -> Option<Value> {
    let (m, magnitude) = unsigned(t);
    let c = compact(m);
    for (suffix, by) in [
        ("ppm/K", -6),
        ("ppm/°C", -6),
        ("ppm/℃", -6),
        ("ppm/C", -6),
        ("%/K", -2),
        ("%/°C", -2),
    ] {
        if let Some(n) = c.strip_suffix(suffix) {
            let v = Dec::parse(n)?.shift(by)?;
            return Some(Value::PerKelvin(if magnitude { v.abs() } else { v }));
        }
    }
    None
}

fn dielectric(t: &str) -> Option<&'static str> {
    let u = t.to_ascii_uppercase();
    if u == "NP0" || u == "NPO" {
        return Some("C0G");
    }
    DIELECTRICS.iter().find(|d| **d == u).copied()
}

fn celsius(t: &str) -> Option<Dec> {
    let t = t.trim();
    let n = ["°C", "℃", "C"]
        .iter()
        .find_map(|s| t.strip_suffix(s))
        .unwrap_or(t);
    Dec::parse(n.trim())
}

fn range(t: &str) -> Option<Value> {
    for sep in [" to ", "~", "..", "…"] {
        if let Some((a, b)) = t.split_once(sep) {
            let (low, high) = (celsius(a)?, celsius(b)?);
            return (low <= high).then_some(Value::Range { low, high });
        }
    }
    let one = celsius(t)?;
    Some(Value::Range {
        low: one,
        high: one,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(name: &str, text: &str) -> Value {
        read(name, text)
            .unwrap_or_else(|| panic!("{name} is in the vocabulary"))
            .unwrap_or_else(|e| panic!("{name}={text}: {e}"))
    }

    /// #1485: a float with its rounding error is written as the value it
    /// stands for, and stored text with the error reads as that value.
    #[test]
    fn floats_and_stored_text_carry_no_rounding_error() {
        let c = Dim::CAPACITANCE;
        for (si, text) in [
            (1.0000000000000001e-7, "100 nF"),
            (9.999999999999999e-6, "10 uF"),
            (9.999999999999999e-5, "100 uF"),
            (2.2000000000000003e-9, "2.2 nF"),
            (4.700000000000001e-9, "4.7 nF"),
        ] {
            assert_eq!(si_text(si, c).as_deref(), Some(text), "{si}");
        }
        let have = read_kind(Kind::Quantity(c), "100.00000000000001 nF").unwrap();
        let asked = read_kind(Kind::Quantity(c), "100nF").unwrap();
        assert_eq!(have, asked);
        assert_eq!(
            tidy("capacitance", "100.00000000000001 nF").as_deref(),
            Some("100 nF")
        );
        assert_eq!(tidy("capacitance", "100 nF"), None);
        assert_eq!(tidy("package", "0402"), None);
    }

    #[test]
    fn values_read_by_value_not_text() {
        assert_eq!(v("capacitance", "100nF"), v("capacitance", "0.1 uF"));
        assert_eq!(v("capacitance", "100 nF"), v("capacitance", "100000 pF"));
        assert_eq!(v("resistance", "4.7 kOhm"), v("resistance", "4700 \u{3a9}"));
        assert_eq!(v("tolerance", "±5%"), v("tolerance", "50000 ppm"));
        assert_eq!(
            v("tolerance", "1 %"),
            Value::Ratio(Dec::new(1, -2).unwrap())
        );
        assert_eq!(
            v("tolerance", "±0.25 pF"),
            Value::Absolute {
                dim: Dim::CAPACITANCE,
                si: Dec::new(25, -14).unwrap()
            }
        );
        assert_eq!(
            v("temperature_coefficient", "100 ppm/K"),
            v("temperature_coefficient", "100ppm/°C")
        );
        assert_eq!(
            v("temperature_coefficient", "-200 ppm/K"),
            Value::PerKelvin(Dec::new(-2, -4).unwrap())
        );
        assert_eq!(v("dielectric", "np0"), Value::Dielectric("C0G"));
        assert_eq!(v("package", " 0402 "), v("package", "0402"));
        assert_eq!(v("package", "SOT-23-5"), Value::Package("sot-23-5".into()));
        assert_eq!(
            v("operating_temperature", "-55 °C to 125 °C"),
            v("operating_temperature", "-55°C~+125°C")
        );
        assert_eq!(
            v("operating_temperature", "85 °C"),
            Value::Range {
                low: Dec::new(85, 0).unwrap(),
                high: Dec::new(85, 0).unwrap()
            }
        );
        assert_eq!(v("mounting", "SMD"), Value::Mounting(Mounting::Smd));
        assert!(read("colour", "red").is_none());
        assert_eq!(names().len(), VOCABULARY.len());
    }

    #[test]
    fn design_reviews_names_read_as_quantities() {
        assert_eq!(
            v("load_capacitance", "20 pF"),
            v("load_capacitance", "0.02 nF")
        );
        assert!(matches!(
            v("forward_voltage", "2.1 V"),
            Value::Quantity {
                dim: Dim::VOLTAGE,
                ..
            }
        ));
        assert_eq!(
            v("reference_voltage", "800 mV"),
            v("reference_voltage", "0.8 V")
        );
        assert_eq!(name_for("Load Capacitance"), Some("load_capacitance"));
        assert_eq!(
            name_for("Voltage - Forward (Vf) (Max)"),
            Some("forward_voltage")
        );
        assert_eq!(name_for("Voltage - Reference"), Some("reference_voltage"));
    }

    #[test]
    fn values_that_dont_read_are_parameter_invalid() {
        for (n, t) in [
            ("capacitance", "100 nH"),
            ("capacitance", "lots"),
            ("tolerance", "5"),
            ("dielectric", "X9Z"),
            ("package", "  "),
            ("operating_temperature", "125 °C to -55 °C"),
            ("mounting", "glued"),
            ("voltage_rating", ""),
        ] {
            let e = read(n, t).unwrap().unwrap_err();
            assert_eq!(e.code, Code::ParameterInvalid, "{n}={t}");
            assert_eq!(e.details["parameter"], n);
            assert_eq!(e.details["value"], t);
        }
    }

    #[test]
    fn quantities_are_exact_si_values() {
        assert_eq!(
            quantity("3.3 V", Dim::VOLTAGE),
            quantity("3300 mV", Dim::VOLTAGE)
        );
        assert_eq!(quantity("4.7 uH", Dim::INDUCTANCE), Dec::new(47, -7));
        assert_eq!(quantity("0 V", Dim::VOLTAGE), Some(Dec::ZERO));
        assert_eq!(quantity("3.3 A", Dim::VOLTAGE), None);
    }

    #[test]
    fn sources_spellings_map_onto_the_vocabulary() {
        for (spelt, name) in [
            ("Voltage - Rated", "voltage_rating"),
            ("Voltage Rating", "voltage_rating"),
            ("Rated Current", "current_rating"),
            ("Capacitance", "capacitance"),
            ("Package / Case", "package"),
            ("Tolerance", "tolerance"),
            ("Temperature Coefficient", "temperature_coefficient"),
            ("Operating Temperature", "operating_temperature"),
            ("Mounting Type", "mounting"),
        ] {
            assert_eq!(name_for(spelt), Some(name), "{spelt}");
        }
        for (name, _, _) in VOCABULARY {
            assert_eq!(name_for(name), Some(name), "{name} maps to itself");
        }
        for other in ["Colour", "Voltage", "Power", "ki_keywords", ""] {
            assert_eq!(name_for(other), None, "{other}");
        }
    }

    #[test]
    fn quantities_write_as_text_that_reads_back() {
        let cases = [
            (Dim::CAPACITANCE, 1e-7, "100 nF"),
            (Dim::CAPACITANCE, 4.7e-12, "4.7 pF"),
            (Dim::RESISTANCE, 4700.0, "4.7 kOhm"),
            (Dim::RESISTANCE, 0.0, "0 Ohm"),
            (Dim::RESISTANCE, 0.01, "10 mOhm"),
            (Dim::VOLTAGE, 16.0, "16 V"),
            (Dim::POWER, 0.0625, "62.5 mW"),
            (Dim::FREQUENCY, 1.2e7, "12 MHz"),
            (Dim::INDUCTANCE, 2.2e-6, "2.2 uH"),
            (Dim::CURRENT, 3.0, "3 A"),
            (Dim::CAPACITANCE, 1e-15, "0.001 pF"),
            (Dim::RESISTANCE, 2.2e10, "22 GOhm"),
        ];
        for (dim, si, text) in cases {
            assert_eq!(si_text(si, dim).as_deref(), Some(text), "{si}");
            let back = quantity(text, dim).unwrap();
            assert_eq!(back, Dec::parse(&format!("{si}")).unwrap(), "{text}");
        }
        assert_eq!(si_text(f64::NAN, Dim::VOLTAGE), None);
        assert_eq!(si_text(f64::INFINITY, Dim::VOLTAGE), None);
        assert_eq!(si_text(1.0, Dim::LENGTH), None);
        assert_eq!(si_text(-5.0, Dim::VOLTAGE).as_deref(), Some("-5 V"));
        assert_eq!(percent_text(0.01).as_deref(), Some("1%"));
        assert_eq!(percent_text(0.005).as_deref(), Some("0.5%"));
        assert_eq!(percent_text(f64::NAN), None);
        assert_eq!(
            range_text(-55.0, 125.0).as_deref(),
            Some("-55 °C to 125 °C")
        );
        assert_eq!(range_text(125.0, -55.0), None);
    }

    /// #2151: what distributors write in a schematic's fields.
    #[test]
    fn a_sources_everyday_values_are_imported_as_the_vocabulary_reads_them() {
        let i = |n: &'static str, t: &str| imported(n, t);
        for blank in ["", " ", "-", "~", "*"] {
            assert_eq!(i("tolerance", blank), None, "{blank:?}");
            assert_eq!(i("dielectric", blank), None, "{blank:?}");
            assert_eq!(i("package", blank), None, "{blank:?}");
        }
        for (name, text, want) in [
            ("mounting", "Surface Mount", ("mounting", "smd")),
            ("mounting", "Surface Mount, MLCC", ("mounting", "smd")),
            ("mounting", "Through Hole", ("mounting", "through")),
            ("mounting", "SMD", ("mounting", "SMD")),
            ("power_rating", "0.1W, 1/10W", ("power_rating", "0.1W")),
            ("temperature_coefficient", "X7R", ("dielectric", "X7R")),
            ("temperature_coefficient", "C0G, NP0", ("dielectric", "C0G")),
            (
                "temperature_coefficient",
                "100 ppm/K",
                ("temperature_coefficient", "100 ppm/K"),
            ),
            // What reads is kept as written, and what can't be read is too,
            // for `parameter_invalid` to name.
            ("resistance", "4.7 kOhm", ("resistance", "4.7 kOhm")),
            ("package", "SOT-23, 3 pin", ("package", "SOT-23, 3 pin")),
            (
                "mounting",
                "Surface Mount, Through Hole",
                ("mounting", "Surface Mount, Through Hole"),
            ),
            ("voltage_rating", "16V, 25V", ("voltage_rating", "16V, 25V")),
            ("resistance", "4,7k", ("resistance", "4,7k")),
            ("mounting", "Panel", ("mounting", "Panel")),
            (
                "operating_temperature",
                "-55°C ~ 150°C (TJ)",
                ("operating_temperature", "-55°C ~ 150°C (TJ)"),
            ),
        ] {
            assert_eq!(
                i(name, text),
                Some((want.0, want.1.to_owned())),
                "{name} {text:?}"
            );
        }
    }
}
