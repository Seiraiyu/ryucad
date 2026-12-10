//! CONTRACT STUB (agent B replaces): sparse LU, real and complex.

use crate::core::C64;
use std::fmt::Debug;
use std::ops::{Add, Div, Mul, Neg, Sub};

pub trait Scalar:
    Copy
    + Default
    + PartialEq
    + Debug
    + Send
    + Sync
    + Add<Output = Self>
    + Sub<Output = Self>
    + Mul<Output = Self>
    + Div<Output = Self>
    + Neg<Output = Self>
{
    const ZERO: Self;
    /// The size pivoting compares.
    fn magnitude(self) -> f64;
}

impl Scalar for f64 {
    const ZERO: f64 = 0.0;
    fn magnitude(self) -> f64 {
        self.abs()
    }
}

impl Scalar for C64 {
    const ZERO: C64 = C64::ZERO;
    fn magnitude(self) -> f64 {
        self.re.abs() + self.im.abs()
    }
}

/// Which entries of an n × n matrix may be non-zero; every diagonal is.
#[derive(Clone, Debug, PartialEq)]
pub struct Pattern {
    n: usize,
}

impl Pattern {
    pub fn new(n: usize) -> Pattern {
        Pattern { n }
    }
    pub fn insert(&mut self, _r: usize, _c: usize) {
        todo!()
    }
    pub fn size(&self) -> usize {
        self.n
    }
}

pub struct Sparse<T> {
    _v: Vec<T>,
}

impl<T: Scalar> Sparse<T> {
    pub fn new(_p: &Pattern) -> Sparse<T> {
        todo!()
    }
    pub fn clear(&mut self) {
        todo!()
    }
    pub fn add(&mut self, _r: usize, _c: usize, _v: T) {
        todo!()
    }
    pub fn get(&self, _r: usize, _c: usize) -> T {
        todo!()
    }
    pub fn solve(&mut self, _b: &mut [T]) -> Result<(), usize> {
        todo!()
    }
}
