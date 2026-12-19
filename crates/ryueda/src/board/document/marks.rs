//! Pin-1 and polarity marks on an assembly view (ryueda 20.E).

/// A part's mark and its pad's place (task 5 fills them).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Marks {
    pub pad: Option<[i64; 2]>,
}
