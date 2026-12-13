//! Signal integrity in ryueda (design 1144, ryueda 12.D): library
//! components' Touchstone bindings, channels on boards, and their runs:
//! S-parameters, TDR and TDT, and the findings judged from them.

pub mod binding;
pub mod build;
pub mod cache;
pub mod channel;
pub mod cmd;
pub mod path;
pub mod run;

/// The codes a channel's run finds: judged by `board si run`, waived in
/// the board's rules like DRC's.
pub const FINDINGS: [crate::error::Code; 7] = [
    crate::error::Code::SiImpedance,
    crate::error::Code::SiReturnLoss,
    crate::error::Code::SiInsertionLoss,
    crate::error::Code::SiStub,
    crate::error::Code::SiSkew,
    crate::error::Code::SiOpen,
    crate::error::Code::SiOutOfRange,
];
