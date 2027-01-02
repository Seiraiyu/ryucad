//! The Board tile's drawing (design 1035): fans into a stencil by their
//! winding (front faces increment it, back faces decrement it), then each
//! layer's colour where the stencil is nonzero. Mirrors ryucad-app's
//! viewport (ui/view.rs, ui/scene.rs): an offscreen target registered with
//! egui as a native texture.
//!
//! Each ring fans from its own first point, oriented by the cut (outer
//! counter-clockwise, holes clockwise: [`Cut`]), so a sample's sum is the
//! number of polygons covering it: nonzero exactly in the layer's union,
//! where owners overlap too (the stencil wraps at 256, far above any
//! board's overlap). Mirroring turns every triangle over, which only
//! negates the sum. Triangles of a fan that share an edge share its two
//! vertices bit for bit, and the rasteriser's rules (wgpu's, Vulkan's,
//! D3D's and Metal's top-left rule) give each sample on a shared edge to
//! exactly one of them, so the rays from the anchor leave no seam.

use crate::core::board::{Board, Cut, Fans, Layers, OVERLAYS, Side};
use crate::core::outline::{self, Coarse};
use eframe::wgpu;
use ryu_app::canvas::Camera;
use std::collections::BTreeMap;
use std::sync::Arc;
use wgpu::util::DeviceExt;

pub use super::plain::SRGB as FORMAT;
const STENCIL: wgpu::TextureFormat = wgpu::TextureFormat::Depth24PlusStencil8;

const SHADER: &str = r#"
struct U { scale: vec2<f32>, offset: vec2<f32>, colour: vec4<f32> };
@group(0) @binding(0) var<uniform> u: U;
@vertex fn vs(@location(0) p: vec2<f32>) -> @builtin(position) vec4<f32> {
    return vec4<f32>(p * u.scale + u.offset, 0.0, 1.0);
}
@fragment fn fs() -> @location(0) vec4<f32> { return u.colour; }
"#;

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Uniforms {
    scale: [f32; 2],
    offset: [f32; 2],
    colour: [f32; 4],
}

pub use crate::core::board::Shown;

/// One frame of the Board tile.
pub struct Frame<'a> {
    pub cut: &'a Cut,
    /// The board's background, sRGB.
    pub background: [u8; 3],
    /// The visible layers, drawn in this order (bottom first).
    pub layers: Vec<Shown>,
    /// In board millimetres, y up; `zoom` is screen units per mm.
    pub camera: Camera,
    /// The screen the camera looks at, in the camera's units (egui's
    /// points in the tile); the texture is stretched over it.
    pub screen: [f64; 2],
    /// Seen from below: x mirrored about the camera's centre.
    pub mirror: bool,
    /// Owners drawn over the layers, each in one colour (sRGB) at alpha
    /// 255, on every visible layer.
    pub marks: Vec<(String, [u8; 3])>,
    /// A compare's marks, each owner tinted in one colour at
    /// [`crate::core::paint::TINT_ALPHA`] on every visible layer, before
    /// [`Frame::marks`] (plan 14.B).
    pub tints: Vec<(String, [u8; 3])>,
    /// A compare's dashed groups (`ghost`, `leader`) and their colours,
    /// drawn after the marks and before the overlays (plan 14.B); empty
    /// without a compare.
    pub compare: Vec<(&'static str, [u8; 3])>,
    /// Strokes among `layers` that aren't the cut's (`<layer>:edge`,
    /// `<layer>:pours`), with their fans (ryueda 19.B).
    pub extra: Vec<(String, Arc<Fans>)>,
    /// Layers drawn over these vertex ranges only, their other owners
    /// left out (pours drawn as outlines, holes off the current layer).
    pub only: BTreeMap<String, Vec<std::ops::Range<usize>>>,
}

/// A board's compare groups and their colours: its ghosts in the removed
/// colour, its leaders in the changed one (plan 14.B); none without a
/// compare.
pub fn compare_groups(board: &crate::core::board::Board) -> Vec<(&'static str, [u8; 3])> {
    board
        .compare
        .as_ref()
        .map(|c| vec![("ghost", c.removed), ("leader", c.changed)])
        .unwrap_or_default()
}

impl<'a> Frame<'a> {
    /// The whole board in `size` (pixels, which are the screen's units
    /// here), a margin of 4 % round it, seen from above, every layer.
    pub fn fitted(cut: &'a Cut, board: &Board, size: [u32; 2]) -> Frame<'a> {
        let screen = [f64::from(size[0]), f64::from(size[1])];
        let b = board.bbox;
        let mm = |nm: i64| nm as f64 / 1e6;
        let mut camera = Camera::fit([mm(b[2] - b[0]), mm(b[3] - b[1])], screen);
        camera.centre = [mm(b[0] + b[2]) / 2.0, mm(b[1] + b[3]) / 2.0];
        Frame {
            cut,
            background: board.background,
            layers: Frame::ordered(board, false),
            camera,
            screen,
            mirror: false,
            marks: Vec::new(),
            tints: Vec::new(),
            compare: compare_groups(board),
            extra: Vec::new(),
            only: BTreeMap::new(),
        }
    }

    /// Every layer of `board` in `board render`'s order by kind, the far
    /// side's first, as the All preset shows them before a current layer
    /// is drawn last.
    pub fn ordered(board: &Board, from_below: bool) -> Vec<Shown> {
        let side = if from_below { Side::Bottom } else { Side::Top };
        Layers::default()
            .visible(board, side)
            .into_iter()
            .map(|l| (l.name.clone(), l.colour, l.alpha, l.cut))
            .collect()
    }

    /// Millimetres from the cut's centre to clip space: `[scale, offset]`.
    fn transform(&self) -> ([f32; 2], [f32; 2]) {
        let c = self.camera.centre;
        let origin = [
            self.cut.centre[0] as f64 / 1e6 - c[0],
            self.cut.centre[1] as f64 / 1e6 - c[1],
        ];
        let flip = if self.mirror { -1.0 } else { 1.0 };
        let k = [
            flip * 2.0 * self.camera.zoom / self.screen[0].max(1e-9),
            2.0 * self.camera.zoom / self.screen[1].max(1e-9),
        ];
        (
            [k[0] as f32, k[1] as f32],
            [(origin[0] * k[0]) as f32, (origin[1] * k[1]) as f32],
        )
    }
}

/// sRGB to linear: the target is sRGB, its blending linear. ryucad-app's
/// `ui::scene::linear`, copied.
pub(crate) fn linear(c: [u8; 3], alpha: u8) -> [f32; 4] {
    let l = |x: u8| {
        let x = f32::from(x) / 255.0;
        if x <= 0.04045 {
            x / 12.92
        } else {
            ((x + 0.055) / 1.055).powf(2.4)
        }
    };
    [l(c[0]), l(c[1]), l(c[2]), f32::from(alpha) / 255.0]
}

/// `size` in pixels, at least one each way, shrunk by one factor until
/// neither side passes `max`: ryucad-app's `ui::scene::fit_texture`.
pub(crate) fn fit_texture(size: [u32; 2], max: u32) -> [u32; 2] {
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

pub struct Gpu {
    samples: u32,
    mark: wgpu::RenderPipeline,
    /// Sets the stencil under triangles (a union, for overlays whose
    /// triangles overlap).
    fill: wgpu::RenderPipeline,
    cover: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
    /// One uniform buffer and bind group per draw, grown as needed.
    uniforms: Vec<(wgpu::Buffer, wgpu::BindGroup)>,
    /// The fans uploaded, by layer: the layer's fans they hold (kept, so
    /// a later cut that shares them is known by pointer), and a large
    /// layer's thinned ones. A write re-uploads only the layers it changed.
    buffers: BTreeMap<String, Uploaded>,
    /// All of clip space, for the covers.
    quad: wgpu::Buffer,
    /// The overlays' triangles, rewritten every frame, and its capacity
    /// in vertices.
    overlays: Option<(wgpu::Buffer, usize)>,
    plain: super::plain::Plain,
    target: Option<Target>,
}

struct Uploaded {
    fans: Arc<Fans>,
    buffer: wgpu::Buffer,
    thinned: Thinned,
}

/// A large layer's thinned fans, drawn instead where nobody could tell
/// (#2951). They are made beside the window, which draws the whole fans
/// until then: neither opening a board nor a write waits for them.
enum Thinned {
    No,
    Making(std::sync::mpsc::Receiver<Coarse>),
    Made(Coarse, wgpu::Buffer),
}

impl Thinned {
    fn start(fans: &Arc<Fans>) -> Thinned {
        if fans.len() < outline::LARGE {
            return Thinned::No;
        }
        let (send, made) = std::sync::mpsc::channel();
        let fans = Arc::clone(fans);
        std::thread::spawn(move || {
            // Nobody left to take it when the layer changed meanwhile.
            let _ = send.send(Coarse::of(&fans));
        });
        Thinned::Making(made)
    }
}

struct Target {
    size: [u32; 2],
    resolved: wgpu::Texture,
    view: wgpu::TextureView,
    shown: super::plain::Shown,
    msaa: Option<wgpu::TextureView>,
    stencil: wgpu::TextureView,
}

fn upload(device: &wgpu::Device, vertices: &[[f32; 2]]) -> wgpu::Buffer {
    device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some("ryueda board fans"),
        contents: bytemuck::cast_slice(vertices),
        usage: wgpu::BufferUsages::VERTEX,
    })
}

/// A draw of the pass.
enum Draw {
    /// Add the winding of `vertices` of a layer's fans to the stencil, of
    /// its thinned ones when true.
    Mark(String, std::ops::Range<u32>, bool),
    /// Set the stencil under `vertices` of the overlays.
    Fill(std::ops::Range<u32>),
    /// Colour where the stencil is nonzero, and clear it.
    Cover,
}

impl Gpu {
    /// The pass for `device`, multisampled 4 times if `adapter` can for
    /// both the colour and the stencil.
    pub fn new(device: &wgpu::Device, adapter: &wgpu::Adapter) -> Gpu {
        let flags = |f| adapter.get_texture_format_features(f).flags;
        let can = |f| flags(f).sample_count_supported(4);
        let resolves = flags(FORMAT).contains(wgpu::TextureFormatFeatureFlags::MULTISAMPLE_RESOLVE);
        let samples = if can(FORMAT) && can(STENCIL) && resolves {
            4
        } else {
            1
        };
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("ryueda board"),
            source: wgpu::ShaderSource::Wgsl(SHADER.into()),
        });
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("ryueda board uniforms"),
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
        let pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("ryueda board"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let face = |pass_op, compare| wgpu::StencilFaceState {
            compare,
            fail_op: wgpu::StencilOperation::Keep,
            depth_fail_op: wgpu::StencilOperation::Keep,
            pass_op,
        };
        let pipe = |stencil: wgpu::StencilState, writes: wgpu::ColorWrites| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("ryueda board"),
                layout: Some(&pl),
                vertex: wgpu::VertexState {
                    module: &module,
                    entry_point: Some("vs"),
                    compilation_options: Default::default(),
                    buffers: &[Some(wgpu::VertexBufferLayout {
                        array_stride: 8,
                        step_mode: wgpu::VertexStepMode::Vertex,
                        attributes: &wgpu::vertex_attr_array![0 => Float32x2],
                    })],
                },
                fragment: Some(wgpu::FragmentState {
                    module: &module,
                    entry_point: Some("fs"),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format: FORMAT,
                        blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                        write_mask: writes,
                    })],
                }),
                primitive: wgpu::PrimitiveState {
                    cull_mode: None,
                    ..Default::default()
                },
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: STENCIL,
                    depth_write_enabled: Some(false),
                    depth_compare: Some(wgpu::CompareFunction::Always),
                    stencil,
                    bias: Default::default(),
                }),
                multisample: wgpu::MultisampleState {
                    count: samples,
                    ..Default::default()
                },
                multiview_mask: None,
                cache: None,
            })
        };
        let both = |f: wgpu::StencilFaceState, read_mask, write_mask| wgpu::StencilState {
            front: f,
            back: f,
            read_mask,
            write_mask,
        };
        // Nonzero winding: an even-odd Invert cancelled wherever two
        // owners (or two of one owner's shapes) overlapped on a layer.
        let mark = pipe(
            wgpu::StencilState {
                front: face(
                    wgpu::StencilOperation::IncrementWrap,
                    wgpu::CompareFunction::Always,
                ),
                back: face(
                    wgpu::StencilOperation::DecrementWrap,
                    wgpu::CompareFunction::Always,
                ),
                read_mask: 0xff,
                write_mask: 0xff,
            },
            wgpu::ColorWrites::empty(),
        );
        let fill = pipe(
            both(
                face(
                    wgpu::StencilOperation::Replace,
                    wgpu::CompareFunction::Always,
                ),
                0xff,
                0x01,
            ),
            wgpu::ColorWrites::empty(),
        );
        let cover = pipe(
            both(
                face(
                    wgpu::StencilOperation::Zero,
                    wgpu::CompareFunction::NotEqual,
                ),
                0xff,
                0xff,
            ),
            wgpu::ColorWrites::ALL,
        );
        let corners: [[f32; 2]; 6] = [
            [-1.0, -1.0],
            [1.0, -1.0],
            [1.0, 1.0],
            [-1.0, -1.0],
            [1.0, 1.0],
            [-1.0, 1.0],
        ];
        let quad = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("ryueda board quad"),
            contents: bytemuck::cast_slice(&corners),
            usage: wgpu::BufferUsages::VERTEX,
        });
        Gpu {
            samples,
            mark,
            fill,
            cover,
            layout,
            uniforms: Vec::new(),
            buffers: BTreeMap::new(),
            quad,
            overlays: None,
            plain: super::plain::Plain::new(device, adapter),
            target: None,
        }
    }

    /// 4 with multisampling, else 1.
    pub fn samples(&self) -> u32 {
        self.samples
    }

    /// Uploads `cut`'s fans and the frame's `extra` strokes not yet
    /// uploaded, dropping any others (one board at a time).
    fn upload(&mut self, device: &wgpu::Device, cut: &Cut, extra: &[(String, Arc<Fans>)]) {
        let held = |layer: &str| {
            cut.layers
                .get(layer)
                .or_else(|| extra.iter().find(|(name, _)| name == layer).map(|(_, f)| f))
        };
        self.buffers
            .retain(|layer, u| held(layer).is_some_and(|f| Arc::ptr_eq(f, &u.fans)));
        // The strokes among the layers aren't outlines to thin.
        let layers = cut.layers.iter().map(|(name, f)| (name, f, true));
        let strokes = extra.iter().map(|(name, f)| (name, f, false));
        for (layer, fans, outlines) in layers.chain(strokes) {
            if fans.is_empty() || self.buffers.contains_key(layer) {
                continue;
            }
            let uploaded = Uploaded {
                fans: Arc::clone(fans),
                buffer: upload(device, &fans.vertices),
                thinned: if outlines {
                    Thinned::start(fans)
                } else {
                    Thinned::No
                },
            };
            self.buffers.insert(layer.clone(), uploaded);
        }
        for u in self.buffers.values_mut() {
            let Thinned::Making(made) = &u.thinned else {
                continue;
            };
            match made.try_recv() {
                Ok(mut c) => {
                    let buffer = upload(device, &c.vertices);
                    // On the card now: only where its owners are is asked.
                    c.vertices = Vec::new();
                    u.thinned = Thinned::Made(c, buffer);
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => {}
                Err(std::sync::mpsc::TryRecvError::Disconnected) => u.thinned = Thinned::No,
            }
        }
    }

    /// Writes `cut`'s overlays and then its compare's dashes (plan 14.B)
    /// into one buffer, growing it when they outgrow it.
    fn upload_overlays(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, cut: &Cut) {
        let n = cut.overlays.len() + cut.compare.len();
        if n == 0 {
            return;
        }
        if self.overlays.as_ref().is_none_or(|(_, cap)| *cap < n) {
            let cap = n.next_power_of_two();
            let buffer = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("ryueda board overlays"),
                size: (cap * std::mem::size_of::<[f32; 2]>()) as u64,
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            self.overlays = Some((buffer, cap));
        }
        let (buffer, _) = self.overlays.as_ref().expect("just made");
        queue.write_buffer(buffer, 0, bytemuck::cast_slice(&cut.overlays.vertices));
        if !cut.compare.is_empty() {
            let at = (cut.overlays.len() * std::mem::size_of::<[f32; 2]>()) as u64;
            queue.write_buffer(buffer, at, bytemuck::cast_slice(&cut.compare.vertices));
        }
    }

    fn target(&mut self, device: &wgpu::Device, size: [u32; 2]) {
        if self.target.as_ref().is_some_and(|t| t.size == size) {
            return;
        }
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
        let resolved = tex(
            "ryueda board",
            FORMAT,
            1,
            attach | wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_SRC,
            self.plain.views(),
        );
        let msaa = (self.samples > 1).then(|| {
            tex("ryueda board msaa", FORMAT, self.samples, attach, &[])
                .create_view(&Default::default())
        });
        let stencil = tex("ryueda board stencil", STENCIL, self.samples, attach, &[])
            .create_view(&Default::default());
        self.target = Some(Target {
            size,
            view: resolved.create_view(&Default::default()),
            shown: self.plain.shown(device, &resolved),
            resolved,
            msaa,
            stencil,
        });
    }

    /// Writes `u` to the `i`th uniform buffer, made if it isn't yet.
    fn uniform(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, i: usize, u: Uniforms) {
        while self.uniforms.len() <= i {
            let buffer = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("ryueda board uniforms"),
                size: std::mem::size_of::<Uniforms>() as u64,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("ryueda board uniforms"),
                layout: &self.layout,
                entries: &[wgpu::BindGroupEntry {
                    binding: 0,
                    resource: buffer.as_entire_binding(),
                }],
            });
            self.uniforms.push((buffer, bind));
        }
        queue.write_buffer(&self.uniforms[i].0, 0, bytemuck::bytes_of(&u));
    }

    /// Draws `frame` into the tile's texture, `size` pixels big (shrunk
    /// to the device's largest texture), and returns the view to show in
    /// egui.
    pub fn render(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        size: [u32; 2],
        frame: &Frame,
    ) -> &wgpu::TextureView {
        let size = fit_texture(size, device.limits().max_texture_dimension_2d);
        self.upload(device, frame.cut, &frame.extra);
        self.upload_overlays(device, queue, frame.cut);
        self.target(device, size);
        let (scale, offset) = frame.transform();
        // The draws and their uniforms: each layer's fans then its cover,
        // then each mark's owner's ranges and a cover in its colour, then
        // each overlay group's triangles and a cover in its colour.
        let mut draws: Vec<(Draw, Uniforms)> = Vec::new();
        let at = |colour| Uniforms {
            scale,
            offset,
            colour,
        };
        let full = |colour| Uniforms {
            scale: [1.0, 1.0],
            offset: [0.0, 0.0],
            colour,
        };
        // The texture's pixels a millimetre, its finer way.
        let pixels = frame.camera.zoom
            * (f64::from(size[0]) / frame.screen[0].max(1e-9))
                .max(f64::from(size[1]) / frame.screen[1].max(1e-9));
        let thinned = outline::enough(pixels);
        // `r` of a layer's fans, thinned where it can't be told. A mark's
        // too: it covers just what its layer drew.
        let mark = |name: &str, u: &Uploaded, r: std::ops::Range<usize>| {
            let coarse = match &u.thinned {
                Thinned::Made(c, _) if thinned => c.range(&r),
                _ => None,
            };
            let (r, thin) = coarse.map_or((r, false), |c| (c, true));
            Draw::Mark(name.to_owned(), r.start as u32..r.end as u32, thin)
        };
        for (name, colour, alpha, cuts) in &frame.layers {
            let Some(u) = self.buffers.get(name) else {
                continue;
            };
            let ink = if *cuts {
                linear(frame.background, 255)
            } else {
                linear(*colour, *alpha)
            };
            match frame.only.get(name) {
                Some(runs) => {
                    for r in runs.iter().filter(|r| !r.is_empty()) {
                        draws.push((mark(name, u, r.clone()), at([0.0; 4])));
                    }
                }
                None => draws.push((mark(name, u, 0..u.fans.len()), at([0.0; 4]))),
            }
            draws.push((Draw::Cover, full(ink)));
        }
        // A compare's tints, then the marks over them: a cover per layer,
        // each layer's polygons wound alone.
        let tints = frame
            .tints
            .iter()
            .map(|(o, c)| (o, *c, crate::core::paint::TINT_ALPHA));
        let marks = frame.marks.iter().map(|(o, c)| (o, *c, 255));
        for (owner, colour, alpha) in tints.chain(marks) {
            for (name, _, _, _) in &frame.layers {
                if let Some(r) = frame.cut.range(name, owner).filter(|r| !r.is_empty())
                    && let Some(u) = self.buffers.get(name)
                {
                    draws.push((mark(name, u, r), at([0.0; 4])));
                    draws.push((Draw::Cover, full(linear(colour, alpha))));
                }
            }
        }
        // The compare's dashes, after the overlays' vertices in their
        // buffer (plan 14.B).
        let past = frame.cut.overlays.len() as u32;
        for (group, colour) in &frame.compare {
            if let Some(r) = frame
                .cut
                .compare
                .owners
                .get(*group)
                .filter(|r| !r.is_empty())
            {
                let r = past + r.start as u32..past + r.end as u32;
                draws.push((Draw::Fill(r), at([0.0; 4])));
                draws.push((Draw::Cover, full(linear(*colour, 255))));
            }
        }
        for (group, colour) in OVERLAYS {
            if let Some(r) = frame
                .cut
                .overlays
                .owners
                .get(group)
                .filter(|r| !r.is_empty())
            {
                let r = r.start as u32..r.end as u32;
                draws.push((Draw::Fill(r), at([0.0; 4])));
                draws.push((Draw::Cover, full(linear(colour, 255))));
            }
        }
        for (i, (_, u)) in draws.iter().enumerate() {
            self.uniform(device, queue, i, *u);
        }
        let t = self.target.as_ref().expect("just made");
        let bg = linear(frame.background, 255).map(f64::from);
        let mut enc = device.create_command_encoder(&Default::default());
        {
            let (view, resolve_target) = match &t.msaa {
                Some(ms) => (ms, Some(&t.view)),
                None => (&t.view, None),
            };
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("ryueda board"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view,
                    resolve_target,
                    depth_slice: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color {
                            r: bg[0],
                            g: bg[1],
                            b: bg[2],
                            a: 1.0,
                        }),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &t.stencil,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(1.0),
                        store: wgpu::StoreOp::Discard,
                    }),
                    stencil_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(0),
                        store: wgpu::StoreOp::Discard,
                    }),
                }),
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            for (i, (d, _)) in draws.iter().enumerate() {
                pass.set_bind_group(0, &self.uniforms[i].1, &[]);
                // A fill replaces with 1; a cover tests against 0.
                pass.set_stencil_reference(u32::from(matches!(d, Draw::Fill(_))));
                match d {
                    Draw::Mark(layer, r, thin) => {
                        let u = &self.buffers[layer];
                        let buffer = match &u.thinned {
                            Thinned::Made(_, buffer) if *thin => buffer,
                            _ => &u.buffer,
                        };
                        pass.set_pipeline(&self.mark);
                        pass.set_vertex_buffer(0, buffer.slice(..));
                        pass.draw(r.clone(), 0..1);
                    }
                    Draw::Fill(r) => {
                        let (buffer, _) = self.overlays.as_ref().expect("uploaded");
                        pass.set_pipeline(&self.fill);
                        pass.set_vertex_buffer(0, buffer.slice(..));
                        pass.draw(r.clone(), 0..1);
                    }
                    Draw::Cover => {
                        pass.set_pipeline(&self.cover);
                        pass.set_vertex_buffer(0, self.quad.slice(..));
                        pass.draw(0..6, 0..1);
                    }
                }
            }
        }
        let t = self.target.as_ref().expect("just made");
        self.plain.refresh(&mut enc, &t.shown);
        queue.submit([enc.finish()]);
        &t.shown.view
    }

    /// The last frame's texture as an sRGB view, for sampling (the 3D
    /// tile's faces, ryueda 19.F); `None` before the first frame.
    pub fn sampled(&self) -> Option<&wgpu::TextureView> {
        self.target.as_ref().map(|t| &t.view)
    }

    /// The last frame's pixels, RGBA (sRGB), rows top first: ryucad-app's
    /// `ui::scene::Scene::read_pixels`.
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

    /// [`Gpu::render`], then [`Gpu::read_pixels`]: the tests' and the
    /// snapshots' picture (empty if it can't be read).
    pub fn render_and_read(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        size: [u32; 2],
        frame: &Frame,
    ) -> Vec<u8> {
        self.render(device, queue, size, frame);
        self.read_pixels(device, queue)
            .map(|(_, _, px)| px)
            .unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::board::tests::square_with_hole_on_two_layers;
    use crate::core::board::{Cut, Owner};
    use std::sync::Arc;

    fn gpu() -> Option<(wgpu::Adapter, wgpu::Device, wgpu::Queue)> {
        let g = crate::ui::smoke::headless();
        if g.is_none() {
            let required = ["RYUEDA_REQUIRE_GPU", "RYUCAD_REQUIRE_GPU"]
                .iter()
                .any(|k| std::env::var(k).is_ok_and(|v| !v.is_empty()));
            assert!(!required, "no GPU adapter, and RYUEDA_REQUIRE_GPU is set");
            eprintln!("no GPU adapter: skipped");
        }
        g
    }

    const N: usize = 100;

    fn at(px: &[u8], x: usize, y: usize) -> [u8; 3] {
        let i = (y * N + x) * 4;
        [px[i], px[i + 1], px[i + 2]]
    }

    #[test]
    fn an_outlined_pour_draws_its_boundary_not_its_fill() {
        let _one = crate::ui::smoke::one_at_a_time();
        let Some((adapter, device, queue)) = gpu() else {
            return;
        };
        let board = square_with_hole_on_two_layers();
        let cut = Cut::of(&board);
        let mut g = Gpu::new(&device, &adapter);
        let size = [N as u32; 2];
        let looks = crate::core::board::Looks::from_json(
            &serde_json::json!({"copper.top": {"outlined": true}}),
        );
        let d = Layers::default().frame(
            &board,
            Side::Top,
            &looks,
            &cut,
            &mut crate::core::board::Strokes::default(),
        );
        let mut f = Frame::fitted(&cut, &board, size);
        (f.layers, f.extra, f.only) = (d.layers, d.extra, d.only);
        let px = g.render_and_read(&device, &queue, size, &f);
        // Inside the ring the bottom's blue shows through: the top's pour
        // isn't filled.
        let inside = at(&px, 20, 50);
        assert!(inside[2] > inside[0], "{inside:?}");
        // Its boundary is: an orange pixel near the board's left edge.
        assert!(
            (0..12).any(|x| {
                let p = at(&px, x, 50);
                p[0] > p[2]
            }),
            "the outline"
        );
        assert_eq!(at(&px, 50, 50), board.background, "the hole");
    }

    /// #2951: a large layer is drawn thinned where that is within an eighth
    /// of a pixel. Pads a pixel apart stay apart, a small hole stays open,
    /// and the picture is the whole outlines' but for a shade at edges;
    /// zoomed in past that, it is theirs exactly.
    #[test]
    fn a_large_layer_thinned_keeps_its_gaps_and_holes() {
        use crate::core::outline;
        let _one = crate::ui::smoke::one_at_a_time();
        let Some((adapter, device, queue)) = gpu() else {
            return;
        };
        // 2,025 pads of 160 points each, half a millimetre wide and a
        // pixel apart at the closest zoom thinned, each with a hole.
        let zoom = outline::PIXEL / f64::from(outline::WITHIN) * 0.99;
        let pitch = 0.5 + 1.0 / zoom;
        let side = 45;
        let mut fans = Fans::default();
        let ring = |at: [f64; 2], radius: f64, turned: bool, v: &mut Vec<[f32; 2]>| {
            let p = |i: u32| {
                let t = f64::from(i) / 160.0 * std::f64::consts::TAU;
                let (x, y) = (ryu_math::cos(t), ryu_math::sin(t));
                [(at[0] + radius * x) as f32, (at[1] + radius * y) as f32]
            };
            for i in 1..159 {
                let (a, b) = if turned { (i + 1, i) } else { (i, i + 1) };
                v.extend([p(0), p(a), p(b)]);
            }
        };
        let middle = |i: usize| (i as f64 - (side - 1) as f64 / 2.0) * pitch;
        for i in 0..side * side {
            let start = fans.vertices.len();
            let at = [middle(i % side), middle(i / side)];
            ring(at, 0.25, false, &mut fans.vertices);
            ring(at, 0.08, true, &mut fans.vertices);
            let range = start..fans.vertices.len();
            fans.owners.insert(format!("p{i:04}"), range);
        }
        let fans = Arc::new(fans);
        assert!(fans.len() >= outline::LARGE);
        let thinned = outline::Coarse::of(&fans);
        assert!(thinned.vertices.len() * 2 < fans.len());
        let cut = Cut {
            layers: BTreeMap::from([("copper.top".to_owned(), Arc::clone(&fans))]),
            ..Cut::default()
        };
        // The same fans among the strokes, which are never thinned.
        let size = [700u32, 700];
        let mut g = Gpu::new(&device, &adapter);
        let four = g.samples() == 4;
        let mut draw = |layer: &str, zoom: f64| {
            let frame = Frame {
                cut: &cut,
                background: [0, 0, 0],
                layers: vec![(layer.to_owned(), [255, 255, 255], 255, false)],
                camera: Camera {
                    centre: [0.0, 0.0],
                    zoom,
                },
                screen: [700.0, 700.0],
                mirror: false,
                marks: Vec::new(),
                tints: Vec::new(),
                compare: Vec::new(),
                extra: vec![("whole".to_owned(), Arc::clone(&fans))],
                only: BTreeMap::new(),
            };
            // Drawn whole till its thinned fans are made.
            let start = std::time::Instant::now();
            loop {
                let px = g.render_and_read(&device, &queue, size, &frame);
                let made = matches!(g.buffers["copper.top"].thinned, Thinned::Made(..));
                if made {
                    break px;
                }
                assert!(start.elapsed() < std::time::Duration::from_secs(60));
            }
        };
        // The first picture after they are made is the first drawn thinned.
        draw("copper.top", zoom);
        let (now, whole) = (draw("copper.top", zoom), draw("whole", zoom));
        assert_ne!(now, whole, "drawn thinned");
        // Coverage, from sRGB.
        let lit = |px: &[u8], at: [f64; 2]| {
            let x = (350.0 + at[0] * zoom) as usize;
            let y = (350.0 - at[1] * zoom) as usize;
            linear([px[(y * 700 + x) * 4]; 3], 255)[0]
        };
        for i in 0..14 {
            for j in 0..14 {
                let at = [middle(16 + i), middle(16 + j)];
                let gap = [at[0] + pitch / 2.0, at[1]];
                assert_eq!(lit(&now, at), 0.0, "a hole closed at {at:?}");
                assert!(
                    lit(&now, gap) <= lit(&whole, gap) + 0.01,
                    "two pads nearer at {gap:?}"
                );
            }
        }
        // At most two of a pixel's four samples move, and that is rare.
        let moved: Vec<f32> = (now.as_chunks::<4>().0.iter())
            .zip(whole.as_chunks::<4>().0)
            .map(|(a, b)| (linear([a[0]; 3], 255)[0] - linear([b[0]; 3], 255)[0]).abs())
            .collect();
        let most = moved.iter().copied().fold(0.0, f32::max);
        let beyond = moved.iter().filter(|m| **m > 0.27).count();
        if four {
            assert!(most < 0.52, "{most}");
            assert!(beyond * 1000 < moved.len(), "{beyond} pixels");
        }
        let past = zoom * 1.02;
        assert_eq!(draw("copper.top", past), draw("whole", past));
    }

    /// #2952: OpenGL has no plain view of an sRGB texture, which ended
    /// the window.
    #[test]
    fn a_board_draws_flat_on_an_opengl_card() {
        let _one = crate::ui::smoke::one_at_a_time();
        let Some((adapter, device, queue)) = crate::ui::smoke::opengl() else {
            return;
        };
        let board = square_with_hole_on_two_layers();
        let cut = Cut::of(&board);
        let mut g = Gpu::new(&device, &adapter);
        let size = [N as u32; 2];
        let px = g.render_and_read(&device, &queue, size, &Frame::fitted(&cut, &board, size));
        assert_eq!(at(&px, 50, 50), board.background, "the hole");
        let ring = at(&px, 20, 50);
        assert!(ring[0] > ring[2], "{ring:?}");
        let shown = &g.target.as_ref().unwrap().shown;
        crate::ui::plain::tests::same_as(shown, (&device, &queue), size, &px);
    }

    #[test]
    fn a_hole_stays_background_and_layers_compose_bottom_first() {
        let _one = crate::ui::smoke::one_at_a_time();
        let Some((adapter, device, queue)) = gpu() else {
            return;
        };
        let board = square_with_hole_on_two_layers();
        let cut = Cut::of(&board);
        let mut g = Gpu::new(&device, &adapter);
        let size = [N as u32; 2];
        let px = g.render_and_read(&device, &queue, size, &Frame::fitted(&cut, &board, size));
        assert_eq!(px.len(), N * N * 4);
        assert_eq!(at(&px, 50, 50), board.background, "the hole");
        assert_eq!(at(&px, 0, 0), board.background, "outside the margin");
        let ring = at(&px, 20, 50);
        assert_ne!(ring, board.background, "the ring");
        // copper.top (orange) is over copper.bottom (blue).
        assert!(ring[0] > ring[2], "{ring:?}");
        // Every pixel well inside the ring is the same: the fans' shared
        // edges, which run through the ring from its anchor, are wound
        // exactly once (none left at zero, none twice).
        let (hole, outer) = (Frame::fitted(&cut, &board, size), [0.0, 10.0]);
        let to_px = |mm: f64| (mm - 5.0) * hole.camera.zoom + 50.0;
        let (lo, hi) = (to_px(outer[0]) + 2.0, to_px(outer[1]) - 2.0);
        let (hlo, hhi) = (to_px(4.0) - 2.0, to_px(6.0) + 2.0);
        for y in 0..N {
            for x in 0..N {
                let (fx, fy) = (x as f64 + 0.5, y as f64 + 0.5);
                let in_square = |a: f64, b: f64| fx > a && fx < b && fy > a && fy < b;
                if in_square(lo, hi) && !in_square(hlo, hhi) {
                    assert_eq!(at(&px, x, y), ring, "a seam at ({x}, {y})");
                }
            }
        }
        // The same picture twice.
        let again = g.render_and_read(&device, &queue, size, &Frame::fitted(&cut, &board, size));
        assert_eq!(px, again);
        // From below, copper.bottom is on top.
        let mut below = Frame::fitted(&cut, &board, size);
        below.mirror = true;
        below.layers = Frame::ordered(&board, true);
        let px = g.render_and_read(&device, &queue, size, &below);
        let ring = at(&px, 20, 50);
        assert!(ring[2] > ring[0], "{ring:?}");
        assert_eq!(at(&px, 50, 50), board.background, "the hole from below");
    }

    #[test]
    fn the_bottom_view_is_mirrored_and_a_drill_cuts() {
        let _one = crate::ui::smoke::one_at_a_time();
        let Some((adapter, device, queue)) = gpu() else {
            return;
        };
        let mut board = square_with_hole_on_two_layers();
        // A strip only on the left (x 0 to 3 mm), with a drill through
        // its middle.
        let strip = vec![vec![vec![
            [0, 0],
            [3_000_000, 0],
            [3_000_000, 10_000_000],
            [0, 10_000_000],
        ]]];
        let drill = vec![vec![vec![
            [1_000_000, 4_000_000],
            [2_000_000, 4_000_000],
            [2_000_000, 6_000_000],
            [1_000_000, 6_000_000],
        ]]];
        let o = Owner {
            reference: "b:part/s".into(),
            kind: "part".into(),
            net: None,
            bbox: [0, 0, 3_000_000, 10_000_000],
            hash: "s".into(),
            layers: Arc::new(
                [
                    ("copper.top".to_string(), strip),
                    ("drill".to_string(), drill),
                ]
                .into(),
            ),
        };
        board.owners = [(o.reference.clone(), o)].into();
        board.layers.push(crate::core::board::Layer {
            name: "drill".into(),
            side: "both".into(),
            colour: board.background,
            alpha: 255,
            cut: true,
        });
        let cut = Cut::of(&board);
        let mut g = Gpu::new(&device, &adapter);
        let size = [N as u32; 2];
        let top = Frame::fitted(&cut, &board, size);
        let px = g.render_and_read(&device, &queue, size, &top);
        assert_ne!(at(&px, 10, 20), board.background, "the strip, left");
        assert_eq!(at(&px, 90, 20), board.background, "nothing right");
        assert_eq!(at(&px, 19, 50), board.background, "the drill");
        let mut below = Frame::fitted(&cut, &board, size);
        below.mirror = true;
        let px = g.render_and_read(&device, &queue, size, &below);
        assert_eq!(at(&px, 10, 20), board.background, "nothing left from below");
        assert_ne!(
            at(&px, 90, 20),
            board.background,
            "the strip, right from below"
        );
        assert_eq!(
            at(&px, 100 - 19, 50),
            board.background,
            "the drill from below"
        );
    }

    #[test]
    fn overlapping_owners_on_one_layer_paint_their_overlap() {
        let _one = crate::ui::smoke::one_at_a_time();
        let Some((adapter, device, queue)) = gpu() else {
            return;
        };
        let mut board = square_with_hole_on_two_layers();
        let rect =
            |x0: i64, y0: i64, x1: i64, y1: i64| vec![[x0, y0], [x1, y0], [x1, y1], [x0, y1]];
        let owner = |reference: &str, polys: Vec<Vec<Vec<[i64; 2]>>>| Owner {
            reference: reference.into(),
            kind: "x".into(),
            net: None,
            bbox: [0, 0, 10_000_000, 10_000_000],
            hash: reference.into(),
            layers: Arc::new([("copper.top".to_string(), polys)].into()),
        };
        // A pad (1 to 5 mm square), a track over it (3 to 9 mm wide, 2 mm
        // tall) given clockwise, and a part whose own two strokes cross
        // (a plus at (5, 8)).
        let mut track = rect(3_000_000, 2_000_000, 9_000_000, 4_000_000);
        track.reverse();
        let owners = [
            owner(
                "b:R1/1",
                vec![vec![rect(1_000_000, 1_000_000, 5_000_000, 5_000_000)]],
            ),
            owner("b:track/t", vec![vec![track]]),
            owner(
                "b:U1",
                vec![
                    vec![rect(3_000_000, 7_500_000, 7_000_000, 8_500_000)],
                    vec![rect(4_500_000, 6_000_000, 5_500_000, 10_000_000)],
                ],
            ),
        ];
        board.owners = owners
            .into_iter()
            .map(|o| (o.reference.clone(), o))
            .collect();
        // copper.top only, opaque.
        board.layers.retain(|l| l.name == "copper.top");
        board.layers[0].alpha = 255;
        let copper = board.layers[0].colour;
        let cut = Cut::of(&board);
        let mut g = Gpu::new(&device, &adapter);
        let size = [N as u32; 2];
        let frame = Frame::fitted(&cut, &board, size);
        let px = g.render_and_read(&device, &queue, size, &frame);
        // Board mm to pixels; y down in the picture.
        let to = |x: f64, y: f64| {
            let z = frame.camera.zoom;
            (
                ((x - 5.0) * z + 50.0) as usize,
                ((5.0 - y) * z + 50.0) as usize,
            )
        };
        let paint = |x, y, what: &str| {
            let (i, j) = to(x, y);
            assert_eq!(at(&px, i, j), copper, "{what} at ({x}, {y}) mm");
        };
        paint(2.0, 2.0, "the pad alone");
        paint(7.0, 3.0, "the track alone");
        paint(4.0, 3.0, "the track over the pad");
        paint(3.5, 8.0, "a stroke alone");
        paint(5.0, 8.0, "the strokes' crossing");
        let (i, j) = to(8.0, 6.0);
        assert_eq!(at(&px, i, j), board.background, "nothing");
    }

    #[test]
    fn a_mark_recolours_its_owner_and_overlays_draw_over_it_as_unions() {
        use crate::core::board::{ERROR, Finding, Link, RATSNEST, WARNING};
        let _one = crate::ui::smoke::one_at_a_time();
        let Some((adapter, device, queue)) = gpu() else {
            return;
        };
        let mut board = square_with_hole_on_two_layers();
        let mm = |x: f64, y: f64| [(x * 1e6) as i64, (y * 1e6) as i64];
        // Two links crossing at the hole's centre.
        board.ratsnest = vec![
            Link {
                net: "a".into(),
                a: mm(4.2, 4.2),
                b: mm(5.8, 5.8),
            },
            Link {
                net: "b".into(),
                a: mm(4.2, 5.8),
                b: mm(5.8, 4.2),
            },
        ];
        let finding = |severity: &str, at, waived| Finding {
            id: severity.into(),
            code: "x".into(),
            severity: severity.into(),
            message: String::new(),
            refs: vec![],
            at: Some(at),
            waived,
            rule: None,
        };
        *board.findings = vec![
            finding("error", mm(2.0, 2.0), false),
            finding("warning", mm(8.0, 8.0), false),
            finding("error", mm(8.0, 2.0), true),
        ];
        let cut = Cut::of(&board);
        let mut g = Gpu::new(&device, &adapter);
        let size = [N as u32; 2];
        let green = [0, 255, 0];
        let mut whole = Frame::fitted(&cut, &board, size);
        whole.marks = vec![("b:pour/p".into(), green)];
        let px = g.render_and_read(&device, &queue, size, &whole);
        assert_eq!(at(&px, 20, 50), green, "the marked pour, at alpha 255");
        assert_eq!(at(&px, 50, 50), RATSNEST, "the hole, under the ratsnest");
        // 100 pixels a millimetre round a place: 0.3 mm is 30 pixels.
        let mut near = |x: f64, y: f64| {
            let mut f = Frame::fitted(&cut, &board, size);
            f.marks = vec![("b:pour/p".into(), green)];
            f.camera.centre = [x, y];
            f.camera.zoom = 100.0;
            g.render_and_read(&device, &queue, size, &f)
        };
        let px = near(5.0, 5.0);
        assert_eq!(at(&px, 50, 50), RATSNEST, "crossing links stay drawn");
        assert_eq!(at(&px, 70, 50), board.background, "between the links");
        let px = near(2.0, 2.0);
        assert_eq!(at(&px, 50, 50), ERROR, "an error's centre is filled");
        assert_eq!(at(&px, 80, 50), ERROR, "and ringed");
        assert_eq!(at(&px, 90, 50), green, "outside the ring, the mark");
        let px = near(8.0, 8.0);
        assert_eq!(at(&px, 50, 50), green, "a warning's centre is open");
        assert_eq!(at(&px, 80, 50), WARNING, "its ring");
        assert_eq!(at(&px, 50, 20), WARNING, "all round");
        let px = near(8.0, 2.0);
        assert_eq!(at(&px, 50, 50), green, "a waived finding isn't drawn");
    }

    #[test]
    fn a_ghost_draws_dashed_in_the_removed_colour() {
        use crate::core::board::{BoardCompare, BoardGhost};
        let _one = crate::ui::smoke::one_at_a_time();
        let Some((adapter, device, queue)) = gpu() else {
            return;
        };
        let mut board = square_with_hole_on_two_layers();
        let mm = |x: f64, y: f64| [(x * 1e6) as i64, (y * 1e6) as i64];
        let removed = [255, 0, 255];
        // A ghost ring from (1, 1) mm: its bottom edge dashes 1.0-1.4 mm,
        // a gap to 1.65 mm, then 1.65-2.05 mm.
        board.compare = Some(BoardCompare {
            ghosts: vec![BoardGhost {
                reference: "b:gone".into(),
                kind: "part".into(),
                layers: [(
                    "copper.top".to_string(),
                    vec![vec![vec![
                        mm(1.0, 1.0),
                        mm(9.0, 1.0),
                        mm(9.0, 9.0),
                        mm(1.0, 9.0),
                    ]]],
                )]
                .into(),
                bbox: [0; 4],
            }],
            removed,
            changed: [255, 255, 0],
            ..Default::default()
        });
        let cut = Cut::of(&board);
        let mut g = Gpu::new(&device, &adapter);
        let size = [N as u32; 2];
        let mut near = |x: f64, y: f64| {
            let mut f = Frame::fitted(&cut, &board, size);
            f.camera.centre = [x, y];
            f.camera.zoom = 100.0;
            g.render_and_read(&device, &queue, size, &f)
        };
        assert_eq!(at(&near(1.2, 1.0), 50, 50), removed, "on a dash");
        assert_ne!(at(&near(1.52, 1.0), 50, 50), removed, "in a gap");
        assert_eq!(at(&near(1.85, 1.0), 50, 50), removed, "the next dash");
        // Without a compare, nothing dashed.
        board.compare = None;
        let cut = Cut::of(&board);
        let mut f = Frame::fitted(&cut, &board, size);
        f.camera.centre = [1.2, 1.0];
        f.camera.zoom = 100.0;
        assert_ne!(
            at(&g.render_and_read(&device, &queue, size, &f), 50, 50),
            removed
        );
    }
}
