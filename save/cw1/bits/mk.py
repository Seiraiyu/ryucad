import re
s=open('/tmp/scr-2353/save/j2/zz_j2aim.rs').read()
for f in ['ln','exp','sin_cos','hypot','cos','sin']: s=re.sub(r'\.%s\('%f,'.x%s('%f,s)
s=s.replace('fn vol(b: &Body)','''// Every function that a platform may round its own way: ryukei's own, the same bits everywhere; OLDMATH=1 takes the system's, as before.
fn old() -> bool { static O: std::sync::OnceLock<bool> = std::sync::OnceLock::new(); *O.get_or_init(|| std::env::var("OLDMATH").is_ok()) }
use ryukei::math as rm;
trait Mx { fn xln(self) -> f64; fn xexp(self) -> f64; fn xsin(self) -> f64; fn xcos(self) -> f64; fn xsin_cos(self) -> (f64, f64); fn xhypot(self, y: f64) -> f64; }
impl Mx for f64 {
    fn xln(self) -> f64 { if old() { self.ln() } else { rm::ln(self) } } fn xexp(self) -> f64 { if old() { self.exp() } else { rm::exp(self) } }
    fn xsin(self) -> f64 { if old() { self.sin() } else { rm::sin(self) } } fn xcos(self) -> f64 { if old() { self.cos() } else { rm::cos(self) } }
    fn xsin_cos(self) -> (f64, f64) { if old() { self.sin_cos() } else { rm::sin_cos(self) } } fn xhypot(self, y: f64) -> f64 { if old() { self.hypot(y) } else { rm::hypot(self, y) } }
}
// The bits of every number handed to the kernel, printed (DUMP=1) or taken from a file of such lines instead (FEED=<file>).
thread_local! { static AT: std::cell::RefCell<(u64, usize)> = std::cell::RefCell::new((0, 0)); }
fn io(tag: &str, vals: &mut [f64]) {
    static FEED: std::sync::OnceLock<std::collections::HashMap<(u64, usize), (String, Vec<f64>)>> = std::sync::OnceLock::new();
    let feed = FEED.get_or_init(|| std::env::var("FEED").map_or(Default::default(), |f| std::fs::read_to_string(f).unwrap().lines().map(|l| { let w: Vec<&str> = l.split_whitespace().collect(); assert_eq!(w[0], "IN"); ((w[1].parse().unwrap(), w[2].parse().unwrap()), (w[3].to_string(), w[4..].iter().map(|x| f64::from_bits(u64::from_str_radix(x, 16).unwrap())).collect())) }).collect()));
    let (i, n) = AT.with(|a| { let mut a = a.borrow_mut(); a.1 += 1; (a.0, a.1 - 1) });
    if std::env::var("FEED").is_ok() { let (t, v) = &feed[&(i, n)]; assert_eq!((t.as_str(), v.len()), (tag, vals.len())); vals.copy_from_slice(v); }
    if std::env::var("DUMP").is_ok() { println!("IN {i} {n} {tag}{}", vals.iter().map(|v| format!(" {:016x}", v.to_bits())).collect::<String>()); }
}
fn fed(s: S) -> S { match s { S::Sphere(r) => { let mut v = [r]; io("sphere", &mut v); S::Sphere(v[0]) } S::Cyl(r, h) => { let mut v = [r, h]; io("cylinder", &mut v); S::Cyl(v[0], v[1]) } S::Cone(r, h) => { let mut v = [r, h]; io("cone", &mut v); S::Cone(v[0], v[1]) } S::Fru(a, b, h) => { let mut v = [a, b, h]; io("frustum", &mut v); S::Fru(v[0], v[1], v[2]) } S::Tor(a, b) => { let mut v = [a, b]; io("torus", &mut v); S::Tor(v[0], v[1]) } } }
fn vol(b: &Body)''',1)
def one(a,b):
    global s; assert s.count(a)==1,(s.count(a),a); s=s.replace(a,b)
one('_ => S::Tor(r, r * 0.3) };','_ => S::Tor(r, r * 0.3) }; AT.with(|a| *a.borrow_mut() = (i, 0)); let s = fed(s);')
one('fn frame(z: V, x: V) -> Option<([V; 3], Frame)> { let f','fn frame(z: V, x: V) -> Option<([V; 3], Frame)> { let mut v = [z[0], z[1], z[2], x[0], x[1], x[2]]; io("axes", &mut v); let (z, x) = ([v[0], v[1], v[2]], [v[3], v[4], v[5]]); let f')
one('fn boxed(k: u128, o: V, e: [V; 3], f: &Frame, w: V) -> Option<T> {','fn boxed(k: u128, o: V, e: [V; 3], f: &Frame, w: V) -> Option<T> {\n    let mut v = [o[0], o[1], o[2], w[0], w[1], w[2]]; io("box", &mut v); let (o, w) = ([v[0], v[1], v[2]], [v[3], v[4], v[5]]);')
one('if q.k(2) == 0 { let b = primitive::sphere','if q.k(2) == 0 { let mut v = [size, c[0], c[1], c[2]]; io("ball", &mut v); let (size, c) = (v[0], [v[1], v[2], v[3]]); let b = primitive::sphere')
open('zz_j2aim.rs','w').write(s)
