//! The 3D tile's drawing (ryueda 19.F, design 1361): ryucad-app's scene
//! pass (ui/scene.rs) cut down to a board. Into an offscreen target
//! registered with egui, as the Board tile's:
//!
//! 1. the opaque pass: the board's walls and stackup bands and every
//!    opaque part's meshes, instanced by key, depth-tested and lit; then
//!    each face of the board: its rings' fans into the stencil (winding,
//!    as the Board pass's: [`crate::ui::board`]), and a quad over the
//!    board's box textured by the Board pass where the stencil is
//!    nonzero, which clears it again;
//! 2. weighted blended order-independent transparency for placeholders
//!    (hatched), ghosts, translucent looks, and the bare board when its
//!    substrate is made translucent;
//! 3. the translucent pass composited over the resolved frame.
//!
//! The faces' textures are the Board pass's, drawn by a [`Gpu`] per side
//! with a frame fitted to the board's box and the side's skin
//! ([`crate::core::view3d::skin`]), again only when their key changes.

use crate::core::view3d::{
    Board3d, GHOST_ALPHA, MeshDraw, Orbit, PLACEHOLDER, PLACEHOLDER_ALPHA, Shown3d,
};
use crate::ui::board::{Frame, Gpu, fit_texture, linear};
use eframe::wgpu;
use std::collections::BTreeMap;
use std::sync::Arc;
use wgpu::util::DeviceExt;

const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8UnormSrgb;
/// The same pixels for egui (see `ui::board`).
const SHOWN: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;
/// Depth, and the stencil the faces are cut by.
const DEPTH: wgpu::TextureFormat = wgpu::TextureFormat::Depth24PlusStencil8;
const ACCUM: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;
const REVEAL: wgpu::TextureFormat = wgpu::TextureFormat::R8Unorm;

const SHADER: &str = r#"
struct U { m: mat4x4<f32>, light: vec4<f32> };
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

// The stencil's fans: no colour.
@vertex fn vs_fan(@location(0) p: vec3<f32>) -> @builtin(position) vec4<f32> {
    return u.m * vec4<f32>(p, 1.0);
}
@fragment fn fs_fan() -> @location(0) vec4<f32> { return vec4<f32>(0.0); }
@fragment fn fs_fan_oit() -> Oit { var o: Oit; return o; }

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
@fragment fn fs_face_glass(i: FOut) -> Oit {
    return oit(vec4<f32>(face(i), u.light.w), i.clip.z);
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
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Vertex {
    pos: [f32; 3],
    normal: [f32; 3],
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
    shown: wgpu::TextureView,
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
/// straight into `resolved`, cleared to `clear`.
fn attach<'a>(
    ms: &'a Option<wgpu::TextureView>,
    resolved: &'a wgpu::TextureView,
    clear: wgpu::Color,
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
            load: wgpu::LoadOp::Clear(clear),
            store: wgpu::StoreOp::Store,
        },
    })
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
    fan_oit: wgpu::RenderPipeline,
    face: wgpu::RenderPipeline,
    face_glass: wgpu::RenderPipeline,
    composite: wgpu::RenderPipeline,
    board: Option<BoardBuffers>,
    meshes: BTreeMap<String, (Arc<MeshDraw>, wgpu::Buffer)>,
    sides: [Side; 2],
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
            no_stencil,
        );
        let fan = pipeline(
            "ryueda 3d fans",
            &scene_layout,
            ("vs_fan", "fs_fan"),
            &fan_buffers,
            &silent(&opaque_targets),
            false,
            fan_stencil.clone(),
        );
        let fan_oit = pipeline(
            "ryueda 3d fans oit",
            &scene_layout,
            ("vs_fan", "fs_fan_oit"),
            &fan_buffers,
            &silent(&oit_targets),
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
        let face_glass = pipeline(
            "ryueda 3d faces glass",
            &face_layout,
            ("vs_face", "fs_face_glass"),
            &face_buffers,
            &oit_targets,
            false,
            face_stencil,
        );
        let composite = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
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
            multisample: Default::default(),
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
        });
        Gpu3d {
            samples,
            adapter: adapter.clone(),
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
            fan_oit,
            face,
            face_glass,
            composite,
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
            &[SHOWN],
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
            shown: resolved.create_view(&wgpu::TextureViewDescriptor {
                format: Some(SHOWN),
                ..Default::default()
            }),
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
            }),
        );
        // The instances: the board's first, then each part's models by
        // key, the opaque ones before the ghosts.
        let mut opaque: BTreeMap<&str, Vec<Instance>> = BTreeMap::new();
        let mut ghosts: BTreeMap<&str, Vec<Instance>> = BTreeMap::new();
        let mut placeholders: Vec<Vertex> = Vec::new();
        for s in &frame.shown {
            let Some(p) = b.parts.get(s.part) else {
                continue;
            };
            let opacity = if s.ghost { GHOST_ALPHA } else { 1.0 };
            for i in &p.models {
                if !self.meshes.contains_key(&i.key) {
                    continue;
                }
                let to = if s.ghost { &mut ghosts } else { &mut opaque };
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
                        placeholders.push(Vertex {
                            pos,
                            normal,
                            colour,
                        });
                    }
                }
            }
        }
        let mut instances = vec![Instance::new(IDENTITY, None, substrate)];
        let mut runs: Vec<(&str, std::ops::Range<u32>, bool)> = Vec::new();
        for (group, ghost) in [(&opaque, false), (&ghosts, true)] {
            for (k, list) in group {
                let start = instances.len() as u32;
                instances.extend_from_slice(list);
                runs.push((k, start..instances.len() as u32, ghost));
            }
        }
        let instance_buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("ryueda 3d instances"),
            contents: bytemuck::cast_slice(&instances),
            usage: wgpu::BufferUsages::VERTEX,
        });
        let placeholder_buffer = (!placeholders.is_empty()).then(|| {
            device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("ryueda 3d placeholders"),
                contents: bytemuck::cast_slice(&placeholders),
                usage: wgpu::BufferUsages::VERTEX,
            })
        });
        let translucent_board = substrate < 1.0;
        let any_glass = translucent_board
            || placeholder_buffer.is_some()
            || runs.iter().any(|(k, _, ghost)| {
                *ghost || self.meshes[*k].0.opaque < self.meshes[*k].0.vertices.len()
            });
        let t = self.target.as_ref().expect("just made");
        let board = self.board.as_ref().expect("uploaded");
        let plain = self.plain.as_ref().expect("made");
        let side_bind = |i: usize| self.sides[i].bind.as_ref().unwrap_or(plain);
        let bg = linear(frame.background, 255).map(f64::from);
        let mut enc = device.create_command_encoder(&Default::default());
        {
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("ryueda 3d"),
                color_attachments: &[attach(
                    &t.msaa,
                    &t.view,
                    wgpu::Color {
                        r: bg[0],
                        g: bg[1],
                        b: bg[2],
                        a: 1.0,
                    },
                )],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &t.depth,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(1.0),
                        store: wgpu::StoreOp::Store,
                    }),
                    stencil_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(0),
                        store: wgpu::StoreOp::Store,
                    }),
                }),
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
            for (k, r, ghost) in &runs {
                let (m, buffer) = &self.meshes[*k];
                if *ghost || m.opaque == 0 {
                    continue;
                }
                pass.set_vertex_buffer(0, buffer.slice(..));
                pass.draw(0..m.opaque as u32, r.clone());
            }
            if !translucent_board {
                for i in 0..2 {
                    let (fans, n) = &board.fans[i];
                    if *n == 0 {
                        continue;
                    }
                    pass.set_pipeline(&self.fan);
                    pass.set_stencil_reference(0);
                    pass.set_vertex_buffer(0, fans.slice(..));
                    pass.draw(0..*n, 0..1);
                    pass.set_pipeline(&self.face);
                    pass.set_bind_group(1, side_bind(i), &[]);
                    pass.set_vertex_buffer(0, board.faces[i].slice(..));
                    pass.draw(0..6, 0..1);
                }
            }
        }
        if any_glass {
            {
                let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("ryueda 3d translucent"),
                    color_attachments: &[
                        attach(&t.accum, &t.accum_resolved, wgpu::Color::TRANSPARENT),
                        attach(&t.reveal, &t.reveal_resolved, wgpu::Color::WHITE),
                    ],
                    depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                        view: &t.depth,
                        depth_ops: Some(wgpu::Operations {
                            load: wgpu::LoadOp::Load,
                            store: wgpu::StoreOp::Discard,
                        }),
                        stencil_ops: Some(wgpu::Operations {
                            load: wgpu::LoadOp::Load,
                            store: wgpu::StoreOp::Discard,
                        }),
                    }),
                    timestamp_writes: None,
                    occlusion_query_set: None,
                    multiview_mask: None,
                });
                pass.set_bind_group(0, &self.bind, &[]);
                pass.set_vertex_buffer(1, instance_buffer.slice(..));
                pass.set_pipeline(&self.glass);
                if translucent_board && board.solid_n > 0 {
                    pass.set_vertex_buffer(0, board.solid.slice(..));
                    pass.draw(0..board.solid_n, 0..1);
                }
                for (k, r, ghost) in &runs {
                    let (m, buffer) = &self.meshes[*k];
                    let from = if *ghost { 0 } else { m.opaque as u32 };
                    let to = m.vertices.len() as u32;
                    if from == to {
                        continue;
                    }
                    pass.set_vertex_buffer(0, buffer.slice(..));
                    pass.draw(from..to, r.clone());
                }
                if let Some(p) = &placeholder_buffer {
                    pass.set_pipeline(&self.hatch);
                    pass.set_vertex_buffer(0, p.slice(..));
                    pass.draw(0..placeholders.len() as u32, 0..1);
                }
                if translucent_board {
                    for i in 0..2 {
                        let (fans, n) = &board.fans[i];
                        if *n == 0 {
                            continue;
                        }
                        pass.set_pipeline(&self.fan_oit);
                        pass.set_stencil_reference(0);
                        pass.set_vertex_buffer(0, fans.slice(..));
                        pass.draw(0..*n, 0..1);
                        pass.set_pipeline(&self.face_glass);
                        pass.set_bind_group(1, side_bind(i), &[]);
                        pass.set_vertex_buffer(0, board.faces[i].slice(..));
                        pass.draw(0..6, 0..1);
                    }
                }
            }
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("ryueda 3d composite"),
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
            pass.set_pipeline(&self.composite);
            pass.set_bind_group(0, &t.composite, &[]);
            pass.draw(0..3, 0..1);
        }
        queue.submit([enc.finish()]);
        &self.target.as_ref().expect("just made").shown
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::view3d::{View, tests::answer};

    #[test]
    fn the_board_draws_in_its_colours_over_the_background() {
        let _one = crate::ui::smoke::one_at_a_time();
        let Some((adapter, device, queue)) = crate::ui::smoke::headless() else {
            let required = ["RYUEDA_REQUIRE_GPU", "RYUCAD_REQUIRE_GPU"]
                .iter()
                .any(|k| std::env::var(k).is_ok_and(|v| !v.is_empty()));
            assert!(!required, "no GPU adapter, and RYUEDA_REQUIRE_GPU is set");
            eprintln!("no GPU adapter: skipped");
            return;
        };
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
    }
}
