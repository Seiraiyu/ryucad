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

/// How much ink lies in each of `bins` slices along a string's reading
/// axis: the strokes wholly within the rectangle `half` about `at`, in a
/// frame turned by `deg`, sampled at 16 points each (ryueda 26.B, #1814).
/// A string drawn the other way round has this profile reversed.
pub fn profile(segs: &[Seg], at: [f64; 2], deg: f64, half: [f64; 2], bins: usize) -> Vec<f64> {
    let t = deg.to_radians();
    let (s, c) = (ryu_math::sin(t), ryu_math::cos(t));
    let local = |px: f64, py: f64| {
        let (dx, dy) = (px - at[0], py - at[1]);
        (dx * c + dy * s, -dx * s + dy * c)
    };
    let mut out = vec![0.0; bins];
    for g in segs {
        let (a, b) = (local(g[0], g[1]), local(g[2], g[3]));
        let ok = |p: (f64, f64)| p.0.abs() <= half[0] && p.1.abs() <= half[1];
        if !ok(a) || !ok(b) {
            continue;
        }
        let (dx, dy) = (b.0 - a.0, b.1 - a.1);
        let len = (dx * dx + dy * dy).sqrt().max(1e-6);
        for k in 0..16 {
            let f = (f64::from(k) + 0.5) / 16.0;
            let u = a.0 + (b.0 - a.0) * f;
            let i = (((u + half[0]) / (2.0 * half[0])) * bins as f64) as usize;
            out[i.min(bins - 1)] += len / 16.0;
        }
    }
    out
}

/// Pearson's correlation of two profiles of one length.
pub fn correlation(a: &[f64], b: &[f64]) -> f64 {
    let n = a.len() as f64;
    let (ma, mb) = (a.iter().sum::<f64>() / n, b.iter().sum::<f64>() / n);
    let (mut ab, mut aa, mut bb) = (0.0, 0.0, 0.0);
    for (x, y) in a.iter().zip(b) {
        ab += (x - ma) * (y - mb);
        aa += (x - ma) * (x - ma);
        bb += (y - mb) * (y - mb);
    }
    ab / (aa * bb).sqrt().max(1e-12)
}

/// The strokes wholly within the rectangle `half` about `at` (a frame
/// turned by `deg`) inked on a `cols` by `rows` grid over it, in the
/// string's own frame (ryueda 26.B, #1814).
pub fn raster(
    segs: &[Seg],
    at: [f64; 2],
    deg: f64,
    half: [f64; 2],
    cols: usize,
    rows: usize,
) -> Vec<f64> {
    let t = deg.to_radians();
    let (s, c) = (ryu_math::sin(t), ryu_math::cos(t));
    let local = |px: f64, py: f64| {
        let (dx, dy) = (px - at[0], py - at[1]);
        (dx * c + dy * s, -dx * s + dy * c)
    };
    let mut out = vec![0.0; cols * rows];
    for g in segs {
        let (a, b) = (local(g[0], g[1]), local(g[2], g[3]));
        let ok = |p: (f64, f64)| p.0.abs() <= half[0] && p.1.abs() <= half[1];
        if !ok(a) || !ok(b) {
            continue;
        }
        for k in 0..32 {
            let f = (f64::from(k) + 0.5) / 32.0;
            let (u, v) = (a.0 + (b.0 - a.0) * f, a.1 + (b.1 - a.1) * f);
            let i = (((u + half[0]) / (2.0 * half[0])) * cols as f64) as usize;
            let j = (((v + half[1]) / (2.0 * half[1])) * rows as f64) as usize;
            out[j.min(rows - 1) * cols + i.min(cols - 1)] += 1.0;
        }
    }
    out
}

/// `r` (a `cols` by `rows` raster) mirrored along, across, or both (a
/// half turn).
pub fn flipped(r: &[f64], cols: usize, rows: usize, along: bool, across: bool) -> Vec<f64> {
    let mut out = vec![0.0; r.len()];
    for j in 0..rows {
        for i in 0..cols {
            let (si, sj) = (
                if along { cols - 1 - i } else { i },
                if across { rows - 1 - j } else { j },
            );
            out[j * cols + i] = r[sj * cols + si];
        }
    }
    out
}
