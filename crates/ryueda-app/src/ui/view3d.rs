//! The 3D tile's drawing (ryueda 19.F, design 1361): ryucad-app's scene
//! pass (ui/scene.rs) cut down to a board. Into an offscreen target
//! registered with egui, as the Board tile's:
//!
//! 1. the opaque pass: the board's walls and stackup bands and every
//!    opaque part's meshes, instanced by key, depth-tested and lit; then
//!    each face of the board: its rings' fans into the stencil (winding,
//!    as the Board pass's: [`crate::ui::board`]), and a quad over the
//!    board's box textured by the Board pass where the stencil is
//!    nonzero, which clears it again; a board made translucent comes
//!    after the parts instead, blended over them back to front: the far
//!    face, the walls away from the eye, those toward it, the near face;
//! 2. weighted blended order-independent transparency for placeholders
//!    (hatched), ghosts and translucent looks;
//! 3. the translucent pass composited over the resolved frame; for those
//!    beyond a translucent board, both before the board is drawn.
//!
//! The faces' textures are the Board pass's, drawn by a [`Gpu`] per side
//! with a frame fitted to the board's box and the side's skin
//! ([`crate::core::view3d::skin`]), again only when their key changes.

use crate::core::view3d::{
    Board3d, Dnp, GHOST_ALPHA, MeshDraw, Orbit, PLACEHOLDER, PLACEHOLDER_ALPHA, SKIN_LAYERS,
    Shown3d, View,
};
use crate::core::window::Window;
use crate::ui::board::{Frame, Gpu, fit_texture, linear};
use eframe::egui;
use eframe::egui_wgpu::RenderState;
use eframe::wgpu;
use std::collections::BTreeMap;
use std::sync::Arc;
use wgpu::util::DeviceExt;

use crate::ui::plain::{self, SRGB as FORMAT};
/// Depth, and the stencil the faces are cut by.
const DEPTH: wgpu::TextureFormat = wgpu::TextureFormat::Depth24PlusStencil8;
const ACCUM: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;
const REVEAL: wgpu::TextureFormat = wgpu::TextureFormat::R8Unorm;

const SHADER: &str = r#"
struct U { m: mat4x4<f32>, light: vec4<f32>, eye: vec4<f32> };
@group(0) @binding(0) var<uniform> u: U;

struct VIn {
    @location(0) p: vec3<f32>,
    @location(1) n: vec3<f32>,
    @location(2) c: vec4<f32>,
    @location(3) m0: vec4<f32>,
    @location(4) m1: vec4<f32>,
    @location(5) m2: vec4<f32>,
    @location(6) m3: vec4<f32>,
    @location(7) tint: vec4<f32>,
    @location(8) opacity: vec4<f32>,
};
struct VOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) n: vec3<f32>,
    @location(1) c: vec4<f32>,
    @location(2) w: vec3<f32>,
};

@vertex fn vs(v: VIn) -> VOut {
    let m = mat4x4<f32>(v.m0, v.m1, v.m2, v.m3);
    let w = m * vec4<f32>(v.p, 1.0);
    var o: VOut;
    o.clip = u.m * w;
    o.w = w.xyz;
    o.n = (m * vec4<f32>(v.n, 0.0)).xyz;
    o.c = vec4<f32>(mix(v.c.rgb, v.tint.rgb, v.tint.a), v.c.a * v.opacity.x);
    return o;
}

// Lit from the eye, both sides alike: a bottom part's mirrored meshes
// and a placeholder's walls face either way.
fn shade(i: VOut) -> vec3<f32> {
    let n = normalize(i.n);
    return i.c.rgb * (0.35 + 0.65 * abs(dot(n, u.light.xyz)));
}

@fragment fn fs(i: VOut) -> @location(0) vec4<f32> {
    return vec4<f32>(shade(i), 1.0);
}

// A translucent board's walls: those facing away from the eye, then
// those facing it, so the far ones are covered by the near (#2014).
fn wall(i: VOut) -> vec4<f32> { return vec4<f32>(shade(i), i.c.a); }
fn toward(i: VOut) -> bool { return dot(i.n, u.eye.xyz - i.w) >= 0.0; }
@fragment fn fs_walls_away(i: VOut) -> @location(0) vec4<f32> {
    if toward(i) { discard; }
    return wall(i);
}
@fragment fn fs_walls_toward(i: VOut) -> @location(0) vec4<f32> {
    if !toward(i) { discard; }
    return wall(i);
}

struct Oit { @location(0) accum: vec4<f32>, @location(1) reveal: vec4<f32> };

fn oit(c: vec4<f32>, z: f32) -> Oit {
    let a = c.a;
    let w = clamp(a * max(1e-2, 3e3 * pow(1.0 - z, 3.0)), 1e-2, 3e3);
    var o: Oit;
    o.accum = vec4<f32>(c.rgb * a, a) * w;
    o.reveal = vec4<f32>(a, a, a, a);
    return o;
}

@fragment fn fs_glass(i: VOut) -> Oit {
    return oit(vec4<f32>(shade(i), i.c.a), i.clip.z);
}

// A placeholder: hatched, its stripes a third of a millimetre wide and
// twice as opaque as the gaps.
@fragment fn fs_hatch(i: VOut) -> Oit {
    let s = fract((i.w.x + i.w.y + i.w.z) * 1500.0);
    let a = select(i.c.a, min(1.0, i.c.a * 2.0), s < 0.5);
    return oit(vec4<f32>(shade(i), a), i.clip.z);
}

// The selection's outline: lines over everything, each drawn at a few
// offsets of a pixel so it is two pixels wide.
struct LOut { @builtin(position) clip: vec4<f32>, @location(0) c: vec4<f32> };
@vertex fn vs_outline(@location(0) p: vec3<f32>, @location(1) c: vec4<f32>,
                      @location(2) offset: vec2<f32>) -> LOut {
    var o: LOut;
    let clip = u.m * vec4<f32>(p, 1.0);
    o.clip = vec4<f32>(clip.xy + offset * clip.w, clip.zw);
    o.c = c;
    return o;
}
@fragment fn fs_outline(i: LOut) -> @location(0) vec4<f32> { return i.c; }

// The stencil's fans: no colour.
@vertex fn vs_fan(@location(0) p: vec3<f32>) -> @builtin(position) vec4<f32> {
    return u.m * vec4<f32>(p, 1.0);
}
@fragment fn fs_fan() -> @location(0) vec4<f32> { return vec4<f32>(0.0); }

@group(1) @binding(0) var side_t: texture_2d<f32>;
@group(1) @binding(1) var side_s: sampler;

struct FOut { @builtin(position) clip: vec4<f32>, @location(0) uv: vec2<f32> };
@vertex fn vs_face(@location(0) p: vec3<f32>, @location(1) uv: vec2<f32>) -> FOut {
    var o: FOut;
    o.clip = u.m * vec4<f32>(p, 1.0);
    o.uv = uv;
    return o;
}
fn face(i: FOut) -> vec3<f32> {
    return textureSample(side_t, side_s, i.uv).rgb * (0.55 + 0.45 * abs(u.light.z));
}
@fragment fn fs_face(i: FOut) -> @location(0) vec4<f32> {
    return vec4<f32>(face(i), 1.0);
}
@fragment fn fs_face_over(i: FOut) -> @location(0) vec4<f32> {
    return vec4<f32>(face(i), u.light.w);
}
"#;

/// Composites the translucent targets over the frame: ryucad-app's.
const COMPOSITE: &str = r#"
@group(0) @binding(0) var accum_t: texture_2d<f32>;
@group(0) @binding(1) var reveal_t: texture_2d<f32>;

@vertex fn vs_full(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    let x = f32((i << 1u) & 2u);
    let y = f32(i & 2u);
    return vec4<f32>(x * 2.0 - 1.0, 1.0 - y * 2.0, 0.0, 1.0);
}

@fragment fn fs_composite(@builtin(position) p: vec4<f32>) -> @location(0) vec4<f32> {
    let at = vec2<i32>(p.xy);
    let r = textureLoad(reveal_t, at, 0).r;
    if r >= 1.0 {
        discard;
    }
    let a = textureLoad(accum_t, at, 0);
    return vec4<f32>(a.rgb / clamp(a.a, 1e-4, 5e4), 1.0 - r);
}
"#;

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Uniforms {
    m: [[f32; 4]; 4],
    /// Toward the light, and the substrate's opacity.
    light: [f32; 4],
    /// Where the viewer is.
    eye: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Vertex {
    pos: [f32; 3],
    normal: [f32; 3],
    colour: [f32; 4],
}

/// A point of the selection's outline, and its colour.
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct LineVertex {
    pos: [f32; 3],
    colour: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Instance {
    matrix: [[f32; 4]; 4],
    tint: [f32; 4],
    opacity: [f32; 4],
}

impl Instance {
    fn new(matrix: [[f32; 4]; 4], marked: Option<[u8; 3]>, opacity: f32) -> Instance {
        let tint = match marked {
            Some(c) => {
                let l = linear(c, 255);
                [l[0], l[1], l[2], 0.55]
            }
            None => [0.0; 4],
        };
        Instance {
            matrix,
            tint,
            opacity: [opacity, 0.0, 0.0, 0.0],
        }
    }
}

const IDENTITY: [[f32; 4]; 4] = [
    [1.0, 0.0, 0.0, 0.0],
    [0.0, 1.0, 0.0, 0.0],
    [0.0, 0.0, 1.0, 0.0],
    [0.0, 0.0, 0.0, 1.0],
];

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct FaceVertex {
    pos: [f32; 3],
    uv: [f32; 2],
}

/// One side's texture: the Board pass that draws it, what it was drawn
/// for, and the bind group sampling it.
#[derive(Default)]
struct Side {
    gpu: Option<Gpu>,
    key: Option<u64>,
    bind: Option<wgpu::BindGroup>,
}

/// The board's buffers, made again when its token changes.
struct BoardBuffers {
    token: Option<String>,
    solid: wgpu::Buffer,
    solid_n: u32,
    fans: [(wgpu::Buffer, u32); 2],
    faces: [wgpu::Buffer; 2],
}

struct Target {
    size: [u32; 2],
    resolved: wgpu::Texture,
    view: wgpu::TextureView,
    shown: plain::Shown,
    msaa: Option<wgpu::TextureView>,
    depth: wgpu::TextureView,
    accum: Option<wgpu::TextureView>,
    accum_resolved: wgpu::TextureView,
    reveal: Option<wgpu::TextureView>,
    reveal_resolved: wgpu::TextureView,
    composite: wgpu::BindGroup,
}

/// A face's texture to draw: the Board pass's frame and a key that
/// changes when what it draws does.
pub struct SideFrame<'a> {
    pub frame: Frame<'a>,
    pub size: [u32; 2],
    pub key: u64,
}

/// A colour attachment: multisampled into `ms` and resolved, or
/// straight into `resolved`, starting as `load` says.
fn attach<'a>(
    ms: &'a Option<wgpu::TextureView>,
    resolved: &'a wgpu::TextureView,
    load: wgpu::LoadOp<wgpu::Color>,
) -> Option<wgpu::RenderPassColorAttachment<'a>> {
    let (view, resolve_target) = match ms {
        Some(ms) => (ms, Some(resolved)),
        None => (resolved, None),
    };
    Some(wgpu::RenderPassColorAttachment {
        view,
        resolve_target,
        depth_slice: None,
        ops: wgpu::Operations {
            load,
            store: wgpu::StoreOp::Store,
        },
    })
}

/// A mesh's instances drawn at once, and with its glass before a
/// translucent board (0) or after it (1).
struct Run<'a> {
    mesh: &'a str,
    instances: std::ops::Range<u32>,
    ghost: bool,
    when: usize,
}

/// One frame of the 3D tile.
pub struct Frame3d<'a> {
    pub board: &'a Board3d,
    pub orbit: Orbit,
    /// The meshes held, by key.
    pub meshes: &'a BTreeMap<String, Arc<MeshDraw>>,
    pub shown: Vec<Shown3d>,
    /// The bare board's opacity: below 1, drawn translucent.
    pub substrate: f32,
    /// The top's and the bottom's textures, when the Board tile's scene
    /// is held; a plain mask colour otherwise.
    pub sides: [Option<SideFrame<'a>>; 2],
    /// The colour behind, sRGB.
    pub background: [u8; 3],
}

pub struct Gpu3d {
    samples: u32,
    adapter: wgpu::Adapter,
    uniform: wgpu::Buffer,
    bind: wgpu::BindGroup,
    side_layout: wgpu::BindGroupLayout,
    composite_layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    /// A face's texture before the Board pass draws it: the mask green.
    plain: Option<wgpu::BindGroup>,
    lit: wgpu::RenderPipeline,
    glass: wgpu::RenderPipeline,
    hatch: wgpu::RenderPipeline,
    fan: wgpu::RenderPipeline,
    face: wgpu::RenderPipeline,
    /// A translucent board's walls away from the eye and toward it, and
    /// its faces, each blended over what is drawn (#2014).
    walls: [wgpu::RenderPipeline; 2],
    face_over: wgpu::RenderPipeline,
    outline: wgpu::RenderPipeline,
    composite: wgpu::RenderPipeline,
    /// [`Gpu3d::composite`] into the multisampled frame, for what lies
    /// beyond a translucent board.
    composite_under: wgpu::RenderPipeline,
    board: Option<BoardBuffers>,
    meshes: BTreeMap<String, (Arc<MeshDraw>, wgpu::Buffer)>,
    sides: [Side; 2],
    to_egui: plain::Plain,
    target: Option<Target>,
}

/// Every corner of `b`'s walls and bands, as one buffer's vertices.
fn solid_vertices(b: &Board3d) -> Vec<Vertex> {
    let mut out = Vec::new();
    for q in b.walls.iter().map(|(_, q)| q).chain(&b.bands) {
        let colour = linear(q.colour, 255);
        for i in [0, 1, 2, 0, 2, 3] {
            out.push(Vertex {
                pos: q.corners[i],
                normal: q.normal,
                colour,
            });
        }
    }
    out
}

impl Gpu3d {
    pub fn new(device: &wgpu::Device, adapter: &wgpu::Adapter) -> Gpu3d {
        let flags = |f| adapter.get_texture_format_features(f).flags;
        let can = |f| flags(f).sample_count_supported(4);
        let resolves = |f| flags(f).contains(wgpu::TextureFormatFeatureFlags::MULTISAMPLE_RESOLVE);
        let samples = if can(FORMAT)
            && can(DEPTH)
            && can(ACCUM)
            && can(REVEAL)
            && resolves(FORMAT)
            && resolves(ACCUM)
            && resolves(REVEAL)
        {
            4
        } else {
            1
        };
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("ryueda 3d"),
            source: wgpu::ShaderSource::Wgsl(SHADER.into()),
        });
        let composite_module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("ryueda 3d composite"),
            source: wgpu::ShaderSource::Wgsl(COMPOSITE.into()),
        });
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("ryueda 3d uniforms"),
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
        let texture = |binding, filterable| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable },
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        };
        let side_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("ryueda 3d side"),
            entries: &[
                texture(0, true),
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });
        let composite_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("ryueda 3d composite"),
            entries: &[texture(0, false), texture(1, false)],
        });
        let uniform = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("ryueda 3d uniforms"),
            size: std::mem::size_of::<Uniforms>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("ryueda 3d uniforms"),
            layout: &layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: uniform.as_entire_binding(),
            }],
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("ryueda 3d side"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let scene_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("ryueda 3d"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let face_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("ryueda 3d faces"),
            bind_group_layouts: &[Some(&layout), Some(&side_layout)],
            immediate_size: 0,
        });
        let comp_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("ryueda 3d composite"),
            bind_group_layouts: &[Some(&composite_layout)],
            immediate_size: 0,
        });
        let multisample = wgpu::MultisampleState {
            count: samples,
            ..Default::default()
        };
        let opaque_targets = [Some(wgpu::ColorTargetState {
            format: FORMAT,
            blend: None,
            write_mask: wgpu::ColorWrites::ALL,
        })];
        let over_targets = [Some(wgpu::ColorTargetState {
            format: FORMAT,
            blend: Some(wgpu::BlendState::ALPHA_BLENDING),
            write_mask: wgpu::ColorWrites::ALL,
        })];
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
        let oit_targets = [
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
        ];
        let silent = |t: &[Option<wgpu::ColorTargetState>]| -> Vec<Option<wgpu::ColorTargetState>> {
            t.iter()
                .map(|c| {
                    c.clone().map(|c| wgpu::ColorTargetState {
                        write_mask: wgpu::ColorWrites::empty(),
                        ..c
                    })
                })
                .collect()
        };
        let vertex_buffers = [
            Some(wgpu::VertexBufferLayout {
                array_stride: std::mem::size_of::<Vertex>() as u64,
                step_mode: wgpu::VertexStepMode::Vertex,
                attributes: &wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x3, 2 => Float32x4],
            }),
            Some(wgpu::VertexBufferLayout {
                array_stride: std::mem::size_of::<Instance>() as u64,
                step_mode: wgpu::VertexStepMode::Instance,
                attributes: &wgpu::vertex_attr_array![3 => Float32x4, 4 => Float32x4, 5 => Float32x4, 6 => Float32x4, 7 => Float32x4, 8 => Float32x4],
            }),
        ];
        let fan_buffers = [Some(wgpu::VertexBufferLayout {
            array_stride: std::mem::size_of::<[f32; 3]>() as u64,
            step_mode: wgpu::VertexStepMode::Vertex,
            attributes: &wgpu::vertex_attr_array![0 => Float32x3],
        })];
        let face_buffers = [Some(wgpu::VertexBufferLayout {
            array_stride: std::mem::size_of::<FaceVertex>() as u64,
            step_mode: wgpu::VertexStepMode::Vertex,
            attributes: &wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x2],
        })];
        let keep = wgpu::StencilFaceState::IGNORE;
        let fan_stencil = wgpu::StencilState {
            front: wgpu::StencilFaceState {
                compare: wgpu::CompareFunction::Always,
                fail_op: wgpu::StencilOperation::Keep,
                depth_fail_op: wgpu::StencilOperation::Keep,
                pass_op: wgpu::StencilOperation::IncrementWrap,
            },
            back: wgpu::StencilFaceState {
                compare: wgpu::CompareFunction::Always,
                fail_op: wgpu::StencilOperation::Keep,
                depth_fail_op: wgpu::StencilOperation::Keep,
                pass_op: wgpu::StencilOperation::DecrementWrap,
            },
            read_mask: 0xff,
            write_mask: 0xff,
        };
        // A face covers where the stencil is nonzero and clears it there,
        // whether its depth passes or not.
        let cover = wgpu::StencilFaceState {
            compare: wgpu::CompareFunction::NotEqual,
            fail_op: wgpu::StencilOperation::Keep,
            depth_fail_op: wgpu::StencilOperation::Zero,
            pass_op: wgpu::StencilOperation::Zero,
        };
        let face_stencil = wgpu::StencilState {
            front: cover,
            back: cover,
            read_mask: 0xff,
            write_mask: 0xff,
        };
        let no_stencil = wgpu::StencilState {
            front: keep,
            back: keep,
            read_mask: 0,
            write_mask: 0,
        };
        let pipeline = |label: &str,
                        layout: &wgpu::PipelineLayout,
                        (vs, fs): (&str, &str),
                        buffers: &[Option<wgpu::VertexBufferLayout>],
                        targets: &[Option<wgpu::ColorTargetState>],
                        depth_write: bool,
                        stencil: wgpu::StencilState| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(label),
                layout: Some(layout),
                vertex: wgpu::VertexState {
                    module: &module,
                    entry_point: Some(vs),
                    compilation_options: Default::default(),
                    buffers,
                },
                primitive: wgpu::PrimitiveState {
                    topology: wgpu::PrimitiveTopology::TriangleList,
                    cull_mode: None,
                    ..Default::default()
                },
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: DEPTH,
                    depth_write_enabled: Some(depth_write),
                    depth_compare: Some(wgpu::CompareFunction::LessEqual),
                    stencil,
                    bias: Default::default(),
                }),
                multisample,
                fragment: Some(wgpu::FragmentState {
                    module: &module,
                    entry_point: Some(fs),
                    compilation_options: Default::default(),
                    targets,
                }),
                multiview_mask: None,
                cache: None,
            })
        };
        let lit = pipeline(
            "ryueda 3d lit",
            &scene_layout,
            ("vs", "fs"),
            &vertex_buffers,
            &opaque_targets,
            true,
            no_stencil.clone(),
        );
        let glass = pipeline(
            "ryueda 3d glass",
            &scene_layout,
            ("vs", "fs_glass"),
            &vertex_buffers,
            &oit_targets,
            false,
            no_stencil.clone(),
        );
        let hatch = pipeline(
            "ryueda 3d hatch",
            &scene_layout,
            ("vs", "fs_hatch"),
            &vertex_buffers,
            &oit_targets,
            false,
            no_stencil.clone(),
        );
        let walls = ["fs_walls_away", "fs_walls_toward"].map(|fs| {
            pipeline(
                "ryueda 3d walls over",
                &scene_layout,
                ("vs", fs),
                &vertex_buffers,
                &over_targets,
                false,
                no_stencil.clone(),
            )
        });
        let fan = pipeline(
            "ryueda 3d fans",
            &scene_layout,
            ("vs_fan", "fs_fan"),
            &fan_buffers,
            &silent(&opaque_targets),
            false,
            fan_stencil,
        );
        let face = pipeline(
            "ryueda 3d faces",
            &face_layout,
            ("vs_face", "fs_face"),
            &face_buffers,
            &opaque_targets,
            true,
            face_stencil.clone(),
        );
        let face_over = pipeline(
            "ryueda 3d faces over",
            &face_layout,
            ("vs_face", "fs_face_over"),
            &face_buffers,
            &over_targets,
            false,
            face_stencil,
        );
        let outline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("ryueda 3d outline"),
            layout: Some(&scene_layout),
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some("vs_outline"),
                compilation_options: Default::default(),
                buffers: &[
                    Some(wgpu::VertexBufferLayout {
                        array_stride: std::mem::size_of::<LineVertex>() as u64,
                        step_mode: wgpu::VertexStepMode::Vertex,
                        attributes: &wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x4],
                    }),
                    Some(wgpu::VertexBufferLayout {
                        array_stride: std::mem::size_of::<[f32; 2]>() as u64,
                        step_mode: wgpu::VertexStepMode::Instance,
                        attributes: &wgpu::vertex_attr_array![2 => Float32x2],
                    }),
                ],
            },
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::LineList,
                ..Default::default()
            },
            depth_stencil: None,
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some("fs_outline"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: FORMAT,
                    blend: None,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });
        let composite_as = |multisample| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("ryueda 3d composite"),
                layout: Some(&comp_layout),
                vertex: wgpu::VertexState {
                    module: &composite_module,
                    entry_point: Some("vs_full"),
                    compilation_options: Default::default(),
                    buffers: &[],
                },
                primitive: Default::default(),
                depth_stencil: None,
                multisample,
                fragment: Some(wgpu::FragmentState {
                    module: &composite_module,
                    entry_point: Some("fs_composite"),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format: FORMAT,
                        blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                multiview_mask: None,
                cache: None,
            })
        };
        let composite = composite_as(Default::default());
        let composite_under = composite_as(multisample);
        Gpu3d {
            samples,
            adapter: adapter.clone(),
            to_egui: plain::Plain::new(device, adapter),
            uniform,
            bind,
            side_layout,
            composite_layout,
            sampler,
            plain: None,
            lit,
            glass,
            hatch,
            fan,
            face,
            walls,
            face_over,
            outline,
            composite,
            composite_under,
            board: None,
            meshes: BTreeMap::new(),
            sides: Default::default(),
            target: None,
        }
    }

    /// One texel of the default mask's green.
    fn plain(&mut self, device: &wgpu::Device, queue: &wgpu::Queue) {
        if self.plain.is_some() {
            return;
        }
        let tex = device.create_texture_with_data(
            queue,
            &wgpu::TextureDescriptor {
                label: Some("ryueda 3d plain side"),
                size: wgpu::Extent3d {
                    width: 1,
                    height: 1,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: FORMAT,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
            },
            wgpu::util::TextureDataOrder::LayerMajor,
            &[20, 95, 45, 255],
        );
        self.plain = Some(Self::side_bind(
            device,
            &self.side_layout,
            &self.sampler,
            &tex.create_view(&Default::default()),
        ));
    }

    fn side_bind(
        device: &wgpu::Device,
        layout: &wgpu::BindGroupLayout,
        sampler: &wgpu::Sampler,
        view: &wgpu::TextureView,
    ) -> wgpu::BindGroup {
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("ryueda 3d side"),
            layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(sampler),
                },
            ],
        })
    }

    /// The board's buffers for `b`, made again when its token changes.
    fn upload_board(&mut self, device: &wgpu::Device, b: &Board3d) {
        if self
            .board
            .as_ref()
            .is_some_and(|x| x.token == b.token && b.token.is_some())
        {
            return;
        }
        let solid = solid_vertices(b);
        let init = |label, contents: &[u8]| {
            device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some(label),
                contents,
                usage: wgpu::BufferUsages::VERTEX,
            })
        };
        let fans = [0.0, -b.thickness].map(|z| {
            let f = b.fans(z);
            let n = f.len() as u32;
            // A buffer can't be empty.
            let f = if f.is_empty() { vec![[0.0; 3]; 3] } else { f };
            (init("ryueda 3d fans", bytemuck::cast_slice(&f)), n)
        });
        let faces = [b.top.as_ref(), b.bottom.as_ref()].map(|f| {
            let v: Vec<FaceVertex> = f
                .map(|f| {
                    [0, 1, 2, 0, 2, 3]
                        .iter()
                        .map(|&i| FaceVertex {
                            pos: f.corners[i],
                            uv: f.uv[i],
                        })
                        .collect()
                })
                .unwrap_or_else(|| {
                    vec![
                        FaceVertex {
                            pos: [0.0; 3],
                            uv: [0.0; 2],
                        };
                        6
                    ]
                });
            init("ryueda 3d face", bytemuck::cast_slice(&v))
        });
        let solid_n = solid.len() as u32;
        let solid = if solid.is_empty() {
            vec![Vertex {
                pos: [0.0; 3],
                normal: [0.0; 3],
                colour: [0.0; 4],
            }]
        } else {
            solid
        };
        self.board = Some(BoardBuffers {
            token: b.token.clone(),
            solid: init("ryueda 3d board", bytemuck::cast_slice(&solid)),
            solid_n,
            fans,
            faces,
        });
    }

    /// Each held mesh's buffer, made once per key; those no longer held
    /// dropped.
    fn upload_meshes(&mut self, device: &wgpu::Device, meshes: &BTreeMap<String, Arc<MeshDraw>>) {
        self.meshes
            .retain(|k, (m, _)| meshes.get(k).is_some_and(|n| Arc::ptr_eq(m, n)));
        for (k, m) in meshes {
            if self.meshes.contains_key(k) || m.vertices.is_empty() {
                continue;
            }
            let v: Vec<Vertex> = m
                .vertices
                .iter()
                .map(|v| Vertex {
                    pos: v.pos,
                    normal: v.normal,
                    colour: linear([v.colour[0], v.colour[1], v.colour[2]], v.colour[3]),
                })
                .collect();
            let buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("ryueda 3d mesh"),
                contents: bytemuck::cast_slice(&v),
                usage: wgpu::BufferUsages::VERTEX,
            });
            self.meshes.insert(k.clone(), (Arc::clone(m), buffer));
        }
    }

    /// Draws the sides whose key changed.
    fn draw_sides(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, frame: &Frame3d) {
        for (i, s) in frame.sides.iter().enumerate() {
            let side = &mut self.sides[i];
            let Some(s) = s else {
                side.key = None;
                side.bind = None;
                continue;
            };
            if side.key == Some(s.key) {
                continue;
            }
            let gpu = side
                .gpu
                .get_or_insert_with(|| Gpu::new(device, &self.adapter));
            gpu.render(device, queue, s.size, &s.frame);
            side.bind = gpu
                .sampled()
                .map(|v| Self::side_bind(device, &self.side_layout, &self.sampler, v));
            side.key = Some(s.key);
        }
    }

    fn target(&mut self, device: &wgpu::Device, size: [u32; 2]) {
        if self.target.as_ref().is_some_and(|t| t.size == size) {
            return;
        }
        let samples = self.samples;
        let tex = |label, format, count, usage, view_formats: &[wgpu::TextureFormat]| {
            device.create_texture(&wgpu::TextureDescriptor {
                label: Some(label),
                size: wgpu::Extent3d {
                    width: size[0],
                    height: size[1],
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: count,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage,
                view_formats,
            })
        };
        let attach = wgpu::TextureUsages::RENDER_ATTACHMENT;
        let read = attach | wgpu::TextureUsages::TEXTURE_BINDING;
        let resolved = tex(
            "ryueda 3d",
            FORMAT,
            1,
            read | wgpu::TextureUsages::COPY_SRC,
            self.to_egui.views(),
        );
        let multi = |label, format| {
            (samples > 1)
                .then(|| tex(label, format, samples, attach, &[]).create_view(&Default::default()))
        };
        let accum_resolved =
            tex("ryueda 3d accum", ACCUM, 1, read, &[]).create_view(&Default::default());
        let reveal_resolved =
            tex("ryueda 3d reveal", REVEAL, 1, read, &[]).create_view(&Default::default());
        let composite = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("ryueda 3d composite"),
            layout: &self.composite_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&accum_resolved),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(&reveal_resolved),
                },
            ],
        });
        self.target = Some(Target {
            size,
            view: resolved.create_view(&Default::default()),
            shown: self.to_egui.shown(device, &resolved),
            resolved,
            msaa: multi("ryueda 3d msaa", FORMAT),
            depth: tex("ryueda 3d depth", DEPTH, samples, attach, &[])
                .create_view(&Default::default()),
            accum: multi("ryueda 3d accum msaa", ACCUM),
            accum_resolved,
            reveal: multi("ryueda 3d reveal msaa", REVEAL),
            reveal_resolved,
            composite,
        });
    }

    /// Draws `frame` into the tile's texture, `size` pixels big, and
    /// returns the view to show in egui.
    pub fn render(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        size: [u32; 2],
        frame: &Frame3d,
    ) -> &wgpu::TextureView {
        let size = fit_texture(size, device.limits().max_texture_dimension_2d);
        let b = frame.board;
        self.upload_board(device, b);
        self.upload_meshes(device, frame.meshes);
        self.draw_sides(device, queue, frame);
        self.plain(device, queue);
        self.target(device, size);
        let aspect = f64::from(size[0]) / f64::from(size[1].max(1));
        let (r, u, f) = frame.orbit.basis();
        // Over the viewer's left shoulder, as ryucad-app's.
        let l = [0, 1, 2].map(|k| -0.4 * r[k] + 0.5 * u[k] - f[k]);
        let n = ryu_math::sqrt(l[0] * l[0] + l[1] * l[1] + l[2] * l[2]);
        let substrate = frame.substrate.clamp(0.0, 1.0);
        queue.write_buffer(
            &self.uniform,
            0,
            bytemuck::bytes_of(&Uniforms {
                m: frame.orbit.matrix(aspect),
                light: [
                    (l[0] / n) as f32,
                    (l[1] / n) as f32,
                    (l[2] / n) as f32,
                    substrate,
                ],
                eye: {
                    let e = frame.orbit.eye();
                    [e[0] as f32, e[1] as f32, e[2] as f32, 1.0]
                },
            }),
        );
        // The instances: the board's and the placeholders' first, then each part's models by
        // key, the opaque ones before the ghosts.
        //
        // Each apart for the parts beyond a translucent board, whose glass
        // is blended before the board is drawn (#2014), and the rest.
        let translucent_board = substrate < 1.0;
        let above = frame.orbit.eye()[2] >= -f64::from(b.thickness) / 2.0;
        let mut opaque: [BTreeMap<&str, Vec<Instance>>; 2] = Default::default();
        let mut ghosts: [BTreeMap<&str, Vec<Instance>>; 2] = Default::default();
        let mut placeholders: [Vec<Vertex>; 2] = Default::default();
        let mut lines: Vec<LineVertex> = Vec::new();
        for s in &frame.shown {
            let Some(p) = b.parts.get(s.part) else {
                continue;
            };
            // 0 beyond the board, 1 before it or with a solid board.
            let when = usize::from(!translucent_board || p.bottom != above);
            if let Some(c) = s.marked {
                let colour = linear(c, 255);
                let geom = |k: &str| self.meshes.get(k).map(|m| &m.0.geom);
                for [a, b] in p.outline(geom) {
                    lines.push(LineVertex { pos: a, colour });
                    lines.push(LineVertex { pos: b, colour });
                }
            }
            let opacity = if s.ghost { GHOST_ALPHA } else { 1.0 };
            for i in &p.models {
                if !self.meshes.contains_key(&i.key) {
                    continue;
                }
                let to = if s.ghost {
                    &mut ghosts[when]
                } else {
                    &mut opaque[when]
                };
                to.entry(i.key.as_str())
                    .or_default()
                    .push(Instance::new(i.matrix, s.marked, opacity));
            }
            if let Some(h) = &p.placeholder {
                let colour = linear(s.marked.unwrap_or(PLACEHOLDER), PLACEHOLDER_ALPHA);
                for t in h.triangles() {
                    let e1 = [0, 1, 2].map(|k| t[1][k] - t[0][k]);
                    let e2 = [0, 1, 2].map(|k| t[2][k] - t[0][k]);
                    let normal = [
                        e1[1] * e2[2] - e1[2] * e2[1],
                        e1[2] * e2[0] - e1[0] * e2[2],
                        e1[0] * e2[1] - e1[1] * e2[0],
                    ];
                    for pos in t {
                        placeholders[when].push(Vertex {
                            pos,
                            normal,
                            colour,
                        });
                    }
                }
            }
        }
        // The board's, then the placeholders', which don't fade with it.
        let mut instances = vec![
            Instance::new(IDENTITY, None, substrate),
            Instance::new(IDENTITY, None, 1.0),
        ];
        let mut runs: Vec<Run> = Vec::new();
        for (when, group, ghost) in [
            (0, &opaque[0], false),
            (1, &opaque[1], false),
            (0, &ghosts[0], true),
            (1, &ghosts[1], true),
        ] {
            for (k, list) in group {
                let start = instances.len() as u32;
                instances.extend_from_slice(list);
                runs.push(Run {
                    mesh: k,
                    instances: start..instances.len() as u32,
                    ghost,
                    when,
                });
            }
        }
        let instance_buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("ryueda 3d instances"),
            contents: bytemuck::cast_slice(&instances),
            usage: wgpu::BufferUsages::VERTEX,
        });
        let placeholder_buffers = [0, 1].map(|when: usize| {
            let v = &placeholders[when];
            (!v.is_empty()).then(|| {
                let buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                    label: Some("ryueda 3d placeholders"),
                    contents: bytemuck::cast_slice(v),
                    usage: wgpu::BufferUsages::VERTEX,
                });
                (buffer, v.len() as u32)
            })
        });
        let any_glass = [0, 1].map(|when: usize| {
            placeholder_buffers[when].is_some()
                || runs.iter().any(|r| {
                    r.when == when && {
                        let m = &self.meshes[r.mesh].0;
                        r.ghost || m.opaque < m.vertices.len()
                    }
                })
        });
        let t = self.target.as_ref().expect("just made");
        let board = self.board.as_ref().expect("uploaded");
        let plain = self.plain.as_ref().expect("made");
        let side_bind = |i: usize| self.sides[i].bind.as_ref().unwrap_or(plain);
        let bg = linear(frame.background, 255).map(f64::from);
        let mut enc = device.create_command_encoder(&Default::default());
        let depth = |clear: bool| {
            Some(wgpu::RenderPassDepthStencilAttachment {
                view: &t.depth,
                depth_ops: Some(wgpu::Operations {
                    load: if clear {
                        wgpu::LoadOp::Clear(1.0)
                    } else {
                        wgpu::LoadOp::Load
                    },
                    store: wgpu::StoreOp::Store,
                }),
                stencil_ops: Some(wgpu::Operations {
                    load: if clear {
                        wgpu::LoadOp::Clear(0)
                    } else {
                        wgpu::LoadOp::Load
                    },
                    store: wgpu::StoreOp::Store,
                }),
            })
        };
        // One of the board's faces, cut out by its fans.
        let face = |pass: &mut wgpu::RenderPass, i: usize, with: &wgpu::RenderPipeline| {
            let (fans, n) = &board.fans[i];
            if *n == 0 {
                return;
            }
            pass.set_pipeline(&self.fan);
            pass.set_stencil_reference(0);
            pass.set_vertex_buffer(0, fans.slice(..));
            pass.draw(0..*n, 0..1);
            pass.set_pipeline(with);
            pass.set_bind_group(1, side_bind(i), &[]);
            pass.set_vertex_buffer(0, board.faces[i].slice(..));
            pass.draw(0..6, 0..1);
        };
        // A translucent board, over what is drawn: the far face, the walls
        // away from the eye, those toward it, and the near face, so each is
        // dimmed by what is before it (#2014).
        let over = |pass: &mut wgpu::RenderPass| {
            let near = usize::from(!above);
            face(pass, 1 - near, &self.face_over);
            if board.solid_n > 0 {
                pass.set_vertex_buffer(0, board.solid.slice(..));
                for w in &self.walls {
                    pass.set_pipeline(w);
                    pass.draw(0..board.solid_n, 0..1);
                }
            }
            face(pass, near, &self.face_over);
        };
        let background = wgpu::Color {
            r: bg[0],
            g: bg[1],
            b: bg[2],
            a: 1.0,
        };
        {
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("ryueda 3d"),
                color_attachments: &[attach(&t.msaa, &t.view, wgpu::LoadOp::Clear(background))],
                depth_stencil_attachment: depth(true),
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_bind_group(0, &self.bind, &[]);
            pass.set_vertex_buffer(1, instance_buffer.slice(..));
            pass.set_pipeline(&self.lit);
            if !translucent_board && board.solid_n > 0 {
                pass.set_vertex_buffer(0, board.solid.slice(..));
                pass.draw(0..board.solid_n, 0..1);
            }
            for r in &runs {
                let (m, buffer) = &self.meshes[r.mesh];
                if r.ghost || m.opaque == 0 {
                    continue;
                }
                pass.set_vertex_buffer(0, buffer.slice(..));
                pass.draw(0..m.opaque as u32, r.instances.clone());
            }
            if !translucent_board {
                for i in 0..2 {
                    face(&mut pass, i, &self.face);
                }
            } else if !any_glass[0] {
                over(&mut pass);
            }
        }
        // Glass, blended by weight in whatever order it is drawn: with
        // some beyond a translucent board, that first, into the
        // multisampled frame, then the board over it.
        for when in [0, 1] {
            if !any_glass[when] {
                continue;
            }
            {
                let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("ryueda 3d translucent"),
                    color_attachments: &[
                        attach(
                            &t.accum,
                            &t.accum_resolved,
                            wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                        ),
                        attach(
                            &t.reveal,
                            &t.reveal_resolved,
                            wgpu::LoadOp::Clear(wgpu::Color::WHITE),
                        ),
                    ],
                    depth_stencil_attachment: depth(false),
                    timestamp_writes: None,
                    occlusion_query_set: None,
                    multiview_mask: None,
                });
                pass.set_bind_group(0, &self.bind, &[]);
                pass.set_vertex_buffer(1, instance_buffer.slice(..));
                pass.set_pipeline(&self.glass);
                for r in runs.iter().filter(|r| r.when == when) {
                    let (m, buffer) = &self.meshes[r.mesh];
                    let from = if r.ghost { 0 } else { m.opaque as u32 };
                    let to = m.vertices.len() as u32;
                    if from == to {
                        continue;
                    }
                    pass.set_vertex_buffer(0, buffer.slice(..));
                    pass.draw(from..to, r.instances.clone());
                }
                if let Some((p, n)) = &placeholder_buffers[when] {
                    pass.set_pipeline(&self.hatch);
                    pass.set_vertex_buffer(0, p.slice(..));
                    pass.draw(0..*n, 1..2);
                }
            }
            let under = when == 0;
            {
                let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("ryueda 3d composite"),
                    color_attachments: &[if under {
                        attach(&t.msaa, &t.view, wgpu::LoadOp::Load)
                    } else {
                        attach(&None, &t.view, wgpu::LoadOp::Load)
                    }],
                    depth_stencil_attachment: None,
                    timestamp_writes: None,
                    occlusion_query_set: None,
                    multiview_mask: None,
                });
                pass.set_pipeline(if under {
                    &self.composite_under
                } else {
                    &self.composite
                });
                pass.set_bind_group(0, &t.composite, &[]);
                pass.draw(0..3, 0..1);
            }
            if under {
                let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("ryueda 3d board over"),
                    color_attachments: &[attach(&t.msaa, &t.view, wgpu::LoadOp::Load)],
                    depth_stencil_attachment: depth(false),
                    timestamp_writes: None,
                    occlusion_query_set: None,
                    multiview_mask: None,
                });
                pass.set_bind_group(0, &self.bind, &[]);
                pass.set_vertex_buffer(1, instance_buffer.slice(..));
                over(&mut pass);
            }
        }
        // The selection's outline, last, over everything: a part behind
        // the board or inside a ghost is still seen to be selected.
        if !lines.is_empty() {
            let [w, h] = t.size;
            let (dx, dy) = (2.0 / w.max(1) as f32, 2.0 / h.max(1) as f32);
            let offsets: [[f32; 2]; 4] = [[0.0, 0.0], [dx, 0.0], [0.0, dy], [dx, dy]];
            let line_buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("ryueda 3d outline"),
                contents: bytemuck::cast_slice(&lines),
                usage: wgpu::BufferUsages::VERTEX,
            });
            let offset_buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("ryueda 3d outline offsets"),
                contents: bytemuck::cast_slice(&offsets),
                usage: wgpu::BufferUsages::VERTEX,
            });
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("ryueda 3d outline"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &t.view,
                    resolve_target: None,
                    depth_slice: None,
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
            pass.set_pipeline(&self.outline);
            pass.set_bind_group(0, &self.bind, &[]);
            pass.set_vertex_buffer(0, line_buffer.slice(..));
            pass.set_vertex_buffer(1, offset_buffer.slice(..));
            pass.draw(0..lines.len() as u32, 0..offsets.len() as u32);
        }
        let t = self.target.as_ref().expect("just made");
        self.to_egui.refresh(&mut enc, &t.shown);
        queue.submit([enc.finish()]);
        &t.shown.view
    }

    /// The last frame's pixels, RGBA (sRGB), rows top first.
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

/// What the 3D tile keeps between frames: its pass and its texture,
/// the ryucad found (looked for once), and an Open in ryucad running.
#[derive(Default)]
pub struct Kept {
    gpu: Option<Gpu3d>,
    /// Why this card can't draw the board, once it has refused.
    cant: plain::Refusal,
    texture: Option<egui::TextureId>,
    ryucad: Option<Option<std::path::PathBuf>>,
    opening: Option<std::sync::mpsc::Receiver<ryu_doc::error::Result<std::path::PathBuf>>>,
}

/// Open in ryucad (ryueda 19.F): shown only when ryucad is found. The
/// board's PCBA, the ryucad project and `ryucad open` run off the UI
/// thread ([`ryueda::mesher::open_in_ryucad`]); a failure toasts with
/// its code.
fn open_in_ryucad(ui: &mut egui::Ui, w: &mut Window, kept: &mut Kept) {
    if let Some(rx) = &kept.opening {
        match rx.try_recv() {
            Ok(r) => {
                kept.opening = None;
                let now = std::time::Instant::now();
                match r {
                    Ok(dir) => {
                        w.toasts
                            .note(&format!("Opened in ryucad: {}", dir.display()), false, now)
                    }
                    Err(e) => w.toasts.error("Open in ryucad", &e, 0, now),
                }
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => {}
            Err(std::sync::mpsc::TryRecvError::Disconnected) => kept.opening = None,
        }
    }
    let Some(ryucad) = kept.ryucad.get_or_insert_with(ryueda::mesher::find).clone() else {
        return;
    };
    let Some(board) = w.view3d.board.clone() else {
        return;
    };
    let busy = kept.opening.is_some();
    let r = ui
        .add_enabled(!busy, egui::Button::new("Open in ryucad"))
        .on_hover_text("Write the board's PCBA, import it into a ryucad project and open it");
    if r.clicked() {
        let (tx, rx) = std::sync::mpsc::channel();
        let (ryueda, root) = (w.ryueda_exe().to_path_buf(), w.root.clone());
        let ctx = ui.ctx().clone();
        std::thread::spawn(move || {
            let dir = ryueda::mesher::ryucad_dir(&board);
            let _ = tx.send(ryueda::mesher::open_in_ryucad(
                &ryueda, &ryucad, &root, &board, &dir,
            ));
            ctx.request_repaint();
        });
        kept.opening = Some(rx);
    }
}

/// The note shown over the 3D view when there is nothing to draw, or
/// greying what was drawn.
fn note(w: &Window, has_gpu: bool) -> Option<String> {
    let v = &w.view3d;
    if !has_gpu {
        Some("The 3D view needs a GPU".to_owned())
    } else if w.lost {
        Some("Lost the daemon: reconnecting".to_owned())
    } else if let Some(e) = &v.error {
        Some(format!(
            "Can't show this board in 3D: {} ({})",
            e.message,
            crate::ui::canvas::code_word(e.code)
        ))
    } else if v.board.is_none() {
        Some("Open a board from the Navigator".to_owned())
    } else if v.model.is_none() {
        Some("Building the 3D board…".to_owned())
    } else {
        None
    }
}

/// The strip over the view: the views, components, DNP, layers and the
/// substrate's opacity. Every control has a name. Laid out in the caller's
/// wrapped row; the view clicked, which the caller fits, comes back.
fn strip(ui: &mut egui::Ui, v: &mut crate::core::view3d::View3d) -> Option<View> {
    let mut chosen = None;
    for view in View::ALL {
        if ui
            .button(view.title())
            .on_hover_text(format!(
                "Look at the board from the {}",
                view.title().to_lowercase()
            ))
            .clicked()
        {
            chosen = Some(view);
        }
    }
    ui.separator();
    ui.checkbox(&mut v.controls.components, "Components");
    let combo = ui.spacing().combo_width + 2.0 * ui.spacing().button_padding.x;
    row_for(ui, combo, "DNP");
    egui::ComboBox::from_label("DNP")
        .selected_text(v.controls.dnp.title())
        .show_ui(ui, |ui| {
            for d in Dnp::ALL {
                ui.selectable_value(&mut v.controls.dnp, d, d.title());
            }
        });
    ui.menu_button("Layers", |ui| {
        for name in SKIN_LAYERS {
            let mut on = !v.controls.layer_hidden(name);
            if ui.checkbox(&mut on, name).changed() {
                v.controls.set_layer(name, on);
            }
        }
    });
    // The slider and its number.
    let slider = ui.spacing().slider_width + ui.spacing().interact_size.x;
    let slider = slider + ui.spacing().item_spacing.x;
    row_for(ui, slider, "Substrate opacity");
    ui.add(
        egui::Slider::new(&mut v.controls.substrate, 0.1..=1.0)
            .text("Substrate opacity")
            .fixed_decimals(2),
    );
    chosen
}

/// Starts a new row of a wrapped strip when a control of `width` with
/// `label` after it doesn't fit in what is left of this one. egui wraps
/// single widgets by itself, but lays a control with its label out in the
/// room left, and past the tile's edge (#2248).
fn row_for(ui: &mut egui::Ui, width: f32, label: &str) {
    let font = egui::TextStyle::Body.resolve(ui.style());
    let label = ui
        .painter()
        .layout_no_wrap(label.to_owned(), font, egui::Color32::WHITE)
        .size()
        .x;
    let need = width + ui.spacing().item_spacing.x + label;
    let started = ui.cursor().left() > ui.max_rect().left() + 0.5;
    if started && ui.available_size_before_wrap().x < need {
        ui.end_row();
    }
}

/// The placeholders: each part no model draws, with its reason, and its
/// mesh's error in its tooltip.
fn placeholders(ui: &mut egui::Ui, v: &crate::core::view3d::View3d) {
    let Some(m) = &v.model else { return };
    let list: Vec<_> = m
        .parts
        .iter()
        .filter_map(|p| p.placeholder.as_ref().map(|h| (p, h)))
        .collect();
    if list.is_empty() {
        return;
    }
    egui::CollapsingHeader::new(format!("Placeholders ({})", list.len()))
        .id_salt("3d placeholders")
        .show(ui, |ui| {
            egui::ScrollArea::vertical()
                .max_height(120.0)
                .show(ui, |ui| {
                    for (p, h) in list {
                        let r =
                            ui.label(format!("{}  {}", p.designator, h.reason.replace('_', " ")));
                        let error = h
                            .error
                            .as_ref()
                            .or_else(|| p.models.iter().find_map(|i| v.mesh_errors.get(&i.key)));
                        if let Some(e) = error {
                            r.on_hover_text(crate::core::view3d::why(e));
                        }
                    }
                });
        });
}

/// The tile: the strip, the banner without a mesher that will do, the placeholders,
/// and the board in 3D, which a drag turns (left) or moves (right or
/// middle), the wheel zooms at the pointer, a double click fits, and a
/// click selects the part under it, as the Board tile does.
pub fn show(ui: &mut egui::Ui, w: &mut Window, gpu: Option<&RenderState>, kept: &mut Kept) {
    w.show_3d();
    // The tile's own width: nothing laid out above the view widens it.
    let width = ui.available_width();
    let chosen = ui
        .horizontal_wrapped(|ui| {
            let chosen = strip(ui, &mut w.view3d);
            open_in_ryucad(ui, w, kept);
            chosen
        })
        .inner;
    let mut again = false;
    if let Some(why) = w.view3d.no_models() {
        ui.horizontal_wrapped(|ui| {
            ui.colored_label(egui::Color32::from_rgb(230, 160, 40), why);
            again = ui
                .small_button("Try again")
                .on_hover_text("Look for ryucad again")
                .clicked();
        });
    }
    if again {
        kept.ryucad = None;
        w.retry_3d();
    }
    placeholders(ui, &w.view3d);
    let size = egui::vec2(width, ui.available_height());
    let (rect, r) = ui.allocate_exact_size(size, egui::Sense::click_and_drag());
    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Image, true, "Board in 3D"));
    let px = [
        f64::from(rect.width().max(1.0)),
        f64::from(rect.height().max(1.0)),
    ];
    let aspect = px[0] / px[1];
    if let Some(view) = chosen {
        // Fitted to the view itself, under however many rows the strip took.
        let v = &mut w.view3d;
        let mut o = v.orbit.unwrap_or_default();
        o.view(view);
        if let Some(m) = &v.model {
            let meshes = |k: &str| v.meshes.get(k).map(|m| &m.geom);
            let (lo, hi) = m.bounds(&meshes);
            o.fit(lo, hi, aspect);
        }
        v.orbit = Some(o);
    }
    let mut drawn = false;
    if let Some(model) = w.view3d.model.as_ref() {
        let v = &w.view3d;
        let meshes = |k: &str| v.meshes.get(k).map(|m| &m.geom);
        let mut orbit = v.orbit.unwrap_or_else(|| {
            let mut o = Orbit::default();
            let (lo, hi) = model.bounds(&meshes);
            o.fit(lo, hi, aspect);
            o
        });
        if r.double_clicked() {
            let (lo, hi) = model.bounds(&meshes);
            orbit.fit(lo, hi, aspect);
        }
        let d = r.drag_delta();
        if r.dragged_by(egui::PointerButton::Primary) {
            orbit.drag_orbit(f64::from(d.x), f64::from(d.y));
        } else if r.dragged_by(egui::PointerButton::Secondary)
            || r.dragged_by(egui::PointerButton::Middle)
        {
            orbit.drag_pan(f64::from(d.x), f64::from(d.y), px[1]);
        }
        let ndc = |q: egui::Pos2| {
            [
                2.0 * f64::from(q.x - rect.left()) / px[0] - 1.0,
                1.0 - 2.0 * f64::from(q.y - rect.top()) / px[1],
            ]
        };
        if r.hovered() {
            let scroll = ui.input(|i| i.smooth_scroll_delta.y);
            if scroll != 0.0
                && let Some(q) = r.hover_pos()
            {
                orbit.zoom_at(ndc(q), aspect, ryu_math::exp(-f64::from(scroll) * 0.002));
            }
        }
        let keep = |p: &crate::core::view3d::Part3d| v.controls.pickable(p);
        let under = |q: egui::Pos2| {
            // Seen through a board made translucent, a part is picked so.
            let solid = v.controls.substrate >= 1.0;
            model.pick(&orbit.ray(ndc(q), aspect), &meshes, &keep, solid)
        };
        let hovered = r.hover_pos().and_then(under);
        if let Some(h) = &hovered {
            let tip = crate::ui::view3d::tooltip(w, model, h);
            r.clone().on_hover_ui_at_pointer(|ui| {
                ui.label(tip);
            });
        }
        let clicked = (r.clicked() && !r.double_clicked()).then(|| {
            let add = ui.input(|i| i.modifiers.shift || i.modifiers.command);
            (r.interact_pointer_pos().and_then(under), add)
        });
        // The parts and their models arrive after the board.
        let of = format!("{} {:?} {}", model.board, model.token, model.meshes.len());
        if let Some(why) = kept.cant.of(rect.size(), &of) {
            plain::cant_draw(ui, rect, "boards in 3D", why);
        } else if let Some(rs) = gpu {
            // A schematic component marks the parts it is placed as (#2015).
            let mut selected = w.selection.clone();
            let board = model.board.strip_prefix("board/").unwrap_or(&model.board);
            for r in &w.selection {
                selected.extend(w.nav.placed_on(board, r));
            }
            let shown = v.controls.shown(model, &selected, hovered.as_deref());
            let ppp = ui.ctx().pixels_per_point();
            let size_px = [
                (rect.width() * ppp).round().max(1.0) as u32,
                (rect.height() * ppp).round().max(1.0) as u32,
            ];
            let max = rs.device.limits().max_texture_dimension_2d;
            let long =
                crate::core::view3d::texture_side(&orbit, model.size(), f64::from(size_px[1]), max);
            let sides = side_frames(w, model, long);
            let frame = Frame3d {
                board: model,
                orbit,
                meshes: &v.meshes,
                shown,
                substrate: v.controls.substrate,
                sides,
                background: if ui.visuals().dark_mode {
                    [32, 33, 36]
                } else {
                    [236, 238, 242]
                },
            };
            let gpu = &mut kept.gpu;
            let picture = plain::tried(&rs.device, || {
                gpu.get_or_insert_with(|| Gpu3d::new(&rs.device, &rs.adapter))
                    .render(&rs.device, &rs.queue, size_px, &frame)
            });
            match picture {
                Ok(view) => {
                    let mut renderer = rs.renderer.write();
                    let id = match kept.texture {
                        Some(id) => {
                            renderer.update_egui_texture_from_wgpu_texture(
                                &rs.device,
                                view,
                                wgpu::FilterMode::Linear,
                                id,
                            );
                            id
                        }
                        None => *kept.texture.insert(renderer.register_native_texture(
                            &rs.device,
                            view,
                            wgpu::FilterMode::Linear,
                        )),
                    };
                    let uv = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0));
                    ui.painter_at(rect)
                        .image(id, rect, uv, egui::Color32::WHITE);
                    drawn = true;
                }
                Err(why) => {
                    kept.gpu = None;
                    let why = kept.cant.keep(rect.size(), &of, why);
                    plain::cant_draw(ui, rect, "boards in 3D", why);
                }
            }
        }
        w.view3d.orbit = Some(orbit);
        if let Some((reference, add)) = clicked {
            w.board_click(reference, add);
        }
    }
    if let Some(note) = note(w, gpu.is_some()) {
        let p = ui.painter_at(rect);
        if drawn {
            p.rect_filled(rect, 0.0, ui.visuals().extreme_bg_color.gamma_multiply(0.7));
        } else {
            p.rect_filled(rect, 0.0, ui.visuals().extreme_bg_color);
        }
        ui.put(rect, egui::Label::new(note));
    }
}

/// The hover's text for part `reference`: the Board tile's (kind,
/// reference, net) when its scene holds the part, else its designator.
pub fn tooltip(w: &Window, model: &Board3d, reference: &str) -> String {
    let scene = w.board.as_ref().and_then(|b| b.scene.as_ref());
    match scene.and_then(|s| s.owners.get(reference)) {
        Some(o) => format!(
            "{}\n{}\nnet {}",
            o.kind,
            o.reference,
            o.net.as_deref().unwrap_or("none")
        ),
        None => {
            let d = model
                .part(reference)
                .map_or(reference, |p| p.designator.as_str());
            format!("part\n{d}")
        }
    }
}

/// The faces' textures to draw: the Board tile's scene and cut, when it
/// holds this board, fitted to the board's box at `long` pixels on its
/// longer side; the bottom mirrored as the Board tile shows it.
fn side_frames<'a>(w: &'a Window, model: &Board3d, long: u32) -> [Option<SideFrame<'a>>; 2] {
    let held = w
        .board
        .as_ref()
        .filter(|b| Some(&b.id) == w.view3d.board.as_ref());
    let Some((scene, cut)) = held.and_then(|b| Some((b.scene.as_ref()?, b.cut.as_ref()?))) else {
        return [None, None];
    };
    let [wm, hm] = model.size();
    if wm <= 0.0 || hm <= 0.0 {
        return [None, None];
    }
    let longer = wm.max(hm);
    let size = [
        ((f64::from(long) * wm / longer).round() as u32).max(1),
        ((f64::from(long) * hm / longer).round() as u32).max(1),
    ];
    let screen = [f64::from(size[0]), f64::from(size[1])];
    let mm = |nm: i64| nm as f64 / 1e6;
    let b = model.bbox_nm;
    let camera = ryu_app::canvas::Camera {
        centre: [mm(b[0] + b[2]) / 2.0, mm(b[1] + b[3]) / 2.0],
        zoom: (screen[0] / (wm * 1e3)).min(screen[1] / (hm * 1e3)),
    };
    let controls = &w.view3d.controls;
    [false, true].map(|bottom| {
        let skin = crate::core::view3d::skin(model, bottom, &|l| controls.layer_hidden(l));
        let key = {
            use std::hash::{Hash, Hasher};
            let mut h = std::hash::DefaultHasher::new();
            (
                &scene.revision,
                &scene.token,
                size,
                bottom,
                &skin.layers,
                skin.background,
            )
                .hash(&mut h);
            h.finish()
        };
        Some(SideFrame {
            frame: Frame {
                cut,
                background: skin.background,
                layers: skin.layers,
                camera,
                screen,
                mirror: bottom,
                marks: Vec::new(),
                tints: Vec::new(),
                compare: Vec::new(),
                extra: Vec::new(),
                only: BTreeMap::new(),
            },
            size,
            key,
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::view3d::tests::answer;

    /// #2248: in a narrow tile every control is whole, on as many rows as it
    /// takes, and the board's view is as wide as the tile and no wider.
    #[test]
    fn a_narrow_tile_holds_its_controls_and_its_board() {
        use egui_kittest::kittest::Queryable;
        for width in [300.0, 450.0, 620.0, 1000.0] {
            let mut w = Window::for_test();
            w.nav.boards = vec![("b1".into(), "Main".into(), "d1".into())];
            w.view3d.board = Some("b1".into());
            w.view3d.model = Some(Board3d::build(&answer(false)).unwrap());
            let kept = Kept {
                ryucad: Some(Some("ryucad".into())),
                ..Kept::default()
            };
            let mut h = egui_kittest::Harness::builder()
                .with_size(egui::vec2(width, 600.0))
                .build_ui_state(
                    |ui, (w, k, tile): &mut (Window, Kept, egui::Rect)| {
                        *tile = ui.max_rect();
                        show(ui, w, None, k);
                    },
                    (w, kept, egui::Rect::NOTHING),
                );
            h.run_steps(2);
            h.get_by_label("Top").click();
            h.run_steps(2);
            let tile = h.state().2;
            assert!(tile.width() > width - 20.0, "{tile:?}");
            for label in [
                "Top",
                "Bottom",
                "Iso",
                "Side",
                "Components",
                "DNP",
                "Layers",
                "Substrate opacity",
                "Open in ryucad",
                "Board in 3D",
            ] {
                let mut n = 0;
                for found in h.query_all_by_label(label) {
                    let r = found.rect();
                    assert!(
                        r.left() >= tile.left() - 0.5 && r.right() <= tile.right() + 0.5,
                        "{label} at {r:?} in a tile {width} wide"
                    );
                    n += 1;
                }
                assert!(n > 0, "nothing named {label}");
            }
            let view = h.get_by_label("Board in 3D").rect();
            assert!(
                (view.width() - tile.width()).abs() <= 1.0,
                "the view is {view:?} in a tile {width} wide"
            );
            assert!(view.height() > 300.0, "{view:?}");
        }
    }

    /// An adapter to draw on, or none, which fails where one is required.
    fn adapter() -> Option<(wgpu::Adapter, wgpu::Device, wgpu::Queue)> {
        let found = crate::ui::smoke::headless();
        if found.is_none() {
            let required = ["RYUEDA_REQUIRE_GPU", "RYUCAD_REQUIRE_GPU"]
                .iter()
                .any(|k| std::env::var(k).is_ok_and(|v| !v.is_empty()));
            assert!(!required, "no GPU adapter, and RYUEDA_REQUIRE_GPU is set");
            eprintln!("no GPU adapter: skipped");
        }
        found
    }

    #[test]
    fn the_board_draws_in_its_colours_over_the_background() {
        let _one = crate::ui::smoke::one_at_a_time();
        if let Some(card) = adapter() {
            draws_over_the_background(card);
        }
    }

    /// #2952, as `ui::board`'s flat one.
    #[test]
    fn a_board_draws_in_3d_on_an_opengl_card() {
        let _one = crate::ui::smoke::one_at_a_time();
        if let Some(card) = crate::ui::smoke::opengl() {
            draws_over_the_background(card);
        }
    }

    fn draws_over_the_background(
        (adapter, device, queue): (wgpu::Adapter, wgpu::Device, wgpu::Queue),
    ) {
        let b = Board3d::build(&answer(false)).unwrap();
        let (lo, hi) = b.bounds(&|_| None);
        let mut orbit = Orbit::default();
        orbit.view(View::Top);
        orbit.fit(lo, hi, 1.0);
        let meshes = BTreeMap::new();
        let frame = Frame3d {
            board: &b,
            orbit,
            meshes: &meshes,
            shown: (0..b.parts.len())
                .map(|part| Shown3d {
                    part,
                    ghost: false,
                    marked: None,
                })
                .collect(),
            substrate: 1.0,
            sides: [None, None],
            background: [255, 255, 255],
        };
        let mut gpu = Gpu3d::new(&device, &adapter);
        gpu.render(&device, &queue, [64, 64], &frame);
        let (w, h, px) = gpu.read_pixels(&device, &queue).unwrap();
        assert_eq!((w, h), (64, 64));
        let at = |x: u32, y: u32| {
            let i = ((y * w + x) * 4) as usize;
            [px[i], px[i + 1], px[i + 2]]
        };
        // The corner is background, the middle the board's plain face.
        assert_eq!(at(0, 0), [255, 255, 255]);
        assert_ne!(at(48, 32), [255, 255, 255]);
        let shown = &gpu.target.as_ref().unwrap().shown;
        plain::tests::same_as(shown, (&device, &queue), [w, h], &px);
    }

    /// The answer's board, `shown` parts of it, its top red and its bottom
    /// blue on white, drawn from `view` at `opacity`: the linear colour
    /// where the board's `at` (mm) is.
    fn seen(
        gpu: &mut Gpu3d,
        (device, queue): (&wgpu::Device, &wgpu::Queue),
        view: View,
        opacity: f32,
        shown: &[usize],
        at: [f64; 2],
    ) -> [f64; 3] {
        const SIZE: u32 = 128;
        let b = Board3d::build(&answer(false)).unwrap();
        let (lo, hi) = b.bounds(&|_| None);
        let mut orbit = Orbit::default();
        orbit.view(view);
        orbit.fit(lo, hi, 1.0);
        let cut = crate::core::board::Cut {
            revision: String::new(),
            centre: [0, 0],
            layers: BTreeMap::new(),
            overlays: Default::default(),
            compare: Default::default(),
        };
        let side = |background: [u8; 3], key: u64| {
            Some(SideFrame {
                frame: Frame {
                    cut: &cut,
                    background,
                    layers: Vec::new(),
                    camera: ryu_app::canvas::Camera {
                        centre: [0.0, 0.0],
                        zoom: 1.0,
                    },
                    screen: [4.0, 4.0],
                    mirror: false,
                    marks: Vec::new(),
                    tints: Vec::new(),
                    compare: Vec::new(),
                    extra: Vec::new(),
                    only: BTreeMap::new(),
                },
                size: [4, 4],
                key,
            })
        };
        let frame = Frame3d {
            board: &b,
            orbit,
            meshes: &BTreeMap::new(),
            shown: shown
                .iter()
                .map(|&part| Shown3d {
                    part,
                    ghost: false,
                    marked: None,
                })
                .collect(),
            substrate: opacity,
            sides: [side([255, 0, 0], 1), side([0, 0, 255], 2)],
            background: [255, 255, 255],
        };
        gpu.render(device, queue, [SIZE, SIZE], &frame);
        let (w, _, px) = gpu.read_pixels(device, queue).unwrap();
        let centre = b.centre_nm.map(|c| c as f64 / 1e6);
        let z = if view == View::Bottom {
            -f64::from(b.thickness)
        } else {
            0.0
        };
        let p = [(at[0] - centre[0]) / 1e3, (at[1] - centre[1]) / 1e3, z];
        let q = orbit.project(p, 1.0).unwrap();
        let x = ((q[0] + 1.0) / 2.0 * f64::from(SIZE)) as u32;
        let y = ((1.0 - q[1]) / 2.0 * f64::from(SIZE)) as u32;
        let i = ((y * w + x) * 4) as usize;
        let c = linear([px[i], px[i + 1], px[i + 2]], 255);
        [c[0], c[1], c[2]].map(f64::from)
    }

    /// #2014: a translucent board is dimmed by its near face in proportion:
    /// what lies behind that face shows by one less the opacity, at every
    /// opacity and from both sides.
    #[test]
    fn the_substrate_fades_in_proportion() {
        let _one = crate::ui::smoke::one_at_a_time();
        let Some((adapter, device, queue)) = adapter() else {
            return;
        };
        let mut gpu = Gpu3d::new(&device, &adapter);
        let on = (&device, &queue);
        // Clear of the hole and of both parts.
        let at = [10.0, 8.0];
        for (view, other) in [(View::Top, View::Bottom), (View::Bottom, View::Top)] {
            let near = seen(&mut gpu, on, view, 1.0, &[], at);
            let far = seen(&mut gpu, on, other, 1.0, &[], at);
            assert!((0..3).any(|k| (near[k] - far[k]).abs() > 0.5));
            for a in [0.95f32, 0.75, 0.5, 0.1] {
                let got = seen(&mut gpu, on, view, a, &[], at);
                let a = f64::from(a);
                for k in 0..3 {
                    let behind = a * far[k] + (1.0 - a);
                    let want = a * near[k] + (1.0 - a) * behind;
                    assert!(
                        (got[k] - want).abs() < 0.03,
                        "{view:?} at {a}: {got:?}, channel {k} should be {want:.3}"
                    );
                }
            }
        }
    }

    /// #2014: a placeholder beyond a translucent board is dimmed by it, and
    /// one before it isn't.
    #[test]
    fn a_placeholder_beyond_the_board_is_dimmed_by_it() {
        let _one = crate::ui::smoke::one_at_a_time();
        let Some((adapter, device, queue)) = adapter() else {
            return;
        };
        let mut gpu = Gpu3d::new(&device, &adapter);
        let on = (&device, &queue);
        // U1's placeholder stands below the board (`answer`'s part 1).
        let at = [3.6, 3.6];
        let mut moved = |view: View| {
            let bare = seen(&mut gpu, on, view, 0.8, &[], at);
            let with = seen(&mut gpu, on, view, 0.8, &[1], at);
            (0..3)
                .map(|k| (with[k] - bare[k]).abs())
                .fold(0.0, f64::max)
        };
        let (beyond, before) = (moved(View::Top), moved(View::Bottom));
        assert!(beyond < 0.04, "beyond a board at 0.8: {beyond:.3}");
        assert!(before > 0.1, "before it: {before:.3}");
        // What it covers doesn't follow the board's opacity: its share of
        // the pixel, by how far it takes the colour under it to its own.
        let mut share = |a: f32| {
            let bare = seen(&mut gpu, on, View::Bottom, a, &[], at);
            let with = seen(&mut gpu, on, View::Bottom, a, &[1], at);
            (bare[2] - with[2]) / bare[2]
        };
        let (solid, clear) = (share(1.0), share(0.1));
        assert!(
            solid > 0.3 && (solid - clear).abs() < 0.05,
            "its share: {solid:.3} on a solid board, {clear:.3} on a clear one"
        );
    }
}
