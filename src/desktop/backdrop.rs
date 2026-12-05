use crate::profile::{FrameCorner, FrameSettings};
use eframe::egui::{self, Color32, CornerRadius, Pos2, Rect, Stroke, StrokeKind};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// Corner radius of the portrait selfie / video-call card.
pub(super) const FRAME_RADIUS: u8 = 18;
/// Margin from monitor edges when placing the portrait card in a corner.
const CORNER_MARGIN: f32 = 18.;
/// Base close-up zoom so `FrameSettings::zoom == 1.0` frames head and shoulders.
const PORTRAIT_BASE_ZOOM: f32 = 2.45;
/// Vertical shift in scaled model units to place head/eyes in the upper third of the card.
const PORTRAIT_EYE_OFFSET_Y: f32 = 0.58;
/// Upper bound on custom background file size (24 MiB).
const MAX_IMAGE_BYTES: u64 = 24 * 1024 * 1024;
/// Maximum pixel dimension kept in VRAM for the backdrop texture.
const MAX_IMAGE_DIM: u32 = 1920;

#[derive(Default)]
pub(super) struct Backdrop {
    loaded_path: Option<PathBuf>,
    loaded_mtime: Option<SystemTime>,
    texture: Option<egui::TextureHandle>,
    size: [usize; 2],
    pub error: Option<String>,
}

impl Backdrop {
    pub fn ensure(&mut self, ctx: &egui::Context, path: Option<&Path>) {
        let Some(path) = path else {
            self.clear();
            return;
        };
        let mtime = std::fs::metadata(path).ok().and_then(|m| m.modified().ok());
        if self.loaded_path.as_deref() == Some(path) && self.loaded_mtime == mtime {
            return;
        }
        self.loaded_path = Some(path.to_path_buf());
        self.loaded_mtime = mtime;
        self.texture = None;
        self.size = [0, 0];
        self.error = None;
        match load_image(path) {
            Ok((image, size)) => {
                self.texture = Some(ctx.load_texture(
                    "portrait-frame-backdrop",
                    image,
                    egui::TextureOptions::LINEAR,
                ));
                self.size = size;
            }
            Err(err) => {
                self.error = Some(err);
            }
        }
    }

    pub fn clear(&mut self) {
        self.loaded_path = None;
        self.loaded_mtime = None;
        self.texture = None;
        self.size = [0, 0];
        self.error = None;
    }

    /// Paint the portrait card background behind the 3D character.
    pub fn paint(&mut self, ctx: &egui::Context, ui: &egui::Ui, rect: Rect, settings: &FrameSettings) {
        self.ensure(ctx, settings.background_image.as_deref());
        let radius = CornerRadius::same(FRAME_RADIUS);
        let [r, g, b] = settings.background_color;
        let base = Color32::from_rgb(r, g, b);
        ui.painter().rect_filled(rect, radius, base);

        if let Some(tex) = &self.texture {
            paint_image_fitted(ui, rect, radius, tex, self.size, settings);
        } else {
            // Subtle studio vignette when no custom image is selected.
            let top_tint = Color32::from_rgba_unmultiplied(
                r.saturating_add(20),
                g.saturating_add(22),
                b.saturating_add(32),
                96,
            );
            let upper = Rect::from_min_max(
                rect.min,
                Pos2::new(rect.max.x, rect.min.y + rect.height() * 0.55),
            );
            ui.painter().rect_filled(
                upper,
                CornerRadius { nw: FRAME_RADIUS, ne: FRAME_RADIUS, sw: 0, se: 0 },
                top_tint,
            );
        }
    }

    /// Paint a subtle glass rim over the framed card edges.
    pub fn paint_border(&self, painter: &egui::Painter, rect: Rect) {
        painter.rect_stroke(
            rect,
            CornerRadius::same(FRAME_RADIUS),
            Stroke::new(1.2_f32, Color32::from_rgba_unmultiplied(255, 255, 255, 32)),
            StrokeKind::Inside,
        );
    }

    /// Paint a small thumbnail of the chosen background inside the picker button.
    pub fn paint_thumb(&mut self, ctx: &egui::Context, ui: &egui::Ui, rect: Rect, settings: &FrameSettings) {
        self.ensure(ctx, settings.background_image.as_deref());
        let radius = CornerRadius::same(7);
        let [r, g, b] = settings.background_color;
        ui.painter().rect_filled(rect, radius, Color32::from_rgb(r, g, b));
        if let Some(tex) = &self.texture {
            let uv = cover_uv(self.size, rect.size());
            egui::Image::from_texture((tex.id(), rect.size()))
                .uv(uv)
                .corner_radius(radius)
                .paint_at(ui, rect);
        }
    }

    /// Paint a live framing preview of the portrait card inside Settings.
    pub fn paint_preview(&mut self, ctx: &egui::Context, ui: &mut egui::Ui, max_size: egui::Vec2, settings: &FrameSettings) {
        self.ensure(ctx, settings.background_image.as_deref());
        let aspect = (settings.width / settings.height.max(1.)).clamp(0.4, 2.0);
        let mut h = max_size.y;
        let mut w = h * aspect;
        if w > max_size.x {
            w = max_size.x;
            h = w / aspect;
        }
        let (rect, _) = ui.allocate_exact_size(egui::vec2(w, h), egui::Sense::hover());
        let radius = CornerRadius::same(12);
        let [r, g, b] = settings.background_color;
        let painter = ui.painter().with_clip_rect(rect);
        painter.rect_filled(rect, radius, Color32::from_rgb(r, g, b));
        if let Some(tex) = &self.texture {
            paint_image_fitted(ui, rect, radius, tex, self.size, settings);
        } else {
            let top_tint = Color32::from_rgba_unmultiplied(
                r.saturating_add(20),
                g.saturating_add(22),
                b.saturating_add(32),
                88,
            );
            let upper = Rect::from_min_max(rect.min, Pos2::new(rect.max.x, rect.min.y + rect.height() * 0.55));
            painter.rect_filled(upper, CornerRadius { nw: 12, ne: 12, sw: 0, se: 0 }, top_tint);
        }

        // Schematic portrait silhouette responding live to zoom / offset_x / offset_y.
        let zoom = settings.zoom.clamp(0.5, 2.5);
        let cx = rect.center().x + settings.offset_x.clamp(-1., 1.) * rect.width() * 0.5;
        let base_eye_y = rect.top() + rect.height() * 0.35;
        let cy = base_eye_y + settings.offset_y.clamp(-1., 1.) * rect.height() * 0.5;
        let head_r = rect.height() * 0.145 * zoom;
        let sil_fill = Color32::from_rgba_unmultiplied(245, 247, 252, 54);
        let sil_edge = Stroke::new(1.2_f32, Color32::from_rgba_unmultiplied(245, 247, 252, 130));

        // Subtle eye-line guide (rule of thirds).
        let guide_y = rect.top() + rect.height() * 0.35;
        painter.hline(
            (rect.left() + 8.)..=(rect.right() - 8.),
            guide_y,
            Stroke::new(1_f32, Color32::from_rgba_unmultiplied(255, 255, 255, 28)),
        );
        // Shoulders + torso silhouette.
        let shoulder_top = cy + head_r * 1.15;
        let shoulder_w = head_r * 2.75;
        let shoulder_h = head_r * 3.4;
        let torso = Rect::from_min_size(
            Pos2::new(cx - shoulder_w * 0.5, shoulder_top),
            egui::vec2(shoulder_w, shoulder_h),
        );
        painter.rect(
            torso,
            CornerRadius {
                nw: (head_r * 0.95).clamp(8., 48.) as u8,
                ne: (head_r * 0.95).clamp(8., 48.) as u8,
                sw: 0,
                se: 0,
            },
            sil_fill,
            sil_edge,
            StrokeKind::Inside,
        );
        // Head silhouette.
        painter.circle(Pos2::new(cx, cy), head_r, sil_fill, sil_edge);
        // Outer preview rim.
        ui.painter().rect_stroke(
            rect,
            radius,
            Stroke::new(1_f32, Color32::from_rgba_unmultiplied(255, 255, 255, 36)),
            StrokeKind::Inside,
        );
    }
}

/// Open a native OS file picker in a background thread so the UI never freezes.
pub(super) fn pick_image_async(ctx: egui::Context) -> std::sync::mpsc::Receiver<Option<PathBuf>> {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::Builder::new()
        .name("backdrop-picker".into())
        .spawn(move || {
            let picked = run_native_file_dialog();
            let _ = tx.send(picked);
            ctx.request_repaint();
        })
        .ok();
    rx
}

fn run_native_file_dialog() -> Option<PathBuf> {
    #[cfg(target_os = "linux")]
    {
        if let Ok(out) = std::process::Command::new("zenity")
            .args([
                "--file-selection",
                "--title=Выберите фон для портретного режима",
                "--file-filter=Изображения | *.png *.jpg *.jpeg *.webp *.PNG *.JPG *.JPEG",
            ])
            .output()
        {
            if out.status.success() {
                let s = String::from_utf8_lossy(&out.stdout).trim().to_owned();
                if !s.is_empty() {
                    return Some(PathBuf::from(s));
                }
            }
            return None;
        }
        if let Ok(out) = std::process::Command::new("kdialog")
            .args([
                "--getopenfilename",
                ".",
                "*.png *.jpg *.jpeg *.webp | Изображения",
            ])
            .output()
        {
            if out.status.success() {
                let s = String::from_utf8_lossy(&out.stdout).trim().to_owned();
                if !s.is_empty() {
                    return Some(PathBuf::from(s));
                }
            }
        }
    }
    None
}

/// Frame the character as a close-up portrait (head & shoulders) with user camera angle & offset.
pub(super) fn apply_view(view: &mut super::scene::View, rect: Rect, settings: &FrameSettings) {
    view.set_pitch(settings.camera_pitch.clamp(-25., 25.).to_radians());
    view.add_yaw(settings.camera_yaw.clamp(-60., 60.).to_radians());
    view.scale *= PORTRAIT_BASE_ZOOM;
    let base_dy = PORTRAIT_EYE_OFFSET_Y * view.scale;
    let dx = settings.offset_x.clamp(-1., 1.) * rect.width() * 0.5;
    let dy = settings.offset_y.clamp(-1., 1.) * rect.height() * 0.5;
    view.center += egui::vec2(dx, base_dy + dy);
}

/// Compute the portrait card rect inside a full-screen transparent overlay viewport.
pub(super) fn card_rect(screen: Rect, settings: &FrameSettings) -> Rect {
    let max_w = (screen.width() - CORNER_MARGIN * 2.).max(160.);
    let max_h = (screen.height() - CORNER_MARGIN * 2.).max(180.);
    let size = egui::vec2(settings.width.min(max_w), settings.height.min(max_h));
    let offset = corner_position(screen.size(), size, settings.corner);
    Rect::from_min_size(screen.min + offset.to_vec2(), size)
}

/// Compute target outer window position for the chosen monitor corner.
pub(super) fn corner_position(monitor_size: egui::Vec2, card_size: egui::Vec2, corner: FrameCorner) -> Pos2 {
    let max_x = (monitor_size.x - card_size.x - CORNER_MARGIN).max(CORNER_MARGIN);
    let max_y = (monitor_size.y - card_size.y - CORNER_MARGIN).max(CORNER_MARGIN);
    match corner {
        FrameCorner::TopLeft => Pos2::new(CORNER_MARGIN, CORNER_MARGIN),
        FrameCorner::TopRight => Pos2::new(max_x, CORNER_MARGIN),
        FrameCorner::BottomLeft => Pos2::new(CORNER_MARGIN, max_y),
        FrameCorner::BottomRight => Pos2::new(max_x, max_y),
    }
}

/// Paint a background image inside `rect` with independent zoom (including zoom-out < 1.0
/// without clipping) and pan offset `(bg_offset_x, bg_offset_y)`.
fn paint_image_fitted(
    ui: &egui::Ui,
    rect: Rect,
    radius: CornerRadius,
    tex: &egui::TextureHandle,
    image_size: [usize; 2],
    settings: &FrameSettings,
) {
    if image_size[0] == 0 || image_size[1] == 0 || rect.width() <= 0. || rect.height() <= 0. {
        return;
    }
    let zoom = settings.bg_zoom.clamp(0.4, 3.0);
    let ox = settings.bg_offset_x.clamp(-1.0, 1.0);
    let oy = settings.bg_offset_y.clamp(-1.0, 1.0);

    // Base `cover` size of the image in screen points so zoom == 1.0 fills the card edge-to-edge.
    let img_aspect = image_size[0] as f32 / image_size[1] as f32;
    let dst_aspect = rect.width() / rect.height();
    let (base_w, base_h) = if img_aspect > dst_aspect {
        (rect.height() * img_aspect, rect.height())
    } else {
        (rect.width(), rect.width() / img_aspect)
    };
    let draw_w = base_w * zoom;
    let draw_h = base_h * zoom;

    // Pan range scales naturally with the card dimensions so the user can align any part of the backdrop.
    let center = rect.center() + egui::vec2(ox * rect.width() * 0.65, oy * rect.height() * 0.65);
    let img_rect = Rect::from_center_size(center, egui::vec2(draw_w, draw_h));
    let visible = img_rect.intersect(rect);
    if !visible.is_positive() {
        return;
    }
    let uv = Rect::from_min_max(
        Pos2::new(
            ((visible.left() - img_rect.left()) / draw_w).clamp(0.0, 1.0),
            ((visible.top() - img_rect.top()) / draw_h).clamp(0.0, 1.0),
        ),
        Pos2::new(
            ((visible.right() - img_rect.left()) / draw_w).clamp(0.0, 1.0),
            ((visible.bottom() - img_rect.top()) / draw_h).clamp(0.0, 1.0),
        ),
    );
    let corner = if visible == rect {
        radius
    } else {
        CornerRadius {
            nw: if (visible.left() - rect.left()).abs() < 1. && (visible.top() - rect.top()).abs() < 1. { radius.nw } else { 0 },
            ne: if (visible.right() - rect.right()).abs() < 1. && (visible.top() - rect.top()).abs() < 1. { radius.ne } else { 0 },
            sw: if (visible.left() - rect.left()).abs() < 1. && (visible.bottom() - rect.bottom()).abs() < 1. { radius.sw } else { 0 },
            se: if (visible.right() - rect.right()).abs() < 1. && (visible.bottom() - rect.bottom()).abs() < 1. { radius.se } else { 0 },
        }
    };
    egui::Image::from_texture((tex.id(), visible.size()))
        .uv(uv)
        .corner_radius(corner)
        .paint_at(ui, visible);
}

/// Compute `object-fit: cover` UV coordinates so the image fills `target` without stretching.
fn cover_uv(image_size: [usize; 2], target: egui::Vec2) -> Rect {
    if image_size[0] == 0 || image_size[1] == 0 || target.x <= 0. || target.y <= 0. {
        return Rect::from_min_max(Pos2::ZERO, Pos2::new(1., 1.));
    }
    let img_aspect = image_size[0] as f32 / image_size[1] as f32;
    let dst_aspect = target.x / target.y;
    if img_aspect > dst_aspect {
        let keep = (dst_aspect / img_aspect).clamp(0.01, 1.);
        let pad = (1. - keep) * 0.5;
        Rect::from_min_max(Pos2::new(pad, 0.), Pos2::new(1. - pad, 1.))
    } else {
        let keep = (img_aspect / dst_aspect).clamp(0.01, 1.);
        let pad = (1. - keep) * 0.5;
        Rect::from_min_max(Pos2::new(0., pad), Pos2::new(1., 1. - pad))
    }
}

fn load_image(path: &Path) -> Result<(egui::ColorImage, [usize; 2]), String> {
    let meta = std::fs::metadata(path).map_err(|e| format!("Фон не найден: {e}"))?;
    if !meta.is_file() {
        return Err("Выбранный фон не является файлом".into());
    }
    if meta.len() > MAX_IMAGE_BYTES {
        return Err("Файл фона слишком большой (максимум 24 МБ)".into());
    }
    let mut img = image::open(path).map_err(|e| format!("Не удалось открыть фон: {e}"))?;
    if img.width() > MAX_IMAGE_DIM || img.height() > MAX_IMAGE_DIM {
        img = img.thumbnail(MAX_IMAGE_DIM, MAX_IMAGE_DIM);
    }
    let rgba = img.to_rgba8();
    let size = [rgba.width() as usize, rgba.height() as usize];
    let color = egui::ColorImage::from_rgba_unmultiplied(size, rgba.as_raw());
    Ok((color, size))
}
