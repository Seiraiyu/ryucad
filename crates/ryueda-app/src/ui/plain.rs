//! A board's picture for egui to show. It is drawn in an sRGB texture, so
//! that colours blend as light does, and egui takes what it samples as
//! already encoded: it must read the same bytes undecoded. Most adapters
//! give that as a second view of the texture, in the plain format. OpenGL
//! has no such views (#2952): there the picture is copied into a plain
//! texture each frame, encoded as it is written.

use eframe::egui;
use eframe::wgpu;

/// What the board is drawn in.
pub const SRGB: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8UnormSrgb;
/// What egui samples.
const PLAIN: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;

const SHADER: &str = r#"
@group(0) @binding(0) var picture: texture_2d<f32>;
@vertex fn vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    // One triangle over the whole target.
    let x = f32(i & 1u) * 4.0 - 1.0;
    let y = f32(i >> 1u) * 4.0 - 1.0;
    return vec4<f32>(x, y, 0.0, 1.0);
}
@fragment fn fs(@builtin(position) at: vec4<f32>) -> @location(0) vec4<f32> {
    let c = textureLoad(picture, vec2<i32>(at.xy), 0);
    let low = c.rgb * 12.92;
    let high = 1.055 * pow(max(c.rgb, vec3<f32>(0.0)), vec3<f32>(1.0 / 2.4)) - 0.055;
    return vec4<f32>(select(high, low, c.rgb <= vec3<f32>(0.0031308)), c.a);
}
"#;

/// How an adapter's pictures reach egui.
pub struct Plain {
    /// The copy, where the adapter has no plain view of an sRGB texture.
    copy: Option<(wgpu::RenderPipeline, wgpu::BindGroupLayout)>,
}

/// One picture as egui samples it.
pub struct Shown {
    pub view: wgpu::TextureView,
    /// Where it is a copy: the copy, and what it is made from.
    copied: Option<(wgpu::Texture, wgpu::BindGroup)>,
}

impl Plain {
    pub fn new(device: &wgpu::Device, adapter: &wgpu::Adapter) -> Plain {
        let has = adapter.get_downlevel_capabilities().flags;
        if has.contains(wgpu::DownlevelFlags::VIEW_FORMATS) {
            return Plain { copy: None };
        }
        let label = Some("ryueda plain copy");
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label,
            source: wgpu::ShaderSource::Wgsl(SHADER.into()),
        });
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label,
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: false },
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            }],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label,
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label,
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some("vs"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            primitive: Default::default(),
            depth_stencil: None,
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some("fs"),
                compilation_options: Default::default(),
                targets: &[Some(PLAIN.into())],
            }),
            multiview_mask: None,
            cache: None,
        });
        Plain {
            copy: Some((pipeline, layout)),
        }
    }

    /// The formats a picture's texture must allow views in.
    pub fn views(&self) -> &'static [wgpu::TextureFormat] {
        if self.copy.is_none() { &[PLAIN] } else { &[] }
    }

    /// What egui samples of `picture`, an [`SRGB`] texture made with
    /// [`Plain::views`] that can be bound.
    pub fn shown(&self, device: &wgpu::Device, picture: &wgpu::Texture) -> Shown {
        let Some((_, layout)) = &self.copy else {
            return Shown {
                view: picture.create_view(&wgpu::TextureViewDescriptor {
                    format: Some(PLAIN),
                    ..Default::default()
                }),
                copied: None,
            };
        };
        let label = Some("ryueda plain copy");
        let copy = device.create_texture(&wgpu::TextureDescriptor {
            label,
            size: picture.size(),
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: PLAIN,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                | wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let from = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label,
            layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(
                    &picture.create_view(&Default::default()),
                ),
            }],
        });
        Shown {
            view: copy.create_view(&Default::default()),
            copied: Some((copy, from)),
        }
    }

    /// Makes `shown` what its picture is once `enc`'s earlier passes have
    /// drawn it.
    pub fn refresh(&self, enc: &mut wgpu::CommandEncoder, shown: &Shown) {
        let (Some((pipeline, _)), Some((_, from))) = (&self.copy, &shown.copied) else {
            return;
        };
        let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("ryueda plain copy"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &shown.view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                    store: wgpu::StoreOp::Store,
                },
            })],
            ..Default::default()
        });
        pass.set_pipeline(pipeline);
        pass.set_bind_group(0, from, &[]);
        pass.draw(0..3, 0..1);
    }
}

/// What `draw` gives, or the first thing the card refused in it: an error
/// that would end the window is said where the picture would be (#2952).
pub fn tried<T>(device: &wgpu::Device, draw: impl FnOnce() -> T) -> Result<T, String> {
    let scopes = [
        wgpu::ErrorFilter::OutOfMemory,
        wgpu::ErrorFilter::Internal,
        wgpu::ErrorFilter::Validation,
    ]
    .map(|f| device.push_error_scope(f));
    let drawn = draw();
    // Popped innermost first, each whatever the others say.
    let mut refused = None;
    for s in scopes.into_iter().rev() {
        refused = refused.or(pollster::block_on(s.pop()));
    }
    match refused {
        None => Ok(drawn),
        Some(e) => Err(e.to_string()),
    }
}

/// Says in `rect` that this card can't draw `what`, and why.
pub fn cant_draw(ui: &mut egui::Ui, rect: egui::Rect, what: &str, why: &str) {
    ui.painter_at(rect)
        .rect_filled(rect, 4.0, ui.visuals().faint_bg_color);
    let why = why.split_whitespace().collect::<Vec<_>>().join(" ");
    ui.put(
        rect.shrink(12.0),
        egui::Label::new(format!("This graphics card can't draw {what}: {why}")).wrap(),
    );
}

/// Why a card refused a tile's picture, kept so it isn't asked every
/// frame, and what it was asked for: it may be asked again for another
/// size or another picture, as the cause may have been a moment's want of
/// memory.
#[derive(Default)]
pub struct Refusal(Option<(egui::Vec2, String, String)>);

impl Refusal {
    /// Why `of` at `size` was refused; `None` when it wasn't, or not that.
    pub fn of(&self, size: egui::Vec2, of: &str) -> Option<&str> {
        let (at, what, why) = self.0.as_ref()?;
        (*at == size && what == of).then_some(why)
    }

    /// Keeps why `of` at `size` was refused, and gives it back.
    pub fn keep(&mut self, size: egui::Vec2, of: &str, why: String) -> &str {
        &self.0.insert((size, of.to_owned(), why)).2
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// Holds what egui samples of a picture to the picture's own pixels,
    /// `px`, within one step of 255: encoded again, not darker.
    pub(crate) fn same_as(
        shown: &Shown,
        (device, queue): (&wgpu::Device, &wgpu::Queue),
        [w, h]: [u32; 2],
        px: &[u8],
    ) {
        let Some((texture, _)) = &shown.copied else {
            return; // A view of the picture itself.
        };
        let row = (w * 4).div_ceil(256) * 256;
        let buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: u64::from(row * h),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut enc = device.create_command_encoder(&Default::default());
        enc.copy_texture_to_buffer(
            texture.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(row),
                    rows_per_image: Some(h),
                },
            },
            texture.size(),
        );
        queue.submit([enc.finish()]);
        let slice = buffer.slice(..);
        slice.map_async(wgpu::MapMode::Read, |_| {});
        device
            .poll(wgpu::PollType::wait_indefinitely())
            .expect("polled");
        let data = slice.get_mapped_range().expect("mapped").to_vec();
        for y in 0..h as usize {
            let a = &data[y * row as usize..][..w as usize * 4];
            let b = &px[y * w as usize * 4..][..w as usize * 4];
            for (x, (a, b)) in a.chunks(4).zip(b.chunks(4)).enumerate() {
                assert!(
                    a.iter().zip(b).all(|(a, b)| a.abs_diff(*b) <= 1),
                    "({x}, {y}): egui reads {a:?} of {b:?}"
                );
            }
        }
    }

    /// #2952: what a card refuses is an answer, not the end of the window.
    #[test]
    fn a_refused_picture_is_said_and_the_next_one_draws() {
        let _one = crate::ui::smoke::one_at_a_time();
        let Some((_, device, _)) = crate::ui::smoke::headless() else {
            eprintln!("SKIPPED: no graphics adapter on this machine");
            return;
        };
        let texture = |width| {
            tried(&device, || {
                device.create_texture(&wgpu::TextureDescriptor {
                    label: Some("too wide"),
                    size: wgpu::Extent3d {
                        width,
                        height: 1,
                        depth_or_array_layers: 1,
                    },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: SRGB,
                    usage: wgpu::TextureUsages::TEXTURE_BINDING,
                    view_formats: &[],
                })
            })
        };
        let why = texture(1 << 30).unwrap_err();
        assert!(why.contains("too wide"), "{why}");
        assert!(texture(16).is_ok());
    }

    #[test]
    fn a_refused_picture_is_asked_for_again_at_another_size_or_of_another_board() {
        let (small, large) = (egui::vec2(300.0, 200.0), egui::vec2(900.0, 200.0));
        let mut r = Refusal::default();
        assert_eq!(r.of(large, "a"), None);
        assert_eq!(r.keep(large, "a", "no memory".into()), "no memory");
        assert_eq!(r.of(large, "a"), Some("no memory"));
        assert_eq!(r.of(small, "a"), None);
        assert_eq!(r.of(large, "b"), None);
    }

    #[test]
    fn a_card_that_cant_draw_says_so_in_the_tile() {
        use egui_kittest::kittest::Queryable;
        let mut h = egui_kittest::Harness::builder()
            .with_size(egui::vec2(400.0, 200.0))
            .build_ui(|ui| {
                let rect = ui.max_rect();
                cant_draw(ui, rect, "boards", "Validation Error\n\n  no  view");
            });
        h.run();
        h.get_by_label("This graphics card can't draw boards: Validation Error no view");
    }
}
