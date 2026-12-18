//! Nuxt 2's server-rendered state (`window.__NUXT__`), read as data
//! (ryucad 46.E): JLCMC's series pages hold their model numbers and
//! prices there, as a function's body and the values it is called with.
//! Nothing is run. It reads:
//! - object and array literals, strings, numbers;
//! - `true`, `false`, `null`, `void 0`, `!0`, `!1` and `Array(n)`;
//! - the function's parameters, and assignments into them (`bb[0]={…}`,
//!   `a.b=…`), made in order.
//!
//! Anything else is refused, naming where, so a page whose shape changes
//! fails loudly.

use serde_json::{Map, Value};
use std::collections::HashMap;

/// The most values a page's state may expand to.
pub const MAX_NODES: usize = 4_000_000;
/// The deepest nesting read.
pub const MAX_DEPTH: usize = 200;
/// The most bytes a page's state may expand to, as compact JSON (about).
/// A value the state shares (a parameter named many times) is counted
/// each time it is named, since reading clones it each time; the size is
/// reckoned before anything is built, so a page that would blow past it
/// costs nothing.
pub const MAX_BYTES: u64 = 256 << 20;

const START: &str = "window.__NUXT__=";

enum Expr {
    Lit(Value),
    Nulls(usize),
    Ref(String),
    Arr(Vec<Expr>),
    Obj(Vec<(String, Expr)>),
}

enum Step {
    Index(usize),
    Key(String),
}

struct Parser<'a> {
    s: &'a [u8],
    at: usize,
}

impl Parser<'_> {
    fn fail<T>(&self, what: &str) -> Result<T, String> {
        let start = self.at.min(self.s.len());
        let end = (start + 24).min(self.s.len());
        let near = String::from_utf8_lossy(&self.s[start..end]);
        Err(format!("{what} at byte {} (near {near:?})", self.at))
    }

    fn space(&mut self) {
        while self.at < self.s.len() && self.s[self.at].is_ascii_whitespace() {
            self.at += 1;
        }
    }

    fn peek(&mut self) -> Option<u8> {
        self.space();
        self.s.get(self.at).copied()
    }

    fn eat(&mut self, text: &str) -> Result<(), String> {
        self.space();
        if self.s[self.at..].starts_with(text.as_bytes()) {
            self.at += text.len();
            Ok(())
        } else {
            self.fail(&format!("expected {text:?}"))
        }
    }

    fn ident(&mut self) -> Result<String, String> {
        self.space();
        let start = self.at;
        while self.at < self.s.len() {
            let c = self.s[self.at];
            let ok = c == b'_'
                || c == b'$'
                || c.is_ascii_alphabetic()
                || (self.at > start && c.is_ascii_digit());
            if !ok {
                break;
            }
            self.at += 1;
        }
        if self.at == start {
            return self.fail("expected a name");
        }
        Ok(String::from_utf8_lossy(&self.s[start..self.at]).into_owned())
    }

    fn index(&mut self) -> Result<usize, String> {
        self.space();
        let start = self.at;
        while self.at < self.s.len() && self.s[self.at].is_ascii_digit() {
            self.at += 1;
        }
        match std::str::from_utf8(&self.s[start..self.at])
            .ok()
            .and_then(|t| t.parse().ok())
        {
            Some(n) => Ok(n),
            None => self.fail("expected an index"),
        }
    }

    fn string(&mut self) -> Result<String, String> {
        let quote = self.s[self.at];
        self.at += 1;
        let mut out: Vec<u16> = Vec::new();
        loop {
            let Some(&c) = self.s.get(self.at) else {
                return self.fail("an unterminated string");
            };
            self.at += 1;
            if c == quote {
                return match String::from_utf16(&out) {
                    Ok(s) => Ok(s),
                    Err(_) => self.fail("a bad string"),
                };
            }
            if c != b'\\' {
                // A UTF-8 sequence, copied whole.
                let start = self.at - 1;
                let len = match c {
                    0x00..=0x7f => 1,
                    0xc0..=0xdf => 2,
                    0xe0..=0xef => 3,
                    _ => 4,
                };
                let end = (start + len).min(self.s.len());
                let Ok(t) = std::str::from_utf8(&self.s[start..end]) else {
                    return self.fail("bad UTF-8");
                };
                out.extend(t.encode_utf16());
                self.at = end;
                continue;
            }
            let Some(&e) = self.s.get(self.at) else {
                return self.fail("an unterminated escape");
            };
            self.at += 1;
            let hex = |p: &Parser, n: usize| {
                p.s.get(p.at..p.at + n)
                    .and_then(|h| std::str::from_utf8(h).ok())
                    .and_then(|h| u16::from_str_radix(h, 16).ok())
            };
            match e {
                b'n' => out.push(10),
                b't' => out.push(9),
                b'r' => out.push(13),
                b'b' => out.push(8),
                b'f' => out.push(12),
                b'v' => out.push(11),
                b'0' => out.push(0),
                b'u' => {
                    let Some(n) = hex(self, 4) else {
                        return self.fail("a bad \\u escape");
                    };
                    out.push(n);
                    self.at += 4;
                }
                b'x' => {
                    let Some(n) = hex(self, 2) else {
                        return self.fail("a bad \\x escape");
                    };
                    out.push(n);
                    self.at += 2;
                }
                c if c.is_ascii() => out.push(u16::from(c)),
                _ => return self.fail("a bad escape"),
            }
        }
    }

    fn number(&mut self) -> Result<Value, String> {
        let start = self.at;
        if self.s[self.at] == b'-' {
            self.at += 1;
        }
        while self.at < self.s.len()
            && matches!(
                self.s[self.at],
                b'0'..=b'9' | b'.' | b'e' | b'E' | b'+' | b'-'
            )
        {
            // A sign only right after an exponent's e.
            if matches!(self.s[self.at], b'+' | b'-') && !matches!(self.s[self.at - 1], b'e' | b'E')
            {
                break;
            }
            self.at += 1;
        }
        let text = String::from_utf8_lossy(&self.s[start..self.at]).into_owned();
        // JavaScript writes .5 and -.5; JSON wants a 0 before the point.
        let json = match text.strip_prefix('-') {
            Some(t) if t.starts_with('.') => format!("-0{t}"),
            _ if text.starts_with('.') => format!("0{text}"),
            _ => text.clone(),
        };
        match json.parse::<serde_json::Number>() {
            Ok(n) => Ok(Value::Number(n)),
            Err(_) => self.fail(&format!("a bad number {text:?}")),
        }
    }

    fn expr(&mut self, depth: usize) -> Result<Expr, String> {
        if depth > MAX_DEPTH {
            return self.fail("nesting too deep");
        }
        match self.peek() {
            Some(b'"' | b'\'') => Ok(Expr::Lit(Value::String(self.string()?))),
            Some(b'{') => {
                self.at += 1;
                let mut fields = Vec::new();
                if self.peek() == Some(b'}') {
                    self.at += 1;
                    return Ok(Expr::Obj(fields));
                }
                loop {
                    let key = match self.peek() {
                        Some(b'"' | b'\'') => self.string()?,
                        Some(c) if c.is_ascii_digit() => self.index()?.to_string(),
                        _ => self.ident()?,
                    };
                    self.eat(":")?;
                    fields.push((key, self.expr(depth + 1)?));
                    match self.peek() {
                        Some(b',') => self.at += 1,
                        Some(b'}') => {
                            self.at += 1;
                            return Ok(Expr::Obj(fields));
                        }
                        _ => return self.fail("expected , or }"),
                    }
                }
            }
            Some(b'[') => {
                self.at += 1;
                let mut items = Vec::new();
                if self.peek() == Some(b']') {
                    self.at += 1;
                    return Ok(Expr::Arr(items));
                }
                loop {
                    items.push(self.expr(depth + 1)?);
                    match self.peek() {
                        Some(b',') => self.at += 1,
                        Some(b']') => {
                            self.at += 1;
                            return Ok(Expr::Arr(items));
                        }
                        _ => return self.fail("expected , or ]"),
                    }
                }
            }
            Some(b'!') => {
                self.at += 1;
                match self.peek() {
                    Some(b'0') => {
                        self.at += 1;
                        Ok(Expr::Lit(Value::Bool(true)))
                    }
                    Some(b'1') => {
                        self.at += 1;
                        Ok(Expr::Lit(Value::Bool(false)))
                    }
                    _ => self.fail("expected !0 or !1"),
                }
            }
            Some(c) if c == b'-' || c == b'.' || c.is_ascii_digit() => {
                Ok(Expr::Lit(self.number()?))
            }
            Some(_) => {
                let name = self.ident()?;
                match name.as_str() {
                    "true" => Ok(Expr::Lit(Value::Bool(true))),
                    "false" => Ok(Expr::Lit(Value::Bool(false))),
                    "null" => Ok(Expr::Lit(Value::Null)),
                    "void" => {
                        self.eat("0")?;
                        Ok(Expr::Lit(Value::Null))
                    }
                    "Array" => {
                        self.eat("(")?;
                        let n = self.index()?;
                        self.eat(")")?;
                        if n > MAX_NODES {
                            return self.fail("an array too long");
                        }
                        Ok(Expr::Nulls(n))
                    }
                    "new" | "function" | "this" => self.fail(&format!("{name} isn't data")),
                    _ => match self.peek() {
                        Some(b'(') => self.fail(&format!("a call of {name}")),
                        _ => Ok(Expr::Ref(name)),
                    },
                }
            }
            None => self.fail("the page ended"),
        }
    }
}

/// A value as the page builds it: shared where the page shares it.
enum Node {
    Lit(Value),
    Arr(Vec<usize>),
    Obj(Vec<(String, usize)>),
}

struct Arena {
    nodes: Vec<Node>,
    env: HashMap<String, usize>,
}

impl Arena {
    fn add(&mut self, n: Node) -> Result<usize, String> {
        if self.nodes.len() >= MAX_NODES {
            return Err("the state is too large".into());
        }
        self.nodes.push(n);
        Ok(self.nodes.len() - 1)
    }

    fn eval(&mut self, e: &Expr) -> Result<usize, String> {
        match e {
            Expr::Lit(v) => self.add(Node::Lit(v.clone())),
            Expr::Nulls(n) => {
                let mut items = Vec::with_capacity(*n);
                for _ in 0..*n {
                    items.push(self.add(Node::Lit(Value::Null))?);
                }
                self.add(Node::Arr(items))
            }
            Expr::Ref(name) => self
                .env
                .get(name)
                .copied()
                .ok_or_else(|| format!("{name} names no value")),
            Expr::Arr(items) => {
                let items = items
                    .iter()
                    .map(|x| self.eval(x))
                    .collect::<Result<_, _>>()?;
                self.add(Node::Arr(items))
            }
            Expr::Obj(fields) => {
                let fields = fields
                    .iter()
                    .map(|(k, x)| Ok((k.clone(), self.eval(x)?)))
                    .collect::<Result<_, String>>()?;
                self.add(Node::Obj(fields))
            }
        }
    }

    fn assign(&mut self, name: &str, path: &[Step], value: usize) -> Result<(), String> {
        let mut at = *self
            .env
            .get(name)
            .ok_or_else(|| format!("{name} names no value"))?;
        let (last, walk) = path.split_last().ok_or("an assignment to a name")?;
        for s in walk {
            at = self.child(at, s)?;
        }
        match (&mut self.nodes[at], last) {
            (Node::Arr(items), Step::Index(i)) => {
                if *i >= items.len() {
                    return Err(format!("{name}[{i}] is past its array"));
                }
                items[*i] = value;
            }
            (Node::Obj(fields), Step::Key(k)) => match fields.iter_mut().find(|(f, _)| f == k) {
                Some(f) => f.1 = value,
                None => fields.push((k.clone(), value)),
            },
            _ => return Err(format!("an assignment into {name} that isn't there")),
        }
        Ok(())
    }

    fn child(&self, at: usize, s: &Step) -> Result<usize, String> {
        match (&self.nodes[at], s) {
            (Node::Arr(items), Step::Index(i)) => items.get(*i).copied(),
            (Node::Obj(fields), Step::Key(k)) => fields.iter().find(|(f, _)| f == k).map(|f| f.1),
            _ => None,
        }
        .ok_or_else(|| "an assignment through a value that isn't there".to_owned())
    }

    /// The bytes node `at` expands to, as compact JSON (about), each
    /// node's reckoned once.
    fn size(&self, at: usize, depth: usize, memo: &mut [Option<u64>]) -> Result<u64, String> {
        if depth > MAX_DEPTH {
            return Err("the state nests too deep (or refers to itself)".into());
        }
        if let Some(n) = memo[at] {
            return Ok(n);
        }
        let n = match &self.nodes[at] {
            Node::Lit(Value::String(t)) => t.len() as u64 + 2,
            Node::Lit(_) => 8,
            Node::Arr(items) => {
                let mut n = 2 + items.len() as u64;
                for i in items {
                    n = n.saturating_add(self.size(*i, depth + 1, memo)?);
                }
                n
            }
            Node::Obj(fields) => {
                let mut n = 2u64;
                for (k, i) in fields {
                    n = n
                        .saturating_add(k.len() as u64 + 4)
                        .saturating_add(self.size(*i, depth + 1, memo)?);
                }
                n
            }
        };
        memo[at] = Some(n);
        Ok(n)
    }

    /// Node `at` as JSON, once its size is within `max_bytes`.
    fn built(&self, at: usize, max_bytes: u64) -> Result<Value, String> {
        let mut memo = vec![None; self.nodes.len()];
        let n = self.size(at, 0, &mut memo)?;
        if n > max_bytes {
            return Err(format!(
                "the state is too large: it expands to about {n} bytes, past {max_bytes}"
            ));
        }
        let mut budget = MAX_NODES;
        self.value(at, 0, &mut budget)
    }

    fn value(&self, at: usize, depth: usize, budget: &mut usize) -> Result<Value, String> {
        if depth > MAX_DEPTH {
            return Err("the state nests too deep (or refers to itself)".into());
        }
        if *budget == 0 {
            return Err("the state is too large".into());
        }
        *budget -= 1;
        Ok(match &self.nodes[at] {
            Node::Lit(v) => v.clone(),
            Node::Arr(items) => Value::Array(
                items
                    .iter()
                    .map(|i| self.value(*i, depth + 1, budget))
                    .collect::<Result<_, _>>()?,
            ),
            Node::Obj(fields) => {
                let mut m = Map::new();
                for (k, i) in fields {
                    m.insert(k.clone(), self.value(*i, depth + 1, budget)?);
                }
                Value::Object(m)
            }
        })
    }
}

/// The page's `window.__NUXT__` as JSON; why not, when it isn't one this
/// reads.
pub fn read(html: &str) -> Result<Value, String> {
    read_within(html, MAX_BYTES)
}

fn read_within(html: &str, max_bytes: u64) -> Result<Value, String> {
    let at = html
        .find(START)
        .ok_or("the page holds no window.__NUXT__")?
        + START.len();
    let mut p = Parser {
        s: html.as_bytes(),
        at,
    };
    let mut arena = Arena {
        nodes: Vec::new(),
        env: HashMap::new(),
    };
    if p.peek() == Some(b'{') {
        let e = p.expr(0)?;
        let root = arena.eval(&e)?;
        return arena.built(root, max_bytes);
    }
    p.eat("(")?;
    p.eat("function")?;
    p.eat("(")?;
    let mut params = Vec::new();
    while p.peek() != Some(b')') {
        params.push(p.ident()?);
        if p.peek() == Some(b',') {
            p.at += 1;
        }
    }
    p.eat(")")?;
    p.eat("{")?;
    let mut steps: Vec<(String, Vec<Step>, Expr)> = Vec::new();
    let ret = loop {
        let name = p.ident()?;
        if name == "return" {
            break p.expr(0)?;
        }
        let mut path = Vec::new();
        loop {
            match p.peek() {
                Some(b'[') => {
                    p.at += 1;
                    let i = p.index()?;
                    p.eat("]")?;
                    path.push(Step::Index(i));
                }
                Some(b'.') => {
                    p.at += 1;
                    path.push(Step::Key(p.ident()?));
                }
                _ => break,
            }
        }
        if path.is_empty() {
            return p.fail("expected an assignment into a parameter");
        }
        p.eat("=")?;
        let e = p.expr(0)?;
        p.eat(";")?;
        steps.push((name, path, e));
    };
    if p.peek() == Some(b';') {
        p.at += 1;
    }
    p.eat("}")?;
    p.eat("(")?;
    let mut args = Vec::new();
    while p.peek() != Some(b')') {
        args.push(p.expr(0)?);
        if p.peek() == Some(b',') {
            p.at += 1;
        }
    }
    p.eat(")")?;
    p.eat(")")?;
    for (i, name) in params.iter().enumerate() {
        let n = match args.get(i) {
            Some(a) => arena.eval(a)?,
            None => arena.add(Node::Lit(Value::Null))?,
        };
        arena.env.insert(name.clone(), n);
    }
    for (name, path, e) in &steps {
        let v = arena.eval(e)?;
        arena.assign(name, path, v)?;
    }
    let root = arena.eval(&ret)?;
    arena.built(root, max_bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_called_function_is_read_as_its_value() {
        let html = r#"<script>window.__NUXT__=(function(a,b,c,d){c[0]={n:"x\u002Fy",p:.31};c[1]=b;return {data:[{},{list:c,t:d,u:a,e:void 0,f:!0,g:-.5,h:'q',i:{},"k k":1e3}]}}(null,"s",Array(2),1597));</script>"#;
        assert_eq!(
            read(html).unwrap(),
            json!({"data": [{}, {"list": [{"n": "x/y", "p": 0.31}, "s"], "t": 1597, "u": null,
                                   "e": null, "f": true, "g": -0.5, "h": "q", "i": {},
                                   "k k": 1000.0}]})
        );
        // A bare object, and text outside ASCII.
        assert_eq!(
            read("window.__NUXT__={a:\"规格\"};").unwrap(),
            json!({"a": "规格"})
        );
        // An assignment through a key, and a parameter given no argument.
        assert_eq!(
            read("window.__NUXT__=(function(a,b,z){a.x=[b];return {a:a,z:z}}({},2));").unwrap(),
            json!({"a": {"x": [2]}, "z": null})
        );
    }

    #[test]
    fn anything_else_is_refused_naming_where() {
        for bad in [
            "<script>window.__NUXT__=(function(a){return {x:a()}}(1));</script>",
            "<script>window.__NUXT__=(function(a){return {x:b}}(1));</script>",
            "<script>window.__NUXT__=(function(a){a[3]=1;return a}(Array(2)));</script>",
            "<script>window.__NUXT__=(function(a){return {x:\"open}}(1));</script>",
            "<script>window.__NUXT__=(function(a){return {x:new Date(1)}}(1));</script>",
            "<script>window.__NUXT__=(function(a){x=1;return a}(1));</script>",
            "<html>nothing</html>",
        ] {
            let e = read(bad).unwrap_err();
            assert!(!e.is_empty(), "{bad}");
        }
        assert!(
            read("window.__NUXT__=(function(a){return {x:b}}(1));")
                .unwrap_err()
                .contains("b names no value")
        );
    }

    #[test]
    fn a_state_that_refers_to_itself_is_refused() {
        let html = "window.__NUXT__=(function(a){a[0]=a;return a}(Array(1)));";
        assert!(read(html).unwrap_err().contains("deep"));
    }

    #[test]
    fn a_state_that_shares_its_values_past_the_byte_budget_is_refused() {
        // A 2 KB string doubled through 30 levels: under 4 KB of page, a
        // couple of terabytes expanded, and far under the node budget.
        let mut html = String::from("window.__NUXT__=(function(a");
        for i in 0..30 {
            html.push_str(&format!(",b{i}"));
        }
        html.push_str("){");
        for i in 0..30 {
            let below = if i == 0 {
                "a".to_owned()
            } else {
                format!("b{}", i - 1)
            };
            html.push_str(&format!("b{i}[0]={below};b{i}[1]={below};"));
        }
        html.push_str("return {x:b29}}(\"");
        html.push_str(&"x".repeat(2048));
        html.push('"');
        for _ in 0..30 {
            html.push_str(",Array(2)");
        }
        html.push_str("));");
        assert!(html.len() < 4096);
        let e = read(&html).unwrap_err();
        assert!(e.contains("too large") && e.contains("bytes"), "{e}");
        // A string shared a hundred times counts a hundred times.
        let html = format!(
            "window.__NUXT__=(function(a){{return [{}]}}(\"{}\"));",
            vec!["a"; 100].join(","),
            "y".repeat(1000)
        );
        let e = read_within(&html, 50_000).unwrap_err();
        assert!(e.contains("too large"), "{e}");
        assert_eq!(
            read_within(&html, 200_000)
                .unwrap()
                .as_array()
                .unwrap()
                .len(),
            100
        );
    }

    #[test]
    fn the_committed_pages_read() {
        for (name, html) in [
            ("edla", include_str!("../../tests/data/jlcmc/edla.html")),
            ("hgyg", include_str!("../../tests/data/jlcmc/hgyg.html")),
            ("tpaa", include_str!("../../tests/data/jlcmc/tpaa.html")),
            (
                "not-found",
                include_str!("../../tests/data/jlcmc/not-found.html"),
            ),
        ] {
            let v = read(html).unwrap_or_else(|e| panic!("{name}: {e}"));
            assert!(v["data"].is_array(), "{name}");
        }
    }
}
