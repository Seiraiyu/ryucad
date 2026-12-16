//! Common-practice fastener values: the clearance holes, counterbores
//! and countersinks an experienced engineer quotes from memory for the
//! everyday ISO fasteners, written for ryucad (design 1404).
//!
//! Sources: common practice. These are not transcribed from ISO 273,
//! 4762, 7380, 10642, 7046, 2009, 4014, 4017 or 4032, which are paid
//! standards; they are the values in everyday use, rounded as shops
//! quote them. Every value is [`Source::CommonPractice`] and carries
//! [`NOTE`]; a project's `hole_standards.json` entry always wins over
//! one. Clearances by fit are ISO 273's fine, medium and coarse series
//! as commonly quoted (`close`, `normal`, `loose`), the same for every
//! standard at one size. Coarse-thread metric only; first-choice sizes.

use crate::{NM_PER_UM, Nm, Source, Valued};

/// What every common-practice value says beside it.
pub const NOTE: &str = "common practice value, not from the standard; check the standard or the part's datasheet for critical fits";

const fn um(x: i64) -> Nm {
    x * NM_PER_UM
}

/// Clearance by size: close, normal, loose, in micrometres.
const CLEARANCE: &[(&str, [i64; 3])] = &[
    ("M2", [2_200, 2_400, 2_600]),
    ("M2.5", [2_700, 2_900, 3_100]),
    ("M3", [3_200, 3_400, 3_600]),
    ("M4", [4_300, 4_500, 4_800]),
    ("M5", [5_300, 5_500, 5_800]),
    ("M6", [6_400, 6_600, 7_000]),
    ("M8", [8_400, 9_000, 10_000]),
    ("M10", [10_500, 11_000, 12_000]),
    ("M12", [13_000, 13_500, 14_500]),
    ("M16", [17_000, 17_500, 18_500]),
    ("M20", [21_000, 22_000, 24_000]),
    ("M24", [25_000, 26_000, 28_000]),
];

/// A fastener's mouth, in micrometres and degrees.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mouth {
    /// Diameter and depth.
    Counterbore(i64, i64),
    /// Diameter and included angle.
    Countersink(i64, u32),
    /// A clearance only (hex bolts and nuts).
    None,
}

use Mouth::{Counterbore as Cb, Countersink as Csk};

const SOCKET_HEAD: &[(&str, Mouth)] = &[
    ("M2", Cb(4_400, 2_400)),
    ("M2.5", Cb(5_400, 2_900)),
    ("M3", Cb(6_500, 3_400)),
    ("M4", Cb(8_000, 4_400)),
    ("M5", Cb(9_500, 5_400)),
    ("M6", Cb(11_000, 6_500)),
    ("M8", Cb(14_000, 8_600)),
    ("M10", Cb(17_500, 10_800)),
    ("M12", Cb(20_000, 13_000)),
    ("M16", Cb(26_000, 17_500)),
    ("M20", Cb(33_000, 21_500)),
    ("M24", Cb(40_000, 25_500)),
];

const BUTTON_HEAD: &[(&str, Mouth)] = &[
    ("M3", Cb(6_500, 2_000)),
    ("M4", Cb(8_500, 2_600)),
    ("M5", Cb(10_500, 3_200)),
    ("M6", Cb(11_500, 3_700)),
    ("M8", Cb(15_000, 4_800)),
    ("M10", Cb(18_500, 6_000)),
    ("M12", Cb(22_000, 7_100)),
    ("M16", Cb(29_000, 9_300)),
];

const COUNTERSUNK_SOCKET: &[(&str, Mouth)] = &[
    ("M3", Csk(7_000, 90)),
    ("M4", Csk(9_000, 90)),
    ("M5", Csk(11_500, 90)),
    ("M6", Csk(13_500, 90)),
    ("M8", Csk(18_000, 90)),
    ("M10", Csk(22_500, 90)),
    ("M12", Csk(27_000, 90)),
    ("M16", Csk(34_000, 90)),
    ("M20", Csk(40_500, 90)),
];

const COUNTERSUNK_SMALL: &[(&str, Mouth)] = &[
    ("M2", Csk(4_500, 90)),
    ("M2.5", Csk(5_600, 90)),
    ("M3", Csk(6_500, 90)),
    ("M4", Csk(9_500, 90)),
    ("M5", Csk(10_500, 90)),
    ("M6", Csk(12_800, 90)),
    ("M8", Csk(17_500, 90)),
    ("M10", Csk(20_500, 90)),
];

const HEX: &[(&str, Mouth)] = &[
    ("M2", Mouth::None),
    ("M2.5", Mouth::None),
    ("M3", Mouth::None),
    ("M4", Mouth::None),
    ("M5", Mouth::None),
    ("M6", Mouth::None),
    ("M8", Mouth::None),
    ("M10", Mouth::None),
    ("M12", Mouth::None),
    ("M16", Mouth::None),
    ("M20", Mouth::None),
    ("M24", Mouth::None),
];

/// A fastener standard of the set: its key in hole files (`iso4762`),
/// what it is, and its sizes with their mouths.
#[derive(Debug)]
pub struct Fastener {
    pub key: &'static str,
    pub name: &'static str,
    sizes: &'static [(&'static str, Mouth)],
}

/// The set, as `ryucad standards fasteners` lists it.
pub const FASTENERS: &[Fastener] = &[
    Fastener {
        key: "iso4762",
        name: "socket head cap screw",
        sizes: SOCKET_HEAD,
    },
    Fastener {
        key: "iso7380",
        name: "button head socket screw",
        sizes: BUTTON_HEAD,
    },
    Fastener {
        key: "iso10642",
        name: "countersunk socket screw",
        sizes: COUNTERSUNK_SOCKET,
    },
    Fastener {
        key: "iso7046",
        name: "countersunk cross-recessed screw",
        sizes: COUNTERSUNK_SMALL,
    },
    Fastener {
        key: "iso2009",
        name: "countersunk slotted screw",
        sizes: COUNTERSUNK_SMALL,
    },
    Fastener {
        key: "iso4014",
        name: "hex bolt",
        sizes: HEX,
    },
    Fastener {
        key: "iso4017",
        name: "hex screw",
        sizes: HEX,
    },
    Fastener {
        key: "iso4032",
        name: "hex nut",
        sizes: HEX,
    },
];

/// The set's standard under `key`.
pub fn fastener(key: &str) -> Option<&'static Fastener> {
    FASTENERS.iter().find(|f| f.key == key)
}

impl Fastener {
    /// Its sizes, smallest first.
    pub fn size_names(&self) -> Vec<&'static str> {
        self.sizes.iter().map(|(s, _)| *s).collect()
    }

    pub fn has(&self, size: &str) -> bool {
        self.sizes.iter().any(|(s, _)| *s == size)
    }

    fn mouth(&self, size: &str) -> Option<Mouth> {
        self.sizes.iter().find(|(s, _)| *s == size).map(|(_, m)| *m)
    }

    /// The clearance at a fit (`close`, `normal`, `loose`).
    pub fn clearance(&self, size: &str, fit: &str) -> Option<Valued<Nm>> {
        self.mouth(size)?;
        let i = ["close", "normal", "loose"]
            .iter()
            .position(|f| *f == fit)?;
        let (_, row) = CLEARANCE.iter().find(|(s, _)| *s == size)?;
        Some(Valued::new(um(row[i]), Source::CommonPractice))
    }

    /// Diameter and depth.
    pub fn counterbore(&self, size: &str) -> Option<(Valued<Nm>, Valued<Nm>)> {
        match self.mouth(size)? {
            Mouth::Counterbore(d, h) => Some((
                Valued::new(um(d), Source::CommonPractice),
                Valued::new(um(h), Source::CommonPractice),
            )),
            _ => None,
        }
    }

    /// Diameter and included angle in degrees.
    pub fn countersink(&self, size: &str) -> Option<(Valued<Nm>, Valued<u32>)> {
        match self.mouth(size)? {
            Mouth::Countersink(d, a) => Some((
                Valued::new(um(d), Source::CommonPractice),
                Valued::new(a, Source::CommonPractice),
            )),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A metric size's diameter in µm (`M2.5` is 2500), for ordering.
    fn um_of(size: &str) -> i64 {
        let d = &size[1..];
        let (w, f) = d.split_once('.').unwrap_or((d, ""));
        w.parse::<i64>().unwrap() * 1000 + format!("{f:0<3}").parse::<i64>().unwrap()
    }

    #[test]
    fn values_by_hand() {
        let cap = fastener("iso4762").unwrap();
        assert_eq!(cap.clearance("M3", "normal").unwrap().value, 3_400_000);
        assert_eq!(cap.counterbore("M5").unwrap().0.value, 9_500_000);
        assert_eq!(cap.countersink("M5"), None);
        let csk = fastener("iso10642").unwrap();
        assert_eq!(csk.countersink("M5").unwrap().1.value, 90);
        assert_eq!(csk.clearance("M2", "normal"), None, "outside its range");
        assert_eq!(fastener("iso4014").unwrap().counterbore("M8"), None);
        assert!(fastener("din912").is_none());
        assert_eq!(cap.clearance("M3", "snug"), None);
    }

    #[test]
    fn every_value_is_sound() {
        for f in FASTENERS {
            assert!(!f.sizes.is_empty(), "{}", f.key);
            for (size, mouth) in f.sizes {
                let c = |fit| f.clearance(size, fit).unwrap().value;
                let (close, normal, loose) = (c("close"), c("normal"), c("loose"));
                assert!(close < normal && normal < loose, "{} {size}", f.key);
                match mouth {
                    Mouth::Counterbore(d, h) => {
                        assert!(um(*d) > loose && *h > 0, "{} {size}", f.key)
                    }
                    Mouth::Countersink(d, a) => {
                        assert!(um(*d) > loose && *a == 90, "{} {size}", f.key)
                    }
                    Mouth::None => {}
                }
            }
            // Sizes run smallest first, as the refusal lists them.
            assert!(
                f.sizes.windows(2).all(|w| um_of(w[0].0) < um_of(w[1].0)),
                "{}",
                f.key
            );
            for s in f.size_names() {
                assert!(CLEARANCE.iter().any(|(c, _)| *c == s), "{s}");
            }
        }
    }
}
