//! What ryueda and ryucad exchange about a board's mechanics (design
//! 1037): the PCBA document (`ryu.pcba`) ryueda writes, the envelope
//! (`ryu.envelope`, in `envelope`) ryucad writes, and the one meaning of a
//! footprint's model transform both products use (`model_pose`).
//! Product-neutral: integers in nanometres and millidegrees, canonical
//! JSON through `ryu-doc`, no geometry beyond a contour's shape.

pub mod envelope;
pub mod mesh;
pub mod pcba;
pub mod pose;

pub use pcba::*;
pub use pose::{Pose, frame_of, frame_pose, model_pose};
