//! ryufield's refusals.

use core::fmt;

/// Why a field couldn't be compiled, classified or meshed.
#[derive(Clone, Debug, PartialEq)]
pub enum FieldError {
    /// A node's parameter is out of range: `path` is its JSON-pointer-like
    /// place in the tree (`/of/1/thickness`), `reason` what is wrong.
    InvalidNode { path: String, reason: &'static str },
    /// The tree has no finite bound (a bare TPMS, a half-space): it must
    /// be intersected with something bounded. `path` names the node.
    Unbounded { path: String },
    /// A resolution that isn't finite, or under [`crate::octree::MIN_RESOLUTION`].
    InvalidResolution { resolution: f64 },
    /// The box needs more octree levels than [`crate::octree::MAX_DEPTH`]
    /// at this resolution.
    TooDeep { depth: u32 },
    /// The `Work`'s cancel flag was set.
    Cancelled,
    /// The `Work`'s budget, in cells evaluated, would be passed: `spent`
    /// is what was spent before the level that would pass it, the same on
    /// every platform and thread count.
    BudgetExceeded { spent: u64, budget: u64 },
}

impl fmt::Display for FieldError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidNode { path, reason } => write!(f, "invalid node at {path}: {reason}"),
            Self::Unbounded { path } => write!(
                f,
                "the field at {path} has no bound: intersect it with something bounded"
            ),
            Self::InvalidResolution { resolution } => {
                write!(f, "invalid resolution {resolution} m")
            }
            Self::TooDeep { depth } => write!(
                f,
                "the box needs {depth} octree levels at this resolution, more than {}",
                crate::octree::MAX_DEPTH
            ),
            Self::Cancelled => f.write_str("cancelled"),
            Self::BudgetExceeded { spent, budget } => {
                write!(f, "budget exceeded: {spent} of {budget} cells spent")
            }
        }
    }
}

impl std::error::Error for FieldError {}
