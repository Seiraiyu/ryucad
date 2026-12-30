//! Route legalisation (design 1036, ryueda 8): the agent gives the
//! topology (layers, vias, waypoints), this crate gives exact geometry or
//! says why it can't. Integer nanometres; `ryu_math` for the few roots;
//! never a platform float function. Product-neutral: it reads no files and
//! knows no product, only `ryu-board`'s geometry and `ryu-copper`'s bodies.

pub mod corner;
pub mod drag;
pub mod escape;
mod held;
pub mod hull;
pub mod lanes;
pub mod leg;
pub mod length;
pub mod meander;
pub mod neck;
pub mod offset;
pub mod pair;
pub mod route;
pub mod search;
pub mod shove;
pub mod smooth;
pub mod trial;
pub mod via;
pub mod walk;
pub mod world;

#[cfg(test)]
pub(crate) mod testing;
