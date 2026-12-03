//! Numbers as IPC-2581 writes them, from integers: millimetres with as
//! few decimals as hold the nanometres exactly (none for a whole number:
//! XSD's doubles take integers), degrees in [0, 360) from millidegrees,
//! and millionths as decimals. No float formatting anywhere.

use ryu_board::geom::Nm;

/// Nanometres as millimetres, exactly: `1.5`, `-0.000123`, `0`.
pub fn mm(v: Nm) -> String {
    decimal(v as i128, 1_000_000)
}

/// Millidegrees as degrees in [0, 360), exactly.
pub(crate) fn degrees(mdeg: i64) -> String {
    decimal(mdeg.rem_euclid(360_000) as i128, 1_000)
}

/// Millionths (a dielectric's constant and loss tangent) as a decimal.
pub(crate) fn ppm(v: i64) -> String {
    decimal(v as i128, 1_000_000)
}

fn decimal(v: i128, per: i128) -> String {
    let sign = if v < 0 { "-" } else { "" };
    let a = v.abs();
    let (whole, frac) = (a / per, a % per);
    if frac == 0 {
        return format!("{sign}{whole}");
    }
    let width = per.to_string().len() - 1;
    let f = format!("{frac:0width$}");
    format!("{sign}{whole}.{}", f.trim_end_matches('0'))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn millimetres_and_degrees_are_exact() {
        assert_eq!(mm(0), "0");
        assert_eq!(mm(1_500_000), "1.5");
        assert_eq!(mm(-123), "-0.000123");
        assert_eq!(mm(9_999_999_999_999), "9999999.999999");
        assert_eq!(mm(i64::MIN), "-9223372036854.775808");
        assert_eq!(degrees(0), "0");
        assert_eq!(degrees(90_000), "90");
        assert_eq!(degrees(12_345), "12.345");
        assert_eq!(degrees(-90_000), "270", "rotations are written in [0, 360)");
        assert_eq!(degrees(360_000), "0");
        assert_eq!(ppm(4_300_000), "4.3");
        assert_eq!(ppm(20_000), "0.02");
    }
}
