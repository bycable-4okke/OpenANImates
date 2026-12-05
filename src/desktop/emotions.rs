//! Stylized vector anime emotion overlays anchored to the companion's 3D head frame.
//!
//! Renders original procedural icons (anger vein, sweat drop, gloom/disappointment
//! lines + sigh puff, floating hearts, sparkles, question mark, and impact stars)
//! transformed with the posed 3D head orientation so overlays track head tilt and yaw.
//! Cheek blush is handled exclusively by the UV-mapped 3D face shader (`Blush.png`).

use crate::{Activity, Companion, Reaction};
use eframe::egui::{self, Color32, Pos2, Stroke, Vec2};
use std::f32::consts::{PI, TAU};

/// Screen-space projection of the posed 3D head bone frame.
#[derive(Clone, Copy)]
pub(super) struct HeadAnchor {
    pub center: Pos2,
    /// Head local +X (character's left / screen right when facing front), scaled by head radius.
    pub right: Vec2,
    /// Head local +Y (towards crown), scaled by head radius.
    pub up: Vec2,
    /// Head local +Z (face forward), scaled by head radius.
    pub forward: Vec2,
    /// View-space Z of the head forward vector (+1 facing viewer, -1 facing away).
    pub facing_z: f32,
    pub radius: f32,
}

impl HeadAnchor {
    #[inline]
    fn point(&self, rx: f32, ry: f32, rz: f32) -> Pos2 {
        self.center + self.right * rx + self.up * ry + self.forward * rz
    }
}

pub(super) fn paint(
    painter: &egui::Painter,
    state: &Companion,
    anchor: Option<HeadAnchor>,
    time_sec: f64,
) {
    let Some(anchor) = anchor else {
        return;
    };
    let radius = anchor.radius;
    if radius < 12. {
        return;
    }
    let reaction = state.reaction();
    let t = time_sec as f32;
    let age = state.reaction_age_ms() as f32 * 0.001;
    let pop = ease_out_back((age / 0.22).clamp(0., 1.));
    let facing_front = anchor.facing_z > -0.25;

    // Embarrassed: sweat drop beside the temple (cheek blush itself is rendered in 3D UV space).
    if reaction == Reaction::Embarrassed && facing_front {
        let alpha = (age / 0.14).clamp(0., 1.);
        paint_sweat_drop(painter, &anchor, t, alpha);
    }

    // Anger / irritation / hammer complaint / unwanted skirt lift: pulsing anger vein.
    let angry = matches!(reaction, Reaction::Irritated | Reaction::HammerComplaint)
        || matches!(state.activity(), Activity::Lift(_));
    if angry {
        let pulse = 1. + 0.13 * (t * 12.).sin().abs();
        let pos = anchor.point(0.76, 0.68, 0.25);
        paint_anger_vein(painter, pos, radius * 0.28 * pop * pulse);
        if reaction == Reaction::HammerComplaint {
            paint_impact_stars(painter, &anchor, t, age);
            paint_steam_puffs(painter, &anchor, t);
        }
    }

    // Broke free (yanked hand away in anger/stress): unified anger + stress burst.
    if reaction == Reaction::BrokeFree {
        let fade = (1. - ((age - 0.9) / 0.6).clamp(0., 1.)).max(0.);
        if fade > 0.02 {
            paint_stress_burst(painter, &anchor, t, fade);
            let pos = anchor.point(0.80, 0.70, 0.25);
            paint_anger_vein(painter, pos, radius * 0.26 * pop * fade);
        }
    }

    // Frustration / disappointment: anime gloom lines over brow + sigh puff beside mouth.
    if reaction == Reaction::Frustrated {
        let fade = (age / 0.18).clamp(0., 1.);
        paint_gloom_lines(painter, &anchor, t, fade);
        if facing_front {
            paint_sigh_puff(painter, &anchor, t, fade);
        }
    }

    // Puzzled / confused: gently bobbing '?' beside the upper temple.
    if reaction == Reaction::Puzzled {
        let bob = (t * 4.2).sin() * 0.05;
        let pos = anchor.point(0.86, 0.84 + bob, 0.15);
        paint_question_mark(painter, pos, radius * 0.44 * pop);
    }

    // Petting / affection: floating pastel hearts (cheek blush is rendered in 3D UV space).
    if state.affection > 0.24 {
        let strength = ((state.affection - 0.24) / 0.76).clamp(0., 1.);
        paint_hearts(painter, &anchor, t, strength);
    } else if reaction == Reaction::Happy {
        paint_sparkles(painter, &anchor, t, pop);
    }
}

fn ease_out_back(t: f32) -> f32 {
    let c1 = 1.70158;
    let c3 = c1 + 1.;
    1. + c3 * (t - 1.).powi(3) + c1 * (t - 1.).powi(2)
}

/// Classic 4-corner anime anger vein with crisp dark outline.
fn paint_anger_vein(painter: &egui::Painter, center: Pos2, size: f32) {
    if size < 3. {
        return;
    }
    let fill = Color32::from_rgb(0xf2, 0x3b, 0x4b);
    let outline = Color32::from_rgba_unmultiplied(0x2a, 0x09, 0x10, 0xdd);
    let inner = size * 0.28;
    let outer = size * 0.92;
    let bend = size * 0.20;
    let stroke_w = (size * 0.24).clamp(2.2, 6.5);

    for (sx, sy) in [(-1., -1.), (1., -1.), (1., 1.), (-1., 1.)] {
        let p0 = center + Vec2::new(sx * outer, sy * inner);
        let ctrl = center + Vec2::new(sx * (inner + bend), sy * (inner + bend));
        let p1 = center + Vec2::new(sx * inner, sy * outer);
        let pts: Vec<Pos2> = (0..=8)
            .map(|k| {
                let u = k as f32 / 8.;
                let v = 1. - u;
                Pos2::new(
                    v * v * p0.x + 2. * v * u * ctrl.x + u * u * p1.x,
                    v * v * p0.y + 2. * v * u * ctrl.y + u * u * p1.y,
                )
            })
            .collect();
        painter.add(egui::Shape::line(pts.clone(), Stroke::new(stroke_w + 2.2, outline)));
        painter.add(egui::Shape::line(pts, Stroke::new(stroke_w, fill)));
    }
}

/// Glossy cyan anime sweat drop sliding softly beside the temple.
fn paint_sweat_drop(painter: &egui::Painter, anchor: &HeadAnchor, t: f32, alpha: f32) {
    let radius = anchor.radius;
    let slide = ((t * 0.75) % 1.) * 0.16;
    let tip = anchor.point(-0.82, 0.56 - slide, 0.30);
    let h = radius * 0.36;
    let w = radius * 0.16;
    let a = (alpha.clamp(0., 1.) * 235.) as u8;
    let body = Color32::from_rgba_unmultiplied(0x7c, 0xd8, 0xff, a);
    let edge = Color32::from_rgba_unmultiplied(0x28, 0x76, 0xb8, a);
    let sheen = Color32::from_rgba_unmultiplied(0xff, 0xff, 0xff, (alpha.clamp(0., 1.) * 210.) as u8);

    let mut pts = Vec::with_capacity(16);
    pts.push(tip);
    let cx = tip.x;
    let cy = tip.y + h * 0.68;
    let r = w;
    for k in 0..=14 {
        let ang = -0.35 + (k as f32 / 14.) * (PI + 0.70);
        pts.push(Pos2::new(cx + r * ang.cos(), cy + r * ang.sin()));
    }
    painter.add(egui::Shape::convex_polygon(pts, body, Stroke::new(1.6, edge)));
    painter.circle_filled(Pos2::new(cx - r * 0.30, cy - r * 0.12), (r * 0.28).max(1.5), sheen);
}

/// Vertical anime disappointment / gloom lines descending over the brow, aligned to head tilt.
fn paint_gloom_lines(painter: &egui::Painter, anchor: &HeadAnchor, t: f32, alpha: f32) {
    let radius = anchor.radius;
    let a = (alpha.clamp(0., 1.) * 190.) as u8;
    let drift = (t * 2.2).sin() * 0.03;
    let count = 5;
    let down = -anchor.up.normalized();
    for k in 0..count {
        let frac = k as f32 / (count - 1) as f32 - 0.5;
        let start = anchor.point(frac * 0.96, 1.06 + drift, 0.28);
        let len = radius * (0.46 + 0.14 * (k % 2) as f32);
        let stroke_w = (radius * 0.035).clamp(1.8, 3.6);
        let color = Color32::from_rgba_unmultiplied(0x52, 0x4b, 0x86, a);
        let tip_color = Color32::from_rgba_unmultiplied(0x2d, 0x26, 0x54, a);
        painter.line_segment([start, start + down * (len * 0.65)], Stroke::new(stroke_w, tip_color));
        painter.line_segment([start + down * (len * 0.55), start + down * len], Stroke::new(stroke_w * 0.7, color));
    }
}

/// Soft anime sigh cloud drifting out beside her cheek on disappointment/frustration.
fn paint_sigh_puff(painter: &egui::Painter, anchor: &HeadAnchor, t: f32, alpha: f32) {
    let radius = anchor.radius;
    let phase = (t * 0.65) % 1.;
    let fade = alpha * (1. - phase).powf(0.8) * (phase * 5.).min(1.);
    let a = (fade.clamp(0., 1.) * 175.) as u8;
    if a < 10 {
        return;
    }
    let origin = anchor.point(0.58 + phase * 0.42, -0.22 - phase * 0.16, 0.48 + phase * 0.2);
    let r = radius * (0.09 + phase * 0.07);
    let fill = Color32::from_rgba_unmultiplied(0xe6, 0xe8, 0xf5, a);
    let edge = Color32::from_rgba_unmultiplied(0x74, 0x7a, 0x99, a);
    for (dx, dy, scale) in [(0., 0., 1.), (0.85, -0.25, 0.78), (0.75, 0.35, 0.72)] {
        let p = origin + Vec2::new(dx * r, dy * r);
        painter.circle(p, r * scale, fill, Stroke::new(1.2, edge));
    }
}

/// Rising little steam puffs on hammer complaint.
fn paint_steam_puffs(painter: &egui::Painter, anchor: &HeadAnchor, t: f32) {
    let radius = anchor.radius;
    for (idx, side) in [(-1., -0.55), (1., 0.55)].into_iter().enumerate() {
        let phase = (t * 1.1 + idx as f32 * 0.5) % 1.;
        let a = (((1. - phase) * (phase * 5.).min(1.)) * 185.) as u8;
        if a < 12 {
            continue;
        }
        let pos = anchor.point(side.1 * (1. + phase * 0.25), 0.95 + phase * 0.45, 0.12);
        let r = radius * (0.08 + phase * 0.07);
        let fill = Color32::from_rgba_unmultiplied(0xff, 0xf5, 0xf5, a);
        let edge = Color32::from_rgba_unmultiplied(0xd9, 0x6b, 0x77, a);
        painter.circle(pos, r, fill, Stroke::new(1.3, edge));
        painter.circle(pos + Vec2::new(side.0 * r * 0.65, r * 0.2), r * 0.7, fill, Stroke::new(1.1, edge));
    }
}

/// Radial anime stress/shock lines around the upper head when breaking free.
fn paint_stress_burst(painter: &egui::Painter, anchor: &HeadAnchor, t: f32, alpha: f32) {
    let radius = anchor.radius;
    let a = (alpha.clamp(0., 1.) * 210.) as u8;
    let stroke = Stroke::new((radius * 0.032).clamp(1.8, 3.5), Color32::from_rgba_unmultiplied(0xff, 0x62, 0x6d, a));
    let jitter = (t * 18.).sin() * 0.04;
    for k in 0..5 {
        let ang = -PI * 0.85 + (k as f32 / 4.) * (PI * 0.70) + jitter;
        let rx = ang.cos();
        let ry = -ang.sin();
        let p0 = anchor.point(rx * 1.05, ry * 1.05, 0.12);
        let outer = 1.32 + if k % 2 == 0 { 0.12 } else { 0. };
        let p1 = anchor.point(rx * outer, ry * outer, 0.12);
        painter.line_segment([p0, p1], stroke);
    }
}

/// Floating pastel hearts during head petting.
fn paint_hearts(painter: &egui::Painter, anchor: &HeadAnchor, t: f32, strength: f32) {
    let radius = anchor.radius;
    let specs = [
        (-0.68, 0.00, 0.18),
        (0.72, 0.34, 0.16),
        (-0.18, 0.67, 0.14),
    ];
    for (x_off, phase_off, scale) in specs {
        let phase = (t * 0.55 + phase_off) % 1.;
        let fade = strength * (phase * 4.).min(1.) * ((1. - phase) * 2.5).min(1.);
        if fade < 0.04 {
            continue;
        }
        let sway = (t * 3.1 + phase_off * TAU).sin() * 0.08;
        let pos = anchor.point(x_off + sway, 0.88 + phase * 0.65, 0.10);
        paint_heart(painter, pos, radius * scale * (0.85 + 0.25 * (1. - phase)), fade);
    }
}

fn paint_heart(painter: &egui::Painter, center: Pos2, size: f32, alpha: f32) {
    let a = (alpha.clamp(0., 1.) * 230.) as u8;
    let fill = Color32::from_rgba_unmultiplied(0xff, 0x76, 0xa8, a);
    let edge = Color32::from_rgba_unmultiplied(0xc9, 0x34, 0x6a, a);
    let pts: Vec<Pos2> = (0..20)
        .map(|k| {
            let u = k as f32 / 20. * TAU;
            let x = 16. * u.sin().powi(3);
            let y = -(13. * u.cos() - 5. * (2. * u).cos() - 2. * (3. * u).cos() - (4. * u).cos());
            center + Vec2::new(x, y) * (size / 18.)
        })
        .collect();
    painter.add(egui::Shape::Path(egui::epaint::PathShape::closed_line(pts, Stroke::new(1.5, edge))));
    let r = size * 0.42;
    painter.circle_filled(center + Vec2::new(-r * 0.72, -r * 0.30), r, fill);
    painter.circle_filled(center + Vec2::new(r * 0.72, -r * 0.30), r, fill);
    painter.add(egui::Shape::convex_polygon(
        vec![
            center + Vec2::new(-r * 1.48, -r * 0.05),
            center + Vec2::new(r * 1.48, -r * 0.05),
            center + Vec2::new(0., size * 0.88),
        ],
        fill,
        Stroke::NONE,
    ));
}

/// Twinkling 4-point anime sparkles for Happy / excitement.
fn paint_sparkles(painter: &egui::Painter, anchor: &HeadAnchor, t: f32, pop: f32) {
    let radius = anchor.radius;
    let spots = [
        (0.84, 0.78, 0.22, 0.0),
        (-0.88, 0.58, 0.17, 1.4),
        (0.55, 1.08, 0.14, 2.7),
    ];
    for (x, y, s, phase) in spots {
        let twinkle = 0.70 + 0.30 * (t * 7.5 + phase).sin();
        let pos = anchor.point(x, y, 0.12);
        paint_four_star(painter, pos, radius * s * pop * twinkle, Color32::from_rgb(0xff, 0xd8, 0x6b));
    }
}

fn paint_four_star(painter: &egui::Painter, center: Pos2, size: f32, color: Color32) {
    let inner = size * 0.24;
    let pts = vec![
        center + Vec2::new(0., -size),
        center + Vec2::new(inner, -inner),
        center + Vec2::new(size, 0.),
        center + Vec2::new(inner, inner),
        center + Vec2::new(0., size),
        center + Vec2::new(-inner, inner),
        center + Vec2::new(-size, 0.),
        center + Vec2::new(-inner, -inner),
    ];
    for tri in [
        vec![pts[0], pts[1], pts[7]],
        vec![pts[2], pts[3], pts[1]],
        vec![pts[4], pts[5], pts[3]],
        vec![pts[6], pts[7], pts[5]],
        vec![pts[1], pts[3], pts[5], pts[7]],
    ] {
        painter.add(egui::Shape::convex_polygon(tri, color, Stroke::NONE));
    }
}

/// Orbiting impact stars above the crown after head tap / hammer bonk.
fn paint_impact_stars(painter: &egui::Painter, anchor: &HeadAnchor, t: f32, age: f32) {
    let radius = anchor.radius;
    let fade = (1. - (age / 0.85)).clamp(0., 1.);
    if fade < 0.05 {
        return;
    }
    let a = (fade * 240.) as u8;
    let color = Color32::from_rgba_unmultiplied(0xff, 0xd2, 0x57, a);
    for k in 0..3 {
        let ang = t * 6.5 + k as f32 * (TAU / 3.);
        let pos = anchor.point(ang.cos() * 0.58, 1.05 - ang.sin() * 0.16, 0.10);
        paint_four_star(painter, pos, radius * 0.15 * fade, color);
    }
}

/// Animated '?' mark for puzzled reaction.
fn paint_question_mark(painter: &egui::Painter, pos: Pos2, size: f32) {
    if size < 8. {
        return;
    }
    let font = egui::FontId::proportional(size);
    let outline = Color32::from_rgba_unmultiplied(0x1e, 0x16, 0x2e, 0xd0);
    for (dx, dy) in [(-1.5, 0.), (1.5, 0.), (0., -1.5), (0., 1.5)] {
        painter.text(pos + Vec2::new(dx, dy), egui::Align2::CENTER_CENTER, "?", font.clone(), outline);
    }
    painter.text(pos, egui::Align2::CENTER_CENTER, "?", font, Color32::from_rgb(0xff, 0xd4, 0x6a));
}
