//! `ryueda-app --smoke [DIR]`: the project opened, its first scene
//! awaited, and one frame of the real window drawn offscreen through
//! egui's wgpu renderer, read back and counted: a release check that the
//! app draws on this machine.

use crate::core::link::{Daemon, find_ryueda};
use crate::core::window::Window;
use crate::ui::app::App;
use crate::ui::platform::NO_ADAPTER;
use eframe::egui;
use eframe::egui_wgpu::{self, wgpu};
use ryu_doc::error::{Code, Error, Result};
use serde_json::{Value, json};
use std::path::Path;
use std::time::Duration;

pub const SIZE: [u32; 2] = [640, 400];
const WAIT: Duration = Duration::from_secs(60);

/// A headless adapter, its device and queue, if any draws here.
pub fn headless() -> Option<(wgpu::Adapter, wgpu::Device, wgpu::Queue)> {
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
    let adapter =
        pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default()))
            .ok()?;
    let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        label: Some("ryueda-app headless"),
        required_limits: wgpu::Limits::downlevel_defaults(),
        ..Default::default()
    }))
    .ok()?;
    Some((adapter, device, queue))
}

/// An OpenGL card with the limits the window asks of one, for the tests;
/// says so where there is none.
#[cfg(test)]
pub(crate) fn opengl() -> Option<(wgpu::Adapter, wgpu::Device, wgpu::Queue)> {
    let mut wanted = wgpu::InstanceDescriptor::new_without_display_handle();
    wanted.backends = wgpu::Backends::GL;
    let instance = wgpu::Instance::new(wanted);
    let found = pollster::block_on(instance.enumerate_adapters(wgpu::Backends::GL))
        .into_iter()
        .next();
    let Some(adapter) = found else {
        let required = std::env::var("RYUEDA_REQUIRE_OPENGL").is_ok_and(|v| !v.is_empty());
        assert!(
            !required,
            "no OpenGL card, and RYUEDA_REQUIRE_OPENGL is set"
        );
        eprintln!("SKIPPED: no OpenGL card on this machine");
        return None;
    };
    let info = adapter.get_info();
    eprintln!("drawing on {} ({:?})", info.name, info.backend);
    // As egui_wgpu's own setup asks of an OpenGL adapter.
    let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        label: Some("ryueda-app opengl"),
        required_limits: wgpu::Limits {
            max_texture_dimension_2d: 8192,
            ..wgpu::Limits::downlevel_webgl2_defaults()
        },
        ..Default::default()
    }))
    .expect("the OpenGL card gives a device");
    Some((adapter, device, queue))
}

/// Lavapipe segfaults with draws in parallel (#230): one at a time. The
/// unit tests' and the window tests' lock (`tests/common` re-exports it).
pub fn one_at_a_time() -> std::sync::MutexGuard<'static, ()> {
    static ONE: std::sync::Mutex<()> = std::sync::Mutex::new(());
    ONE.lock().unwrap_or_else(|e| e.into_inner())
}

pub fn run(dir: &Path) -> Result<Value> {
    run_with(dir, &find_ryueda()?)
}

/// [`run`] with the daemon given (tests pass theirs). A project with no
/// design draws its empty state, `sheet` null (#1099); any other refused
/// scene is refused at once.
pub fn run_with(dir: &Path, daemon: &Daemon) -> Result<Value> {
    let ctx = egui::Context::default();
    let mut app = App::open(&ctx, dir, daemon);
    let w: &mut Window = app
        .opened_mut()
        .ok_or_else(|| Error::new(Code::NotFound, "no ryueda project here"))?;
    if !w.wait_until(WAIT, |w| w.scene.is_some() || w.scene_error.is_some()) {
        return Err(Error::new(
            Code::Daemon,
            "the first sheet wasn't drawn in time",
        ));
    }
    if let Some(e) = w.scene_error.as_ref().filter(|e| e.code != Code::NotFound) {
        return Err(e.clone());
    }
    let sheet = w.scene.as_ref().map(|s| s.name.clone());
    let (adapter, device, queue) =
        headless().ok_or_else(|| Error::new(Code::Internal, NO_ADAPTER))?;
    let format = wgpu::TextureFormat::Rgba8Unorm;
    let input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(SIZE[0] as f32, SIZE[1] as f32),
        )),
        ..Default::default()
    };
    // Two frames: the second has the tiles' sizes and the canvas's fit.
    // Both frames' textures are applied (the first's hold the fonts): a
    // delta dropped unapplied is a debug assertion in egui.
    let mut first = ctx.run_ui(input.clone(), |ui| app.frame(ui, None));
    let mut out = ctx.run_ui(input, |ui| app.frame(ui, None));
    first
        .textures_delta
        .append(std::mem::take(&mut out.textures_delta));
    let jobs = ctx.tessellate(std::mem::take(&mut out.shapes), 1.0);
    let mut renderer =
        egui_wgpu::Renderer::new(&device, format, egui_wgpu::RendererOptions::default());
    for (id, deltas) in &first.textures_delta.set {
        for delta in deltas {
            renderer.update_texture(&device, &queue, *id, delta);
        }
    }
    first.textures_delta.clear();
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("smoke"),
        size: wgpu::Extent3d {
            width: SIZE[0],
            height: SIZE[1],
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    let view = texture.create_view(&Default::default());
    let screen = egui_wgpu::ScreenDescriptor {
        size_in_pixels: SIZE,
        pixels_per_point: 1.0,
    };
    let mut enc = device.create_command_encoder(&Default::default());
    renderer.update_buffers(&device, &queue, &mut enc, &jobs, &screen);
    {
        let pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("smoke"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &view,
                resolve_target: None,
                depth_slice: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                    store: wgpu::StoreOp::Store,
                },
            })],
            ..Default::default()
        });
        renderer.render(&mut pass.forget_lifetime(), &jobs, &screen);
    }
    let row = (SIZE[0] * 4).div_ceil(256) * 256;
    let buffer = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("smoke read"),
        size: u64::from(row * SIZE[1]),
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    enc.copy_texture_to_buffer(
        texture.as_image_copy(),
        wgpu::TexelCopyBufferInfo {
            buffer: &buffer,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(row),
                rows_per_image: Some(SIZE[1]),
            },
        },
        wgpu::Extent3d {
            width: SIZE[0],
            height: SIZE[1],
            depth_or_array_layers: 1,
        },
    );
    queue.submit([enc.finish()]);
    let slice = buffer.slice(..);
    let (tx, rx) = std::sync::mpsc::channel();
    slice.map_async(wgpu::MapMode::Read, move |r| {
        let _ = tx.send(r);
    });
    let _ = device.poll(wgpu::PollType::wait_indefinitely());
    rx.recv()
        .ok()
        .and_then(|r| r.ok())
        .ok_or_else(|| Error::new(Code::Internal, "the frame couldn't be read back"))?;
    let px = slice.get_mapped_range().map_err(|e| {
        Error::new(
            Code::Internal,
            format!("the frame couldn't be read back: {e:?}"),
        )
    })?;
    let mut drawn = 0;
    for y in 0..SIZE[1] as usize {
        let line = &px[y * row as usize..][..SIZE[0] as usize * 4];
        drawn += line
            .chunks(4)
            .filter(|c| c[..3].iter().any(|x| *x > 3))
            .count();
    }
    let info = adapter.get_info();
    Ok(json!({
        "root": app.opened().map(|w| w.root.clone()),
        "sheet": sheet,
        "frame": {"width": SIZE[0], "height": SIZE[1], "drawn_pixels": drawn},
        "adapter": {"name": info.name, "backend": format!("{:?}", info.backend),
                    "software": info.device_type == wgpu::DeviceType::Cpu},
    }))
}
