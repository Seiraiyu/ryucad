//! CONTRACT STUB (agent A replaces): expressions.

/// An unknown's index, until Task 3 brings `core::Var`.
type Var = usize;

#[derive(Clone, Debug, PartialEq)]
pub enum Expr {
    Num(f64),
}

pub fn parse(_text: &str) -> Result<Expr, String> {
    todo!()
}

impl Expr {
    pub fn eval(&self, _lookup: &dyn Fn(&str) -> Option<f64>) -> Result<f64, String> {
        todo!()
    }
    pub fn substitute(&self, _lookup: &dyn Fn(&str) -> Option<f64>) -> Expr {
        todo!()
    }
    pub fn rename(&self, _node: &dyn Fn(&str) -> String, _source: &dyn Fn(&str) -> String) -> Expr {
        todo!()
    }
    pub fn compile(
        &self,
        _node: &dyn Fn(&str) -> Option<Var>,
        _branch: &dyn Fn(&str) -> Option<Var>,
    ) -> Result<Compiled, String> {
        todo!()
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Compiled {
    deps: Vec<Var>,
}

impl Compiled {
    pub fn deps(&self) -> &[Var] {
        &self.deps
    }
    pub fn eval(&self, _x: &[f64], _time: f64, _grad: &mut [f64]) -> f64 {
        todo!()
    }
}
