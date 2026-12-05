//! A foot the user holds: the leg that follows the hand and the stance that keeps the other
//! foot where it stands.
use super::{hands::world_delta, Rig, Trs};
use crate::{ui::FootGrip, Target};
use glam::{Mat4, Quat, Vec3};

const LEGS: [[&str; 4]; 2] = [
    ["leftUpperLeg", "leftLowerLeg", "leftFoot", "leftToes"],
    ["rightUpperLeg", "rightLowerLeg", "rightFoot", "rightToes"],
];
/// How far the thigh may leave the vertical, degrees: forwards, backwards, out to its own
/// side and in across the other leg.
const FORWARD: f32 = 110.;
const BACKWARD: f32 = 35.;
const OUTWARD: f32 = 70.;
const INWARD: f32 = 25.;
/// The knee never closes further than this, degrees between thigh and shin.
const KNEE_CLOSED: f32 = 35.;
/// The thigh turns about its own length no further than this, degrees.
const TWIST: f32 = 50.;
/// The hips move this far towards the standing leg under a fully raised foot, metres.
const SHIFT: f32 = 0.03;
/// The spine and the chest lean this far over the standing leg, degrees.
const LEAN: [(&str, f32); 2] = [("spine", 3.), ("chest", 2.)];
/// Arms spread for balance: the one over the raised leg and the other, degrees from where they hang.
const SPREAD: [f32; 2] = [55., 40.];
/// An arm spread for balance stays this far below level, degrees.
const BELOW_LEVEL: f32 = 8.;
/// The forearms come forwards by this much, degrees.
const ELBOW: f32 = 28.;
const ARMS: [[&str; 3]; 2] = [
    ["leftUpperArm", "leftLowerArm", "leftHand"],
    ["rightUpperArm", "rightLowerArm", "rightHand"],
];

fn smooth(t: f32) -> f32 {
    let t = t.clamp(0., 1.);
    t * t * (3. - 2. * t)
}

fn position(m: Mat4) -> Vec3 {
    m.w_axis.truncate()
}

impl Rig {
    pub(super) fn step(&self, local: &mut [Trs], world: &mut Vec<Mat4>, state: &crate::Companion) {
        let depth = state.step_depth();
        let Some(&hips) = self.bones.get("hips").filter(|_| depth > 0.) else { return };
        let forward = Quat::from_rotation_y(-std::f32::consts::PI * state.turn_fraction()) * Vec3::Z;
        let stride = -0.24 * depth * forward;
        let dip = 0.026 * (std::f32::consts::PI * depth).sin().powi(2);
        let feet = LEGS.map(|[thigh, knee, ankle, _]| {
            let ankle = *self.bones.get(ankle)?;
            Some(([*self.bones.get(thigh)?, *self.bones.get(knee)?, ankle], world[ankle]))
        });
        let parent = self.parents[hips].map_or(self.basis, |i| world[i]);
        local[hips].t += parent.inverse().transform_vector3((stride - Vec3::Y * dip) / self.scale);
        *world = self.world(local);
        if depth >= 1. { return }
        for (side, foot) in feet.into_iter().enumerate() {
            let Some((chain, planted)) = foot else { continue };
            let (rise, offset) = state.step_offset(if side == 0 { 1. } else { -1. });
            let goal = position(planted) + (stride + forward * offset + Vec3::Y * rise) / self.scale;
            self.solve_leg_end(local, world, chain, goal, forward);
            let delta = super::hands::rotation(planted) * super::hands::rotation(world[chain[2]]).inverse();
            world_delta(self, local, world, chain[2], delta);
            *world = self.world(local);
        }
    }
    fn foot_chain(&self, side: usize) -> Option<([usize; 3], Option<usize>)> {
        let [thigh, knee, ankle, toes] = LEGS[side].map(|bone| self.bones.get(bone).copied());
        Some(([thigh?, knee?, ankle?], toes))
    }

    /// Ankle and toes of each foot in the space the model is drawn in, with the length of the leg.
    pub(super) fn foot_segments(&self, world: &[Mat4]) -> [Option<(Vec3, Vec3, f32)>; 2] {
        let normalize = |p: Vec3| (p - self.center) * self.scale;
        [0, 1].map(|side| {
            let ([thigh, knee, ankle], toes) = self.foot_chain(side)?;
            let (thigh, knee, ankle) = (position(world[thigh]), position(world[knee]), position(world[ankle]));
            let toes = toes.map_or(ankle + Vec3::new(0., -0.02, 0.09), |b| position(world[b]));
            let length = thigh.distance(knee) + knee.distance(ankle);
            (length > 1e-5 && toes.distance_squared(ankle) > 1e-10)
                .then(|| (normalize(ankle), normalize(toes), length * self.scale))
        })
    }

    /// Turns the thigh and the shin of `chain` so that the ankle comes to `ankle`.
    /// The knee opens towards `pole`. The foot keeps its angle to the shin.
    fn place_ankle(&self, local: &mut [Trs], world: &mut Vec<Mat4>, chain: [usize; 3], ankle: Vec3, pole: Vec3) {
        let [thigh, knee, foot] = chain;
        let hip = position(world[thigh]);
        let upper = hip.distance(position(world[knee]));
        let lower = position(world[knee]).distance(position(world[foot]));
        if upper < 1e-5 || lower < 1e-5 {
            return;
        }
        let closed = (upper * upper + lower * lower - 2. * upper * lower * KNEE_CLOSED.to_radians().cos())
            .max(0.)
            .sqrt();
        let Some(along) = (ankle - hip).try_normalize() else { return };
        let max_reach = (upper + lower) * 0.999;
        let min_reach = closed.min(max_reach).max(1e-5);
        let reach = hip.distance(ankle).clamp(min_reach, max_reach);
        let ankle = hip + along * reach;
        let run = (upper * upper - lower * lower + reach * reach) / (2. * reach);
        let rise = (upper * upper - run * run).max(0.).sqrt();
        let side = (pole - along * pole.dot(along)).try_normalize().unwrap_or_else(|| along.any_orthonormal_vector());
        let bend = hip + along * run + side * rise;
        // The thigh swings to the knee.
        if let (Some(from), Some(to)) = ((position(world[knee]) - hip).try_normalize(), (bend - hip).try_normalize()) {
            world_delta(self, local, world, thigh, Quat::from_rotation_arc(from, to));
            *world = self.world(local);
        }
        // Then it turns about its length until the shin can reach the ankle by folding alone.
        let axis = (position(world[knee]) - hip).try_normalize().unwrap_or(along);
        let across = |v: Vec3| v - axis * v.dot(axis);
        let now = across(position(world[foot]) - position(world[knee]));
        let wanted = across(ankle - position(world[knee]));
        if now.length() > upper * 0.02 && wanted.length() > upper * 0.02 {
            let angle = now.angle_between(wanted) * now.cross(wanted).dot(axis).signum();
            let limit = TWIST.to_radians();
            world_delta(self, local, world, thigh, Quat::from_axis_angle(axis, angle.clamp(-limit, limit)));
            *world = self.world(local);
        }
        let joint = position(world[knee]);
        if let (Some(from), Some(to)) = ((position(world[foot]) - joint).try_normalize(), (ankle - joint).try_normalize()) {
            world_delta(self, local, world, knee, Quat::from_rotation_arc(from, to));
            *world = self.world(local);
        }
    }

    /// Standing on one leg: the trunk leans over it and the arms spread, the wider the higher
    /// the other foot is. `outward` points to the side of the raised leg.
    fn keep_balance(&self, local: &mut [Trs], world: &mut Vec<Mat4>, side: usize, outward: Vec3, forward: Vec3, amount: f32) {
        if amount <= 0. {
            return;
        }
        let up = Vec3::Y;
        // A turn about `axis` that carries `from` towards `to`.
        let towards = |axis: Vec3, from: Vec3, to: Vec3, angle: f32| {
            Quat::from_axis_angle(axis, angle * axis.cross(from).dot(to).signum())
        };
        for (bone, degrees) in LEAN {
            if let Some(&bone) = self.bones.get(bone) {
                world_delta(self, local, world, bone, towards(forward, up, -outward, degrees.to_radians() * amount));
                *world = self.world(local);
            }
        }
        for (arm, names) in ARMS.iter().enumerate() {
            let [Some(&upper), Some(&lower), Some(&hand)] = names.map(|name| self.bones.get(name)) else { continue };
            let away = if arm == side { outward } else { -outward };
            let Some(hanging) = (position(world[lower]) - position(world[upper])).try_normalize() else { continue };
            let raised = hanging.angle_between(-up);
            let room = ((90. - BELOW_LEVEL).to_radians() - raised).max(0.);
            let spread = (SPREAD[usize::from(arm != side)].to_radians() * amount).min(room);
            world_delta(self, local, world, upper, towards(forward, hanging, away, spread));
            *world = self.world(local);
            let Some(forearm) = (position(world[hand]) - position(world[lower])).try_normalize() else { continue };
            let Some(hinge) = forearm.cross(forward).try_normalize() else { continue };
            world_delta(self, local, world, lower, towards(hinge, forearm, forward, ELBOW.to_radians() * amount));
            *world = self.world(local);
        }
    }

    pub(super) fn lift_foot(
        &self,
        local: &mut [Trs],
        world: &mut Vec<Mat4>,
        grip: FootGrip,
        target: Vec3,
    ) {
        let side = usize::from(grip.target == Target::RightFoot);
        let (Some((raised, raised_toes)), Some((support, support_toes)), Some(&pelvis)) =
            (self.foot_chain(side), self.foot_chain(1 - side), self.bones.get("hips"))
        else {
            return;
        };
        let engage = smooth(grip.engage);
        if engage <= 0. || self.scale <= 0. {
            return;
        }
        let planted = position(world[support[2]]);
        let ground = position(world[raised[2]]).y.min(planted.y);
        let leg = position(world[raised[0]]).distance(position(world[raised[1]]))
            + position(world[raised[1]]).distance(position(world[raised[2]]));
        // The body's own directions: up, out to the side of the raised leg and forwards.
        let up = Vec3::Y;
        let flat = |v: Vec3| (v - up * v.dot(up)).try_normalize();
        let Some(outward) = flat(position(world[raised[0]]) - position(world[support[0]])) else { return };
        let toes = support_toes.and_then(|b| flat(position(world[b]) - position(world[support[2]])));
        let forward = toes
            .and_then(|toes| (toes - outward * toes.dot(outward)).try_normalize())
            .unwrap_or_else(|| if side == 0 { up.cross(outward) } else { outward.cross(up) });
        // Where the hand wants the point of the foot it took.
        let raised_tip = raised_toes
            .map_or(position(world[raised[2]]) + forward * 0.09, |b| position(world[b]));
        let held = position(world[raised[2]]).lerp(raised_tip, grip.fraction.clamp(0., 1.));
        let mut goal = held.lerp(target / self.scale + self.center, engage);
        goal.y = goal.y.max(ground);
        // The hips lean over the standing foot as the other one leaves the ground.
        let height = ((goal.y - ground) / (leg * 0.5).max(1e-5)).clamp(0., 1.);
        let lean = -outward * (SHIFT / self.scale) * smooth(height) * engage;
        let parent = self.parents[pelvis].map_or(self.basis, |p| world[p]);
        local[pelvis].t += parent.inverse().transform_vector3(lean);
        *world = self.world(local);
        self.place_ankle(local, world, support, planted, forward);
        // The foot turns with the shin, so its offset from the ankle settles in a couple of rounds.
        for _ in 0..2 {
            let ankle_now = position(world[raised[2]]);
            let tip_now = raised_toes.map_or(ankle_now + forward * 0.09, |b| position(world[b]));
            let offset = ankle_now.lerp(tip_now, grip.fraction.clamp(0., 1.)) - ankle_now;
            let hip = position(world[raised[0]]);
            let wanted = goal - offset - hip;
            let Some(mut along) = wanted.try_normalize() else { return };
            // Keep the thigh inside what a hip allows.
            let (x, y, z) = (along.dot(outward), along.dot(up), along.dot(forward));
            let tilt = (-y).clamp(-1., 1.).acos();
            let level = Vec3::new(x, 0., z).try_normalize().unwrap_or(Vec3::Z);
            let widest = (if level.x >= 0. { OUTWARD } else { INWARD } * level.x * level.x
                + if level.z >= 0. { FORWARD } else { BACKWARD } * level.z * level.z)
                .to_radians();
            if tilt > widest {
                along = -up * widest.cos() + (outward * level.x + forward * level.z) * widest.sin();
            }
            // A knee points ahead; under a leg raised to the front it points up.
            let pole = forward + up * 2. * along.dot(forward).max(0.);
            self.place_ankle(local, world, raised, hip + along * wanted.length(), pole);
        }
        self.keep_balance(local, world, side, outward, forward, smooth(height) * engage);
    }
}
