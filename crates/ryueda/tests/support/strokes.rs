//! Strokes of an RS-274X file as segments in millimetres: format and
//! units, D01 draws, D02 moves, D03 flashes as zero-length segments, and
//! nothing else (apertures, regions and arcs are read as straight
//! moves). Enough to box text on silkscreen (plan 23.B, #1685).

#![allow(dead_code)]

pub type Seg = [f64; 4];

pub fn read(text: &str) -> Vec<Seg> {
    let mut dec = 6i32;
    let mut unit = 1.0;
    let (mut x, mut y) = (0.0, 0.0);
    let mut out = Vec::new();
    for cmd in text.split('*') {
        // `%FSLAX25Y25*%` leaves `%` and a newline before the next command.
        let c = cmd.trim_matches(|ch: char| ch == '%' || ch.is_whitespace());
        if let Some(f) = c.strip_prefix("FSLAX") {
            dec = f[1..2].parse().unwrap_or(6);
            continue;
        }
        if c.starts_with("MOIN") {
            unit = 25.4;
        }
        if c.starts_with("AD") || c.starts_with("AM") || c.starts_with("G04") {
            continue;
        }
        let d = if c.ends_with("D01") || c.ends_with("D1") {
            1
        } else if c.ends_with("D02") || c.ends_with("D2") {
            2
        } else if c.ends_with("D03") || c.ends_with("D3") {
            3
        } else {
            continue;
        };
        let num = |k: char| -> Option<f64> {
            let i = c.find(k)? + 1;
            let s: String = c[i..]
                .chars()
                .take_while(|ch| ch.is_ascii_digit() || *ch == '-')
                .collect();
            s.parse::<i64>()
                .ok()
                .map(|v| v as f64 / (0..dec).fold(1.0, |a, _| a * 10.0) * unit)
        };
        let (nx, ny) = (num('X').unwrap_or(x), num('Y').unwrap_or(y));
        match d {
            1 => out.push([x, y, nx, ny]),
            3 => out.push([nx, ny, nx, ny]),
            _ => {}
        }
        (x, y) = (nx, ny);
    }
    out
}

/// The lower left of every stroke's ends.
pub fn lower_left(segs: &[Seg]) -> [f64; 2] {
    segs.iter().fold([f64::MAX, f64::MAX], |m, s| {
        [m[0].min(s[0]).min(s[2]), m[1].min(s[1]).min(s[3])]
    })
}

/// The box `[x0, y0, x1, y1]` of the strokes lying wholly within the
/// rectangle `half` about `at` in a frame turned by `deg`, if any.
pub fn within(segs: &[Seg], at: [f64; 2], deg: f64, half: [f64; 2]) -> Option<[f64; 4]> {
    let t = deg.to_radians();
    let (s, c) = (ryu_math::sin(t), ryu_math::cos(t));
    let inside = |px: f64, py: f64| {
        let (dx, dy) = (px - at[0], py - at[1]);
        (dx * c + dy * s).abs() <= half[0] && (-dx * s + dy * c).abs() <= half[1]
    };
    let mut b: Option<[f64; 4]> = None;
    for g in segs {
        if inside(g[0], g[1]) && inside(g[2], g[3]) {
            let o = b.get_or_insert([f64::MAX, f64::MAX, f64::MIN, f64::MIN]);
            o[0] = o[0].min(g[0]).min(g[2]);
            o[1] = o[1].min(g[1]).min(g[3]);
            o[2] = o[2].max(g[0]).max(g[2]);
            o[3] = o[3].max(g[1]).max(g[3]);
        }
    }
    b
}
