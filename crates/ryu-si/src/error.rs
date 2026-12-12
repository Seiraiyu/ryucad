//! `ryu-si`'s refusals. Like `ryu-spice`, the crate doesn't depend on
//! `ryu-doc`, so each refusal names as text the code ryueda raises for it.

use std::fmt;

#[derive(Clone, Debug, PartialEq)]
pub enum Error {
    /// A Touchstone line that doesn't read: `si_touchstone_parse`.
    Parse { line: usize, message: String },
    /// A Touchstone keyword or option this reader doesn't take (2.1's
    /// additions, noise data): `si_touchstone_unsupported`.
    Unsupported { line: usize, what: String },
    /// A network or a request that can't be: a grid out of order, a
    /// reference impedance not positive, a port out of range, two grids
    /// that differ: `si_network_invalid`.
    Invalid { message: String },
    /// A connection whose loop has no solution at a frequency (two ideal
    /// reflections facing each other): `si_singular`.
    Singular { freq: f64 },
    /// A cap passed (`ports`, `points`): `si_cap_exceeded`.
    CapExceeded { cap: &'static str, limit: u64 },
    /// Cancelled through the caller's flag: `cancelled`.
    Cancelled,
}

impl Error {
    pub fn code(&self) -> &'static str {
        match self {
            Error::Parse { .. } => "si_touchstone_parse",
            Error::Unsupported { .. } => "si_touchstone_unsupported",
            Error::Invalid { .. } => "si_network_invalid",
            Error::Singular { .. } => "si_singular",
            Error::CapExceeded { .. } => "si_cap_exceeded",
            Error::Cancelled => "cancelled",
        }
    }

    pub(crate) fn invalid(message: impl Into<String>) -> Error {
        Error::Invalid {
            message: message.into(),
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Parse { line, message } => write!(f, "line {line}: {message}"),
            Error::Unsupported { line, what } => write!(f, "line {line}: {what} isn't supported"),
            Error::Invalid { message } => write!(f, "{message}"),
            Error::Singular { freq } => {
                write!(f, "the connection has no solution at {freq} Hz")
            }
            Error::CapExceeded { cap, limit } => write!(f, "more than {limit} {cap}"),
            Error::Cancelled => write!(f, "cancelled"),
        }
    }
}

impl std::error::Error for Error {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_refusal_names_its_code() {
        let e = Error::Parse {
            line: 4,
            message: "expected 9 numbers, found 7".into(),
        };
        assert_eq!(e.code(), "si_touchstone_parse");
        assert_eq!(e.to_string(), "line 4: expected 9 numbers, found 7");
        assert_eq!(Error::Singular { freq: 1e9 }.code(), "si_singular");
        assert_eq!(
            Error::CapExceeded {
                cap: "points",
                limit: 5
            }
            .to_string(),
            "more than 5 points"
        );
    }
}
