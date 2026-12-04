//! What ryueda and ryucad exchange about a board's mechanics (design
//! 1037): the PCBA document (`ryu.pcba`), and the one meaning of a
//! footprint's model transform both products use (`model_pose`).
//! Product-neutral: integers in nanometres and millidegrees, canonical
//! JSON through `ryu-doc`, no geometry beyond a contour's shape.

pub mod pcba;
pub mod pose;

pub use pcba::*;
pub use pose::{Pose, frame_pose, model_pose};
