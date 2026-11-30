//! Days as ryuplm writes them (design 1028): `YYYY-MM-DD`, a real
//! calendar day in years 0001 to 9999, compared as text, which is their
//! order. Judging never reads the clock: callers pass the day.

use serde_json::Value;

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Day(String);

fn leap(y: i64) -> bool {
    (y % 4 == 0 && y % 100 != 0) || y % 400 == 0
}

pub(crate) fn days_in(y: i64, m: u32) -> u32 {
    match m {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        _ if leap(y) => 29,
        _ => 28,
    }
}

/// The civil date `n` days after 1970-01-01 (Howard Hinnant's
/// `civil_from_days`, in integers).
pub(crate) fn civil(n: i64) -> (i64, u32, u32) {
    let z = n + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = (if mp < 10 { mp + 3 } else { mp - 9 }) as u32;
    let y = yoe + era * 400 + i64::from(m <= 2);
    (y, m, d)
}

/// Days from 1970-01-01 to `y-m-d` (`days_from_civil`).
fn from_civil(y: i64, m: u32, d: u32) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let m = i64::from(m);
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + i64::from(d) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

impl Day {
    pub fn parse(s: &str) -> Option<Day> {
        let b = s.as_bytes();
        if b.len() != 10 || b[4] != b'-' || b[7] != b'-' {
            return None;
        }
        let num = |r: std::ops::Range<usize>| -> Option<u32> {
            let t = &s[r];
            t.bytes()
                .all(|c| c.is_ascii_digit())
                .then(|| t.parse().ok())?
        };
        let (y, m, d) = (num(0..4)?, num(5..7)?, num(8..10)?);
        (y >= 1 && (1..=12).contains(&m) && d >= 1 && d <= days_in(i64::from(y), m))
            .then(|| Day(s.to_owned()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    fn parts(&self) -> (i64, u32, u32) {
        let n = |r: std::ops::Range<usize>| self.0[r].parse::<u32>().expect("checked");
        (i64::from(n(0..4)), n(5..7), n(8..10))
    }

    pub fn unix_days(&self) -> i64 {
        let (y, m, d) = self.parts();
        from_civil(y, m, d)
    }

    pub fn from_unix_days(n: i64) -> Day {
        let (y, m, d) = civil(n);
        Day(format!("{y:04}-{m:02}-{d:02}"))
    }

    /// The day `n` days later, held to 9999-12-31.
    pub fn plus(&self, n: i64) -> Day {
        let last = Day("9999-12-31".into()).unix_days();
        Day::from_unix_days((self.unix_days() + n).min(last))
    }
}

/// Today in UTC, from the system clock: only the CLI and the window call
/// this, and send the day in their requests.
pub fn today() -> Day {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    Day::from_unix_days(secs.div_euclid(86_400))
}

/// A day at `at` in a file: `invalid_document` unless it is one.
pub fn at(v: Value, at: &str) -> crate::error::Result<Day> {
    v.as_str()
        .and_then(Day::parse)
        .ok_or_else(|| ryu_doc::files::invalid(at, "a day, YYYY-MM-DD"))
}

/// The `as_of` a request carries, else today: `invalid_param` naming
/// `as_of` when it isn't a day.
pub fn as_of(asked: Option<&str>) -> crate::error::Result<Day> {
    match asked {
        None => Ok(today()),
        Some(s) => Day::parse(s).ok_or_else(|| {
            crate::error::Error::new(
                crate::error::Code::InvalidParam,
                format!("as_of {s:?} isn't a day, YYYY-MM-DD"),
            )
            .with("param", "as_of")
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn days_read_as_calendar_days() {
        for ok in ["2026-11-29", "2024-02-29", "0001-01-01", "9999-12-31"] {
            assert_eq!(Day::parse(ok).unwrap().as_str(), ok);
        }
        for bad in [
            "2025-02-29",
            "2026-13-01",
            "2026-1-01",
            "26-01-01",
            "2026-01-32",
            "0000-01-01",
            "2026-01-01T00:00",
            "",
        ] {
            assert!(Day::parse(bad).is_none(), "{bad}");
        }
    }

    #[test]
    fn days_add_and_order() {
        let d = Day::parse("2026-12-30").unwrap();
        assert_eq!(d.plus(2).as_str(), "2027-01-01");
        assert_eq!(
            Day::parse("2024-02-28").unwrap().plus(1).as_str(),
            "2024-02-29"
        );
        assert!(Day::parse("2026-01-02").unwrap() > Day::parse("2025-12-31").unwrap());
        assert_eq!(Day::from_unix_days(0).as_str(), "1970-01-01");
        assert_eq!(Day::parse("1970-01-01").unwrap().unix_days(), 0);
        assert_eq!(Day::parse(today().as_str()).unwrap(), today());
    }
}
