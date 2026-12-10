//! Expressions (ryueda 12.B): `.param` values, `{…}` element values and
//! behavioural sources, in ngspice's grammar and with its functions.
//! Parameters evaluate to numbers once (`Expr::eval`); a behavioural
//! source's expression is compiled against the circuit's unknowns
//! (`Expr::compile`) and evaluated every Newton iteration with its
//! partial derivatives by forward-mode automatic differentiation.
//!
//! Every transcendental goes through `ryu_math`, and the order of
//! evaluation is the tree's, so a value and its derivatives have the
//! same bits on every platform.

use crate::core::{GROUND, Var};
use crate::num;

/// A unary operator.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unary {
    /// `-a`.
    Neg,
    /// `!a`: 1 when `a` is 0, else 0.
    Not,
}

/// A binary operator. Comparisons and logic give 1 or 0; any value but
/// 0 is true.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Binary {
    Or,
    And,
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    Add,
    Sub,
    Mul,
    Div,
    /// The remainder with the dividend's sign (C's `fmod`, exact).
    Mod,
    /// `a^b` and `a**b`: as `pow`.
    Pow,
}

/// A function, by ngspice's name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Func {
    Abs,
    Sqrt,
    Exp,
    /// `ln` and `log`: natural (ngspice's `log` is natural).
    Ln,
    Log10,
    /// `pow(x, y)`: `x^y`, NaN for a negative `x` and a non-integer `y`.
    Pow,
    /// `pwr(x, y)`: `sign(x)·|x|^y`.
    Pwr,
    Min,
    Max,
    /// `limit(x, lo, hi)`: `x` held to `[lo, hi]`.
    Limit,
    /// `if(c, a, b)`: `a` when `c` isn't 0, else `b`.
    If,
    Sin,
    Cos,
    Tan,
    Asin,
    Acos,
    Atan,
    Sinh,
    Cosh,
    Tanh,
    Floor,
    Ceil,
    /// Toward zero.
    Int,
    /// Half away from zero.
    Round,
    /// -1, 0 or 1.
    Sgn,
    /// The unit step: 1 when `x > 0`, else 0.
    U,
    /// `x` when `x > 0`, else 0.
    Uramp,
    /// `table(x, x1, y1, x2, y2, …)`: piecewise linear through the
    /// points, held at the ends; the `x`s ascending (NaN otherwise).
    Table,
}

impl Func {
    /// The function a name calls, case-insensitively.
    pub fn named(name: &str) -> Option<Func> {
        Some(match name.to_ascii_lowercase().as_str() {
            "abs" => Func::Abs,
            "sqrt" => Func::Sqrt,
            "exp" => Func::Exp,
            "ln" | "log" => Func::Ln,
            "log10" => Func::Log10,
            "pow" => Func::Pow,
            "pwr" => Func::Pwr,
            "min" => Func::Min,
            "max" => Func::Max,
            "limit" => Func::Limit,
            "if" => Func::If,
            "sin" => Func::Sin,
            "cos" => Func::Cos,
            "tan" => Func::Tan,
            "asin" => Func::Asin,
            "acos" => Func::Acos,
            "atan" => Func::Atan,
            "sinh" => Func::Sinh,
            "cosh" => Func::Cosh,
            "tanh" => Func::Tanh,
            "floor" => Func::Floor,
            "ceil" => Func::Ceil,
            "int" => Func::Int,
            "round" => Func::Round,
            "sgn" => Func::Sgn,
            "u" => Func::U,
            "uramp" => Func::Uramp,
            "table" => Func::Table,
            _ => return None,
        })
    }

    /// Whether it takes `n` arguments.
    fn takes(self, n: usize) -> bool {
        match self {
            Func::Pow | Func::Pwr | Func::Min | Func::Max => n == 2,
            Func::Limit | Func::If => n == 3,
            Func::Table => n >= 3 && n % 2 == 1,
            _ => n == 1,
        }
    }
}

/// An expression as written: parameters by their lower-case names, and
/// `V()` and `I()` by the names written (lower-cased) until `rename`
/// makes them flat.
#[derive(Clone, Debug, PartialEq)]
pub enum Expr {
    Num(f64),
    /// A parameter, lower-case (`temper` is one, supplied by the caller).
    Param(String),
    /// The transient's time (0 outside one).
    Time,
    /// `V(a)`, or `V(a, b)` for `v(a) − v(b)`.
    V(String, Option<String>),
    /// `I(vname)`: the current through a source.
    I(String),
    Unary(Unary, Box<Expr>),
    Binary(Binary, Box<Expr>, Box<Expr>),
    /// `c ? a : b`.
    Cond(Box<Expr>, Box<Expr>, Box<Expr>),
    Call(Func, Vec<Expr>),
}

/// How deep an expression may nest before it is refused: every walk of
/// the tree recurses, so no text may overflow the stack.
const MAX_DEPTH: usize = 200;

/// How many binary operators an expression may have, for the same
/// reason: a left-associative chain is as deep as it is long.
const MAX_OPERATORS: usize = 1000;

/// Parses an expression. `Err` says what doesn't read.
pub fn parse(text: &str) -> Result<Expr, String> {
    let mut p = Parser {
        src: text,
        pos: 0,
        depth: 0,
        operators: 0,
    };
    let e = p.ternary()?;
    match p.peek()? {
        None => Ok(e),
        Some(Tok::Sym(")")) | Some(Tok::Sym("}")) => Err("unbalanced parentheses".into()),
        Some(t) => Err(format!("unexpected {} in {text}", t.show())),
    }
}

#[derive(Clone, Debug, PartialEq)]
enum Tok {
    Num(f64),
    Ident(String),
    Sym(&'static str),
}

impl Tok {
    fn show(&self) -> String {
        match self {
            Tok::Num(v) => format!("{v}"),
            Tok::Ident(s) => s.clone(),
            Tok::Sym(s) => format!("'{s}'"),
        }
    }
}

const SYMBOLS: [&str; 23] = [
    "**", "||", "&&", "==", "!=", "<=", ">=", "<", ">", "+", "-", "*", "/", "%", "^", "!", "?",
    ":", "(", ")", "{", "}", ",",
];

struct Parser<'a> {
    src: &'a str,
    pos: usize,
    depth: usize,
    operators: usize,
}

impl Parser<'_> {
    /// The next token and where it ends, without taking it.
    fn lex(&self) -> Result<Option<(Tok, usize)>, String> {
        let rest = &self.src[self.pos..];
        let trimmed = rest.trim_start();
        let at = self.pos + (rest.len() - trimmed.len());
        let Some(c) = trimmed.chars().next() else {
            return Ok(None);
        };
        let second = trimmed[c.len_utf8()..].chars().next();
        if c.is_ascii_digit() || (c == '.' && second.is_some_and(|d| d.is_ascii_digit())) {
            let (v, n) = num::prefix(trimmed).ok_or_else(|| format!("bad number in {trimmed}"))?;
            return Ok(Some((Tok::Num(v), at + n)));
        }
        if c.is_ascii_alphabetic() || c == '_' {
            let n = trimmed
                .find(|d: char| !(d.is_ascii_alphanumeric() || d == '_' || d == '$'))
                .unwrap_or(trimmed.len());
            return Ok(Some((Tok::Ident(trimmed[..n].to_owned()), at + n)));
        }
        for s in SYMBOLS {
            if trimmed.starts_with(s) {
                return Ok(Some((Tok::Sym(s), at + s.len())));
            }
        }
        Err(format!("unexpected '{c}'"))
    }

    fn peek(&self) -> Result<Option<Tok>, String> {
        Ok(self.lex()?.map(|(t, _)| t))
    }

    fn next(&mut self) -> Result<Option<Tok>, String> {
        Ok(self.lex()?.map(|(t, end)| {
            self.pos = end;
            t
        }))
    }

    /// Takes the symbol `s` if it is next.
    fn eat(&mut self, s: &str) -> Result<bool, String> {
        if let Some((Tok::Sym(t), end)) = self.lex()?
            && t == s
        {
            self.pos = end;
            return Ok(true);
        }
        Ok(false)
    }

    fn expect(&mut self, s: &str) -> Result<(), String> {
        if self.eat(s)? {
            return Ok(());
        }
        match self.peek()? {
            None | Some(Tok::Sym(")")) | Some(Tok::Sym("}")) if s == ")" || s == "}" => {
                Err("unbalanced parentheses".into())
            }
            None => Err(format!("'{s}' expected at the end")),
            Some(t) => Err(format!("'{s}' expected before {}", t.show())),
        }
    }

    fn enter(&mut self) -> Result<(), String> {
        self.depth += 1;
        if self.depth > MAX_DEPTH {
            return Err(format!("nested more than {MAX_DEPTH} deep"));
        }
        Ok(())
    }

    fn ternary(&mut self) -> Result<Expr, String> {
        self.enter()?;
        let c = self.or()?;
        let e = if self.eat("?")? {
            let a = self.ternary()?;
            self.expect(":")?;
            let b = self.ternary()?;
            Expr::Cond(Box::new(c), Box::new(a), Box::new(b))
        } else {
            c
        };
        self.depth -= 1;
        Ok(e)
    }

    /// One left-associative level: operands from `next`, operators from
    /// `ops`.
    fn level(
        &mut self,
        ops: &[(&str, Binary)],
        next: fn(&mut Self) -> Result<Expr, String>,
    ) -> Result<Expr, String> {
        let mut a = next(self)?;
        'more: loop {
            for (s, op) in ops {
                if self.eat(s)? {
                    self.operators += 1;
                    if self.operators > MAX_OPERATORS {
                        return Err(format!("more than {MAX_OPERATORS} operators"));
                    }
                    let b = next(self)?;
                    a = Expr::Binary(*op, Box::new(a), Box::new(b));
                    continue 'more;
                }
            }
            return Ok(a);
        }
    }

    fn or(&mut self) -> Result<Expr, String> {
        self.level(&[("||", Binary::Or)], Self::and)
    }

    fn and(&mut self) -> Result<Expr, String> {
        self.level(&[("&&", Binary::And)], Self::compare)
    }

    fn compare(&mut self) -> Result<Expr, String> {
        self.level(
            &[
                ("==", Binary::Eq),
                ("!=", Binary::Ne),
                ("<=", Binary::Le),
                (">=", Binary::Ge),
                ("<", Binary::Lt),
                (">", Binary::Gt),
            ],
            Self::sum,
        )
    }

    fn sum(&mut self) -> Result<Expr, String> {
        self.level(&[("+", Binary::Add), ("-", Binary::Sub)], Self::product)
    }

    fn product(&mut self) -> Result<Expr, String> {
        self.level(
            &[("*", Binary::Mul), ("/", Binary::Div), ("%", Binary::Mod)],
            Self::unary,
        )
    }

    /// Unary minus binds looser than `^` on its right: `-2^2` is -4.
    fn unary(&mut self) -> Result<Expr, String> {
        self.enter()?;
        let e = if self.eat("-")? {
            Expr::Unary(Unary::Neg, Box::new(self.unary()?))
        } else if self.eat("+")? {
            self.unary()?
        } else if self.eat("!")? {
            Expr::Unary(Unary::Not, Box::new(self.unary()?))
        } else {
            self.power()?
        };
        self.depth -= 1;
        Ok(e)
    }

    /// `^` and `**`, right-associative: the exponent is a unary, so
    /// `2^-1` and `2^3^2` read as written.
    fn power(&mut self) -> Result<Expr, String> {
        let base = self.primary()?;
        if self.eat("^")? || self.eat("**")? {
            let exp = self.unary()?;
            return Ok(Expr::Binary(Binary::Pow, Box::new(base), Box::new(exp)));
        }
        Ok(base)
    }

    /// The names inside `V(…)` or `I(…)`, as written up to `)`, split at
    /// commas and lower-cased.
    fn raw_args(&mut self) -> Result<Vec<String>, String> {
        let rest = &self.src[self.pos..];
        let close = rest.find(')').ok_or("unbalanced parentheses")?;
        self.pos += close + 1;
        let names: Vec<String> = rest[..close]
            .split(',')
            .map(|s| s.trim().to_ascii_lowercase())
            .collect();
        if names
            .iter()
            .any(|n| n.is_empty() || n.contains(char::is_whitespace))
        {
            return Err(format!("bad name in ({})", &rest[..close]));
        }
        Ok(names)
    }

    fn primary(&mut self) -> Result<Expr, String> {
        match self.next()? {
            None => Err("an operand expected at the end".into()),
            Some(Tok::Num(v)) => Ok(Expr::Num(v)),
            Some(Tok::Sym("(")) => {
                let e = self.ternary()?;
                self.expect(")")?;
                Ok(e)
            }
            Some(Tok::Sym("{")) => {
                let e = self.ternary()?;
                self.expect("}")?;
                Ok(e)
            }
            Some(Tok::Ident(name)) => {
                let lower = name.to_ascii_lowercase();
                if !self.eat("(")? {
                    return Ok(match lower.as_str() {
                        "time" => Expr::Time,
                        "pi" => Expr::Num(std::f64::consts::PI),
                        _ => Expr::Param(lower),
                    });
                }
                match lower.as_str() {
                    "v" => {
                        let mut a = self.raw_args()?;
                        match a.len() {
                            1 => Ok(Expr::V(a.remove(0), None)),
                            2 => {
                                let b = a.pop();
                                Ok(Expr::V(a.remove(0), b))
                            }
                            _ => Err("V() takes one or two nodes".into()),
                        }
                    }
                    "i" => {
                        let mut a = self.raw_args()?;
                        if a.len() != 1 {
                            return Err("I() takes one source".into());
                        }
                        Ok(Expr::I(a.remove(0)))
                    }
                    _ => {
                        let f = Func::named(&lower)
                            .ok_or_else(|| format!("unknown function {name}"))?;
                        let mut args = Vec::new();
                        if !self.eat(")")? {
                            loop {
                                args.push(self.ternary()?);
                                if self.eat(",")? {
                                    continue;
                                }
                                self.expect(")")?;
                                break;
                            }
                        }
                        if !f.takes(args.len()) {
                            return Err(format!("{lower} doesn't take {} arguments", args.len()));
                        }
                        Ok(Expr::Call(f, args))
                    }
                }
            }
            Some(Tok::Sym(")")) | Some(Tok::Sym("}")) => Err("unbalanced parentheses".into()),
            Some(t) => Err(format!("an operand expected before {}", t.show())),
        }
    }
}

fn truth(b: bool) -> f64 {
    if b { 1.0 } else { 0.0 }
}

/// `pow(x, y)` and its partials.
fn pow(x: f64, y: f64) -> (f64, f64, f64) {
    let v = ryu_math::pow(x, y);
    let dx = if y == 0.0 {
        0.0
    } else {
        y * ryu_math::pow(x, y - 1.0)
    };
    let dy = if x > 0.0 { v * ryu_math::ln(x) } else { 0.0 };
    (v, dx, dy)
}

/// A binary operator's value and its partials in each operand.
fn binary(op: Binary, a: f64, b: f64) -> (f64, f64, f64) {
    match op {
        Binary::Or => (truth(a != 0.0 || b != 0.0), 0.0, 0.0),
        Binary::And => (truth(a != 0.0 && b != 0.0), 0.0, 0.0),
        Binary::Eq => (truth(a == b), 0.0, 0.0),
        Binary::Ne => (truth(a != b), 0.0, 0.0),
        Binary::Lt => (truth(a < b), 0.0, 0.0),
        Binary::Le => (truth(a <= b), 0.0, 0.0),
        Binary::Gt => (truth(a > b), 0.0, 0.0),
        Binary::Ge => (truth(a >= b), 0.0, 0.0),
        Binary::Add => (a + b, 1.0, 1.0),
        Binary::Sub => (a - b, 1.0, -1.0),
        Binary::Mul => (a * b, b, a),
        Binary::Div => (a / b, 1.0 / b, -a / (b * b)),
        Binary::Mod => (a % b, 1.0, -(a / b).trunc()),
        Binary::Pow => pow(a, b),
    }
}

fn unary(op: Unary, a: f64) -> (f64, f64) {
    match op {
        Unary::Neg => (-a, -1.0),
        Unary::Not => (truth(a == 0.0), 0.0),
    }
}

fn sign(x: f64) -> f64 {
    if x > 0.0 {
        1.0
    } else if x < 0.0 {
        -1.0
    } else {
        0.0
    }
}

/// `table`'s value and its partials in each argument (`a[0]` is `x`).
fn table(a: &[f64], d: &mut [f64]) -> f64 {
    let x = a[0];
    let n = (a.len() - 1) / 2;
    let xs = |i: usize| a[1 + 2 * i];
    let ys = |i: usize| a[2 + 2 * i];
    if (1..n).any(|i| xs(i) < xs(i - 1)) {
        return f64::NAN;
    }
    if x <= xs(0) {
        d[2] = 1.0;
        return ys(0);
    }
    for j in 1..n {
        if x < xs(j) {
            let (xa, xb, ya, yb) = (xs(j - 1), xs(j), ys(j - 1), ys(j));
            let w = xb - xa;
            let s = (x - xa) / w;
            d[0] = (yb - ya) / w;
            d[2 * j - 1] = (yb - ya) * (x - xb) / (w * w);
            d[2 * j] = 1.0 - s;
            d[2 * j + 1] = -(yb - ya) * (x - xa) / (w * w);
            d[2 * j + 2] = s;
            return ya + (yb - ya) * s;
        }
    }
    d[2 * n] = 1.0;
    ys(n - 1)
}

/// A function's value at `a`, with `∂f/∂a[i]` into `d[i]`. At a point
/// where `f` isn't smooth the derivative is that of the side the value
/// takes: `abs` at 0 gives 0, `min`, `max`, `limit` and `if` the chosen
/// argument's, steps and roundings 0.
fn call(f: Func, a: &[f64], d: &mut [f64]) -> f64 {
    d.iter_mut().for_each(|v| *v = 0.0);
    let x = a[0];
    match f {
        Func::Abs => {
            d[0] = sign(x);
            x.abs()
        }
        Func::Sqrt => {
            let r = ryu_math::sqrt(x);
            d[0] = 0.5 / r;
            r
        }
        Func::Exp => {
            let e = ryu_math::exp(x);
            d[0] = e;
            e
        }
        Func::Ln => {
            d[0] = 1.0 / x;
            ryu_math::ln(x)
        }
        Func::Log10 => {
            let ln10 = ryu_math::ln(10.0);
            d[0] = 1.0 / (x * ln10);
            ryu_math::ln(x) / ln10
        }
        Func::Pow => {
            let (v, dx, dy) = pow(x, a[1]);
            d[0] = dx;
            d[1] = dy;
            v
        }
        Func::Pwr => {
            let y = a[1];
            let m = ryu_math::pow(x.abs(), y);
            let v = sign(x) * m;
            d[0] = if y == 0.0 {
                0.0
            } else {
                y * ryu_math::pow(x.abs(), y - 1.0)
            };
            d[1] = if x != 0.0 {
                v * ryu_math::ln(x.abs())
            } else {
                0.0
            };
            v
        }
        Func::Min => {
            if a[1] < x {
                d[1] = 1.0;
                a[1]
            } else {
                d[0] = 1.0;
                x
            }
        }
        Func::Max => {
            if a[1] > x {
                d[1] = 1.0;
                a[1]
            } else {
                d[0] = 1.0;
                x
            }
        }
        Func::Limit => {
            if x < a[1] {
                d[1] = 1.0;
                a[1]
            } else if x > a[2] {
                d[2] = 1.0;
                a[2]
            } else {
                d[0] = 1.0;
                x
            }
        }
        Func::If => {
            if x != 0.0 {
                d[1] = 1.0;
                a[1]
            } else {
                d[2] = 1.0;
                a[2]
            }
        }
        Func::Sin => {
            let (s, c) = ryu_math::sin_cos(x);
            d[0] = c;
            s
        }
        Func::Cos => {
            let (s, c) = ryu_math::sin_cos(x);
            d[0] = -s;
            c
        }
        Func::Tan => {
            let t = ryu_math::tan(x);
            d[0] = 1.0 + t * t;
            t
        }
        Func::Asin => {
            d[0] = 1.0 / ryu_math::sqrt(1.0 - x * x);
            ryu_math::asin(x)
        }
        Func::Acos => {
            d[0] = -1.0 / ryu_math::sqrt(1.0 - x * x);
            ryu_math::acos(x)
        }
        Func::Atan => {
            d[0] = 1.0 / (1.0 + x * x);
            ryu_math::atan2(x, 1.0)
        }
        Func::Sinh => {
            let (e, ei) = (ryu_math::exp(x), ryu_math::exp(-x));
            d[0] = (e + ei) / 2.0;
            (e - ei) / 2.0
        }
        Func::Cosh => {
            let (e, ei) = (ryu_math::exp(x), ryu_math::exp(-x));
            d[0] = (e - ei) / 2.0;
            (e + ei) / 2.0
        }
        Func::Tanh => {
            // 1 − 2/(e^{2|x|} + 1), which never divides infinities.
            let t = sign(x) * (1.0 - 2.0 / (ryu_math::exp(2.0 * x.abs()) + 1.0));
            d[0] = 1.0 - t * t;
            t
        }
        Func::Floor => x.floor(),
        Func::Ceil => x.ceil(),
        Func::Int => x.trunc(),
        Func::Round => x.round(),
        Func::Sgn => sign(x),
        Func::U => truth(x > 0.0),
        Func::Uramp => {
            if x > 0.0 {
                d[0] = 1.0;
                x
            } else {
                0.0
            }
        }
        Func::Table => table(a, d),
    }
}

impl Expr {
    /// The value with every parameter from `lookup`. `V()`, `I()`,
    /// `time` and an unknown parameter are errors. Every argument is
    /// evaluated, the branch not taken too, so an error anywhere is one.
    pub fn eval(&self, lookup: &dyn Fn(&str) -> Option<f64>) -> Result<f64, String> {
        Ok(match self {
            Expr::Num(v) => *v,
            Expr::Param(p) => lookup(p).ok_or_else(|| format!("no parameter {p}"))?,
            Expr::Time => return Err("time in a parameter's value".into()),
            Expr::V(a, b) => {
                return Err(match b {
                    Some(b) => format!("V({a},{b}) in a parameter's value"),
                    None => format!("V({a}) in a parameter's value"),
                });
            }
            Expr::I(s) => return Err(format!("I({s}) in a parameter's value")),
            Expr::Unary(op, a) => unary(*op, a.eval(lookup)?).0,
            Expr::Binary(op, a, b) => binary(*op, a.eval(lookup)?, b.eval(lookup)?).0,
            Expr::Cond(c, a, b) => {
                let (c, a, b) = (c.eval(lookup)?, a.eval(lookup)?, b.eval(lookup)?);
                if c != 0.0 { a } else { b }
            }
            Expr::Call(f, args) => {
                let a = args
                    .iter()
                    .map(|e| e.eval(lookup))
                    .collect::<Result<Vec<f64>, String>>()?;
                let mut d = vec![0.0; a.len()];
                call(*f, &a, &mut d)
            }
        })
    }

    /// Every leaf, in the tree's order.
    fn leaves<'a>(&'a self, out: &mut Vec<&'a Expr>) {
        match self {
            Expr::Unary(_, a) => a.leaves(out),
            Expr::Binary(_, a, b) => {
                a.leaves(out);
                b.leaves(out);
            }
            Expr::Cond(c, a, b) => {
                c.leaves(out);
                a.leaves(out);
                b.leaves(out);
            }
            Expr::Call(_, args) => args.iter().for_each(|e| e.leaves(out)),
            leaf => out.push(leaf),
        }
    }

    fn distinct(&self, pick: fn(&Expr) -> Vec<&String>) -> Vec<String> {
        let mut leaves = Vec::new();
        self.leaves(&mut leaves);
        let mut out: Vec<String> = Vec::new();
        for name in leaves.into_iter().flat_map(pick) {
            if !out.contains(name) {
                out.push(name.clone());
            }
        }
        out
    }

    /// The parameters it reads, each once, in the order written.
    pub fn params(&self) -> Vec<String> {
        self.distinct(|e| match e {
            Expr::Param(p) => vec![p],
            _ => vec![],
        })
    }

    /// The nodes its `V()`s read, each once, in the order written.
    pub fn nodes(&self) -> Vec<String> {
        self.distinct(|e| match e {
            Expr::V(a, b) => std::iter::once(a).chain(b.as_ref()).collect(),
            _ => vec![],
        })
    }

    /// The sources its `I()`s read, each once, in the order written.
    pub fn sources(&self) -> Vec<String> {
        self.distinct(|e| match e {
            Expr::I(s) => vec![s],
            _ => vec![],
        })
    }
}

impl Expr {
    /// Rebuilds the tree, each leaf through `leaf` (which returns `None`
    /// to keep it).
    fn map(&self, leaf: &dyn Fn(&Expr) -> Option<Expr>) -> Expr {
        if let Some(e) = leaf(self) {
            return e;
        }
        match self {
            Expr::Unary(op, a) => Expr::Unary(*op, Box::new(a.map(leaf))),
            Expr::Binary(op, a, b) => {
                Expr::Binary(*op, Box::new(a.map(leaf)), Box::new(b.map(leaf)))
            }
            Expr::Cond(c, a, b) => Expr::Cond(
                Box::new(c.map(leaf)),
                Box::new(a.map(leaf)),
                Box::new(b.map(leaf)),
            ),
            Expr::Call(f, args) => Expr::Call(*f, args.iter().map(|e| e.map(leaf)).collect()),
            leafy => leafy.clone(),
        }
    }

    /// The parameters `lookup` knows replaced by their values; the rest
    /// kept. Nothing else is folded, so evaluation does the same
    /// operations in the same order.
    pub fn substitute(&self, lookup: &dyn Fn(&str) -> Option<f64>) -> Expr {
        self.map(&|e| match e {
            Expr::Param(p) => lookup(p).map(Expr::Num),
            _ => None,
        })
    }

    /// The names inside `V()` through `node` and inside `I()` through
    /// `source`.
    pub fn rename(&self, node: &dyn Fn(&str) -> String, source: &dyn Fn(&str) -> String) -> Expr {
        self.map(&|e| match e {
            Expr::V(a, b) => Some(Expr::V(node(a), b.as_deref().map(node))),
            Expr::I(s) => Some(Expr::I(source(s))),
            _ => None,
        })
    }

    /// Compiled against the unknowns: `V()` names through `node`, `I()`
    /// names through `branch`. An unknown name or a parameter left is an
    /// error.
    pub fn compile(
        &self,
        node: &dyn Fn(&str) -> Option<Var>,
        branch: &dyn Fn(&str) -> Option<Var>,
    ) -> Result<Compiled, String> {
        // The unknowns first, so `deps` is ascending before any step
        // refers to it.
        let mut vars = Vec::new();
        let mut leaves = Vec::new();
        self.leaves(&mut leaves);
        for leaf in leaves {
            match leaf {
                Expr::V(a, b) => {
                    for n in std::iter::once(a).chain(b.as_ref()) {
                        vars.push(node(n).ok_or_else(|| format!("no node {n}"))?);
                    }
                }
                Expr::I(s) => vars.push(branch(s).ok_or_else(|| format!("no source {s}"))?),
                Expr::Param(p) => return Err(format!("no parameter {p}")),
                _ => {}
            }
        }
        vars.retain(|v| *v != GROUND);
        vars.sort_unstable();
        vars.dedup();
        let mut c = Compiled {
            deps: vars,
            steps: Vec::new(),
        };
        c.emit(self, node, branch);
        Ok(c)
    }
}

/// One step of a compiled expression: its operands are earlier steps.
#[derive(Clone, Debug, PartialEq)]
enum Step {
    Const(f64),
    /// The unknown `deps[i]`.
    Dep(usize),
    Time,
    Unary(Unary, usize),
    Binary(Binary, usize, usize),
    Cond(usize, usize, usize),
    Call(Func, Vec<usize>),
}

/// An expression compiled against the unknowns: a tape of steps in the
/// tree's order, evaluated with forward-mode derivatives.
#[derive(Clone, Debug, PartialEq)]
pub struct Compiled {
    deps: Vec<Var>,
    steps: Vec<Step>,
}

impl Compiled {
    /// The distinct unknowns it reads, ascending, ground never.
    pub fn deps(&self) -> &[Var] {
        &self.deps
    }

    fn push(&mut self, s: Step) -> usize {
        self.steps.push(s);
        self.steps.len() - 1
    }

    fn var(&mut self, v: Var) -> usize {
        match self.deps.binary_search(&v) {
            Ok(i) => self.push(Step::Dep(i)),
            Err(_) => self.push(Step::Const(0.0)),
        }
    }

    /// Appends `e`'s steps, the names already known to resolve.
    fn emit(
        &mut self,
        e: &Expr,
        node: &dyn Fn(&str) -> Option<Var>,
        branch: &dyn Fn(&str) -> Option<Var>,
    ) -> usize {
        match e {
            Expr::Num(v) => self.push(Step::Const(*v)),
            Expr::Param(_) => unreachable!("compile refuses parameters"),
            Expr::Time => self.push(Step::Time),
            Expr::V(a, b) => {
                let va = self.var(node(a).unwrap_or(GROUND));
                match b {
                    None => va,
                    Some(b) => {
                        let vb = self.var(node(b).unwrap_or(GROUND));
                        self.push(Step::Binary(Binary::Sub, va, vb))
                    }
                }
            }
            Expr::I(s) => self.var(branch(s).unwrap_or(GROUND)),
            Expr::Unary(op, a) => {
                let a = self.emit(a, node, branch);
                self.push(Step::Unary(*op, a))
            }
            Expr::Binary(op, a, b) => {
                let a = self.emit(a, node, branch);
                let b = self.emit(b, node, branch);
                self.push(Step::Binary(*op, a, b))
            }
            Expr::Cond(c, a, b) => {
                let c = self.emit(c, node, branch);
                let a = self.emit(a, node, branch);
                let b = self.emit(b, node, branch);
                self.push(Step::Cond(c, a, b))
            }
            Expr::Call(f, args) => {
                let args = args.iter().map(|a| self.emit(a, node, branch)).collect();
                self.push(Step::Call(*f, args))
            }
        }
    }

    /// The value at the iterate `x` (by `Var`) and `time`, with
    /// `∂/∂x[deps[i]]` into `grad[i]` (`grad` as long as `deps`). Each
    /// step's gradient is its partials times its operands' gradients,
    /// summed in operand order; a zero operand gradient adds nothing, so
    /// an infinite partial of a constant operand never makes a NaN.
    pub fn eval(&self, x: &[f64], time: f64, grad: &mut [f64]) -> f64 {
        let k = self.deps.len();
        assert_eq!(grad.len(), k, "grad must be as long as deps");
        let n = self.steps.len();
        let mut val = vec![0.0; n];
        let mut der = vec![0.0; n * k];
        let mut partial = Vec::new();
        for (i, step) in self.steps.iter().enumerate() {
            let (head, row) = der.split_at_mut(i * k);
            let row = &mut row[..k];
            // `row += p · der[j]`, skipping zero entries.
            let chain = |row: &mut [f64], p: f64, j: usize| {
                for (r, &t) in row.iter_mut().zip(&head[j * k..j * k + k]) {
                    if t != 0.0 {
                        *r += p * t;
                    }
                }
            };
            val[i] = match step {
                Step::Const(v) => *v,
                Step::Dep(d) => {
                    row[*d] = 1.0;
                    x[self.deps[*d]]
                }
                Step::Time => time,
                Step::Unary(op, a) => {
                    let (v, p) = unary(*op, val[*a]);
                    chain(row, p, *a);
                    v
                }
                Step::Binary(op, a, b) => {
                    let (v, pa, pb) = binary(*op, val[*a], val[*b]);
                    chain(row, pa, *a);
                    chain(row, pb, *b);
                    v
                }
                Step::Cond(c, a, b) => {
                    let j = if val[*c] != 0.0 { *a } else { *b };
                    row.copy_from_slice(&head[j * k..j * k + k]);
                    val[j]
                }
                Step::Call(f, args) => {
                    let a: Vec<f64> = args.iter().map(|&j| val[j]).collect();
                    partial.clear();
                    partial.resize(a.len(), 0.0);
                    let v = call(*f, &a, &mut partial);
                    for (&j, &p) in args.iter().zip(&partial) {
                        chain(row, p, j);
                    }
                    v
                }
            };
        }
        grad.copy_from_slice(&der[(n - 1) * k..]);
        val[n - 1]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn none(_: &str) -> Option<f64> {
        None
    }

    fn ev(s: &str) -> f64 {
        parse(s).unwrap().eval(&none).unwrap()
    }

    #[test]
    fn operators_bind_as_ngspice_binds_them() {
        assert_eq!(ev("1+2*3"), 7.0);
        assert_eq!(ev("(1+2)*3"), 9.0);
        assert_eq!(ev("{1+2}*3"), 9.0);
        assert_eq!(ev("-2^2"), -4.0);
        assert_eq!(ev("2^-1"), 0.5);
        assert_eq!(ev("2^3^2"), 512.0);
        assert_eq!(ev("2**3"), 8.0);
        assert_eq!(ev("10-4-3"), 3.0);
        assert_eq!(ev("8/4/2"), 1.0);
        assert_eq!(ev("7%4"), 3.0);
        assert_eq!(ev("1<2 && 2<=2 || 0"), 1.0);
        assert_eq!(ev("1 == 2 || 3 != 3"), 0.0);
        assert_eq!(ev("!0 + !5"), 1.0);
        assert_eq!(ev("1 ? 2 : 3"), 2.0);
        assert_eq!(ev("0 ? 2 : 1 ? 4 : 5"), 4.0);
        assert_eq!(ev("1+2 > 2 ? 10 : 20"), 10.0);
        assert_eq!(ev("2k*1m"), 2e3 * 1e-3);
        assert_eq!(ev(".5meg"), 0.5e6);
        assert_eq!(ev("pi"), std::f64::consts::PI);
        assert_eq!(ev("+3 - -2"), 5.0);
    }

    #[test]
    fn parameters_are_case_insensitive() {
        let e = parse("Rload*2 + TEMPER").unwrap();
        assert_eq!(e.params(), ["rload", "temper"]);
        let v = e
            .eval(&|p| match p {
                "rload" => Some(5.0),
                "temper" => Some(27.0),
                _ => None,
            })
            .unwrap();
        assert_eq!(v, 37.0);
        assert_eq!(e.eval(&none), Err("no parameter rload".into()));
    }

    #[test]
    fn every_function_gives_its_value() {
        let close = |s: &str, v: f64| {
            let got = ev(s);
            assert!(
                (got - v).abs() <= 1e-15 * v.abs().max(1.0),
                "{s}: {got} vs {v}"
            );
        };
        // The references are libm's own or exact; 1e-15 relative is a few
        // ulps of either.
        close("abs(-3)", 3.0);
        close("sqrt(16)", 4.0);
        close("exp(1)", std::f64::consts::E);
        close("ln(exp(2))", 2.0);
        close("log(exp(2))", 2.0);
        close("log10(1000)", 3.0);
        close("pow(2, 10)", 1024.0);
        assert!(ev("pow(-8, 0.5)").is_nan());
        close("pow(-2, 3)", -8.0);
        close("pwr(-8, 1/3)", -2.0);
        close("pwr(4, 0.5)", 2.0);
        close("min(3, -1)", -1.0);
        close("max(3, -1)", 3.0);
        close("limit(5, 0, 2)", 2.0);
        close("limit(-5, 0, 2)", 0.0);
        close("limit(1.5, 0, 2)", 1.5);
        close("if(1, 7, 8)", 7.0);
        close("if(0, 7, 8)", 8.0);
        close("sin(pi/2)", 1.0);
        close("cos(0)", 1.0);
        close("tan(pi/4)", 1.0);
        close("asin(1)", std::f64::consts::FRAC_PI_2);
        close("acos(1)", 0.0);
        close("atan(1)", std::f64::consts::FRAC_PI_4);
        close("sinh(1)", 1.1752011936438014);
        close("cosh(1)", 1.5430806348152437);
        close("tanh(1)", 0.7615941559557649);
        close("tanh(1000)", 1.0);
        close("tanh(-1000)", -1.0);
        close("floor(-1.5)", -2.0);
        close("ceil(-1.5)", -1.0);
        close("int(-1.5)", -1.0);
        close("round(2.5)", 3.0);
        close("round(-2.5)", -3.0);
        close("sgn(-4) + sgn(0) + sgn(9)", 0.0);
        close("u(1) + u(0) + u(-1)", 1.0);
        close("uramp(-2) + uramp(3)", 3.0);
    }

    #[test]
    fn a_table_interpolates_and_holds_its_ends() {
        let t = |x: f64| ev(&format!("table({x}, 0, 0, 1, 10, 3, 20)"));
        assert_eq!(t(-1.0), 0.0);
        assert_eq!(t(0.5), 5.0);
        assert_eq!(t(2.0), 15.0);
        assert_eq!(t(9.0), 20.0);
        assert!(ev("table(1, 2, 0, 1, 1)").is_nan());
        assert!(parse("table(1, 2)").is_err());
    }

    #[test]
    fn errors_say_what_doesnt_read() {
        assert_eq!(parse("(1+2"), Err("unbalanced parentheses".into()));
        assert_eq!(parse("1+2)"), Err("unbalanced parentheses".into()));
        assert_eq!(parse("{1+2"), Err("unbalanced parentheses".into()));
        assert_eq!(parse("foo(1)"), Err("unknown function foo".into()));
        assert_eq!(parse("min(1)"), Err("min doesn't take 1 arguments".into()));
        assert!(parse("1 +").is_err());
        assert!(parse("1 2").is_err());
        assert!(parse("1 ? 2").is_err());
        assert!(parse("#").is_err());
        assert!(parse(&"(".repeat(1000)).is_err());
        assert!(parse(&"-".repeat(1000)).is_err());
        assert!(parse(&["1"; 2000].join("+")).is_err());
        assert!(parse(&["1"; 1000].join("+")).is_ok());
        let v = parse("V(out)*2").unwrap();
        assert_eq!(v.eval(&none), Err("V(out) in a parameter's value".into()));
        assert!(parse("time").unwrap().eval(&none).is_err());
        assert!(parse("I(v1)").unwrap().eval(&none).is_err());
    }

    #[test]
    fn substitute_rename_and_names() {
        let e = parse("a*V(In, x1.N) + I(Vs) + b").unwrap();
        assert_eq!(e.nodes(), ["in", "x1.n"]);
        assert_eq!(e.sources(), ["vs"]);
        let s = e.substitute(&|p| (p == "a").then_some(2.0));
        assert_eq!(s.params(), ["b"]);
        let r = s.rename(&|n| format!("x2.{n}"), &|v| format!("x2.{v}"));
        assert_eq!(r.nodes(), ["x2.in", "x2.x1.n"]);
        assert_eq!(r.sources(), ["x2.vs"]);
        assert_eq!(
            parse("V(a)").unwrap().substitute(&none),
            Expr::V("a".into(), None)
        );
    }

    fn compiled(s: &str) -> Compiled {
        let node = |n: &str| match n {
            "0" => Some(0),
            "a" => Some(1),
            "b" => Some(2),
            _ => None,
        };
        let branch = |n: &str| (n == "v1").then_some(3);
        parse(s).unwrap().compile(&node, &branch).unwrap()
    }

    #[test]
    fn compile_resolves_names_and_refuses_the_rest() {
        let c = compiled("V(b) * I(v1) + V(a, 0) + V(b, a)");
        assert_eq!(c.deps(), [1, 2, 3]);
        let none_var = |_: &str| None;
        let e = parse("V(q)").unwrap();
        assert_eq!(e.compile(&none_var, &none_var), Err("no node q".into()));
        let e = parse("I(vx)").unwrap();
        assert_eq!(e.compile(&none_var, &none_var), Err("no source vx".into()));
        let e = parse("k*time").unwrap();
        assert_eq!(
            e.compile(&none_var, &none_var),
            Err("no parameter k".into())
        );
        assert_eq!(compiled("V(0) + 1").deps(), [] as [Var; 0]);
    }

    /// Checks the derivatives against a central difference at `x`: a step
    /// of 1e-6 leaves a truncation error near 1e-12 times the third
    /// derivative and a rounding error near 1e-10 relative, so 1e-6
    /// relative separates a right derivative from a wrong one.
    fn check(s: &str, x: [f64; 4], time: f64) {
        let c = compiled(s);
        let k = c.deps().len();
        let mut g = vec![0.0; k];
        let v = c.eval(&x, time, &mut g);
        for (i, &dep) in c.deps().iter().enumerate() {
            let h = 1e-6 * x[dep].abs().max(1.0);
            let (mut xp, mut xm) = (x, x);
            xp[dep] += h;
            xm[dep] -= h;
            let mut scratch = vec![0.0; k];
            let fd =
                (c.eval(&xp, time, &mut scratch) - c.eval(&xm, time, &mut scratch)) / (2.0 * h);
            assert!(
                (g[i] - fd).abs() <= 1e-6 * fd.abs().max(1.0),
                "{s}: d/dx{dep} {} vs {fd} (value {v})",
                g[i]
            );
        }
    }

    #[test]
    fn derivatives_follow_the_chain_rule() {
        let x = [0.0, 0.7, -0.3, 1.9];
        for s in [
            "V(a)*V(b) + I(v1)/V(a)",
            "V(a)^3 - V(b)**2",
            "pow(V(a), I(v1))",
            "pwr(V(b), 1.5)",
            "pwr(V(b), I(v1))",
            "abs(V(b))",
            "sqrt(V(a))",
            "exp(V(a)*V(b))",
            "ln(V(a)) + log(I(v1)) + log10(V(a))",
            "min(V(a), V(b)) + max(V(a), V(b))",
            "limit(V(a), V(b), 0.5) + limit(V(a), 0, 1)",
            "if(V(a) > 0.5, V(b)^2, V(a))",
            "V(a) < 0.5 ? 1 : V(b)*V(a)",
            "sin(V(a)) * cos(V(b)) + tan(V(a))",
            "asin(V(b)) + acos(V(a)) + atan(I(v1))",
            "sinh(V(a)) + cosh(V(b)) + tanh(V(a)*2)",
            "floor(V(a)) + ceil(V(b)) + int(V(a)) + round(V(b)) + sgn(V(b)) + u(V(a))",
            "uramp(V(a)) + uramp(V(b))",
            "table(V(a), 0, V(b), 1, 2*I(v1), 3, 5)",
            "table(V(a), V(b), 1, 1, 2)",
            "V(a) % V(b) + time*V(a)",
            "-V(a) + !V(b)",
            "V(a, b) * V(b, a)",
        ] {
            check(s, x, 2.5);
        }
    }

    #[test]
    fn non_smooth_points_take_the_side_of_the_value() {
        let x = [0.0, 0.0, 2.0, 1.0];
        let grad = |s: &str| {
            let c = compiled(s);
            let mut g = vec![0.0; c.deps().len()];
            c.eval(&x, 0.0, &mut g);
            g
        };
        assert_eq!(grad("abs(V(a)) + V(b)"), [0.0, 1.0]);
        assert_eq!(grad("min(V(a), V(a)) + 0*V(b)"), [1.0, 0.0]);
        assert_eq!(grad("limit(V(b), 0, 1) + 0*V(a)"), [0.0, 0.0]);
        assert_eq!(grad("u(V(a)) + uramp(V(a)) + 0*V(b)"), [0.0, 0.0]);
        // sqrt's infinite slope at 0 never multiplies a constant's zero.
        assert_eq!(grad("sqrt(0) * V(a) + V(b)")[1], 1.0);
    }

    #[test]
    fn compiled_values_match_eval_bit_for_bit() {
        let e = parse("exp(-a/3) * sin(2*pi*a) + pwr(a, 0.3) - table(a, 0, 1, 5, 2)").unwrap();
        let direct = e.eval(&|p| (p == "a").then_some(1.7)).unwrap();
        let viaa =
            parse("exp(-V(a)/3) * sin(2*pi*V(a)) + pwr(V(a), 0.3) - table(V(a), 0, 1, 5, 2)")
                .unwrap()
                .compile(&|n| (n == "a").then_some(1), &|_| None)
                .unwrap();
        let mut g = [0.0];
        assert_eq!(
            viaa.eval(&[0.0, 1.7], 0.0, &mut g).to_bits(),
            direct.to_bits()
        );
    }
}
