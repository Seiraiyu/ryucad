//! gerbv as a test's reader of Gerbers (ryueda's gerbv test and its
//! import corpus, ryueda 11.B): run it, rasterise a file, decode the PNG,
//! and compare two rasters within the edge rule. gerbv is GPL C, in the
//! devcontainer only: verification, never a dependency.

#![allow(dead_code, unused_imports)]

use ryu_board::geom::{Pen, Rect, Region};
use ryu_board::model::Polarity;
use ryu_board::render::{Ink, Layer, Scene, View, raster};
use ryu_board::shape::{Shape, circle, line_outline};
use std::path::Path;
use std::process::Command;

/// The share of ink pixels that may differ.
pub const MAX_SHARE: f64 = 0.03;
/// How far from an edge a differing pixel may be.
pub const EDGE_REACH: i64 = 2;
/// The rasters' longer side, about, in pixels: fine enough that a
/// 0.1 mm track is about 16 pixels wide on a 25 mm board, so the edge
/// rule's 2 pixels are 13 µm.
pub const LONG_SIDE: f64 = 4000.0;

pub fn gerbv() -> Command {
    Command::new("gerbv")
}

/// Whether gerbv is here; without it the test is skipped, unless
/// `RYUEDA_REQUIRE_GERBV=1`, when it fails.
pub fn have_gerbv() -> bool {
    let ok = gerbv()
        .arg("--version")
        .output()
        .is_ok_and(|o| o.status.success());
    if !ok {
        assert!(
            std::env::var("RYUEDA_REQUIRE_GERBV").as_deref() != Ok("1"),
            "RYUEDA_REQUIRE_GERBV=1 but gerbv isn't installed (the devcontainer has it)"
        );
        eprintln!("gerbv isn't installed: skipped (the devcontainer has it)");
    }
    ok
}

/// Our grey for a pixel exactly half covered: the renderer's coverage of
/// one half, 127.5, rounds to 128, which the ink threshold (`> 127`)
/// counts as ink.
///
/// Such a pixel is a tie, and it matches whatever gerbv drew there (8.D).
/// A tie is a shape's edge through a pixel's centre: a 0.15 mm stroke is
/// 12 pixels at 2,032 dpi (12.5 µm each), and where its centreline falls
/// on a pixel centre both its edges do, so our anti-aliased raster has a
/// half-covered pixel on each side and the threshold inks both, 13 pixels
/// across. gerbv draws without anti-aliasing and samples each pixel's
/// centre, with a tie rule that inks one side's: 12. On the RP2040's
/// silk (`pico-silk-top.gto`) that was 3.54 % of the ink pixels against
/// `MAX_SHARE`'s 3 %, though the drawings agree: our coverage summed to
/// 158,162 pixels of ink, gerbv's 157,699 (0.29 % apart); of 7,795 tie
/// pixels gerbv inked 3,991 (51 %), and 3,804 of our 5,015 pixels gerbv
/// left blank were ties. Neither rule is wrong, so a tie counts as no
/// difference; `MAX_SHARE` is unchanged, and every other pixel is judged
/// as before (`a_half_covered_edge_matches_either_way`).
pub const TIE: u32 = 128;

/// A black and white picture: ink or not, and which pixels are ties
/// (`TIE`; only ours has them).
pub struct Raster {
    pub w: usize,
    pub h: usize,
    pub ink: Vec<bool>,
    pub tie: Vec<bool>,
}

impl Raster {
    pub fn at(&self, x: i64, y: i64) -> Option<bool> {
        (x >= 0 && y >= 0 && (x as usize) < self.w && (y as usize) < self.h)
            .then(|| self.ink[y as usize * self.w + x as usize])
    }

    /// Whether (x, y) is a tie (`TIE`): it matches either way.
    pub fn tie(&self, x: i64, y: i64) -> bool {
        (x >= 0 && y >= 0 && (x as usize) < self.w && (y as usize) < self.h)
            && self.tie[y as usize * self.w + x as usize]
    }

    /// Whether some pixel within `EDGE_REACH` differs from (x, y).
    pub fn near_edge(&self, x: i64, y: i64) -> bool {
        let me = self.at(x, y);
        (-EDGE_REACH..=EDGE_REACH).any(|dy| {
            (-EDGE_REACH..=EDGE_REACH)
                .any(|dx| self.at(x + dx, y + dy).is_some_and(|v| Some(v) != me))
        })
    }

    /// The picture cut to its ink's box; `None` with no ink.
    pub fn cropped(&self) -> Option<Raster> {
        let (mut x0, mut y0, mut x1, mut y1) = (usize::MAX, usize::MAX, 0, 0);
        for y in 0..self.h {
            for x in 0..self.w {
                if self.ink[y * self.w + x] {
                    (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x), y1.max(y));
                }
            }
        }
        (x0 <= x1).then(|| {
            let (w, h) = (x1 - x0 + 1, y1 - y0 + 1);
            let (mut ink, mut tie) = (Vec::with_capacity(w * h), Vec::with_capacity(w * h));
            for y in y0..=y1 {
                ink.extend_from_slice(&self.ink[y * self.w + x0..=y * self.w + x1]);
                tie.extend_from_slice(&self.tie[y * self.w + x0..=y * self.w + x1]);
            }
            Raster { w, h, ink, tie }
        })
    }
}

/// A PNG as ink: light pixels are ink.
pub fn decode(bytes: &[u8]) -> Raster {
    let mut d = png::Decoder::new(std::io::Cursor::new(bytes));
    d.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut r = d.read_info().unwrap();
    let mut buf = vec![0; r.output_buffer_size().unwrap()];
    let info = r.next_frame(&mut buf).unwrap();
    let ch = info.color_type.samples();
    let (w, h) = (info.width as usize, info.height as usize);
    let ink = (0..w * h)
        .map(|i| {
            let p = &buf[i * ch..i * ch + ch.min(3)];
            let lum: u32 = p.iter().map(|&v| u32::from(v)).sum::<u32>() / p.len() as u32;
            lum > 127
        })
        .collect();
    Raster {
        w,
        h,
        ink,
        tie: vec![false; w * h],
    }
}

/// gerbv's raster of `file` at `dpi`, and whatever it printed: over the
/// box gerbv chooses, or over `window` (its lower left corner and its
/// size in pixels), so gerbv's pixels are ours.
pub fn gerbv_raster(
    file: &Path,
    dpi: u32,
    window: Option<(Rect, usize, usize)>,
    dir: &Path,
) -> (Raster, String) {
    let out = dir.join(format!(
        "{}{}.png",
        file.file_name().unwrap().to_string_lossy(),
        if window.is_some() { ".window" } else { "" }
    ));
    let at = window.map(|(r, w, h)| {
        // The origin is a whole number of 254 nm (1e-5 inch), so five
        // decimals write it exactly: gerbv refuses an --origin longer than
        // 20 characters. The size goes in inches, since gerbv caps
        // --window at 2000 pixels a side; half a pixel more, as gerbv
        // truncates it. The size only bounds the picture: the grid is the
        // origin's and the dpi's.
        let inch = |nm: i64| nm as f64 / 25_400_000.0;
        let px = |n: usize| (n as f64 + 0.5) / f64::from(dpi);
        [
            format!("--origin={:.5}x{:.5}", inch(r.min.x), inch(r.min.y)),
            format!("--window_inch={:.6}x{:.6}", px(w), px(h)),
        ]
    });
    let o = gerbv()
        .args([
            "-x",
            "png",
            "--border=0",
            "--background=#000000",
            "--foreground=#FFFFFFFF",
        ])
        .arg(format!("--dpi={dpi}"))
        .args(at.into_iter().flatten())
        .arg("-o")
        .arg(&out)
        .arg(file)
        .output()
        .unwrap();
    let said = format!(
        "{}{}",
        String::from_utf8_lossy(&o.stdout),
        String::from_utf8_lossy(&o.stderr)
    );
    assert!(
        o.status.success(),
        "gerbv failed on {}: {said}",
        file.display()
    );
    (decode(&std::fs::read(&out).unwrap()), said)
}

/// Whether a line of gerbv's is its note that it doesn't know an X2
/// attribute command (`%TF`, `%TA`, `%TO`, `%TD`): gerbv 2.10 predates
/// X2 and skips them, which changes nothing it draws. Those are the only
/// lines let through; X2 is what fabricators read (design 732).
pub fn x2_attribute_note(line: &str) -> bool {
    ["%TF", "%TA", "%TO", "%TD"]
        .iter()
        .any(|c| line.contains(&format!("Unknown RS-274X extension found {c}")))
}

/// What gerbv may not say about a file we wrote.
pub fn warned(said: &str) -> bool {
    said.lines().filter(|l| !x2_attribute_note(l)).any(|l| {
        let s = l.to_ascii_lowercase();
        [
            "warning",
            "error",
            "critical",
            "unknown",
            "unsupported",
            "ignor",
        ]
        .iter()
        .any(|w| s.contains(w))
    })
}

/// `ryu-board`'s raster of `shapes` over their own box, `w` by `h`.
pub fn ours(shapes: &[&Shape], window: Rect, w: usize, h: usize) -> Raster {
    let scene = Scene {
        view: View {
            window,
            width: w as u32,
            height: h as u32,
            mirror: false,
        },
        background: [0, 0, 0],
        layers: vec![Layer {
            name: "x".into(),
            ink: Ink::Paint {
                colour: [255, 255, 255],
                alpha: 255,
            },
            shapes: shapes.to_vec(),
        }],
    };
    let img = raster(&scene);
    let grey: Vec<u32> = img
        .rgb
        .chunks(3)
        .map(|p| p.iter().map(|&v| u32::from(v)).sum::<u32>() / 3)
        .collect();
    Raster {
        w: img.width as usize,
        h: img.height as usize,
        ink: grey.iter().map(|&g| g > 127).collect(),
        tie: grey.iter().map(|&g| g == TIE).collect(),
    }
}

/// How two pictures differ at their closest alignment within a pixel:
/// the differing pixels, the ink pixels (in either), the first
/// difference away from any edge, and the shift of `mine`. A tie of
/// `mine`'s (`TIE`) is no difference.
pub fn compare(mine: &Raster, theirs: &Raster) -> Compared {
    let (w, h) = (
        mine.w.max(theirs.w) as i64 + 1,
        mine.h.max(theirs.h) as i64 + 1,
    );
    let at = |dx: i64, dy: i64| {
        let (mut diff, mut ink, mut far) = (0usize, 0usize, None);
        for y in 0..h {
            for x in 0..w {
                let a = mine.at(x + dx, y + dy).unwrap_or(false);
                let b = theirs.at(x, y).unwrap_or(false);
                if a || b {
                    ink += 1;
                }
                if a != b && !mine.tie(x + dx, y + dy) {
                    diff += 1;
                    if far.is_none() && !(mine.near_edge(x + dx, y + dy) || theirs.near_edge(x, y))
                    {
                        far = Some((x, y));
                    }
                }
            }
        }
        Compared {
            diff,
            ink,
            far,
            shift: (dx, dy),
            w,
            h,
        }
    };
    (-1..=1)
        .flat_map(|dy| (-1..=1).map(move |dx| (dx, dy)))
        .map(|(dx, dy)| at(dx, dy))
        .min_by_key(|c| c.diff)
        .unwrap()
}

/// `compare`'s answer.
pub struct Compared {
    pub diff: usize,
    pub ink: usize,
    pub far: Option<(i64, i64)>,
    pub shift: (i64, i64),
    pub w: i64,
    pub h: i64,
}

impl Compared {
    pub fn share(&self) -> f64 {
        self.diff as f64 / self.ink.max(1) as f64
    }
}
