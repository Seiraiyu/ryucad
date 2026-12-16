//! Paper (design 1357, moved from ryucad's drawings): the ISO 216 and
//! ANSI Y14.1 sheet sizes every ryu product's drawings are laid out on,
//! and their orientation. Sizes are in millimetres.

use crate::style::Standard;

/// A sheet's paper.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Size {
    IsoA0,
    IsoA1,
    IsoA2,
    IsoA3,
    IsoA4,
    AnsiA,
    AnsiB,
    AnsiC,
    AnsiD,
    AnsiE,
}

/// Every size, as files write them.
pub const SIZES: [(&str, Size); 10] = [
    ("iso_a0", Size::IsoA0),
    ("iso_a1", Size::IsoA1),
    ("iso_a2", Size::IsoA2),
    ("iso_a3", Size::IsoA3),
    ("iso_a4", Size::IsoA4),
    ("ansi_a", Size::AnsiA),
    ("ansi_b", Size::AnsiB),
    ("ansi_c", Size::AnsiC),
    ("ansi_d", Size::AnsiD),
    ("ansi_e", Size::AnsiE),
];

impl Size {
    pub fn as_str(self) -> &'static str {
        SIZES.iter().find(|(_, s)| *s == self).expect("listed").0
    }

    pub fn parse(s: &str) -> Option<Size> {
        SIZES.iter().find(|(n, _)| *n == s).map(|(_, z)| *z)
    }

    /// Its long and short sides in millimetres (ISO 216; ANSI Y14.1's
    /// inches times 25.4).
    pub fn sides(self) -> [f64; 2] {
        match self {
            Size::IsoA0 => [1189.0, 841.0],
            Size::IsoA1 => [841.0, 594.0],
            Size::IsoA2 => [594.0, 420.0],
            Size::IsoA3 => [420.0, 297.0],
            Size::IsoA4 => [297.0, 210.0],
            Size::AnsiA => [279.4, 215.9],
            Size::AnsiB => [431.8, 279.4],
            Size::AnsiC => [558.8, 431.8],
            Size::AnsiD => [863.6, 558.8],
            Size::AnsiE => [1117.6, 863.6],
        }
    }

    /// The sheet's width and height, in millimetres.
    pub fn paper(self, o: Orientation) -> [f64; 2] {
        let [long, short] = self.sides();
        match o {
            Orientation::Landscape => [long, short],
            Orientation::Portrait => [short, long],
        }
    }

    /// The size a new sheet takes in `standard`: ANSI B or ISO A3.
    pub fn default_for(standard: Standard) -> Size {
        match standard {
            Standard::Asme => Size::AnsiB,
            Standard::Iso => Size::IsoA3,
        }
    }
}

/// Which way a sheet is turned.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Orientation {
    #[default]
    Landscape,
    Portrait,
}

impl Orientation {
    pub fn as_str(self) -> &'static str {
        match self {
            Orientation::Landscape => "landscape",
            Orientation::Portrait => "portrait",
        }
    }

    pub fn parse(s: &str) -> Option<Orientation> {
        match s {
            "landscape" => Some(Orientation::Landscape),
            "portrait" => Some(Orientation::Portrait),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_size_reads_back_and_turns() {
        for (name, size) in SIZES {
            assert_eq!(Size::parse(name), Some(size));
            assert_eq!(size.as_str(), name);
            let [w, h] = size.paper(Orientation::Landscape);
            assert!(w > h, "{name}");
            assert_eq!(size.paper(Orientation::Portrait), [h, w]);
        }
        assert_eq!(Size::parse("a3"), None);
        assert_eq!(Size::AnsiB.sides(), [431.8, 279.4]);
        assert_eq!(Size::default_for(Standard::Iso), Size::IsoA3);
        assert_eq!(Orientation::parse("portrait"), Some(Orientation::Portrait));
        assert_eq!(Orientation::default(), Orientation::Landscape);
    }
}
