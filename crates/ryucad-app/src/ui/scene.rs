//! The 3D view on the GPU: shaded faces and B-rep edges, drawn with wgpu
//! into a texture of the scene's own (with depth and multisampling), which
//! the window shows as an image and tests read back. Each body's mesh is
//! uploaded once per body hash, in its part's frame, and drawn by GPU
//! instancing: one draw per body with a buffer of the poses of every
//! occurrence showing it, relative to the scene's reference point, so a
//! thousand bolts are one mesh. Selections, highlights and hover paint
//! over faces from a small buffer built every frame, drawn at their
//! occurrences' poses, so moving the mouse never uploads the model again.
//! Whole bodies are painted from the buffers they already have, one draw
//! a run at the painted occurrences ([`Scene::paint_bodies`]).
//! A body is uploaded once per look too ([`crate::core::appearance`]):
//! occurrences drawn alike share it, and a colour change uploads vertices
//! again but fetches no mesh. Translucent faces, and the edges they bound,
//! are drawn after everything else by weighted blended order-independent
//! transparency (McGuire and Bavoil): depth-tested against the opaque
//! scene without writing depth, accumulated into a float target and a
//! revealage target, then composited over the scene.
//!
//! Section planes ([`Scene::cut`]) cut everything away on their far side,
//! fragment by fragment. While they cut, the scene draws with a second
//! set of pipelines and a depth target with a stencil. Each solid a plane
//! passes through is counted into it by itself, its backs less its fronts
//! past where each sight line enters the kept side, those another plane
//! cuts away further on too: where the backs are more, the line enters
//! inside the solid, and the nearest of them is a cap, in its part's colour
//! with no light on it (`ryucad::render::cut_colour`), as `ryucad render`
//! draws it. A cap's alpha says whose it is, and in which plane: a last
//! pass draws a dark line round each and makes the scene opaque. The cap
//! marks the stencil
//! ([`CAP`]), and nothing drawn after (solids' fronts, edges, sketches,
//! highlights, ghosts, translucent faces) is drawn over it. Which face is
//! nearest alone can't tell: two parts that touch have a back and a front
//! at one depth (#2538).
//! A frame with no planes draws as before.
//!
//! A sheet (ryucad 18) has no inside, so its back is seen: its faces are
//! drawn both ways round with pipelines of their own, the back lit by its
//! normal turned over and tinted towards `ryucad::render::SHEET_BACK`, as
//! `ryucad render` draws it, so which way a sheet faces shows. A sheet is
//! cut by section planes but never capped: its back is drawn as its front
//! is.

use crate::core::appearance::Look;
use crate::core::compare::Compare;
use crate::core::inserts::Deleted;
use crate::core::lod::Drawn;
use crate::core::model::{BodyKey, Model, Pose};
use crate::core::nav::Mat4;
use eframe::wgpu;
use eframe::wgpu::util::DeviceExt;
use ryucad::mesh::{Quality, WireBody, WireMesh};
use std::collections::BTreeMap;
use std::sync::Arc;

/// The colour the view is drawn in: `ryucad render`'s theme, so the window
/// and agents' renders look alike.
pub mod theme {
    pub use ryucad::render::{BACKGROUND, CHANGED, EDGE, NOTE, PENDING, SURFACE};
}

/// sRGB to linear: the scene's texture is sRGB, its arithmetic linear.
pub fn linear(c: [f32; 3]) -> [f32; 4] {
    let l = |x: f32| {
        if x <= 0.04045 {
            x / 12.92
        } else {
            ((x + 0.055) / 1.055).powf(2.4)
        }
    };
    [l(c[0]), l(c[1]), l(c[2]), 1.0]
}

/// Towards the light for `camera`: over the viewer's left shoulder, as in
/// `ryucad render`.
pub fn light(camera: &ryucad::view::Camera) -> [f32; 3] {
    let (r, u, f) = camera.basis();
    let l = [0, 1, 2].map(|k| -0.4 * r[k] + 0.5 * u[k] - f[k]);
    let n = (l[0] * l[0] + l[1] * l[1] + l[2] * l[2]).sqrt();
    l.map(|x| (x / n) as f32)
}

/// The texture format of the scene.
pub const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8UnormSrgb;
/// Translucent faces' accumulated colour, and how much they let through.
const ACCUM: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;
const REVEAL: wgpu::TextureFormat = wgpu::TextureFormat::R8Unorm;
/// How crowded see-through bodies' lines are.
const CROWD: wgpu::TextureFormat = wgpu::TextureFormat::R16Float;
const DEPTH: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;
/// The depth target while section planes cut, with a stencil marking
/// caps.
const DEPTH_CUT: wgpu::TextureFormat = wgpu::TextureFormat::Depth24PlusStencil8;
/// How near a section plane, in metres, a body's last face lies in it:
/// what its positions are rounded to and more (`beyond` in the shader).
const IN_PLANE: f64 = 1e-7;
/// The stencil's bit where a cap is; the rest count one solid's faces.
const CAP: u32 = 0x80;

/// What the count starts from, halfway: more is more backs than fronts,
/// less the other way about (a front may be all that is left past where a
/// sight line enters, and is no cap).
const EVEN: u32 = 0x40;

#[repr(C)]
#[derive(Clone, Copy, Debug, bytemuck::Pod, bytemuck::Zeroable)]
struct Vertex {
    pos: [f32; 3],
    normal: [f32; 3],
    color: [f32; 4],
}

/// Where one occurrence of a body is drawn: the matrix from its mesh's
/// coordinates (relative to the mesh's origin) to the scene's (relative to
/// its reference point), by columns.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
pub struct Instance {
    pub columns: [[f32; 4]; 4],
}

impl Instance {
    /// No turn, no move: what is already in the scene's coordinates.
    pub const IDENTITY: Instance = Instance {
        columns: [
            [1.0, 0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
            [0.0, 0.0, 0.0, 1.0],
        ],
    };

    /// A mesh whose positions are relative to `origin`, at `pose`, in a
    /// scene relative to `reference`. The translation is worked in f64
    /// and only the difference rounded to f32, so far from the world's
    /// origin positions stay precise.
    pub fn of(pose: &Pose, origin: [f64; 3], reference: [f64; 3]) -> Instance {
        let at = pose.apply(origin);
        let t = [0, 1, 2].map(|k| (at[k] - reference[k]) as f32);
        let c = |v: [f64; 3]| [v[0] as f32, v[1] as f32, v[2] as f32, 0.0];
        Instance {
            columns: [c(pose.x), c(pose.y), c(pose.z), [t[0], t[1], t[2], 1.0]],
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Debug, bytemuck::Pod, bytemuck::Zeroable)]
struct Uniforms {
    matrix: Mat4,
    /// Towards the light, in model space; w unused.
    light: [f32; 4],
    /// x: the fraction of their distance lines are pulled towards the
    /// eye; y: 1 in perspective; z: the clip position of the eye's own z
    /// (perspective).
    flags: [f32; 4],
    /// Section planes relative to the reference point: a unit normal
    /// towards the side cut away, and minus its distance from the
    /// reference point.
    planes: [[f32; 4]; 3],
    /// The eye relative to the reference point; w: how many planes cut.
    eye: [f32; 4],
    /// The view direction; w: 1 in perspective.
    forward: [f32; 4],
    /// Glass's lines (X-ray): their linear colour, and how strong one
    /// behind a glass face is.
    xray_line: [f32; 4],
}

/// What section planes cut away this frame, and the camera caps are lit
/// for ([`Scene::cut`]).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Cut {
    pub planes: Vec<ryucad::section::Plane>,
    pub eye: [f64; 3],
    pub forward: [f64; 3],
    pub perspective: bool,
}

impl Cut {
    /// The planes in `camera`'s view.
    pub fn of(planes: &[ryucad::section::Plane], camera: &ryucad::view::Camera) -> Cut {
        let (_, _, forward) = camera.basis();
        Cut {
            planes: planes.to_vec(),
            eye: camera.eye,
            forward,
            perspective: matches!(
                camera.projection,
                ryucad::view::Projection::Perspective { .. }
            ),
        }
    }
}

const SHADER: &str = r#"
struct U {
    matrix: mat4x4<f32>,
    light: vec4<f32>,
    flags: vec4<f32>,
    planes: array<vec4<f32>, 3>,
    eye: vec4<f32>,
    forward: vec4<f32>,
    xray_line: vec4<f32>,
}
@group(0) @binding(0) var<uniform> u: U;

// Whether the section planes cut `p` (relative to the reference point)
// away.
fn cut(p: vec3<f32>) -> bool {
    let n = i32(u.eye.w);
    for (var k = 0; k < n; k++) {
        if dot(u.planes[k].xyz, p) + u.planes[k].w > 0.0 {
            return true;
        }
    }
    return false;
}

// How far a face's corner at `p`, its normal `n` there, is on each plane's
// cut side. A face lying in a plane goes with its solid: kept where the
// solid is on the kept side, however its corners were rounded (#2538).
// Said at the corners: a pixel beside a thin triangle is rounded worse.
fn beyond(p: vec3<f32>, n: vec3<f32>) -> vec3<f32> {
    let near = 1e-7 + 1e-6 * length(p);
    var d = vec3<f32>(-1.0);
    let planes = i32(u.eye.w);
    for (var k = 0; k < planes; k++) {
        let along = dot(u.planes[k].xyz, normalize(n));
        d[k] = dot(u.planes[k].xyz, p) + u.planes[k].w;
        if abs(d[k]) < near && abs(along) > 0.9999 {
            d[k] = -near * sign(along);
        }
    }
    return d;
}

// Where the sight line to `p` starts: the eye, or in orthographic the foot
// of `p` on the eye's plane.
fn start(p: vec3<f32>) -> vec3<f32> {
    if u.forward.w < 0.5 {
        return p - u.forward.xyz * dot(p - u.eye.xyz, u.forward.xyz);
    }
    return u.eye.xyz;
}

// How far on each plane's cut side the sight line to `p` starts.
fn starts(p: vec3<f32>) -> vec3<f32> {
    let q = start(p);
    var d = vec3<f32>(-1.0);
    let n = i32(u.eye.w);
    for (var k = 0; k < n; k++) {
        d[k] = dot(u.planes[k].xyz, q) + u.planes[k].w;
    }
    return d;
}

// Whether a face `d` on the planes' cut sides, its sight line starting
// `begin` on them, is before where that line enters the kept side: on the
// cut side of a plane the line starts on the cut side of.
fn before(d: vec3<f32>, begin: vec3<f32>) -> bool {
    return any((d > vec3<f32>(0.0)) & (begin > vec3<f32>(0.0)));
}

// The plane the sight line to `p` enters the kept side through last, the
// one a cap at `p` lies in. -1 where it enters through none, or another
// plane has cut away where it would.
fn entry(p: vec3<f32>) -> i32 {
    let q = start(p);
    var best = -1.0;
    var plane = 0;
    let n = i32(u.eye.w);
    for (var k = 0; k < n; k++) {
        let dq = dot(u.planes[k].xyz, q) + u.planes[k].w;
        let dp = dot(u.planes[k].xyz, p) + u.planes[k].w;
        if dq > 0.0 && dq > dp {
            let s = dq / (dq - dp);
            if s > best {
                best = s;
                plane = k;
            }
        }
    }
    if best < 0.0 {
        return -1;
    }
    let e = q + best * (p - q);
    for (var k = 0; k < n; k++) {
        if dot(u.planes[k].xyz, q) + u.planes[k].w <= 0.0
            && dot(u.planes[k].xyz, e) + u.planes[k].w > 0.0 {
            return -1;
        }
    }
    return plane;
}

struct VIn {
    @location(0) pos: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) color: vec4<f32>,
    @location(3) m0: vec4<f32>,
    @location(4) m1: vec4<f32>,
    @location(5) m2: vec4<f32>,
    @location(6) m3: vec4<f32>,
}

fn placed(v: VIn) -> vec4<f32> {
    return mat4x4<f32>(v.m0, v.m1, v.m2, v.m3) * vec4<f32>(v.pos, 1.0);
}

fn turned(v: VIn) -> vec3<f32> {
    return (mat4x4<f32>(v.m0, v.m1, v.m2, v.m3) * vec4<f32>(v.normal, 0.0)).xyz;
}
// The same position from every vertex entry, to the bit: paint is drawn
// where its depth equals the face's own.
struct VOut {
    @builtin(position) @invariant clip: vec4<f32>,
    @location(0) normal: vec3<f32>,
    @location(1) color: vec4<f32>,
    @location(2) world: vec3<f32>,
    // Where the face covers the pixel: beyond its edge it may be cut and
    // the face not, or the face and it not.
    @location(3) @interpolate(perspective, centroid) beyond: vec3<f32>,
}

fn vs_face_at(v: VIn) -> VOut {
    var o: VOut;
    let p = placed(v);
    o.clip = u.matrix * p;
    o.normal = turned(v);
    o.color = v.color;
    o.world = p.xyz;
    o.beyond = beyond(o.world, o.normal);
    return o;
}

@vertex fn vs_face(v: VIn) -> VOut {
    return vs_face_at(v);
}

// A whole body painted: its faces as `vs_face` places them, in its
// occurrence's paint.
@vertex fn vs_whole(v: VIn, @location(7) paint: vec4<f32>) -> VOut {
    var o = vs_face_at(v);
    o.color = paint;
    return o;
}

// What counting a solid's faces needs of them, and no more: they are
// drawn twice over for it.
struct VCount {
    @builtin(position) @invariant clip: vec4<f32>,
    @location(0) @interpolate(perspective, centroid) beyond: vec3<f32>,
    @location(1) @interpolate(perspective, centroid) starts: vec3<f32>,
}

@vertex fn vs_count(v: VIn) -> VCount {
    var o: VCount;
    let p = placed(v);
    o.clip = u.matrix * p;
    o.beyond = beyond(p.xyz, turned(v));
    o.starts = starts(p.xyz);
    return o;
}

// A solid's faces past where sight lines enter the kept side, for the
// stencil alone to count. Those past a plane it leaves the kept side
// through count too: they say what is solid up to there.
@fragment fn fs_count(i: VCount) {
    if before(i.beyond, i.starts) {
        discard;
    }
}

// The same faces, for the stencil alone to start the count over: wherever
// they are, counted there or not.
@vertex fn vs_forget(v: VIn) -> @builtin(position) @invariant vec4<f32> {
    return u.matrix * placed(v);
}

@fragment fn fs_forget() {}

struct VCut {
    @builtin(position) @invariant clip: vec4<f32>,
    @location(0) normal: vec3<f32>,
    @location(1) color: vec4<f32>,
    // At the pixel's middle: past its triangle's edge it is on the same
    // sight line, which is all `entry` asks.
    @location(2) world: vec3<f32>,
    @location(3) @interpolate(perspective, centroid) beyond: vec3<f32>,
    // Its cap's colour, and the number of its caps' first in 255ths.
    @location(4) @interpolate(flat) cut: vec4<f32>,
}

// A body's faces as `vs_face` places them, with how it is cut there.
@vertex fn vs_cut(v: VIn, @location(7) cut: vec4<f32>) -> VCut {
    let f = vs_face_at(v);
    var o: VCut;
    o.clip = f.clip;
    o.normal = f.normal;
    o.color = f.color;
    o.world = f.world;
    o.beyond = f.beyond;
    o.cut = cut;
    return o;
}

// A cap in plane `k`: its colour as it is, its alpha saying whose it is
// and in which plane.
fn capped(cut: vec4<f32>, k: i32) -> vec4<f32> {
    return vec4<f32>(cut.rgb, (cut.a + f32(k)) / 255.0);
}

// A counted solid's back, the cap where the count says so.
@fragment fn fs_cap(i: VCut) -> @location(0) vec4<f32> {
    let k = entry(i.world);
    if before(i.beyond, starts(i.world)) || k < 0 {
        discard;
    }
    return capped(i.cut, k);
}

// Faces both ways round while planes cut, of what bounds no solid by
// itself: a back face is a cap.
@fragment fn fs_cut_face(i: VCut, @builtin(front_facing) front: bool) -> @location(0) vec4<f32> {
    if any(i.beyond > vec3<f32>(0.0)) {
        discard;
    }
    if !front {
        return capped(i.cut, max(entry(i.world), 0));
    }
    let n = normalize(i.normal);
    return vec4<f32>(i.color.rgb * (0.3 + 0.7 * max(dot(n, u.light.xyz), 0.0)), 1.0);
}

// A sheet's faces both ways round: the back lit by its normal turned over
// and leaning `SHEET_TINT_K` of the way towards `SHEET_BACK_RGB`
// (`ryucad::render`'s, made linear, put in by `shader`). Never a cap.
@fragment fn fs_sheet(i: VOut, @builtin(front_facing) front: bool) -> @location(0) vec4<f32> {
    if cut(i.world) {
        discard;
    }
    var n = normalize(i.normal);
    var c = i.color.rgb;
    if !front {
        n = -n;
        c = mix(c, SHEET_BACK_RGB, SHEET_TINT_K);
    }
    let lit = 0.3 + 0.7 * max(dot(n, u.light.xyz), 0.0);
    return vec4<f32>(c * lit, i.color.a);
}

// Paint over a sheet's face from either side: its colour as it is, lit by
// the normal facing the eye.
@fragment fn fs_two_sided(i: VOut, @builtin(front_facing) front: bool) -> @location(0) vec4<f32> {
    if cut(i.world) {
        discard;
    }
    var n = normalize(i.normal);
    if !front {
        n = -n;
    }
    let lit = 0.3 + 0.7 * max(dot(n, u.light.xyz), 0.0);
    return vec4<f32>(i.color.rgb * lit, i.color.a);
}

@fragment fn fs_face(i: VOut) -> @location(0) vec4<f32> {
    if any(i.beyond > vec3<f32>(0.0)) {
        discard;
    }
    let n = normalize(i.normal);
    // Ambient and diffuse as in `ryucad render`.
    let lit = 0.3 + 0.7 * max(dot(n, u.light.xyz), 0.0);
    return vec4<f32>(i.color.rgb * lit, i.color.a);
}

fn vs_line_at(v: VIn) -> VOut {
    var o: VOut;
    let p = placed(v);
    o.world = p.xyz;
    let c = u.matrix * p;
    // In front of the faces the edges bound, by a fraction of their
    // distance: a fixed step in depth would be meters far back in a
    // perspective view and pull hidden edges through solids. In
    // perspective the point moves along its own sight line, towards the
    // eye, so it stays on the same pixel.
    let e = u.flags.x;
    if u.flags.y > 0.5 {
        o.clip = vec4<f32>(c.xy * (1.0 - e), c.z * (1.0 - e) + e * u.flags.z, c.w * (1.0 - e));
    } else {
        o.clip = vec4<f32>(c.xy, max(c.z - e * c.w, 0.0), c.w);
    }
    o.normal = turned(v);
    o.color = v.color;
    return o;
}

@vertex fn vs_line(v: VIn) -> VOut {
    return vs_line_at(v);
}

// A see-through body's, as strong as the body's size makes it.
@vertex fn vs_xray_line(v: VIn, @location(7) strength: f32) -> VOut {
    var o = vs_line_at(v);
    o.color = vec4<f32>(strength);
    return o;
}

@fragment fn fs_line(i: VOut) -> @location(0) vec4<f32> {
    if cut(i.world) {
        discard;
    }
    return i.color;
}

// Weighted blended order-independent transparency: each translucent
// fragment adds its premultiplied colour, weighted by its opacity and
// depth, to `accum`, and multiplies `reveal` by what it lets through.
struct Oit { @location(0) accum: vec4<f32>, @location(1) reveal: vec4<f32> }

fn oit(c: vec4<f32>, z: f32) -> Oit {
    let a = c.a;
    let w = clamp(a * max(1e-2, 3e3 * pow(1.0 - z, 3.0)), 1e-2, 3e3);
    var o: Oit;
    o.accum = vec4<f32>(c.rgb * a, a) * w;
    o.reveal = vec4<f32>(a, a, a, a);
    return o;
}

@fragment fn fs_glass(i: VOut) -> Oit {
    if cut(i.world) {
        discard;
    }
    let n = normalize(i.normal);
    let lit = 0.3 + 0.7 * max(dot(n, u.light.xyz), 0.0);
    return oit(vec4<f32>(i.color.rgb * lit, i.color.a), i.clip.z);
}

@fragment fn fs_glass_line(i: VOut) -> Oit {
    if cut(i.world) {
        discard;
    }
    return oit(i.color, i.clip.z);
}

// A see-through body's faces: thin where they look at the eye, denser
// where they turn away, whatever way round.
@fragment fn fs_xray(i: VOut, @builtin(front_facing) front: bool) -> Oit {
    if cut(i.world) {
        discard;
    }
    var n = normalize(i.normal);
    if !front {
        n = -n;
    }
    var to = -u.forward.xyz;
    if u.forward.w > 0.5 {
        to = normalize(u.eye.xyz - i.world);
    }
    let away = 1.0 - min(abs(dot(n, to)), 1.0);
    let a = min(XRAY_FACE * i.color.a * (XRAY_LOOKING + XRAY_TURNED * away * away), 1.0);
    let lit = 0.3 + 0.7 * max(dot(n, u.light.xyz), 0.0);
    return oit(vec4<f32>(i.color.rgb * lit, a), i.clip.z);
}

@fragment fn fs_xray_depth(i: VOut) {
    if cut(i.world) {
        discard;
    }
}

@fragment fn fs_xray_front(i: VOut) -> @location(0) vec4<f32> {
    if cut(i.world) {
        discard;
    }
    return vec4<f32>(u.xray_line.rgb, 1.0) * i.color.a;
}

@fragment fn fs_xray_inside(i: VOut) -> @location(0) vec4<f32> {
    if cut(i.world) {
        discard;
    }
    return vec4<f32>(u.xray_line.rgb, 1.0) * u.xray_line.w * i.color.a;
}

@vertex fn vs_ghost(v: VIn) -> VOut {
    var o: VOut;
    let p = placed(v);
    o.world = p.xyz;
    let c = u.matrix * p;
    // Behind the model's faces by the fraction edges are in front of
    // them, along its sight line: where a ghost face and a face of the
    // model lie in one plane, triangulated differently, the model shows
    // rather than fighting it pixel by pixel.
    let e = -u.flags.x;
    if u.flags.y > 0.5 {
        o.clip = vec4<f32>(c.xy * (1.0 - e), c.z * (1.0 - e) + e * u.flags.z, c.w * (1.0 - e));
    } else {
        o.clip = vec4<f32>(c.xy, min(c.z - e * c.w, c.w), c.w);
    }
    o.normal = turned(v);
    o.color = v.color;
    o.beyond = beyond(o.world, o.normal);
    return o;
}
"#;

/// The scene's shader, a sheet's back colour (`ryucad::render::SHEET_BACK`,
/// made linear), how far it leans there (`SHEET_TINT`) and glass's
/// numbers (`XRAY_FACE`, `XRAY_RIM`) put in.
fn shader() -> String {
    let b = linear(ryucad::render::SHEET_BACK);
    SHADER
        .replace(
            "SHEET_BACK_RGB",
            &format!("vec3<f32>({:?}, {:?}, {:?})", b[0], b[1], b[2]),
        )
        .replace("SHEET_TINT_K", &format!("{:?}", ryucad::render::SHEET_TINT))
        .replace("XRAY_FACE", &format!("{:?}", ryucad::render::XRAY_FACE))
        .replace(
            "XRAY_LOOKING",
            &format!("{:?}", ryucad::render::XRAY_RIM[0]),
        )
        .replace("XRAY_TURNED", &format!("{:?}", ryucad::render::XRAY_RIM[1]))
}

/// Composites the translucent faces' targets over the scene.
const COMPOSITE: &str = r#"
@group(0) @binding(0) var accum_t: texture_2d<f32>;
@group(0) @binding(1) var reveal_t: texture_2d<f32>;

@vertex fn vs_full(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    let x = f32((i << 1u) & 2u);
    let y = f32(i & 2u);
    return vec4<f32>(x * 2.0 - 1.0, 1.0 - y * 2.0, 0.0, 1.0);
}

// The faces over a pixel together, covering at most `most` of it.
fn over(p: vec4<f32>, most: f32) -> vec4<f32> {
    let at = vec2<i32>(p.xy);
    let r = textureLoad(reveal_t, at, 0).r;
    if r >= 1.0 {
        discard;
    }
    let a = textureLoad(accum_t, at, 0);
    return vec4<f32>(a.rgb / clamp(a.a, 1e-4, 5e4), min(1.0 - r, most));
}

@fragment fn fs_composite(@builtin(position) p: vec4<f32>) -> @location(0) vec4<f32> {
    return over(p, 1.0);
}

@fragment fn fs_xray_faces(@builtin(position) p: vec4<f32>) -> @location(0) vec4<f32> {
    return over(p, XRAY_COVER);
}

// Glass's lines, premultiplied already, are in `accum_t`.
// How strong they are, averaged over squares of 4 by 4 pixels.
@fragment fn fs_xray_crowd(@builtin(position) p: vec4<f32>) -> @location(0) vec4<f32> {
    let top = vec2<i32>(textureDimensions(accum_t)) - 1;
    let at = vec2<i32>(p.xy) * 4;
    var sum = 0.0;
    for (var y = 0; y < 4; y++) {
        for (var x = 0; x < 4; x++) {
            sum += textureLoad(accum_t, min(at + vec2<i32>(x, y), top), 0).a;
        }
    }
    return vec4<f32>(sum / 16.0);
}

// The lines over the scene, fading where they crowd together as `ryucad
// render`'s do. `reveal_t` is what `fs_xray_crowd` made: the four by four
// of it round a pixel, the outer ones by how near they are, average over
// about XRAY_REACH pixels to every side for a tenth of the reads.
@fragment fn fs_xray_lines(@builtin(position) p: vec4<f32>) -> @location(0) vec4<f32> {
    let line = textureLoad(accum_t, vec2<i32>(p.xy), 0);
    if line.a <= 0.0 {
        discard;
    }
    let top = vec2<i32>(textureDimensions(reveal_t)) - 1;
    let q = p.xy / 4.0 - 0.5;
    let first = vec2<i32>(floor(q));
    let f = fract(q);
    let wx = vec4<f32>(1.0 - f.x, 1.0, 1.0, f.x);
    let wy = vec4<f32>(1.0 - f.y, 1.0, 1.0, f.y);
    var sum = 0.0;
    for (var y = 0; y < 4; y++) {
        for (var x = 0; x < 4; x++) {
            let at = clamp(first + vec2<i32>(x - 1, y - 1), vec2<i32>(0), top);
            sum += wx[x] * wy[y] * textureLoad(reveal_t, at, 0).r;
        }
    }
    let covered = sum / 9.0;
    return line * min(1.0, XRAY_CROWD / max(covered, 1e-6));
}
"#;

/// The dark line round every cap: each sample of one that isn't the same
/// cap's a pixel to a side (the colour or the alpha differs) is the line's.
/// It reads the scene's own samples, so the line is as smooth as they are,
/// and writes every pixel with a cap in it anew, opaque.
const CUT_LINES: &str = r#"
@group(0) @binding(0) var scene_t: SCENE_T;

@vertex fn vs_full(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    let x = f32((i << 1u) & 2u);
    let y = f32(i & 2u);
    return vec4<f32>(x * 2.0 - 1.0, 1.0 - y * 2.0, 0.0, 1.0);
}

// What isn't a cap has alpha 1.
fn cap(c: vec4<f32>) -> bool {
    return c.a < 0.995;
}

@fragment fn fs_cut_lines(@builtin(position) p: vec4<f32>) -> @location(0) vec4<f32> {
    let at = vec2<i32>(p.xy);
    let size = vec2<i32>(textureDimensions(scene_t));
    var sides = array<vec2<i32>, 4>(
        vec2<i32>(1, 0), vec2<i32>(-1, 0), vec2<i32>(0, 1), vec2<i32>(0, -1),
    );
    var sum = vec3<f32>(0.0);
    var any_cap = false;
    for (var s = 0; s < SAMPLES; s++) {
        let c = textureLoad(scene_t, at, s);
        var rgb = c.rgb;
        if cap(c) {
            any_cap = true;
            for (var k = 0; k < 4; k++) {
                let q = at + sides[k];
                if any(q < vec2<i32>(0)) || any(q >= size) {
                    continue;
                }
                let d = abs(textureLoad(scene_t, q, s) - c);
                if d.a > 0.002 || any(d.rgb > vec3<f32>(0.01)) {
                    rgb = EDGE_RGB;
                    break;
                }
            }
        }
        sum += rgb;
    }
    if !any_cap {
        discard;
    }
    return vec4<f32>(sum / f32(SAMPLES), 1.0);
}
"#;

/// [`CUT_LINES`] over a scene of `samples` a pixel.
fn cut_lines_shader(samples: u32) -> String {
    let e = linear(ryucad::render::EDGE);
    let scene = match samples {
        // A pixel's one sample is its first level.
        1 => "texture_2d<f32>",
        _ => "texture_multisampled_2d<f32>",
    };
    CUT_LINES
        .replace("SCENE_T", scene)
        .replace("SAMPLES", &samples.to_string())
        .replace(
            "EDGE_RGB",
            &format!("vec3<f32>({:?}, {:?}, {:?})", e[0], e[1], e[2]),
        )
}

/// How many caps can be told apart by their alphas: three planes' of each
/// of 84 solids. Two that share one lie beside each other only by chance,
/// and part by their colours then.
const CAPS_APART: usize = 84;

/// What a body is uploaded as: its hash, its level of detail and its
/// look's ID (0 for the plain look).
type Upload = (String, Quality, u64);

/// An occurrence placed for this frame: its key, the run it is drawn in,
/// where it goes, the mesh its painted faces are counted in, and which
/// tint its cut faces take.
type Placed = (Arc<BodyKey>, usize, Instance, Arc<WireBody>, u8);

/// A body at one level and look and every occurrence of it this frame:
/// one instanced draw of its faces, and one of its edges at the
/// occurrences drawn with them ([`Drawn::edges`]).
struct Run {
    at: Upload,
    /// A sheet's body: drawn both ways round, never capped.
    sheet: bool,
    /// Drawn see-through, from the same buffers ([`Scene::set_glass`]).
    see_through: bool,
    /// See-through and painted whole: glass in its paint's colour.
    tinted: bool,
    instances: Vec<Instance>,
    /// Those drawn without their edges: too small for them to show.
    plain: Vec<Instance>,
    /// Which of [`Scene::placed`] each of the two is.
    of: [Vec<u32>; 2],
}

impl Run {
    /// How many occurrences it draws.
    fn len(&self) -> usize {
        self.instances.len() + self.plain.len()
    }
}

/// A body on the GPU: its mesh in its part's frame, relative to the
/// mesh's own origin. A model's body is a vertex per corner and its
/// triangles as indices (`indices`, and how many): each corner once,
/// where three a triangle took about three times the memory. A ghost's
/// faces are coloured one by one, a vertex per triangle corner.
struct GpuBody {
    mesh: Arc<WireBody>,
    /// Its faces' vertices: a plain body's corners, in one buffer, when
    /// `indices` index them; otherwise three a triangle, in pieces.
    faces: Pieces,
    /// A plain body's triangles, in pieces of whole triangles, all
    /// indexing the one buffer of `faces`.
    indices: Option<Vec<(wgpu::Buffer, u32)>>,
    edges: Pieces,
    /// Its translucent faces, and the edges only they bound.
    glass: Option<Glass>,
    /// Its opaque faces alone bound no solid: a face of it has no mesh,
    /// or is translucent.
    open: bool,
    /// The box of its mesh's positions.
    lo: [f32; 3],
    hi: [f32; 3],
    /// Its surface and its first corner: which of two solids shows where
    /// they overlap in a section (`ryucad::render::first_shown`).
    area: u32,
    first: [f32; 3],
}

impl GpuBody {
    /// Its faces (the opaque ones, if it has translucent ones too) at
    /// the instances `at`.
    fn draw_faces(&self, pass: &mut wgpu::RenderPass<'_>, at: core::ops::Range<u32>) {
        match &self.indices {
            Some(ix) => {
                pass.set_vertex_buffer(0, self.faces.0[0].0.slice(..));
                for (ix, n) in ix.iter().filter(|(_, n)| *n > 0) {
                    pass.set_index_buffer(ix.slice(..), wgpu::IndexFormat::Uint32);
                    pass.draw_indexed(0..*n, 0, at.clone());
                }
            }
            None => self.faces.draw(pass, at),
        }
    }
}

impl GpuBody {
    /// Every face at the instances `at`, translucent ones too.
    fn draw_every_face(&self, pass: &mut wgpu::RenderPass<'_>, at: core::ops::Range<u32>) {
        self.draw_faces(pass, at.clone());
        if let Some(g) = &self.glass {
            g.faces.draw(pass, at);
        }
    }
}

/// A body's translucent faces and their edges, each vertex's alpha its
/// opacity.
struct Glass {
    faces: Pieces,
    edges: Pieces,
}

/// Vertices in as many buffers as the device's largest buffer needs,
/// each holding whole triangles or lines, drawn one after another. A
/// body past one buffer crashed the window (#1694: 2.3 million coloured
/// triangles, 275 MB against wgpu's 256 MiB).
struct Pieces(Vec<(wgpu::Buffer, u32)>);

impl Pieces {
    /// `v` in pieces of whole groups of `group` vertices (3 for
    /// triangles, 2 for lines), none past `max` bytes.
    fn new(device: &wgpu::Device, label: &str, v: &[Vertex], group: usize, max: u64) -> Pieces {
        Pieces(
            pieces(v.len(), size_of::<Vertex>(), group, max)
                .into_iter()
                .map(|r| (buffer(device, label, &v[r.clone()]), r.len() as u32))
                .collect(),
        )
    }

    /// How many vertices, over every piece.
    fn count(&self) -> u32 {
        self.0.iter().map(|(_, n)| n).sum()
    }

    /// Each piece drawn at `instances`.
    fn draw(&self, pass: &mut wgpu::RenderPass<'_>, instances: core::ops::Range<u32>) {
        for (b, n) in self.0.iter().filter(|(_, n)| *n > 0) {
            pass.set_vertex_buffer(0, b.slice(..));
            pass.draw(0..*n, instances.clone());
        }
    }
}

/// How many items of `size` bytes, in whole groups of `group`, one
/// buffer of at most `max` bytes holds: at least one group.
fn per_buffer(size: usize, group: usize, max: u64) -> usize {
    let fit = usize::try_from(max / size as u64).unwrap_or(usize::MAX);
    (fit / group * group).max(group)
}

/// `0..len` cut into ranges of whole groups, each at most
/// [`per_buffer`] items: one buffer each. Never empty, so an empty body
/// still has its (empty) buffer.
#[allow(clippy::single_range_in_vec_init)] // one empty range, not a Vec of its items
fn pieces(len: usize, size: usize, group: usize, max: u64) -> Vec<core::ops::Range<usize>> {
    if len == 0 {
        return vec![0..0];
    }
    let per = per_buffer(size, group, max);
    (0..len)
        .step_by(per)
        .map(|s| s..(s + per).min(len))
        .collect()
}

/// A plain body's triangles as index buffers of whole triangles, each at
/// most `max` bytes, with their index counts.
fn index_pieces(device: &wgpu::Device, tris: &[[u32; 3]], max: u64) -> Vec<(wgpu::Buffer, u32)> {
    pieces(tris.len(), size_of::<[u32; 3]>(), 1, max)
        .into_iter()
        .map(|r| (index_buffer(device, &tris[r.clone()]), (r.len() * 3) as u32))
        .collect()
}

/// The scene's render target.
struct Target {
    size: [u32; 2],
    color: Option<wgpu::TextureView>,
    resolved: wgpu::Texture,
    view: wgpu::TextureView,
    /// The same pixels for egui to show: a plain (not sRGB) view, since
    /// egui treats what it samples as already encoded. Sampled through
    /// an sRGB view they would be decoded once more and show too dark.
    shown: wgpu::TextureView,
    depth: wgpu::TextureView,
    /// The depth and stencil target while planes cut, made the first time
    /// they do.
    depth_cut: Option<wgpu::TextureView>,
    /// What [`CUT_LINES`] reads, made with it: the scene's samples, or a
    /// copy of the scene where it has one a pixel (it is written then).
    cut_from: Option<(wgpu::BindGroup, Option<wgpu::Texture>)>,
    /// Translucent faces' accumulated colour and revealage: multisampled
    /// views (when the scene is), what they resolve to, and the
    /// composite's bind group over those.
    accum: Option<wgpu::TextureView>,
    accum_resolved: wgpu::TextureView,
    reveal: Option<wgpu::TextureView>,
    reveal_resolved: wgpu::TextureView,
    composite: wgpu::BindGroup,
    /// How crowded see-through bodies' lines are, a quarter the size each
    /// way, and what reads it with the lines.
    crowd: wgpu::TextureView,
    crowded: wgpu::BindGroup,
}

/// A face painted over the model: its body, its index in the body's mesh,
/// and a linear colour. On a see-through body, one of an alpha below 1 is
/// glass that dense (the face under the pointer), else it is opaque.
pub type PaintedFace = (BodyKey, usize, [f32; 4]);

/// Bodies painted whole, each in a linear colour: [`Scene::paint_bodies`].
pub type PaintedBodies = std::collections::HashMap<BodyKey, [f32; 4]>;

/// The painted bodies on the GPU: kept while the same bodies are painted
/// and nothing drawn changes.
struct Whole {
    of: Arc<PaintedBodies>,
    /// The runs they were found in, and how many occurrences each has.
    runs: Vec<(Upload, usize)>,
    /// Which run's body to draw, at which of the instances.
    draws: Vec<(usize, core::ops::Range<u32>)>,
    /// Where each painted occurrence is, and its colour.
    at: wgpu::Buffer,
    colours: wgpu::Buffer,
}

/// What to draw this frame.
pub struct DrawList<'a> {
    /// The point positions are relative to: see [`crate::core::nav`].
    pub reference: [f64; 3],
    pub matrix: Mat4,
    /// Towards the light, in model space.
    pub light: [f32; 3],
    pub edges: bool,
    /// 1 in perspective, and the clip z of the eye: see
    /// [`crate::core::nav::Projector::line_pull`].
    pub perspective: [f32; 2],
    /// Faces painted over, last on top.
    pub faces: &'a [PaintedFace],
    /// The background, sRGB: see [`crate::ui::style::Look::viewport_background`].
    pub background: [f32; 3],
    /// Sketches, as [`crate::core::sketch::overlay`] makes them.
    pub overlay: &'a [crate::core::sketch::Corner],
    /// Translucent flat triangles pulled towards the eye as sketches are:
    /// datum planes' squares ([`crate::core::datums::overlay`]).
    pub glass: &'a [crate::core::datums::GlassCorner],
}

/// The pipelines a frame draws with: one set as ever, one while section
/// planes cut (its depth target with a stencil).
struct Pipes {
    faces: wgpu::RenderPipeline,
    /// Only while planes cut.
    cut: Option<CutPipes>,
    paint: wgpu::RenderPipeline,
    /// A sheet's faces both ways round, its back tinted; never a
    /// cap.
    sheets: wgpu::RenderPipeline,
    /// Paint over a sheet's faces, from either side.
    sheet_paint: wgpu::RenderPipeline,
    /// The same two over whole bodies, coloured by the occurrence.
    whole: wgpu::RenderPipeline,
    sheet_whole: wgpu::RenderPipeline,
    lines: wgpu::RenderPipeline,
    /// Flat triangles pulled towards the eye as lines are: sketches.
    marks: wgpu::RenderPipeline,
    /// Translucent faces behind nothing nearer: a compare's other side.
    ghost: wgpu::RenderPipeline,
    /// Translucent faces and their edges, into the transparency targets.
    glass: wgpu::RenderPipeline,
    glass_lines: wgpu::RenderPipeline,
    /// Translucent marks, unlit: datum planes.
    glass_marks: wgpu::RenderPipeline,
    xray: XrayPipes,
}

/// What draws caps: a solid's faces counted, its backs where they outnumber
/// its fronts, and the count started over; and the faces of a body that
/// isn't closed ([`GpuBody::open`]), both ways round.
struct CutPipes {
    count: wgpu::RenderPipeline,
    caps: wgpu::RenderPipeline,
    forget: wgpu::RenderPipeline,
    open: wgpu::RenderPipeline,
}

/// What draws see-through bodies (design 1838): their faces, a sheet's
/// both ways round, into the transparency targets; the same tinted whole;
/// then into the first of them alone their lines: the inside ones, the
/// faces again for their depth, and the front ones over.
struct XrayPipes {
    faces: wgpu::RenderPipeline,
    sheets: wgpu::RenderPipeline,
    whole: wgpu::RenderPipeline,
    sheet_whole: wgpu::RenderPipeline,
    /// Denser faces over those, from either side.
    dense: wgpu::RenderPipeline,
    inside: wgpu::RenderPipeline,
    depth: wgpu::RenderPipeline,
    sheet_depth: wgpu::RenderPipeline,
    front: wgpu::RenderPipeline,
}

pub struct Scene {
    plain: Pipes,
    cutting: Pipes,
    /// What section planes cut away this frame.
    cut: Cut,
    /// [`CUT_LINES`], and what it reads.
    cut_lines: (wgpu::RenderPipeline, wgpu::BindGroupLayout),
    /// The transparency targets over the scene.
    composite: wgpu::RenderPipeline,
    /// See-through bodies' faces, together never past
    /// `ryucad::render::XRAY_COVER`, and their lines over the scene.
    xray_faces: wgpu::RenderPipeline,
    xray_lines: wgpu::RenderPipeline,
    /// How crowded those are, into [`Target::crowd`].
    xray_crowd: wgpu::RenderPipeline,
    /// The last frame's strengths of the instances' see-through lines, and
    /// their buffer: written again when one changes.
    strengths: Option<(Vec<f32>, wgpu::Buffer)>,
    composite_layout: wgpu::BindGroupLayout,
    uniforms: wgpu::Buffer,
    bind: wgpu::BindGroup,
    samples: u32,
    reference: [f64; 3],
    /// Bodies by hash, level of detail and look, each uploaded once.
    bodies: BTreeMap<Upload, GpuBody>,
    /// How bodies look, by key: [`Scene::set_looks`].
    looks: Arc<BTreeMap<BodyKey, Arc<Look>>>,
    /// This frame's occurrences: each drawn key, its body and level,
    /// where it goes, and its mesh at the user's display quality.
    placed: Vec<Placed>,
    /// This frame's runs, in the order their bodies were first drawn.
    runs: Vec<Run>,
    /// The last frame's instances and their buffer: kept while what is
    /// drawn and where doesn't change, as when the view stands still.
    instances: Option<(Vec<Instance>, wgpu::Buffer)>,
    /// One identity instance, for what is drawn where it is.
    identity: wgpu::Buffer,
    /// A compare's ghosts, coloured for the compare generation they were
    /// uploaded at, of the parts then shown.
    ghosts: BTreeMap<BodyKey, GpuBody>,
    ghosts_at: u64,
    /// A chosen delete's ghosts, uploaded for that delete at that
    /// generation.
    deleted: BTreeMap<BodyKey, GpuBody>,
    deleted_at: Option<(BodyKey, u64)>,
    ghosts_over: Vec<String>,
    /// Bodies painted whole, and what is on the GPU for them.
    painted: Arc<PaintedBodies>,
    whole: Option<Whole>,
    paint_uploads: u64,
    /// Which bodies are see-through: [`Scene::set_glass`].
    see_through: Arc<crate::core::glass::Glass>,
    uploads: u64,
    target: Option<Target>,
    /// The most bytes one buffer holds: the device's `max_buffer_size`,
    /// or less for tests ([`Scene::set_max_buffer`]).
    max_buffer: u64,
}

/// How opaque a ghost is.
pub const GHOST_ALPHA: f32 = ryucad::render::GHOST_ALPHA;

/// Vertices of a body's triangles, moved by `offset`: none for a mesh
/// drawn at its instances, or from its origin to the scene's reference.
fn face_vertices(
    m: &WireMesh,
    offset: [f32; 3],
    tris: &[[u32; 3]],
    color: [f32; 4],
) -> Vec<Vertex> {
    let mut out = Vec::with_capacity(tris.len() * 3);
    for t in tris {
        for c in t {
            let (p, n) = m.corners[*c as usize];
            let q = m.positions[p as usize];
            out.push(Vertex {
                pos: [q[0] + offset[0], q[1] + offset[1], q[2] + offset[2]],
                normal: n,
                color,
            });
        }
    }
    out
}

/// A vertex per corner of a body, in its mesh's coordinates: what its
/// triangles index ([`GpuBody`]).
fn corner_vertices(m: &WireMesh, color: [f32; 4]) -> Vec<Vertex> {
    m.corners
        .iter()
        .map(|&(p, normal)| Vertex {
            pos: m.positions[p as usize],
            normal,
            color,
        })
        .collect()
}

fn index_buffer(device: &wgpu::Device, tris: &[[u32; 3]]) -> wgpu::Buffer {
    let flat: Vec<u32> = tris.iter().flatten().copied().collect();
    device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some("triangles"),
        contents: bytemuck::cast_slice(if flat.is_empty() { &[0, 0, 0] } else { &flat }),
        usage: wgpu::BufferUsages::INDEX,
    })
}

/// Vertices made relative to `reference` in their part's frame, moved to
/// `pose`: worked in f64, so a ghost far from the reference stays
/// precise.
fn place(vs: &mut [Vertex], pose: &Pose, reference: [f64; 3]) {
    for v in vs {
        let local = [0, 1, 2].map(|k| f64::from(v.pos[k]) + reference[k]);
        let w = pose.apply(local);
        v.pos = [0, 1, 2].map(|k| (w[k] - reference[k]) as f32);
        let n = pose.turn(v.normal.map(f64::from));
        v.normal = n.map(|x| x as f32);
    }
}

fn edge_vertices(m: &WireMesh, offset: [f32; 3]) -> Vec<Vertex> {
    let color = linear(theme::EDGE);
    let mut out = Vec::new();
    for (_, ps) in &m.edges {
        for w in ps.windows(2) {
            for i in w {
                let q = m.positions[*i as usize];
                out.push(Vertex {
                    pos: [q[0] + offset[0], q[1] + offset[1], q[2] + offset[2]],
                    normal: [0.0; 3],
                    color,
                });
            }
        }
    }
    out
}

/// A body's vertices as `look` draws it: its opaque faces and edges,
/// then its translucent faces and the edges only translucent faces bound,
/// each edge as opaque as the most opaque face it bounds.
fn look_vertices(m: &WireMesh, look: Option<&Look>) -> [Vec<Vertex>; 4] {
    let plain = crate::core::appearance::Face::default();
    let face_of = |i: usize| match look {
        Some(l) => l.face(&ryucad::mesh::name_hex(&m.faces[i].name)),
        None => plain,
    };
    let (mut faces, mut glass) = (Vec::new(), Vec::new());
    for (i, f) in m.faces.iter().enumerate() {
        let look = face_of(i);
        let mut color = linear(look.colour.unwrap_or(theme::SURFACE));
        color[3] = look.opacity;
        let tris = &m.triangles[f.triangles.0 as usize..f.triangles.1 as usize];
        let out = if look.translucent() {
            &mut glass
        } else {
            &mut faces
        };
        out.extend(face_vertices(m, [0.0; 3], tris, color));
    }
    let edges = edge_vertices(m, [0.0; 3]);
    if glass.is_empty() {
        return [faces, edges, glass, Vec::new()];
    }
    // The faces at each position: an edge's faces are those at all of its
    // samples.
    let mut at: Vec<Vec<u32>> = vec![Vec::new(); m.positions.len()];
    for (i, f) in m.faces.iter().enumerate() {
        for c in &m.corners[f.corners.0 as usize..f.corners.1 as usize] {
            let list = &mut at[c.0 as usize];
            if list.last() != Some(&(i as u32)) && !list.contains(&(i as u32)) {
                list.push(i as u32);
            }
        }
    }
    let (mut solid, mut faint) = (Vec::new(), Vec::new());
    let mut k = 0;
    for (_, ps) in &m.edges {
        let mut shared: Vec<u32> = ps
            .first()
            .map(|p| at[*p as usize].clone())
            .unwrap_or_default();
        for p in ps {
            shared.retain(|f| at[*p as usize].contains(f));
        }
        let alpha = shared
            .iter()
            .map(|f| face_of(*f as usize).opacity)
            .fold(0.0f32, f32::max);
        let n = 2 * ps.len().saturating_sub(1);
        let mut vs = edges[k..k + n].to_vec();
        k += n;
        if alpha > 0.0 && alpha < 1.0 {
            for v in &mut vs {
                v.color[3] = alpha;
            }
            faint.extend(vs);
        } else {
            solid.extend(vs);
        }
    }
    [faces, solid, glass, faint]
}

fn instances(device: &wgpu::Device, label: &str, v: &[Instance]) -> wgpu::Buffer {
    device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some(label),
        contents: bytemuck::cast_slice(if v.is_empty() {
            &[Instance::IDENTITY]
        } else {
            v
        }),
        usage: wgpu::BufferUsages::VERTEX,
    })
}

/// The occurrences of `placed` that `painted` paints, run by run.
fn gather(
    device: &wgpu::Device,
    painted: &Arc<PaintedBodies>,
    placed: &[Placed],
    runs: &[Run],
) -> Whole {
    let mut by_run: BTreeMap<usize, (Vec<Instance>, Vec<[f32; 4]>)> = BTreeMap::new();
    for (key, run, at, ..) in placed {
        if let Some(c) = painted.get(&**key) {
            let (ats, colours) = by_run.entry(*run).or_default();
            ats.push(*at);
            colours.push(*c);
        }
    }
    let (mut at, mut colours, mut draws) = (Vec::new(), Vec::new(), Vec::new());
    for (run, (a, c)) in by_run {
        let start = at.len() as u32;
        at.extend(a);
        colours.extend(c);
        draws.push((run, start..at.len() as u32));
    }
    if colours.is_empty() {
        colours.push([0.0; 4]);
    }
    Whole {
        of: Arc::clone(painted),
        runs: runs.iter().map(|r| (r.at.clone(), r.len())).collect(),
        draws,
        at: instances(device, "painted whole at", &at),
        colours: device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("whole paint"),
            contents: bytemuck::cast_slice(&colours),
            usage: wgpu::BufferUsages::VERTEX,
        }),
    }
}

/// From a mesh's origin to the scene's reference point.
fn offset(m: &WireMesh, reference: [f64; 3]) -> [f32; 3] {
    [0, 1, 2].map(|k| (m.origin[k] - reference[k]) as f32)
}

fn buffer(device: &wgpu::Device, label: &str, v: &[Vertex]) -> wgpu::Buffer {
    device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some(label),
        contents: bytemuck::cast_slice(if v.is_empty() {
            &[Vertex {
                pos: [0.0; 3],
                normal: [0.0; 3],
                color: [0.0; 4],
            }]
        } else {
            v
        }),
        usage: wgpu::BufferUsages::VERTEX,
    })
}

/// `size` in pixels, at least one each way, shrunk by one factor until
/// neither side passes `max` (a device's `max_texture_dimension_2d`), so
/// the scene keeps its proportions. A window started at a `ui.scale` other
/// than 1 asked for a texture past the limit and couldn't draw (#489).
pub fn fit_texture(size: [u32; 2], max: u32) -> [u32; 2] {
    let max = max.max(1);
    let [w, h] = [size[0].max(1), size[1].max(1)];
    let long = w.max(h);
    if long <= max {
        return [w, h];
    }
    let shrink = |x: u32| {
        ((u64::from(x) * u64::from(max)) / u64::from(long)).clamp(1, u64::from(max)) as u32
    };
    [shrink(w), shrink(h)]
}

/// How many samples a pixel the scene draws with: 4 if every target can,
/// and the transparency ones can be resolved for their composite.
fn samples_of(flags: impl Fn(wgpu::TextureFormat) -> wgpu::TextureFormatFeatureFlags) -> u32 {
    let four = [FORMAT, DEPTH, DEPTH_CUT, ACCUM, REVEAL]
        .iter()
        .all(|f| flags(*f).sample_count_supported(4));
    let resolve = wgpu::TextureFormatFeatureFlags::MULTISAMPLE_RESOLVE;
    let resolves = [ACCUM, REVEAL].iter().all(|f| flags(*f).contains(resolve));
    if four && resolves { 4 } else { 1 }
}

/// [`CUT_LINES`] over a scene of `samples` a pixel, and what it reads.
fn cut_lines_pipeline(
    device: &wgpu::Device,
    samples: u32,
) -> (wgpu::RenderPipeline, wgpu::BindGroupLayout) {
    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("cut lines"),
        source: wgpu::ShaderSource::Wgsl(cut_lines_shader(samples).into()),
    });
    let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("cut lines"),
        entries: &[wgpu::BindGroupLayoutEntry {
            binding: 0,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: false },
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: samples > 1,
            },
            count: None,
        }],
    });
    let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("cut lines"),
        bind_group_layouts: &[Some(&layout)],
        immediate_size: 0,
    });
    let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("cut lines"),
        layout: Some(&pipeline_layout),
        vertex: wgpu::VertexState {
            module: &shader,
            entry_point: Some("vs_full"),
            compilation_options: Default::default(),
            buffers: &[],
        },
        primitive: Default::default(),
        depth_stencil: None,
        multisample: Default::default(),
        fragment: Some(wgpu::FragmentState {
            module: &shader,
            entry_point: Some("fs_cut_lines"),
            compilation_options: Default::default(),
            targets: &[Some(FORMAT.into())],
        }),
        multiview_mask: None,
        cache: None,
    });
    (pipeline, layout)
}

impl Scene {
    /// A scene for `device`, multisampled if `adapter` can.
    pub fn new(device: &wgpu::Device, adapter: &wgpu::Adapter) -> Scene {
        let flags = |f| adapter.get_texture_format_features(f).flags;
        Scene::with_samples(device, samples_of(flags))
    }

    /// A scene of `samples` a pixel, 4 or 1: 1 smooths nothing, for an
    /// adapter that can't.
    pub fn with_samples(device: &wgpu::Device, samples: u32) -> Scene {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("scene"),
            source: wgpu::ShaderSource::Wgsl(shader().into()),
        });
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("scene"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            }],
        });
        let uniforms = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("scene uniforms"),
            size: size_of::<Uniforms>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("scene"),
            layout: &layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: uniforms.as_entire_binding(),
            }],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("scene"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        // A body's vertices, its occurrences, and those occurrences' paint.
        let buffers = [
            Some(wgpu::VertexBufferLayout {
                array_stride: size_of::<Vertex>() as u64,
                step_mode: wgpu::VertexStepMode::Vertex,
                attributes: &wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x3, 2 => Float32x4],
            }),
            Some(wgpu::VertexBufferLayout {
                array_stride: size_of::<Instance>() as u64,
                step_mode: wgpu::VertexStepMode::Instance,
                attributes: &wgpu::vertex_attr_array![3 => Float32x4, 4 => Float32x4, 5 => Float32x4, 6 => Float32x4],
            }),
            Some(wgpu::VertexBufferLayout {
                array_stride: size_of::<[f32; 4]>() as u64,
                step_mode: wgpu::VertexStepMode::Instance,
                attributes: &wgpu::vertex_attr_array![7 => Float32x4],
            }),
        ];
        // The occurrences' lines' strengths, in place of their paint.
        let mut lined = buffers.clone();
        lined[2] = Some(wgpu::VertexBufferLayout {
            array_stride: size_of::<f32>() as u64,
            step_mode: wgpu::VertexStepMode::Instance,
            attributes: &wgpu::vertex_attr_array![7 => Float32],
        });
        let pipeline =
            |entry: (&str, &str),
             topology,
             compare,
             cull,
             blend: Option<wgpu::BlendState>,
             (depth, stencil): (wgpu::TextureFormat, wgpu::StencilState)| {
                device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                    label: Some(entry.0),
                    layout: Some(&pipeline_layout),
                    vertex: wgpu::VertexState {
                        module: &shader,
                        entry_point: Some(entry.0),
                        compilation_options: Default::default(),
                        // The paint's colours only for the entry that reads them.
                        buffers: match entry.0 {
                            "vs_whole" | "vs_cut" => &buffers,
                            _ => &buffers[..2],
                        },
                    },
                    primitive: wgpu::PrimitiveState {
                        topology,
                        cull_mode: cull,
                        ..Default::default()
                    },
                    depth_stencil: Some(wgpu::DepthStencilState {
                        format: depth,
                        // Translucent faces hide nothing, nor counted ones.
                        depth_write_enabled: Some(
                            blend.is_none() && !matches!(entry.1, "fs_count" | "fs_forget"),
                        ),
                        depth_compare: Some(compare),
                        stencil,
                        bias: Default::default(),
                    }),
                    multisample: wgpu::MultisampleState {
                        count: samples,
                        ..Default::default()
                    },
                    fragment: Some(wgpu::FragmentState {
                        module: &shader,
                        entry_point: Some(entry.1),
                        compilation_options: Default::default(),
                        targets: &[Some(wgpu::ColorTargetState {
                            format: FORMAT,
                            blend,
                            write_mask: match entry.1 {
                                "fs_count" | "fs_forget" => wgpu::ColorWrites::empty(),
                                _ => wgpu::ColorWrites::ALL,
                            },
                        })],
                    }),
                    multiview_mask: None,
                    cache: None,
                })
            };
        let tri = wgpu::PrimitiveTopology::TriangleList;
        let back = Some(wgpu::Face::Back);
        // Translucent faces and edges: depth-tested, writing no depth, into
        // the accumulation (added) and revealage (multiplied) targets.
        let add = wgpu::BlendComponent {
            src_factor: wgpu::BlendFactor::One,
            dst_factor: wgpu::BlendFactor::One,
            operation: wgpu::BlendOperation::Add,
        };
        let through = wgpu::BlendComponent {
            src_factor: wgpu::BlendFactor::Zero,
            dst_factor: wgpu::BlendFactor::OneMinusSrc,
            operation: wgpu::BlendOperation::Add,
        };
        let oit = |entry: (&str, &str),
                   topology,
                   compare,
                   cull,
                   (depth, stencil): (wgpu::TextureFormat, wgpu::StencilState)| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(entry.1),
                layout: Some(&pipeline_layout),
                vertex: wgpu::VertexState {
                    module: &shader,
                    entry_point: Some(entry.0),
                    compilation_options: Default::default(),
                    buffers: match entry.0 {
                        "vs_whole" => &buffers,
                        _ => &buffers[..2],
                    },
                },
                primitive: wgpu::PrimitiveState {
                    topology,
                    cull_mode: cull,
                    ..Default::default()
                },
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: depth,
                    depth_write_enabled: Some(false),
                    depth_compare: Some(compare),
                    stencil,
                    bias: Default::default(),
                }),
                multisample: wgpu::MultisampleState {
                    count: samples,
                    ..Default::default()
                },
                fragment: Some(wgpu::FragmentState {
                    module: &shader,
                    entry_point: Some(entry.1),
                    compilation_options: Default::default(),
                    targets: &[
                        Some(wgpu::ColorTargetState {
                            format: ACCUM,
                            blend: Some(wgpu::BlendState {
                                color: add,
                                alpha: add,
                            }),
                            write_mask: wgpu::ColorWrites::ALL,
                        }),
                        Some(wgpu::ColorTargetState {
                            format: REVEAL,
                            blend: Some(wgpu::BlendState {
                                color: through,
                                alpha: through,
                            }),
                            write_mask: wgpu::ColorWrites::ALL,
                        }),
                    ],
                }),
                multiview_mask: None,
                cache: None,
            })
        };
        // See-through bodies' lines, premultiplied, into the first target
        // alone; with no `blend`, only the depth is written.
        let xray =
            |entry: (&str, &str),
             topology,
             cull,
             blend: Option<wgpu::BlendState>,
             (depth, stencil): (wgpu::TextureFormat, wgpu::StencilState)| {
                device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                    label: Some(entry.1),
                    layout: Some(&pipeline_layout),
                    vertex: wgpu::VertexState {
                        module: &shader,
                        entry_point: Some(entry.0),
                        compilation_options: Default::default(),
                        buffers: match entry.0 {
                            "vs_xray_line" => &lined,
                            _ => &buffers[..2],
                        },
                    },
                    primitive: wgpu::PrimitiveState {
                        topology,
                        cull_mode: cull,
                        ..Default::default()
                    },
                    depth_stencil: Some(wgpu::DepthStencilState {
                        format: depth,
                        depth_write_enabled: Some(blend.is_none()),
                        depth_compare: Some(wgpu::CompareFunction::LessEqual),
                        stencil,
                        bias: Default::default(),
                    }),
                    multisample: wgpu::MultisampleState {
                        count: samples,
                        ..Default::default()
                    },
                    fragment: Some(wgpu::FragmentState {
                        module: &shader,
                        entry_point: Some(entry.1),
                        compilation_options: Default::default(),
                        targets: &[Some(wgpu::ColorTargetState {
                            format: ACCUM,
                            blend,
                            write_mask: match blend {
                                Some(_) => wgpu::ColorWrites::ALL,
                                None => wgpu::ColorWrites::empty(),
                            },
                        })],
                    }),
                    multiview_mask: None,
                    cache: None,
                })
            };
        // Lines crossing are as strong as the strongest, never more.
        let strongest = wgpu::BlendComponent {
            src_factor: wgpu::BlendFactor::One,
            dst_factor: wgpu::BlendFactor::One,
            operation: wgpu::BlendOperation::Max,
        };
        let composite_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("composite"),
            source: wgpu::ShaderSource::Wgsl(
                COMPOSITE
                    .replace("XRAY_COVER", &format!("{:?}", ryucad::render::XRAY_COVER))
                    .replace("XRAY_CROWD", &format!("{:?}", ryucad::render::XRAY_CROWD))
                    .into(),
            ),
        });
        let texture = |binding| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: false },
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        };
        let composite_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("composite"),
            entries: &[texture(0), texture(1)],
        });
        let composite_pipeline_layout =
            device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("composite"),
                bind_group_layouts: &[Some(&composite_layout)],
                immediate_size: 0,
            });
        let laid = |entry: &str, format, blend| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(entry),
                layout: Some(&composite_pipeline_layout),
                vertex: wgpu::VertexState {
                    module: &composite_shader,
                    entry_point: Some("vs_full"),
                    compilation_options: Default::default(),
                    buffers: &[],
                },
                primitive: Default::default(),
                depth_stencil: None,
                multisample: Default::default(),
                fragment: Some(wgpu::FragmentState {
                    module: &composite_shader,
                    entry_point: Some(entry),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format,
                        blend,
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                multiview_mask: None,
                cache: None,
            })
        };
        let laid_over = |entry: &str, blend| laid(entry, FORMAT, Some(blend));
        let xray_crowd = laid("fs_xray_crowd", CROWD, None);
        let composite = laid_over("fs_composite", wgpu::BlendState::ALPHA_BLENDING);
        let xray_faces = laid_over("fs_xray_faces", wgpu::BlendState::ALPHA_BLENDING);
        let xray_lines = laid_over(
            "fs_xray_lines",
            wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING,
        );
        // While planes cut, a solid they pass through is drawn three times
        // over: its faces counted in the stencil's low bits, a back one
        // more and a front one less; its backs where that is more than it
        // started from, the nearest a cap marked with `CAP`; and its faces
        // again, to start the count over. What bounds no solid by itself is
        // a cap where its back is nearest, and none where its front is.
        // Everything after is drawn only where no cap is.
        let edge = |pass_op| wgpu::StencilFaceState {
            compare: wgpu::CompareFunction::Always,
            fail_op: wgpu::StencilOperation::Keep,
            depth_fail_op: wgpu::StencilOperation::Keep,
            pass_op,
        };
        let mark = wgpu::StencilState {
            front: edge(wgpu::StencilOperation::Zero),
            back: edge(wgpu::StencilOperation::Replace),
            read_mask: CAP,
            write_mask: CAP,
        };
        // Nothing is counted where a cap already is.
        let counting = |front, back| {
            let off_caps = |op| wgpu::StencilFaceState {
                compare: wgpu::CompareFunction::Equal,
                ..edge(op)
            };
            wgpu::StencilState {
                front: off_caps(front),
                back: off_caps(back),
                read_mask: CAP,
                write_mask: !CAP,
            }
        };
        let count = counting(
            wgpu::StencilOperation::DecrementWrap,
            wgpu::StencilOperation::IncrementWrap,
        );
        let forget = wgpu::StencilState {
            front: edge(wgpu::StencilOperation::Replace),
            back: edge(wgpu::StencilOperation::Replace),
            read_mask: 0xff,
            write_mask: !CAP,
        };
        let clear = wgpu::StencilFaceState {
            compare: wgpu::CompareFunction::Equal,
            ..wgpu::StencilFaceState::IGNORE
        };
        // The count alone is compared, and `CAP` alone written.
        let caps = wgpu::StencilState {
            front: wgpu::StencilFaceState::IGNORE,
            back: wgpu::StencilFaceState {
                compare: wgpu::CompareFunction::Less,
                pass_op: wgpu::StencilOperation::Replace,
                ..wgpu::StencilFaceState::IGNORE
            },
            read_mask: !CAP,
            write_mask: CAP,
        };
        let off_caps = wgpu::StencilState {
            front: clear,
            back: clear,
            read_mask: CAP,
            write_mask: 0,
        };
        let pipes = |cutting: bool| {
            let (depth, others) = if cutting {
                (DEPTH_CUT, off_caps.clone())
            } else {
                (DEPTH, Default::default())
            };
            let lines = wgpu::PrimitiveTopology::LineList;
            let less = wgpu::CompareFunction::Less;
            let to = || (depth, others.clone());
            let xray = XrayPipes {
                faces: oit(("vs_face", "fs_xray"), tri, less, back, to()),
                sheets: oit(("vs_face", "fs_xray"), tri, less, None, to()),
                whole: oit(("vs_whole", "fs_xray"), tri, less, back, to()),
                sheet_whole: oit(("vs_whole", "fs_xray"), tri, less, None, to()),
                dense: oit(
                    ("vs_face", "fs_xray"),
                    tri,
                    wgpu::CompareFunction::LessEqual,
                    None,
                    to(),
                ),
                inside: xray(
                    ("vs_xray_line", "fs_xray_inside"),
                    lines,
                    None,
                    Some(wgpu::BlendState {
                        color: strongest,
                        alpha: strongest,
                    }),
                    to(),
                ),
                depth: xray(("vs_face", "fs_xray_depth"), tri, back, None, to()),
                sheet_depth: xray(("vs_face", "fs_xray_depth"), tri, None, None, to()),
                front: xray(
                    ("vs_xray_line", "fs_xray_front"),
                    lines,
                    None,
                    Some(wgpu::BlendState {
                        color: strongest,
                        alpha: strongest,
                    }),
                    to(),
                ),
            };
            Pipes {
                xray,
                glass: oit(
                    ("vs_face", "fs_glass"),
                    tri,
                    wgpu::CompareFunction::Less,
                    back,
                    (depth, others.clone()),
                ),
                glass_lines: oit(
                    ("vs_line", "fs_glass_line"),
                    wgpu::PrimitiveTopology::LineList,
                    wgpu::CompareFunction::LessEqual,
                    None,
                    (depth, others.clone()),
                ),
                glass_marks: oit(
                    ("vs_line", "fs_glass_line"),
                    tri,
                    wgpu::CompareFunction::LessEqual,
                    None,
                    (depth, others.clone()),
                ),
                faces: pipeline(
                    ("vs_face", "fs_face"),
                    tri,
                    wgpu::CompareFunction::Less,
                    back,
                    None,
                    (depth, others.clone()),
                ),
                cut: cutting.then(|| {
                    let always = wgpu::CompareFunction::Always;
                    let front = Some(wgpu::Face::Front);
                    let face = |entry, compare, cull, stencil: &wgpu::StencilState| {
                        let to = (depth, stencil.clone());
                        pipeline(entry, tri, compare, cull, None, to)
                    };
                    let (count_to, cut) = (("vs_count", "fs_count"), ("vs_cut", "fs_cut_face"));
                    CutPipes {
                        count: face(count_to, always, None, &count),
                        caps: face(("vs_cut", "fs_cap"), less, front, &caps),
                        forget: face(("vs_forget", "fs_forget"), always, None, &forget),
                        open: face(cut, less, None, &mark),
                    }
                }),
                sheets: pipeline(
                    ("vs_face", "fs_sheet"),
                    tri,
                    wgpu::CompareFunction::Less,
                    None,
                    None,
                    (depth, others.clone()),
                ),
                sheet_paint: pipeline(
                    ("vs_face", "fs_two_sided"),
                    tri,
                    wgpu::CompareFunction::LessEqual,
                    None,
                    None,
                    (depth, others.clone()),
                ),
                // The same triangles again, so the same depths: equal passes.
                paint: pipeline(
                    ("vs_face", "fs_face"),
                    tri,
                    wgpu::CompareFunction::LessEqual,
                    back,
                    None,
                    (depth, others.clone()),
                ),
                sheet_whole: pipeline(
                    ("vs_whole", "fs_two_sided"),
                    tri,
                    wgpu::CompareFunction::LessEqual,
                    None,
                    None,
                    (depth, others.clone()),
                ),
                whole: pipeline(
                    ("vs_whole", "fs_face"),
                    tri,
                    wgpu::CompareFunction::LessEqual,
                    back,
                    None,
                    (depth, others.clone()),
                ),
                lines: pipeline(
                    ("vs_line", "fs_line"),
                    wgpu::PrimitiveTopology::LineList,
                    wgpu::CompareFunction::LessEqual,
                    None,
                    None,
                    (depth, others.clone()),
                ),
                marks: pipeline(
                    ("vs_line", "fs_line"),
                    tri,
                    wgpu::CompareFunction::LessEqual,
                    None,
                    None,
                    (depth, others.clone()),
                ),
                // Pushed back a little (see `vs_ghost`): where the ghost and the
                // model are the same face, the model shows.
                ghost: pipeline(
                    ("vs_ghost", "fs_face"),
                    tri,
                    wgpu::CompareFunction::Less,
                    back,
                    Some(wgpu::BlendState::ALPHA_BLENDING),
                    (depth, others),
                ),
            }
        };
        Scene {
            plain: pipes(false),
            cutting: pipes(true),
            cut: Cut::default(),
            cut_lines: cut_lines_pipeline(device, samples),
            composite,
            xray_faces,
            xray_lines,
            xray_crowd,
            composite_layout,
            uniforms,
            bind,
            samples,
            reference: [0.0; 3],
            bodies: BTreeMap::new(),
            looks: Arc::new(BTreeMap::new()),
            placed: Vec::new(),
            runs: Vec::new(),
            instances: None,
            strengths: None,
            identity: instances(device, "identity", &[Instance::IDENTITY]),
            ghosts: BTreeMap::new(),
            ghosts_at: u64::MAX,
            deleted: BTreeMap::new(),
            deleted_at: None,
            ghosts_over: Vec::new(),
            painted: Arc::default(),
            whole: None,
            paint_uploads: 0,
            see_through: Arc::default(),
            uploads: 0,
            target: None,
            max_buffer: device.limits().max_buffer_size,
        }
    }

    /// The most bytes one buffer may hold from now: `bytes`, or the
    /// device's own limit if that is smaller. Tests set a small one to
    /// see a body cut into pieces without uploading 256 MiB (#1694).
    /// Bodies already uploaded keep their pieces.
    pub fn set_max_buffer(&mut self, device: &wgpu::Device, bytes: u64) {
        self.max_buffer = bytes.min(device.limits().max_buffer_size);
    }

    /// How many vertex and index buffers the bodies on the GPU hold.
    pub fn buffers(&self) -> usize {
        self.bodies
            .values()
            .map(|b| {
                b.faces.0.len()
                    + b.indices.as_ref().map_or(0, Vec::len)
                    + b.edges.0.len()
                    + b.glass
                        .as_ref()
                        .map_or(0, |g| g.faces.0.len() + g.edges.0.len())
            })
            .sum()
    }

    /// Draws everything the model draws, at the level picking reads (the
    /// user's display quality once the window has it), culling nothing:
    /// [`Scene::sync_drawn`] of all of it.
    pub fn sync(&mut self, device: &wgpu::Device, model: &Model, reference: [f64; 3]) {
        let all: Vec<Drawn> = model
            .drawn()
            .map(|(key, mesh, pose)| Drawn {
                key: Arc::new(key.clone()),
                mesh: Arc::clone(mesh),
                level: crate::core::lod::level_of(mesh, model.base),
                base: Arc::clone(mesh),
                pose,
                edges: true,
                sheet: model.is_sheet(key),
                tint: model.tint(key),
            })
            .collect();
        self.set_looks(&model.looks);
        self.sync_drawn(device, &all, reference);
    }

    /// Takes how bodies look, by key: bodies drawn differently from now
    /// are uploaded again at the next [`Scene::sync_drawn`].
    pub fn set_looks(&mut self, looks: &Arc<BTreeMap<BodyKey, Arc<Look>>>) {
        if !Arc::ptr_eq(&self.looks, looks) {
            self.looks = Arc::clone(looks);
        }
    }

    /// Paints `bodies` whole from now on, over their own colours and
    /// under the frame's painted faces ([`DrawList::faces`]). The same
    /// `Arc` again costs nothing while nothing drawn changes.
    pub fn paint_bodies(&mut self, bodies: &Arc<PaintedBodies>) {
        if !Arc::ptr_eq(&self.painted, bodies) {
            self.painted = Arc::clone(bodies);
        }
    }

    /// Draws `glass`'s bodies see-through from the next
    /// [`Scene::sync_drawn`] on, from the buffers they already have. Call
    /// [`Scene::paint_bodies`] before that too: a body both see-through
    /// and painted whole is glass in its paint's colour.
    pub fn set_glass(&mut self, glass: &Arc<crate::core::glass::Glass>) {
        self.see_through = Arc::clone(glass);
    }

    /// How many bodies were ever uploaded: turning X-ray on uploads none.
    pub fn uploads(&self) -> u64 {
        self.uploads
    }

    /// How many times painted bodies were gathered and uploaded.
    pub fn paint_uploads(&self) -> u64 {
        self.paint_uploads
    }

    /// Uploads the bodies of `drawn` (at their levels and looks) that
    /// aren't on the GPU yet, drops those no longer drawn, and places
    /// every occurrence for this frame. A new `reference` uploads the
    /// ghosts again.
    pub fn sync_drawn(&mut self, device: &wgpu::Device, drawn: &[Drawn], reference: [f64; 3]) {
        if reference != self.reference {
            self.ghosts.clear();
            self.ghosts_at = u64::MAX;
            self.deleted.clear();
            self.deleted_at = None;
            self.reference = reference;
        }
        self.placed.clear();
        self.runs.clear();
        let surface = linear(theme::SURFACE);
        // Each body, level and look's run, by its mesh (one per body and
        // level) and look, and how it is drawn: 100,000 occurrences share
        // some thousands.
        let mut run_of: std::collections::HashMap<(*const WireBody, u64, bool, bool), usize> =
            std::collections::HashMap::new();
        let glass = Arc::clone(&self.see_through);
        let any = glass.any();
        for d in drawn {
            let body = &d.mesh;
            let Ok(m) = &body.mesh else { continue };
            let look = self.looks.get(&*d.key).cloned();
            let id = look.as_ref().map_or(0, |l| l.id);
            let inst = Instance::of(&d.pose, m.origin, reference);
            let see_through = any && glass.is(&d.key);
            let tinted = see_through && self.painted.contains_key(&*d.key);
            let run = (Arc::as_ptr(body), id, see_through, tinted);
            let r = match run_of.get(&run) {
                Some(r) => *r,
                None => {
                    run_of.insert(run, self.runs.len());
                    self.runs.push(Run {
                        at: (body.hash.clone(), d.level, id),
                        sheet: d.sheet,
                        see_through,
                        tinted,
                        instances: Vec::new(),
                        plain: Vec::new(),
                        of: Default::default(),
                    });
                    self.runs.len() - 1
                }
            };
            let of = self.placed.len() as u32;
            if d.edges {
                self.runs[r].instances.push(inst);
                self.runs[r].of[0].push(of);
            } else {
                self.runs[r].plain.push(inst);
                self.runs[r].of[1].push(of);
            }
            let base = Arc::clone(&d.base);
            (self.placed).push((Arc::clone(&d.key), r, inst, base, d.tint));
            let at = &self.runs[r].at;
            if self.bodies.contains_key(at) {
                continue;
            }
            let at = at.clone();
            // A plain body is each corner once, its triangles indexed; one
            // with a look is coloured face by face, its translucent faces
            // apart.
            // Every buffer is cut to the device's largest (#1694); a plain
            // body whose corners alone pass it is drawn unindexed.
            let max = self.max_buffer;
            let indexed = (m.corners.len() as u64) * (size_of::<Vertex>() as u64) <= max;
            let (faces, indices, edges, glass) = match look.as_deref() {
                None if indexed => {
                    let corners = corner_vertices(m, surface);
                    (
                        Pieces(vec![(
                            buffer(device, "faces", &corners),
                            corners.len() as u32,
                        )]),
                        Some(index_pieces(device, &m.triangles, max)),
                        edge_vertices(m, [0.0; 3]),
                        None,
                    )
                }
                None => (
                    Pieces::new(
                        device,
                        "faces",
                        &face_vertices(m, [0.0; 3], &m.triangles, surface),
                        3,
                        max,
                    ),
                    None,
                    edge_vertices(m, [0.0; 3]),
                    None,
                ),
                Some(l) => {
                    let [faces, edges, glass, faint] = look_vertices(m, Some(l));
                    let glass = (!glass.is_empty()).then(|| Glass {
                        faces: Pieces::new(device, "glass", &glass, 3, max),
                        edges: Pieces::new(device, "glass edges", &faint, 2, max),
                    });
                    (
                        Pieces::new(device, "faces", &faces, 3, max),
                        None,
                        edges,
                        glass,
                    )
                }
            };
            self.uploads += 1;
            let (mut lo, mut hi) = ([f32::INFINITY; 3], [f32::NEG_INFINITY; 3]);
            for p in &m.positions {
                for k in 0..3 {
                    (lo[k], hi[k]) = (lo[k].min(p[k]), hi[k].max(p[k]));
                }
            }
            let corner = |c: u32| m.positions[m.corners[c as usize].0 as usize];
            let (area, _) = ryucad::render::first_shown(
                (m.triangles.iter()).map(|t| t.map(|c| corner(c).map(f64::from))),
            );
            let first = m.triangles.first().map_or([0.0; 3], |t| corner(t[0]));
            self.bodies.insert(
                at,
                GpuBody {
                    mesh: Arc::clone(body),
                    faces,
                    indices,
                    edges: Pieces::new(device, "edges", &edges, 2, max),
                    open: glass.is_some() || !m.faults.is_empty(),
                    lo,
                    hi,
                    area,
                    first,
                    glass,
                },
            );
        }
        let kept: std::collections::HashSet<&Upload> = self.runs.iter().map(|r| &r.at).collect();
        self.bodies.retain(|at, _| kept.contains(at));
    }

    /// How many bodies are on the GPU, and how many occurrences of them
    /// this frame draws.
    pub fn counts(&self) -> (usize, usize) {
        (self.bodies.len(), self.placed.len())
    }

    /// Uploads a compare's ghosts over the parts the window shows
    /// (`shown`), each face translucent in the ghost colour or, gone from
    /// the working files, the removed one: again whenever the compare or
    /// the parts shown change (#778). Call it after [`Scene::sync`]; with
    /// no compare there are none.
    pub fn sync_ghosts(
        &mut self,
        device: &wgpu::Device,
        compare: Option<&Compare>,
        shown: &[&str],
    ) {
        let Some(c) = compare else {
            self.ghosts.clear();
            self.ghosts_at = u64::MAX;
            return;
        };
        if self.ghosts_at == c.generation
            && self
                .ghosts_over
                .iter()
                .map(String::as_str)
                .eq(shown.iter().copied())
        {
            return;
        }
        self.ghosts.clear();
        self.ghosts_at = c.generation;
        self.ghosts_over = shown.iter().map(|s| (*s).to_owned()).collect();
        let tint = |rgb: [f32; 3]| {
            let mut l = linear(rgb);
            l[3] = GHOST_ALPHA;
            l
        };
        let (ghost, gone) = (
            tint(crate::ui::style::GHOST),
            tint(crate::ui::style::REMOVED),
        );
        for (key, body) in c.ghosts_over(shown) {
            let Ok(m) = &body.mesh else { continue };
            let pose = c.ghost_pose(key);
            let mut faces = Vec::new();
            for f in &m.faces {
                let tris = &m.triangles[f.triangles.0 as usize..f.triangles.1 as usize];
                let name = ryucad::mesh::name_hex(&f.name);
                let color = if c.is_gone(key, &name) { gone } else { ghost };
                faces.extend(face_vertices(m, offset(m, self.reference), tris, color));
            }
            // An occurrence's ghost where it was (issue #109).
            if pose != Pose::IDENTITY {
                place(&mut faces, &pose, self.reference);
            }
            self.ghosts.insert(
                key.clone(),
                GpuBody {
                    mesh: Arc::clone(body),
                    faces: Pieces::new(device, "ghost", &faces, 3, self.max_buffer),
                    indices: None,
                    edges: Pieces::new(device, "ghost edges", &[], 2, self.max_buffer),
                    glass: None,
                    open: true,
                    lo: [0.0; 3],
                    hi: [0.0; 3],
                    area: 0,
                    first: [0.0; 3],
                },
            );
        }
    }

    /// Uploads a chosen delete's ghosts, translucent in the ghost colour
    /// where the delete read them: again whenever another comes. With
    /// none chosen there are none.
    pub fn sync_deleted(&mut self, device: &wgpu::Device, deleted: Option<&Deleted>) {
        let Some(d) = deleted else {
            self.deleted.clear();
            self.deleted_at = None;
            return;
        };
        let at = (d.feature.clone(), d.generation);
        if self.deleted_at.as_ref() == Some(&at) {
            return;
        }
        self.deleted.clear();
        self.deleted_at = Some(at);
        let mut ghost = linear(crate::ui::style::GHOST);
        ghost[3] = GHOST_ALPHA;
        for (key, body) in &d.ghosts {
            let Ok(m) = &body.mesh else { continue };
            let faces = face_vertices(m, offset(m, self.reference), &m.triangles[..], ghost);
            self.deleted.insert(
                key.clone(),
                GpuBody {
                    mesh: Arc::clone(body),
                    faces: Pieces::new(device, "deleted", &faces, 3, self.max_buffer),
                    indices: None,
                    edges: Pieces::new(device, "deleted edges", &[], 2, self.max_buffer),
                    glass: None,
                    open: true,
                    lo: [0.0; 3],
                    hi: [0.0; 3],
                    area: 0,
                    first: [0.0; 3],
                },
            );
        }
    }

    fn target(&mut self, device: &wgpu::Device, size: [u32; 2]) -> &Target {
        if self.target.as_ref().is_none_or(|t| t.size != size) {
            let tex = |label, format, samples, usage, view_formats| {
                device.create_texture(&wgpu::TextureDescriptor {
                    label: Some(label),
                    size: wgpu::Extent3d {
                        width: size[0],
                        height: size[1],
                        depth_or_array_layers: 1,
                    },
                    mip_level_count: 1,
                    sample_count: samples,
                    dimension: wgpu::TextureDimension::D2,
                    format,
                    usage,
                    view_formats,
                })
            };
            let attach = wgpu::TextureUsages::RENDER_ATTACHMENT;
            let plain = wgpu::TextureFormat::Rgba8Unorm;
            let plain_too = [plain];
            let resolved = tex(
                "scene",
                FORMAT,
                1,
                attach | wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_SRC,
                &plain_too,
            );
            let color = (self.samples > 1).then(|| {
                let read = attach | wgpu::TextureUsages::TEXTURE_BINDING;
                tex("scene msaa", FORMAT, self.samples, read, &[]).create_view(&Default::default())
            });
            let depth = tex("scene depth", DEPTH, self.samples, attach, &[])
                .create_view(&Default::default());
            // The transparency targets: multisampled like the scene, so the
            // translucent faces are depth-tested against its depth, and
            // resolved for the composite to read.
            let read = attach | wgpu::TextureUsages::TEXTURE_BINDING;
            let accum_resolved = tex("accum", ACCUM, 1, read, &[]).create_view(&Default::default());
            let reveal_resolved =
                tex("reveal", REVEAL, 1, read, &[]).create_view(&Default::default());
            let multi = |label, format| {
                (self.samples > 1).then(|| {
                    tex(label, format, self.samples, attach, &[]).create_view(&Default::default())
                })
            };
            let crowd = device
                .create_texture(&wgpu::TextureDescriptor {
                    label: Some("crowd"),
                    size: wgpu::Extent3d {
                        width: size[0].div_ceil(4),
                        height: size[1].div_ceil(4),
                        depth_or_array_layers: 1,
                    },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: CROWD,
                    usage: read,
                    view_formats: &[],
                })
                .create_view(&Default::default());
            let reads = |second: &wgpu::TextureView| {
                device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("composite"),
                    layout: &self.composite_layout,
                    entries: &[
                        wgpu::BindGroupEntry {
                            binding: 0,
                            resource: wgpu::BindingResource::TextureView(&accum_resolved),
                        },
                        wgpu::BindGroupEntry {
                            binding: 1,
                            resource: wgpu::BindingResource::TextureView(second),
                        },
                    ],
                })
            };
            let (composite, crowded) = (reads(&reveal_resolved), reads(&crowd));
            self.target = Some(Target {
                size,
                color,
                view: resolved.create_view(&Default::default()),
                shown: resolved.create_view(&wgpu::TextureViewDescriptor {
                    format: Some(plain),
                    ..Default::default()
                }),
                resolved,
                depth,
                depth_cut: None,
                cut_from: None,
                accum: multi("accum msaa", ACCUM),
                accum_resolved,
                reveal: multi("reveal msaa", REVEAL),
                reveal_resolved,
                composite,
                crowd,
                crowded,
            });
        }
        self.target.as_ref().expect("just made")
    }

    /// Cuts the frames drawn from now on with `cut`'s planes (none: as
    /// ever).
    pub fn cut(&mut self, cut: Cut) {
        self.cut = cut;
    }

    /// The colour, linear, of the caps of the `i`th occurrence placed: the
    /// paint of the whole body, `paints` being of its faces, or its own
    /// colour's or its part's (`ryucad::render::cut_colour`).
    fn cut_colour(
        &self,
        i: usize,
        paints: &std::collections::HashMap<&BodyKey, BTreeMap<usize, [f32; 4]>>,
    ) -> [f32; 4] {
        use ryucad::render as r;
        let (key, _, _, base, tint) = &self.placed[i];
        let faces = base.mesh.as_ref().map_or(0, |m| m.faces.len());
        let faced = paints
            .get(&**key)
            .and_then(|on| r::whole_paint((0..faces).map(|f| on.get(&f).copied())));
        faced
            .or_else(|| self.painted.get(&**key).copied())
            .unwrap_or_else(|| {
                let own = self.looks.get(&**key).and_then(|l| l.base.colour);
                linear(r::cut_colour(None, own, *tint))
            })
    }

    /// How far `b`'s box, where `at` puts it, reaches along each section
    /// plane's normal: its least and greatest, positive cut away.
    fn reach<'a>(&'a self, b: &'a GpuBody, at: &Instance) -> impl Iterator<Item = [f64; 2]> + 'a {
        let [x, y, z, t] = at.columns.map(|c| [0, 1, 2].map(|k| f64::from(c[k])));
        self.cut.planes.iter().take(3).map(move |p| {
            let along = |v: [f64; 3]| (0..3).map(|k| v[k] * p.normal[k]).sum::<f64>();
            let axes = [along(x), along(y), along(z)];
            let from = along([0, 1, 2].map(|k| t[k] + self.reference[k] - p.origin_m[k]));
            let mid = (0..3).map(|k| axes[k] * f64::from(b.lo[k] + b.hi[k]) / 2.0);
            let half = (0..3).map(|k| axes[k].abs() * f64::from(b.hi[k] - b.lo[k]) / 2.0);
            let (mid, half) = (from + mid.sum::<f64>(), half.sum::<f64>());
            [mid - half, mid + half]
        })
    }

    /// Whether a section plane passes through `b` there: only such a solid
    /// has a cap.
    fn crosses(&self, b: &GpuBody, at: &Instance) -> bool {
        self.reach(b, at).any(|[lo, hi]| lo <= 0.0 && hi >= 0.0)
    }

    /// Whether the section planes leave nothing of `b` there, but perhaps
    /// a face lying in one: its edges go too.
    fn cut_away(&self, b: &GpuBody, at: &Instance) -> bool {
        self.reach(b, at).any(|[lo, _]| lo > -IN_PLANE)
    }

    /// Draws `list` into the scene's texture, `size` pixels big (shrunk
    /// to fit the device's largest texture: [`fit_texture`]), and returns
    /// a view of it to show in egui, which stretches it over the viewport.
    pub fn render(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        size: [u32; 2],
        list: &DrawList,
    ) -> &wgpu::TextureView {
        let size = fit_texture(size, device.limits().max_texture_dimension_2d);
        let r = list.reference;
        let cutting = !self.cut.planes.is_empty();
        let mut planes = [[0.0f32; 4]; 3];
        for (k, p) in self.cut.planes.iter().take(3).enumerate() {
            let w = -(0..3)
                .map(|i| p.normal[i] * (p.origin_m[i] - r[i]))
                .sum::<f64>();
            planes[k] = [
                p.normal[0] as f32,
                p.normal[1] as f32,
                p.normal[2] as f32,
                w as f32,
            ];
        }
        let rel = |v: [f64; 3]| [0, 1, 2].map(|i| (v[i] - r[i]) as f32);
        let eye = rel(self.cut.eye);
        let f = self.cut.forward.map(|x| x as f32);
        // Glass's lines are light over a dark background.
        let bg = linear(list.background);
        let line = match 0.2126 * bg[0] + 0.7152 * bg[1] + 0.0722 * bg[2] < 0.18 {
            true => (
                ryucad::render::XRAY_LINE_LIGHT,
                ryucad::render::XRAY_INSIDE_LIGHT,
            ),
            false => {
                let [r, g, b, _] = linear(ryucad::render::EDGE);
                ([r, g, b], ryucad::render::XRAY_INSIDE)
            }
        };
        let u = Uniforms {
            matrix: list.matrix,
            light: [list.light[0], list.light[1], list.light[2], 0.0],
            flags: [1e-3, list.perspective[0], list.perspective[1], 0.0],
            planes,
            eye: [eye[0], eye[1], eye[2], self.cut.planes.len().min(3) as f32],
            forward: [f[0], f[1], f[2], f32::from(u8::from(self.cut.perspective))],
            xray_line: [line.0[0], line.0[1], line.0[2], line.1],
        };
        queue.write_buffer(&self.uniforms, 0, bytemuck::bytes_of(&u));
        self.target(device, size);
        if cutting && self.target.as_ref().is_some_and(|t| t.depth_cut.is_none()) {
            let view = device
                .create_texture(&wgpu::TextureDescriptor {
                    label: Some("scene depth and caps"),
                    size: wgpu::Extent3d {
                        width: size[0],
                        height: size[1],
                        depth_or_array_layers: 1,
                    },
                    mip_level_count: 1,
                    sample_count: self.samples,
                    dimension: wgpu::TextureDimension::D2,
                    format: DEPTH_CUT,
                    usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
                    view_formats: &[],
                })
                .create_view(&Default::default());
            let copy = (self.samples == 1).then(|| {
                device.create_texture(&wgpu::TextureDescriptor {
                    label: Some("scene to line"),
                    size: wgpu::Extent3d {
                        width: size[0],
                        height: size[1],
                        depth_or_array_layers: 1,
                    },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: FORMAT,
                    usage: wgpu::TextureUsages::COPY_DST | wgpu::TextureUsages::TEXTURE_BINDING,
                    view_formats: &[],
                })
            });
            let copied = copy.as_ref().map(|c| c.create_view(&Default::default()));
            let t = self.target.as_mut().expect("made above");
            let from = (copied.as_ref().or(t.color.as_ref())).expect("one of them");
            let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("cut lines"),
                layout: &self.cut_lines.1,
                entries: &[wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(from),
                }],
            });
            t.cut_from = Some((bind, copy));
            t.depth_cut = Some(view);
        }
        let pipes = if cutting { &self.cutting } else { &self.plain };
        // Every occurrence of a body together, run by run, in one instance
        // buffer, made again only when it changes.
        // Each run's occurrences drawn with edges first, then those
        // without: its faces are drawn at all of them, its edges at the
        // first.
        let mut runs: Vec<(&GpuBody, core::ops::Range<u32>, bool)> = Vec::new();
        let mut edged: Vec<core::ops::Range<u32>> = Vec::new();
        // The see-through ones, drawn after everything solid, each with
        // the occurrences its lines are drawn at.
        let mut clear: Vec<(&GpuBody, &Run, core::ops::Range<u32>, core::ops::Range<u32>)> =
            Vec::new();
        let mut all = Vec::with_capacity(self.placed.len());
        // Which of `placed` each is: only the caps' colours ask.
        let mut of: Vec<u32> = Vec::new();
        for run in &self.runs {
            let Some(b) = self.bodies.get(&run.at) else {
                continue;
            };
            let n = all.len() as u32;
            let mut add = |some: &[Instance], places: &[u32]| {
                if !cutting {
                    all.extend_from_slice(some);
                }
                for (i, at) in some.iter().zip(places).filter(|_| cutting) {
                    if !self.cut_away(b, i) {
                        all.push(*i);
                        of.push(*at);
                    }
                }
                all.len() as u32
            };
            let with_edges = n..add(&run.instances, &run.of[0]);
            add(&run.plain, &run.of[1]);
            if run.see_through {
                clear.push((b, run, n..all.len() as u32, with_edges));
                continue;
            }
            edged.push(with_edges);
            runs.push((b, n..all.len() as u32, run.sheet));
        }
        let moved = self.instances.as_ref().is_none_or(|(was, _)| *was != all);
        if moved {
            let buffer = instances(device, "occurrences", &all);
            self.instances = Some((all, buffer));
        }
        let all = &self.instances.as_ref().expect("made above").0;
        // The bodies painted whole: gathered again only when they, or what
        // is drawn and where, change (#2428).
        if self.painted.is_empty() {
            self.whole = None;
        } else if moved
            || self.whole.as_ref().is_none_or(|w| {
                !Arc::ptr_eq(&w.of, &self.painted)
                    || !(w.runs.iter().map(|(at, n)| (at, *n)))
                        .eq(self.runs.iter().map(|r| (&r.at, r.len())))
            })
        {
            self.whole = Some(gather(device, &self.painted, &self.placed, &self.runs));
            self.paint_uploads += 1;
        }
        // How strong each see-through occurrence's lines are.
        if !clear.is_empty() && list.edges {
            let mut own = vec![1.0f32; all.len()];
            for (b, _, _, at) in &clear {
                for i in at.clone() {
                    own[i as usize] = strength(&list.matrix, &all[i as usize], b, size);
                }
            }
            match &self.strengths {
                Some((was, _)) if *was == own => {}
                Some((was, buffer)) if was.len() == own.len() => {
                    queue.write_buffer(buffer, 0, bytemuck::cast_slice(&own));
                    self.strengths.as_mut().expect("matched").0 = own;
                }
                _ => {
                    let buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                        label: Some("strengths"),
                        contents: bytemuck::cast_slice(&own),
                        usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                    });
                    self.strengths = Some((own, buffer));
                }
            }
        }
        let glassy = runs.iter().any(|(b, ..)| b.glass.is_some()) || !list.glass.is_empty();
        let placed = &self.instances.as_ref().expect("made above").1;
        // The painted faces, all in one buffer, each drawn at its
        // occurrence: the same positions and matrix as the face itself, so
        // the same depths.
        // In as many buffers as the device's largest needs: a whole
        // selected body may be painted (#1694).
        let per = per_buffer(size_of::<Vertex>(), 3, self.max_buffer);
        let mut painted: Vec<Vec<Vertex>> = vec![Vec::new()];
        let mut paint_runs: Vec<(usize, core::ops::Range<u32>, u32, bool)> = Vec::new();
        // Those drawn as denser glass, after everything solid.
        let mut dense_runs = Vec::new();
        let mut paint_at = Vec::new();
        let placed_at: std::collections::HashMap<&BodyKey, usize> = match list.faces.is_empty() {
            true => Default::default(),
            false => (self.placed.iter().enumerate())
                .map(|(i, p)| (&*p.0, i))
                .collect(),
        };
        for (key, face, color) in list.faces {
            let Some((_, r, inst, base, _)) = placed_at.get(key).map(|i| &self.placed[*i]) else {
                continue;
            };
            let Some(b) = self.bodies.get(&self.runs[*r].at) else {
                continue;
            };
            let Ok(m) = &b.mesh.mesh else { continue };
            // Faces are counted in the base mesh; the level drawn may
            // leave out another faulted face, so find it by name.
            let f = match &base.mesh {
                Ok(bm) if !Arc::ptr_eq(base, &b.mesh) => bm
                    .faces
                    .get(*face)
                    .and_then(|bf| m.faces.iter().find(|f| f.name == bf.name)),
                _ => m.faces.get(*face),
            };
            let Some(f) = f else {
                continue;
            };
            let tris = &m.triangles[f.triangles.0 as usize..f.triangles.1 as usize];
            let dense = self.runs[*r].see_through && color[3] < 1.0;
            let mut color = *color;
            if dense {
                // Straight on, `fs_xray` thins it to the alpha asked.
                color[3] /= ryucad::render::XRAY_FACE * ryucad::render::XRAY_RIM[0];
            }
            let vs = face_vertices(m, [0.0; 3], tris, color);
            let sheet = self.runs[*r].sheet;
            for p in pieces(vs.len(), size_of::<Vertex>(), 3, self.max_buffer) {
                if p.is_empty() {
                    continue;
                }
                if painted.last().expect("never empty").len() + p.len() > per {
                    painted.push(Vec::new());
                }
                let k = painted.len() - 1;
                let start = painted[k].len() as u32;
                painted[k].extend_from_slice(&vs[p]);
                let end = painted[k].len() as u32;
                let at = paint_at.len() as u32;
                match dense {
                    true => dense_runs.push((k, start..end, at)),
                    false => paint_runs.push((k, start..end, at, sheet)),
                }
            }
            paint_at.push(*inst);
        }
        let paint = (!paint_at.is_empty()).then(|| {
            (
                painted
                    .iter()
                    .map(|p| buffer(device, "painted", p))
                    .collect::<Vec<_>>(),
                instances(device, "painted at", &paint_at),
            )
        });
        let marks: Vec<Vertex> = list
            .overlay
            .iter()
            .map(|(p, c)| Vertex {
                pos: [0, 1, 2].map(|k| (p[k] - self.reference[k]) as f32),
                normal: [0.0; 3],
                color: linear(*c),
            })
            .collect();
        let marked = (!marks.is_empty()).then(|| buffer(device, "marks", &marks));
        let glass: Vec<Vertex> = list
            .glass
            .iter()
            .map(|(p, c)| {
                let l = linear([c[0], c[1], c[2]]);
                Vertex {
                    pos: [0, 1, 2].map(|k| (p[k] - self.reference[k]) as f32),
                    normal: [0.0; 3],
                    color: [l[0], l[1], l[2], c[3]],
                }
            })
            .collect();
        let glazed = (!glass.is_empty()).then(|| buffer(device, "glass marks", &glass));
        // The caps, a solid at a time, in the order they show where they
        // overlap; then the bodies that aren't closed, a run at a time.
        // Each occurrence's place, and its caps' colour and number.
        let mut capped: Vec<(&GpuBody, core::ops::Range<u32>)> = Vec::new();
        let mut opened = Vec::new();
        let caps = cutting.then(|| {
            let mut crossed: Vec<_> = (runs.iter())
                .filter(|(b, _, sheet)| !sheet && !b.open)
                .flat_map(|(b, r, _)| r.clone().map(move |i| (*b, i)))
                .filter(|(b, i)| self.crosses(b, &all[*i as usize]))
                .collect();
            crossed.sort_by_cached_key(|(b, i)| {
                let at = all[*i as usize].columns;
                let first = [0, 1, 2].map(|k| {
                    let turned = (0..3).map(|c| f64::from(at[c][k] * b.first[c]));
                    f64::from(at[3][k]) + self.reference[k] + turned.sum::<f64>()
                });
                (b.area, ryucad::render::first_shown_at(first))
            });
            let mut paints: std::collections::HashMap<&BodyKey, BTreeMap<usize, [f32; 4]>> =
                Default::default();
            for (key, face, c) in list.faces {
                paints.entry(key).or_default().insert(*face, *c);
            }
            let (mut at, mut cuts) = (Vec::new(), Vec::new());
            let mut add = |i: u32| {
                let number = (at.len() % CAPS_APART * 3) as f32;
                let [r, g, b, _] = self.cut_colour(of[i as usize] as usize, &paints);
                at.push(all[i as usize]);
                cuts.push([r, g, b, number]);
                at.len() as u32
            };
            for (b, i) in crossed {
                let end = add(i);
                capped.push((b, end - 1..end));
            }
            for (b, r, _) in runs.iter().filter(|(b, _, sheet)| !sheet && b.open) {
                for i in r.clone() {
                    let end = add(i);
                    opened.push((*b, end - 1..end));
                }
            }
            if cuts.is_empty() {
                cuts.push([0.0; 4]);
            }
            let colours = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("cut colours"),
                contents: bytemuck::cast_slice(&cuts),
                usage: wgpu::BufferUsages::VERTEX,
            });
            (instances(device, "cut at", &at), colours)
        });
        let t = self.target.as_ref().expect("made above");
        let depth = match (&t.depth_cut, cutting) {
            (Some(d), true) => d,
            _ => &t.depth,
        };
        let keep = if glassy || !clear.is_empty() {
            wgpu::StoreOp::Store
        } else {
            wgpu::StoreOp::Discard
        };
        let mut enc = device.create_command_encoder(&Default::default());
        {
            let bg = linear(list.background);
            let (view, resolve) = match &t.color {
                Some(msaa) => (msaa, Some(&t.view)),
                None => (&t.view, None),
            };
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("scene"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view,
                    depth_slice: None,
                    resolve_target: resolve,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color {
                            r: f64::from(bg[0]),
                            g: f64::from(bg[1]),
                            b: f64::from(bg[2]),
                            a: 1.0,
                        }),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: depth,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(1.0),
                        // Translucent faces are tested against it after.
                        store: keep,
                    }),
                    stencil_ops: cutting.then_some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(EVEN),
                        store: keep,
                    }),
                }),
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_bind_group(0, &self.bind, &[]);
            if let (Some(cut), Some((at, colours))) = (&pipes.cut, &caps) {
                pass.set_vertex_buffer(1, at.slice(..));
                pass.set_vertex_buffer(2, colours.slice(..));
                for (b, i) in &capped {
                    let of = [
                        (&cut.count, 0),
                        (&cut.caps, CAP | EVEN),
                        (&cut.forget, EVEN),
                    ];
                    for (pipe, reference) in of {
                        pass.set_pipeline(pipe);
                        pass.set_stencil_reference(reference);
                        b.draw_faces(&mut pass, i.clone());
                    }
                }
            }
            pass.set_vertex_buffer(1, placed.slice(..));
            // Solids' faces, then sheets' both ways round; while planes
            // cut, those of bodies that aren't closed by themselves.
            pass.set_stencil_reference(0);
            let cutting = pipes.cut.is_some();
            for (pipe, sheets) in [(&pipes.faces, false), (&pipes.sheets, true)] {
                pass.set_pipeline(pipe);
                for (b, r, _) in runs.iter().filter(|(.., s)| *s == sheets) {
                    if sheets || !cutting || !b.open {
                        b.draw_faces(&mut pass, r.clone());
                    }
                }
            }
            if let (Some(cut), Some((at, colours))) = (&pipes.cut, &caps) {
                pass.set_pipeline(&cut.open);
                pass.set_stencil_reference(CAP);
                pass.set_vertex_buffer(1, at.slice(..));
                pass.set_vertex_buffer(2, colours.slice(..));
                for (b, i) in &opened {
                    b.draw_faces(&mut pass, i.clone());
                }
                pass.set_stencil_reference(0);
                pass.set_vertex_buffer(1, placed.slice(..));
            }
            // Whole bodies painted, translucent faces too: paint is opaque.
            if let Some(w) = &self.whole {
                pass.set_vertex_buffer(1, w.at.slice(..));
                pass.set_vertex_buffer(2, w.colours.slice(..));
                for (pipe, sheets) in [(&pipes.whole, false), (&pipes.sheet_whole, true)] {
                    pass.set_pipeline(pipe);
                    for (i, at) in &w.draws {
                        let run = &self.runs[*i];
                        if run.see_through {
                            continue;
                        }
                        let Some(b) = self.bodies.get(&run.at).filter(|_| run.sheet == sheets)
                        else {
                            continue;
                        };
                        b.draw_faces(&mut pass, at.clone());
                        if let Some(g) = &b.glass {
                            g.faces.draw(&mut pass, at.clone());
                        }
                    }
                }
            }
            if let Some((ps, at)) = &paint {
                pass.set_vertex_buffer(1, at.slice(..));
                for (pipe, sheets) in [(&pipes.paint, false), (&pipes.sheet_paint, true)] {
                    pass.set_pipeline(pipe);
                    for (k, r, i, _) in paint_runs.iter().filter(|(.., s)| *s == sheets) {
                        pass.set_vertex_buffer(0, ps[*k].slice(..));
                        pass.draw(r.clone(), *i..*i + 1);
                    }
                }
            }
            if list.edges {
                pass.set_pipeline(&pipes.lines);
                pass.set_vertex_buffer(1, placed.slice(..));
                for ((b, ..), r) in runs.iter().zip(&edged) {
                    if !r.is_empty() {
                        b.edges.draw(&mut pass, r.clone());
                    }
                }
            }
            pass.set_vertex_buffer(1, self.identity.slice(..));
            if !self.ghosts.is_empty() || !self.deleted.is_empty() {
                pass.set_pipeline(&pipes.ghost);
                for b in self.ghosts.values().chain(self.deleted.values()) {
                    b.faces.draw(&mut pass, 0..1);
                }
            }
            if let Some(m) = &marked {
                pass.set_pipeline(&pipes.marks);
                pass.set_vertex_buffer(0, m.slice(..));
                pass.draw(0..marks.len() as u32, 0..1);
            }
        }
        if !capped.is_empty() || !opened.is_empty() {
            let (from, copy) = t.cut_from.as_ref().expect("made with the stencil");
            if let Some(copy) = copy {
                let all = t.resolved.size();
                enc.copy_texture_to_texture(t.resolved.as_image_copy(), copy.as_image_copy(), all);
            }
            lay(&mut enc, &t.view, &self.cut_lines.0, from);
        }
        if glassy {
            // The translucent faces and their edges, accumulated...
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("translucent"),
                color_attachments: &[
                    attach(&t.accum, &t.accum_resolved, wgpu::Color::TRANSPARENT),
                    attach(&t.reveal, &t.reveal_resolved, wgpu::Color::WHITE),
                ],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: depth,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Load,
                        store: match clear.is_empty() {
                            true => wgpu::StoreOp::Discard,
                            false => wgpu::StoreOp::Store,
                        },
                    }),
                    stencil_ops: cutting.then_some(wgpu::Operations {
                        load: wgpu::LoadOp::Load,
                        store: match clear.is_empty() {
                            true => wgpu::StoreOp::Discard,
                            false => wgpu::StoreOp::Store,
                        },
                    }),
                }),
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_bind_group(0, &self.bind, &[]);
            pass.set_stencil_reference(0);
            pass.set_vertex_buffer(1, placed.slice(..));
            pass.set_pipeline(&pipes.glass);
            for (b, r, _) in &runs {
                if let Some(g) = &b.glass {
                    g.faces.draw(&mut pass, r.clone());
                }
            }
            if let Some(g) = &glazed {
                pass.set_pipeline(&pipes.glass_marks);
                pass.set_vertex_buffer(0, g.slice(..));
                pass.set_vertex_buffer(1, self.identity.slice(..));
                pass.draw(0..glass.len() as u32, 0..1);
                pass.set_vertex_buffer(1, placed.slice(..));
            }
            if list.edges {
                pass.set_pipeline(&pipes.glass_lines);
                for (b, r, _) in &runs {
                    if let Some(g) = b.glass.as_ref().filter(|g| g.edges.count() > 0) {
                        g.edges.draw(&mut pass, r.clone());
                    }
                }
            }
            drop(pass);
            // ...then laid over the scene.
            lay_over(&mut enc, t, &self.composite);
        }
        if !clear.is_empty() {
            // See-through bodies' faces, against the solid ones' depth:
            // apart from the faces above, so that these alone are held to
            // the most they may cover.
            let x = &pipes.xray;
            let tested = |store| {
                Some(wgpu::RenderPassDepthStencilAttachment {
                    view: depth,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Load,
                        store,
                    }),
                    stencil_ops: cutting.then_some(wgpu::Operations {
                        load: wgpu::LoadOp::Load,
                        store,
                    }),
                })
            };
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("see-through faces"),
                color_attachments: &[
                    attach(&t.accum, &t.accum_resolved, wgpu::Color::TRANSPARENT),
                    attach(&t.reveal, &t.reveal_resolved, wgpu::Color::WHITE),
                ],
                depth_stencil_attachment: tested(wgpu::StoreOp::Store),
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_bind_group(0, &self.bind, &[]);
            pass.set_stencil_reference(0);
            pass.set_vertex_buffer(1, placed.slice(..));
            for (pipe, sheets) in [(&x.faces, false), (&x.sheets, true)] {
                pass.set_pipeline(pipe);
                for (b, run, r, _) in &clear {
                    if run.sheet == sheets && !run.tinted {
                        b.draw_every_face(&mut pass, r.clone());
                    }
                }
            }
            if let Some(w) = &self.whole {
                pass.set_vertex_buffer(1, w.at.slice(..));
                pass.set_vertex_buffer(2, w.colours.slice(..));
                for (pipe, sheets) in [(&x.whole, false), (&x.sheet_whole, true)] {
                    pass.set_pipeline(pipe);
                    for (i, at) in &w.draws {
                        let run = &self.runs[*i];
                        if run.tinted
                            && run.sheet == sheets
                            && let Some(b) = self.bodies.get(&run.at)
                        {
                            b.draw_every_face(&mut pass, at.clone());
                        }
                    }
                }
            }
            if let Some((ps, at)) = paint.as_ref().filter(|_| !dense_runs.is_empty()) {
                pass.set_pipeline(&x.dense);
                pass.set_vertex_buffer(1, at.slice(..));
                for (k, r, i) in &dense_runs {
                    pass.set_vertex_buffer(0, ps[*k].slice(..));
                    pass.draw(r.clone(), *i..*i + 1);
                }
            }
            drop(pass);
            lay_over(&mut enc, t, &self.xray_faces);
            if list.edges {
                // Their lines: every one that no solid hides, faint; then
                // the faces' own depth, and over them the lines in front
                // of it.
                let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("see-through lines"),
                    color_attachments: &[attach(
                        &t.accum,
                        &t.accum_resolved,
                        wgpu::Color::TRANSPARENT,
                    )],
                    depth_stencil_attachment: tested(wgpu::StoreOp::Discard),
                    timestamp_writes: None,
                    occlusion_query_set: None,
                    multiview_mask: None,
                });
                pass.set_bind_group(0, &self.bind, &[]);
                pass.set_stencil_reference(0);
                pass.set_vertex_buffer(1, placed.slice(..));
                let strengths = &self.strengths.as_ref().expect("made above").1;
                pass.set_vertex_buffer(2, strengths.slice(..));
                let lines = |pass: &mut wgpu::RenderPass<'_>, pipe| {
                    pass.set_pipeline(pipe);
                    for (b, _, _, at) in clear.iter().filter(|(.., at)| !at.is_empty()) {
                        b.edges.draw(pass, at.clone());
                        if let Some(g) = &b.glass {
                            g.edges.draw(pass, at.clone());
                        }
                    }
                };
                lines(&mut pass, &x.inside);
                for (pipe, sheets) in [(&x.depth, false), (&x.sheet_depth, true)] {
                    pass.set_pipeline(pipe);
                    for (b, _, r, _) in clear.iter().filter(|(_, r, ..)| r.sheet == sheets) {
                        b.draw_every_face(&mut pass, r.clone());
                    }
                }
                lines(&mut pass, &x.front);
                drop(pass);
                lay(&mut enc, &t.crowd, &self.xray_crowd, &t.composite);
                lay(&mut enc, &t.view, &self.xray_lines, &t.crowded);
            }
        }
        queue.submit([enc.finish()]);
        &self.target.as_ref().expect("made above").shown
    }

    /// The last frame's pixels, RGBA in rows top to bottom: for tests and
    /// the smoke run.
    pub fn read_pixels(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
    ) -> Option<(u32, u32, Vec<u8>)> {
        let t = self.target.as_ref()?;
        let [w, h] = t.size;
        let row = (w * 4).div_ceil(256) * 256;
        let buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("readback"),
            size: u64::from(row * h),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut enc = device.create_command_encoder(&Default::default());
        enc.copy_texture_to_buffer(
            t.resolved.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &buf,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(row),
                    rows_per_image: Some(h),
                },
            },
            wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
        );
        queue.submit([enc.finish()]);
        let slice = buf.slice(..);
        slice.map_async(wgpu::MapMode::Read, |_| {});
        device.poll(wgpu::PollType::wait_indefinitely()).ok()?;
        let data = slice.get_mapped_range().ok()?;
        let mut out = Vec::with_capacity((w * h * 4) as usize);
        for y in 0..h {
            let start = (y * row) as usize;
            out.extend_from_slice(&data[start..start + (w * 4) as usize]);
        }
        Some((w, h, out))
    }
}

/// Lays what the transparency targets hold over the scene with `pipe`.
fn lay_over(enc: &mut wgpu::CommandEncoder, t: &Target, pipe: &wgpu::RenderPipeline) {
    lay(enc, &t.view, pipe, &t.composite);
}

/// How strong the lines of see-through `b` at `at` are
/// ([`ryucad::render::xray_strength`]), in a picture `size` pixels big.
fn strength(matrix: &[[f32; 4]; 4], at: &Instance, b: &GpuBody, size: [u32; 2]) -> f32 {
    let times = |m: &[[f32; 4]; 4], p: [f32; 4]| {
        [0, 1, 2, 3].map(|r| (0..4).map(|c| m[c][r] * p[c]).sum::<f32>())
    };
    let corners = std::array::from_fn(|i| {
        let p = [0, 1, 2].map(|k| if i >> k & 1 == 0 { b.lo[k] } else { b.hi[k] });
        let c = times(matrix, times(&at.columns, [p[0], p[1], p[2], 1.0]));
        let pixel = |k: usize| c[k] / c[3] * size[k] as f32 / 2.0;
        (c[3] > 0.0).then(|| [pixel(0), pixel(1)])
    });
    ryucad::render::xray_strength(corners, size[1] as f32)
}

/// Lays what `pipe` makes of `from` over what `view` holds.
fn lay(
    enc: &mut wgpu::CommandEncoder,
    view: &wgpu::TextureView,
    pipe: &wgpu::RenderPipeline,
    from: &wgpu::BindGroup,
) {
    let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: Some("composite"),
        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
            view,
            depth_slice: None,
            resolve_target: None,
            ops: wgpu::Operations {
                load: wgpu::LoadOp::Load,
                store: wgpu::StoreOp::Store,
            },
        })],
        depth_stencil_attachment: None,
        timestamp_writes: None,
        occlusion_query_set: None,
        multiview_mask: None,
    });
    pass.set_pipeline(pipe);
    pass.set_bind_group(0, from, &[]);
    pass.draw(0..3, 0..1);
}

/// A transparency target cleared to `clear`: drawn multisampled and
/// resolved when `ms` is there, else drawn as it is.
fn attach<'a>(
    ms: &'a Option<wgpu::TextureView>,
    resolved: &'a wgpu::TextureView,
    clear: wgpu::Color,
) -> Option<wgpu::RenderPassColorAttachment<'a>> {
    let (view, resolve_target) = match ms {
        Some(m) => (m, Some(resolved)),
        None => (resolved, None),
    };
    Some(wgpu::RenderPassColorAttachment {
        view,
        depth_slice: None,
        resolve_target,
        ops: wgpu::Operations {
            load: wgpu::LoadOp::Clear(clear),
            store: wgpu::StoreOp::Store,
        },
    })
}

/// A device for drawing without a window: tests and the smoke run. The
/// window's choice ([`crate::ui::platform::choose`]): an adapter the scene
/// can use, hardware first, software ones (lavapipe, WARP) included;
/// `None` when the machine has none.
pub fn headless() -> Option<(wgpu::Adapter, wgpu::Device, wgpu::Queue)> {
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
    let adapters = pollster::block_on(instance.enumerate_adapters(wgpu::Backends::all()));
    let adapter = crate::ui::platform::choose(&adapters, None).ok()?;
    let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        label: Some("ryucad-app headless"),
        required_limits: wgpu::Limits::downlevel_defaults(),
        ..Default::default()
    }))
    .ok()?;
    Some((adapter, device, queue))
}

#[cfg(test)]
mod tests {
    use super::{Vertex, fit_texture, linear, per_buffer, pieces, shader};

    #[test]
    fn the_shader_takes_a_sheets_back_colour_and_tint() {
        let s = shader();
        assert!(!s.contains("SHEET_BACK_RGB") && !s.contains("SHEET_TINT_K"));
        let b = linear(ryucad::render::SHEET_BACK);
        assert!(s.contains(&format!("vec3<f32>({:?}, {:?}, {:?})", b[0], b[1], b[2])));
        assert!(s.contains("mix(c, vec3<f32>("));
    }

    /// #1694: a coloured body of 2,298,325 triangles is 6,894,975
    /// vertices of 40 bytes, 275,799,000 bytes against wgpu's 256 MiB.
    /// Cut to the limit, it is two buffers of whole triangles, none past
    /// it, together every vertex once and in order.
    #[test]
    #[allow(clippy::single_range_in_vec_init)]
    fn a_body_past_the_largest_buffer_is_cut_into_whole_triangles() {
        const MIB256: u64 = 268_435_456;
        let v = size_of::<Vertex>();
        assert_eq!(v, 40);
        let len = 2_298_325 * 3;
        let ps = pieces(len, v, 3, MIB256);
        assert_eq!(ps.len(), 2, "{ps:?}");
        let mut next = 0;
        for p in &ps {
            assert_eq!(p.start, next, "in order, nothing skipped");
            assert_eq!(p.len() % 3, 0, "whole triangles: {p:?}");
            assert!((p.len() * v) as u64 <= MIB256, "{p:?}");
            next = p.end;
        }
        assert_eq!(next, len);
        // Lines in whole pairs, and indices (12 bytes a triangle) too.
        for (size, group) in [(v, 2), (12, 1)] {
            for p in pieces(10_000_001, size, group, MIB256 / 64) {
                assert!(p.len() % group == 0 || p.end == 10_000_001);
                assert!((p.len() * size) as u64 <= MIB256 / 64);
            }
        }
        // Within the limit, or empty: one buffer.
        assert_eq!(pieces(36, v, 3, MIB256), vec![0..36]);
        assert_eq!(pieces(0, v, 3, MIB256), vec![0..0]);
        // A limit smaller than one triangle still makes progress.
        assert_eq!(per_buffer(v, 3, 1), 3);
        assert_eq!(pieces(7, v, 3, 1).len(), 3);
    }

    /// Smoothed only where every target can be: a card that can't draw
    /// or resolve one of them gets one sample a pixel.
    #[test]
    fn a_card_that_cannot_smooth_every_target_smooths_none() {
        use super::{ACCUM, DEPTH_CUT, FORMAT, REVEAL, samples_of};
        use eframe::wgpu::TextureFormatFeatureFlags as F;
        let all = F::MULTISAMPLE_X4 | F::MULTISAMPLE_RESOLVE;
        assert_eq!(samples_of(|_| all), 4);
        assert_eq!(samples_of(|_| F::empty()), 1);
        for f in [FORMAT, DEPTH_CUT, ACCUM, REVEAL] {
            let but = |lost: F| samples_of(|g| if g == f { all - lost } else { all });
            assert_eq!(but(F::MULTISAMPLE_X4), 1, "{f:?}");
            let read = f == ACCUM || f == REVEAL;
            assert_eq!(
                but(F::MULTISAMPLE_RESOLVE),
                if read { 1 } else { 4 },
                "{f:?}"
            );
        }
    }

    #[test]
    fn a_texture_past_the_limit_shrinks_keeping_its_proportions() {
        // #489: 9746 px across on an 8192 limit.
        assert_eq!(fit_texture([9746, 6304], 8192), [8192, 5298]);
        assert_eq!(fit_texture([4000, 20000], 8192), [1638, 8192]);
        // Within the limit, or exactly at it: as asked.
        assert_eq!(fit_texture([1942, 1256], 8192), [1942, 1256]);
        assert_eq!(fit_texture([8192, 8192], 8192), [8192, 8192]);
        // Never nothing, even for a sliver or an empty viewport.
        assert_eq!(fit_texture([0, 0], 8192), [1, 1]);
        assert_eq!(fit_texture([100_000, 1], 8192), [8192, 1]);
    }
}
