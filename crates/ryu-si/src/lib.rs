//! Signal integrity for every ryu product (design 1144, ryueda 12.D).
//! Product-neutral: it knows networks, not boards or projects. An
//! N-port's S-parameters over a frequency grid (`network`), read from and
//! written to Touchstone files (`touchstone`), connected port to port
//! (`connect`), seen in mixed mode (`mixed`), checked for passivity and
//! causality (`checks`), and turned into time-domain responses
//! (`fft`, `time`). Every value is `f64` through `ryu_math`, sums in a
//! fixed order, so the same inputs give the same bits everywhere.

pub mod channel;
pub mod checks;
pub mod complex;
pub mod connect;
pub mod elements;
pub mod error;
pub mod fft;
pub mod line;
pub mod matrix;
pub mod mixed;
pub mod network;
pub mod time;
pub mod touchstone;
pub mod via;

pub use complex::C64;
pub use error::Error;
pub use matrix::Mat;
pub use network::Network;
