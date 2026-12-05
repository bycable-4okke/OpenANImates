//! Holding her by a hand or a foot. The arm follows the pointer without passing through the body,
//! the collarbone and the chest give way, the release is eased, and tugs and swings are told
//! apart. A held foot is lifted while she balances on the other leg.
//!
//! The solver works on any humanoid rig. Its numbers are in a mirrored copy of the rig's space
//! (her left at −x, facing +z): `mv` and `mq` cross between the two.
use super::{hands::rotation, Rig, Trs};
use crate::Target;
use glam::{Mat3, Mat4, Quat, Vec2, Vec3};

const TRANSITION_MS: u64 = 320;
const ACT_TRANSITION_MS: u64 = 260;
const DANCE_TRANSITION_MS: u64 = 460;
/// The elbow opens no further than this and folds no further than this, degrees.
const BEND: (f32, f32) = (8., 122.);

fn mv(v: Vec3) -> Vec3 {
    Vec3::new(-v.x, v.y, v.z)
}
fn mq(q: Quat) -> Quat {
    Quat::from_xyzw(q.x, -q.y, -q.z, q.w)
}
fn smooth(t: f32) -> f32 {
    let t = t.clamp(0., 1.);
    t * t * (3. - 2. * t)
}
fn smoother(t: f32) -> f32 {
    let t = t.clamp(0., 1.);
    t * t * t * (t * (t * 6. - 15.) + 10.)
}
fn towards(from: f32, to: f32, step: f32) -> f32 {
    if (to - from).abs() <= step { to } else { from + (to - from).signum() * step }
}
fn on_plane(v: Vec3, normal: Vec3) -> Vec3 {
    v - normal * (v.dot(normal) / normal.length_squared().max(1e-12))
}
fn turn(degrees: f32, axis: Vec3) -> Quat {
    axis.try_normalize().map_or(Quat::IDENTITY, |axis| Quat::from_axis_angle(axis, degrees.to_radians()))
}
fn arc(from: Vec3, to: Vec3) -> Quat {
    match (from.try_normalize(), to.try_normalize()) {
        (Some(from), Some(to)) => Quat::from_rotation_arc(from, to),
        _ => Quat::IDENTITY,
    }
}
/// The angle from one direction to another about an axis, degrees.
fn signed_angle(from: Vec3, to: Vec3, axis: Vec3) -> f32 {
    let angle = match (from.try_normalize(), to.try_normalize()) {
        (Some(from), Some(to)) => from.angle_between(to).to_degrees(),
        _ => 0.,
    };
    if axis.dot(from.cross(to)) < 0. { -angle } else { angle }
}
/// A rotation that points +z along `forward` and keeps +y towards `up`.
fn look(forward: Vec3, up: Vec3) -> Quat {
    let Some(z) = forward.try_normalize() else { return Quat::IDENTITY };
    let x = up.cross(z).try_normalize().unwrap_or_else(|| z.any_orthonormal_vector());
    Quat::from_mat3(&Mat3::from_cols(x, z.cross(x), z)).normalize()
}
/// Past its last tenth the depth approaches the limit without reaching it.
fn limit_depth(distance: f32, limit: f32) -> f32 {
    let band = 0.08 * limit;
    let excess = distance - (limit - band);
    if excess <= 0. { distance } else { limit - band * band / (band + excess) }
}

/// The view, in the mirrored space: an orthographic camera.
#[derive(Clone, Copy)]
struct Camera {
    right: Vec3,
    up: Vec3,
    forward: Vec3,
}
impl Camera {
    fn new(rotation: Quat) -> Self {
        let back = rotation.inverse();
        Self { right: mv(back * Vec3::X), up: mv(back * Vec3::Y), forward: mv(back * Vec3::NEG_Z) }
    }
    fn screen(&self, point: Vec3) -> Vec2 {
        Vec2::new(point.dot(self.right), point.dot(self.up))
    }
    fn depth(&self, point: Vec3) -> f32 {
        point.dot(self.forward)
    }
    fn point(&self, screen: Vec2, depth: f32) -> Vec3 {
        self.right * screen.x + self.up * screen.y + self.forward * depth
    }
    /// The nearest place on screen the arm can reach from the shoulder.
    fn reachable(&self, screen: Vec2, shoulder: Vec3, radius: f32) -> Vec2 {
        let centre = self.screen(shoulder);
        let miss = screen - centre;
        if miss.length_squared() <= radius * radius { screen } else { centre + miss.normalize() * radius }
    }
}

/// The posed skeleton, read and written in the mirrored space.
struct Pose<'a> {
    rig: &'a Rig,
    local: &'a mut [Trs],
    world: &'a mut Vec<Mat4>,
}
impl Pose<'_> {
    fn position(&self, bone: usize) -> Vec3 {
        mv(self.world[bone].w_axis.truncate())
    }
    fn rotation(&self, bone: usize) -> Quat {
        mq(rotation(self.world[bone]))
    }
    fn parent_rotation(&self, bone: usize) -> Quat {
        mq(rotation(self.rig.parents[bone].map_or(self.rig.basis, |parent| self.world[parent])))
    }
    fn local_rotation(&self, bone: usize) -> Quat {
        mq(self.local[bone].r)
    }
    fn set_local(&mut self, bone: usize, rotation: Quat) {
        self.local[bone].r = mq(rotation).normalize();
        *self.world = self.rig.world(self.local);
    }
    fn set_world(&mut self, bone: usize, rotation: Quat) {
        self.set_local(bone, self.parent_rotation(bone).inverse() * rotation);
    }
    fn shift(&mut self, bone: usize, by: Vec3) {
        let parent = self.rig.parents[bone].map_or(self.rig.basis, |parent| self.world[parent]);
        self.local[bone].t += parent.inverse().transform_vector3(mv(by));
        *self.world = self.rig.world(self.local);
    }
}

#[derive(Clone, Copy)]
struct Arm {
    clavicle: Option<usize>,
    upper: usize,
    fore: usize,
    wrist: usize,
    knuckle: Option<usize>,
}
#[derive(Clone, Copy)]
struct Body {
    left: usize,
    right: usize,
    chest: usize,
    head: usize,
    pelvis: usize,
}

fn bind(rig: &Rig, left: bool) -> Option<(Arm, Option<Body>)> {
    let side = if left { "left" } else { "right" };
    let bone = |name: &str| rig.bones.get(name).copied();
    let upper = bone(&format!("{side}UpperArm"))?;
    let arm = Arm {
        clavicle: bone(&format!("{side}Shoulder")).filter(|&clavicle| rig.parents[upper] == Some(clavicle)),
        upper,
        fore: bone(&format!("{side}LowerArm"))?,
        wrist: bone(&format!("{side}Hand"))?,
        knuckle: bone(&format!("{side}MiddleProximal")),
    };
    let body = (|| {
        Some(Body {
            left: bone("leftUpperArm")?,
            right: bone("rightUpperArm")?,
            chest: bone("upperChest").or_else(|| bone("chest"))?,
            head: bone("head")?,
            pelvis: bone("hips")?,
        })
    })();
    Some((arm, body))
}

/// The axis the elbow folds about, in the upper arm's frame: folding brings the forearm forwards.
fn elbow_hinge(rest: &[Mat4], arm: Arm, body: Option<Body>) -> Vec3 {
    let place = |bone: usize| mv(rest[bone].w_axis.truncate());
    let up = body.and_then(|body| (place(body.chest) - place(body.pelvis)).try_normalize()).unwrap_or(Vec3::Y);
    let forward = body
        .and_then(|body| (place(body.right) - place(body.left)).cross(up).try_normalize())
        .unwrap_or(Vec3::Z);
    let along = (place(arm.fore) - place(arm.upper)).try_normalize().unwrap_or(Vec3::X);
    mq(rotation(rest[arm.upper])).inverse() * along.cross(forward).try_normalize().unwrap_or(up)
}

/// Her body's own frame: +x to her right, +y along the spine, +z the way she faces.
fn body_frame(pose: &Pose, body: Option<Body>) -> Quat {
    let fallback = mq(rotation(pose.rig.basis));
    let Some(body) = body else { return fallback };
    let Some(up) = (pose.position(body.chest) - pose.position(body.pelvis)).try_normalize() else { return fallback };
    let forward = (pose.position(body.right) - pose.position(body.left)).cross(up);
    if forward.length_squared() > 1e-8 { look(forward, up) } else { fallback }
}

fn body_frame_from_mats(mats: &[Mat4], basis: Mat4, body: Option<Body>) -> Quat {
    let fallback = mq(rotation(basis));
    let Some(body) = body else { return fallback };
    let place = |bone: usize| mv(mats[bone].w_axis.truncate());
    let Some(up) = (place(body.chest) - place(body.pelvis)).try_normalize() else { return fallback };
    let forward = (place(body.right) - place(body.left)).cross(up);
    if forward.length_squared() > 1e-8 { look(forward, up) } else { fallback }
}

/// Pushout vector keeping `point` outside capsule `(a..b, r_a..r_b)` in body-frame coordinates,
/// biasing the exit toward `prefer` (front/outward) so arms glide outside the chest instead of behind it.
fn capsule_pushout(point: Vec3, a: Vec3, b: Vec3, r_a: f32, r_b: f32, prefer: Vec3) -> Vec3 {
    let ab = b - a;
    let l2 = ab.length_squared();
    let t = if l2 > 1e-10 { ((point - a).dot(ab) / l2).clamp(0., 1.) } else { 0. };
    let centre = a + ab * t;
    let radius = r_a + (r_b - r_a) * t;
    let off = point - centre;
    let dist = off.length();
    if dist >= radius {
        return Vec3::ZERO;
    }
    let mut dir = if dist > 1e-5 { off / dist } else { prefer };
    if dir.dot(prefer) < 0.15 {
        dir = (dir + prefer * 0.85).try_normalize().unwrap_or(prefer);
    }
    dir * (radius - dist)
}

/// What her face and the event log should make of the hold.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(in crate::ui) enum Mood {
    Attentive,
    Wary,
    Startled,
    Angry,
    Playful,
    Puzzled,
    Relaxing,
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub(in crate::ui) enum Event {
    Press,
    Click,
    Move,
    Tug,
    Swing,
    Release,
    BreakFree,
    Mood(Mood),
}

/// Finds sudden pulls in the pointer's travel, measured in arm lengths.
#[derive(Clone, Copy, Default)]
struct Detector {
    average: Vec2,
    valid: bool,
    fast: bool,
}
impl Detector {
    /// Returns whether this step is a pulse, and whether it turned back on the recent motion.
    fn observe(&mut self, travel: Vec2, dt: f32) -> (bool, bool) {
        if dt <= 0. || dt > 0.105 {
            *self = Self::default();
            return (false, false);
        }
        let velocity = travel / dt;
        let direction = velocity.normalize_or_zero();
        let reversed = self.valid && self.average.dot(direction) < -1.;
        let speed = velocity.length();
        let pulse = self.valid && speed > 2.4 && (!self.fast || reversed) && (velocity - self.average).dot(direction) > 1.3;
        self.average = if self.valid { self.average.lerp(velocity, 1. - (-dt / 0.06).exp()) } else { velocity };
        self.fast = speed > if self.fast { 1.4 } else { 2.4 };
        self.valid = true;
        (pulse, reversed)
    }
}

fn twist_fwd_center(side: f32) -> Vec3 {
    Vec3::new(side * 0.65, 0.15, 0.74).normalize()
}

struct Held {
    left: bool,
    arm: Arm,
    body: Option<Body>,
    /// The elbow's hinge and the forearm's straight pose, both in the upper arm's frame.
    hinge: Vec3,
    fore_rest: Quat,
    /// Neutral A-pose orientation transported to the forward center in `body_frame`.
    apose_upper_in_frame: Quat,
    /// How far above level the collarbone sits at rest, degrees.
    clavicle_rest: f32,
    contact_local: Vec3,
    screen_offset: Vec2,
    press: Vec2,
    previous: Vec2,
    depth: f32,
    grab_radius_sq: f32,
    arm_length: f32,
    shoulder_span: f32,
    depth_side: f32,
    attention: f32,
    next_move: f64,
    next_tug: f64,
    since: f64,
    last_contact: Vec3,
    last_reach: f32,
    last_bend: f32,
    press_travel_sq: f32,
    detector: Detector,
    still_since: f64,
    still_pointer: Vec2,
    still_contact: Vec2,
    last_turn: f64,
    last_turn_point: Vec2,
    last_pull: Vec2,
    pull_peak: f32,
    returned: bool,
    path: [Vec2; 7],
    path_end: usize,
    path_count: usize,
    turns: u32,
    tugs: u32,
    mood: Mood,
    upper_written: Quat,
}

/// What the window tells the hold before a frame is posed.
#[derive(Clone, Copy)]
pub(in crate::ui) struct Input {
    /// The view's rotation.
    pub rotation: Quat,
    /// Screen pixels per unit of the rig's space.
    pub pixels: f32,
    pub now_ms: u64,
}

#[derive(Default)]
pub(in crate::ui) struct Grab {
    shown: Vec<Trs>,
    shown_weights: Vec<Vec<f32>>,
    transition_from: Vec<Trs>,
    transition_weights: Vec<Vec<f32>>,
    transition_at: u64,
    transition_ms: u64,
    layers: Option<(Option<usize>, Option<usize>, bool, bool, bool, bool, Option<Target>)>,
    sample_ms: Option<u64>,
    held: Option<Held>,
    pressed: bool,
    last: Option<f64>,
    last_tug: Option<f64>,
    input: Option<Input>,
    events: Vec<Event>,
    /// Both palms as last posed: the wrist, the knuckle and the forearm's length, left then right.
    palms: [Option<(Vec3, Vec3, f32)>; 2],
    stand: Option<Stand>,
    /// The snap of the fingers that changes an outfit: its time and when the hand starts down.
    snap: Option<(f32, f32)>,
    /// Both feet as last posed: the ankle, the ball and the leg's length, left then right.
    soles: [Option<(Vec3, Vec3, f32)>; 2],
    /// Seconds into the spraying of the hair, while it lasts.
    paint: Option<f32>,
}

/// The spray can in the hand, in the rig's space.
#[derive(Clone)]
pub(in crate::ui) struct Can {
    pub position: Vec3,
    pub rotation: Quat,
    /// How far the button is pressed, 0..1.
    pub press: f32,
    /// The drops of the mist, while it is sprayed.
    pub drops: Vec<Vec3>,
}
/// The can's radius, the height of its button at rest and the button's own height.
pub(in crate::ui) const CAN: (f32, f32, f32) = (0.0275, 0.069, 0.014);
/// The spraying lasts this long and the hair begins taking its colour this far into it, seconds.
pub(in crate::ui) const PAINT: (f32, f32) = (1.35, 0.48);

/// Bring the pad of a two-link digit to `target`, each joint turning no more than its limit.
#[allow(clippy::too_many_arguments)]
fn place_pad(pose: &mut Pose, root: usize, hinge: usize, tip: impl Fn(&Pose) -> Vec3, target: Vec3, pole: Vec3, weight: f32, limits: (f32, f32)) {
    let start = pose.position(root);
    let first = start.distance(pose.position(hinge));
    let last = pose.position(hinge).distance(tip(pose));
    let line = target - start;
    if first < 0.0001 || last < 0.0001 || line.length_squared() < 1e-8 {
        return;
    }
    let axis = line.normalize();
    let distance = line.length().clamp((first - last).abs() + 0.00001, first + last - 0.00001);
    let along = (first * first - last * last + distance * distance) / (2. * distance);
    let bend = on_plane(pole, axis).normalize_or_zero();
    let knuckle = axis * along + bend * (first * first - along * along).max(0.).sqrt();
    let swing = |pose: &mut Pose, joint: usize, from: Vec3, to: Vec3, limit: f32| {
        let turned = at_most(arc(from, to), limit);
        pose.set_world(joint, Quat::IDENTITY.slerp(turned, weight) * pose.rotation(joint));
    };
    let from = pose.position(hinge) - start;
    swing(pose, root, from, knuckle, limits.0);
    let from = tip(pose) - pose.position(hinge);
    let to = start + axis * distance - pose.position(hinge);
    swing(pose, hinge, from, to, limits.1);
}

/// Bring the hand to `target` with the given rotation, the elbow towards `pole`.
#[allow(clippy::too_many_arguments)]
fn place_arm(pose: &mut Pose, [upper, elbow, wrist]: [usize; 3], target: Vec3, hand: Quat, offset: Vec3, pole: Vec3, reach: f32) {
    let goal = pose.position(wrist).lerp(target - hand * offset, reach);
    let a = pose.position(upper).distance(pose.position(elbow));
    let b = pose.position(elbow).distance(pose.position(wrist));
    let ray = goal - pose.position(upper);
    if ray.length_squared() < 1e-8 || a.min(b) < 0.001 {
        return;
    }
    let axis = ray.normalize();
    let d = ray.length().clamp((a - b).abs() + 0.001, a + b - 0.001);
    let along = (a * a - b * b + d * d) / (2. * d);
    let pole = on_plane(pole, axis).normalize_or_zero();
    let bend = pose.position(upper) + axis * along + pole * (a * a - along * along).max(0.).sqrt();
    // The pole is blended from the animated elbow: the idle pose is kept on the way up and down.
    let turned = arc(pose.position(elbow) - pose.position(upper), bend - pose.position(upper));
    pose.set_world(upper, Quat::IDENTITY.slerp(turned, reach) * pose.rotation(upper));
    let turned = arc(pose.position(wrist) - pose.position(elbow), pose.position(upper) + axis * d - pose.position(elbow));
    pose.set_world(elbow, Quat::IDENTITY.slerp(turned, reach) * pose.rotation(elbow));
    pose.set_world(wrist, hand);
}

impl Grab {
    pub(super) fn transition(
        &mut self,
        local: &mut [Trs],
        weights: &mut [Vec<f32>],
        state: &crate::Companion,
        motion: Option<usize>,
        clip: Option<usize>,
        act: bool,
        sample_ms: Option<u64>,
        warmup: bool,
        limb: Option<Target>,
    ) -> bool {
        let resumed = motion.is_none() && clip.is_none() && !act
            && self.sample_ms.zip(sample_ms).is_some_and(|(old, new)| new.saturating_sub(old) > 500);
        self.sample_ms = sample_ms;
        let lift = matches!(state.activity(), crate::Activity::Lift(_));
        let layers = (motion, clip, act, sample_ms.is_some(), warmup, lift, limb);
        if let Some(previous) = self.layers.replace(layers) {
            if previous != layers || resumed {
                if !self.shown.is_empty() {
                    let lift_start = !previous.5 && layers.5 && previous.0 == layers.0
                        && previous.1 == layers.1 && previous.2 == layers.2 && previous.6 == layers.6;
                    if !lift_start {
                        self.transition_from.clone_from(&self.shown);
                        self.transition_weights.clone_from(&self.shown_weights);
                        self.transition_at = state.now();
                        let dance_change = previous.0 != layers.0 || previous.1 != layers.1;
                        let act_change = previous.2 != layers.2;
                        self.transition_ms = if dance_change {
                            DANCE_TRANSITION_MS
                        } else if act_change {
                            ACT_TRANSITION_MS
                        } else {
                            TRANSITION_MS
                        };
                    }
                }
            }
        }
        let duration = self.transition_ms.max(ACT_TRANSITION_MS);
        let age = state.now().saturating_sub(self.transition_at);
        if age >= duration || self.transition_from.len() != local.len() {
            self.transition_from.clear();
            self.transition_weights.clear();
        } else {
            let t = age as f32 / duration as f32;
            let weight = smoother(t);
            for (next, from) in local.iter_mut().zip(&self.transition_from) {
                next.t = from.t.lerp(next.t, weight);
                next.r = from.r.slerp(next.r, weight);
                next.s = from.s.lerp(next.s, weight);
            }
            for (next, from) in weights.iter_mut().zip(&self.transition_weights) {
                for (n, f) in next.iter_mut().zip(from) {
                    *n = *f + (*n - *f) * weight;
                }
            }
        }
        !self.transition_from.is_empty()
    }

    pub(super) fn remember_pose(&mut self, local: &[Trs], weights: &[Vec<f32>]) {
        local.clone_into(&mut self.shown);
        weights.clone_into(&mut self.shown_weights);
    }

    pub(super) fn remember(&mut self, rig: &Rig, local: &[Trs], weights: &[Vec<f32>], world: &[Mat4]) {
        self.remember_pose(local, weights);
        let pos = |bone: usize| mv(world[bone].w_axis.truncate());
        self.palms = [true, false].map(|left| {
            let (arm, _) = bind(rig, left)?;
            let wrist = pos(arm.wrist);
            Some((wrist, arm.knuckle.map_or(wrist, pos), pos(arm.fore).distance(wrist)))
        });
        self.soles = [true, false].map(|left| {
            let leg = Leg::bind(rig, left)?;
            let ankle = pos(leg.foot);
            let ball = leg.ball.map_or(ankle + Vec3::new(0., -0.02, 0.09), pos);
            Some((ankle, ball, pos(leg.hip).distance(pos(leg.knee)) + pos(leg.knee).distance(ankle)))
        });
    }

    pub fn set(&mut self, input: Input) {
        self.input = Some(input);
    }
    /// The arm is still being moved or let go.
    pub fn active(&self) -> bool {
        self.held.is_some() || self.stand.is_some() || self.snap.is_some() || !self.transition_from.is_empty()
    }
    pub(super) fn holding_hand(&self, left: bool) -> bool {
        self.held.as_ref().is_some_and(|h| h.left == left)
    }
    /// The hand under the pointer: along the palm as well as at the wrist, whatever covers it. Its
    /// reach follows the size of the model and of the view.
    pub fn pick(&self, point: Vec3, rotation: Quat, pixels: f32) -> Option<Target> {
        let camera = Camera::new(rotation);
        let mouse = camera.screen(mv(point));
        let gap = |palm: Option<(Vec3, Vec3, f32)>| {
            let (wrist, end, forearm) = palm?;
            let from = camera.screen(wrist);
            let segment = camera.screen(end) - from;
            let along = ((mouse - from).dot(segment) / segment.length_squared().max(1e-9)).clamp(0., 1.);
            let gap = mouse.distance(from + along * segment);
            (gap <= (3. / pixels.max(1e-6)).max(0.15 * forearm)).then_some((gap, camera.depth(wrist.lerp(end, along))))
        };
        match (gap(self.palms[0]), gap(self.palms[1])) {
            (Some(left), Some(right)) => {
                // Equally near: the one closer to the viewer.
                let left_wins = if (left.0 - right.0).abs() * pixels < 1. { left.1 <= right.1 } else { left.0 < right.0 };
                return Some(if left_wins { Target::LeftHand } else { Target::RightHand });
            }
            (Some(_), None) => return Some(Target::LeftHand),
            (None, Some(_)) => return Some(Target::RightHand),
            (None, None) => {}
        }
        // Then a foot, from the ankle to the ball.
        let sole = |index: usize| sole_gap(&camera, mouse, pixels, self.soles[index]);
        match (sole(0), sole(1)) {
            (Some(left), Some(right)) => {
                let left_wins = if left.0 == right.0 { left.2 < right.2 } else { left.0 < right.0 };
                Some(if left_wins { Target::LeftFoot } else { Target::RightFoot })
            }
            (Some(_), None) => Some(Target::LeftFoot),
            (None, Some(_)) => Some(Target::RightFoot),
            (None, None) => None,
        }
    }
    pub fn events(&mut self) -> std::vec::Drain<'_, Event> {
        self.events.drain(..)
    }

    /// Pose the held arm. `pointer` is the hand under the pointer and the pointer's place in the
    /// rig's space, while the button is down.
    pub(super) fn update(&mut self, rig: &Rig, local: &mut [Trs], world: &mut Vec<Mat4>, pointer: Option<(Target, Vec3)>) {
        let Some(input) = self.input else { return };
        let now = input.now_ms as f64 / 1000.;
        let dt = self.last.map_or(0., |last| (now - last) as f32).clamp(0., 0.1);
        self.last = Some(now);
        let down = pointer.is_some();
        let began = down && !self.pressed;
        self.pressed = down;
        let camera = Camera::new(input.rotation);
        let mut pose = Pose { rig, local, world };
        let foot = pointer.filter(|(target, _)| matches!(target, Target::LeftFoot | Target::RightFoot));
        let pointer = pointer.filter(|(target, _)| matches!(target, Target::LeftHand | Target::RightHand));
        if self.held.is_none() && (foot.is_some() || self.stand.is_some()) {
            self.stand(&mut pose, &camera, foot.map(|(target, point)| (target, camera.screen(mv(point)))), began, dt, input.pixels);
        } else if foot.is_none() {
            self.stand = None;
        }
        let mouse = pointer.map(|(_, point)| camera.screen(mv(point)));
        if let (true, None, Some((target, _)), Some(mouse)) = (began, &self.held, pointer, mouse) {
            self.begin(&pose, &camera, target, mouse, now);
        }
        let Some(held) = &mut self.held else { return };
        let pixel = 1. / input.pixels.max(1e-6);
        let Some(mouse) = mouse else {
            let click = now - held.since <= 0.25 && held.press_travel_sq <= 64. * pixel * pixel;
            self.events.extend([Event::Release, Event::Mood(Mood::Relaxing)]);
            if click {
                self.events.push(Event::Click);
            }
            // The release transition starts at the last complete pose, including the wrist and torso.
            self.held = None;
            return;
        };
        let arm = held.arm;
        let upper_base = pose.local_rotation(arm.upper);
        let fore_base = pose.local_rotation(arm.fore);
        let delta = mouse - held.previous;
        held.press_travel_sq = held.press_travel_sq.max((mouse - held.press).length_squared());
        let target = mouse + held.screen_offset;
        let travel = camera.point(target, held.depth) - camera.point(target - delta, held.depth);
        held.attention = towards(held.attention, 1., dt * 5.);
        pose_chest(&mut pose, held.body, held.last_contact, held.attention);
        let frame = body_frame(&pose, held.body);
        let engage = smooth((now - held.since) as f32 / 0.08);
        if engage > 0. {
            solve(held, &mut pose, &camera, target, frame, engage, dt, fore_base);
            if raise_clavicle(held, &mut pose, frame, engage) {
                pose.set_local(arm.upper, upper_base);
                pose.set_local(arm.fore, fore_base);
                solve(held, &mut pose, &camera, target, frame, engage, dt, fore_base);
            }
        }
        let contact = pose.position(arm.wrist) + pose.rotation(arm.wrist) * held.contact_local;
        react(held, &mut self.events, &mut self.last_tug, &pose, &camera, contact, travel, mouse, delta, now, dt, input.pixels);
        held.previous = mouse;
        held.last_contact = contact;
        held.upper_written = pose.local_rotation(arm.upper);
        if held.tugs >= 3 {
            self.events.extend([Event::Release, Event::BreakFree]);
            self.held = None;
        }
    }

    fn begin(&mut self, pose: &Pose, camera: &Camera, target: Target, mouse: Vec2, now: f64) {
        let left = target == Target::LeftHand;
        let Some((arm, body)) = bind(pose.rig, left) else { return };
        // The hand is held where the pointer falls along the palm.
        let wrist = pose.position(arm.wrist);
        let end = arm.knuckle.map_or(wrist, |knuckle| pose.position(knuckle));
        let segment = camera.screen(end) - camera.screen(wrist);
        let along = ((mouse - camera.screen(wrist)).dot(segment) / segment.length_squared().max(1e-9)).clamp(0., 1.);
        let point = wrist.lerp(end, along);
        let shoulder = pose.position(arm.upper);
        let elbow = pose.position(arm.fore);
        let arm_length = (shoulder.distance(elbow) + elbow.distance(point)).max(0.001);
        // The hinge, neutral A-pose center, and collarbone rest come from the rig's rest pose.
        let rest = pose.rig.world(&pose.rig.rest);
        let place = |bone: usize| mv(rest[bone].w_axis.truncate());
        let rest_up = body.and_then(|body| (place(body.chest) - place(body.pelvis)).try_normalize()).unwrap_or(Vec3::Y);
        let fallback_hinge = elbow_hinge(&rest, arm, body);
        let side = if left { -1. } else { 1. };
        let rest_frame = body_frame_from_mats(&rest, pose.rig.basis, body);
        let rest_upper_in_frame = rest_frame.inverse() * mq(rotation(rest[arm.upper]));
        let rest_upper_dir = (rest_frame.inverse() * (place(arm.fore) - place(arm.upper)))
            .try_normalize()
            .unwrap_or(Vec3::X * side);
        let apose_dir = Vec3::new(side * 0.707, -0.707, 0.12).normalize();
        let fwd_center = twist_fwd_center(side);
        let apose_upper_in_frame =
            (arc(apose_dir, fwd_center) * arc(rest_upper_dir, apose_dir) * rest_upper_in_frame).normalize();
        let clavicle_rest = arm.clavicle.map_or(0., |clavicle| {
            90. - (place(arm.upper) - place(clavicle)).angle_between(rest_up).to_degrees()
        });
        let frame = body_frame(pose, body);
        let ray = camera.forward;
        let outside = frame * Vec3::new(if left { -1. } else { 1. }, 0., 1.);
        let screen = camera.screen(point);
        let upper_written = pose.local_rotation(arm.upper);
        let still_contact = screen / arm_length;
        let mood = if self.last_tug.is_some_and(|at| now - at < 2.) { Mood::Wary } else { Mood::Attentive };
        self.events.extend([Event::Press, Event::Mood(mood)]);
        let rest_upper_rot = mq(rotation(rest[arm.upper]));
        let rest_fore_rot = mq(rotation(rest[arm.fore]));
        let rest_upper_vec = rest_upper_rot.inverse() * (place(arm.fore) - place(arm.upper));
        let rest_fore_vec = rest_upper_rot.inverse() * (place(arm.wrist) - place(arm.fore));
        let measured_elbow = rest_upper_vec.try_normalize().zip(rest_fore_vec.try_normalize()).and_then(|(u, f)| {
            let axis = u.cross(f);
            let rest_bend = axis.length().atan2(u.dot(f)).to_degrees();
            if rest_bend < 3. {
                return None;
            }
            let hinge = axis.try_normalize()?;
            // Preserve the forward-fold convention, flipping the signed bend with the axis.
            Some(if hinge.dot(fallback_hinge) < 0. { (-hinge, -rest_bend) } else { (hinge, rest_bend) })
        });
        let (hinge, rest_elbow_bend) = measured_elbow.unwrap_or_else(|| {
            // Nearly straight arms don't define a reliable bend plane; keep the VRM behavior.
            let bend = signed_angle(
                on_plane(rest_upper_vec, fallback_hinge),
                on_plane(rest_fore_vec, fallback_hinge),
                fallback_hinge,
            );
            (fallback_hinge, bend)
        });
        // Straighten `fore_rest` in upper-arm space (`U0^-1 * F0`) so `bend = 0°` means a truly
        // straight elbow even on bent A-pose rigs with intermediate `.001` split segments.
        let fore_rest = (turn(-rest_elbow_bend, hinge) * (rest_upper_rot.inverse() * rest_fore_rot)).normalize();
        let mut held = Held {
            left,
            arm,
            body,
            hinge,
            fore_rest,
            apose_upper_in_frame,
            clavicle_rest,
            contact_local: pose.rotation(arm.wrist).inverse() * (point - wrist),
            screen_offset: screen - mouse,
            press: mouse,
            previous: mouse,
            depth: camera.depth(point),
            grab_radius_sq: on_plane((point - shoulder) / arm_length, ray).length_squared(),
            arm_length,
            shoulder_span: body.map_or(0., |body| pose.position(body.left).distance(pose.position(body.right)) / arm_length),
            depth_side: if ray.dot(outside) < 0. { -1. } else { 1. },
            attention: 0.,
            next_move: now,
            next_tug: now,
            since: now,
            last_contact: point,
            last_reach: point.distance(shoulder),
            last_bend: 0.,
            press_travel_sq: 0.,
            detector: Detector::default(),
            still_since: now,
            still_pointer: mouse,
            still_contact,
            last_turn: now,
            last_turn_point: Vec2::ZERO,
            last_pull: Vec2::ZERO,
            pull_peak: 0.,
            returned: false,
            path: [still_contact; 7],
            path_end: 0,
            path_count: 1,
            turns: 0,
            tugs: 0,
            mood,
            upper_written,
        };
        held.last_bend = elbow_angle(&held, pose);
        self.held = Some(held);
    }

}

fn elbow_angle(held: &Held, pose: &Pose) -> f32 {
    let (upper, fore, wrist) = (pose.position(held.arm.upper), pose.position(held.arm.fore), pose.position(held.arm.wrist));
    match ((fore - upper).try_normalize(), (wrist - fore).try_normalize()) {
        (Some(a), Some(b)) => a.angle_between(b).to_degrees(),
        _ => 0.,
    }
}

/// The chest turns a little towards the held hand.
fn pose_chest(pose: &mut Pose, body: Option<Body>, contact: Vec3, weight: f32) {
    let Some(body) = body else { return };
    let frame = body_frame(pose, Some(body));
    let local = frame.inverse() * (contact - pose.position(body.head));
    let yaw = local.x.atan2(local.z.max(0.10)).to_degrees().clamp(-55., 55.);
    let pitch = (-local.y.atan2(Vec2::new(local.x, local.z).length().max(0.10))).to_degrees().clamp(-30., 55.);
    let aim = frame
        * Quat::from_rotation_y((yaw * weight).to_radians())
        * Quat::from_rotation_x((pitch * weight).to_radians())
        * frame.inverse();
    pose.set_world(body.chest, Quat::IDENTITY.slerp(aim, 0.22) * pose.rotation(body.chest));
}

/// The collarbone rises with the upper arm and protracts slightly forward when crossing the chest.
/// Returns whether it moved.
fn raise_clavicle(held: &Held, pose: &mut Pose, frame: Quat, engage: f32) -> bool {
    let Some(clavicle) = held.arm.clavicle else { return false };
    let Some(humerus) = (pose.position(held.arm.fore) - pose.position(held.arm.upper)).try_normalize() else { return false };
    let up = frame * Vec3::Y;
    let front = frame * Vec3::Z;
    let mut moved = false;

    // Combine humerus and wrist elevation so bent-elbow lifts also trigger scapulohumeral elevation.
    let hand_dir = (pose.position(held.arm.wrist) - pose.position(held.arm.upper))
        .try_normalize()
        .unwrap_or(humerus);
    let hum_elev = 90. - humerus.angle_between(up).to_degrees();
    let hand_elev = 90. - hand_dir.angle_between(up).to_degrees();
    let elevation = hum_elev.max(hand_elev * 0.75);
    if elevation > -45. {
        let span = pose.position(held.arm.upper) - pose.position(clavicle);
        let axis = span.cross(up);
        if axis.length_squared() >= 1e-10 {
            // Anatomical scapulohumeral 2:1 rhythm (~9.4° at 90°, ~21° at 120°, ~29° at 145°, 32° overhead).
            let lift = 32. * smooth((elevation + 45.) / 125.);
            let current = 90. - span.angle_between(up).to_degrees();
            let extra = (held.clavicle_rest + lift - current).clamp(0., 38.) * engage;
            if extra > 0.01 {
                pose.set_world(clavicle, turn(extra, axis) * pose.rotation(clavicle));
                moved = true;
            }
        }
    }

    // When the arm moves forward (toward the face) or crosses in front of the chest, protract
    // the collarbone horizontally (yaw about `up`) so it never tilts an elevated clavicle downward.
    let side = if held.left { -1. } else { 1. };
    let local_humerus = frame.inverse() * humerus;
    let cross = ((-side * local_humerus.x).max(0.) * 0.85 + (local_humerus.z - 0.15).max(0.) * 0.65).clamp(0., 1.);
    if cross > 0.05 {
        let span = on_plane(pose.position(held.arm.upper) - pose.position(clavicle), up);
        let axis = span.cross(front);
        if axis.length_squared() >= 1e-10 {
            let protract = 10. * smooth((cross - 0.05) / 0.65) * engage;
            if protract > 0.01 {
                pose.set_world(clavicle, turn(protract, axis) * pose.rotation(clavicle));
                moved = true;
            }
        }
    }
    moved
}

#[allow(clippy::too_many_arguments)]
fn solve(held: &mut Held, pose: &mut Pose, camera: &Camera, screen: Vec2, frame: Quat, engage: f32, dt: f32, fore_base: Quat) {
    let arm = held.arm;
    let shoulder = pose.position(arm.upper);
    let length = held.arm_length;
    let target = camera.point(camera.reachable(screen, shoulder, length), held.depth);
    let ray = camera.forward;
    let upper_rotation = pose.rotation(arm.upper);
    let upper = upper_rotation.inverse() * (pose.position(arm.fore) - shoulder);
    let contact = pose.position(arm.wrist) + pose.rotation(arm.wrist) * held.contact_local;
    let palm_local = pose.rotation(arm.fore).inverse() * (contact - pose.position(arm.fore));
    // With a straight elbow the palm lies here in the upper arm's frame.
    let palm = held.fore_rest * palm_local;
    let hinge = held.hinge;
    let (upper_flat, palm_flat) = (on_plane(upper, hinge), on_plane(palm, hinge));
    let (a, b) = (upper_flat.length(), palm_flat.length());
    if a.min(b) < 0.0001 {
        return;
    }
    let side = if held.left { -1. } else { 1. };
    let back = frame.inverse();
    let mut local = back * (target - shoulder) / length;
    let local_ray = back * ray;
    // Borrow depth from inward pointer travel. The bounded slope leaves room for the elbow to flex.
    let ray_radius_sq = on_plane(local, local_ray).length_squared();
    local += local_ray * (0.4 * local_ray.z * (held.grab_radius_sq - ray_radius_sq.min(1.)));
    let mut outward = side * local.x;
    // Softly saturate extreme cross-body reach past the opposite shoulder.
    if outward < 0. {
        let cross_cap = (held.shoulder_span + 0.16).clamp(0.45, 0.68);
        let band = 0.22 * cross_cap;
        let excess = -outward - (cross_cap - band);
        if excess > 0. {
            outward = -(cross_cap - band * band / (band + excess));
            local.x = side * outward;
        }
    }

    // Build real torso and head capsules in `frame` space (metres relative to shoulder) so neither
    // the hand nor the elbow/forearm can enter the chest, belly, neck, or head on any avatar.
    let capsules: Vec<(Vec3, Vec3, f32, f32)> = if let Some(b) = held.body {
        let to_f = |bone: usize| back * (pose.position(bone) - shoulder);
        let p_pelvis = to_f(b.pelvis);
        let p_chest = to_f(b.chest);
        let p_head = to_f(b.head);
        let span = pose.position(b.left).distance(pose.position(b.right)).max(0.14);
        vec![
            (
                p_pelvis - Vec3::Y * (0.06 * span),
                p_chest + Vec3::Y * (0.22 * span) + Vec3::Z * (0.06 * span),
                0.50 * span,
                0.45 * span,
            ),
            (
                p_head - Vec3::Y * (0.12 * span),
                p_head + Vec3::Y * (0.55 * span),
                0.44 * span,
                0.44 * span,
            ),
        ]
    } else {
        Vec::new()
    };
    let prefer_front = Vec3::new(side * 0.42, 0., 0.91).normalize();
    let body_push = |pt_m: Vec3, pad: f32| -> Vec3 {
        let mut total = Vec3::ZERO;
        for &(ca, cb, ra, rb) in &capsules {
            let p = capsule_pushout(pt_m + total, ca, cb, ra + pad, rb + pad, prefer_front);
            total += p;
        }
        total
    };

    local *= length;
    let escape = local_ray * held.depth_side;
    let hand_push = body_push(local, 0.036 * length);
    if hand_push.length_squared() > 1e-8 {
        // Prefer stepping along the camera ray out in front of the torso so screen tracking stays exact.
        let z_need = hand_push.z.max(0.);
        if z_need > 1e-4 && escape.z > 0.25 {
            local += escape * (z_need / escape.z);
        }
        let rem = body_push(local, 0.032 * length);
        local += rem;
    }

    let mut along = local.dot(local_ray);
    let mut across = local - along * local_ray;
    let mut across_length = across.length();
    let palm_angle = signed_angle(upper_flat, palm_flat, hinge);
    let radius = (upper + turn((-palm_angle).clamp(BEND.0, BEND.1), hinge) * palm).length();
    let folded = (upper + turn(BEND.1, hinge) * palm).length();
    if outward < 0.12 && escape.z > 0.2 {
        let front_reserve = (local.z.max(0.)).min(0.65 * radius);
        let max_across = (radius * radius - front_reserve * front_reserve).max(0.25 * radius * radius).sqrt();
        if across_length > max_across && across_length > 1e-5 {
            across *= max_across / across_length;
            across_length = max_across;
        }
    }
    let band = 0.04 * radius;
    let remaining = ((radius - across_length) / band).clamp(0., 1.);
    let fitted = if across_length <= radius - band {
        across_length
    } else {
        radius - band * remaining * remaining * (2. - remaining)
    };
    let budget = (radius * radius - fitted * fitted).max(0.).sqrt();
    let near = folded - fitted * fitted / (2. * folded.max(0.0001));
    let mut preferred = held.depth_side * along;
    let gap = preferred - near;
    let blend = 0.02 * length;
    preferred = 0.5 * (preferred + near + (gap * gap + blend * blend).sqrt());
    let desired = if preferred < 0. { -1. } else { 1. } * limit_depth(preferred.abs(), budget);
    let previous = held.depth_side * (held.last_contact - shoulder).dot(ray);
    let lowest = (-budget).max(near.min(budget));
    along = held.depth_side * towards(previous, desired, 2.5 * length * dt).clamp(lowest, budget.max(lowest));
    local = across * (fitted / across_length.max(0.00001)) + local_ray * along;
    let rem_push = body_push(local, 0.028 * length);
    if rem_push.length_squared() > 1e-8 {
        local = (local + rem_push).clamp_length_max(radius);
    }

    let Some(direction) = local.try_normalize() else { return };
    let axial = (upper + palm).dot(hinge);
    let distance = local.length();
    let cos_bend = (distance * distance - axial * axial - a * a - b * b) / (2. * a * b);
    let bend = cos_bend.clamp(-1., 1.).acos().to_degrees() - palm_angle;
    let flexed_in_upper = (turn(bend.clamp(BEND.0, BEND.1), hinge) * held.fore_rest).normalize();
    // Convert from upper-arm space to the forearm's ACTUAL parent space (`P_fore`), preserving exact
    // elbow hinge alignment even when a Rigify `.001` segment sits between `upper` and `fore`.
    let k_parent = (pose.rotation(arm.upper).inverse() * pose.parent_rotation(arm.fore)).normalize();
    let flexed_local = (k_parent.inverse() * flexed_in_upper).normalize();
    let fore = if engage < 1. { fore_base.slerp(flexed_local, engage).normalize() } else { flexed_local };
    pose.set_local(arm.fore, fore);
    let end = upper + (k_parent * fore) * palm_local;

    // Singularity-free anatomical elbow pole: outward/down/back when hanging, smoothly rotating
    // outward/forward when lifting overhead or reaching across the chest.
    let up_w = ((direction.y + 0.15) / 0.85).clamp(0., 1.);
    let cross_w = ((-side * direction.x + 0.15) / 0.85).clamp(0., 1.);
    let mut pole = Vec3::new(
        side * (0.75 + 0.45 * cross_w),
        -0.80 + 0.30 * up_w,
        -0.35 + 0.65 * up_w + 0.30 * cross_w,
    )
    .normalize();

    let prev_upper_in_frame = (frame.inverse() * pose.rotation(arm.upper)).normalize();
    let solve_for_pole = |p: Vec3| -> Quat {
        let up_v = p.cross(direction);
        if up_v.length_squared() < 1e-8 {
            // Keep aiming `end` onto `direction` continuously via shortest arc from previous orientation
            if let Some(cur_end) = (prev_upper_in_frame * end).try_normalize() {
                return (Quat::from_rotation_arc(cur_end, direction) * prev_upper_in_frame).normalize();
            }
            return held.apose_upper_in_frame;
        }
        (look(direction, up_v) * look(end, hinge).inverse()).normalize()
    };
    let mut solved_local = solve_for_pole(pole);

    // Keep elbow and forearm outside torso capsules by rolling the arm plane outward around `direction`.
    for _ in 0..3 {
        let elbow_m = solved_local * upper;
        let mid_fore_m = elbow_m.lerp(local, 0.5);
        let push = body_push(elbow_m, 0.026 * length) + body_push(mid_fore_m, 0.020 * length) * 0.6;
        if push.length_squared() < 1e-8 {
            break;
        }
        let roll_push = on_plane(push, direction);
        if roll_push.length_squared() > 1e-8 {
            pole = (pole + roll_push.normalize() * (push.length() / (0.06 * length)).clamp(0.25, 1.4))
                .try_normalize()
                .unwrap_or(pole);
            solved_local = solve_for_pole(pole);
        }
    }

    // Measure axial twist from the forward center, moving the arc's antipode behind the
    // shoulder instead of overhead, where a direct arc from the A-pose can flip.
    let fwd_center = twist_fwd_center(side);
    let hum_normal = upper.cross(hinge).normalize_or_zero();
    let measure_twist = |q_loc: Quat| -> f32 {
        let hum_dir = (q_loc * upper).normalize_or_zero();
        let zero_twist = arc(fwd_center, hum_dir) * held.apose_upper_in_frame;
        signed_angle(zero_twist * hum_normal, q_loc * hum_normal, hum_dir)
    };
    let twist = measure_twist(solved_local);
    let clamped = twist.clamp(-28., 32.);
    if (twist - clamped).abs() > 0.5 {
        let hum_dir = (solved_local * upper).normalize_or_zero();
        let align = direction.dot(hum_dir).max(0.45);
        let full_corr = ((clamped - twist) / align).clamp(-120., 120.);
        let orig_push = body_push(solved_local * upper, 0.008 * length).length();
        let push_limit = orig_push + 0.006 * length;
        // Apply the largest fraction of the roll clamp that keeps the elbow out of the torso/head;
        // if all candidates exceed `push_limit`, fall back to the smallest-excess (tie-broken by
        // lowest twist) valid candidate so twist is never left completely unclamped.
        let mut applied = false;
        let mut fallback: Option<(f32, f32, Quat)> = None;
        for frac in [1.0_f32, 0.75, 0.5, 0.3, 0.15] {
            let cand = (turn(full_corr * frac, direction) * solved_local).normalize();
            let cand_twist = measure_twist(cand).abs();
            if cand_twist < twist.abs() {
                let push = body_push(cand * upper, 0.008 * length).length();
                if push <= push_limit {
                    solved_local = cand;
                    applied = true;
                    break;
                }
                let better = fallback.is_none_or(|(best_push, best_twist, _)| {
                    push < best_push - 1e-5
                        || ((push - best_push).abs() <= 1e-5 && cand_twist < best_twist)
                });
                if better {
                    fallback = Some((push, cand_twist, cand));
                }
            }
        }
        if !applied {
            if let Some((best_push, _, cand)) = fallback {
                if best_push <= push_limit + 0.012 * length {
                    solved_local = cand;
                }
            }
        }
    }

    let mut solved = (frame * solved_local).normalize();
    let axis = frame * direction;
    if engage < 1. {
        let aimed = arc(upper_rotation * end, axis) * upper_rotation;
        solved = aimed.slerp(solved, engage).normalize();
    } else {
        let normal = end.cross(hinge).normalize_or_zero();
        let mut last = pose.parent_rotation(arm.upper) * held.upper_written;
        last = arc(last * end, axis) * last;
        let step = signed_angle(last * normal, solved * normal, axis);
        solved = (turn(step.clamp(-360. * dt, 360. * dt), axis) * last).normalize();
    }
    pose.set_world(arm.upper, solved);
}

#[allow(clippy::too_many_arguments)]
fn react(
    held: &mut Held, events: &mut Vec<Event>, last_tug: &mut Option<f64>, pose: &Pose, camera: &Camera,
    contact: Vec3, travel: Vec3, mouse: Vec2, screen_travel: Vec2, now: f64, dt: f32, pixels: f32,
) {
    let length = held.arm_length;
    let unit = (length * dt).max(0.0001);
    let velocity = travel / unit;
    let speed = velocity.length();
    let direction = velocity.normalize_or_zero();
    let hand_speed = (contact - held.last_contact).dot(direction) / unit;
    let reach = pose.position(held.arm.upper).distance(contact);
    let bend = elbow_angle(held, pose);
    let (pulse, reversal) = held.detector.observe(screen_travel / length, dt);
    let extending = (reach - held.last_reach) / unit > 0.55;
    let opening = bend - held.last_bend <= 35. * dt;
    let point = camera.screen(contact) / length;
    let since_tug = last_tug.map_or(f64::INFINITY, |at| now - at);
    let in_series = held.tugs > 0 && since_tug < 3.0;
    let pull = screen_travel.normalize_or_zero();
    if in_series {
        let along = point.dot(held.last_pull);
        held.pull_peak = held.pull_peak.max(along);
        if held.pull_peak - along >= 0.07 {
            held.returned = true;
        }
    }
    // Even a sharp reversal of the pointer only pulls her if the contact follows the same way.
    let tug = pulse && now >= held.next_tug && now - held.since > 0.14 && hand_speed > 1. && opening
        && (extending || reversal)
        && (!in_series || held.returned || pull.dot(held.last_pull) < -0.5);
    fn mood(held: &mut Held, events: &mut Vec<Event>, mood: Mood) {
        if held.mood != mood {
            held.mood = mood;
            events.push(Event::Mood(mood));
        }
    }
    if tug {
        held.tugs = if in_series { held.tugs + 1 } else { 1 };
        held.last_pull = pull;
        held.pull_peak = point.dot(pull);
        held.returned = false;
        *last_tug = Some(now);
        held.next_tug = now + 0.42;
        held.next_move = now + 0.35;
        events.push(Event::Tug);
        // Build annoyance progressively: first tug makes her wary, repeated tugs trigger anger.
        mood(held, events, if held.tugs >= 2 { Mood::Angry } else { Mood::Wary });
    } else if speed > 0.3 && hand_speed > 0.15 && now >= held.next_move {
        events.push(Event::Move);
        held.next_move = now + 0.30;
    }
    held.last_reach = reach;
    held.last_bend = bend;
    let dead_zone = (3. / (length * pixels).max(1e-6)).max(0.025);
    let moved = (mouse - held.still_pointer).length() >= dead_zone * length;
    if moved {
        held.still_since = now;
        held.still_pointer = mouse;
    }
    let idle = now - held.still_since;
    let reacting = last_tug.is_some_and(|at| now - at < 2.6);
    if reacting || idle > 0.7 {
        reset_swing(held, point, now);
    } else if moved && (point - held.still_contact).length_squared() >= dead_zone * dead_zone {
        observe_swing(held, point, now);
        held.still_contact = point;
    }
    let playing = held.turns >= 2 && now - held.last_turn < 1.6;
    if !reacting {
        let next = if playing { Mood::Playful } else if idle >= 4. { Mood::Puzzled } else { Mood::Attentive };
        if next != held.mood {
            if playing {
                events.push(Event::Swing);
            }
            mood(held, events, next);
        }
    }
}

fn reset_swing(held: &mut Held, point: Vec2, now: f64) {
    held.turns = 0;
    held.path_end = 0;
    held.path_count = 1;
    held.path[0] = point;
    held.last_turn = now;
}

/// Count the turns of a to-and-fro stroke: the path out and the path back lie close together.
fn observe_swing(held: &mut Held, point: Vec2, now: f64) {
    const SPACING: f32 = 0.035;
    if point.distance(held.path[held.path_end]) > 0.45 {
        reset_swing(held, point, now);
        return;
    }
    while point.distance(held.path[held.path_end]) >= SPACING {
        let from = held.path[held.path_end];
        let sample = from + (point - from).normalize() * SPACING;
        let size = held.path.len();
        held.path_end = (held.path_end + 1) % size;
        held.path[held.path_end] = sample;
        held.path_count = (held.path_count + 1).min(size);
        if held.path_count < size || now - held.last_turn < 0.16 {
            continue;
        }
        let back = |steps: usize| held.path[(held.path_end + size - steps) % size];
        let tip = back(3);
        if tip.distance(back(6)) < 0.075
            || back(6).distance(sample) > 0.045
            || back(5).distance(back(1)) > 0.045
            || back(4).distance(back(2)) > 0.045
        {
            continue;
        }
        if now - held.last_turn > 1.6 {
            held.turns = 0;
        }
        if held.turns > 0 && tip.distance(held.last_turn_point) < 0.14 {
            continue;
        }
        held.turns += 1;
        held.last_turn_point = tip;
        held.last_turn = now;
    }
}

fn inverse_lerp(from: f32, to: f32, value: f32) -> f32 {
    if (to - from).abs() < 1e-9 { 0. } else { ((value - from) / (to - from)).clamp(0., 1.) }
}

/// How far the pointer is from a foot, how far along the sole, and the foot's depth.
fn sole_gap(camera: &Camera, mouse: Vec2, pixels: f32, sole: Option<(Vec3, Vec3, f32)>) -> Option<(f32, f32, f32)> {
    let (ankle, ball, length) = sole?;
    let from = camera.screen(ankle);
    let line = camera.screen(ball) - from;
    let raw_along = (mouse - from).dot(line) / line.length_squared().max(1e-9);
    let clamped = raw_along.clamp(-0.25, 1.15);
    let distance = mouse.distance(from + clamped * line);
    (distance <= (3. / pixels.max(1e-6)).max(0.115 * length)).then_some((distance, raw_along.clamp(0., 1.), camera.depth(ankle)))
}

#[derive(Clone, Copy)]
struct Leg {
    hip: usize,
    knee: usize,
    foot: usize,
    ball: Option<usize>,
    /// The thigh and the shin as they were taken, against a frame along each with the knee's hinge.
    thigh_basis: Quat,
    calf_basis: Quat,
    ankle_local: Quat,
    hinge_in_foot: Vec3,
    toe_at_press: Vec3,
    toe_local: Vec3,
}
impl Leg {
    fn bind(rig: &Rig, left: bool) -> Option<Self> {
        let side = if left { "left" } else { "right" };
        let bone = |name: &str| rig.bones.get(&format!("{side}{name}")).copied();
        Some(Self {
            hip: bone("UpperLeg")?,
            knee: bone("LowerLeg")?,
            foot: bone("Foot")?,
            ball: bone("Toes"),
            thigh_basis: Quat::IDENTITY,
            calf_basis: Quat::IDENTITY,
            ankle_local: Quat::IDENTITY,
            hinge_in_foot: Vec3::X,
            toe_at_press: Vec3::Z,
            toe_local: Vec3::new(0., -0.02, 0.09),
        })
    }
    fn ball_pos(&self, pose: &Pose) -> Vec3 {
        self.ball.map_or_else(
            || pose.position(self.foot) + pose.rotation(self.foot) * self.toe_local,
            |ball| pose.position(ball),
        )
    }
    fn length(&self, pose: &Pose) -> f32 {
        pose.position(self.hip).distance(pose.position(self.knee)) + pose.position(self.knee).distance(pose.position(self.foot))
    }
    fn capture(&mut self, rig: &Rig, rest: &[Mat4], forward: Vec3) {
        let pos = |bone: usize| mv(rest[bone].w_axis.truncate());
        let rot = |bone: usize| mq(rotation(rest[bone]));
        let thigh = pos(self.knee) - pos(self.hip);
        let calf = pos(self.foot) - pos(self.knee);
        let lateral = Vec3::NEG_Y.cross(forward).normalize_or_zero();
        let mut hinge = thigh.normalize_or_zero().cross(calf.normalize_or_zero());
        if hinge.dot(lateral).abs() < 0.25 {
            hinge = lateral;
        } else if hinge.dot(lateral) < 0. {
            hinge = -hinge;
        }
        self.thigh_basis = rot(self.hip).inverse() * look(thigh, hinge);
        self.calf_basis = rot(self.knee).inverse() * look(calf, hinge);
        self.ankle_local = mq(rig.rest[self.foot].r);
        if self.ball.is_none() {
            let synthetic = (forward * 0.09 - Vec3::Y * 0.02).normalize_or_zero() * 0.09;
            self.toe_local = rot(self.foot).inverse() * synthetic;
        }
        let ball = self.ball.map_or_else(
            || pos(self.foot) + rot(self.foot) * self.toe_local,
            pos,
        );
        self.toe_at_press = (ball - pos(self.foot)).normalize_or_zero();
        self.hinge_in_foot = rot(self.foot).inverse()
            * self.toe_at_press.cross(-calf.normalize_or_zero()).normalize_or_zero();
    }
    /// Bring the ankle to `target`: the hip opens sideways, then the leg folds in its own plane.
    fn lift(&self, pose: &mut Pose, target: Vec3, forward: Vec3, outside: Vec3, weight: f32, height: f32) {
        let hip = pose.position(self.hip);
        let thigh_length = pose.position(self.knee).distance(hip);
        let shin_length = pose.position(self.foot).distance(pose.position(self.knee));
        if thigh_length.min(shin_length) < 0.0001 {
            return;
        }
        let length = thigh_length + shin_length;
        let mut delta = target - hip;
        let side = delta.dot(outside);
        delta += outside * (-0.06 * length - side).max(0.);
        let reach_away = side.max(delta.dot(forward)) / length;
        delta.y = delta.y.min(length * (-0.20 + 0.28 * inverse_lerp(0.12, 0.55, reach_away)));
        // Turn out a little on a side lift. Both segments share a hinge in this anatomical plane.
        let turnout = 0.32 * inverse_lerp(0.05, 0.7, side / length);
        let front = (forward + outside * turnout).normalize_or_zero();
        let lateral = on_plane(outside, front).normalize_or_zero();
        let abduction = delta.dot(lateral).atan2((0.05 * length).max(-delta.y)).to_degrees().clamp(-8., 76.);
        let spread = (abduction / 76.).clamp(0., 1.);
        let angle = abduction.to_radians();
        let down = Vec3::NEG_Y * angle.cos() + lateral * angle.sin();
        let ahead = delta.dot(front).max(0.06 * length * height);
        let below = delta.dot(down);
        let cos_bend = (ahead * ahead + below * below - thigh_length * thigh_length - shin_length * shin_length)
            / (2. * thigh_length * shin_length);
        let bend = cos_bend.clamp(-1., 1.).acos().min((123. - 35. * spread).to_radians());
        let flex = (ahead.atan2(below) + (shin_length * bend.sin()).atan2(thigh_length + shin_length * bend.cos()))
            .clamp((-18f32).to_radians(), (93. - 28. * spread).to_radians());
        let hinge = down.cross(front);
        let thigh = down * flex.cos() + front * flex.sin();
        let calf = down * (flex - bend).cos() + front * (flex - bend).sin();
        pose.set_world(self.hip, pose.rotation(self.hip).slerp(look(thigh, hinge) * self.thigh_basis.inverse(), weight));
        pose.set_world(self.knee, pose.rotation(self.knee).slerp(look(calf, hinge) * self.calf_basis.inverse(), weight));
        // The ankle follows the solved shin, with a small pitch about its own transverse axis.
        pose.set_local(self.foot, pose.local_rotation(self.foot).slerp(self.ankle_local, weight));
        let axis = pose.rotation(self.foot) * self.hinge_in_foot;
        let toe = on_plane(self.ball_pos(pose) - pose.position(self.foot), axis);
        let rest_toe = on_plane(self.toe_at_press, axis);
        let pitch = (signed_angle(toe, rest_toe, axis) * 0.35 - 8. * height).clamp(-20., 16.);
        pose.set_world(self.foot, turn(pitch * weight, axis) * pose.rotation(self.foot));
    }
    /// Keep the supporting foot where it stood.
    fn place(&self, pose: &mut Pose, target: Vec3, forward: Vec3, rotation: Quat) {
        let (hip, knee, ankle) = (pose.position(self.hip), pose.position(self.knee), pose.position(self.foot));
        let length = self.length(pose);
        let delta = Some(target - hip).filter(|delta| delta.length_squared() >= 1e-8).unwrap_or(Vec3::NEG_Y);
        let target = hip + delta.normalize() * delta.length().clamp(0.32 * length, length);
        let (thigh_length, shin_length) = (hip.distance(knee), knee.distance(ankle));
        if thigh_length < 0.0001 || shin_length < 0.0001 {
            return;
        }
        let mut reach = target - hip;
        let distance = reach.length();
        if distance < 0.0001 {
            return;
        }
        let full = thigh_length + shin_length;
        if distance > full {
            let over = (distance - full).min(0.0002);
            let eased = full + over - over * over / 0.0004;
            reach *= eased / distance;
        }
        let (goal_knee, goal_ankle) = crate::ui::ik::solve_leg(hip, knee, ankle, hip + reach, forward);
        let hip_turn = arc(knee - hip, goal_knee - hip);
        pose.set_world(self.hip, hip_turn * pose.rotation(self.hip));
        let cur_knee = pose.position(self.knee);
        let knee_turn = arc(pose.position(self.foot) - cur_knee, goal_ankle - cur_knee);
        pose.set_world(self.knee, knee_turn * pose.rotation(self.knee));
        pose.set_world(self.foot, rotation);
    }
}

/// Standing on one leg while the other foot is held.
struct Stand {
    raised: Leg,
    support: Leg,
    left: bool,
    body: Body,
    /// Each arm with its elbow's hinge and straight pose, left then right.
    arms: [(Arm, Vec3, Quat); 2],
    start: Vec3,
    planted: Vec3,
    planted_rotation: Quat,
    goal: Vec3,
    contact_local: Vec3,
    offset: Vec2,
    depth: f32,
    engage: f32,
}

impl Grab {
    /// Pose the held foot. `pointer` is the foot and the pointer's place on screen while the
    /// button is down.
    fn stand(&mut self, pose: &mut Pose, camera: &Camera, pointer: Option<(Target, Vec2)>, began: bool, dt: f32, pixels: f32) {
        if let (true, Some((target, mouse))) = (began, pointer) {
            self.stand = Self::begin_stand(pose, camera, target, mouse, pixels);
        }
        let Some(stand) = &mut self.stand else { return };
        let down = pointer.is_some();
        if let Some((_, mouse)) = pointer {
            let length = stand.raised.length(pose);
            let screen = mouse + stand.offset;
            let mut goal = camera.point(screen, stand.depth);
            let (left_leg, right_leg) = if stand.left {
                (stand.raised, stand.support)
            } else {
                (stand.support, stand.raised)
            };
            let body_forward = on_plane(
                pose.position(right_leg.hip) - pose.position(left_leg.hip),
                Vec3::Y,
            )
            .cross(Vec3::Y)
            .normalize_or_zero();
            // A lifted foot comes forward in front of her, including when it started stepped back
            // (such as the right foot in `Idle_Loop`).
            let lift = inverse_lerp(stand.start.y, stand.start.y + length, goal.y);
            let forward_bring = smooth(inverse_lerp(0., 0.16 * length, goal.y - stand.start.y));
            if (-camera.forward).dot(body_forward) > 0.2 {
                let ref_depth = camera
                    .depth(pose.position(stand.raised.hip))
                    .min(camera.depth(stand.planted));
                let behind = (stand.depth - ref_depth).max(0.);
                goal -= camera.forward * (behind * forward_bring + 0.28 * length * lift);
            } else {
                let hip_fwd = pose
                    .position(stand.raised.hip)
                    .dot(body_forward)
                    .max(stand.planted.dot(body_forward));
                let behind = (hip_fwd - stand.start.dot(body_forward)).max(0.);
                goal += body_forward * (behind * forward_bring + 0.28 * length * lift);
            }
            goal.y = goal.y.clamp(stand.start.y, stand.start.y + length * 1.1);
            let alpha = 1. - (-22. * dt.max(0.)).exp();
            stand.goal = stand.goal.lerp(goal, alpha);
        }
        stand.engage = towards(stand.engage, if down { 1. } else { 0. }, dt * if down { 9. } else { 4.5 });
        if !down && stand.engage <= 0. {
            self.stand = None;
            return;
        }
        balance(stand, pose);
    }

    fn begin_stand(pose: &Pose, camera: &Camera, target: Target, mouse: Vec2, pixels: f32) -> Option<Stand> {
        let left = target == Target::LeftFoot;
        let mut raised = Leg::bind(pose.rig, left)?;
        let support = Leg::bind(pose.rig, !left)?;
        let (left_arm, body) = bind(pose.rig, true)?;
        let (right_arm, _) = bind(pose.rig, false)?;
        let body = body?;
        let (left_leg, right_leg) = if left { (raised, support) } else { (support, raised) };
        let rest = pose.rig.world(&pose.rig.rest);
        let rest_pos = |bone: usize| mv(rest[bone].w_axis.truncate());
        let rest_forward = on_plane(rest_pos(right_leg.hip) - rest_pos(left_leg.hip), Vec3::Y)
            .cross(Vec3::Y)
            .normalize_or_zero();
        raised.capture(pose.rig, &rest, rest_forward);
        let (ankle, ball) = (pose.position(raised.foot), raised.ball_pos(pose));
        let along = sole_gap(camera, mouse, pixels, Some((ankle, ball, raised.length(pose)))).map_or(0., |gap| gap.1);
        let start = ankle.lerp(ball, along);
        let arm = |arm: Arm| (arm, elbow_hinge(&rest, arm, Some(body)), mq(pose.rig.rest[arm.fore].r));
        let screen = camera.screen(start);
        Some(Stand {
            raised,
            support,
            left,
            body,
            arms: [arm(left_arm), arm(right_arm)],
            start,
            planted: pose.position(support.foot),
            planted_rotation: pose.rotation(support.foot),
            goal: start,
            contact_local: pose.rotation(raised.foot).inverse() * (start - ankle),
            offset: screen - mouse,
            depth: camera.depth(start),
            engage: 0.,
        })
    }
}

fn balance(stand: &Stand, pose: &mut Pose) {
    let up = Vec3::Y;
    let (left_leg, right_leg) = if stand.left { (stand.raised, stand.support) } else { (stand.support, stand.raised) };
    let side = on_plane(pose.position(right_leg.hip) - pose.position(left_leg.hip), up).normalize_or_zero();
    let forward = side.cross(up).normalize_or_zero();
    let (raised, support, pelvis) = (stand.raised, stand.support, stand.body.pelvis);
    let length = raised.length(pose);
    let lift = smooth((stand.goal.y - stand.start.y) / (0.42 * length));
    let weight = lift * stand.engage;
    let stance = pose.position(support.foot).lerp(stand.planted, stand.engage);
    let stance_rotation = pose.rotation(support.foot).slerp(stand.planted_rotation, stand.engage);
    // The hips move over the standing foot.
    let shift = on_plane(stand.planted - pose.position(pelvis), up);
    pose.shift(pelvis, shift.clamp_length_max(0.32 * length) * weight);
    let outside = if stand.left { -side } else { side };
    let lateral_reach = (stand.goal - stand.start).dot(outside) / length;
    let roll = 11. * smooth(inverse_lerp(0.18, 0.75, lateral_reach)) * weight;
    // A high side lift is shared between the hip and the pelvis before the standing foot is planted.
    pose.set_world(pelvis, turn(roll, outside.cross(up)) * pose.rotation(pelvis));
    let hip_offset = pose.position(support.hip) - stance;
    pose.shift(pelvis, hip_offset.clamp_length_max(support.length(pose)) - hip_offset);
    support.place(pose, stance, forward, stance_rotation);
    let moving = smooth(stand.goal.distance(stand.start) / (0.12 * length)) * stand.engage;
    let bases = [raised.hip, raised.knee, raised.foot].map(|bone| pose.local_rotation(bone));
    let ankle = stand.goal - pose.rotation(raised.foot) * stand.contact_local;
    raised.lift(pose, ankle, forward, outside, moving, lift);
    if stand.contact_local.length_squared() > 0.000001 {
        // The foot has turned: aim the ankle again so the held point stays under the pointer.
        let ankle = stand.goal - pose.rotation(raised.foot) * stand.contact_local;
        for (bone, base) in [raised.hip, raised.knee, raised.foot].into_iter().zip(bases) {
            pose.set_local(bone, base);
        }
        raised.lift(pose, ankle, forward, outside, moving, lift);
    }
    let lean = shift.dot(side) / length.max(0.001);
    let chest = stand.body.chest;
    pose.set_world(chest, turn(-(lean * 32.).clamp(-9., 9.) * weight, forward) * pose.rotation(chest));
    for (index, (arm, hinge, straight)) in stand.arms.into_iter().enumerate() {
        let is_left = index == 0;
        let lifted_side = is_left == stand.left;
        let away = if is_left { -side } else { side };
        let from = pose.position(arm.fore) - pose.position(arm.upper);
        let to = away + forward * 0.23 + up * if lifted_side { -0.32 } else { 0.08 };
        pose.set_world(arm.upper, Quat::IDENTITY.slerp(arc(from, to), weight) * pose.rotation(arm.upper));
        // The arm opposite the lifted foot opens farther as a counterweight.
        let folded = turn(if lifted_side { 48. } else { 22. }, hinge) * straight;
        pose.set_local(arm.fore, pose.local_rotation(arm.fore).slerp(folded, weight));
    }
}

/// The beats of changing an outfit with a snap of the fingers, seconds: the first snap puts the
/// outfit on, the second shows its garments.
pub(in crate::ui) const SNAPS: (f32, f32) = (0.75, 2.05);
/// The hand starts down this long after the final snap, and takes this long to come down.
pub(in crate::ui) const SNAP_LOWER: (f32, f32) = (0.18, 0.62);
const SNAP_RAISE: f32 = 0.52;
const SNAP_FLICK: f32 = 0.075;

/// One finger of the snapping hand: the joint before it, its three joints and its tip.
#[derive(Clone, Copy)]
struct Finger {
    base: usize,
    joints: [usize; 3],
    tip: Option<usize>,
}
impl Finger {
    fn bind(rig: &Rig, names: [&str; 3]) -> Option<Self> {
        let joints = [rig.bones.get(names[0]).copied()?, rig.bones.get(names[1]).copied()?, rig.bones.get(names[2]).copied()?];
        Some(Self {
            base: rig.parents[joints[0]]?,
            joints,
            tip: rig.parents.iter().position(|parent| *parent == Some(joints[2])),
        })
    }
    /// Bind thumb across both VRM 1.0 (Metacarpal/Proximal/Distal) and VRM 0.x (Proximal/Intermediate/Distal).
    fn bind_thumb(rig: &Rig, side: &str) -> Option<Self> {
        let m = format!("{side}ThumbMetacarpal");
        let p = format!("{side}ThumbProximal");
        let i = format!("{side}ThumbIntermediate");
        let d = format!("{side}ThumbDistal");
        Self::bind(rig, [&m, &p, &d]).or_else(|| Self::bind(rig, [&p, &i, &d]))
    }
    /// The five points of the finger, from the joint before it to its tip.
    fn points(&self, pose: &Pose) -> [Vec3; 5] {
        let [a, b, c] = self.joints.map(|joint| pose.position(joint));
        let tip = self.tip.map_or(c + (c - b) * 0.8, |tip| pose.position(tip));
        [pose.position(self.base), a, b, c, tip]
    }
    /// Bend the three joints to the given angles, each measured from the bone before its joint,
    /// about the knuckle line of the hand.
    fn curl(&self, pose: &mut Pose, axis: Vec3, weight: f32, angles: [f32; 3]) {
        for (joint, wanted) in angles.into_iter().enumerate() {
            let points = self.points(pose);
            let bent = signed_angle(points[joint + 1] - points[joint], points[joint + 2] - points[joint + 1], axis);
            let bone = self.joints[joint];
            pose.set_world(bone, turn((wanted - bent) * weight, axis) * pose.rotation(bone));
        }
    }
}

/// A turn no larger than `limit` degrees.
fn at_most(turn: Quat, limit: f32) -> Quat {
    let turn = if turn.w < 0. { -turn } else { turn };
    let (axis, angle) = turn.to_axis_angle();
    Quat::from_axis_angle(axis, angle.min(limit.to_radians()))
}

impl Grab {
    /// Show the snap of the fingers at `time` seconds into the change of an outfit, with the hand
    /// starting down at `lower_from`. `None` ends it.
    pub fn snapping(&mut self, time: Option<(f32, f32)>) {
        self.snap = time;
    }

    /// Spray the hair at `time` seconds into it. `None` ends it.
    pub fn painting(&mut self, time: Option<f32>) {
        self.paint = time;
    }

    /// Raise the right hand with a spray can to the crown and press its button. Gives the can.
    pub(super) fn paint(&self, rig: &Rig, local: &mut [Trs], world: &mut Vec<Mat4>) -> Option<Can> {
        let t = self.paint?;
        let bone = |name: &str| rig.bones.get(name).copied();
        let (head, other, upper, elbow, wrist) =
            (bone("head")?, bone("leftUpperArm")?, bone("rightUpperArm")?, bone("rightLowerArm")?, bone("rightHand")?);
        let finger = |name: &str| {
            Finger::bind(rig, [&format!("right{name}Proximal"), &format!("right{name}Intermediate"), &format!("right{name}Distal")])
        };
        let (index, middle, ring, little) = (finger("Index"), finger("Middle"), finger("Ring"), finger("Little"));
        let thumb = Finger::bind_thumb(rig, "right");
        let mut pose = Pose { rig, local, world };
        let pose = &mut pose;
        let up = Vec3::Y;
        let side = on_plane(pose.position(upper) - pose.position(other), up).try_normalize()?;
        let front = side.cross(up).normalize_or_zero();
        let (radius, rest, height) = CAN;
        let lift = smoother((t - 0.06) / 0.40) * (1. - smoother((t - 0.96) / 0.39));
        let grip = smoother(t / 0.14) * (1. - smoother((t - 1.22) / 0.13));
        let sweep = smoother((t - 0.46) / 0.44);
        let crown_at = pose.position(head) + up * 0.16 + side * 0.055 + front * (0.05 + (-0.025 - 0.05) * sweep);
        let target = pose.position(head) + side * 0.235 + front * 0.10 + up * (0.065 + 0.015 * sweep);
        let preferred = (up - 0.48 * front).normalize();
        let aim = look(crown_at - target, preferred);
        let aim = look(crown_at - (target + aim * (up * rest)), preferred);
        let press = smoother((t - 0.41) / 0.06) * (1. - smoother((t - 0.89) / 0.06));
        let button = Vec3::new(0., rest - 0.004 * press, 0.004);
        let button_top = button + up * (height * 0.5 + 0.002);

        // The cylinder lies against the palm through the whole lift and the way back.
        let knuckle_mid = middle
            .map(|f| pose.position(f.joints[0]))
            .or_else(|| index.zip(little).map(|(i, l)| (pose.position(i.joints[0]) + pose.position(l.joints[0])) * 0.5))
            .unwrap_or_else(|| pose.position(wrist) + (pose.position(wrist) - pose.position(elbow)).normalize_or_zero() * 0.07);
        let along = (knuckle_mid - pose.position(wrist)).normalize_or_zero();
        let radial = index
            .zip(little.or(ring))
            .and_then(|(i, l)| (pose.position(i.joints[0]) - pose.position(l.joints[0])).try_normalize())
            .unwrap_or_else(|| on_plane(front, along).try_normalize().unwrap_or(front));
        let palm = along.cross(radial).try_normalize().unwrap_or(-up);
        let frame = look(palm, radial);
        let centre = knuckle_mid + frame * Vec3::new(0., -0.8 * radius, radius + 0.004);
        let start = pose.rotation(wrist);
        let offset = start.inverse() * (centre - pose.position(wrist));
        let goal = start.slerp(aim * frame.inverse() * start, lift);
        place_arm(pose, [upper, elbow, wrist], target, goal, offset, side * 0.72 - up - front * 0.25, lift);
        let position = pose.position(wrist) + pose.rotation(wrist) * offset;
        let rotation = pose.rotation(wrist) * start.inverse() * frame;
        let (can_right, can_up, can_forward) = (rotation * Vec3::X, rotation * Vec3::Y, rotation * Vec3::Z);
        let curl = -can_up;
        for (i, finger) in [middle, ring, little].into_iter().enumerate() {
            if let Some(finger) = finger {
                let i = (i + 1) as f32;
                finger.curl(pose, curl, grip, [19. + 3. * i, 56. + 3. * i, 44.]);
            }
        }
        if let Some(thumb) = thumb {
            let contact = position - can_right * radius + can_up * (0.55 * radius);
            place_pad(pose, thumb.joints[0], thumb.joints[1], |pose| thumb.points(pose)[4], contact, can_up - can_right, grip, (55., 50.));
        }
        if let Some(index) = index {
            index.curl(pose, curl, grip, [10., 28., 24.]);
            place_pad(pose, index.joints[0], index.joints[1], |pose| index.points(pose)[4], position + rotation * button_top,
                can_up + can_right * 0.7, grip, (75., 85.));
        }

        let mut drops = vec![];
        if (0.46..0.90).contains(&t) {
            let nozzle = position + rotation * (button + Vec3::Z * 0.013);
            let end = nozzle + can_forward * nozzle.distance(crown_at);
            for i in 0..10 {
                let phase = (t * 4.5 + i as f32 * 0.37).rem_euclid(1.);
                let a = i as f32 * 2.4;
                drops.push(mv(nozzle.lerp(end, phase) + (up * a.sin() + front * a.cos()) * (0.022 * phase)));
            }
        }
        Some(Can { position: mv(position), rotation: mq(rotation), press, drops })
    }

    /// Raise the right hand and snap its fingers. Runs after the hands have their own pose.
    pub(super) fn snap(&self, rig: &Rig, local: &mut [Trs], world: &mut Vec<Mat4>) {
        let Some((time, lower_from)) = self.snap else { return };
        let weight = smoother(time / SNAP_RAISE) * (1. - smoother((time - lower_from) / SNAP_LOWER.1));
        if weight <= 0. {
            return;
        }
        let bone = |name: &str| rig.bones.get(name).copied();
        let (Some(other), Some(shoulder), Some(elbow), Some(wrist)) =
            (bone("leftUpperArm"), bone("rightUpperArm"), bone("rightLowerArm"), bone("rightHand"))
        else {
            return;
        };
        let finger = |name: &str| {
            Finger::bind(rig, [&format!("right{name}Proximal"), &format!("right{name}Intermediate"), &format!("right{name}Distal")])
        };
        let (Some(index), Some(middle), Some(ring), Some(little)) = (finger("Index"), finger("Middle"), finger("Ring"), finger("Little")) else {
            return;
        };
        let Some(thumb) = Finger::bind_thumb(rig, "right") else { return };
        let mut pose = Pose { rig, local, world };
        let pose = &mut pose;
        let up = Vec3::Y;
        let Some(across) = (pose.position(shoulder) - pose.position(other)).try_normalize() else { return };
        let forward = across.cross(up).normalize_or_zero();
        let right = up.cross(forward);
        let aim = |pose: &mut Pose, bone: usize, child: Vec3, direction: Vec3| {
            let turned = arc(child - pose.position(bone), direction);
            pose.set_world(bone, Quat::IDENTITY.slerp(turned, weight) * pose.rotation(bone));
        };
        // The hand in front of the right shoulder, fingers up. It is only swung upright: rolling
        // the forearm to turn the palm would fold its skin.
        let child = pose.position(elbow);
        aim(pose, shoulder, child, right * 0.45 - up * 0.8 + forward * 0.4);
        let child = pose.position(wrist);
        aim(pose, elbow, child, up * 0.75 + forward * 0.65);
        let child = pose.position(middle.joints[0]);
        aim(pose, wrist, child, up * 0.95 + forward * 0.2 - right * 0.15);
        let hand_frame = |pose: &Pose| {
            let along = (pose.position(middle.joints[0]) - pose.position(wrist)).normalize_or_zero();
            // Out of the palm of a right hand.
            let palm = (pose.position(little.joints[0]) - pose.position(index.joints[0])).cross(along).normalize_or_zero();
            along.cross(palm).normalize_or_zero()
        };
        // 0: the middle finger pressed against the thumb, 1: it has slipped off into the palm.
        let strike = |beat: f32| smooth((time - beat + SNAP_FLICK) / SNAP_FLICK);
        let two_snaps = lower_from >= SNAPS.1 - SNAP_FLICK;
        let slipped = if two_snaps {
            let reset = smoother((time - SNAPS.0 - 0.20) / 0.50);
            strike(SNAPS.0) * (1. - reset) + strike(SNAPS.1)
        } else {
            strike(SNAPS.0)
        };
        let beat = if two_snaps && time >= SNAPS.1 - SNAP_FLICK { SNAPS.1 } else { SNAPS.0 };
        let recoil = if time >= beat - SNAP_FLICK {
            smooth((time - beat + SNAP_FLICK) / SNAP_FLICK) * (1. - smoother((time - beat) / 0.18))
        } else {
            0.
        };
        let knuckles = hand_frame(pose);
        pose.set_world(wrist, turn(6. * recoil * weight, knuckles) * pose.rotation(wrist));
        let knuckles = hand_frame(pose);
        index.curl(pose, knuckles, weight, [20., 27., 12.]);
        ring.curl(pose, knuckles, weight, [53., 69., 32.]);
        little.curl(pose, knuckles, weight, [58., 73., 36.]);
        middle.curl(pose, knuckles, weight, [38., 54., 25.]);
        // The contact is taken before the middle finger slips. The thumb stays outside its arc.
        let pad = 0.065 * pose.position(wrist).distance(pose.position(middle.joints[0]));
        let radial = (pose.position(index.joints[0]) - pose.position(little.joints[0])).normalize_or_zero();
        let pinch = middle.points(pose)[4] + radial * pad;
        let released = pose.position(index.joints[1]) + radial * pad;
        // The thumb's pad goes to the target: its first two bones are a two-link arm.
        let target = pinch.lerp(released, slipped);
        let [root, hinge, _] = thumb.joints;
        let start = pose.position(root);
        let tip = |pose: &Pose| thumb.points(pose)[4];
        let first = start.distance(pose.position(hinge));
        let last = pose.position(hinge).distance(tip(pose));
        let line = target - start;
        if first >= 0.0001 && last >= 0.0001 && line.length_squared() >= 1e-8 {
            let axis = line.normalize();
            let distance = line.length().clamp((first - last).abs() + 0.00001, first + last - 0.00001);
            let along = (first * first - last * last + distance * distance) / (2. * distance);
            let bend = on_plane(radial, axis).normalize_or_zero();
            let knuckle = axis * along + bend * (first * first - along * along).max(0.).sqrt();
            let swing = |pose: &mut Pose, joint: usize, from: Vec3, to: Vec3, limit: f32| {
                let turned = at_most(arc(from, to), limit);
                pose.set_world(joint, Quat::IDENTITY.slerp(turned, weight) * pose.rotation(joint));
            };
            let from = pose.position(hinge) - start;
            swing(pose, root, from, knuckle, 55.);
            let from = tip(pose) - pose.position(hinge);
            let to = start + axis * distance - pose.position(hinge);
            swing(pose, hinge, from, to, 50.);
        }
        middle.curl(pose, knuckles, weight * slipped, [74., 86., 43.]);
    }
}
