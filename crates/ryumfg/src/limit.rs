//! What a limit can be: a length, a formula in what was measured, or a
//! table by it. Every limit is evaluated in interval arithmetic, from
//! measurements that carry their own bounds, so the answer holds the true
//! limit.

use ryukei::interval::Interval;

/// What a limit may depend on, in metres.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Var {
    Depth,
    /// A hole's diameter, or a thread's nominal size.
    Diameter,
    Thickness,
    Radius,
}

impl Var {
    pub const ALL: [Var; 4] = [Var::Depth, Var::Diameter, Var::Thickness, Var::Radius];

    pub fn name(self) -> &'static str {
        match self {
            Var::Depth => "depth",
            Var::Diameter => "diameter",
            Var::Thickness => "thickness",
            Var::Radius => "radius",
        }
    }
}

/// The variables a rule measured.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Vars([Option<Interval>; 4]);

impl Vars {
    pub fn with(mut self, v: Var, x: Interval) -> Self {
        self.0[v as usize] = Some(x);
        self
    }

    pub fn get(&self, v: Var) -> Option<Interval> {
        self.0[v as usize]
    }
}

/// Between two rows of a table.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Between {
    /// The next larger row's value; below the first row, the first's.
    NextUp,
    /// Only the rows themselves have a value.
    CannotSay,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Limit {
    /// A length in metres; the interval holds the value as written.
    Length(Interval),
    /// A variable times a factor of at least zero.
    Times(Var, Interval),
    Sum(Vec<Limit>),
    Min(Vec<Limit>),
    Max(Vec<Limit>),
    Table(Table),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Table {
    pub by: Var,
    /// By rising key, in metres; `None` is a gap the source leaves.
    pub rows: Vec<(f64, Option<Limit>)>,
    pub between: Between,
    /// Past the last row; none is no value there.
    pub above: Option<Box<Limit>>,
}

/// Why a limit has no value here.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoLimit {
    /// The rule didn't measure this variable.
    Unmeasured(Var),
    /// The table gives nothing for this value.
    NotInTable(Var),
}

impl Limit {
    /// The limit's value for what was measured.
    pub fn at(&self, vars: &Vars) -> Result<Interval, NoLimit> {
        let all = |ls: &[Limit], f: fn(Interval, Interval) -> Interval, none: Interval| {
            let mut out: Option<Interval> = None;
            for l in ls {
                let x = l.at(vars)?;
                out = Some(out.map_or(x, |o| f(o, x)));
            }
            Ok(out.unwrap_or(none))
        };
        let zero = Interval::point(0.0);
        match self {
            Limit::Length(x) => Ok(*x),
            Limit::Times(v, k) => Ok(vars.get(*v).ok_or(NoLimit::Unmeasured(*v))? * *k),
            Limit::Sum(ls) => all(ls, |a, b| a + b, zero),
            Limit::Min(ls) => all(ls, Interval::min, zero),
            Limit::Max(ls) => all(ls, Interval::max, zero),
            Limit::Table(t) => t.at(vars),
        }
    }
}

impl Table {
    /// The value of every row the measured key may be on, together. A key
    /// within the resolution of a row is on it.
    fn at(&self, vars: &Vars) -> Result<Interval, NoLimit> {
        let key = vars.get(self.by).ok_or(NoLimit::Unmeasured(self.by))?;
        let none = NoLimit::NotInTable(self.by);
        let r = ryukei::tol::LINEAR_RESOLUTION;
        let mut out: Option<Interval> = None;
        let mut take = |l: Option<&Limit>| -> Result<(), NoLimit> {
            let x = l.ok_or(none)?.at(vars)?;
            out = Some(out.map_or(x, |o| o.hull(x)));
            Ok(())
        };
        match self.between {
            Between::CannotSay => {
                // The whole key on one row, or past the last where a value
                // stands for that.
                if let Some((_, l)) = self
                    .rows
                    .iter()
                    .find(|(k, _)| key.lo() >= k - r && key.hi() <= k + r)
                {
                    take(l.as_ref())?;
                } else if self.rows.last().is_none_or(|(k, _)| key.lo() > k + r) {
                    take(self.above.as_deref())?;
                }
            }
            Between::NextUp => {
                // Row `i` holds the keys past the row before it, up to its
                // own.
                let mut from = f64::NEG_INFINITY;
                for (k, l) in &self.rows {
                    if key.hi() > from && key.lo() <= k + r {
                        take(l.as_ref())?;
                    }
                    from = k + r;
                }
                if key.hi() > from {
                    take(self.above.as_deref())?;
                }
            }
        }
        out.ok_or(none)
    }
}
