//! Opening a datasheet's URL in the browser (ryueda 19.E): the shared
//! `ryu_session::browse`, with ryueda's variable.

pub use ryu_session::browse::{OpenError, Refused, checked};

/// The variable naming the program that opens URLs, when set.
pub const BROWSER: &str = "RYUEDA_BROWSER";

/// Opens `url` in the browser, not waiting for it, once [`checked`]
/// passes it.
pub fn open(url: &str) -> Result<(), OpenError> {
    ryu_session::browse::open(url, BROWSER)
}
