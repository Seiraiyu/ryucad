//! A board's copy of a footprint, as a library footprint. KiCad stores a
//! placed footprint's pads and texts at their board angle (the
//! footprint's own added), and a bottom one flipped: its local geometry
//! mirrored about its x axis (y negated) and its angle negated
//! (`FOOTPRINT::Flip`). The library form takes the footprint's angle off
//! and, for a bottom part, mirrors it back; placed by ryueda on the
//! bottom (x negated, then turned) at the board angle plus 180°, it is
//! the copper KiCad drew.

use super::footprint::{OnBoard, Read};
use crate::footprint::{Corner, Field, Footprint, PadShape, Shape};
use crate::symbol::Point;

/// An angle in [0°, 360°), millidegrees.
fn norm(a: i64) -> i64 {
    a.rem_euclid(360_000)
}

fn flip_point(p: &mut Point) {
    p[1] = -p[1];
}

/// A text's angle through the flip: a mirror about the x axis is the
/// text's own mirror (about its upright axis) and half a turn (#2398).
/// KiCad's flipped texts are at the part's angle plus 180°, and so at 0°
/// in the footprint, as the top's are.
fn flip_text(a: i64) -> i64 {
    norm(180_000 - a)
}

fn flip_shape(s: &mut Shape) {
    for p in s.points_mut() {
        flip_point(p);
    }
    if let Shape::Text {
        rotation_mdeg,
        mirrored,
        ..
    } = s
    {
        *rotation_mdeg = flip_text(*rotation_mdeg);
        *mirrored = unflipped(*mirrored);
    }
}

/// `top` for `bottom` and back, on a sided layer (`silk.bottom`).
fn swap_side(l: &str) -> String {
    match l.rsplit_once('.') {
        Some((k, "top")) => format!("{k}.bottom"),
        Some((k, "bottom")) => format!("{k}.top"),
        _ => l.to_owned(),
    }
}

/// Mirrors a footprint about its x axis, layers to the other side: KiCad's
/// flip, which is its own inverse.
fn flip(f: &mut Footprint) {
    for p in f.pads.values_mut() {
        flip_point(&mut p.at);
        p.rotation_mdeg = norm(-p.rotation_mdeg);
        p.layers = p.layers.iter().map(|l| swap_side(l)).collect();
        if let Some(d) = &mut p.drill {
            match d {
                crate::footprint::Drill::Round { offset, .. }
                | crate::footprint::Drill::Slot { offset, .. } => flip_point(offset),
            }
        }
        match &mut p.shape {
            PadShape::Trapezoid { delta } => delta[1] = -delta[1],
            PadShape::Chamfered { corners, .. } => {
                for c in corners.iter_mut() {
                    *c = match c {
                        Corner::TopLeft => Corner::BottomLeft,
                        Corner::BottomLeft => Corner::TopLeft,
                        Corner::TopRight => Corner::BottomRight,
                        Corner::BottomRight => Corner::TopRight,
                    };
                }
                corners.sort_by_key(|c| *c as u8);
            }
            PadShape::Custom { primitives, .. } => {
                for s in primitives {
                    flip_shape(s);
                }
            }
            _ => {}
        }
    }
    for g in f.graphics.values_mut() {
        flip_shape(&mut g.shape);
        g.layer = swap_side(&g.layer);
    }
    for k in f.keepouts.values_mut() {
        for p in &mut k.polygon {
            flip_point(p);
        }
        k.layers = k.layers.iter().map(|l| swap_side(l)).collect();
    }
    for fl in [&mut f.fields.reference, &mut f.fields.value]
        .into_iter()
        .flatten()
    {
        flip_field(fl);
    }
}

fn flip_field(fl: &mut Field) {
    flip_point(&mut fl.at);
    fl.rotation_mdeg = flip_text(fl.rotation_mdeg);
    fl.layer = swap_side(&fl.layer);
    fl.mirrored = unflipped(fl.mirrored);
}

/// A bottom part's text's own mirror in its footprint's front form
/// (#1814): KiCad flips a part by mirroring its text, so the back's
/// mirrored text (`Some(true)`, as KiCad writes it) is the front's plain
/// one (absent), and an unmirrored one on the back is mirrored in front.
fn unflipped(m: Option<bool>) -> Option<bool> {
    match m {
        Some(true) => None,
        _ => Some(true),
    }
}

/// The library form of a board's footprint copy, and where the board
/// places it: its place, the angle ryueda's placement takes (KiCad's,
/// plus 180° on the bottom), and its fields as this part shows them. A
/// user text on silkscreen or copper is turned upright as KiCad draws it,
/// which can make a footprint of its own; one on another layer isn't
/// (#2398).
pub fn library_form(r: &Read) -> (Footprint, OnBoard, i64) {
    let mut b = r.board.clone().unwrap_or_default();
    let mut f = r.footprint.clone();
    if let Some((_, n)) = f.name.split_once(':') {
        f.name = n.to_owned();
    }
    for p in f.pads.values_mut() {
        p.rotation_mdeg = norm(p.rotation_mdeg - b.angle_mdeg);
    }
    b.shown = f.fields.clone();
    for (fl, a, text) in [
        (&mut b.shown.reference, &b.anchors.reference, &b.reference),
        (&mut b.shown.value, &b.anchors.value, &b.value),
    ] {
        if let Some(fl) = fl {
            fl.rotation_mdeg = norm(a.drawn(fl.rotation_mdeg) - b.angle_mdeg);
            super::footprint::hang(fl, a, text);
            if b.bottom {
                flip_field(fl);
            }
        }
    }
    let anchors = std::mem::take(&mut b.anchors);
    anchors.centre(&mut f, |a, file, made| {
        norm(if made { a.drawn(file) } else { file } - b.angle_mdeg)
    });
    let rotation = if b.bottom {
        flip(&mut f);
        norm(b.angle_mdeg + 180_000)
    } else {
        norm(b.angle_mdeg)
    };
    (f, b, rotation)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::kicad::{Notes, footprint, sexpr};

    const LIB: &str = r#"(footprint "R_0402" (layer "F.Cu")
      (property "Reference" "REF**" (at 0 -1.17 0) (layer "F.SilkS") (effects (font (size 1 1) (thickness 0.15))))
      (property "Value" "R_0402" (at 0 1.17 0) (layer "F.Fab") (effects (font (size 1 1) (thickness 0.15))))
      (attr smd)
      (fp_line (start -0.5 -0.25) (end 0.5 -0.25) (stroke (width 0.1) (type solid)) (layer "F.SilkS"))
      (pad "1" smd roundrect (at -0.51 0.1) (size 0.54 0.64) (layers "F.Cu" "F.Mask" "F.Paste") (roundrect_rratio 0.25))
      (pad "2" smd roundrect (at 0.51 0) (size 0.54 0.64) (layers "F.Cu" "F.Mask" "F.Paste") (roundrect_rratio 0.25)))"#;

    fn read(text: &str, embedded: bool) -> Read {
        let mut n = Notes::default();
        footprint::read_node(&sexpr::parse(text).unwrap(), &mut n, embedded).unwrap()
    }

    /// The library footprint as KiCad places it: turned by `angle` (its
    /// pads' angles with it) and, on the bottom, flipped first.
    fn placed(angle: &str, bottom: bool) -> String {
        let (layer, y) = if bottom { ("B", -1.0) } else { ("F", 1.0) };
        let side = |l: &str| {
            if bottom {
                l.replace("F.", "B.")
            } else {
                l.to_owned()
            }
        };
        let a: f64 = angle.parse().unwrap();
        let pa = a;
        format!(
            r#"(footprint "Ryu_Test:R_0402" (layer "{layer}.Cu") (uuid "u") (at 10 20 {angle})
              (property "Reference" "R1" (at 0 {r} {pa}) (layer "{silk}") (effects (font (size 1 1) (thickness 0.15))))
              (property "Value" "10k" (at 0 {v} {pa}) (layer "{fab}") (effects (font (size 1 1) (thickness 0.15))))
              (property "Footprint" "Ryu_Test:R_0402" (at 0 0 0) (layer "F.Fab") (hide yes))
              (path "/r/u1") (sheetname "/") (sheetfile "x.kicad_sch")
              (attr smd)
              (fp_line (start -0.5 {l}) (end 0.5 {l}) (stroke (width 0.1) (type solid)) (layer "{silk}"))
              (pad "1" smd roundrect (at -0.51 {p1} {pa}) (size 0.54 0.64) (layers "{cu}" "{mask}" "{paste}") (roundrect_rratio 0.25) (net 1 "A") (pintype "passive"))
              (pad "2" smd roundrect (at 0.51 0 {pa}) (size 0.54 0.64) (layers "{cu}" "{mask}" "{paste}") (roundrect_rratio 0.25) (net 2 "B") (pintype "passive")))"#,
            r = -1.17 * y,
            v = 1.17 * y,
            l = -0.25 * y,
            p1 = 0.1 * y,
            silk = side("F.SilkS"),
            fab = side("F.Fab"),
            cu = side("F.Cu"),
            mask = side("F.Mask"),
            paste = side("F.Paste"),
        )
    }

    #[test]
    fn a_top_copy_turned_is_the_library_footprint() {
        let lib = read(LIB, false).footprint;
        let r = read(&placed("90", false), true);
        let (f, b, rot) = library_form(&r);
        assert_eq!(
            (b.at, rot, b.bottom),
            ([10_000_000, -20_000_000], 90_000, false)
        );
        assert_eq!(b.path.as_deref(), Some("/r/u1"));
        assert_eq!(b.reference, "R1");
        assert_eq!(b.pad_nets.len(), 2);
        assert_eq!(f.pads, lib.pads);
        assert_eq!(f.graphics, lib.graphics);
        assert_eq!(f.name, "R_0402");
    }

    /// #1814: a part's text reads as KiCad's `mirror` says, in the
    /// footprint's front form. KiCad flips a part by mirroring its text:
    /// on a bottom part, mirrored back silk is the front's plain text (no
    /// flag), and unmirrored back silk is mirrored in front. On a top
    /// part a `mirror` is the footprint's own.
    #[test]
    fn a_parts_text_keeps_its_own_mirror_through_the_flip() {
        let fp = |layer: &str, silk: &str, justify: &str| {
            format!(
                r#"(footprint "x" (layer "{layer}") (at 10 20)
                  (property "Reference" "R1" (at 0 1 0) (layer "{silk}") (effects (font (size 1 1) (thickness 0.15)) {justify}))
                  (fp_text user "T" (at 0 2 0) (layer "{silk}") (effects (font (size 1 1) (thickness 0.15)) {justify})))"#
            )
        };
        for (layer, silk, justify, want) in [
            ("B.Cu", "B.SilkS", "(justify mirror)", None),
            ("B.Cu", "B.SilkS", "", Some(true)),
            ("F.Cu", "F.SilkS", "", None),
            ("F.Cu", "F.SilkS", "(justify mirror)", Some(true)),
        ] {
            let (f, _, _) = library_form(&read(&fp(layer, silk, justify), true));
            let r = f.fields.reference.as_ref().unwrap();
            assert_eq!(r.layer, "silk.top", "{layer} {justify}");
            assert_eq!(r.mirrored, want, "{layer} {justify}: the field");
            let t = f.graphics.values().find_map(|g| match &g.shape {
                Shape::Text { mirrored, .. } => Some(*mirrored),
                _ => None,
            });
            assert_eq!(t, Some(want), "{layer} {justify}: the text");
        }
    }

    #[test]
    fn a_bottom_copy_flipped_back_is_the_library_footprint() {
        let lib = read(LIB, false).footprint;
        let r = read(&placed("-30", true), true);
        let (f, b, rot) = library_form(&r);
        assert!(b.bottom);
        assert_eq!(rot, 150_000);
        assert_eq!(f.pads, lib.pads);
        assert_eq!(f.graphics, lib.graphics);
        assert_eq!(
            f.fields.reference.as_ref().unwrap().layer,
            lib.fields.reference.as_ref().unwrap().layer
        );
    }
}
