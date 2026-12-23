//! A channel (design 1144, ryueda 12.D): `boards/<b>/channels/<id>.json`,
//! kind `ryueda.channel`. A net, or a pair (named by its `p` half, its
//! partner the design's), between two ends; each end its pads (one, or
//! the `p` half's then the `n` half's), whether the part owning them sits
//! there as its Touchstone file (`model`), and what closes it (an
//! impedance per conductor). Optional limits (the impedance tolerance,
//! return and insertion loss up to frequencies) and the band it runs
//! over. Quantities are written as people write them (`45 ohm`,
//! `480 MHz`), losses as decibels (`10`, `1.5`), read exactly.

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
}

impl Limits {
    pub fn is_empty(&self) -> bool {
        *self == Limits::default()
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

    #[test]
    fn quantities_read_exactly() {
        assert_eq!(quantity("480 MHz", Dim::FREQUENCY), Some(480e6));
        assert_eq!(quantity("45 ohm", Dim::RESISTANCE), Some(45.0));
        assert_eq!(quantity("4k7", Dim::RESISTANCE), Some(4700.0));
        assert_eq!(db("1.5"), Some(1.5));
        assert_eq!(db("1e3"), None);
    }
}
