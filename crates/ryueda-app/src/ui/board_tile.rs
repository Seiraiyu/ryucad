//! The Board tile (design 1035): the board the window shows, drawn by
//! [`crate::ui::board::Gpu`] into a texture egui shows, as ryucad-app's
//! viewport (`ui/view.rs`): registered once as a native texture, updated
//! after. Without a wgpu state (`--smoke`) it says boards need a GPU.

use crate::core::board::{Board, Side};
use crate::core::window::Window;
use crate::ui::board::{Frame, Gpu};
use eframe::egui;
use eframe::egui_wgpu::{RenderState, wgpu};
use ryu_app::canvas::{Camera, navigate};

/// What the tile keeps between frames: its pass and its texture.
#[derive(Default)]
pub struct Kept {
    gpu: Option<Gpu>,
    texture: Option<egui::TextureId>,
}

/// The whole board on a screen of `px` points, y up, in millimetres.
fn fit(b: &Board, px: [f64; 2]) -> Camera {
    let b = b.bbox;
    let mm = |nm: i64| nm as f64 / 1e6;
    let mut c = Camera::fit([mm(b[2] - b[0]), mm(b[3] - b[1])], px);
    c.centre = [mm(b[0] + b[2]) / 2.0, mm(b[1] + b[3]) / 2.0];
    c
}

pub fn show(ui: &mut egui::Ui, w: &mut Window, gpu: Option<&RenderState>, kept: &mut Kept) {
    let size = ui.available_size();
    let (rect, r) = ui.allocate_exact_size(size, egui::Sense::click_and_drag());
    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Image, true, "Board"));
    let px = [f64::from(rect.width()), f64::from(rect.height())];
    let Some(b) = w.board.as_mut() else {
        ui.painter_at(rect)
            .rect_filled(rect, 0.0, ui.visuals().extreme_bg_color);
        ui.put(rect, egui::Label::new("Open a board from the Navigator"));
        return;
    };
    let mut drawn = false;
    if let (Some(scene), Some(cut)) = (b.scene.as_ref(), b.cut.as_ref()) {
        let mut cam = b.camera.unwrap_or_else(|| fit(scene, px));
        if r.double_clicked() {
            cam = fit(scene, px);
        }
        // From below the board is mirrored about the camera's centre:
        // navigate the mirror image, so a drag still moves it with the
        // pointer.
        let mirror = b.side == Side::Bottom;
        if mirror {
            cam.centre[0] = -cam.centre[0];
        }
        navigate(ui, &r, rect, &mut cam);
        if mirror {
            cam.centre[0] = -cam.centre[0];
        }
        b.camera = Some(cam);
        if let Some(rs) = gpu {
            let frame = Frame {
                cut,
                background: scene.background,
                layers: Frame::ordered(scene, mirror),
                camera: cam,
                screen: px,
                mirror,
                marks: Vec::new(),
            };
            let ppp = ui.ctx().pixels_per_point();
            let size_px = [
                (rect.width() * ppp).round().max(1.0) as u32,
                (rect.height() * ppp).round().max(1.0) as u32,
            ];
            let pass = kept
                .gpu
                .get_or_insert_with(|| Gpu::new(&rs.device, &rs.adapter));
            let view = pass.render(&rs.device, &rs.queue, size_px, &frame);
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
    }
    if !drawn {
        ui.painter_at(rect)
            .rect_filled(rect, 0.0, ui.visuals().extreme_bg_color);
    }
    let note = if gpu.is_none() {
        Some("Boards need a GPU".to_owned())
    } else if w.lost {
        Some("Lost the daemon: reconnecting".to_owned())
    } else if let Some(e) = &b.error {
        Some(format!(
            "Can't draw this board: {} ({})",
            e.message,
            crate::ui::canvas::code_word(e.code)
        ))
    } else if b.scene.is_none() {
        Some("Drawing the board…".to_owned())
    } else {
        None
    };
    if let Some(note) = note {
        if drawn {
            // The last scene, greyed under why it isn't the latest.
            let grey = ui.visuals().extreme_bg_color.gamma_multiply(0.7);
            ui.painter_at(rect).rect_filled(rect, 0.0, grey);
        }
        ui.put(rect, egui::Label::new(note));
    }
}
