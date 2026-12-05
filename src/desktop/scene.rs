use crate::{
    Activity, Companion, Effect, HairColor, HairStyle, Outfit, Pose, Reaction, Target, Zone,
};
use eframe::egui::{self, Color32, Pos2, Rect};
use glam::{vec3, Quat, Vec3};
use std::f32::consts::{PI, TAU};
use std::io::Read;
use std::path::Path;

#[derive(Clone, Copy)]
pub(super) struct Face {
    pub(super) vertices: [Vec3; 3],
    pub(super) color: Color32,
    pub(super) target: Option<Target>,
}

#[derive(Default)]
pub struct Model {
    pub(super) blush: f32,
    /// The dye on her hair as a multiplier of its own colour; none for the colour it was drawn in.
    pub(super) hair_dye_from: Option<[f32; 3]>,
    pub(super) hair_dye: Option<[f32; 3]>,
    pub(super) hair_dye_mix: f32,
    pub(super) dancing: bool,
    pub(super) hide_shadow: bool,
    /// Model units per metre, and the pelvis with the height of the floor under it.
    pub(super) metre: f32,
    pub(super) ground: Option<(Vec3, f32)>,
    pub(super) feet: [Option<(Vec3, Vec3, f32)>; 2],
    pub(super) nylon_faces: std::collections::HashMap<usize, super::nylon::Face>,
    pub(super) nylon_masks: std::collections::HashMap<usize, std::sync::Arc<super::nylon::Mask>>,
    pub(super) nylon_pose: std::collections::HashMap<usize, Vec<Vec3>>,
    pub(super) grip_passthrough: std::collections::HashSet<usize>,
    pub(super) head_axes:Option<Quat>,
    pub(super) fragment_faces: Vec<super::surface_gl::Face>,
    pub(super) single_page: Option<egui::TextureId>,
    pub(super) lighting: Vec<Option<super::material::FacePaint>>,
    pub(super) materials: Vec<super::material::MaterialSet>,
    pub(super) draw_faces: Vec<Option<Surface>>,
    pub(super) unique: Vec<Vec3>,
    pub(super) indexed: Vec<[u32; 3]>,
    pub(super) spray_base: Option<Vec3>,
    /// The spray can in her hand and the size of a metre in the view's space.
    pub(super) can: Option<(super::rig::grab::Can, f32)>,
    pub(super) censor: Option<[Vec3; 2]>,
    pub(super) censor_sizes: Option<[[f32; 2]; 2]>,
    pub(super) faces: Vec<Face>,
    pub(super) surfaces: Vec<Option<Surface>>,
    pub(super) anchors: Vec<(Target, Vec3)>,
}
#[derive(Clone, Copy)]
pub(super) struct Surface {
    pub(super) gloss: [u8; 3],
    pub(super) source: usize,
    pub(super) texture: Option<egui::TextureId>,
    pub(super) uv: [Pos2; 3],
}
pub(super) type Projected = (f32, [Pos2; 3], Color32, Option<Target>, Option<Surface>);

fn contains(points: [Pos2; 3], p: Pos2) -> bool {
    let side = |a: Pos2, b: Pos2| (b.x - a.x) * (p.y - a.y) - (b.y - a.y) * (p.x - a.x);
    let [a, b, c] = points;
    let sides = [side(a, b), side(b, c), side(c, a)];
    sides.iter().all(|s| *s >= 0.) || sides.iter().all(|s| *s <= 0.)
}
pub(super) fn hit_test(faces: &[Projected], cursor: Option<Pos2>) -> Option<Option<Target>> {
    let p = cursor?;
    faces.iter().rev().find(|f| contains(f.1, p)).map(|f| f.3)
}

pub(super) fn paint_hammer(painter: &egui::Painter, origin: Pos2, effect: Option<(Effect, f32)>) {
    let swing = match effect {
        Some((Effect::Hammer, t)) => (1. - (t * 5.).min(1.)) * 0.75,
        _ => 0.,
    };
    let rotation = Quat::from_rotation_z(0.72 - swing) * Quat::from_rotation_y(-0.58);
    let mut polygons = Vec::with_capacity(12);
    for (center, half, base) in [
        (vec3(0., 11., 0.), vec3(2.7, 10., 2.6), [173, 117, 77]),
        (vec3(0., 24., 0.), vec3(10., 5., 4.5), [224, 114, 140]),
    ] {
        let points = [
            vec3(-1., -1., -1.), vec3(1., -1., -1.), vec3(1., 1., -1.), vec3(-1., 1., -1.),
            vec3(-1., -1., 1.), vec3(1., -1., 1.), vec3(1., 1., 1.), vec3(-1., 1., 1.),
        ].map(|p| rotation * (center + half * p));
        for ids in [[1, 0, 3, 2], [4, 5, 6, 7], [0, 4, 7, 3], [5, 1, 2, 6], [3, 7, 6, 2], [0, 1, 5, 4]] {
            let face = ids.map(|i| points[i]);
            let normal = (face[1] - face[0]).cross(face[2] - face[0]).normalize_or_zero();
            // An edge-on quad has zero screen area and no finite antialiasing join.
            if normal.z <= 0.0001 {
                continue;
            }
            let lighting = 0.62 + 0.38 * normal.dot(vec3(-0.38, 0.52, 0.77)).max(0.);
            let [r, g, b] = base.map(|v| (v as f32 * lighting) as u8);
            polygons.push((face.iter().map(|p| p.z).sum::<f32>(),
                egui::Shape::convex_polygon(
                    face.iter().rev().map(|p| origin + egui::vec2(p.x + 7., -p.y - 3.)).collect(),
                    Color32::from_rgb(r, g, b), egui::Stroke::NONE,
                )));
        }
    }
    polygons.sort_unstable_by(|a, b| a.0.total_cmp(&b.0));
    painter.extend(polygons.into_iter().map(|(_, shape)| shape));
}

impl Model {
    fn gloss_surface(&self, index: usize) -> Option<Surface> {
        let p = self.lighting.get(index).copied().flatten()?;
        let set = &self.materials[p.part as usize];
        set.masks
            .get(p.triangle as usize)
            .copied()
            .flatten()
            .map(|mut surface| {
                if let Some(blend) = p.blend {
                    let [a, b, c] = surface.uv;
                    surface.uv = blend.map(|w| a + (b - a) * w.y + (c - a) * w.z);
                }
                surface
            })
            .or_else(|| {
                let (source, texture) = set.mask_texture?;
                let uv = self.surfaces.get(index).copied().flatten()?.uv;
                Some(Surface {
                    source,
                    texture,
                    uv,
                    gloss: [0; 3],
                })
            })
    }
    pub(super) fn mannequin_motion(
        s: &Companion,
        reach: Option<(Target, Vec3)>,
        pose: Option<&super::dance::Sample>,
    ) -> Self {
        let Some(pose) = pose else {
            return Self::mannequin(s, reach);
        };
        let neutral = Companion {
            outfit: s.outfit,
            hide_censor_bars: s.hide_censor_bars,
            wardrobe: s.wardrobe.clone(),
            legacy: s.legacy,
            hairstyle: s.hairstyle.clone(),
            color: s.color,
            style: s.style,
            pose: Pose::Front,
            ..Companion::default()
        };
        let mut model = Self::mannequin(&neutral, None);
        struct Bone {
            base: Vec3,
            tip: Vec3,
            world: Vec3,
            rotation: Quat,
        }
        let mut bones: Vec<Bone> = vec![];
        let mut add = |name: &str, parent: Option<usize>, base: Vec3, tip: Vec3| {
            let (anchor, r) = parent.map_or((base + pose.hips * 0.70, Quat::IDENTITY), |i| {
                let p = &bones[i];
                (p.world + p.rotation * (base - p.base), p.rotation)
            });
            bones.push(Bone {
                base,
                tip,
                world: anchor,
                rotation: r * pose.rotations.get(name).copied().unwrap_or(Quat::IDENTITY),
            });
        };
        add("hips", None, vec3(0., -0.18, 0.), vec3(0., -0.02, 0.));
        add("spine", Some(0), vec3(0., -0.02, 0.), vec3(0., 0.14, 0.));
        add("chest", Some(1), vec3(0., 0.14, 0.), vec3(0., 0.31, 0.));
        add(
            "upperChest",
            Some(2),
            vec3(0., 0.31, 0.),
            vec3(0., 0.42, 0.),
        );
        add("neck", Some(3), vec3(0., 0.42, 0.), vec3(0., 0.52, 0.));
        add("head", Some(4), vec3(0., 0.52, 0.), vec3(0., 0.87, 0.));
        for (idx, label, side) in [(6, "left", 1.), (13, "right", -1.)] {
            let shoulder = vec3(side * 0.2, 0.33, 0.);
            let hand = vec3(side * 0.306, -0.115, 0.08);
            let elbow = (shoulder + hand) * 0.5 + vec3(side * 0.036, 0., -0.071);
            let hip = vec3(side * 0.115, -0.18, 0.);
            let knee = hip + vec3(side * 0.02, -0.35, 0.058);
            let foot = hip + vec3(side * 0.03, -0.69, -0.015);
            for (name, parent, a, b) in [
                ("Shoulder", 3, vec3(side * 0.07, 0.33, 0.), shoulder),
                ("UpperArm", idx, shoulder, elbow),
                ("LowerArm", idx + 1, elbow, hand),
                ("Hand", idx + 2, hand, hand - Vec3::Y * 0.06),
                ("UpperLeg", 0, hip, knee),
                ("LowerLeg", idx + 4, knee, foot),
                ("Foot", idx + 5, foot, foot + Vec3::Z * 0.10),
            ] {
                add(&format!("{label}{name}"), Some(parent), a, b);
            }
        }
        let warp = |p: Vec3, target: Option<Target>| {
            let mapped = match target {
                Some(Target::Head) => Some(5),
                Some(Target::LeftHand) => Some(9),
                Some(Target::RightHand) => Some(16),
                Some(Target::LeftFoot) => Some(12),
                Some(Target::RightFoot) => Some(19),
                _ => None,
            };
            let apply = |i: usize| {
                let b = &bones[i];
                b.world + b.rotation * (p - b.base)
            };
            if let Some(i) = mapped {
                return apply(i);
            }
            if matches!(target, Some(Target::Hem(_) | Target::Backside)) {
                return apply(0);
            }
            let mut near = [(f32::INFINITY, 0usize); 2];
            for (i, b) in bones.iter().enumerate() {
                let d = b.tip - b.base;
                let u = ((p - b.base).dot(d) / d.length_squared().max(1e-8)).clamp(0., 1.);
                let dist = (p - (b.base + d * u)).length_squared();
                if dist < near[0].0 {
                    near = [(dist, i), near[0]];
                } else if dist < near[1].0 {
                    near[1] = (dist, i);
                }
            }
            let [(a, i), (b, j)] = near;
            let w = (a + 0.0001) / (a + b + 0.0002);
            apply(i).lerp(apply(j), w)
        };
        let blink = pose.expressions.get("blink").copied().unwrap_or(0.);
        for f in &mut model.faces {
            for p in &mut f.vertices {
                if f.target == Some(Target::Head)
                    && f.color == Color32::from_rgb(55, 62, 73)
                    && p.z > 0.12
                {
                    p.y = 0.689 + (p.y - 0.689) * (1. - 0.9 * blink) + pose.look.y * 0.018;
                    p.x += pose.look.x * 0.018;
                }
                *p = warp(*p, f.target);
            }
        }
        for (t, p) in &mut model.anchors {
            *p = warp(*p, Some(*t));
        }
        if let Some([chest, hips]) = &mut model.censor {
            *chest = warp(*chest, None);
            *hips = warp(*hips, Some(Target::Backside));
        }
        model
    }
    /// A solid of revolution about the Y axis of `rot`: `profile` gives a radius and a height
    /// from the top down.
    fn lathe(&mut self, center: Vec3, rot: Quat, profile: &[(f32, f32)], color: Color32) {
        let point = |row: usize, col: usize| {
            let (radius, height) = profile[row];
            let b = col as f32 * TAU / 14.0;
            center + rot * vec3(radius * b.cos(), height, radius * b.sin())
        };
        for row in 0..profile.len() - 1 {
            for col in 0..14 {
                let [a, b, c, d] = [point(row, col), point(row, col + 1), point(row + 1, col), point(row + 1, col + 1)];
                if profile[row].0 > 0. {
                    self.faces.push(Face { vertices: [a, b, c], color, target: None });
                }
                if profile[row + 1].0 > 0. {
                    self.faces.push(Face { vertices: [b, d, c], color, target: None });
                }
            }
        }
    }
    fn cylinder(&mut self, center: Vec3, rot: Quat, radius: f32, half: f32, color: Color32) {
        self.lathe(center, rot, &[(0., half), (radius, half), (radius, -half), (0., -half)], color);
    }
    fn block(&mut self, center: Vec3, rot: Quat, size: Vec3, color: Color32) {
        let half = size * 0.5;
        for (n, u, v) in [
            (Vec3::X, Vec3::Y, Vec3::Z), (Vec3::NEG_X, Vec3::Z, Vec3::Y),
            (Vec3::Y, Vec3::Z, Vec3::X), (Vec3::NEG_Y, Vec3::X, Vec3::Z),
            (Vec3::Z, Vec3::X, Vec3::Y), (Vec3::NEG_Z, Vec3::Y, Vec3::X),
        ] {
            let corner = |a: f32, b: f32| center + rot * (half * (n + u * a + v * b));
            let [p0, p1, p2, p3] = [corner(-1., -1.), corner(1., -1.), corner(1., 1.), corner(-1., 1.)];
            self.faces.push(Face { vertices: [p0, p1, p2], color, target: None });
            self.faces.push(Face { vertices: [p0, p2, p3], color, target: None });
        }
    }
    /// The spray can as her hand holds it: a silver body in a sleeve of the dye, a domed top,
    /// a button, and the mist while it is pressed.
    fn draw_can(&mut self, s: &Companion) {
        let Some((can, metre)) = self.can.clone() else { return };
        use super::rig::grab::CAN;
        let dye = match s.color {
            crate::HairColor::Default => [0.92, 0.94, 0.98],
            crate::HairColor::Blond => [1., 0.80, 0.48],
            crate::HairColor::DarkGreen => [0.055, 0.32, 0.15],
            crate::HairColor::AcidGreen => [0.46, 1.32, 0.035],
            crate::HairColor::Purple => [0.54, 0.16, 1.05],
            crate::HairColor::Pink => [1.2, 0.32, 0.66],
        }
        .map(|c: f32| (c.clamp(0., 1.) * 255.) as u8);
        let dye = Color32::from_rgb(dye[0], dye[1], dye[2]);
        let silver = Color32::from_rgb(189, 199, 214);
        let dark = Color32::from_rgb(38, 33, 59);
        let at = |local: Vec3| can.position + can.rotation * (local * metre);
        self.cylinder(at(Vec3::ZERO), can.rotation, 0.027 * metre, 0.056 * metre, silver);
        self.cylinder(at(Vec3::ZERO), can.rotation, CAN.0 * metre, 0.046 * metre, dye);
        self.ball(at(Vec3::Y * 0.054), vec3(0.0255, 0.012, 0.0255) * metre, can.rotation, silver, None);
        self.block(at(vec3(0., CAN.1 - 0.004 * can.press, 0.004)), can.rotation, vec3(0.018, CAN.2, 0.026) * metre, dark);
        for (i, drop) in can.drops.iter().enumerate() {
            self.ball(*drop, Vec3::splat((0.004 + 0.001 * (i % 3) as f32) * 0.5 * metre), Quat::IDENTITY, dye, None);
        }
    }
    pub(super) fn animate_props(&mut self, s: &Companion) {
        if self.can.is_some() {
            self.draw_can(s);
        } else if let Some((Effect::Spray, p)) = s.effect() {
            if let Some(hand) = self.spray_base.or_else(|| self.anchor(Target::LeftHand)) {
                let silver = Color32::from_rgb(172, 185, 198);
                let sweep = ((p - 0.33) / 0.38).clamp(0., 1.);
                let crown = self.anchor(Target::Head).unwrap_or(hand + Vec3::X * 0.18)
                    + vec3(0., 0.13, 0.045 + 0.09 * sweep);
                let inward = (crown - hand).normalize_or_zero();
                let axis = (Vec3::Y - inward * 0.36).normalize();
                let shoulder = hand + axis * 0.10;
                let press = ((p - 0.29) * 25.).clamp(0., 1.) * ((0.74 - p) * 22.).clamp(0., 1.);
                let valve = shoulder + axis * (0.011 - 0.005 * press);
                let nozzle = valve + inward * 0.019;
                self.limb(hand, shoulder, 0.028, silver, None);
                self.ball(
                    valve,
                    vec3(0.018, 0.014, 0.018),
                    Quat::IDENTITY,
                    Color32::WHITE,
                    None,
                );
                let aim = (crown - nozzle).normalize_or_zero();
                self.limb(valve, nozzle, 0.006, Color32::from_rgb(62, 71, 85), None);
                let right = aim.cross(Vec3::Y).try_normalize().unwrap_or(Vec3::X);
                let up = right.cross(aim);
                let drift = Vec3::NEG_Y * 0.36;
                let dye = super::wardrobe::hair_tint(s.color, 255).to_array();
                for i in 0..76 {
                    let birth = 0.34 + i as f32 / 220.;
                    let age = (p - birth) * 1.4;
                    let life = 0.15 + (i % 7) as f32 * 0.009;
                    if !(0.0..life).contains(&age) {
                        continue;
                    }
                    let angle = i as f32 * 2.399_963;
                    let spread = 0.035 + (i % 11) as f32 * 0.013;
                    let velocity = (crown - nozzle) / life + (right * angle.cos() + up * angle.sin()) * spread;
                    let point = nozzle + velocity * age + drift * age * age;
                    let progress = age / life;
                    let fade = (age / 0.018).min(1.) * (1. - progress).sqrt();
                    let radius = (0.0035 + (i % 3) as f32 * 0.0013) * (1. + progress * 1.1);
                    let color = Color32::from_rgba_unmultiplied(dye[0], dye[1], dye[2], (210. * fade) as u8);
                    let [a,b,c,d] = [right, up, -right, -up].map(|offset| point + offset * radius);
                    let top = point + aim * (2.8 * radius);
                    let tail = point - aim * (0.6 * radius);
                    for [u,v] in [[a,b],[b,c],[c,d],[d,a]] {
                        self.faces.push(Face { vertices: [u, v, top], color, target: None });
                        self.faces.push(Face { vertices: [v, u, tail], color, target: None });
                    }
                }
            }
        }
        let rotation = match s.effect() {
            Some((Effect::Change, p)) => Quat::from_rotation_y(p * TAU),
            _ => return,
        };
        for f in &mut self.faces {
            for p in &mut f.vertices {
                *p = rotation * *p;
            }
        }
        for (_, p) in &mut self.anchors {
            *p = rotation * *p;
        }
        for p in &mut self.unique {
            *p = rotation * *p;
        }
        if let Some(anchors) = &mut self.censor {
            for p in anchors {
                *p = rotation * *p;
            }
        }
    }
    pub(super) fn anchor(&self, target: Target) -> Option<Vec3> {
        self.anchors
            .iter()
            .find(|(t, _)| *t == target)
            .map(|(_, p)| *p)
    }
    fn stocking(
        &mut self,
        s: &Companion,
        side: f32,
        knee: Vec3,
        ankle: Vec3,
        color: Color32,
        reach: Option<(Target, Vec3)>,
    ) {
        const ROWS: u8 = 8;
        const COLS: u8 = 16;
        let axis = (ankle - knee).normalize();
        let front = (Vec3::Z - axis * axis.z).normalize_or_zero();
        let right = front.cross(axis).normalize_or_zero();
        let patch = |row, col| Target::Stocking {
            left: side > 0.,
            row,
            col,
        };
        let point = |row: u8, col: u8| {
            let t = row as f32 / ROWS as f32;
            let a = col as f32 * TAU / COLS as f32;
            let radius = 0.026 + 0.047 * (t * PI).sin().max(0.);
            knee.lerp(ankle, t) + (right * a.cos() + front * a.sin()) * radius
        };
        let center = |row: u8, col: u8| (point(row, col) + point(row + 1, col + 1)) * 0.5;
        let pull = reach.and_then(|(part, pos)| match part {
            Target::Stocking { left, row, col }
                if left == (side > 0.) && row < ROWS && col < COLS =>
            {
                Some((row, col, (pos - center(row, col)).clamp_length_max(0.094)))
            }
            _ => None,
        });
        let vertex = |row: u8, col: u8| {
            let mut p = point(row, col);
            let c = col % COLS;
            for rr in [row.checked_sub(1), Some(row).filter(|v| *v < ROWS)]
                .into_iter()
                .flatten()
            {
                for cc in [c, (c + COLS - 1) % COLS] {
                    if s.torn(patch(rr, cc)) {
                        let radial = p - center(rr, cc);
                        let variant = (u16::from(rr) * 17
                            + u16::from(cc) * 13
                            + u16::from(row) * 7
                            + u16::from(c))
                            % 7;
                        p += radial * (0.12 + variant as f32 * 0.045);
                    }
                }
            }
            if let Some((r, c, delta)) = pull {
                let dy = (row as f32 - r as f32 - 0.5).abs();
                let wrap = (col as f32 - c as f32 - 0.5).abs();
                let dx = wrap.min(COLS as f32 - wrap);
                let w = (1. - (dx * dx + dy * dy).sqrt() / 2.3).clamp(0., 1.);
                let base = p;
                p += delta * w;
                // Keep the inside of a resting shin on its own side of the leg gap.
                if base.x * side > 0.028 && p.x * side < 0.028 {
                    p.x = side * 0.028;
                }
            }
            p
        };
        for row in 0..ROWS {
            for col in 0..COLS {
                let target = patch(row, col);
                self.anchors.push((target, center(row, col)));
                if s.torn(target) {
                    continue;
                }
                let a = vertex(row, col);
                let b = vertex(row, col + 1);
                let c = vertex(row + 1, col);
                let d = vertex(row + 1, col + 1);
                for vertices in [[a, b, c], [b, d, c]] {
                    self.faces.push(Face {
                        vertices,
                        color,
                        target: Some(target),
                    });
                }
            }
        }
    }
    /// Static OBJ geometry only. Reject oversized or invalid resources before replacing the active mesh.
    pub fn open(path: &Path) -> Result<Self, String> {
        let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
        let mut text = String::new();
        let limit = 8 * 1024 * 1024;
        file.take(limit + 1)
            .read_to_string(&mut text)
            .map_err(|e| e.to_string())?;
        if text.len() > limit as usize {
            return Err("OBJ превышает 8 МиБ".into());
        }
        Self::parse(&text)
    }

    fn parse(text: &str) -> Result<Self, String> {
        let faces = crate::avatar::obj_faces(text)?
            .into_iter()
            .map(|p| Face {
                vertices: p.map(Vec3::from_array),
                color: Color32::from_rgb(186, 198, 205),
                target: None,
            })
            .collect();
        Ok(Self {
            faces,
            ..Self::default()
        })
    }

    fn ball(
        &mut self,
        center: Vec3,
        size: Vec3,
        rot: Quat,
        color: Color32,
        target: Option<Target>,
    ) {
        let point = |row, col| {
            let a = row as f32 * PI / 8.0;
            let b = col as f32 * TAU / 14.0;
            center + rot * (size * vec3(a.sin() * b.cos(), a.cos(), a.sin() * b.sin()))
        };
        for row in 0..8 {
            for col in 0..14 {
                let a = point(row, col);
                let b = point(row, col + 1);
                let c = point(row + 1, col);
                let d = point(row + 1, col + 1);
                if row > 0 {
                    self.faces.push(Face {
                        vertices: [a, b, c],
                        color,
                        target,
                    });
                }
                if row < 7 {
                    self.faces.push(Face {
                        vertices: [b, d, c],
                        color,
                        target,
                    });
                }
            }
        }
    }

    fn limb(&mut self, a: Vec3, b: Vec3, radius: f32, color: Color32, target: Option<Target>) {
        let axis = b - a;
        let rot = Quat::from_rotation_arc(Vec3::Y, axis.normalize());
        self.ball(
            (a + b) * 0.5,
            vec3(radius, axis.length() * 0.5 + radius * 0.45, radius),
            rot,
            color,
            target,
        );
    }

    pub fn mannequin(s: &Companion, reach: Option<(Target, Vec3)>) -> Self {
        Self::speaking(s, reach, Default::default())
    }
    pub(super) fn speaking(
        s: &Companion,
        reach: Option<(Target, Vec3)>,
        speech: super::SpeechPose,
    ) -> Self {
        let mut m = Self::default();
        let skin = Color32::from_rgb(223, 180, 148);
        let graphite = Color32::from_rgb(55, 62, 73);
        let hair = match s.visible_hair_color() {
            HairColor::Default | HairColor::Blond => Color32::from_rgb(239, 205, 135),
            HairColor::DarkGreen => Color32::from_rgb(35, 83, 64),
            HairColor::AcidGreen => Color32::from_rgb(143, 225, 65),
            HairColor::Purple => Color32::from_rgb(157, 109, 198),
            HairColor::Pink => Color32::from_rgb(232, 143, 178),
        };
        let cloth = match s.outfit {
            Outfit::Gothic => Color32::from_rgb(88, 79, 123),
            Outfit::Lace => Color32::from_rgb(48, 51, 59),
            Outfit::Top => Color32::from_rgb(227, 226, 213),
            Outfit::Kimono => Color32::from_rgb(134, 65, 86),
            Outfit::Bare | Outfit::Custom(_) => Color32::from_rgb(135, 153, 157),
        };
        let rot = Quat::IDENTITY;
        let dance = if s.activity() == Activity::Dance {
            (s.now() as f32 * 0.004).sin()
        } else {
            0.0
        };
        let balance = reach.map_or(0., |(part, p)| match part {
            Target::LeftFoot | Target::RightFoot => {
                let sign = if part == Target::LeftFoot { 1. } else { -1. };
                -sign
                    * ((p.y + 0.87).max(0.) + (p.x - sign * 0.145).abs() * 0.4).clamp(0., 0.65)
                    * 0.23
            }
            _ => 0.,
        });
        let sway = dance * 0.09 + balance;
        let pivot = vec3(sway, -0.18, 0.);
        let blend = s.back_stance();
        let recoil = s.back_recoil();
        let body = super::stance::Body::mannequin(pivot);
        let shift = body.shift(blend, recoil);
        let upper_rot = body.pitch(0.106 * blend + 0.027 * recoil);
        let pelvis_rot = body.pitch(0.061 * blend + 0.027 * recoil);
        let transform = |p: Vec3, q: Quat| {
            if blend == 0. {
                p
            } else {
                pivot + shift + q * (p - pivot)
            }
        };
        let upper = |p| transform(p, upper_rot);
        let pelvis = |p| transform(p, pelvis_rot);
        m.ball(
            vec3(sway, 0.16, 0.0),
            vec3(0.23, 0.33, 0.15),
            rot,
            cloth,
            Some(Target::Torso),
        );
        for face in &mut m.faces {
            let [a, b, c] = face.vertices;
            let middle = (a + b + c) / 3.;
            if middle.z > 0.055 && (0.16..0.38).contains(&middle.y) {
                face.target = Some(Target::Breast { left: middle.x > sway });
            }
        }
        m.ball(
            vec3(sway, 0.47, 0.0),
            vec3(0.075, 0.14, 0.075),
            rot,
            skin,
            None,
        );
        m.ball(
            vec3(sway, 0.68, 0.0),
            vec3(0.198, 0.237, 0.172),
            rot,
            skin,
            Some(Target::Head),
        );
        m.ball(
            vec3(sway, 0.79, -0.027),
            vec3(0.211, 0.181, 0.18),
            rot,
            hair,
            Some(Target::Head),
        );
        let eye_height = (if matches!(
            s.reaction(),
            Reaction::Happy
        ) || matches!(s.activity(), Activity::Lift(_))
        {
            0.008
        } else {
            0.020 - 0.012 * (s.affection * 2.5).max(s.head_impact.angle * 5.).clamp(0., 1.)
        }) * (1. - 0.53 * recoil);
        for side in [-1.0, 1.0] {
            let glance = if matches!(s.reaction(), Reaction::LookAtHand | Reaction::LookAtFoot) {
                reach.map_or(Vec3::ZERO, |(_, p)| {
                    (p - vec3(sway, 0.69, 0.)).normalize_or_zero() * 0.023
                })
            } else {
                vec3(0.008, -0.009, 0.) * recoil
            };
            m.ball(
                vec3(sway + side * 0.071 + glance.x, 0.689 + glance.y, 0.158),
                vec3(0.020, eye_height, 0.012),
                rot,
                graphite,
                Some(Target::Head),
            );
            let blush = s.affection.max(recoil);
            if blush > 0. {
                m.ball(
                    vec3(sway + side * 0.115, 0.632, 0.131),
                    vec3(0.034, 0.015, 0.008) * blush,
                    rot,
                    Color32::from_rgb(207, 121, 122),
                    Some(Target::Head),
                );
            }
            if matches!(
                s.reaction(),
                Reaction::HammerComplaint | Reaction::Irritated
            ) || matches!(s.activity(), Activity::Lift(_))
            {
                m.limb(
                    vec3(sway + side * 0.042, 0.715, 0.157),
                    vec3(sway + side * 0.11, 0.736, 0.147),
                    0.007,
                    graphite,
                    Some(Target::Head),
                );
            }
        }
        let mouth = match s.reaction() {
            Reaction::Puzzled | Reaction::BrokeFree => 0.017,
            _ => 0.006,
        };
        m.ball(
            vec3(sway, 0.604, 0.161),
            vec3(
                0.033 + 0.014 * speech.vowels[1] - 0.012 * (speech.vowels[2] + speech.vowels[4]),
                mouth + speech.opening() * 0.031,
                0.009,
            ),
            rot,
            Color32::from_rgb(147, 87, 84),
            Some(Target::Head),
        );
        match s.style {
            HairStyle::TwinTails => {
                for sign in [-1.0, 1.0] {
                    m.ball(
                        vec3(sway + sign * 0.216, 0.66, -0.08),
                        vec3(0.072, 0.21, 0.08),
                        Quat::from_rotation_z(sign * 0.23),
                        hair,
                        Some(Target::Head),
                    );
                }
            }
            HairStyle::Ponytail => m.ball(
                vec3(sway, 0.72, -0.205),
                vec3(0.11, 0.24, 0.105),
                rot,
                hair,
                Some(Target::Head),
            ),
            HairStyle::Bun => m.ball(
                vec3(sway, 0.93, -0.072),
                vec3(0.104, 0.10, 0.10),
                rot,
                hair,
                Some(Target::Head),
            ),
        }
        if blend > 0. {
            for face in &mut m.faces {
                face.vertices = face.vertices.map(upper);
            }
        }
        for side in [-1.0, 1.0] {
            let target = if side < 0.0 {
                Target::RightHand
            } else {
                Target::LeftHand
            };
            let shoulder = vec3(sway + side * 0.2, 0.33, 0.0);
            let mut hand = vec3(
                sway + side * (0.306 + dance * side * 0.14 + balance.abs() * 1.7),
                -0.115 + dance.abs() * 0.18 + balance.abs() * 0.8,
                0.08,
            );
            hand += vec3(side * 0.10, 0.11, 0.12) * s.torso_hold;
            if let Activity::Lift(zone) = s.activity() {
                let active = match zone {
                    Zone::Center => true,
                    Zone::Left => side < 0.0,
                    Zone::Right => side > 0.0,
                };
                if active {
                    hand = hand.lerp(vec3(sway + side * 0.145, -0.04, 0.186), s.lift_amount());
                }
            }
            let rest_hand = vec3(sway + side * 0.306, -0.115, 0.08);
            hand = hand.lerp(vec3(sway + side * 0.13, 0.57, 0.15), s.pet_joy());
            if side > 0. {
                match s.effect() {
                    Some((Effect::Spray, p)) => {
                        let amount = (p * 5.).min(1.).min((1. - p) * 5.);
                        hand = hand.lerp(vec3(sway + 0.25, 0.61, 0.12), amount);
                    }
                    Some((Effect::Knock, p)) => {
                        let amount = (p * 5.).min(1.).min((1. - p) * 5.);
                        hand = hand.lerp(
                            vec3(sway + 0.14, 0.32, 0.30 + 0.10 * (p * TAU * 3.).sin()),
                            amount,
                        );
                    }
                    _ => {}
                }
            }
            let rest_mid = (shoulder + rest_hand) * 0.5 + vec3(side * 0.036, 0., -0.071);
            let (shoulder, rest_mid, rest_hand, hand) = (
                upper(shoulder),
                upper(rest_mid),
                upper(rest_hand),
                upper(hand),
            );
            let goal = reach
                .filter(|(part, _)| *part == target)
                .map_or(hand, |(_, p)| p);
            let (elbow, hand) = super::ik::solve(shoulder, rest_mid, rest_hand, goal, -Vec3::Z);
            m.anchors.push((target, hand));
            m.limb(shoulder, elbow, 0.067, cloth, None);
            m.limb(elbow, hand, 0.049, skin, None);
            m.ball(hand, vec3(0.055, 0.060, 0.045), rot, skin, Some(target));
            let foot = if side > 0. {
                Target::LeftFoot
            } else {
                Target::RightFoot
            };
            let hip = shift
                + vec3(
                    side * 0.115 + balance * 0.64,
                    -0.18 - balance.abs() * 0.22,
                    0.0,
                );
            let rest_ankle = hip + vec3(side * 0.03, -0.69, -0.015);
            let rest_knee = hip + vec3(side * 0.02, -0.35, 0.058);
            let (rise, stride) = s.step_offset(side);
            let goal = reach.filter(|(part, _)| *part == foot).map_or(
                vec3(side * 0.145 + 0.10 * s.torso_lean, -0.87 + rise + 0.065 * s.torso_hold, -0.015 + stride - 0.105 * s.torso_hold),
                |(_, p)| p,
            );
            let (knee, ankle) = super::ik::solve(hip, rest_knee, rest_ankle, goal, Vec3::Z);
            m.anchors.push((foot, ankle));
            m.limb(
                hip,
                knee,
                0.088,
                if s.has_stockings() { graphite } else { skin },
                None,
            );
            m.limb(
                knee,
                ankle,
                if s.has_stockings() { 0.053 } else { 0.067 },
                skin,
                None,
            );
            m.ball(
                ankle + vec3(0.0, -0.052, 0.06),
                vec3(0.084, 0.066, 0.13),
                rot,
                cloth,
                Some(foot),
            );
            if s.has_stockings() {
                m.stocking(s, side, knee, ankle, graphite, reach);
            }
        }
        let lower_start = m.faces.len();
        m.ball(
            pelvis(vec3(sway, -0.16, 0.0)),
            vec3(0.222, 0.19, 0.146),
            pelvis_rot,
            cloth,
            None,
        );
        if s.has_hem() || s.outfit == Outfit::Kimono {
            let hem = if s.outfit == Outfit::Kimono {
                -0.66
            } else {
                -0.40
            };
            let ring = |i: usize, t: f32| {
                let angle = i as f32 * TAU / 24.0;
                let x = angle.cos();
                let z = angle.sin();
                let lifted = match s.activity() {
                    Activity::Lift(Zone::Left) => (-x).max(0.0),
                    Activity::Lift(Zone::Right) => x.max(0.0),
                    Activity::Lift(Zone::Center) => z.max(0.0),
                    _ => 0.0,
                };
                let mut p = pelvis(vec3(
                    sway + x * (0.202 + 0.094 * t),
                    -0.097 + (hem + 0.097) * t + 0.22 * lifted * t * t * s.lift_amount(),
                    z * (0.158 + 0.062 * t),
                ));
                if let Some((Target::Hem(k), goal)) = reach {
                    let angle = (k as f32 + 0.5) * TAU / 24.;
                    let base = pelvis(vec3(sway + 0.296 * angle.cos(), hem, 0.22 * angle.sin()));
                    let d = (goal - base).clamp(vec3(-0.08, 0., -0.06), vec3(0.08, 0.26, 0.14));
                    let w = (x * angle.cos() + z * angle.sin()).max(0.).powi(4) * t * t;
                    p += d * w;
                }
                p
            };
            for i in 0..24 {
                let target = Target::Hem(i as u8);
                if s.permits_target(target) {
                    m.anchors
                        .push((target, (ring(i, 1.) + ring(i + 1, 1.)) * 0.5));
                }
                for row in 0..5 {
                    let (a, b, c, d) = (
                        ring(i, row as f32 / 5.),
                        ring(i + 1, row as f32 / 5.),
                        ring(i, (row + 1) as f32 / 5.),
                        ring(i + 1, (row + 1) as f32 / 5.),
                    );
                    for vertices in [[a, b, c], [b, d, c]] {
                        m.faces.push(Face {
                            vertices,
                            color: cloth,
                            target: if s.permits_target(target) && row == 4 {
                                Some(target)
                            } else {
                                None
                            },
                        });
                    }
                }
            }
        }
        if s.pose == Pose::Back && s.turn_fraction() > 0.55 && s.activity() != Activity::Dance {
            let seat = super::stance::Body::mannequin(pivot + shift);
            for f in &mut m.faces[lower_start..] {
                let [a, b, c] = f.vertices;
                if f.target.is_none() && seat.seat((a + b + c) / 3.) {
                    f.target = Some(Target::Backside);
                }
            }
        }
        if s.censor() {
            m.censor = Some([upper(vec3(sway, 0.22, 0.)), pelvis(vec3(sway, -0.19, 0.))]);
        }
        if speech != super::SpeechPose::default() || s.head_impact.angle != 0. || s.head_impact.roll != 0. || s.torso_hold > 0. {
            let pivot = upper(vec3(sway, 0.48, 0.));
            let r = Quat::from_rotation_x(speech.nod + s.head_impact.angle - 0.08 * s.torso_hold)
                * Quat::from_rotation_z(speech.sway + s.head_impact.roll + 0.10 * s.torso_lean);
            for f in m
                .faces
                .iter_mut()
                .filter(|f| f.target == Some(Target::Head))
            {
                for p in &mut f.vertices {
                    *p = pivot + r * (*p - pivot);
                }
            }
        }
        m.animate_props(s);
        m
    }
}

#[derive(Clone, Copy, PartialEq)]
pub struct View {
    pub center: Pos2,
    pub scale: f32,
    yaw: f32,
    pitch: f32,
}

impl View {
    fn shadow_rows(&self, model: &Model) -> Vec<(Rect, u8)> {
        const W: usize = 224;
        const H: usize = 176;
        const CELL: f32 = 0.016;
        let mut mask = vec![0u8; W * H];
        let yaw = Quat::from_rotation_y(self.yaw);
        let pitch = Quat::from_rotation_x(0.14);
        let ray = vec3(0.38, -0.66, -1.);
        let floor = -1.0;
        let wall = -0.48;
        let times = |p: Vec3| ((floor - p.y) / ray.y, (wall - p.z) / ray.z);
        let edge =
            |a: Pos2, b: Pos2, c: Pos2| (b.x - a.x) * (c.y - a.y) - (b.y - a.y) * (c.x - a.x);
        let project = |p: Vec3, ground: bool| {
            let (f, w) = times(p);
            let q = pitch * (p + ray * if ground { f.max(0.) } else { w.max(0.) });
            egui::pos2(q.x / CELL + W as f32 * 0.5, H as f32 * 0.5 - q.y / CELL)
        };
        let prepare = |v: Vec3| {
            let p = yaw * v;
            let (f, w) = times(p);
            let signed = f - w;
            (p, signed, project(p, signed <= 0.))
        };
        let projected: Vec<_> = model.unique.iter().copied().map(prepare).collect();
        for (i, face) in model.faces.iter().enumerate() {
            let data = match model.indexed.get(i) {
                Some(ids) if ids[0] != u32::MAX => ids.map(|j| projected[j as usize]),
                _ => face.vertices.map(prepare),
            };
            let tri = data.map(|d| d.0);
            let signed = data.map(|d| d.1);
            let ground_only = signed.iter().all(|s| *s <= 0.);
            let wall_only = signed.iter().all(|s| *s > 0.);
            for ground in [true, false] {
                if ground && wall_only || !ground && ground_only {
                    continue;
                }
                let mut polygon = [Pos2::ZERO; 4];
                let mut n = 0;
                if ground_only || wall_only {
                    polygon[..3].copy_from_slice(&data.map(|d| d.2));
                    n = 3;
                } else {
                    for i in 0..3 {
                        let j = (i + 1) % 3;
                        let inside = |v: f32| if ground { v <= 0. } else { v > 0. };
                        if inside(signed[i]) {
                            polygon[n] = data[i].2;
                            n += 1;
                        }
                        if inside(signed[i]) != inside(signed[j]) {
                            let t = signed[i] / (signed[i] - signed[j]);
                            polygon[n] = project(tri[i].lerp(tri[j], t), ground);
                            n += 1;
                        }
                    }
                }
                if n < 3 {
                    continue;
                }
                for i in 1..n - 1 {
                    let (a, b, c) = (polygon[0], polygon[i], polygon[i + 1]);
                    let area = edge(a, b, c);
                    if area.abs() < 0.0001 {
                        continue;
                    }
                    let lo = a.min(b).min(c);
                    let hi = a.max(b).max(c);
                    let x0 = (lo.x - 0.5).ceil() as usize;
                    let x1 = (((hi.x - 0.5).floor() + 1.) as usize).min(W);
                    if x0 >= x1 {
                        continue;
                    }
                    for y in (lo.y - 0.5).ceil() as usize
                        ..((((hi.y - 0.5).floor() + 1.) as usize).min(H))
                    {
                        for x in x0..x1 {
                            let p = egui::pos2(x as f32 + 0.5, y as f32 + 0.5);
                            if mask[y * W + x] != if ground { 65 } else { 48 }
                                && [edge(a, b, p), edge(b, c, p), edge(c, a, p)]
                                    .iter()
                                    .all(|v| v * area >= 0.)
                            {
                                mask[y * W + x] = if ground { 65 } else { 48 };
                            }
                        }
                    }
                }
            }
        }
        let screen = |x, y| {
            self.center
                + egui::vec2(x as f32 - W as f32 * 0.5, y as f32 - H as f32 * 0.5)
                    * (CELL * self.scale)
        };
        let mut spans = vec![];
        for y in 1..H - 1 {
            let mut start = 0;
            let mut previous = 0;
            for x in 1..W {
                let a = if x + 1 == W {
                    0
                } else {
                    let n = y * W + x;
                    (u16::from(mask[n]) * 4
                        + [mask[n - 1], mask[n + 1], mask[n - W], mask[n + W]]
                            .into_iter()
                            .map(u16::from)
                            .sum::<u16>()) as u16
                        / 8
                };
                if a != previous {
                    if previous > 0 {
                        spans.push((
                            Rect::from_min_max(screen(start, y), screen(x, y + 1)),
                            previous as u8,
                        ));
                    }
                    start = x;
                    previous = a;
                }
            }
        }
        spans
    }
    pub(super) fn shadow_mesh(&self, model: &Model) -> egui::Mesh {
        let mut mesh = egui::Mesh::default();
        for (rect, alpha) in self.shadow_rows(model) {
            mesh.add_colored_rect(rect, Color32::from_black_alpha(alpha));
        }
        mesh
    }
    pub fn new(rect: Rect, zoom: f32, pose: Pose) -> Self {
        Self {
            center: rect.center(),
            scale: (rect.height() * 0.42).min(rect.width() * 0.94) * zoom,
            yaw: if pose == Pose::Back { PI + 0.08 } else { 0.08 },
            pitch: 0.14,
        }
    }

    pub(super) fn for_state(rect: Rect, zoom: f32, state: &Companion) -> Self {
        Self {
            yaw: 0.08 + PI * state.turn_fraction(),
            ..Self::new(rect, zoom, state.pose)
        }
    }
    pub(super) fn pitch(&self) -> f32 {
        self.pitch
    }
    pub(super) fn set_pitch(&mut self, pitch: f32) {
        self.pitch = pitch;
    }
    pub(super) fn add_yaw(&mut self, delta: f32) {
        self.yaw += delta;
    }
    pub(super) fn rot(&self) -> Quat {
        Quat::from_rotation_x(self.pitch) * Quat::from_rotation_y(self.yaw)
    }
    pub fn world(&self, p: Pos2) -> Vec3 {
        self.rot().inverse()
            * vec3(
                (p.x - self.center.x) / self.scale,
                (self.center.y - p.y) / self.scale,
                0.085,
            )
    }

    pub(super) fn project(&self, model: &Model) -> Vec<Projected> {
        self.project_lit(model, true)
    }
    /// The faces on screen. Unlit, they keep their own colour: enough for a surface that is
    /// shaded on the GPU, and for picking.
    pub(super) fn project_lit(&self, model: &Model, lit: bool) -> Vec<Projected> {
        self.project_inner(model, lit, true)
    }
    /// Unlit projection without full-array depth sorting for the hardware depth-buffered GL path
    /// (transparent faces are depth-sorted separately in `surface_gl::Geometry::new`).
    pub(super) fn project_gl(&self, model: &Model) -> Vec<Projected> {
        self.project_inner(model, false, false)
    }
    fn project_inner(&self, model: &Model, lit: bool, sort_by_depth: bool) -> Vec<Projected> {
        let mut faces = Vec::with_capacity(model.faces.len());
        let rotation = self.rot();
        let light = vec3(-0.4, 0.7, 0.8).normalize();
        let half = (light + Vec3::Z).normalize();
        let rotated: Vec<_> = model.unique.iter().map(|&p| rotation * p).collect();
        for (i, f) in model.faces.iter().enumerate() {
            let [a, b, c] = match model.indexed.get(i) {
                Some(ids) if ids[0] != u32::MAX => ids.map(|j| rotated[j as usize]),
                _ => f.vertices.map(|p| rotation * p),
            };
            let geom = (b - a).cross(c - a);
            let mat = if lit { model.lighting.get(i).copied().flatten() } else { None };
            let n = if let Some(mat) = mat.filter(|m| m.normal != Vec3::ZERO) {
                if geom.z == 0. || geom.z * geom.z < 1e-8 * geom.length_squared() {
                    continue;
                }
                rotation * mat.normal
            } else if !lit && model.fragment_faces.get(i).is_some() {
                Vec3::ZERO
            } else {
                let n = geom.normalize_or_zero();
                if n.z.abs() < 0.0001 && model.fragment_faces.get(i).is_none() {
                    continue;
                }
                n
            };
            let n = if lit && geom.z < 0. { -n } else { n };
            let (color, gloss) = if !lit {
                (f.color, [0; 3])
            } else if let Some(mat) = mat {
                model.materials[mat.part as usize].samples[mat.triangle as usize]
                    .shade(f.color, n, light, half)
            } else {
                let lit = 0.69 + 0.31 * n.dot(light).max(0.);
                (
                    Color32::from_rgba_premultiplied(
                        (f.color.r() as f32 * lit) as u8,
                        (f.color.g() as f32 * lit) as u8,
                        (f.color.b() as f32 * lit) as u8,
                        f.color.a(),
                    ),
                    [0; 3],
                )
            };
            let points = [a, b, c].map(|p| self.center + egui::vec2(p.x, -p.y) * self.scale);
            faces.push((
                (a.z + b.z + c.z) * (1.0 / 3.0),
                points,
                color,
                f.target,
                Some(Surface {
                    source: i,
                    gloss,
                    ..model.surfaces.get(i).copied().flatten().unwrap_or(Surface {
                        source: i,
                        gloss: [0; 3],
                        texture: None,
                        uv: [egui::epaint::WHITE_UV; 3],
                    })
                }),
            ));
        }
        if sort_by_depth {
            faces.sort_unstable_by(|a, b| a.0.total_cmp(&b.0));
        }
        faces
    }
    pub(super) fn meshes(
        faces: &[Projected],
        model: &Model,
        packed: bool,
        mut meshes: Vec<std::sync::Arc<egui::Mesh>>,
    ) -> Vec<std::sync::Arc<egui::Mesh>> {
        fn batch(
            meshes: &mut Vec<std::sync::Arc<egui::Mesh>>,
            i: usize,
            id: egui::TextureId,
        ) -> &mut egui::Mesh {
            if meshes.len() == i {
                meshes.push(Default::default());
            }
            if std::sync::Arc::get_mut(&mut meshes[i]).is_none() {
                meshes[i] = Default::default();
            }
            let m = std::sync::Arc::get_mut(&mut meshes[i]).unwrap();
            m.texture_id = id;
            m.vertices.clear();
            m.indices.clear();
            m
        }
        let put = |mesh: &mut egui::Mesh, points: [Pos2; 3], color, uv: [Pos2; 3]| {
            let start = mesh.vertices.len() as u32;
            mesh.vertices
                .extend(std::array::from_fn::<_, 3, _>(|i| egui::epaint::Vertex {
                    pos: points[i],
                    uv: uv[i],
                    color,
                }));
            mesh.indices.extend([start, start + 1, start + 2]);
        };
        let single_page = model
            .single_page
            .filter(|_| packed && !faces.is_empty() && model.draw_faces.len() == model.faces.len());
        let has_gloss = |s: &Surface| s.gloss != [0; 3];
        let face_draws = |&(_, points, color, _, logical): &Projected| {
            let base = match logical {
                _ if single_page.is_some() => model.draw_faces[logical.unwrap().source],
                Some(s) if packed => model.draw_faces.get(s.source).copied().flatten().or(Some(s)),
                _ => logical,
            };
            let highlight = logical.filter(has_gloss).map(|s| {
                let [r, g, b] = s.gloss;
                (
                    points,
                    Color32::from_rgb_additive(r, g, b),
                    model.gloss_surface(s.source),
                )
            });
            std::iter::once((points, color, base)).chain(highlight)
        };
        let draws = faces.iter().flat_map(face_draws);
        if let Some(id) = single_page {
            let mesh = batch(&mut meshes, 0, id);
            let highlights = faces.iter().filter(|f| f.4.as_ref().is_some_and(has_gloss)).count();
            let elements = (faces.len() + highlights) * 3;
            mesh.vertices.reserve(elements);
            mesh.indices.reserve(elements);
            for (points, color, surface) in draws {
                put(mesh, points, color, surface.unwrap().uv);
            }
            meshes.truncate(1);
            return meshes;
        }
        let mut count = 0;
        let mut draws = draws.peekable();
        let default_uv = [egui::epaint::WHITE_UV; 3];
        let texture = |s: Option<Surface>| s.and_then(|v| v.texture).unwrap_or_default();
        while let Some(mut draw) = draws.next() {
            let id = texture(draw.2);
            let mesh = batch(&mut meshes, count, id);
            count += 1;
            loop {
                put(
                    mesh,
                    draw.0,
                    draw.1,
                    draw.2
                        .filter(|s| s.texture.is_some())
                        .map_or(default_uv, |s| s.uv),
                );
                let Some(next) = draws.next_if(|f| texture(f.2) == id) else {
                    break;
                };
                draw = next;
            }
        }
        meshes.truncate(count);
        if count == 0 {
            meshes.push(Default::default());
        }
        meshes
    }
    pub fn paint(
        &self,
        painter: &egui::Painter,
        model: &Model,
        faces: &[Projected],
        cursor: Option<Pos2>,
    ) -> Option<Option<Target>> {
        let hit = hit_test(faces, cursor);
        let meshes = Self::meshes(faces, model, true, vec![]);
        for mesh in meshes {
            painter.add(egui::Shape::Mesh(mesh));
        }
        for rect in self.censor_rects(model) {
            censor_bar(painter, rect);
        }
        hit
    }
    pub(super) fn censor_rects(&self, model: &Model) -> Vec<Rect> {
        let Some(anchors) = model.censor else {
            return vec![];
        };
        let sizes = model.censor_sizes.unwrap_or([[0.58, 0.20], [0.54, 0.24]]);
        anchors
            .into_iter()
            .zip(sizes)
            .map(|(p, [w, h])| {
                let p = self.rot() * p;
                Rect::from_center_size(
                    self.center + egui::vec2(p.x, -p.y) * self.scale,
                    egui::vec2(w, h) * self.scale,
                )
            })
            .collect()
    }
}

/// A black bar with its word on it.
pub(super) fn censor_bar(painter: &egui::Painter, rect: Rect) {
    painter.rect_filled(rect, 0., Color32::BLACK);
    // Eight letters take about four fifths of the bar, and no more than its height allows.
    let size = (rect.width() * 0.8 / 4.9).min(rect.height() * 0.62);
    if size >= 5. {
        painter.text(rect.center(), egui::Align2::CENTER_CENTER, "CENSORED", egui::FontId::monospace(size), Color32::WHITE);
    }
}

pub fn companion_rgb(state: &Companion, side: u16) -> Vec<u8> {
    model_rgb(&Model::mannequin(state, None), state, side, |_, _| {
        Color32::WHITE
    })
}
fn compose_surface(dst: &mut [u8], diffuse: Color32, texel: Color32, highlight: [u8; 3]) {
    let alpha = u32::from(diffuse.a()) * u32::from(texel.a()) / 255;
    for ((out, (base, texture)), spec) in dst
        .iter_mut()
        .zip(diffuse.to_array().into_iter().zip(texel.to_array()))
        .zip(highlight)
    {
        *out = (u32::from(base) * u32::from(texture) / 255
            + u32::from(spec) * u32::from(texel.a()) / 255
            + u32::from(*out) * (255 - alpha) / 255)
            .min(255) as u8;
    }
}
#[test]
fn material_cpu_composition_uses_source_opacity_for_independent_highlight() {
    let mut bg = [8, 16, 32];
    compose_surface(&mut bg, Color32::BLACK, Color32::TRANSPARENT, [40, 60, 80]);
    assert_eq!(bg, [8, 16, 32]);
    compose_surface(
        &mut bg,
        Color32::BLACK,
        Color32::from_rgba_premultiplied(0, 0, 0, 128),
        [40, 60, 80],
    );
    assert_eq!(bg, [23, 37, 55]);
    compose_surface(&mut bg, Color32::BLACK, Color32::WHITE, [40, 60, 80]);
    assert_eq!(bg, [40, 60, 80]);
}
pub(super) fn model_rgb(
    model: &Model,
    state: &Companion,
    side: u16,
    texel: impl Fn(usize, Pos2) -> Color32,
) -> Vec<u8> {
    let size = usize::from(side);
    let view = View::for_state(
        Rect::from_min_size(Pos2::ZERO, egui::vec2(side as f32, side as f32)),
        state.distance_scale(),
        state,
    );
    let mut frame = [30, 38, 48].repeat(size * size);
    for (rect, alpha) in view.shadow_rows(&model) {
        let color = [30u16, 38, 48].map(|v| (v * (255 - alpha as u16) / 255) as u8);
        for y in rect.min.y.round().max(0.) as usize..(rect.max.y.round() as usize).min(size) {
            for x in rect.min.x.round().max(0.) as usize..(rect.max.x.round() as usize).min(size) {
                let p = (y * size + x) * 3;
                frame[p..p + 3].copy_from_slice(&color);
            }
        }
    }
    let edge = |a: Pos2, b: Pos2, p: Pos2| (b.x - a.x) * (p.y - a.y) - (b.y - a.y) * (p.x - a.x);
    for (_, points, color, _, surface) in view.project(&model) {
        let gloss = surface.map_or([0; 3], |s| s.gloss);
        let surface = surface.and_then(|s| model.surfaces.get(s.source).copied().flatten());
        let [a, b, c] = points;
        let area = edge(a, b, c);
        if area.abs() < 0.001 {
            continue;
        }
        let lo = a.min(b).min(c);
        let hi = a.max(b).max(c);
        for y in lo.y.floor().max(0.) as usize..(hi.y.ceil() as usize).min(size) {
            for x in lo.x.floor().max(0.) as usize..(hi.x.ceil() as usize).min(size) {
                let p = egui::pos2(x as f32 + 0.5, y as f32 + 0.5);
                if [edge(a, b, p), edge(b, c, p), edge(c, a, p)]
                    .iter()
                    .all(|v| *v * area >= 0.)
                {
                    let i = (y * size + x) * 3;
                    let tex = surface.map_or(Color32::WHITE, |s| {
                        let wa = edge(b, c, p) / area;
                        let wb = edge(c, a, p) / area;
                        let uv = s.uv[0].to_vec2() * wa
                            + s.uv[1].to_vec2() * wb
                            + s.uv[2].to_vec2() * (1. - wa - wb);
                        texel(s.source, uv.to_pos2())
                    });
                    compose_surface(&mut frame[i..i + 3], color, tex, gloss);
                }
            }
        }
    }
    for rect in view.censor_rects(&model) {
        for y in rect.min.y.floor().max(0.) as usize..(rect.max.y.ceil() as usize).min(size) {
            for x in rect.min.x.floor().max(0.) as usize..(rect.max.x.ceil() as usize).min(size) {
                let i = (y * size + x) * 3;
                frame[i..i + 3].fill(0);
            }
        }
    }
    frame
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn equal_depth_transparent_faces_preserve_draw_and_pointer_order() {
        let view = View::new(
            Rect::from_min_size(Pos2::ZERO, egui::vec2(300., 300.)),
            1.,
            Pose::Front,
        );
        let mut model = Model::default();
        let mut reference: Vec<(f32, [Pos2; 3], Color32, Option<Target>, Option<Surface>)> = vec![];
        for i in 0..2048 {
            let z = ((i * 839) % 31) as f32 * 0.001;
            let v = [vec3(-0.3, -0.3, z), vec3(0.3, -0.3, z), vec3(0., 0.3, z)];
            let color = Color32::from_rgba_premultiplied((i % 123) as u8, 12, 45, 128);
            let target = Some(if i % 3 == 0 {
                Target::Head
            } else {
                Target::LeftHand
            });
            let surface = Some(Surface {
                gloss: [0; 3],
                source: i,
                texture: Some(egui::TextureId::Managed((i % 4 + 1) as u64)),
                uv: [Pos2::ZERO; 3],
            });
            let [a, b, c] = v.map(|p| view.rot() * p);
            reference.push((
                (a.z + b.z + c.z) / 3.,
                [a, b, c].map(|p| view.center + egui::vec2(p.x, -p.y) * view.scale),
                color,
                target,
                surface,
            ));
            model.faces.push(Face {
                vertices: v,
                color,
                target,
            });
            model.surfaces.push(surface);
        }
        reference.sort_unstable_by(|a, b| a.0.total_cmp(&b.0));
        let projected = view.project(&model);
        let order = |rows: &[(f32, [Pos2; 3], Color32, Option<Target>, Option<Surface>)]| {
            rows.iter().map(|f| f.4.unwrap().source).collect::<Vec<_>>()
        };
        assert_eq!(order(&projected), order(&reference));
        for p in [view.center, Pos2::ZERO, reference[0].1[0]] {
            let legacy = reference
                .iter()
                .filter(|f| contains(f.1, p))
                .map(|f| f.3)
                .last();
            assert_eq!(hit_test(&projected, Some(p)), legacy);
        }
    }
    #[test]
    fn back_stance_mannequin_keeps_support_and_tags_only_the_posterior() {
        let mut s = Companion::default();
        let front = Model::mannequin(&s, None);
        s.turn_to(Pose::Back);
        s.advance(600);
        let back = Model::mannequin(&s, None);
        for t in [Target::LeftFoot, Target::RightFoot] {
            assert!(front.anchor(t).unwrap().distance(back.anchor(t).unwrap()) < 0.00001);
        }
        assert_ne!(front.faces[0].vertices, back.faces[0].vertices);
        let seat: Vec<_> = back
            .faces
            .iter()
            .filter(|f| f.target == Some(Target::Backside))
            .collect();
        assert!(!seat.is_empty());
        assert!(seat.iter().all(|f| {
            let [a, b, c] = f.vertices;
            let p = (a + b + c) / 3.;
            p.z < 0. && p.y < -0.08
        }));
        s.turn_to(Pose::Front);
        s.advance(600);
        assert_eq!(
            front.faces[0].vertices,
            Model::mannequin(&s, None).faces[0].vertices
        );
    }
    #[test]
    fn gestures_move_the_mesh_and_restore_rest_positions() {
        let mut s = Companion::default();
        let base = Model::mannequin(&s, None);
        let anchor = |m: &Model, t| m.anchor(t).unwrap();
        s.act(crate::Action::Color(HairColor::Pink)).unwrap();
        s.advance(600);
        let spray = Model::mannequin(&s, None);
        assert!(anchor(&spray, Target::LeftHand).y > 0.48);
        assert!(spray.faces.len() > base.faces.len());
        s.advance(800);
        assert_eq!(Model::mannequin(&s, None).faces.len(), base.faces.len());
        s.press(Target::Head).unwrap();
        s.advance(500);
        s.move_by(20).unwrap();
        let stroke = Model::mannequin(&s, None);
        for t in [Target::LeftHand, Target::RightHand] {
            assert!(anchor(&stroke, t).y > 0.45);
        }
        s.release().unwrap();
        s.advance(900);
        s.act(crate::Action::Knock).unwrap();
        s.advance(400);
        let knock = Model::mannequin(&s, None);
        assert!(anchor(&knock, Target::LeftHand).z > anchor(&base, Target::LeftHand).z + 0.15);
        s.act(crate::Action::StepBack(true)).unwrap();
        s.advance(185);
        let step = Model::mannequin(&s, None);
        assert!(anchor(&step, Target::LeftFoot).y > anchor(&base, Target::LeftFoot).y + 0.05);
        assert!(anchor(&step, Target::RightFoot).z > anchor(&base, Target::RightFoot).z + 0.07);
        s.advance(565);
        assert_eq!(
            anchor(&Model::mannequin(&s, None), Target::LeftFoot),
            anchor(&base, Target::LeftFoot)
        );
    }
    #[test]
    fn obj_supports_negative_indices_and_rejects_invalid_geometry() {
        let m = Model::parse("v 0 0 0\nv 1 0 0\nv 1 1 0\nv 0 1 0\nf -4 -3 -2 -1").unwrap();
        assert_eq!(m.faces.len(), 2);
        assert!(Model::parse("v NaN 0 0\nf 1 1 1").is_err());
        assert!(Model::parse("v 0 0 0\nf 1 2 3").is_err());
    }

    #[test]
    fn hands_feet_and_support_use_the_current_pose() {
        let mut s = Companion::default();
        for outfit in Outfit::ALL {
            s.wear(outfit);
            let rest = Model::mannequin(&s, None);
            for part in [
                Target::LeftHand,
                Target::RightHand,
                Target::LeftFoot,
                Target::RightFoot,
            ] {
                let old = rest.anchor(part).unwrap();
                let side = old.x.signum();
                let target = old + vec3(side * 0.18, 0.27, 0.02);
                let pose = Model::mannequin(&s, Some((part, target)));
                assert!(
                    pose.anchor(part).unwrap().distance(target) < 0.001,
                    "{part:?}"
                );
                if matches!(part, Target::LeftFoot | Target::RightFoot) {
                    let other = if part == Target::LeftFoot {
                        Target::RightFoot
                    } else {
                        Target::LeftFoot
                    };
                    assert!(
                        pose.anchor(other)
                            .unwrap()
                            .distance(rest.anchor(other).unwrap())
                            < 0.001
                    );
                    assert!(
                        pose.anchor(Target::LeftHand)
                            .unwrap()
                            .distance(rest.anchor(Target::LeftHand).unwrap())
                            > 0.01
                    );
                }
            }
        }
    }

    #[test]
    fn cloth_holds_tears_regrabs_and_repairs_without_stretching_other_leg() {
        let mut s = Companion::default();
        for outfit in [Outfit::Gothic, Outfit::Lace] {
            s.wear(outfit);
            let verts = |m: &Model, t: Target| {
                m.faces
                    .iter()
                    .filter(|f| f.target == Some(t))
                    .flat_map(|f| f.vertices)
                    .collect::<Vec<_>>()
            };
            let rest = Model::mannequin(&s, None);
            for idx in [0, 6, 12] {
                let hem = Target::Hem(idx);
                let base = rest.anchor(hem).unwrap();
                let reach = Some((hem, base + Vec3::Y * 0.18));
                let held = verts(&Model::mannequin(&s, reach), hem);
                assert!(held
                    .iter()
                    .zip(verts(&rest, hem))
                    .any(|(p, q)| p.y > q.y + 0.13));
                s.advance(2000);
                assert_eq!(held, verts(&Model::mannequin(&s, reach), hem));
                assert_eq!(verts(&rest, hem), verts(&Model::mannequin(&s, None), hem));
            }
            let patch = |left, row, col| Target::Stocking { left, row, col };
            let hole = patch(true, 3, 4);
            let edge = patch(true, 3, 5);
            s.tear(hole).unwrap();
            let reach = Some((edge, rest.anchor(edge).unwrap() - Vec3::X));
            let pulled = Model::mannequin(&s, reach);
            assert!(verts(&pulled, hole).is_empty());
            let edge_verts = verts(&pulled, edge);
            assert_ne!(edge_verts, verts(&Model::mannequin(&s, None), edge));
            assert!(edge_verts.iter().all(|p| p.x >= 0.028));
            s.tear(patch(false, 6, 7)).unwrap();
            assert_eq!(edge_verts, verts(&Model::mannequin(&s, reach), edge));
            s.reset_stockings();
            assert_eq!(verts(&rest, hole), verts(&Model::mannequin(&s, None), hole));
        }
    }

    #[test]
    fn shadows_change_with_limb_and_share_model_scale() {
        let s = Companion::default();
        let rest = Model::mannequin(&s, None);
        let pose = Model::mannequin(&s, Some((Target::LeftHand, vec3(0.60, 0.31, 0.1))));
        let rect = Rect::from_min_size(Pos2::ZERO, egui::vec2(440., 610.));
        let a = View::new(rect, 1., Pose::Front);
        let b = View::new(rect, 1.5, Pose::Front);
        let standard = a.shadow_rows(&rest);
        let spans = a.shadow_rows(&pose);
        let big = b.shadow_rows(&pose);
        assert_ne!(standard, spans);
        assert_eq!(spans.len(), big.len());
        assert!(
            spans.iter().any(|(_, alpha)| *alpha == 48)
                && spans.iter().any(|(_, alpha)| *alpha == 65)
        );
        for ((r, alpha), (scaled, next)) in spans.iter().zip(&big) {
            assert_eq!(alpha, next);
            assert!((scaled.min - b.center - (r.min - a.center) * 1.5).length() < 0.001);
        }
    }
}
