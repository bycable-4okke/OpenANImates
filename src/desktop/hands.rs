use super::{Rig, Trs};
use crate::{Activity, Companion, Effect};
use glam::{Mat3, Mat4, Quat, Vec3};
use serde_json::{json, Value};

pub(super) fn rotation(m: Mat4) -> Quat {
    let mut x = m.x_axis.truncate();
    let mut y = m.y_axis.truncate();
    let mut z = m.z_axis.truncate();
    let lx = x.length();
    let ly = y.length();
    let lz = z.length();
    if lx < 1e-6 || ly < 1e-6 || lz < 1e-6 {
        return Quat::IDENTITY;
    }
    x /= lx;
    y /= ly;
    z /= lz;
    // Handle reflected/mirrored transforms (negative determinant) without panicking.
    if x.cross(y).dot(z) < 0. {
        z = -z;
    }
    let q = Quat::from_mat3(&Mat3::from_cols(x, y, z));
    if q.is_finite() && q.length_squared() > 1e-6 {
        q.normalize()
    } else {
        Quat::IDENTITY
    }
}
fn basis(along: Vec3, palm: Vec3) -> Option<Quat> {
    let x = along.normalize_or_zero();
    let z = x.cross(palm).normalize_or_zero();
    (x.length_squared() > 0.9 && z.length_squared() > 0.9)
        .then(|| Quat::from_mat3(&Mat3::from_cols(x, z.cross(x), z)).normalize())
}
pub(super) fn world_delta(rig: &Rig, local: &mut [Trs], world: &[Mat4], i: usize, delta: Quat) {
    let parent = rotation(rig.parents[i].map_or(rig.basis, |p| world[p]));
    local[i].r = (parent.inverse() * delta * parent * local[i].r).normalize();
}
pub(super) fn limit(mut q: Quat, max: f32) -> Quat {
    if q.w < 0. {
        q = -q;
    }
    let (axis, a) = q.to_axis_angle();
    Quat::from_axis_angle(axis, a.min(max))
}
#[derive(Clone, Copy, PartialEq)]
enum Gesture {
    Knock,
    Spray,
    Hem,
    Cheek,
    Balance,
}
struct Digit {
    name: &'static str,
    joints: [usize; 3],
    axis: [Vec3; 3],
    tip: Vec3,
    mesh_tip: Option<(usize, usize)>,
    terminal: bool,
}
pub(super) struct Hand {
    pinch_pose: Vec<[Quat; 3]>,
    pub side: &'static str,
    sign: f32,
    wrist: usize,
    lower: Option<usize>,
    along: Vec3,
    palm: Vec3,
    pub length: f32,
    digits: Vec<Digit>,
    radius: f32,
}
impl Hand {
    pub(super) fn bind(rig: &Rig, world: &[Mat4], side: &'static str, sign: f32) -> Option<Self> {
        let bone = |part: &str| rig.bones.get(&format!("{side}{part}")).copied();
        let wrist = bone("Hand")?;
        let pos = |i: usize| world[i].w_axis.truncate();
        let index = pos(bone("IndexProximal")?);
        let little = pos(bone("LittleProximal").or_else(|| bone("RingProximal"))?);
        let center = bone("MiddleProximal")
            .map(pos)
            .unwrap_or((index + little) * 0.5);
        let along = (center - pos(wrist)).normalize_or_zero();
        let across = (index - little).normalize_or_zero();
        let palm = (sign * along.cross(across)).normalize_or_zero();
        basis(along, palm)?;
        let wrist_inv = rotation(world[wrist]).inverse();
        let mut digits = vec![];
        for name in ["Thumb", "Index", "Middle", "Ring", "Little"] {
            let suffix = if name == "Thumb" && bone("ThumbMetacarpal").is_some() {
                ["Metacarpal", "Proximal", "Distal"]
            } else {
                ["Proximal", "Intermediate", "Distal"]
            };
            let [Some(a), Some(b), Some(c)] = suffix.map(|s| bone(&format!("{name}{s}"))) else {
                continue;
            };
            let last = pos(c) - pos(b);
            if last.length_squared() < 1e-12 {
                continue;
            }
            let child = rig
                .parents
                .iter()
                .enumerate()
                .filter(|(_, p)| **p == Some(c))
                .map(|(i, _)| pos(i) - pos(c))
                .filter(|d| {
                    d.length() > 0.1 * last.length()
                        && d.length() < 2. * last.length()
                        && d.normalize().dot(last.normalize()) > 0.6
                })
                .max_by(|a, b| a.length_squared().total_cmp(&b.length_squared()));
            let tip = pos(c) + child.unwrap_or(last * 0.75);
            let fold = if name == "Thumb" {
                (palm * 0.6 - across * 0.8).normalize()
            } else {
                palm
            };
            let axes = [(a, pos(b)), (b, pos(c)), (c, tip)].map(|(j, end)| {
                rotation(world[j]).inverse() * (end - pos(j)).cross(fold).normalize_or_zero()
            });
            if axes.iter().any(|axis| axis.length_squared() < 0.8) {
                continue;
            }
            digits.push(Digit {
                name,
                joints: [a, b, c],
                axis: axes,
                tip: world[c].inverse().transform_point3(tip),
                mesh_tip: None,
                terminal: child.is_some(),
            });
        }
        // Recover the tip of the authored surface when the terminal phalanx carries skin weights.
        let distal: std::collections::HashMap<_, _> = digits
            .iter()
            .enumerate()
            .map(|(f, d)| (d.joints[2], f))
            .collect();
        let mut best = vec![-1.; digits.len()];
        for (pi, part) in rig.parts.iter().enumerate() {
            let Some(skin) = part.skin.map(|s| &rig.skins[s]) else {
                continue;
            };
            for &vi in &part.indices {
                let i = vi as usize;
                let (j, w) = part.influences[i];
                let Some(k) = (0..4)
                    .find(|&k| w[k] >= 0.55 && distal.contains_key(&skin.joints[j[k] as usize]))
                else {
                    continue;
                };
                let f = distal[&skin.joints[j[k] as usize]];
                let digit = &mut digits[f];
                let p = (0..4)
                    .map(|k| {
                        let b = j[k] as usize;
                        (world[skin.joints[b]] * skin.inverse[b])
                            .transform_point3(part.positions[i])
                            * w[k]
                    })
                    .sum::<Vec3>();
                let end = pos(digit.joints[2]);
                let axis = end - pos(digit.joints[1]);
                let len = axis.length();
                let d = (p - end).dot(axis / len);
                if d > 0.
                    && d > best[f]
                    && d <= 2.5 * len
                    && (p - end - axis / len * d).length() < len
                {
                    best[f] = d;
                    digit.mesh_tip = Some((pi, i));
                    digit.tip = world[digit.joints[2]].inverse().transform_point3(p);
                }
            }
        }
        let mut hand = Self {
            pinch_pose: vec![],
            side,
            sign,
            wrist,
            lower: bone("LowerArm"),
            along: wrist_inv * along,
            palm: wrist_inv * palm,
            length: center.distance(pos(wrist)) * rig.scale,
            digits,
            radius: index.distance(little) * 0.065,
        };
        let mut state = Companion::default();
        state.lift(crate::Zone::Center).ok()?;
        state.advance(600);
        let mut local = rig.rest.clone();
        let mut bind_world = world.to_vec();
        hand.apply(
            rig,
            &mut local,
            &mut bind_world,
            &state,
            0.,
            &rig.weights,
            false,
            &mut None,
        );
        hand.pinch_pose = hand
            .digits
            .iter()
            .map(|d| d.joints.map(|i| local[i].r))
            .collect();
        Some(hand)
    }
    fn gesture(&self, s: &Companion, balance: f32) -> Option<(Gesture, f32)> {
        let this_hand = if self.side == "left" {
            crate::Target::LeftHand
        } else {
            crate::Target::RightHand
        };
        if s.contact.as_ref().is_some_and(|c| c.target == this_hand) {
            return None;
        }
        if s.pet_joy() > 0.
            && !matches!(s.activity(), Activity::Lift(_))
            && !matches!(s.effect(), Some((Effect::Spray, _)))
        {
            return Some((Gesture::Cheek, s.pet_joy()));
        }
        if let Activity::Lift(zone) = s.activity() {
            return super::wardrobe::lift_uses_hand(zone, self.sign)
                .then_some((Gesture::Hem, s.lift_phase().0));
        }
        if self.side == "left" {
            if let Some((e, p)) = s.effect() {
                let amt = (p * 5.).min(1.).min((1. - p) * 5.);
                match e {
                    Effect::Knock => return Some((Gesture::Knock, amt)),
                    Effect::Spray => return Some((Gesture::Spray, amt)),
                    _ => {}
                }
            }
        }
        (balance.abs() > 1e-5).then_some((Gesture::Balance, (balance.abs() * 6.).min(1.)))
    }
    pub(super) fn apply(
        &self,
        rig: &Rig,
        local: &mut [Trs],
        world: &mut Vec<Mat4>,
        state: &Companion,
        balance: f32,
        weights: &[Vec<f32>],
        align_hem: bool,
        selected_edge: &mut Option<Vec3>,
    ) {
        let Some((g, amount)) = self.gesture(state, balance) else {
            return;
        };
        if amount <= 0. {
            return;
        }
        let (along, palm) = match g {
            Gesture::Knock => (Vec3::new(-self.sign * 0.20, 0.18, 1.), -Vec3::Y),
            Gesture::Spray => (Vec3::new(-self.sign * 0.18, 0., -1.), -self.sign * Vec3::X),
            Gesture::Hem => (Vec3::new(-self.sign * 0.16, -1., 0.), -Vec3::Z),
            Gesture::Cheek => (
                Vec3::new(-self.sign * 0.24, 1., -0.06),
                Vec3::new(-self.sign * 0.35, -0.05, -1.),
            ),
            Gesture::Balance => (Vec3::new(self.sign, -0.22, 0.15), -Vec3::Y),
        };
        let current = rotation(world[self.wrist]);
        let (Some(frame), Some(desired_basis)) = (
            basis(current * self.along, current * self.palm),
            basis(along, palm),
        ) else {
            return;
        };
        let desired = desired_basis * frame.inverse() * current;
        let target = current.slerp(desired, amount);
        // Distribute pronation around the forearm axis. This leaves the solved wrist position fixed.
        if let Some(lower) = self.lower {
            let axis = (world[self.wrist].w_axis - world[lower].w_axis)
                .truncate()
                .normalize_or_zero();
            let mut q = target * current.inverse();
            if q.w < 0. {
                q = -q;
            }
            if axis.length_squared() > 0.9 {
                let twist = 2. * q.xyz().dot(axis).atan2(q.w);
                world_delta(
                    rig,
                    local,
                    world,
                    lower,
                    Quat::from_axis_angle(axis, (twist * 0.63).clamp(-1.05, 1.05)),
                );
                *world = rig.world(local);
            }
        }
        world_delta(
            rig,
            local,
            world,
            self.wrist,
            limit(target * rotation(world[self.wrist]).inverse(), 1.75),
        );
        *world = rig.world(local);
        if g == Gesture::Hem && !self.pinch_pose.is_empty() {
            for (d, baked) in self.digits.iter().zip(&self.pinch_pose) {
                for (&i, &r) in d.joints.iter().zip(baked) {
                    local[i].r = local[i].r.slerp(r, amount);
                }
            }
            *world = rig.world(local);
        } else {
            let base: Vec<_> = self
                .digits
                .iter()
                .map(|d| d.joints.map(|i| local[i].r))
                .collect();
            let safe = self.clearance(world).min(self.radius * 2.);
            let bend = |local: &mut [Trs], scale: f32| {
                for (d, neutral) in self.digits.iter().zip(&base) {
                    let angles: [f32; 3] = match (g, d.name == "Thumb") {
                        (Gesture::Knock, false) => [54., 58., 34.],
                        (Gesture::Knock, true) => [24., 32., 18.],
                        (Gesture::Spray, false) => [43., 54., 31.],
                        (Gesture::Spray, true) => [24., 29., 18.],
                        (Gesture::Hem, false) => [29., 42., 20.],
                        (Gesture::Hem, true) => [24., 26., 16.],
                        (Gesture::Cheek, false) => [5., 7., 4.],
                        (Gesture::Cheek, true) => [6., 8., 4.],
                        (Gesture::Balance, _) => [5., 8., 4.],
                    };
                    for k in 0..3 {
                        local[d.joints[k]].r = neutral[k]
                            * Quat::from_axis_angle(
                                d.axis[k],
                                amount * scale * angles[k].to_radians(),
                            );
                    }
                }
            };
            bend(local, 1.);
            *world = rig.world(local);
            if self.clearance(world) + 1e-6 < safe {
                let (mut lo, mut hi) = (0., 1.);
                for _ in 0..6 {
                    let t = (lo + hi) * 0.5;
                    bend(local, t);
                    *world = rig.world(local);
                    if self.clearance(world) >= safe {
                        lo = t
                    } else {
                        hi = t
                    }
                }
                bend(local, lo);
                *world = rig.world(local);
            }
            if g == Gesture::Hem {
                if let (Some(thumb), Some(index)) = (
                    self.digits.iter().find(|d| d.name == "Thumb"),
                    self.digits.iter().find(|d| d.name == "Index"),
                ) {
                    let start = local.to_vec();
                    let desired_gap = self.radius * 0.65;
                    for _ in 0..4 {
                        for (moving, other) in [(thumb, index), (index, thumb)] {
                            for (k, &joint) in moving.joints[..2].iter().enumerate() {
                                let pivot = world[joint].w_axis.truncate();
                                let t = Self::points(moving, world)[3];
                                let i = Self::points(other, world)[3];
                                if t.distance(i) <= desired_gap + 0.0003 {
                                    break;
                                }
                                let goal = i + (t - i).normalize_or_zero() * desired_gap;
                                let a = (t - pivot).normalize_or_zero();
                                let b = (goal - pivot).normalize_or_zero();
                                if a.length_squared() < 0.9 || b.length_squared() < 0.9 {
                                    continue;
                                }
                                let delta = limit(
                                    Quat::from_rotation_arc(a, b),
                                    if moving.name == "Thumb" { 0.50 } else { 0.29 },
                                );
                                let original = local[joint].r;
                                world_delta(rig, local, world, joint, delta);
                                let initial = start[joint].r;
                                let bound = match (moving.name, k) {
                                    ("Thumb", 0) => 1.10,
                                    ("Thumb", _) => 0.70,
                                    (_, 0) => 0.60,
                                    _ => 0.45,
                                };
                                let desired =
                                    initial * limit(initial.inverse() * local[joint].r, bound);
                                for blend in [1., 0.75, 0.5, 0.25, 0.] {
                                    local[joint].r = original.slerp(desired, blend);
                                    *world = rig.world(local);
                                    if self.clearance_for(world, true) + 1e-6 >= safe
                                        && Self::points(moving, world)[3].distance(i)
                                            <= t.distance(i) + 1e-6
                                    {
                                        break;
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
        if g == Gesture::Hem {
            if let (Some(thumb), Some(index)) = (
                self.digits.iter().find(|d| d.name == "Thumb"),
                self.digits.iter().find(|d| d.name == "Index"),
            ) {
                if let (true, Activity::Lift(zone), Some(&upper), Some(lower)) = (
                    align_hem,
                    state.activity(),
                    rig.bones.get(&format!("{}UpperArm", self.side)),
                    self.lower,
                ) {
                    if super::wardrobe::lift_uses_hand(zone, self.sign) {
                        let (reach_w, lift_w) = state.lift_phase();
                        let align = reach_w * reach_w;
                        let pole = Vec3::new(self.sign * 0.90, -0.15, -0.35);
                        let pinch =
                            (Self::points(thumb, world)[3] + Self::points(index, world)[3]) * 0.5;
                        let a = world[upper].w_axis.truncate();
                        let b = world[lower].w_axis.truncate();
                        let c = world[self.wrist].w_axis.truncate();
                        if let Some(edge) =
                            rig.hem_goal(state, zone, self.sign, lift_w, world, weights, |p| {
                                let wrist = c + (p / rig.scale + rig.center - pinch) * align;
                                super::super::ik::solve(a, b, c, wrist, pole)
                                    .1
                                    .distance(wrist)
                                    * rig.scale
                            })
                        {
                            *selected_edge = Some(edge);
                            let remain = ((edge / rig.scale + rig.center - pinch) * align)
                                .clamp_length_max(0.085 / rig.scale);
                            let q = rotation(world[self.wrist]);
                            let goal = world[self.wrist].w_axis.truncate() + remain;
                            rig.solve_end(local, world, [upper, lower, self.wrist], goal, pole);
                            world_delta(
                                rig,
                                local,
                                world,
                                self.wrist,
                                q * rotation(world[self.wrist]).inverse(),
                            );
                            *world = rig.world(local);
                        }
                    }
                }
            }
        }
    }
    fn points(d: &Digit, world: &[Mat4]) -> [Vec3; 4] {
        let [a, b, c] = d.joints;
        [
            world[a].w_axis.truncate(),
            world[b].w_axis.truncate(),
            world[c].w_axis.truncate(),
            world[c].transform_point3(d.tip),
        ]
    }
    pub(super) fn finger_points<'a>(&'a self, world: &'a [Mat4]) -> impl Iterator<Item = Vec3> + 'a {
        self.digits.iter().flat_map(move |digit| Self::points(digit, world))
    }
    fn clearance(&self, world: &[Mat4]) -> f32 {
        self.clearance_for(world, false)
    }
    fn clearance_for(&self, world: &[Mat4], pinch: bool) -> f32 {
        let mut gap = f32::INFINITY;
        for (i, d) in self.digits.iter().enumerate() {
            let a = Self::points(d, world);
            for e in &self.digits[i + 1..] {
                let b = Self::points(e, world);
                for (i, a) in a.windows(2).enumerate() {
                    for (j, b) in b.windows(2).enumerate() {
                        let distal_contact =
                            pinch && i == 2 && j == 2 && d.name == "Thumb" && e.name == "Index";
                        let dist = segment_distance(a[0], a[1], b[0], b[1]);
                        gap = gap.min(if distal_contact { dist * 4. } else { dist });
                    }
                }
            }
        }
        gap
    }
    pub(super) fn spray_base(&self, rig: &Rig, world: &[Mat4]) -> Vec3 {
        let q = rotation(world[self.wrist]);
        let wrist = (world[self.wrist].w_axis.truncate() - rig.center) * rig.scale;
        wrist + q * self.along * self.length + q * self.palm * 0.028 - Vec3::Y * 0.043
    }
    pub(super) fn metrics(
        &self,
        rig: &Rig,
        world: &[Mat4],
        weights: &[Vec<f32>],
        palettes: &[Vec<Mat4>],
        state: &Companion,
        selected_edge: Option<Vec3>,
    ) -> Value {
        let norm = |p: Vec3| ((p - rig.center) * rig.scale).to_array();
        let wrist = world[self.wrist].w_axis.truncate();
        let q = rotation(world[self.wrist]);
        let mut digits = serde_json::Map::new();
        let (mut thumb, mut index) = (None, None);
        for d in &self.digits {
            let pts = Self::points(d, world);
            let (tip, source) = if let Some((pi, i)) = d.mesh_tip {
                let p = &rig.parts[pi];
                let mut v = p.positions[i];
                for (delta, &w) in p.morphs.iter().zip(&weights[p.node]) {
                    if w != 0. && !delta.is_empty() {
                        v += delta[i] * w;
                    }
                }
                let (j, w) = p.influences[i];
                (
                    (0..4)
                        .map(|k| {
                            palettes[p.skin.unwrap()][j[k] as usize].transform_point3(v) * w[k]
                        })
                        .sum(),
                    "skinned_vertex",
                )
            } else {
                (
                    pts[3],
                    if d.terminal {
                        "terminal_node"
                    } else {
                        "estimated"
                    },
                )
            };
            let p = (tip - rig.center) * rig.scale;
            match d.name {
                "Thumb" => thumb = Some(p),
                "Index" => index = Some(p),
                _ => {}
            }
            let can_gap = (self.side == "left"
                && matches!(state.effect(), Some((Effect::Spray, _))))
            .then(|| {
                let base = self.spray_base(rig, world);
                let axis = base + Vec3::Y * (p.y - base.y).clamp(0., 0.10);
                p.distance(axis) - 0.028
            });
            digits.insert(d.name.into(),json!({"tip":p.to_array(),"source":source,"joints":[norm(pts[0]),norm(pts[1]),norm(pts[2])],"tip_to_wrist":tip.distance(wrist)*rig.scale,"can_tip_clearance":can_gap}));
        }
        let pinch=thumb.zip(index).map(|(a,b)|{
            let mid=(a+b)*0.5;let edge=selected_edge;
            json!({"center":mid.to_array(),"gap":a.distance(b),"hem_target":edge.map(|v|v.to_array()),"hem_distance":edge.map(|p|p.distance(mid))})
        });
        json!({"wrist":norm(wrist),"rotation":q.to_array(),"palm_normal":(q*self.palm).to_array(),"finger_direction":(q*self.along).to_array(),"min_digit_axis_distance":self.clearance(world)*rig.scale,"clearance_radius":self.radius*rig.scale,"digits":digits,"pinch":pinch})
    }
}
// Closest distance between two finite phalanx axes, including nearly parallel pairs.
fn segment_distance(a: Vec3, b: Vec3, c: Vec3, d: Vec3) -> f32 {
    let u = b - a;
    let v = d - c;
    let w = a - c;
    let uu = u.length_squared();
    let vv = v.length_squared();
    let uv = u.dot(v);
    let uw = u.dot(w);
    let vw = v.dot(w);
    let denom = uu * vv - uv * uv;
    let mut s = if denom > 1e-12 {
        ((uv * vw - vv * uw) / denom).clamp(0., 1.)
    } else {
        0.
    };
    let t = ((uv * s + vw) / vv.max(1e-12)).clamp(0., 1.);
    s = ((uv * t - uw) / uu.max(1e-12)).clamp(0., 1.);
    (w + s * u - t * v).length()
}
