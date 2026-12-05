use super::{Rig, Role, Trs};
use crate::Companion;
use glam::{Mat4, Vec3};

// The model's garment input uses metres in the hip frame: +X to the character's right.
const BOTTOM: f32 = -0.64;
const STEP: f32 = 0.04;
const DIAG: f32 = std::f32::consts::FRAC_1_SQRT_2;
pub(in super::super) type Bands = [[f32; 8]; 18];
const EMPTY: [f32; 8] = [10., -10., 10., -10., -10., -10., -10., -10.];
const ARMS: [(&str, f32, [&str; 3]); 2] = [
    ("left", 1., ["leftUpperArm", "leftLowerArm", "leftHand"]),
    ("right", -1., ["rightUpperArm", "rightLowerArm", "rightHand"]),
];

fn merge(band: &mut [f32; 8], other: &[f32; 8]) {
    if other[0] > other[1] {
        return;
    }
    if band[0] > band[1] {
        *band = *other;
        return;
    }
    for (i, v) in band.iter_mut().enumerate() {
        *v = if i == 0 || i == 2 { (*v).min(other[i]) } else { (*v).max(other[i]) };
    }
}

pub(super) fn measure(faces: &[super::Face], hip: Vec3, body: super::super::stance::Body) -> Bands {
    let mut bands = [EMPTY; 18];
    for face in faces {
        let points = face.vertices.map(|v| {
            let p = v - hip;
            Vec3::new(-p.dot(body.side), p.dot(body.up), p.dot(body.front))
        });
        let low = points.iter().map(|p| p.y).fold(f32::INFINITY, f32::min);
        let high = points.iter().map(|p| p.y).fold(f32::NEG_INFINITY, f32::max);
        for (i, band) in bands.iter_mut().enumerate() {
            let lo = BOTTOM + i as f32 * STEP;
            let hi = lo + STEP;
            if high < lo || low > hi {
                continue;
            }
            let mut include = |p: Vec3| {
                let (x, z) = (p.x, p.z);
                merge(band, &[x, x, z, z, (x + z) * DIAG, (x - z) * DIAG, (-x + z) * DIAG, (-x - z) * DIAG]);
            };
            for (a, b) in [(points[0], points[1]), (points[1], points[2]), (points[2], points[0])] {
                if (lo..=hi).contains(&a.y) {
                    include(a);
                }
                for y in [lo, hi] {
                    if a.y.min(b.y) < y && y < a.y.max(b.y) {
                        include(a.lerp(b, (y - a.y) / (b.y - a.y)));
                    }
                }
            }
        }
    }
    bands
}

pub(super) fn skirt_surface(role: Role, name: Option<&str>) -> bool {
    role == Role::Skirt || matches!(role, Role::Plain | Role::Garment) && name.is_some_and(|name| {
        name.split(|c: char| !c.is_alphabetic())
            .any(|s| s.eq_ignore_ascii_case("skirt") || s.eq_ignore_ascii_case("dress"))
    })
}

// Distance from the centreline to the outer edge, at this depth and range of heights.
fn edge(bands: &Bands, sign: f32, z: f32, bottom: f32, top: f32, margin: f32) -> f32 {
    let mut x = f32::NEG_INFINITY;
    for (i, band) in bands.iter().enumerate() {
        let lo = BOTTOM + STEP * i as f32;
        if band[0] > band[1] || lo > top + margin || lo + STEP + margin <= bottom
            || z < band[2] - margin || z > band[3] + margin {
            continue;
        }
        let (side, plus, minus) = if sign > 0. {
            (-band[0], band[6], band[7])
        } else {
            (band[1], band[4], band[5])
        };
        x = x.max((side + margin).min((plus + margin) / DIAG - z).min((minus + margin) / DIAG + z));
    }
    x
}

/// Smooth 3D pushout from the garment's octagonal prism in `(out, up, front)` hip coordinates.
/// Goes continuously to zero on every boundary face (side, front, back, diagonals, top, bottom)
/// and interpolates across adjacent height bands so arms never teleport across a step boundary.
fn skirt_push(bands: &Bands, sign: f32, p: Vec3, margin: f32) -> Vec3 {
    const RIDGE_BLEND: f32 = 0.03;
    let (u, y, z) = (p.x, p.y, p.z);
    let mut pos = Vec3::ZERO;
    let mut neg = Vec3::ZERO;
    let mut i = 0;
    while i < bands.len() {
        if bands[i][0] > bands[i][1] {
            i += 1;
            continue;
        }
        let start = i;
        while i + 1 < bands.len() && bands[i + 1][0] <= bands[i + 1][1] {
            i += 1;
        }
        let end = i;
        i += 1;

        let y_lo = BOTTOM + start as f32 * STEP - margin;
        let y_hi = BOTTOM + (end + 1) as f32 * STEP + margin;
        if y <= y_lo || y >= y_hi {
            continue;
        }

        let sample = ((y - (BOTTOM + 0.5 * STEP)) / STEP).clamp(start as f32, end as f32);
        let lo_i = (sample.floor() as usize).clamp(start, end);
        let hi_i = (lo_i + 1).min(end);
        let frac = sample - lo_i as f32;
        let b: [f32; 8] = std::array::from_fn(|k| bands[lo_i][k] + (bands[hi_i][k] - bands[lo_i][k]) * frac);

        let (out_max, in_max, dp_max, dm_max, in_dp_max, in_dm_max) = if sign > 0. {
            (-b[0] + margin, b[1] + margin, b[6] + margin, b[7] + margin, b[4] + margin, b[5] + margin)
        } else {
            (b[1] + margin, -b[0] + margin, b[4] + margin, b[5] + margin, b[6] + margin, b[7] + margin)
        };
        let faces = [
            (Vec3::X, out_max - u),
            (Vec3::NEG_X, in_max + u),
            (Vec3::Z, b[3] + margin - z),
            (Vec3::NEG_Z, z - (b[2] - margin)),
            (Vec3::new(DIAG, 0., DIAG), dp_max - (u + z) * DIAG),
            (Vec3::new(DIAG, 0., -DIAG), dm_max - (u - z) * DIAG),
            (Vec3::new(-DIAG, 0., DIAG), in_dp_max - (-u + z) * DIAG),
            (Vec3::new(-DIAG, 0., -DIAG), in_dm_max - (-u - z) * DIAG),
            (Vec3::Y, y_hi - y),
            (Vec3::NEG_Y, y - y_lo),
        ];

        let min_d = faces.iter().map(|&(_, d)| d).fold(f32::INFINITY, f32::min);
        if min_d <= 0. {
            continue;
        }

        let blend = RIDGE_BLEND.max(min_d * 0.4);
        let mut dir = Vec3::ZERO;
        let mut w_sum = 0f32;
        for &(n, d) in &faces {
            let t = (1. - (d - min_d) / blend).clamp(0., 1.);
            let w = t * t * (3. - 2. * t);
            dir += n * w;
            w_sum += w;
        }
        let dir = dir.try_normalize().unwrap_or(Vec3::X);
        let align = if w_sum > 1e-6 {
            faces.iter().map(|&(n, d)| {
                let t = (1. - (d - min_d) / blend).clamp(0., 1.);
                let w = t * t * (3. - 2. * t);
                dir.dot(n) * w
            }).sum::<f32>() / w_sum
        } else {
            1.
        };
        let push = dir * (min_d / align.max(std::f32::consts::FRAC_1_SQRT_2));
        pos = pos.max(push.max(Vec3::ZERO));
        neg = neg.max((-push).max(Vec3::ZERO));
    }
    pos - neg
}

impl Rig {
    pub(in super::super) fn garment(&self, state: &Companion) -> Bands {
        let mut result = [EMPTY; 18];
        for (index, bands) in &self.arm_garments {
            if self.parts[*index].tags.visible(state) {
                for (dst, src) in result.iter_mut().zip(bands) { merge(dst, src); }
            }
        }
        result
    }

    /// Lowers a T-pose model's arms cleanly with zero shoulder twist: subtle collarbone drop,
    /// pure-swing upper-arm abduction that clears the skirt, and gentle anatomical elbow flexion.
    pub(super) fn stand_arms(&self, local: &mut [Trs], world: &mut Vec<Mat4>, bands: &Bands, live: Option<&crate::openani::Pose>) {
        let body = self.body(world);
        let hip = self.bones.get("hips").map_or(self.center, |&i| world[i].w_axis.truncate());
        for (side, sign, names) in ARMS {
            if live.is_some_and(|p| !p.standing_arms && names[..2].iter().any(|&name| p.rotations.contains_key(name))) {
                continue;
            }
            let [Some(a), Some(b), Some(c)] = names.map(|name| self.bones.get(name).copied()) else { continue };
            let [shoulder, elbow, hand] = [a, b, c].map(|i| world[i].w_axis.truncate());
            let upper_len = shoulder.distance(elbow);
            let lower_len = elbow.distance(hand);
            let length = upper_len + lower_len;
            if upper_len < 1e-4 || lower_len < 1e-4 {
                continue;
            }
            let (out, up, front) = body.map_or_else(
                || (Vec3::X * (shoulder.x - hip.x).signum(), Vec3::Y, Vec3::Z),
                |body| (body.side * sign, body.up, body.front),
            );
            // Gentle natural collarbone relaxation (-4° downward) ONLY when the bind clavicle slopes upward;
            // never depress already horizontal or downward-sloped clavicles (e.g. Rigify / VRM A-pose).
            let clav_name = if sign > 0. { "leftShoulder" } else { "rightShoulder" };
            if let Some(&clav) = self.bones.get(clav_name) {
                if self.parents[a] == Some(clav) {
                    let clav_vec = shoulder - world[clav].w_axis.truncate();
                    if clav_vec.dot(up) > 0.008 {
                        let drop_axis = out.cross(-up).try_normalize().unwrap_or(front);
                        super::hands::world_delta(self, local, world, clav, glam::Quat::from_axis_angle(drop_axis, 4.0_f32.to_radians()));
                        *world = self.world(local);
                    }
                }
            }
            let shoulder = world[a].w_axis.truncate();
            let elbow = world[b].w_axis.truncate();
            let origin = shoulder - hip;
            let current_upper = (elbow - shoulder).normalize_or_zero();
            let rest_out = (current_upper.dot(out) * upper_len * 0.55).clamp(0., 0.28 * length);
            let min_dx = (0.16 * length).max(rest_out);
            let rest_y = (origin.dot(up) - length * 0.94).max(-length * 0.45);
            let rest_x = origin.dot(out) + min_dx;
            let z = origin.dot(front) + length * 0.08;
            let palm = self.hands.iter().find(|h| h.side == side).map_or(length * 0.16, |h| h.length / self.scale);
            let margin = 0.012 + 0.30 * palm;
            let clear_x = rest_x.max(edge(bands, sign, z, rest_y - 1.9 * palm, rest_y, margin));
            let lateral_dx = (clear_x - origin.dot(out)).clamp(min_dx, 0.72 * length);
            let desired_upper = (out * lateral_dx - up * (length * 0.92) + front * (0.04 * length)).normalize();
            if current_upper.length_squared() > 0.5 {
                let swing = glam::Quat::from_rotation_arc(current_upper, desired_upper);
                super::hands::world_delta(self, local, world, a, swing);
                *world = self.world(local);
            }
            // Bend the forearm slightly forward (~12°) using a signed angle in the elbow plane
            // (`upper_dir × front`), so backward/sideways pre-bends are never mistaken for flexion.
            let upper_dir = (world[b].w_axis.truncate() - world[a].w_axis.truncate()).normalize_or_zero();
            let fore_dir = (world[c].w_axis.truncate() - world[b].w_axis.truncate()).normalize_or_zero();
            if let Some(h) = upper_dir.cross(front).try_normalize() {
                let fp = fore_dir - h * fore_dir.dot(h);
                if let Some(fp) = fp.try_normalize() {
                    let beta = h.dot(upper_dir.cross(fp)).atan2(upper_dir.dot(fp));
                    let bend = glam::Quat::from_axis_angle(h, beta.max(12.0_f32.to_radians()));
                    let aim = bend * upper_dir;
                    let delta = glam::Quat::from_rotation_arc(fore_dir, aim);
                    if delta.angle_between(glam::Quat::IDENTITY) > 0.5_f32.to_radians() {
                        super::hands::world_delta(self, local, world, b, delta);
                        *world = self.world(local);
                    }
                }
            }
        }
    }

    pub(super) fn clear_arms(&self, local: &mut [Trs], world: &mut Vec<Mat4>, bands: &Bands) {
        if bands.iter().all(|row| row[0] > row[1]) { return; }
        let (Some(body), Some(&hips)) = (self.body(world), self.bones.get("hips")) else { return };
        let hip = world[hips].w_axis.truncate();
        for (side, sign, names) in ARMS {
            let [Some(a), Some(b), Some(c)] = names.map(|name| self.bones.get(name).copied()) else { continue };
            let [shoulder, elbow, wrist] = [a, b, c].map(|i| world[i].w_axis.truncate());
            let out = body.side * sign;
            let sample = |point: Vec3| {
                let p = point - hip;
                skirt_push(bands, sign, Vec3::new(p.dot(out), p.dot(body.up), p.dot(body.front)), 0.012)
            };
            let mut pos = Vec3::ZERO;
            let mut neg = Vec3::ZERO;
            let mut accumulate = |v: Vec3| {
                pos = pos.max(v.max(Vec3::ZERO));
                neg = neg.max((-v).max(Vec3::ZERO));
            };
            accumulate(sample(wrist));
            accumulate(sample(elbow.lerp(wrist, 0.5)));
            accumulate(sample(elbow));
            if let Some(hand) = self.hands.iter().find(|h| h.side == side) {
                for point in hand.finger_points(world) { accumulate(sample(point)); }
            }
            let push_local = pos - neg;
            let push_len = push_local.length();
            if push_len <= 1e-5 { continue; }
            let push = out * push_local.x + body.up * push_local.y + body.front * push_local.z;
            let before_r = [local[a].r, local[b].r, local[c].r];
            let rotation = super::hands::rotation(world[c]);
            let mut goal = wrist + push;
            let reach = (shoulder.distance(elbow) + elbow.distance(wrist)) * 0.999;
            let ray = goal - shoulder;
            let horizontal = ray - body.up * ray.dot(body.up);
            let drop = (reach * reach - horizontal.length_squared()).max(0.).sqrt();
            goal += body.up * (-drop - ray.dot(body.up)).max(0.);
            goal = shoulder + (goal - shoulder).clamp_length_max(reach);
            self.solve_end(local, world, [a, b, c], goal, -body.front);
            let delta = rotation * super::hands::rotation(world[c]).inverse();
            super::hands::world_delta(self, local, world, c, delta);
            if push_len < 0.006 {
                let t = push_len / 0.006;
                let weight = t * t * (3. - 2. * t);
                for (joint, prev) in [a, b, c].into_iter().zip(before_r) {
                    local[joint].r = prev.slerp(local[joint].r, weight).normalize();
                }
            }
            *world = self.world(local);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cylinder_bands(radius: f32) -> Bands {
        let mut bands = [EMPTY; 18];
        for i in 4..14 {
            let r = radius + (13 - i) as f32 * 0.012;
            bands[i] = [-r, r, -r, r, r, r, r, r];
        }
        bands
    }

    #[test]
    fn skirt_push_is_continuous_across_front_back_and_height_boundaries() {
        let bands = cylinder_bands(0.16);
        let margin = 0.012;
        // Sweep across the front Z boundary at a height inside the skirt, well inside X.
        let y = BOTTOM + 9.2 * STEP;
        let u = 0.04;
        let mut prev = skirt_push(&bands, 1., Vec3::new(u, y, 0.35), margin);
        assert_eq!(prev, Vec3::ZERO);
        for step in 1..=140 {
            let z = 0.35 - step as f32 * 0.005;
            let now = skirt_push(&bands, 1., Vec3::new(u, y, z), margin);
            let jump = now.distance(prev);
            let limit = if prev == Vec3::ZERO || now == Vec3::ZERO { 0.006 } else { 0.045 };
            assert!(jump < limit, "discontinuity at z={z:.3}: prev={prev:?} now={now:?} jump={jump:.4}");
            prev = now;
        }
        // Sweep vertically across band boundaries and the top/bottom caps.
        let mut prev = skirt_push(&bands, 1., Vec3::new(0.12, BOTTOM + 16. * STEP, 0.05), margin);
        for step in 1..=160 {
            let y = BOTTOM + 16. * STEP - step as f32 * 0.004;
            let now = skirt_push(&bands, 1., Vec3::new(0.12, y, 0.05), margin);
            let jump = now.distance(prev);
            let limit = if prev == Vec3::ZERO || now == Vec3::ZERO { 0.005 } else { 0.055 };
            assert!(jump < limit, "vertical discontinuity at y={y:.3}: prev={prev:?} now={now:?} jump={jump:.4}");
            prev = now;
        }
    }

    #[test]
    fn skirt_push_clears_points_inside_skirt() {
        let bands = cylinder_bands(0.16);
        let margin = 0.012;
        let y = BOTTOM + 8.5 * STEP;
        // Side penetration pushes outward along +out.
        let inside_side = Vec3::new(0.18, y, 0.0);
        let push = skirt_push(&bands, 1., inside_side, margin);
        assert!(push.x > 0.03, "expected outward push, got {push:?}");
        assert!(skirt_push(&bands, 1., inside_side + push, margin).length() < 1e-4);
        // Shallow front graze pushes gently forward, not 20 cm sideways.
        let front_graze = Vec3::new(0.02, y, 0.215);
        let push = skirt_push(&bands, 1., front_graze, margin);
        assert!(push.length() < 0.03 && push.z > 0., "expected gentle forward push, got {push:?}");
        assert!(skirt_push(&bands, 1., front_graze + push, margin).length() < 1e-4);
    }
}
