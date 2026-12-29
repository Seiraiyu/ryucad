//! A thin place looked at apart from the probe (ryumfg 0.B, Task 3): the faces' surfaces, and what lies along the line. Throwaway.
//! mfg_look <file> <solid> <x y z> <x y z> <face> <face>   (mm)
#[path = "mfg/load.rs"]
#[allow(dead_code)]
mod load;
use ryukei::geom::{Point3, Surface};
fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let x = |i: usize| a[i].parse::<f64>().unwrap() * 1e-3;
    let b = load::load(&a[0]).swap_remove(a[1].parse().unwrap());
    let (p, q) = ([x(2), x(3), x(4)], [x(5), x(6), x(7)]);
    let l: Vec<String> = [-0.2, -0.02, 0.02, 0.25, 0.5, 0.75, 0.98, 1.02, 1.2].iter().map(|t| {
        let c = |i: usize| p[i] + (q[i] - p[i]) * t;
        format!("{t}:{:?}", ryukei::intersect::point_in_body(&b, Point3::new(c(0), c(1), c(2))))
    }).collect();
    println!("{}", l.join(" "));
    let faces: Vec<_> = b.faces().collect();
    for i in 8..a.len() {
        let f = b.face(faces[a[i].parse::<usize>().unwrap()]).unwrap();
        match b.surface(f.surface).unwrap() {
            Surface::Plane(s) => println!("  {} plane {s:?}", a[i]),
            Surface::Cylinder(s) => println!("  {} cylinder {s:?}", a[i]),
            s => println!("  {} {}", a[i], &format!("{s:?}").chars().take(200).collect::<String>()),
        }
    }
}
