//! A channel (design 1144, ryueda 12.D): `boards/<b>/channels/<id>.json`,
//! kind `ryueda.channel`. A net, or a pair (named by its `p` half, its
//! partner the design's), between two ends; each end its pads (one, or
//! the `p` half's then the `n` half's), whether the part owning them sits
//! there as its Touchstone file (`model`), and what closes it (an
//! impedance per conductor). Optional limits (the impedance tolerance,
//! return and insertion loss up to frequencies) and the band it runs
//! over. Quantities are written as people write them (`45 ohm`,
//! `480 MHz`), losses as decibels (`10`, `1.5`), read exactly.
//!
//! ryueda 16.G adds an optional drive (a linear driver's impedance, rise,
//! swing and low level, as quantities: the owner's ruling on task
//! 01MAMCQWECFA4AF8S1YJ2FY9SB) and the limits judged on the far end's
//! waveform under it: overshoot, undershoot, signal top and base, flight
//! time and slope.

use crate::error::Code;
use crate::fault::Fault;
use ryu_doc::units::Dim;
use serde::{Deserialize, Serialize};

pub const CHANNELS: &str = "channels";
pub const KIND: &str = "ryueda.channel";
pub const FORMAT: u64 = 1;

/// The band a channel runs over when it gives none: DC to 10 GHz in
/// 1,001 points (10 MHz apart; a 98 ps rise).
pub const TO_HZ: f64 = 10e9;
pub const POINTS: usize = 1001;
/// The most points a band may have.
pub const MAX_POINTS: usize = 100_001;
/// An end's termination when it gives none: 50 Ω.
pub const TERMINATION_OHMS: f64 = 50.0;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct End {
    /// The pads at this end (`J2/B6`): one for a net; for a pair the `p`
    /// half's, then the `n` half's.
    pub pads: Vec<String>,
    /// The part owning these pads sits at this end as its Touchstone
    /// file (its library component's `si`), between its pads (side `b`)
    /// and the termination (side `a`).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub model: bool,
    /// What closes this end, per conductor (`45 ohm`); 50 Ω without.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub termination: Option<String>,
}

/// A loss limit up to a frequency: in decibels, positive.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LossLimit {
    pub to: String,
    pub db: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Limits {
    /// How far off its target the TDR may be, millionths; the net's
    /// class's (`impedance_tolerance_ppm`) without.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub impedance_tolerance_ppm: Option<i64>,
    /// The return loss must be at least this much up to each frequency.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub return_loss: Vec<LossLimit>,
    /// The insertion loss may be at most this much up to each frequency.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub insertion_loss: Vec<LossLimit>,
    /// The far end's peak above its settled top, millionths of the
    /// settled step (`top − base`); 0 to 10,000,000.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub overshoot_max_ppm: Option<i64>,
    /// How far it rings back under its top after the peak, millionths of
    /// the settled step; 0 to 10,000,000.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub undershoot_max_ppm: Option<i64>,
    /// The settled top at least this, millionths of the drive's swing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub top_min_ppm: Option<i64>,
    /// The settled base at most this, millionths of the drive's swing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_max_ppm: Option<i64>,
    /// The far end's 50 % crossing at most this after the driver's
    /// (`1.2 ns`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub flight_max: Option<String>,
    /// The far end's 10 to 90 % slope at least this many volts a
    /// nanosecond (`1.5`), read as decibels are.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub slope_min_v_per_ns: Option<String>,
}

impl Limits {
    pub fn is_empty(&self) -> bool {
        *self == Limits::default()
    }

    /// The limits judged on a driven waveform that are set, by name.
    pub fn driven(&self) -> Vec<&'static str> {
        let mut out = Vec::new();
        for (name, set) in [
            ("overshoot_max_ppm", self.overshoot_max_ppm.is_some()),
            ("undershoot_max_ppm", self.undershoot_max_ppm.is_some()),
            ("top_min_ppm", self.top_min_ppm.is_some()),
            ("base_max_ppm", self.base_max_ppm.is_some()),
            ("flight_max", self.flight_max.is_some()),
            ("slope_min_v_per_ns", self.slope_min_v_per_ns.is_some()),
        ] {
            if set {
                out.push(name);
            }
        }
        out
    }
}

/// A linear single-ended driver at the channel's `from` end: a step from
/// `low` to `low + swing` through `impedance`, rising in `rise` (10 to
/// 90 %). Its impedance closes `from`, so `from` gives no termination.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Drive {
    /// The driver's output impedance (`25 ohm`).
    pub impedance: String,
    /// Its 10 to 90 % rise (`500 ps`).
    pub rise: String,
    /// The step (`3.3 V`).
    pub swing: String,
    /// The level it steps from (`0 V` without).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub low: Option<String>,
}

/// A drive read: ohms, seconds and volts.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Driven {
    pub impedance: f64,
    pub rise: f64,
    pub swing: f64,
    pub low: f64,
}

impl Drive {
    /// Its values, when each reads (none when one doesn't).
    pub fn read(&self) -> Option<Driven> {
        Some(Driven {
            impedance: quantity(&self.impedance, Dim::RESISTANCE)?,
            rise: quantity(&self.rise, Dim::TIME)?,
            swing: quantity(&self.swing, Dim::VOLTAGE)?,
            low: match &self.low {
                Some(l) => quantity(l, Dim::VOLTAGE)?,
                None => 0.0,
            },
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Band {
    /// The top frequency (`5 GHz`).
    pub to: String,
    /// Points from DC to it, evenly spaced.
    pub points: usize,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Channel {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub net: Option<String>,
    /// A pair, by its `p` half's net.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pair: Option<String>,
    pub from: End,
    pub to: End,
    /// The driver at `from` (ryueda 16.G): the far end's waveform is
    /// taken and judged under it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub drive: Option<Drive>,
    #[serde(default, skip_serializing_if = "Limits::is_empty")]
    pub limits: Limits,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub band: Option<Band>,
}

/// `text` as `dim`'s SI value, exactly as written then rounded once.
pub fn quantity(text: &str, dim: Dim) -> Option<f64> {
    let d = crate::sim::value::read(text, dim)?;
    format!("{}e{}", d.mantissa(), d.exp()).parse().ok()
}

/// A loss in decibels: a plain number, at least 0.
pub fn db(text: &str) -> Option<f64> {
    let t = text.trim();
    let ok = !t.is_empty() && t.bytes().all(|b| b.is_ascii_digit() || b == b'.');
    let v: f64 = t.parse().ok().filter(|_| ok)?;
    v.is_finite().then_some(v)
}

impl Channel {
    /// Whether it is a pair's.
    pub fn is_pair(&self) -> bool {
        self.pair.is_some()
    }

    /// The net it names (a pair's `p` half).
    pub fn net_name(&self) -> &str {
        self.net
            .as_deref()
            .or(self.pair.as_deref())
            .unwrap_or_default()
    }

    /// Its band: top frequency and points.
    pub fn band(&self) -> (f64, usize) {
        match &self.band {
            Some(b) => (quantity(&b.to, Dim::FREQUENCY).unwrap_or(TO_HZ), b.points),
            None => (TO_HZ, POINTS),
        }
    }

    /// An end's termination, ohms.
    pub fn termination(e: &End) -> f64 {
        e.termination
            .as_deref()
            .and_then(|t| quantity(t, Dim::RESISTANCE))
            .unwrap_or(TERMINATION_OHMS)
    }

    /// What the file's own checks find: exactly one of `net` and `pair`;
    /// each end's pads one (a net) or two (a pair), each `<refdes>/<pad>`;
    /// terminations positive resistances; limits that read; a band of 2
    /// to [`MAX_POINTS`] points to a frequency above 0.
    pub fn check(&self) -> Vec<Fault> {
        let mut out = Vec::new();
        let bad = |out: &mut Vec<Fault>, ptr: &str, msg: String| {
            out.push(Fault::error(Code::InvalidDocument, msg).with("pointer", ptr));
        };
        if self.net.is_some() == self.pair.is_some() {
            bad(
                &mut out,
                "/net",
                "a channel names exactly one of net and pair".into(),
            );
        }
        let want = if self.is_pair() { 2 } else { 1 };
        for (name, e) in [("from", &self.from), ("to", &self.to)] {
            if e.pads.len() != want {
                bad(
                    &mut out,
                    &format!("/{name}/pads"),
                    format!(
                        "a {}'s end has {want} pad{}, not {}",
                        if want == 2 { "pair" } else { "net" },
                        if want == 2 { "s" } else { "" },
                        e.pads.len()
                    ),
                );
            }
            for (i, p) in e.pads.iter().enumerate() {
                let ok = p
                    .split_once('/')
                    .is_some_and(|(r, n)| !r.is_empty() && !n.is_empty() && !n.contains('/'));
                if !ok {
                    bad(
                        &mut out,
                        &format!("/{name}/pads/{i}"),
                        format!("{p:?} isn't a pad: write <refdes>/<pad>"),
                    );
                }
            }
            if let Some(t) = &e.termination
                && !quantity(t, Dim::RESISTANCE).is_some_and(|r| r > 0.0)
            {
                bad(
                    &mut out,
                    &format!("/{name}/termination"),
                    format!("termination {t:?} isn't a resistance above 0"),
                );
            }
        }
        if let Some(t) = self.limits.impedance_tolerance_ppm
            && !(1..=1_000_000).contains(&t)
        {
            bad(
                &mut out,
                "/limits/impedance_tolerance_ppm",
                format!("a tolerance of {t} ppm isn't from 1 to 1,000,000"),
            );
        }
        for (name, list) in [
            ("return_loss", &self.limits.return_loss),
            ("insertion_loss", &self.limits.insertion_loss),
        ] {
            for (i, l) in list.iter().enumerate() {
                if !quantity(&l.to, Dim::FREQUENCY).is_some_and(|f| f > 0.0) {
                    bad(
                        &mut out,
                        &format!("/limits/{name}/{i}/to"),
                        format!("{:?} isn't a frequency above 0", l.to),
                    );
                }
                if db(&l.db).is_none() {
                    bad(
                        &mut out,
                        &format!("/limits/{name}/{i}/db"),
                        format!("{:?} isn't a loss in decibels (a number, at least 0)", l.db),
                    );
                }
            }
        }
        self.check_drive(&mut out);
        if let Some(b) = &self.band {
            if !quantity(&b.to, Dim::FREQUENCY).is_some_and(|f| f > 0.0) {
                bad(
                    &mut out,
                    "/band/to",
                    format!("{:?} isn't a frequency above 0", b.to),
                );
            }
            if !(2..=MAX_POINTS).contains(&b.points) {
                bad(
                    &mut out,
                    "/band/points",
                    format!("a band has 2 to {MAX_POINTS} points, not {}", b.points),
                );
            }
        }
        out
    }

    /// The drive's faults and the driven limits': see [`Channel::check`].
    fn check_drive(&self, out: &mut Vec<Fault>) {
        let mut bad = |ptr: &str, msg: String| {
            out.push(Fault::error(Code::InvalidDocument, msg).with("pointer", ptr));
        };
        if let Some(d) = &self.drive {
            if !quantity(&d.impedance, Dim::RESISTANCE).is_some_and(|r| r > 0.0) {
                bad(
                    "/drive/impedance",
                    format!(
                        "a drive's impedance {:?} isn't a resistance above 0",
                        d.impedance
                    ),
                );
            }
            if !quantity(&d.rise, Dim::TIME).is_some_and(|t| t >= 0.0) {
                bad(
                    "/drive/rise",
                    format!("a drive's rise {:?} isn't a time of at least 0", d.rise),
                );
            }
            if !quantity(&d.swing, Dim::VOLTAGE).is_some_and(|v| v != 0.0) {
                bad(
                    "/drive/swing",
                    format!("a drive's swing {:?} isn't a voltage other than 0", d.swing),
                );
            }
            if let Some(l) = &d.low
                && quantity(l, Dim::VOLTAGE).is_none()
            {
                bad("/drive/low", format!("a drive's low {l:?} isn't a voltage"));
            }
            if self.is_pair() {
                bad(
                    "/drive",
                    "a drive is a single-ended driver: a pair's channel takes none (pairs wait for IBIS models)".into(),
                );
            }
            if self.from.termination.is_some() {
                bad(
                    "/from/termination",
                    "the drive's impedance closes from: give the drive's impedance or from's termination, not both".into(),
                );
            }
        }
        let l = &self.limits;
        for (name, v, top) in [
            ("overshoot_max_ppm", l.overshoot_max_ppm, 10_000_000),
            ("undershoot_max_ppm", l.undershoot_max_ppm, 10_000_000),
            ("top_min_ppm", l.top_min_ppm, 1_000_000),
            ("base_max_ppm", l.base_max_ppm, 1_000_000),
        ] {
            if let Some(v) = v
                && !(0..=top).contains(&v)
            {
                bad(
                    &format!("/limits/{name}"),
                    format!("{name} {v} isn't from 0 to {top}"),
                );
            }
        }
        if let Some(t) = &l.flight_max
            && !quantity(t, Dim::TIME).is_some_and(|t| t > 0.0)
        {
            bad(
                "/limits/flight_max",
                format!("flight_max {t:?} isn't a time above 0"),
            );
        }
        if let Some(s) = &l.slope_min_v_per_ns
            && !db(s).is_some_and(|s| s > 0.0)
        {
            bad(
                "/limits/slope_min_v_per_ns",
                format!("slope_min_v_per_ns {s:?} isn't a number above 0 (volts a nanosecond)"),
            );
        }
        if self.drive.is_none() {
            for name in l.driven() {
                bad(
                    &format!("/limits/{name}"),
                    format!(
                        "{name} is judged on the far end's waveform: SI limits need the channel's drive (--drive)"
                    ),
                );
            }
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use serde_json::json;

    pub(crate) fn usb() -> Channel {
        serde_json::from_value(json!({
            "pair": "usb_dp",
            "from": {"pads": ["J2/B6", "J2/B7"], "model": true},
            "to": {"pads": ["R5/1", "R6/1"], "termination": "45 ohm"},
            "limits": {"impedance_tolerance_ppm": 150000,
                       "return_loss": [{"to": "480 MHz", "db": "10"}]},
            "band": {"to": "5 GHz", "points": 2001}
        }))
        .unwrap()
    }

    #[test]
    fn a_channel_reads_writes_and_finds_nothing() {
        let c = usb();
        assert!(c.check().is_empty(), "{:?}", c.check());
        let text = crate::doc::to_string(&c, KIND, FORMAT);
        let back: Channel = crate::doc::read(text.as_bytes(), "c.json", KIND, FORMAT).unwrap();
        assert_eq!(back, c);
        assert_eq!(c.band(), (5e9, 2001));
        assert_eq!(Channel::termination(&c.to), 45.0);
        assert_eq!(Channel::termination(&c.from), 50.0);
        assert!(c.is_pair() && c.net_name() == "usb_dp");
    }

    #[test]
    fn what_a_channel_file_can_get_wrong() {
        let mut c = usb();
        c.net = Some("x".into());
        c.from.pads.pop();
        c.to.pads[0] = "R5".into();
        c.to.termination = Some("-5 ohm".into());
        c.limits.return_loss[0].db = "-3".into();
        c.limits.impedance_tolerance_ppm = Some(0);
        c.band = Some(Band {
            to: "fast".into(),
            points: 1,
        });
        let ptrs: Vec<String> = c
            .check()
            .iter()
            .map(|f| f.error.details["pointer"].as_str().unwrap().to_owned())
            .collect();
        assert_eq!(
            ptrs,
            [
                "/net",
                "/from/pads",
                "/to/pads/0",
                "/to/termination",
                "/limits/impedance_tolerance_ppm",
                "/limits/return_loss/0/db",
                "/band/to",
                "/band/points"
            ]
        );
    }

    pub(crate) fn driven() -> Channel {
        serde_json::from_value(json!({
            "net": "clk",
            "from": {"pads": ["U1/3"]},
            "to": {"pads": ["U2/7"], "termination": "1 Gohm"},
            "drive": {"impedance": "25 ohm", "rise": "500 ps", "swing": "3.3 V", "low": "0 V"},
            "limits": {"overshoot_max_ppm": 150000, "undershoot_max_ppm": 100000,
                       "top_min_ppm": 900000, "base_max_ppm": 100000,
                       "flight_max": "1.2 ns", "slope_min_v_per_ns": "1.5"}
        }))
        .unwrap()
    }

    #[test]
    fn a_driven_channel_reads_writes_and_finds_nothing() {
        let c = driven();
        assert!(c.check().is_empty(), "{:?}", c.check());
        let text = crate::doc::to_string(&c, KIND, FORMAT);
        let back: Channel = crate::doc::read(text.as_bytes(), "c.json", KIND, FORMAT).unwrap();
        assert_eq!(back, c);
        assert_eq!(
            c.drive.as_ref().unwrap().read(),
            Some(Driven {
                impedance: 25.0,
                rise: 500e-12,
                swing: 3.3,
                low: 0.0
            })
        );
        assert_eq!(c.limits.driven().len(), 6);
        // A negative low reads: the driver steps from it.
        let d = Drive {
            low: Some("-1 V".into()),
            ..c.drive.clone().unwrap()
        };
        assert_eq!(d.read().map(|d| d.low), Some(-1.0));
    }

    #[test]
    fn what_a_drive_can_get_wrong() {
        let ptrs = |c: &Channel| -> Vec<String> {
            c.check()
                .iter()
                .map(|f| f.error.details["pointer"].as_str().unwrap().to_owned())
                .collect()
        };
        let mut c = driven();
        c.net = None;
        c.pair = Some("usb_dp".into());
        c.from.pads.push("U1/4".into());
        c.to.pads.push("U2/8".into());
        c.from.termination = Some("50 ohm".into());
        c.drive = Some(Drive {
            impedance: "0 ohm".into(),
            rise: "fast".into(),
            swing: "0 V".into(),
            low: Some("1 A".into()),
        });
        c.limits.overshoot_max_ppm = Some(10_000_001);
        c.limits.undershoot_max_ppm = Some(-1);
        c.limits.top_min_ppm = Some(1_000_001);
        c.limits.base_max_ppm = Some(-5);
        c.limits.flight_max = Some("0 ns".into());
        c.limits.slope_min_v_per_ns = Some("0".into());
        assert_eq!(
            ptrs(&c),
            [
                "/drive/impedance",
                "/drive/rise",
                "/drive/swing",
                "/drive/low",
                "/drive",
                "/from/termination",
                "/limits/overshoot_max_ppm",
                "/limits/undershoot_max_ppm",
                "/limits/top_min_ppm",
                "/limits/base_max_ppm",
                "/limits/flight_max",
                "/limits/slope_min_v_per_ns",
            ]
        );
        // Any driven limit without a drive is refused at its pointer.
        let mut c = driven();
        c.drive = None;
        c.limits.overshoot_max_ppm = None;
        c.limits.top_min_ppm = None;
        c.limits.base_max_ppm = None;
        c.limits.slope_min_v_per_ns = None;
        assert_eq!(
            ptrs(&c),
            ["/limits/undershoot_max_ppm", "/limits/flight_max"]
        );
        // The old limits need no drive.
        assert!(usb().check().is_empty());
    }

    #[test]
    fn quantities_read_exactly() {
        assert_eq!(quantity("480 MHz", Dim::FREQUENCY), Some(480e6));
        assert_eq!(quantity("45 ohm", Dim::RESISTANCE), Some(45.0));
        assert_eq!(quantity("4k7", Dim::RESISTANCE), Some(4700.0));
        assert_eq!(db("1.5"), Some(1.5));
        assert_eq!(db("1e3"), None);
    }
}
