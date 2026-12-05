//! Minimalist token-driven UI theme system (Refero craft + SL UI motion/controls):
//! supports System auto-detection plus curated dark (Graphite, Obsidian, Nord)
//! and light (Paper, Sand) palettes with 60/30/10 neutral hierarchy, crisp 1px
//! hairlines, restrained single-accent discipline, and smooth cubic-bezier motion.
use super::icons::Icon;
use super::i18n::tr;
use crate::profile::ThemePreset;
use eframe::egui::{self, Color32, CornerRadius, Rect, Sense, Stroke, StrokeKind};
use std::sync::atomic::{AtomicU8, Ordering};

#[derive(Clone, Copy)]
pub(super) struct Palette {
    pub dark: bool,
    pub canvas: Color32,
    pub surface: Color32,
    pub pill_bg: Color32,
    pub raised: Color32,
    pub hover: Color32,
    pub field: Color32,
    pub rail: Color32,
    pub text: Color32,
    pub muted: Color32,
    pub subtle: Color32,
    pub accent: Color32,
    pub primary_fill: Color32,
    pub on_primary: Color32,
    pub alert: Color32,
    pub hairline: Color32,
    pub border_hover: Color32,
    pub glow_rgb: [u8; 3],
    pub glow_alpha: f32,
    pub shadow_alpha: u8,
}

const fn rgba(r: u8, g: u8, b: u8, a: u8) -> Color32 {
    let a16 = a as u16;
    Color32::from_rgba_premultiplied(
        ((r as u16 * a16 + 127) / 255) as u8,
        ((g as u16 * a16 + 127) / 255) as u8,
        ((b as u16 * a16 + 127) / 255) as u8,
        a,
    )
}

const PALETTE_GRAPHITE: Palette = Palette {
    dark: true,
    canvas: Color32::from_rgb(0x11, 0x12, 0x15),
    surface: Color32::from_rgb(0x17, 0x19, 0x1d),
    pill_bg: rgba(0x17, 0x19, 0x1d, 0xf0),
    raised: Color32::from_rgb(0x21, 0x24, 0x2b),
    hover: Color32::from_rgb(0x2a, 0x2e, 0x37),
    field: Color32::from_rgb(0x1d, 0x20, 0x26),
    rail: Color32::from_rgb(0x36, 0x3b, 0x46),
    text: Color32::from_rgb(0xf2, 0xf4, 0xf7),
    muted: Color32::from_rgb(0x9b, 0xa2, 0xae),
    subtle: Color32::from_rgb(0x6d, 0x74, 0x82),
    accent: Color32::from_rgb(0x6e, 0xa8, 0xfe),
    primary_fill: Color32::from_rgb(0xf2, 0xf4, 0xf7),
    on_primary: Color32::from_rgb(0x11, 0x12, 0x15),
    alert: Color32::from_rgb(0xf0, 0x75, 0x70),
    hairline: rgba(0xff, 0xff, 0xff, 0x12),
    border_hover: rgba(0xff, 0xff, 0xff, 0x22),
    glow_rgb: [0xe6, 0xec, 0xf8],
    glow_alpha: 16.0,
    shadow_alpha: 0x62,
};

const PALETTE_OBSIDIAN: Palette = Palette {
    dark: true,
    canvas: Color32::from_rgb(0x11, 0x0e, 0x14),
    surface: Color32::from_rgb(0x18, 0x15, 0x1d),
    pill_bg: rgba(0x18, 0x15, 0x1d, 0xf0),
    raised: Color32::from_rgb(0x24, 0x20, 0x2c),
    hover: Color32::from_rgb(0x2f, 0x2a, 0x39),
    field: Color32::from_rgb(0x1e, 0x1a, 0x25),
    rail: Color32::from_rgb(0x3f, 0x3a, 0x4b),
    text: Color32::from_rgb(0xf5, 0xf3, 0xf8),
    muted: Color32::from_rgb(0xa4, 0x9e, 0xad),
    subtle: Color32::from_rgb(0x74, 0x6f, 0x7f),
    accent: Color32::from_rgb(0xf5, 0xb8, 0x4c),
    primary_fill: Color32::from_rgb(0xf5, 0xf3, 0xf8),
    on_primary: Color32::from_rgb(0x14, 0x11, 0x18),
    alert: Color32::from_rgb(0xf0, 0x82, 0x7a),
    hairline: rgba(0xff, 0xff, 0xff, 0x12),
    border_hover: rgba(0xff, 0xff, 0xff, 0x22),
    glow_rgb: [0xe0, 0xdb, 0xf5],
    glow_alpha: 16.0,
    shadow_alpha: 0x66,
};

const PALETTE_NORD: Palette = Palette {
    dark: true,
    canvas: Color32::from_rgb(0x14, 0x18, 0x20),
    surface: Color32::from_rgb(0x1b, 0x21, 0x2c),
    pill_bg: rgba(0x1b, 0x21, 0x2c, 0xf0),
    raised: Color32::from_rgb(0x25, 0x2e, 0x3d),
    hover: Color32::from_rgb(0x2f, 0x3a, 0x4c),
    field: Color32::from_rgb(0x20, 0x27, 0x34),
    rail: Color32::from_rgb(0x3c, 0x49, 0x5f),
    text: Color32::from_rgb(0xec, 0xf1, 0xf7),
    muted: Color32::from_rgb(0x98, 0xa7, 0xbc),
    subtle: Color32::from_rgb(0x6d, 0x7c, 0x91),
    accent: Color32::from_rgb(0x72, 0xc6, 0xd4),
    primary_fill: Color32::from_rgb(0xec, 0xf1, 0xf7),
    on_primary: Color32::from_rgb(0x14, 0x18, 0x20),
    alert: Color32::from_rgb(0xe5, 0x7a, 0x84),
    hairline: rgba(0xff, 0xff, 0xff, 0x12),
    border_hover: rgba(0xff, 0xff, 0xff, 0x22),
    glow_rgb: [0xd8, 0xe4, 0xf5],
    glow_alpha: 16.0,
    shadow_alpha: 0x62,
};

const PALETTE_PAPER: Palette = Palette {
    dark: false,
    canvas: Color32::from_rgb(0xf2, 0xf4, 0xf7),
    surface: Color32::from_rgb(0xff, 0xff, 0xff),
    pill_bg: rgba(0xfd, 0xfd, 0xfe, 0xf4),
    raised: Color32::from_rgb(0xea, 0xed, 0xf2),
    hover: Color32::from_rgb(0xe1, 0xe5, 0xec),
    field: Color32::from_rgb(0xf4, 0xf6, 0xf9),
    rail: Color32::from_rgb(0xc6, 0xcc, 0xd6),
    text: Color32::from_rgb(0x14, 0x16, 0x1a),
    muted: Color32::from_rgb(0x55, 0x5d, 0x6b),
    subtle: Color32::from_rgb(0x78, 0x80, 0x8f),
    accent: Color32::from_rgb(0x2f, 0x6f, 0xed),
    primary_fill: Color32::from_rgb(0x16, 0x18, 0x1d),
    on_primary: Color32::from_rgb(0xff, 0xff, 0xff),
    alert: Color32::from_rgb(0xd1, 0x3b, 0x36),
    hairline: rgba(0x14, 0x16, 0x1a, 0x14),
    border_hover: rgba(0x14, 0x16, 0x1a, 0x26),
    glow_rgb: [0x14, 0x16, 0x1a],
    glow_alpha: 12.0,
    shadow_alpha: 0x26,
};

const PALETTE_SAND: Palette = Palette {
    dark: false,
    canvas: Color32::from_rgb(0xf1, 0xed, 0xe4),
    surface: Color32::from_rgb(0xfc, 0xfa, 0xf6),
    pill_bg: rgba(0xfc, 0xfa, 0xf6, 0xf4),
    raised: Color32::from_rgb(0xe8, 0xe2, 0xd6),
    hover: Color32::from_rgb(0xdf, 0xd7, 0xc8),
    field: Color32::from_rgb(0xf3, 0xef, 0xe7),
    rail: Color32::from_rgb(0xc7, 0xbe, 0xaf),
    text: Color32::from_rgb(0x1e, 0x1b, 0x17),
    muted: Color32::from_rgb(0x5c, 0x55, 0x4b),
    subtle: Color32::from_rgb(0x80, 0x77, 0x6b),
    accent: Color32::from_rgb(0xc6, 0x7a, 0x1c),
    primary_fill: Color32::from_rgb(0x1e, 0x1b, 0x17),
    on_primary: Color32::from_rgb(0xfc, 0xfa, 0xf6),
    alert: Color32::from_rgb(0xc9, 0x3c, 0x34),
    hairline: rgba(0x1e, 0x1b, 0x17, 0x14),
    border_hover: rgba(0x1e, 0x1b, 0x17, 0x26),
    glow_rgb: [0x1e, 0x1b, 0x17],
    glow_alpha: 12.0,
    shadow_alpha: 0x24,
};

static ACTIVE_PALETTE: AtomicU8 = AtomicU8::new(0);

fn palette_id(preset: ThemePreset, system_dark: bool) -> u8 {
    match preset {
        ThemePreset::System => if system_dark { 0 } else { 3 },
        ThemePreset::Graphite => 0,
        ThemePreset::Obsidian => 1,
        ThemePreset::Nord => 2,
        ThemePreset::Paper => 3,
        ThemePreset::Sand => 4,
    }
}

fn palette_by_id(id: u8) -> &'static Palette {
    match id {
        1 => &PALETTE_OBSIDIAN,
        2 => &PALETTE_NORD,
        3 => &PALETTE_PAPER,
        4 => &PALETTE_SAND,
        _ => &PALETTE_GRAPHITE,
    }
}

pub(super) fn palette() -> &'static Palette {
    palette_by_id(ACTIVE_PALETTE.load(Ordering::Relaxed))
}

pub(super) fn surface() -> Color32 { palette().surface }
pub(super) fn text() -> Color32 { palette().text }
pub(super) fn muted() -> Color32 { palette().muted }
pub(super) fn subtle() -> Color32 { palette().subtle }
pub(super) fn accent() -> Color32 { palette().accent }

pub(super) const RADIUS: u8 = 14;
pub(super) const WINDOW_RADIUS: u8 = 18;
pub(super) const CARD_RADIUS: u8 = 12;
pub(super) const ROW_RADIUS: u8 = 9;
const CONTROL_RADIUS: u8 = 10;
/// How long a panel takes to come in, seconds (SL UI motion standard).
pub(super) const OPEN: f32 = 0.20;

pub(super) fn hairline() -> Color32 {
    palette().hairline
}

fn glow(amount: f32) -> Color32 {
    let p = palette();
    let [r, g, b] = p.glow_rgb;
    Color32::from_rgba_unmultiplied(r, g, b, (amount.clamp(0., 1.) * p.glow_alpha) as u8)
}

/// Visual tone for a menu row.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum RowTone {
    Default,
    Accent,
    Danger,
}

fn shadow() -> egui::epaint::Shadow {
    let p = palette();
    egui::epaint::Shadow {
        offset: [0, if p.dark { 10 } else { 8 }],
        blur: if p.dark { 26 } else { 22 },
        spread: 0,
        color: Color32::from_black_alpha(p.shadow_alpha),
    }
}

/// Smooth ease-out curve, cubic-bezier(.22, .61, .36, 1) (SL UI motion standard).
pub(super) fn ease(t: f32) -> f32 {
    let t = t.clamp(0., 1.);
    let curve = |a: f32, b: f32, s: f32| {
        let u = 1. - s;
        3. * u * u * s * a + 3. * u * s * s * b + s * s * s
    };
    let (mut low, mut high) = (0f32, 1f32);
    for _ in 0..18 {
        let middle = (low + high) * 0.5;
        if curve(0.22, 0.36, middle) < t {
            low = middle;
        } else {
            high = middle;
        }
    }
    curve(0.61, 1., (low + high) * 0.5)
}

/// How far in something is that started at `started` seconds, after `delay`, 0..1.
pub(super) fn appear(ctx: &egui::Context, started: f64, delay: f32, duration: f32) -> f32 {
    let age = (ctx.input(|i| i.time) - started) as f32 - delay;
    let t = (age / duration).clamp(0., 1.);
    if t < 1. {
        ctx.request_repaint();
    }
    ease(t)
}

pub(super) fn apply(ctx: &egui::Context, preset: ThemePreset) {
    let system_dark = ctx.system_theme().map_or(true, |t| t == egui::Theme::Dark);
    let id = palette_id(preset, system_dark);
    ACTIVE_PALETTE.store(id, Ordering::Relaxed);
    let p = palette_by_id(id);
    let target_theme = if p.dark { egui::Theme::Dark } else { egui::Theme::Light };
    ctx.set_theme(target_theme);
    let mut visuals = if p.dark { egui::Visuals::dark() } else { egui::Visuals::light() };
    visuals.window_fill = p.canvas;
    visuals.panel_fill = p.canvas;
    visuals.window_stroke = Stroke::new(1_f32, p.hairline);
    visuals.window_corner_radius = CornerRadius::same(WINDOW_RADIUS);
    visuals.menu_corner_radius = CornerRadius::same(RADIUS);
    visuals.window_shadow = shadow();
    visuals.popup_shadow = shadow();
    visuals.extreme_bg_color = p.field;
    visuals.faint_bg_color = p.raised;
    visuals.hyperlink_color = p.accent;
    visuals.warn_fg_color = p.alert;
    visuals.error_fg_color = p.alert;
    visuals.selection.bg_fill = p.accent.gamma_multiply(if p.dark { 0.30 } else { 0.22 });
    visuals.selection.stroke = Stroke::new(1_f32, p.accent.gamma_multiply(0.75));
    visuals.slider_trailing_fill = true;
    visuals.handle_shape = egui::style::HandleShape::Circle;
    let control = CornerRadius::same(ROW_RADIUS);
    for (state, fill, edge, ink) in [
        (&mut visuals.widgets.noninteractive, p.surface, Stroke::NONE, p.text),
        (&mut visuals.widgets.inactive, p.raised, Stroke::NONE, p.text),
        (&mut visuals.widgets.hovered, p.hover, Stroke::new(1_f32, p.border_hover), p.text),
        (&mut visuals.widgets.active, p.hover, Stroke::new(1_f32, p.accent.gamma_multiply(0.55)), p.text),
        (&mut visuals.widgets.open, p.raised, Stroke::new(1_f32, p.hairline), p.text),
    ] {
        state.bg_fill = fill;
        state.weak_bg_fill = fill;
        state.bg_stroke = edge;
        state.fg_stroke = Stroke::new(1_f32, ink);
        state.corner_radius = control;
        state.expansion = 0.;
    }
    visuals.widgets.inactive.bg_fill = p.rail;
    ctx.set_visuals_of(target_theme, visuals);
    ctx.style_mut_of(target_theme, |style| {
        style.spacing.item_spacing = egui::vec2(8., 8.);
        style.spacing.button_padding = egui::vec2(14., 7.);
        style.spacing.interact_size.y = 32.;
        style.spacing.slider_width = 190.;
        style.spacing.slider_rail_height = 5.;
        style.spacing.text_edit_width = 240.;
        let mut scroll = egui::style::ScrollStyle::floating();
        scroll.bar_width = 4.;
        scroll.floating_width = 3.;
        scroll.bar_inner_margin = 4.;
        scroll.bar_outer_margin = 2.;
        scroll.dormant_background_opacity = 0.0;
        scroll.active_background_opacity = 0.0;
        scroll.dormant_handle_opacity = 0.24;
        scroll.active_handle_opacity = 0.56;
        scroll.interact_handle_opacity = 0.80;
        style.spacing.scroll = scroll;
        style.animation_time = 0.16;
        for (text_style, size) in [
            (egui::TextStyle::Body, 13.5),
            (egui::TextStyle::Button, 13.5),
            (egui::TextStyle::Small, 11.5),
            (egui::TextStyle::Heading, 18.),
        ] {
            if let Some(font) = style.text_styles.get_mut(&text_style) {
                font.size = size;
            }
        }
    });
}

/// The surface for context menus and compact popups.
pub(super) fn panel(padding: i8) -> egui::Frame {
    let p = palette();
    egui::Frame::NONE
        .fill(p.surface)
        .stroke(Stroke::new(1_f32, p.hairline))
        .corner_radius(RADIUS)
        .inner_margin(egui::Margin::same(padding))
        .shadow(shadow())
}

/// The outer frame of the two-column Settings window (CanvasTTY unified panel style).
pub(super) fn settings_window() -> egui::Frame {
    let p = palette();
    egui::Frame::NONE
        .fill(p.surface)
        .stroke(Stroke::new(1_f32, p.border_hover))
        .corner_radius(WINDOW_RADIUS)
        .inner_margin(egui::Margin::ZERO)
        .shadow(shadow())
}

/// The left sidebar container inside Settings (flush left rail, separated by a 1px hairline).
pub(super) fn sidebar_frame() -> egui::Frame {
    let p = palette();
    egui::Frame::NONE
        .fill(p.canvas)
        .stroke(Stroke::NONE)
        .corner_radius(CornerRadius {
            nw: WINDOW_RADIUS,
            sw: WINDOW_RADIUS,
            ne: 0,
            se: 0,
        })
        .inner_margin(egui::Margin::symmetric(10, 12))
}

/// A clean flat grouped settings block inside the right content pane (tonal contrast, no hard outlines).
pub(super) fn card(ui: &mut egui::Ui, add_contents: impl FnOnce(&mut egui::Ui)) {
    let p = palette();
    egui::Frame::NONE
        .fill(p.field)
        .stroke(Stroke::NONE)
        .corner_radius(CARD_RADIUS)
        .inner_margin(egui::Margin::symmetric(18, 14))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 10.;
            add_contents(ui);
        });
}

/// Section title sitting cleanly above a grouped settings block (CanvasTTY `.setting-group h3` rhythm).
pub(super) fn card_title(ui: &mut egui::Ui, title: &str) {
    let _ = card_title_action(ui, title, None);
}

/// Section title with an optional right-aligned quiet action button (e.g. "Сбросить").
pub(super) fn card_title_action(ui: &mut egui::Ui, title: &str, action: Option<&str>) -> bool {
    let mut clicked = false;
    ui.add_space(12.);
    ui.horizontal(|ui| {
        ui.set_min_height(22.);
        ui.add_space(2.);
        ui.label(egui::RichText::new(tr(title)).size(13.5).strong().color(palette().text));
        if let Some(label) = action {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                clicked = press(ui, label, 12., 22., false).clicked();
            });
        }
    });
    ui.add_space(5.);
    clicked
}

/// Two equal-width columns inside a card (stacks vertically on narrow widths).
pub(super) fn two_col<R1, R2>(
    ui: &mut egui::Ui,
    left: impl FnOnce(&mut egui::Ui) -> R1,
    right: impl FnOnce(&mut egui::Ui) -> R2,
) -> (R1, R2) {
    if ui.available_width() < 320. {
        let r1 = left(ui);
        let r2 = right(ui);
        return (r1, r2);
    }
    let gap = 16.;
    let col_w = ((ui.available_width() - gap) * 0.5).max(120.);
    let mut r1 = None;
    let mut r2 = None;
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = gap;
        ui.allocate_ui_with_layout(
            egui::vec2(col_w, 0.),
            egui::Layout::top_down(egui::Align::Min),
            |ui| {
                ui.set_width(col_w);
                r1 = Some(left(ui));
            },
        );
        ui.allocate_ui_with_layout(
            egui::vec2(col_w, 0.),
            egui::Layout::top_down(egui::Align::Min),
            |ui| {
                ui.set_width(col_w);
                r2 = Some(right(ui));
            },
        );
    });
    (r1.unwrap(), r2.unwrap())
}

/// Accent status pill for features under development (e.g. "В РАЗРАБОТКЕ").
pub(super) fn wip_badge(ui: &mut egui::Ui, text: &str) {
    let p = palette();
    let galley = ui.painter().layout_no_wrap(
        tr(text).into_owned(),
        egui::FontId::proportional(10.5),
        p.accent,
    );
    let pad = egui::vec2(16., 8.);
    let (rect, _) = ui.allocate_exact_size(galley.size() + pad, Sense::hover());
    if ui.is_rect_visible(rect) {
        ui.painter().rect_filled(rect, CornerRadius::same(6), p.accent.gamma_multiply(0.16));
        let pos = egui::pos2(
            rect.center().x - galley.size().x * 0.5,
            rect.center().y - galley.size().y * 0.5,
        );
        ui.painter().galley(pos, galley, p.accent);
    }
}

/// Horizontal segmented sub-tabs bar beneath the Settings header (flat CanvasTTY `.settings-subtabs`).
pub(super) fn subtabs<T: Copy + PartialEq>(
    ui: &mut egui::Ui,
    id_salt: impl std::hash::Hash,
    current: &mut T,
    items: &[(T, &str)],
) -> bool {
    let p = palette();
    let mut changed = false;
    let bar_id = ui.make_persistent_id(id_salt);
    let active_idx = items.iter().position(|(v, _)| v == current).unwrap_or(0);
    egui::Frame::NONE
        .fill(p.canvas)
        .stroke(Stroke::NONE)
        .corner_radius(CornerRadius::same(11))
        .inner_margin(egui::Margin::same(4))
        .show(ui, |ui| {
            let count = items.len().max(1) as f32;
            let total_w = ui.available_width();
            let gap = 4.;
            let btn_w = ((total_w - gap * (count - 1.)) / count).max(56.);
            let height = 32.;
            let (track_rect, _) = ui.allocate_exact_size(egui::vec2(total_w, height), Sense::hover());
            let mut rects = Vec::with_capacity(items.len());
            for (i, _) in items.iter().enumerate() {
                let x = track_rect.left() + i as f32 * (btn_w + gap);
                rects.push(Rect::from_min_size(egui::pos2(x, track_rect.top()), egui::vec2(btn_w, height)));
            }
            if let Some(target) = rects.get(active_idx) {
                let rel_x = target.left() - track_rect.left();
                let anim_rel_x = ui.ctx().animate_value_with_time(bar_id.with("x"), rel_x, 0.18);
                let pill = Rect::from_min_size(egui::pos2(track_rect.left() + anim_rel_x, target.top()), target.size());
                ui.painter().rect_filled(pill, CornerRadius::same(8), p.raised);
            }
            for (i, &(val, label)) in items.iter().enumerate() {
                let rect = rects[i];
                let resp = ui.interact(rect, bar_id.with(i), Sense::click());
                let active = i == active_idx;
                let lit = ease(ui.ctx().animate_bool_with_time(
                    resp.id.with("lit"),
                    active || resp.hovered() || resp.has_focus(),
                    0.14,
                ));
                if !active && lit > 0.01 {
                    ui.painter().rect_filled(rect, CornerRadius::same(8), glow(lit * 0.55));
                }
                let ink = if active { p.text } else { p.muted.lerp_to_gamma(p.text, lit * 0.75) };
                let galley = ui.painter().layout_no_wrap(
                    tr(label).into_owned(),
                    egui::FontId::proportional(12.8),
                    ink,
                );
                let clip = ui.painter().with_clip_rect(rect.shrink2(egui::vec2(6., 0.)));
                clip.galley(
                    egui::pos2(
                        (rect.center().x - galley.size().x * 0.5).max(rect.left() + 6.),
                        rect.center().y - galley.size().y * 0.5,
                    ),
                    galley,
                    ink,
                );
                if resp.clicked() && !active {
                    *current = val;
                    changed = true;
                }
            }
        });
    changed
}

/// Horizontal segmented mode selector supporting per-option enable/disable state and hover hints.
/// Each option gets an equal share of the available width so items never overlap.
pub(super) fn segmented_modes<T: Copy + PartialEq>(
    ui: &mut egui::Ui,
    id_salt: impl std::hash::Hash,
    current: &mut T,
    items: &[(T, &str, bool, &str)],
) -> bool {
    let p = palette();
    let mut changed = false;
    let bar_id = ui.make_persistent_id(id_salt);
    let parent_enabled = ui.is_enabled();
    let active_idx = items.iter().position(|(v, ..)| v == current).unwrap_or(0);
    egui::Frame::NONE
        .fill(p.canvas)
        .stroke(Stroke::new(1_f32, p.hairline))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(egui::Margin::same(4))
        .show(ui, |ui| {
            let count = items.len().max(1) as f32;
            let total_w = ui.available_width();
            let gap = 4.;
            let btn_w = ((total_w - gap * (count - 1.)) / count).max(64.);
            let height = 32.;
            let (track_rect, _) = ui.allocate_exact_size(egui::vec2(total_w, height), Sense::hover());
            let mut rects = Vec::with_capacity(items.len());
            for (i, _) in items.iter().enumerate() {
                let x = track_rect.left() + i as f32 * (btn_w + gap);
                rects.push(Rect::from_min_size(egui::pos2(x, track_rect.top()), egui::vec2(btn_w, height)));
            }
            if let Some(target) = rects.get(active_idx) {
                let rel_x = target.left() - track_rect.left();
                let anim_rel_x = ui.ctx().animate_value_with_time(bar_id.with("x"), rel_x, 0.16);
                let pill = Rect::from_min_size(egui::pos2(track_rect.left() + anim_rel_x, target.top()), target.size());
                ui.painter().rect(
                    pill,
                    CornerRadius::same(7),
                    p.raised,
                    Stroke::new(1_f32, p.accent.gamma_multiply(0.55)),
                    egui::StrokeKind::Inside,
                );
            }
            for (i, &(val, label, opt_enabled, hint)) in items.iter().enumerate() {
                let rect = rects[i];
                let can_click = parent_enabled && opt_enabled;
                let sense = if can_click { Sense::click() } else { Sense::hover() };
                let mut resp = ui.interact(rect, bar_id.with(i), sense);
                if !hint.is_empty() && !opt_enabled {
                    resp = resp.on_hover_text(tr(hint));
                }
                let active = i == active_idx;
                let lit = ease(ui.ctx().animate_bool_with_time(
                    resp.id.with("lit"),
                    active || (can_click && (resp.hovered() || resp.has_focus())),
                    0.14,
                ));
                if !active && can_click && lit > 0.01 {
                    ui.painter().rect_filled(rect, CornerRadius::same(7), glow(lit * 0.6));
                }
                let ink = if !opt_enabled {
                    p.subtle.gamma_multiply(0.65)
                } else if active {
                    p.text
                } else {
                    p.muted.lerp_to_gamma(p.text, lit * 0.8)
                };
                let galley = ui.painter().layout_no_wrap(
                    tr(label).into_owned(),
                    egui::FontId::proportional(12.5),
                    ink,
                );
                let clip = ui.painter().with_clip_rect(rect.shrink2(egui::vec2(6., 0.)));
                clip.galley(
                    egui::pos2(
                        (rect.center().x - galley.size().x * 0.5).max(rect.left() + 6.),
                        rect.center().y - galley.size().y * 0.5,
                    ),
                    galley,
                    ink,
                );
                if can_click && resp.clicked() && !active {
                    *current = val;
                    changed = true;
                }
            }
        });
    changed
}

/// Floating pill frame for the chat/voice composer.
pub(super) fn composer_pill(listening: bool, focused: bool) -> egui::Frame {
    let p = palette();
    let edge = if listening {
        p.accent
    } else if focused {
        p.accent.gamma_multiply(0.75)
    } else {
        p.border_hover
    };
    egui::Frame::NONE
        .fill(p.pill_bg)
        .stroke(Stroke::new(if listening || focused { 1.4_f32 } else { 1_f32 }, edge))
        .corner_radius(22)
        .inner_margin(egui::Margin::symmetric(10, 7))
        .shadow(shadow())
}

/// Minimalist navigation tab in the Settings sidebar (CanvasTTY + SL UI rhythm).
pub(super) fn sidebar_tab(ui: &mut egui::Ui, icon: Icon, label: &str, active: bool) -> egui::Response {
    let p = palette();
    let label_tr = tr(label);
    let size = egui::vec2(ui.available_width(), 40.);
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, ui.is_enabled(), label_tr.as_ref()));
    let lit = ease(ui.ctx().animate_bool_with_time(
        response.id.with("lit"),
        active || response.hovered() || response.has_focus(),
        0.15,
    ));
    let active_t = ease(ui.ctx().animate_bool_with_time(response.id.with("act"), active, 0.16));
    if ui.is_rect_visible(rect) {
        let painter = ui.painter();
        let fill = if active_t > 0.01 {
            p.surface.lerp_to_gamma(p.canvas, 1. - active_t)
        } else {
            glow(lit * 0.65)
        };
        painter.rect_filled(rect, CornerRadius::same(9), fill);
        let badge = Rect::from_min_size(
            egui::pos2(rect.left() + 8., rect.center().y - 12.),
            egui::vec2(24., 24.),
        );
        let badge_fill = p.raised.lerp_to_gamma(p.accent, active_t);
        painter.rect_filled(badge, CornerRadius::same(7), badge_fill);
        let icon_ink = p
            .muted
            .lerp_to_gamma(p.text, lit * 0.7)
            .lerp_to_gamma(p.on_primary, active_t);
        let text_ink = if active { p.text } else { p.muted.lerp_to_gamma(p.text, lit * 0.85) };
        let slot = Rect::from_center_size(badge.center(), egui::vec2(14.5, 14.5));
        icon.paint(painter, slot, icon_ink, 0);
        let galley = painter.layout_no_wrap(label_tr.into_owned(), egui::FontId::proportional(13.), text_ink);
        painter.galley(egui::pos2(rect.left() + 41., rect.center().y - galley.size().y * 0.5), galley, text_ink);
    }
    response
}

/// Compact sidebar search input (CanvasTTY style) with an inline clear button.
pub(super) fn search_field(ui: &mut egui::Ui, query: &mut String, hint: &str) -> egui::Response {
    let p = palette();
    let hint_tr = tr(hint);
    let mut clear_clicked = false;
    let resp = ui
        .scope(|ui| {
            let visuals = ui.visuals_mut();
            visuals.extreme_bg_color = p.field;
            visuals.widgets.inactive.bg_stroke = Stroke::new(1_f32, p.hairline);
            visuals.widgets.hovered.bg_stroke = Stroke::new(1_f32, p.border_hover);
            visuals.selection.stroke = Stroke::new(1.3_f32, p.accent.gamma_multiply(0.85));
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 4.;
                let clear_w = if query.is_empty() { 0. } else { 24. };
                let edit_w = (ui.available_width() - clear_w).max(80.);
                let r = ui.add(
                    egui::TextEdit::singleline(query)
                        .desired_width(edit_w)
                        .hint_text(egui::RichText::new(hint_tr.as_ref()).size(12.).color(p.subtle))
                        .font(egui::FontId::proportional(12.5))
                        .margin(egui::Margin::symmetric(9, 6))
                        .text_color(p.text),
                );
                if !query.is_empty() {
                    let btn = ui.add_sized(
                        egui::vec2(20., 26.),
                        egui::Button::new(egui::RichText::new("×").size(14.).color(p.muted))
                            .fill(Color32::TRANSPARENT)
                            .stroke(Stroke::NONE)
                            .corner_radius(6),
                    );
                    if btn.on_hover_text(tr("Очистить поиск").as_ref()).clicked() {
                        clear_clicked = true;
                    }
                }
                r
            })
            .inner
        })
        .inner;
    if clear_clicked {
        query.clear();
    }
    resp
}

/// Two-line search match row in the Settings sidebar (setting title + section breadcrumb).
pub(super) fn search_result_row(
    ui: &mut egui::Ui,
    title: &str,
    section: &str,
    active: bool,
) -> egui::Response {
    let p = palette();
    let title_tr = tr(title);
    let section_tr = tr(section);
    let size = egui::vec2(ui.available_width(), 42.);
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::Button, ui.is_enabled(), title_tr.as_ref())
    });
    let lit = ease(ui.ctx().animate_bool_with_time(
        response.id.with("s_lit"),
        active || response.hovered() || response.has_focus(),
        0.14,
    ));
    if ui.is_rect_visible(rect) {
        let painter = ui.painter();
        let fill = if active {
            p.surface
        } else {
            glow(lit * 0.65)
        };
        painter.rect_filled(rect, CornerRadius::same(8), fill);
        let max_w = (rect.width() - 16.).max(40.);
        let title_ink = if active {
            p.text
        } else {
            p.muted.lerp_to_gamma(p.text, 0.55 + lit * 0.45)
        };
        let title_galley = painter.layout(
            title_tr.into_owned(),
            egui::FontId::proportional(12.5),
            title_ink,
            max_w,
        );
        let sec_galley = painter.layout(
            section_tr.into_owned(),
            egui::FontId::proportional(10.5),
            p.subtle,
            max_w,
        );
        painter.galley(egui::pos2(rect.left() + 8., rect.top() + 5.), title_galley, title_ink);
        painter.galley(egui::pos2(rect.left() + 8., rect.top() + 23.), sec_galley, p.subtle);
    }
    response
}

/// Dedicated compact EN / RU language switcher pinned in the Settings sidebar.
pub(super) fn language_switcher(ui: &mut egui::Ui, lang: &mut crate::profile::UiLanguage) -> (bool, egui::Rect) {
    let p = palette();
    let mut changed = false;
    let row = ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.;
        ui.add_space(4.);
        ui.label(egui::RichText::new(tr("Язык")).size(12.).color(p.muted));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 4.;
            for (code, value) in [
                ("RU", crate::profile::UiLanguage::Ru),
                ("EN", crate::profile::UiLanguage::En),
            ] {
                let selected = *lang == value;
                let (rect, resp) = ui.allocate_exact_size(egui::vec2(34., 24.), Sense::click());
                if ui.is_rect_visible(rect) {
                    let painter = ui.painter();
                    let fill = if selected {
                        p.accent
                    } else if resp.hovered() {
                        p.raised
                    } else {
                        p.field
                    };
                    let stroke = if selected {
                        Stroke::NONE
                    } else {
                        Stroke::new(1_f32, p.hairline)
                    };
                    painter.rect(rect, CornerRadius::same(6), fill, stroke, StrokeKind::Inside);
                    let ink = if selected { p.on_primary } else { p.muted };
                    let galley = painter.layout_no_wrap(
                        code.to_string(),
                        egui::FontId::proportional(11.5),
                        ink,
                    );
                    painter.galley(
                        egui::pos2(
                            rect.center().x - galley.size().x * 0.5,
                            rect.center().y - galley.size().y * 0.5,
                        ),
                        galley,
                        ink,
                    );
                }
                if resp.clicked() && !selected {
                    *lang = value;
                    changed = true;
                }
            }
        });
    });
    (changed, row.response.rect)
}

/// Compact 2x3 theme preset selector with live 3-swatch preview cards.
pub(super) fn theme_picker(ui: &mut egui::Ui, current: &mut ThemePreset) -> bool {
    let presets = [
        (ThemePreset::System, "Системная"),
        (ThemePreset::Graphite, "Графит"),
        (ThemePreset::Obsidian, "Обсидиан"),
        (ThemePreset::Nord, "Норд"),
        (ThemePreset::Paper, "Бумага"),
        (ThemePreset::Sand, "Песок"),
    ];
    let mut changed = false;
    let p = palette();
    let cols = if ui.available_width() >= 330. { 3 } else { 2 };
    let gap = 8.;
    let card_w = ((ui.available_width() - gap * (cols as f32 - 1.)) / cols as f32).floor().max(84.);
    let card_h = 48.;
    let system_dark = ui.ctx().system_theme().map_or(true, |t| t == egui::Theme::Dark);

    for row in presets.chunks(cols) {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = gap;
            for &(preset, name) in row {
                let selected = *current == preset;
                let name_tr = tr(name);
                let (rect, response) = ui.allocate_exact_size(egui::vec2(card_w, card_h), Sense::click());
                response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, name_tr.as_ref()));
                let lit = ease(ui.ctx().animate_bool_with_time(
                    response.id.with("lit"),
                    selected || response.hovered() || response.has_focus(),
                    0.14,
                ));
                if response.clicked() && !selected {
                    *current = preset;
                    changed = true;
                }
                if ui.is_rect_visible(rect) {
                    let painter = ui.painter();
                    let box_rect = rect.shrink(if response.is_pointer_button_down_on() { 0.8 } else { 0. });
                    let fill = if selected {
                        p.raised
                    } else {
                        p.field.lerp_to_gamma(p.raised, lit * 0.65)
                    };
                    let stroke = if selected {
                        Stroke::new(1.5_f32, p.accent)
                    } else {
                        Stroke::new(1_f32, p.hairline.lerp_to_gamma(p.border_hover, lit))
                    };
                    painter.rect(box_rect, ROW_RADIUS, fill, stroke, egui::StrokeKind::Inside);

                    // 3-swatch miniature preview of the preset palette
                    let preview = palette_by_id(palette_id(preset, system_dark));
                    let sw_y = box_rect.top() + 9.;
                    let sw_x = box_rect.left() + 10.;
                    let sw_r = 5.0;
                    for (idx, col) in [preview.canvas, preview.surface, preview.accent].into_iter().enumerate() {
                        let c = egui::pos2(sw_x + sw_r + idx as f32 * 12.5, sw_y + sw_r);
                        painter.circle(c, sw_r, col, Stroke::new(1_f32, p.hairline));
                    }
                    if selected {
                        let chk = Rect::from_center_size(
                            egui::pos2(box_rect.right() - 14., sw_y + sw_r),
                            egui::vec2(12., 12.),
                        );
                        Icon::Check.paint(painter, chk, p.accent, 0);
                    } else if preset == ThemePreset::System {
                        let ic = if system_dark { Icon::Moon } else { Icon::Sun };
                        let r = Rect::from_center_size(
                            egui::pos2(box_rect.right() - 14., sw_y + sw_r),
                            egui::vec2(12., 12.),
                        );
                        ic.paint(painter, r, p.subtle, 0);
                    }

                    let title_g = painter.layout_no_wrap(name_tr.into_owned(), egui::FontId::proportional(12.5), p.text);
                    painter.galley(egui::pos2(box_rect.left() + 10., box_rect.bottom() - 21.), title_g, p.text);
                }
            }
        });
    }
    changed
}

/// A square icon button that lights up subtly on hover.
pub(super) fn icon_button(ui: &mut egui::Ui, icon: Icon, hint: &str) -> egui::Response {
    let p = palette();
    let (rect, response) = ui.allocate_exact_size(egui::vec2(30., 30.), Sense::click());
    let lit = ease(ui.ctx().animate_bool_with_time(response.id.with("lit"), response.hovered() || response.has_focus(), 0.15));
    if ui.is_rect_visible(rect) {
        let pressed = if response.is_pointer_button_down_on() { 1. } else { 0. };
        ui.painter().rect_filled(rect.shrink(pressed), 15., glow(lit * 1.35));
        icon.paint(ui.painter(), Rect::from_center_size(rect.center(), egui::vec2(16., 16.)), p.muted.lerp_to_gamma(p.text, lit), 0);
    }
    response.on_hover_text(tr(hint))
}

/// A title row with the close action in it. Returns whether closing was asked for.
pub(super) fn header(ui: &mut egui::Ui, title: &str) -> bool {
    let mut close = false;
    ui.horizontal(|ui| {
        ui.label(egui::RichText::new(tr(title)).size(18.5).strong().color(palette().text));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            close = icon_button(ui, Icon::Close, "Закрыть · Esc").clicked();
        });
    });
    close
}

/// A hairline across a card or panel.
pub(super) fn rule(ui: &mut egui::Ui) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 3.), Sense::hover());
    ui.painter().hline(rect.x_range(), rect.center().y, Stroke::new(1_f32, hairline()));
}

/// Clean section divider inside a card.
pub(super) fn section(ui: &mut egui::Ui, title: &str) {
    ui.add_space(4.);
    let (rect, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 16.), Sense::hover());
    if ui.is_rect_visible(rect) {
        let end = ui.painter().text(rect.left_center(), egui::Align2::LEFT_CENTER,
            tr(title).to_uppercase(), egui::FontId::proportional(10.5), palette().subtle);
        if end.right() + 10. < rect.right() {
            ui.painter().hline(end.right() + 10.0..=rect.right(), rect.center().y, Stroke::new(1_f32, hairline()));
        }
    }
}

/// Subtle callout footnote with a slightly shifted tone beneath an option.
pub(super) fn note(ui: &mut egui::Ui, text: &str) {
    let p = palette();
    let resp = egui::Frame::NONE
        .fill(p.canvas)
        .stroke(Stroke::NONE)
        .corner_radius(CornerRadius::same(8))
        .inner_margin(egui::Margin { left: 12, right: 12, top: 8, bottom: 8 })
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(egui::RichText::new(tr(text)).size(12.).color(p.muted));
        })
        .response;
    let bar = Rect::from_min_max(
        egui::pos2(resp.rect.left() + 2., resp.rect.top() + 6.),
        egui::pos2(resp.rect.left() + 4., resp.rect.bottom() - 6.),
    );
    ui.painter().rect_filled(bar, CornerRadius::same(1), p.border_hover);
}

/// Error or status alert banner.
pub(super) fn alert(ui: &mut egui::Ui, text: &str) {
    let alert_col = palette().alert;
    egui::Frame::NONE
        .fill(alert_col.gamma_multiply(0.14))
        .stroke(Stroke::new(1_f32, alert_col.gamma_multiply(0.35)))
        .corner_radius(ROW_RADIUS)
        .inner_margin(egui::Margin::symmetric(12, 8))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(egui::RichText::new(tr(text)).color(alert_col));
        });
}

/// SL UI matte text input with crisp border, hover highlight, and accent focus ring.
fn edit(ui: &mut egui::Ui, text: &mut String, hidden: bool) -> egui::Response {
    let p = palette();
    ui.scope(|ui| {
        let visuals = ui.visuals_mut();
        visuals.extreme_bg_color = p.field;
        visuals.widgets.inactive.bg_stroke = Stroke::new(1_f32, p.hairline);
        visuals.widgets.hovered.bg_stroke = Stroke::new(1_f32, p.border_hover);
        visuals.selection.stroke = Stroke::new(1.4_f32, p.accent.gamma_multiply(0.85));
        ui.add(
            egui::TextEdit::singleline(text)
                .password(hidden)
                .desired_width(f32::INFINITY)
                .margin(egui::Margin::symmetric(12, 8))
                .text_color(p.text),
        )
    }).inner
}

/// A single-line text input filling the available width.
pub(super) fn field(ui: &mut egui::Ui, text: &mut String) -> egui::Response {
    edit(ui, text, false)
}

/// A password / API key input.
pub(super) fn secret(ui: &mut egui::Ui, text: &mut String) -> egui::Response {
    edit(ui, text, true)
}

/// Multi-line text editor (e.g. DSH system instructions) styled to match the flat matte surface.
pub(super) fn multiline(ui: &mut egui::Ui, text: &mut String, hint: &str, rows: usize) -> egui::Response {
    let p = palette();
    ui.scope(|ui| {
        let visuals = ui.visuals_mut();
        visuals.extreme_bg_color = p.field;
        visuals.widgets.inactive.bg_stroke = Stroke::new(1_f32, p.hairline);
        visuals.widgets.hovered.bg_stroke = Stroke::new(1_f32, p.border_hover);
        visuals.selection.stroke = Stroke::new(1.4_f32, p.accent.gamma_multiply(0.85));
        ui.add(
            egui::TextEdit::multiline(text)
                .desired_width(f32::INFINITY)
                .desired_rows(rows)
                .hint_text(egui::RichText::new(tr(hint)).color(p.subtle))
                .margin(egui::Margin::symmetric(12, 10))
                .text_color(p.text),
        )
    }).inner
}

/// Removable list row with a trailing cross button.
pub(super) fn removable(ui: &mut egui::Ui, hint: &str, entry: impl FnOnce(&mut egui::Ui)) -> bool {
    ui.horizontal(|ui| {
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let remove = icon_button(ui, Icon::Close, hint).clicked();
            entry(ui);
            remove
        }).inner
    }).inner
}

/// A label on the left with its control aligned to the right.
pub(super) fn value_row(ui: &mut egui::Ui, label: &str, control: impl FnOnce(&mut egui::Ui)) {
    ui.horizontal(|ui| {
        ui.label(egui::RichText::new(tr(label)).color(palette().text));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), control);
    });
}

fn press(ui: &mut egui::Ui, text: &str, size: f32, height: f32, filled: bool) -> egui::Response {
    let p = palette();
    let text_tr = tr(text);
    let galley = ui.painter().layout_no_wrap(text_tr.as_ref().to_owned(), egui::FontId::proportional(size), p.text);
    let pad = if filled { 15. } else { 10. };
    let (rect, response) = ui.allocate_exact_size(egui::vec2(galley.size().x + 2. * pad, height), Sense::click());
    response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, ui.is_enabled(), text_tr.as_ref()));
    let lit = ease(ui.ctx().animate_bool_with_time(response.id.with("lit"), response.hovered() || response.has_focus(), 0.14));
    if ui.is_rect_visible(rect) {
        let rect = rect.shrink(if response.is_pointer_button_down_on() { 0.8 } else { 0. });
        let ink = if filled {
            ui.painter().rect(
                rect,
                CONTROL_RADIUS,
                p.raised.lerp_to_gamma(p.hover, lit),
                Stroke::new(1_f32, p.hairline.lerp_to_gamma(p.border_hover, lit)),
                egui::StrokeKind::Inside,
            );
            p.text
        } else {
            ui.painter().rect_filled(rect, ROW_RADIUS, glow(lit * 1.35));
            p.muted.lerp_to_gamma(p.text, lit)
        };
        ui.painter().galley(rect.center() - galley.size() * 0.5, galley, ink);
    }
    response
}

/// A rounded secondary action button.
pub(super) fn button(ui: &mut egui::Ui, text: &str) -> egui::Response {
    press(ui, text, 13., 32., true)
}

/// A quiet inline text action.
pub(super) fn quiet(ui: &mut egui::Ui, text: &str) -> egui::Response {
    press(ui, text, 12.5, 28., false)
}

/// Attachment chip with dismiss cross.
pub(super) fn chip(ui: &mut egui::Ui, text: &str, hint: &str) -> egui::Response {
    let p = palette();
    let galley = ui.painter().layout_no_wrap(tr(text).into_owned(), egui::FontId::proportional(12.), p.text);
    let (rect, response) = ui.allocate_exact_size(egui::vec2(galley.size().x + 38., 26.), Sense::click());
    let lit = ease(ui.ctx().animate_bool_with_time(response.id.with("lit"), response.hovered(), 0.14));
    if ui.is_rect_visible(rect) {
        ui.painter().rect(rect, 13., p.raised.lerp_to_gamma(p.hover, lit), Stroke::new(1_f32, p.hairline), egui::StrokeKind::Inside);
        ui.painter().galley(egui::pos2(rect.left() + 12., rect.center().y - galley.size().y * 0.5), galley, p.text);
        Icon::Close.paint(ui.painter(), Rect::from_center_size(egui::pos2(rect.right() - 14., rect.center().y), egui::vec2(10., 10.)),
            p.muted.lerp_to_gamma(p.text, lit), 0);
    }
    response.on_hover_text(tr(hint))
}

/// Circular high-contrast send button inside the composer pill.
pub(super) fn send(ui: &mut egui::Ui, hint: &str) -> egui::Response {
    let p = palette();
    let (rect, response) = ui.allocate_exact_size(egui::vec2(32., 32.), Sense::click());
    let lit = ease(ui.ctx().animate_bool_with_time(response.id.with("lit"), response.hovered(), 0.14));
    if ui.is_rect_visible(rect) {
        let radius = if response.is_pointer_button_down_on() { 15. } else { 16. };
        let fill = p.primary_fill.lerp_to_gamma(p.accent, lit * 0.25);
        ui.painter().circle_filled(rect.center(), radius, fill);
        Icon::Send.paint(ui.painter(), Rect::from_center_size(rect.center(), egui::vec2(15., 15.)), p.on_primary, 0);
    }
    response.on_hover_text(tr(hint))
}

/// Slider row with accent trailing fill and smooth SL UI handle response.
pub(super) fn slider(ui: &mut egui::Ui, label: &str, value: &mut f32, range: std::ops::RangeInclusive<f32>, shown: &str) -> egui::Response {
    let p = palette();
    let (rect, mut response) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 40.), Sense::click_and_drag());
    let rail = Rect::from_min_max(egui::pos2(rect.left() + 2., rect.bottom() - 11.), egui::pos2(rect.right() - 2., rect.bottom() - 6.5));
    let (low, high) = (*range.start(), *range.end());
    if let Some(pointer) = response.interact_pointer_pos().filter(|_| response.dragged() || response.clicked()) {
        let next = low + (high - low) * ((pointer.x - rail.left()) / rail.width()).clamp(0., 1.);
        if next != *value {
            *value = next;
            response.mark_changed();
        }
    }
    let lit = ease(ui.ctx().animate_bool_with_time(response.id.with("lit"), response.hovered() || response.dragged(), 0.14));
    if ui.is_rect_visible(rect) {
        let painter = ui.painter();
        painter.text(rect.left_top() + egui::vec2(2., 2.), egui::Align2::LEFT_TOP, tr(label).as_ref(), egui::FontId::proportional(13.), p.text);
        painter.text(rect.right_top() + egui::vec2(-2., 2.), egui::Align2::RIGHT_TOP, tr(shown).as_ref(), egui::FontId::proportional(12.), p.muted);
        let at = rail.left() + rail.width() * ((*value - low) / (high - low).max(1e-6)).clamp(0., 1.);
        painter.rect_filled(rail, 2.5, p.rail.gamma_multiply(0.65));
        painter.rect_filled(Rect::from_min_max(rail.min, egui::pos2(at, rail.bottom())), 2.5, p.accent);
        painter.circle_filled(egui::pos2(at, rail.center().y + 0.8), 6.8 + lit * 1.1, Color32::from_black_alpha(if p.dark { 80 } else { 36 }));
        let knob = if p.dark { p.accent.lerp_to_gamma(Color32::WHITE, 0.2 + lit * 0.25) } else { p.surface };
        painter.circle(
            egui::pos2(at, rail.center().y),
            6.8 + lit * 1.1,
            knob,
            Stroke::new(if p.dark { 0_f32 } else { 1.8_f32 }, p.accent),
        );
    }
    response
}

/// A collapsible inline category inside a card (SL UI smooth chevron & subtle inset panel).
pub(super) fn fold(ui: &mut egui::Ui, label: &str, contents: impl FnOnce(&mut egui::Ui)) {
    let p = palette();
    ui.push_id(label, |ui| {
        let id = ui.id().with("open");
        let mut open = ui.data(|d| d.get_temp::<bool>(id)).unwrap_or(false);
        if setting_row(ui, label, None, Some((Icon::Chevron, if open { 0 } else { 3 })), open).clicked() {
            open = !open;
        }
        if open {
            ui.add_space(2.);
            egui::Frame::NONE
                .fill(p.field)
                .stroke(Stroke::new(1_f32, p.hairline))
                .corner_radius(ROW_RADIUS)
                .inner_margin(egui::Margin::symmetric(11, 8))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.spacing_mut().item_spacing.y = 6.;
                    contents(ui);
                });
        }
        ui.data_mut(|d| d.insert_temp(id, open));
    });
}

/// Muted helper caption.
pub(super) fn caption(ui: &mut egui::Ui, text: &str) {
    ui.label(egui::RichText::new(tr(text)).size(12.).color(palette().muted));
}

/// Primary pill action button.
pub(super) fn primary(text: &str) -> egui::Button<'static> {
    let p = palette();
    egui::Button::new(egui::RichText::new(tr(text).into_owned()).color(p.on_primary).strong())
        .fill(p.primary_fill)
        .corner_radius(CONTROL_RADIUS)
        .min_size(egui::vec2(0., 34.))
}

/// Right-aligned pill toggle switch (SL UI smooth cubic-bezier slide).
pub(super) fn toggle(ui: &mut egui::Ui, on: &mut bool, label: &str) -> egui::Response {
    let p = palette();
    let width = ui.available_width();
    let galley = ui.painter().layout(tr(label).into_owned(), egui::FontId::proportional(13.5), p.text, (width - 56.).max(20.));
    let size = egui::vec2(width, 32f32.max(galley.size().y + 8.));
    let (rect, mut response) = ui.allocate_exact_size(size, Sense::click());
    if response.clicked() {
        *on = !*on;
        response.mark_changed();
    }
    let slide = ease(ui.ctx().animate_bool_with_time(response.id, *on, 0.18));
    let lit = ease(ui.ctx().animate_bool_with_time(response.id.with("lit"), response.hovered(), 0.14));
    if ui.is_rect_visible(rect) {
        let painter = ui.painter();
        painter.galley(egui::pos2(rect.left() + 2., rect.center().y - galley.size().y * 0.5), galley, p.text);
        let track = Rect::from_min_size(egui::pos2(rect.right() - 42., rect.center().y - 11.5), egui::vec2(42., 23.));
        let fill = p.field.lerp_to_gamma(p.accent, slide);
        let border = p.rail.lerp_to_gamma(p.accent, slide.max(lit * 0.35));
        painter.rect(track, 11.5, fill, Stroke::new(1_f32, border), egui::StrokeKind::Inside);
        let knob_cx = track.left() + 11.5 + 19. * slide;
        let knob_off = if p.dark { p.muted } else { p.surface };
        let knob_on = if p.dark { p.on_primary } else { Color32::WHITE };
        painter.circle_filled(egui::pos2(knob_cx, track.center().y), 8.2, knob_off.lerp_to_gamma(knob_on, slide));
    }
    response
}

pub(super) fn setting_row(ui: &mut egui::Ui, label: &str, icon: Option<Icon>, mark: Option<(Icon, u8)>, selected: bool) -> egui::Response {
    let size = egui::vec2(ui.available_width(), 33.);
    menu_row(ui, size, icon, false, label, selected, mark, 1.)
}

/// Expandable inline choice list (avoids secondary popups getting clipped by click-through).
pub(super) fn setting_list(ui: &mut egui::Ui, label: &str, selected: &str, contents: impl FnOnce(&mut egui::Ui) -> bool) {
    let p = palette();
    ui.push_id(label, |ui| {
        let id = ui.id().with("open");
        let mut open = ui.data(|d| d.get_temp::<bool>(id)).unwrap_or(false);
        let size = egui::vec2(ui.available_width(), 34.);
        let (rect, response) = ui.allocate_exact_size(size, Sense::click());
        let lit = ease(ui.ctx().animate_bool_with_time(response.id.with("lit"), open || response.hovered(), 0.14));
        if ui.is_rect_visible(rect) {
            let painter = ui.painter();
            painter.rect_filled(rect, ROW_RADIUS, glow(lit * 0.85));
            let left_text = painter.layout_no_wrap(tr(label).into_owned(), egui::FontId::proportional(13.5), p.text);
            painter.galley(egui::pos2(rect.left() + 2., rect.center().y - left_text.size().y * 0.5), left_text, p.text);
            let value_col = p.muted.lerp_to_gamma(p.text, lit);
            let selected_tr = tr(selected);
            let value_text = painter.layout_no_wrap(selected_tr.as_ref().to_owned(), egui::FontId::proportional(12.5), value_col);
            let pill_w = (value_text.size().x + 34.).min(rect.width() * 0.55);
            let pill = Rect::from_min_size(egui::pos2(rect.right() - pill_w, rect.center().y - 13.), egui::vec2(pill_w, 26.));
            painter.rect(pill, 10., p.raised.lerp_to_gamma(p.hover, lit), Stroke::new(1_f32, p.hairline), egui::StrokeKind::Inside);
            let clip = painter.with_clip_rect(Rect::from_min_max(egui::pos2(pill.left() + 10., pill.top()), egui::pos2(pill.right() - 22., pill.bottom())));
            clip.galley(egui::pos2(pill.left() + 10., pill.center().y - value_text.size().y * 0.5), value_text, value_col);
            let chev = Rect::from_center_size(egui::pos2(pill.right() - 12., pill.center().y), egui::vec2(12., 12.));
            Icon::Chevron.paint(painter, chev, value_col, if open { 0 } else { 3 });
        }
        if response.on_hover_text(tr(selected)).clicked() {
            open = !open;
        }
        if open {
            ui.add_space(2.);
            let picked = egui::Frame::NONE
                .fill(p.field)
                .stroke(Stroke::new(1_f32, p.hairline))
                .corner_radius(ROW_RADIUS)
                .inner_margin(egui::Margin::same(6))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.spacing_mut().item_spacing.y = 2.;
                    contents(ui)
                }).inner;
            if picked { open = false; }
        }
        ui.data_mut(|d| d.insert_temp(id, open));
    });
}

pub(super) fn choice(ui: &mut egui::Ui, label: &str, selected: bool) -> egui::Response {
    setting_row(ui, label, None, selected.then_some((Icon::Check, 0)), selected)
}

pub(super) fn choices<T: Clone + PartialEq>(ui: &mut egui::Ui, label: &str, current: &mut T, choices: &[(T, &str)]) {
    let selected = choices.iter().find(|(value, _)| value == current).map_or("Выберите", |(_, label)| *label);
    setting_list(ui, label, selected, |ui| {
        for (value, label) in choices {
            if choice(ui, label, value == current).clicked() {
                current.clone_from(value);
                return true;
            }
        }
        false
    });
}

/// Inset divider rule between logical sections of a floating menu (SL UI `.menu-rule`).
pub(super) fn menu_rule(ui: &mut egui::Ui, width: f32, shown: f32) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(width, 9.), Sense::hover());
    if ui.is_rect_visible(rect) {
        let inset = 8.;
        if rect.width() > inset * 2. + 4. {
            ui.painter().hline(
                (rect.left() + inset)..=(rect.right() - inset),
                rect.center().y,
                Stroke::new(1_f32, hairline().gamma_multiply(shown)),
            );
        }
    }
}

/// One row of a menu: an icon, a label and, at the far end, a mark.
#[allow(clippy::too_many_arguments)]
pub(super) fn menu_row(
    ui: &mut egui::Ui,
    size: egui::Vec2,
    icon: Option<Icon>,
    slot: bool,
    label: &str,
    selected: bool,
    mark: Option<(Icon, u8)>,
    shown: f32,
) -> egui::Response {
    menu_row_toned(ui, size, icon.map(|i| (i, 0)), slot, label, selected, mark, RowTone::Default, shown)
}

/// Menu row with explicit icon rotation and visual tone (default, accent, or danger).
#[allow(clippy::too_many_arguments)]
pub(super) fn menu_row_toned(
    ui: &mut egui::Ui,
    size: egui::Vec2,
    icon: Option<(Icon, u8)>,
    slot: bool,
    label: &str,
    selected: bool,
    mark: Option<(Icon, u8)>,
    tone: RowTone,
    shown: f32,
) -> egui::Response {
    let p = palette();
    let label_tr = tr(label);
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, ui.is_enabled(), label_tr.as_ref()));
    let hovered = response.hovered() || response.has_focus();
    let lit = ease(ui.ctx().animate_bool_with_time(response.id.with("lit"), selected || hovered, 0.14));
    if ui.is_rect_visible(rect) {
        let rect = rect.translate(egui::vec2(0., (1. - shown) * -3.5));
        let ink = |color: Color32| color.gamma_multiply(shown);
        let painter = ui.painter();
        let bg = match tone {
            RowTone::Danger => p.alert.gamma_multiply(0.15 * lit * shown),
            RowTone::Accent => p.accent.gamma_multiply((0.08 + 0.08 * lit) * shown),
            RowTone::Default => glow(lit * 1.05).gamma_multiply(shown),
        };
        let border = if lit > 0.05 {
            let edge = match tone {
                RowTone::Danger => p.alert.gamma_multiply(0.28 * lit * shown),
                RowTone::Accent => p.accent.gamma_multiply(0.28 * lit * shown),
                RowTone::Default => p.hairline.gamma_multiply(lit * shown),
            };
            Stroke::new(1_f32, edge)
        } else {
            Stroke::NONE
        };
        painter.rect(rect, ROW_RADIUS, bg, border, egui::StrokeKind::Inside);

        let icon_color = match tone {
            RowTone::Danger => p.muted.lerp_to_gamma(p.alert, lit),
            RowTone::Accent => p.accent,
            RowTone::Default => p.muted.lerp_to_gamma(p.text, lit),
        };
        let text_color = match tone {
            RowTone::Danger => p.text.lerp_to_gamma(p.alert, lit),
            RowTone::Accent => p.text,
            RowTone::Default => p.text,
        };

        let mut left = rect.left() + 10.;
        if let Some((icon, turn)) = icon {
            let icon_rect = Rect::from_min_size(egui::pos2(left, rect.center().y - 8.5), egui::vec2(17., 17.));
            icon.paint(painter, icon_rect, ink(icon_color), turn);
        }
        if icon.is_some() || slot {
            left += 26.;
        }
        let right = rect.right() - if mark.is_some() { 28. } else { 10. };
        let galley = painter.layout(label_tr.into_owned(), egui::FontId::proportional(13.2), ink(text_color), f32::INFINITY);
        let clip = painter.with_clip_rect(Rect::from_min_max(egui::pos2(left, rect.top()), egui::pos2(right, rect.bottom())));
        clip.galley(egui::pos2(left, rect.center().y - galley.size().y * 0.5), galley, ink(text_color));
        if let Some((mark, turn)) = mark {
            let mark_color = if mark == Icon::Check && selected {
                p.accent
            } else {
                p.muted.lerp_to_gamma(p.text, lit)
            };
            let mark_rect = Rect::from_center_size(egui::pos2(rect.right() - 15., rect.center().y), egui::vec2(13., 13.));
            mark.paint(painter, mark_rect, ink(mark_color), turn);
        }
    }
    response
}

/// One message bubble in the dialogue history.
pub(super) fn bubble(ui: &mut egui::Ui, own: bool, author: &str, text: &str) {
    let p = palette();
    let width = ui.available_width();
    let layout = if own {
        egui::Layout::right_to_left(egui::Align::Min)
    } else {
        egui::Layout::left_to_right(egui::Align::Min)
    };
    ui.with_layout(layout, |ui| {
        let corner = |near: bool| if near { 6 } else { 14 };
        egui::Frame::NONE
            .fill(if own { p.raised } else { p.field })
            .stroke(Stroke::new(1_f32, p.hairline))
            .corner_radius(CornerRadius { nw: 14, ne: 14, sw: corner(!own), se: corner(own) })
            .inner_margin(egui::Margin::symmetric(12, 8))
            .show(ui, |ui| {
                ui.set_max_width(width * 0.84);
                ui.vertical(|ui| {
                    ui.label(egui::RichText::new(author).size(11.).color(p.muted));
                    ui.label(egui::RichText::new(text).color(p.text));
                });
            });
    });
}
