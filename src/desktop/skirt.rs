//! Cloth for skirts and spring chains for bows, ribbons and hair.
//!
//! A skirt is simulated on a sparse set of nodes sampled from its movable vertices. Nodes are
//! tied by distance links, attracted to the skinned shape and kept out of the body colliders.
//! Every movable vertex follows the nodes around it, so the authored shape is reproduced
//! exactly at rest and no loose piece of the mesh can drift away from the cloth.
//!
//! A chain is a tree of bones below a fixed root. Each bone swings like a pendulum about its
//! parent and turns to look at its child.
use super::wardrobe::LegContact;
use glam::{Mat4, Quat, Vec3};
use serde::Deserialize;
use std::collections::{HashMap, HashSet};

/// The step the authored damping refers to, seconds.
const STEP: f32 = 1. / 90.;
/// How many corrections of its angle a line gets in one step: a sheet of cloth and a strand of
/// bones. A package gives the share of the angle one correction restores. Taken once a step the
/// cloth oozes back to its shape like jelly; these counts were set on the stands below, by how
/// soon a shoved cloth is still again. A sheet takes no more than this: restored harder, it is
/// pulled back into a leg that lifts it.
const SHEET_CORRECTIONS: f32 = 1.5;
const STRAND_CORRECTIONS: f32 = 3.;
/// The share of the angle restored in one integration substep.
fn restored(share: f32, corrections: f32) -> f32 { 1. - (1. - share.clamp(0., 1.)).powf(corrections) }
const FREQUENCY: u64 = 60;
const MAX_STEPS: usize = 2;
/// Move the colliders and integrate by half a tick so a lifting thigh stays under the hem.
const SUBSTEPS: usize = 2;
/// Constraint passes per step.
const PASSES: usize = 6;
/// Particle speed limit, metres per second.
const SPEED: f32 = 4.;
/// The simulation keeps asking for frames this long after the last visible motion.
const SETTLE_MS: u64 = 300;
/// Motion slower than this, metres per second, lets the cloth go to rest.
const QUIET: f32 = 0.004;
/// An animated jump longer than this, metres per frame, restarts the cloth where it lands.
const TELEPORT: f32 = 0.35;
/// Node spacing for a package that gives none, metres.
const SPACING: f32 = 0.04;
/// A hem can be taken where this many node spacings of cloth hang below the fixed edge.
const GRAB_REACH: f32 = 1.5;

/// Endpoint derivatives for the fabric profiles that vary nonlinearly with depth.
#[derive(Clone, Default, Deserialize)]
#[serde(default)]
struct DepthSlopes {
    radius: Option<[f32; 2]>,
    restoration: Option<[f32; 2]>,
    distance: Option<[f32; 2]>,
    limit: Option<[f32; 2]>,
}

#[derive(Default, Deserialize)]
pub(super) struct SkirtSettings {
    pub anchors: Option<Vec<usize>>,
    pub swing: Option<SwingResponse>,
}

/// Measured horizontal motion of a hanging garment. Period and smoothing are in seconds,
/// decay is the exponential amplitude decay per second, coupling is dimensionless.
#[derive(Clone, Copy, Deserialize)]
pub(super) struct SwingResponse {
    period: f32,
    decay: f32,
    smoothing: f32,
    coupling: f32,
}

impl SwingResponse {
    pub fn valid(self) -> bool {
        (0.1..=10.).contains(&self.period) && (0.0..=20.).contains(&self.decay)
            && (0.0..=2.).contains(&self.smoothing) && (0.0..=4.).contains(&self.coupling)
    }
}

#[derive(Default)]
struct Swing {
    offset: Vec3,
    velocity: Vec3,
    travel: Vec3,
    carrier_speed: f32,
    contact: bool,
}

impl Swing {
    // During a leg lift the colliders carry the cloth. Release the existing waistband
    // offset without turning the balancing motion of the hips into a second swing.
    fn release(&mut self, response: SwingResponse, drop: f32, h: f32) -> Quat {
        self.offset *= (-std::f32::consts::TAU * h / response.period).exp();
        self.velocity = Vec3::ZERO;
        self.travel = Vec3::ZERO;
        self.carrier_speed = 0.;
        self.rotation(drop)
    }

    fn rotation(&self, drop: f32) -> Quat {
        let dir = (Vec3::NEG_Y * drop + self.offset).try_normalize().unwrap_or(Vec3::NEG_Y);
        Quat::from_rotation_arc(Vec3::NEG_Y, dir)
    }

    fn advance(&mut self, travel: Vec3, response: SwingResponse, drop: f32, friction_accel: f32, h: f32) -> Quat {
        if !self.offset.is_finite() || !self.velocity.is_finite() || !self.travel.is_finite()
            || !self.carrier_speed.is_finite() || !travel.is_finite()
        {
            *self = Self::default();
            return Quat::IDENTITY;
        }
        let follow = if response.smoothing > 0. { 1. - (-h / response.smoothing).exp() } else { 1. };
        self.travel = self.travel.lerp(travel, follow);
        self.offset -= self.travel * response.coupling;
        let omega = std::f32::consts::TAU / response.period;
        // The first swing is still driven by the waistband. The later, free oscillations
        // lose amplitude faster, as measured after the same waistband comes to rest.
        self.carrier_speed = (self.carrier_speed * (-2. * h / response.period).exp())
            .max(response.coupling * travel.length() / h);
        let speed = self.velocity.length().hypot(omega * self.offset.length());
        let free = speed / (speed + self.carrier_speed).max(1e-8);
        self.velocity -= (self.offset * omega.powi(2) + self.velocity * (2. * response.decay * free * free)) * h;
        if self.contact {
            self.velocity -= self.velocity.clamp_length_max(friction_accel * h);
        }
        self.offset += self.velocity * h;
        let max_offset = (drop * 1.5).max(0.25);
        if self.offset.length_squared() > max_offset * max_offset {
            self.offset = self.offset.clamp_length_max(max_offset);
            self.velocity = self.velocity.clamp_length_max(max_offset * omega);
        }
        self.rotation(drop)
    }
}

#[derive(Clone, Deserialize)]
#[serde(default)]
#[allow(dead_code)]
pub(super) struct Fabric {
    /// Metres per second squared.
    pub gravity: f32,
    /// Share of velocity lost every 1/90 s.
    pub damping: f32,
    /// Particle radius at the fixed edge and at the free end, metres.
    pub radius: [f32; 2],
    /// Pull towards the animated shape at the fixed edge and at the free end, 0..1.
    pub restoration: [f32; 2],
    pub attenuation: f32,
    /// Largest angle, in degrees, a fold may keep from its animated direction.
    pub limit: Option<[f32; 2]>,
    /// Resistance to shortening, 0..1. Stretching is always resisted in full.
    pub compression: f32,
    pub distance: [f32; 2],
    /// Share of sliding velocity lost on contact.
    pub friction: f32,
    /// Distance between skirt nodes, metres.
    pub spacing: f32,
    /// Node spacing as a fraction of the longest mesh dimension, when supplied by the asset.
    pub reduction: Option<f32>,
    slopes: DepthSlopes,
    pub colliders: Vec<String>,
    pub inertia: Inertia,
    /// Resistance of a mesh cloth to folding, 0..1.
    pub bending: f32,
    /// The give of the fixed edge: its strength and how far it yields, metres.
    pub spring: Option<[f32; 2]>,
    /// The share of the wind the cloth takes, and how much of that share depends on the depth.
    pub wind: [f32; 2],
    /// A particle goes no farther than this from its animated place, metres.
    pub reach: Option<f32>,
    /// The share of the simulated motion that is shown.
    pub blend: f32,
    /// Seconds the cloth is left to come to rest after it is started anew.
    pub settle: f32,
    /// How much of its weight the cloth loses while it stands the way it was made, 0..1.
    pub falloff: f32,
    /// The strands of a chain are joined side by side into a sheet.
    pub sewn: bool,
    #[serde(rename = "connectionMode")]
    pub connection_mode: Option<u8>,
    #[serde(rename = "rotationalInterpolation")]
    pub rotational_interpolation: f32,
    #[serde(rename = "rootRotation")]
    pub root_rotation: f32,
    /// A hem taken by the pointer is lifted no farther than this from where it hangs, metres.
    /// Without it the hem goes up by nearly the length of the cloth above it.
    pub lift: Option<f32>,
    /// World-space gravity direction (unit vector, default `-Y` for standard downward gravity).
    #[serde(skip)]
    pub gravity_dir: Vec3,
}

/// How the cloth answers the motion of what carries it.
#[derive(Clone, Copy, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub(super) struct Inertia {
    /// The share of the body's motion the cloth is left behind by: in the world and within the body.
    pub world: f32,
    pub local: f32,
    /// Motion faster than these, metres per second, carries the cloth along.
    pub movement: Option<f32>,
    pub local_movement: Option<f32>,
    /// How much less of the motion the cloth at its fixed edge is left behind by.
    pub depth: f32,
    /// Particle speed limit, metres per second.
    pub particle: Option<f32>,
}
impl Default for Inertia {
    fn default() -> Self {
        Self { world: 1., local: 1., movement: None, local_movement: None, depth: 0., particle: Some(SPEED) }
    }
}
impl Inertia {
    /// The part of the carrier's `travel` over `dt` seconds a particle at `depth` goes along with.
    fn carried(&self, travel: Vec3, dt: f32, depth: f32, metre: f32) -> Vec3 {
        let speed = travel.length() / dt.max(1e-5) / metre;
        let limit = [self.movement, self.local_movement].into_iter().flatten().fold(f32::INFINITY, f32::min);
        let beyond = if speed > limit { travel * (1. - limit / speed) } else { Vec3::ZERO };
        let left = (self.world * self.local).clamp(0., 1.) * (1. - self.depth.clamp(0., 1.) * (1. - depth.clamp(0., 1.)));
        beyond + (travel - beyond) * (1. - left)
    }
    fn speed(&self) -> f32 {
        self.particle.unwrap_or(SPEED)
    }
}

impl Default for Fabric {
    fn default() -> Self {
        Self {
            gravity: 1.3,
            damping: 0.1,
            radius: [0.008, 0.02],
            restoration: [0.7, 0.15],
            attenuation: 0.7,
            limit: Some([12., 60.]),
            compression: 0.3,
            distance: [1., 0.5],
            friction: 0.05,
            spacing: SPACING,
            reduction: None,
            slopes: DepthSlopes::default(),
            colliders: Vec::new(),
            inertia: Inertia::default(),
            bending: 0.,
            spring: None,
            wind: [1., 1.],
            reach: None,
            blend: 1.,
            settle: 0.,
            falloff: 0.,
            sewn: false,
            connection_mode: None,
            rotational_interpolation: 0.5,
            root_rotation: 1.,
            lift: None,
            gravity_dir: Vec3::NEG_Y,
        }
    }
}

impl Fabric {
    fn connection(&self) -> u8 {
        self.connection_mode.unwrap_or(self.sewn as u8)
    }

    pub fn valid(&self) -> bool {
        let ranges = [self.radius, self.restoration, self.distance, self.limit.unwrap_or([0.; 2])];
        let slopes = [&self.slopes.radius, &self.slopes.restoration, &self.slopes.distance, &self.slopes.limit];
        let inertia_ok = [self.inertia.world, self.inertia.local, self.inertia.depth]
            .into_iter()
            .all(|v| v.is_finite() && v >= 0.)
            && [self.inertia.movement, self.inertia.local_movement, self.inertia.particle]
                .into_iter()
                .flatten()
                .all(|v| v.is_finite() && v >= 0.);
        [
            self.gravity,
            self.damping,
            self.attenuation,
            self.compression,
            self.friction,
            self.spacing,
            self.bending,
            self.blend,
            self.settle,
            self.falloff,
            self.lift.unwrap_or(0.),
            self.reach.unwrap_or(0.),
        ]
            .into_iter()
            .chain(ranges.into_iter().flatten())
            .chain(self.wind)
            .chain(self.spring.into_iter().flatten())
            .all(|v| v.is_finite() && v >= 0.)
            && inertia_ok
            && self.gravity_dir.is_finite()
            && self.connection() <= 3
            && [self.rotational_interpolation, self.root_rotation].into_iter().all(|r| (0.0..=1.0).contains(&r))
            && self.reduction.is_none_or(|r| (0.0..=1.0).contains(&r))
            && slopes.into_iter().filter_map(|s| *s).flatten().all(f32::is_finite)
    }
    /// Where a hem that hangs at `place` is held when the pointer asks for `goal`: it is only
    /// lifted, never drawn below where it hangs, and no farther than `lift`.
    /// `length` is how much cloth hangs above that place, in the units of `place`.
    pub fn held(&self, place: Vec3, goal: Vec3, scale: f32, length: f32) -> Vec3 {
        let mut drag = goal - place;
        drag.y = drag.y.max(0.);
        place + drag.clamp_length_max(self.lift.map_or(length * 0.9, |lift| lift * scale))
    }
    fn radius_at(&self, depth: f32) -> f32 {
        sample(self.radius, self.slopes.radius, depth).max(0.)
    }
    fn restoration_at(&self, depth: f32) -> f32 {
        sample(self.restoration, self.slopes.restoration, depth).clamp(0., 1.)
    }
    fn distance_at(&self, depth: f32) -> f32 {
        sample(self.distance, self.slopes.distance, depth).clamp(0., 1.)
    }
    /// Largest angle from the animated direction, radians.
    fn bend(&self, depth: f32) -> Option<f32> {
        self.limit.map(|range| sample(range, self.slopes.limit, depth).clamp(0., 180.).to_radians())
    }
    /// The share of the wind a particle at `depth` takes.
    fn blown(&self, depth: f32) -> f32 {
        let by_depth = self.wind[1].clamp(0., 1.);
        self.wind[0].max(0.) * (1. - by_depth + by_depth * depth.clamp(0., 1.))
    }
}

fn sample([start, end]: [f32; 2], slopes: Option<[f32; 2]>, depth: f32) -> f32 {
    let t = depth.clamp(0., 1.);
    let delta = end - start;
    let linear = start + t * delta;
    let Some([outgoing, incoming]) = slopes else { return linear };
    // Cubic Hermite interpolation in normalized depth.
    linear + t * (1. - t) * ((1. - t) * (outgoing - delta) + t * (delta - incoming))
}

/// Closest point of the collider axis, its normalized parameter `t` in `[0, 1]`,
/// and the collider radius there.
fn nearest_param(body: &LegContact, point: Vec3) -> (Vec3, f32, f32) {
    let axis = body.end - body.start;
    let length = axis.length_squared();
    let t = if length > 1e-12 { ((point - body.start).dot(axis) / length).clamp(0., 1.) } else { 0. };
    (body.start + axis * t, t, body.start_radius + (body.end_radius - body.start_radius) * t)
}

/// Closest point of the collider axis and the collider radius there.
fn nearest(body: &LegContact, point: Vec3) -> (Vec3, f32) {
    let (centre, _, radius) = nearest_param(body, point);
    (centre, radius)
}

/// Distance from `point` to the surface of `body`; negative inside.
fn clearance(body: &LegContact, point: Vec3) -> f32 {
    let (centre, radius) = nearest(body, point);
    point.distance(centre) - radius
}

/// How far each collider may be entered by a particle of the given radius that already
/// touches or enters it in the bind pose. Keeps the authored shape free of contact forces.
fn margins(point: Vec3, radius: f32, bodies: &[LegContact]) -> Vec<f32> {
    bodies.iter().map(|body| radius.min(clearance(body, point))).collect()
}

/// Closest point on a collider; for an internal horizontal pelvis capsule (`is_pelvis_capsule`),
/// extends smoothly upward as a slightly tapered vertical abdomen/waist wall above the pelvis
/// equator and slightly downward across the lower pelvis/briefs zone so a kicked or compressed
/// upper skirt never folds inward into the gap between pelvis and thighs.
fn nearest_body_wall(body: &LegContact, is_pelvis_capsule: bool, up_dir: Vec3, scale: f32, point: Vec3) -> (Vec3, f32, f32) {
    let (mut centre, axis_t, mut body_radius) = nearest_param(body, point);
    if is_pelvis_capsule && body_radius > 0.0 {
        let floor_up = 0.038 * scale;
        let floor_down = 0.056 * scale;
        let above = (point - centre).dot(up_dir);
        if above > 0.0 {
            let max_up = 0.11 * scale;
            let h_up = above.min(max_up);
            centre += up_dir * h_up;
            let waist_t = (h_up / (0.10 * scale)).clamp(0.0, 1.0);
            let taper = 1.0 - 0.32 * waist_t;
            let floor = floor_down + (floor_up - floor_down) * waist_t;
            body_radius = (body_radius * taper).max(floor);
        } else {
            let max_down = 0.070 * scale;
            let h_down = (-above).min(max_down);
            centre -= up_dir * h_down;
            let groin_t = ((h_down - 0.052 * scale) / (0.018 * scale)).clamp(0.0, 1.0);
            let taper = 1.0 - 0.04 * groin_t;
            body_radius = (body_radius * taper).max(floor_down);
        }
    }
    (centre, axis_t, body_radius)
}

/// Bind-pose margins with analytical chord-sag padding for coarse meshes (`max_edge > 22 mm`).
/// Leg margins are capped by bind-pose clearance to avoid rest-pose inflation.
/// Torso margins have a scaled 3 mm floor so negative clearance cannot cancel collider enlargement.
fn margins_with_sag(point: Vec3, radius: f32, max_edge: f32, scale: f32, limb_signs: &[f32], bodies: &[LegContact]) -> Vec<f32> {
    let half_edge = if max_edge > 0.022 * scale {
        0.5 * max_edge.min(0.068 * scale)
    } else {
        0.0
    };
    let max_sag = 0.009 * scale;
    let capsule_eps_sq = (0.01 * scale).powi(2);
    let sphere_eps_sq = (1e-4 * scale).powi(2);
    bodies
        .iter()
        .enumerate()
        .map(|(i, body)| {
            let seg_len_sq = body.start.distance_squared(body.end);
            let is_sphere = seg_len_sq <= sphere_eps_sq;
            let sign = limb_signs.get(i).copied();
            let is_torso = sign == Some(0.0) || (is_sphere && sign.is_none_or(|s| s == 0.0));
            let is_pelvis_cap = is_torso && seg_len_sq > capsule_eps_sq;
            let (base_c, _, base_r) = nearest_param(body, point);
            let base_clr = point.distance(base_c) - base_r;
            let (centre, _, body_radius) = nearest_body_wall(body, is_pelvis_cap, Vec3::Y, scale, point);
            let wall_clr = point.distance(centre) - body_radius;
            let clr = base_clr.min(wall_clr);
            let sag = if half_edge > 0.0 && base_r > 1e-4 {
                ((base_r * base_r + half_edge * half_edge).sqrt() - base_r).clamp(0.0, max_sag)
            } else {
                0.0
            };
            let margin = (radius + sag).min(clr);
            if is_torso {
                margin.max(0.003 * scale)
            } else {
                margin
            }
        })
        .collect()
}

/// Returns true if `point` penetrates any collider wall using its bind-pose margins.
fn hits_any(eval: &ColliderEval<'_>, point: Vec3, radius: f32, margins: &[f32]) -> bool {
    let bodies = eval.bodies;
    for (i, body) in bodies.iter().enumerate() {
        let (centre, _, body_radius) =
            nearest_body_wall(body, eval.cols[i].is_pelvis_cap, eval.up_dir, eval.scale, point);
        if body_radius <= 0. {
            continue;
        }
        let margin = if margins.len() == bodies.len() { margins[i] } else { radius };
        let reach = body_radius + margin;
        if reach <= 0. {
            continue;
        }
        if point.distance_squared(centre) < reach * reach {
            return true;
        }
    }
    false
}

/// Moves `point` out of colliders using their exact bind-pose margins (no rest inflation).
fn resolve(point: &mut Vec3, radius: f32, margins: &[f32], bodies: &[LegContact]) -> bool {
    let mut touched = false;
    for (i, body) in bodies.iter().enumerate() {
        let (centre, body_radius) = nearest(body, *point);
        if body_radius <= 0. {
            continue;
        }
        let margin = if margins.len() == bodies.len() { margins[i] } else { radius };
        let reach = body_radius + margin;
        if reach <= 0. {
            continue;
        }
        let offset = *point - centre;
        let distance = offset.length_squared();
        if distance < reach * reach {
            let distance = distance.sqrt();
            let normal = if distance > 1e-6 { offset / distance } else { Vec3::Z };
            *point = centre + normal * reach;
            touched = true;
        }
    }
    touched
}

/// Continuous leg-axis-aware exterior direction for a collider.
/// `limb_sign` is `+1` if a leg capsule points downward at rest (hip->knee), `-1` if upward,
/// `0` for internal pelvis/buttocks colliders (pure radial `out_dir`), and `NaN` for external
/// colliders outside the skirt interior (e.g. arms/elbows, where waist-outward `out_dir` points
/// *into* the limb and must not be used).
/// `axis_t` in `[0, 1]` locates the contact along `start -> end` so the knee end-cap preserves
/// forward outward drape instead of shoving front cloth backward over the waist at high kicks.
fn pref_dir(body: &LegContact, limb_sign: f32, axis_t: f32, out_dir: Option<Vec3>, up_dir: Vec3) -> Option<Vec3> {
    let out = out_dir.and_then(|v| v.try_normalize())?;
    if !limb_sign.is_finite() {
        // External collider outside the skirt cylinder at rest (e.g. arms/elbows): push
        // consistently INWARD toward the skirt interior so adjacent vertices stay on the same
        // side of a sweeping forearm instead of straddling its diameter.
        return Some(-out);
    }
    if limb_sign == 0.0 {
        return Some(out);
    }
    let axis = body.end - body.start;
    let axis_len = axis.length();
    if axis_len > 1e-4 {
        let u = (axis / axis_len) * limb_sign;
        let lift = 1.0 - (-u.dot(up_dir)).clamp(0.0, 1.0);
        let out_proj = out - u * out.dot(u);
        let mut up_perp = up_dir - u * up_dir.dot(u);
        // When a forward kick exceeds 90 deg, `up_perp` tilts backward against `out`; remove
        // any backward component so front cloth lifts upward without being shoved over the waist.
        let back = up_perp.dot(out);
        if back < 0.0 {
            up_perp -= out * back;
        }
        // Smooth C0 blend to horizontal `out` as `out_proj` tilts downward past 90 deg.
        let w_out = (-out_proj.dot(up_dir) / 0.15).clamp(0.0, 1.0);
        let shaft_out = out_proj.lerp(out, w_out);
        let distal_t = if limb_sign > 0.0 { axis_t } else { 1.0 - axis_t };
        let cap = ((distal_t - 0.72) / 0.28).clamp(0.0, 1.0);
        let base_out = shaft_out.lerp(out, cap);
        let up_w = 0.85 * lift * (1.0 - 0.75 * cap);
        (base_out + up_perp * up_w).try_normalize().or(Some(out))
    } else {
        Some(out)
    }
}

#[derive(Clone, Copy)]
struct ColMeta {
    limb_sign: f32,
    side: i8,
    is_pelvis: bool,
    is_leg: bool,
    is_pelvis_cap: bool,
    leg_lift: f32,
    lift_ramp: f32,
    lift_s: f32,
    transport_rot: Option<Quat>,
    c_min: Vec3,
    c_max: Vec3,
}

/// Precomputed per-step / per-frame collider metadata and tight 3D AABBs for `resolve_smooth_cached`.
/// Eliminates ~850k redundant quaternion-arc, axis-normalization, and distant-capsule checks per
/// frame on high-poly dresses/skirts (e.g. Ani) while producing bit-identical contact pushouts.
struct ColliderEval<'a> {
    up_dir: Vec3,
    sw: f32,
    scale: f32,
    pelvis_ramp: f32,
    prev_bodies: &'a [LegContact],
    bodies: &'a [LegContact],
    cols: Vec<ColMeta>,
    union_min: Vec3,
    union_max: Vec3,
    has_stage1: bool,
    s1_min: Vec3,
    s1_max: Vec3,
    has_pos_leg: bool,
    pos_min: Vec3,
    pos_max: Vec3,
    has_neg_leg: bool,
    neg_min: Vec3,
    neg_max: Vec3,
}

impl<'a> ColliderEval<'a> {
    fn new(
        up_dir: Vec3,
        smooth_weight: f32,
        leg_recovery: &[f32],
        scale: f32,
        limb_signs: &[f32],
        limb_sides: &[i8],
        rest_axes: &[Vec3],
        carried: Quat,
        prev_bodies: &'a [LegContact],
        bodies: &'a [LegContact],
    ) -> Self {
        let sw = smooth_weight.clamp(0.0, 1.0);
        let capsule_eps_sq = (0.01 * scale).powi(2);
        let mut max_lift = 0.0f32;
        let mut cols = Vec::with_capacity(bodies.len());
        let inf = Vec3::splat(f32::INFINITY);
        let ninf = Vec3::splat(f32::NEG_INFINITY);
        let mut union_min = inf;
        let mut union_max = ninf;
        let mut has_stage1 = false;
        let mut s1_min = inf;
        let mut s1_max = ninf;
        let mut has_pos_leg = false;
        let mut pos_min = inf;
        let mut pos_max = ninf;
        let mut has_neg_leg = false;
        let mut neg_min = inf;
        let mut neg_max = ninf;

        for (i, body) in bodies.iter().enumerate() {
            let limb_sign = limb_signs.get(i).copied().unwrap_or(0.0);
            let is_pelvis = limb_sign == 0.0;
            let is_leg = limb_sign.is_finite() && limb_sign != 0.0;
            let side = limb_sides.get(i).copied().unwrap_or(1);
            let is_pelvis_cap =
                is_pelvis && sw > 1e-4 && body.start.distance_squared(body.end) > capsule_eps_sq;
            let leg_lift = if is_leg {
                let ll = relative_lift(rest_axes, i, body, carried);
                max_lift = max_lift.max(ll);
                ll
            } else {
                0.0
            };
            let lift_ramp = if is_leg && sw > 1e-4 {
                ((leg_lift - 0.005) / 0.075)
                    .clamp(0.0, 1.0)
                    .max(leg_recovery.get(i).copied().unwrap_or(0.0))
                    * sw
            } else {
                0.0
            };
            let lift_s = if is_leg && leg_lift > 0.02 {
                ((leg_lift - 0.02) / 0.14).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let transport_rot = if is_leg && sw > 1e-4 {
                prev_bodies.get(i).and_then(|pb| {
                    let pa = (pb.end - pb.start).try_normalize()?;
                    let ca = (body.end - body.start).try_normalize()?;
                    Some(Quat::from_rotation_arc(pa, ca))
                })
            } else {
                None
            };
            let r_max = body.start_radius.max(body.end_radius).max(0.0);
            let (c_min, c_max) = if is_pelvis_cap {
                let wall_r = r_max.max(0.056 * scale);
                let p_up = up_dir * (0.11 * scale);
                let p_dn = -up_dir * (0.070 * scale);
                let shift_min = p_up.min(p_dn).min(Vec3::ZERO);
                let shift_max = p_up.max(p_dn).max(Vec3::ZERO);
                (
                    body.start.min(body.end) + shift_min - Vec3::splat(wall_r),
                    body.start.max(body.end) + shift_max + Vec3::splat(wall_r),
                )
            } else {
                (
                    body.start.min(body.end) - Vec3::splat(r_max),
                    body.start.max(body.end) + Vec3::splat(r_max),
                )
            };
            if r_max > 0.0 {
                union_min = union_min.min(c_min);
                union_max = union_max.max(c_max);
                if !is_leg {
                    has_stage1 = true;
                    s1_min = s1_min.min(c_min);
                    s1_max = s1_max.max(c_max);
                } else if side == 1 {
                    has_pos_leg = true;
                    pos_min = pos_min.min(c_min);
                    pos_max = pos_max.max(c_max);
                } else if side == -1 {
                    has_neg_leg = true;
                    neg_min = neg_min.min(c_min);
                    neg_max = neg_max.max(c_max);
                }
            }
            cols.push(ColMeta {
                limb_sign,
                side,
                is_pelvis,
                is_leg,
                is_pelvis_cap,
                leg_lift,
                lift_ramp,
                lift_s,
                transport_rot,
                c_min,
                c_max,
            });
        }

        let pelvis_ramp = if sw > 1e-4 {
            let max_rec = leg_recovery.iter().copied().fold(0.0f32, f32::max);
            ((max_lift - 0.005) / 0.075).clamp(0.0, 1.0).max(max_rec) * sw
        } else {
            0.0
        };

        Self {
            up_dir,
            sw,
            scale,
            pelvis_ramp,
            prev_bodies,
            bodies,
            cols,
            union_min,
            union_max,
            has_stage1,
            s1_min,
            s1_max,
            has_pos_leg,
            pos_min,
            pos_max,
            has_neg_leg,
            neg_min,
            neg_max,
        }
    }
}

#[inline]
fn in_padded_box(p: Vec3, bmin: Vec3, bmax: Vec3, pad: f32) -> bool {
    p.x >= bmin.x - pad
        && p.x <= bmax.x + pad
        && p.y >= bmin.y - pad
        && p.y <= bmax.y + pad
        && p.z >= bmin.z - pad
        && p.z <= bmax.z + pad
}

/// Returns `(touched, lifted_strength, effective_normal, collider_disp)` after C0-continuous,
/// swept-axis, pinch-safe multi-collider pushout using precomputed `ColliderEval`.
fn resolve_smooth_cached(
    eval: &ColliderEval<'_>,
    point: &mut Vec3,
    prev_point: Vec3,
    nbr_hint: Option<Vec3>,
    out_dir: Option<Vec3>,
    radius: f32,
    half_edge: f32,
    margins: &[f32],
) -> (bool, f32, Vec3, Vec3) {
    if eval.cols.is_empty() {
        return (false, 0.0, Vec3::ZERO, Vec3::ZERO);
    }
    let scale = eval.scale;
    let pad = radius.max(0.0) + 0.010 * scale;
    if !in_padded_box(*point, eval.union_min, eval.union_max, pad) {
        return (false, 0.0, Vec3::ZERO, Vec3::ZERO);
    }

    let sw = eval.sw;
    let up_dir = eval.up_dir;
    let bodies = eval.bodies;
    let prev_bodies = eval.prev_bodies;
    let pelvis_ramp = eval.pelvis_ramp;
    let mut lifted_strength = 0.0f32;

    let collider_step = |i: usize, body: &LegContact, axis_t: f32| -> Vec3 {
        prev_bodies.get(i).map_or(Vec3::ZERO, |pb| {
            let curr_c = body.start + (body.end - body.start) * axis_t;
            let prev_c = pb.start + (pb.end - pb.start) * axis_t;
            curr_c - prev_c
        })
    };

    // Stage 1: resolve non-leg colliders (internal pelvis/buttocks and external arms/elbows)
    // BEFORE leg capsules so neither pelvis nor elbow pushes cloth into a leg.
    let mut stage1_n = Vec3::ZERO;
    let mut stage1_disp = Vec3::ZERO;
    let mut stage1_w = 0.0f32;
    if eval.has_stage1 && in_padded_box(*point, eval.s1_min, eval.s1_max, pad) {
        for (i, body) in bodies.iter().enumerate() {
            let meta = &eval.cols[i];
            if meta.is_leg || !in_padded_box(*point, meta.c_min, meta.c_max, pad) {
                continue;
            }
            let (centre, axis_t, body_radius) =
                nearest_body_wall(body, meta.is_pelvis_cap, up_dir, scale, *point);
            if body_radius <= 0. {
                continue;
            }
            let mut margin = if margins.len() == bodies.len() { margins[i] } else { radius };
            if meta.is_pelvis && pelvis_ramp > 0.0 {
                let sag = if half_edge > 0.0 {
                    ((body_radius * body_radius + half_edge * half_edge).sqrt() - body_radius)
                        .clamp(0.0, 0.009 * scale)
                } else {
                    0.0
                };
                margin += sag * pelvis_ramp;
            }
            let reach = body_radius + margin;
            if reach <= 0. {
                continue;
            }
            let offset = *point - centre;
            let dist_sq = offset.length_squared();
            if dist_sq >= reach * reach {
                continue;
            }
            let d = dist_sq.sqrt();
            let raw_n = if d > 1e-6 { offset / d } else { Vec3::ZERO };
            let col_disp = collider_step(i, body, axis_t);
            if sw <= 1e-4 {
                let n = if raw_n != Vec3::ZERO { raw_n } else { Vec3::Z };
                let new_pt = centre + n * reach;
                let w = (new_pt - *point).length().max(1e-4 * scale);
                *point = new_pt;
                stage1_n += n * w;
                stage1_disp += col_disp * w;
                stage1_w += w;
                continue;
            }
            let depth_frac = (1.0 - d / reach).clamp(0.0, 1.0);
            let pen_ramp = (depth_frac / 0.12).clamp(0.0, 1.0);
            let pref = pref_dir(body, meta.limb_sign, axis_t, out_dir, up_dir);
            let guide = nbr_hint.and_then(|nh| {
                let (nc, _, _) = nearest_body_wall(body, meta.is_pelvis_cap, up_dir, scale, nh);
                let v = nh - nc;
                (v.length() > 0.4 * reach).then(|| v.normalize())
            });
            let prev_side = prev_bodies.get(i).and_then(|prev_body| {
                let (pc, _, _) =
                    nearest_body_wall(prev_body, meta.is_pelvis_cap, up_dir, scale, prev_point);
                let v = prev_point - pc;
                (v.length_squared() > 1e-8).then(|| v.normalize())
            });
            let mut fb = Vec3::ZERO;
            if let Some(g) = guide {
                fb += g * 1.5;
            }
            if let Some(p) = prev_side {
                fb += p * 1.0;
            }
            if let Some(pr) = pref {
                fb += pr * 0.9;
            }
            let fb_n = fb.try_normalize().or(pref).or(guide).or(prev_side).unwrap_or(Vec3::Z);
            let mut n = if raw_n == Vec3::ZERO {
                fb_n
            } else if d < 0.35 * reach {
                let w = (1.0 - d / (0.35 * reach)) * sw;
                (raw_n * (1.0 - w) + fb_n * w).try_normalize().unwrap_or(fb_n)
            } else {
                raw_n
            };
            let tang_gain = pen_ramp * if meta.is_pelvis { 1.0 } else { 0.85 };
            if let Some(g) = guide {
                let dot = n.dot(g);
                if dot < 0.0 {
                    let tang = g - n * dot;
                    let slide = (-dot) * tang_gain * sw;
                    n = (n + tang * slide).try_normalize().unwrap_or(g);
                }
            }
            if let Some(pr) = pref {
                let dot = n.dot(pr);
                if dot < 0.0 {
                    let tang = pr - n * dot;
                    let slide = (-dot) * tang_gain * sw;
                    n = (n + tang * slide).try_normalize().unwrap_or(pr);
                }
            }
            let new_pt = centre + n * reach;
            let w = (new_pt - *point).length().max(1e-4 * scale);
            *point = new_pt;
            stage1_n += n * w;
            stage1_disp += col_disp * w;
            stage1_w += w;
        }
    }

    // Stage 2: sequential CSG-union within each leg (`side` +1 vs -1) + C1 opposing-limb pinch cancellation.
    let resolve_limb = |side_filter: i8, start_pt: Vec3| -> (bool, Vec3, Vec3, Vec3, Vec3, f32, f32) {
        let (has_side, bmin, bmax) = if side_filter == 1 {
            (eval.has_pos_leg, eval.pos_min, eval.pos_max)
        } else {
            (eval.has_neg_leg, eval.neg_min, eval.neg_max)
        };
        if !has_side || !in_padded_box(start_pt, bmin, bmax, pad) {
            return (false, start_pt, Vec3::ZERO, Vec3::ZERO, Vec3::ZERO, 0.0, 0.0);
        }
        let mut pt = start_pt;
        let mut acc_n = Vec3::ZERO;
        let mut acc_raw_n = Vec3::ZERO;
        let mut acc_disp = Vec3::ZERO;
        let mut acc_w = 0.0f32;
        let mut max_pen = 0.0f32;
        let mut lift_s = 0.0f32;
        for (i, body) in bodies.iter().enumerate() {
            let meta = &eval.cols[i];
            if !meta.is_leg || meta.side != side_filter || !in_padded_box(pt, meta.c_min, meta.c_max, pad) {
                continue;
            }
            let (centre, axis_t, body_radius) = nearest_param(body, pt);
            if body_radius <= 0. {
                continue;
            }
            let mut margin = if margins.len() == bodies.len() { margins[i] } else { radius };
            if sw > 1e-4 && half_edge > 0.0 && meta.lift_ramp > 0.0 {
                let sag = ((body_radius * body_radius + half_edge * half_edge).sqrt() - body_radius)
                    .clamp(0.0, 0.009 * scale);
                margin += sag * meta.lift_ramp;
            }
            let reach = body_radius + margin;
            if reach <= 0. {
                continue;
            }
            let offset = pt - centre;
            let dist_sq = offset.length_squared();
            if dist_sq >= reach * reach {
                continue;
            }
            if meta.leg_lift > 0.02 {
                lift_s = lift_s.max(meta.lift_s);
            }
            let d = dist_sq.sqrt();
            let pen = (reach - d).max(1e-6 * scale);
            max_pen = max_pen.max(pen);
            let col_disp = collider_step(i, body, axis_t);
            if sw <= 1e-4 {
                let n = if d > 1e-6 { offset / d } else { Vec3::Z };
                let new_pt = centre + n * reach;
                let w = (new_pt - pt).length().max(1e-4 * scale);
                pt = new_pt;
                acc_n += n * w;
                acc_raw_n += n * w;
                acc_disp += col_disp * w;
                acc_w += w;
                continue;
            }
            let raw_n = if d > 1e-6 { offset / d } else { Vec3::ZERO };
            let depth_frac = (1.0 - d / reach).clamp(0.0, 1.0);
            let pen_ramp = (depth_frac / 0.12).clamp(0.0, 1.0);

            let pref = pref_dir(body, meta.limb_sign, axis_t, out_dir, up_dir);
            let guide = nbr_hint.and_then(|nh| {
                let (nc, _, _) = nearest_param(body, nh);
                let v = nh - nc;
                (v.length() > 0.4 * reach).then(|| v.normalize())
            });
            let (prev_side, ext_w) = prev_bodies
                .get(i)
                .and_then(|prev_body| {
                    let (pc, _, pr_rad) = nearest_param(prev_body, prev_point);
                    let v = prev_point - pc;
                    let v_len = v.length();
                    if v_len <= 1e-5 {
                        return None;
                    }
                    let dir_prev = v / v_len;
                    let transported = match meta.transport_rot {
                        Some(q) => (q * dir_prev).normalize_or_zero(),
                        None => dir_prev,
                    };
                    if transported == Vec3::ZERO {
                        return None;
                    }
                    let rad_conf = ((v_len / pr_rad.max(1e-5) - 0.35) / 0.45).clamp(0.0, 1.0);
                    let pref_conf =
                        pref.map_or(1.0, |pr| ((transported.dot(pr) + 0.30) / 0.35).clamp(0.0, 1.0));
                    Some((transported, rad_conf * pref_conf * sw))
                })
                .map_or((None, 0.0), |(dir, w)| (Some(dir), w));

            let mut fb = Vec3::ZERO;
            if let Some(g) = guide {
                fb += g * 1.5;
            }
            if let Some(p) = prev_side {
                fb += p * ext_w;
            }
            if let Some(pr) = pref {
                fb += pr * 0.9;
            }
            let fb_n = fb.try_normalize().or(pref).or(guide).or(prev_side).unwrap_or(Vec3::Z);

            let mut n = if raw_n == Vec3::ZERO {
                fb_n
            } else if d < 0.35 * reach {
                let w = (1.0 - d / (0.35 * reach)) * sw;
                (raw_n * (1.0 - w) + fb_n * w).try_normalize().unwrap_or(fb_n)
            } else {
                raw_n
            };

            let tang_gain = pen_ramp * (0.35 + 0.65 * depth_frac);
            if let Some(p) = prev_side {
                let dot_p = n.dot(p);
                if ext_w > 0.0 && dot_p < 0.0 {
                    let sweep_ramp = ((-dot_p) / 0.20).clamp(0.0, 1.0);
                    let reflect = (tang_gain + (1.35 - tang_gain) * sweep_ramp * pen_ramp) * ext_w;
                    n = (n - p * (dot_p * reflect)).try_normalize().unwrap_or(p);
                }
            }
            if let Some(g) = guide {
                let dot = n.dot(g);
                if dot < 0.0 {
                    let tang = g - n * dot;
                    let slide = (-dot) * tang_gain * sw;
                    n = (n + tang * slide).try_normalize().unwrap_or(g);
                }
            }
            if let Some(pr) = pref {
                let dot = n.dot(pr);
                if dot < 0.0 {
                    let pr_ramp = ((-dot) / 0.20).clamp(0.0, 1.0);
                    let gain = (tang_gain + (1.25 - tang_gain) * pr_ramp * pen_ramp) * sw;
                    n = (n - pr * (dot * gain)).try_normalize().unwrap_or(pr);
                }
            }
            let new_pt = centre + n * reach;
            let w = (new_pt - pt).length().max(1e-4 * scale);
            pt = new_pt;
            acc_n += n * w;
            acc_raw_n += (if raw_n != Vec3::ZERO { raw_n } else { n }) * w;
            acc_disp += col_disp * w;
            acc_w += w;
        }
        if acc_w > 0.0 {
            let net_n = (pt - start_pt)
                .try_normalize()
                .or_else(|| acc_n.try_normalize())
                .unwrap_or(Vec3::ZERO);
            let net_raw_n = acc_raw_n.try_normalize().unwrap_or(net_n);
            (true, pt, net_n, net_raw_n, acc_disp / acc_w, max_pen, lift_s)
        } else {
            (false, start_pt, Vec3::ZERO, Vec3::ZERO, Vec3::ZERO, 0.0, 0.0)
        }
    };

    let p0 = *point;
    let (hit_pos, p_pos, n_pos, raw_pos, disp_pos, pen_pos, lift_pos) = resolve_limb(1, p0);
    let (hit_neg, p_neg, n_neg, raw_neg, disp_neg, pen_neg, lift_neg) = resolve_limb(-1, p0);
    lifted_strength = lifted_strength.max(lift_pos).max(lift_neg);

    if hit_pos && !hit_neg {
        *point = p_pos;
        return (true, lifted_strength, n_pos, disp_pos);
    } else if hit_neg && !hit_pos {
        *point = p_neg;
        return (true, lifted_strength, n_neg, disp_neg);
    } else if hit_pos && hit_neg {
        let (_, seq_pt, seq_n, _, _, _, _) = resolve_limb(-1, p_pos);
        let net_seq_n = (seq_pt - p0).try_normalize().unwrap_or(seq_n);
        let sum_pen = (pen_pos + pen_neg).max(1e-6 * scale);
        let mean_disp = (disp_pos * pen_pos + disp_neg * pen_neg) / sum_pen;
        let raw_dot = raw_pos.dot(raw_neg);
        let depth_w = ((pen_pos.min(pen_neg) - 0.008 * scale) / (0.012 * scale)).clamp(0.0, 1.0);
        let opp_w = ((-raw_dot - 0.15) / 0.35).clamp(0.0, 1.0);
        let pinch_mix = depth_w * opp_w * sw;
        if pinch_mix > 1e-4 {
            let dp_pos = p_pos - p0;
            let dp_neg = p_neg - p0;
            let mean_dp = (dp_pos * pen_pos + dp_neg * pen_neg) / sum_pen;
            let mean_n = (n_pos * pen_pos + n_neg * pen_neg) / sum_pen;
            let mean_raw_n = (raw_pos * pen_pos + raw_neg * pen_neg) / sum_pen;
            let mean_n_len = mean_n.length();
            let raw_n_len = mean_raw_n.length();
            let sigma = mean_n_len.min(raw_n_len).min(1.0);
            let pinch_pt = p0 + mean_dp * sigma;
            *point = seq_pt.lerp(pinch_pt, pinch_mix);
            let eff_n = if sigma > 0.25 && mean_n_len > 1e-6 {
                mean_n / mean_n_len
            } else {
                Vec3::ZERO
            };
            let out_n = net_seq_n.lerp(eff_n, pinch_mix).try_normalize().unwrap_or(eff_n);
            return (true, lifted_strength, out_n, mean_disp);
        } else {
            *point = seq_pt;
            return (true, lifted_strength, net_seq_n, mean_disp);
        }
    }

    if stage1_w > 0.0 {
        (true, lifted_strength, stage1_n.normalize_or_zero(), stage1_disp / stage1_w)
    } else {
        (false, 0.0, Vec3::ZERO, Vec3::ZERO)
    }
}

/// C0-continuous strand-chain collider resolution used by `Chain::sway` (hair / drape / ears / tails).
/// Returns the normalized contact push normal when any collider was touched.
fn resolve_contact(
    point: &mut Vec3,
    prev_point: Vec3,
    rest_point: Vec3,
    outward: Option<Vec3>,
    radius: f32,
    margins: &[f32],
    prev_bodies: &[LegContact],
    bodies: &[LegContact],
) -> Option<Vec3> {
    let mut normal_acc = Vec3::ZERO;
    let mut touched = false;
    for (i, body) in bodies.iter().enumerate() {
        let max_r = body.start_radius.max(body.end_radius);
        if max_r <= 0. {
            continue;
        }
        let margin = if margins.len() == bodies.len() { margins[i] } else { radius };
        let max_reach = max_r + margin;
        if max_reach <= 0. {
            continue;
        }
        // Fast conservative capsule AABB reject before exact nearest-point projection.
        let p = *point;
        let lo = body.start.min(body.end) - Vec3::splat(max_reach);
        let hi = body.start.max(body.end) + Vec3::splat(max_reach);
        if p.x < lo.x || p.x > hi.x || p.y < lo.y || p.y > hi.y || p.z < lo.z || p.z > hi.z {
            continue;
        }
        let (centre, body_radius) = nearest(body, p);
        if body_radius <= 0. {
            continue;
        }
        let reach = body_radius + margin;
        if reach <= 0. {
            continue;
        }
        let offset = p - centre;
        let dist_sq = offset.length_squared();
        if dist_sq < reach * reach {
            let distance = dist_sq.sqrt();
            let mut normal = if distance > 1e-6 { offset / distance } else { Vec3::ZERO };
            // Lazy preference chain: only evaluate prev_body / rest_point when needed.
            let pref = outward
                .or_else(|| {
                    prev_bodies.get(i).and_then(|prev_body| {
                        let (prev_centre, _) = nearest(prev_body, prev_point);
                        (prev_point - prev_centre).try_normalize()
                    })
                })
                .or_else(|| (rest_point - centre).try_normalize());
            if let Some(pref) = pref {
                let depth_frac = (1.0 - distance / reach).clamp(0.0, 1.0);
                if normal == Vec3::ZERO {
                    normal = pref;
                } else {
                    if distance < 0.35 * reach {
                        let w = (1.0 - distance / (0.35 * reach)).clamp(0.0, 1.0);
                        let sw = w * w * (3.0 - 2.0 * w);
                        normal = (normal * (1.0 - sw) + pref * sw).try_normalize().unwrap_or(pref);
                    }
                    let dot = normal.dot(pref);
                    if dot < 0.0 {
                        let tang = pref - normal * dot;
                        let slide = (-dot) * (0.35 + 0.65 * depth_frac);
                        normal = (normal + tang * slide).try_normalize().unwrap_or(pref);
                    }
                }
            }
            if normal == Vec3::ZERO {
                normal = (rest_point - centre).try_normalize().unwrap_or(Vec3::Z);
            }
            *point = centre + normal * reach;
            normal_acc += normal;
            touched = true;
        }
    }
    touched.then(|| normal_acc.try_normalize().unwrap_or(Vec3::Y))
}

fn between_into(a: &[LegContact], b: &[LegContact], t: f32, out: &mut Vec<LegContact>) {
    out.clear();
    if a.len() != b.len() {
        out.extend_from_slice(b);
        return;
    }
    out.extend(a.iter().zip(b).map(|(a, b)| LegContact {
        start: a.start.lerp(b.start, t),
        end: a.end.lerp(b.end, t),
        start_radius: b.start_radius,
        end_radius: b.end_radius,
    }));
}

/// Millisecond timestamps times the solver frequency: one tick is exactly 1000 units.
#[derive(Clone, Copy, Default)]
struct FrameSteps {
    remainder: u64,
    count: usize,
}

impl FrameSteps {
    fn advance(&mut self, elapsed_ms: Option<u64>) {
        let elapsed = elapsed_ms.map_or(1000, |ms| ms.saturating_mul(FREQUENCY));
        // Timestamps are truncated to whole milliseconds. Accept a tick in that last
        // fraction of a millisecond so 33, 33, 34 ms can each run two ticks at 30 FPS.
        let phase = elapsed_ms.map_or(FREQUENCY - 1, |_| self.remainder);
        let total = phase.saturating_add(elapsed);
        let due = total / 1000;
        self.count = due.min(MAX_STEPS as u64) as usize;
        self.remainder = total % 1000;
    }

    fn samples(self, now_ms: u64, subdivisions: usize) -> impl Iterator<Item = (f32, f32, bool, bool)> {
        // Sample from the last completed physics tick, including when several render frames
        // since that tick had no simulation work.
        let span = self.count as f64 * 1000. + self.remainder as f64 - (FREQUENCY - 1) as f64;
        (1..=self.count * subdivisions).map(move |i| {
            let offset = i as f64 * 1000. / subdivisions as f64;
            let t = (offset / span).min(1.);
            let ago = span - offset;
            let time = now_ms as f64 * 0.001 - ago / (1000. * FREQUENCY as f64);
            (t as f32, time as f32, i % subdivisions == 0, i == self.count * subdivisions)
        })
    }

    fn blend(self) -> f32 {
        (self.remainder.saturating_sub(FREQUENCY - 1)) as f32 / 1000.
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct Cell(i32, i32, i32);

struct Grid {
    size: f32,
    cells: HashMap<Cell, Vec<usize>>,
}

impl Grid {
    fn new(size: f32) -> Self {
        Self { size, cells: HashMap::new() }
    }
    fn cell(&self, p: Vec3) -> Cell {
        let c = (p / self.size).floor();
        Cell(c.x as i32, c.y as i32, c.z as i32)
    }
    fn insert(&mut self, p: Vec3, id: usize) {
        let cell = self.cell(p);
        self.cells.entry(cell).or_default().push(id);
    }
    /// Ids stored within `rings` cells of `p`.
    fn around(&self, p: Vec3, rings: i32) -> impl Iterator<Item = usize> + '_ {
        let Cell(x, y, z) = self.cell(p);
        (-rings..=rings).flat_map(move |dx| {
            (-rings..=rings).flat_map(move |dy| {
                (-rings..=rings).flat_map(move |dz| {
                    self.cells.get(&Cell(x + dx, y + dy, z + dz)).into_iter().flatten().copied()
                })
            })
        })
    }
}

struct Node {
    /// The vertex whose skinned position is the animated place of this node.
    vertex: usize,
    pinned: bool,
    /// Share of the way from the fixed edge to the farthest point of the cloth.
    depth: f32,
    /// Length of cloth between this node and the fixed edge.
    reach: f32,
    /// The fixed node this one hangs from.
    root: usize,
    /// The node next to this one on the way up to the fixed edge: the line the cloth hangs by.
    parent: Option<usize>,
    /// Where the node is in the shape the cloth was made in.
    rest: Vec3,
    /// Outward horizontal radial direction from the waist centerline (zero for non-tubular cloth).
    out_rest: Vec3,
    /// Straight distance to the fixed node it hangs from, in that shape.
    tether: f32,
    swing_depth: f32,
    radius: f32,
    half_edge: f32,
    margins: Vec<f32>,
}

struct Link {
    a: usize,
    b: usize,
    rest: f32,
}

struct Bind {
    vertex: usize,
    /// Where the vertex is in the shape the cloth was made in.
    rest: Vec3,
    /// Outward horizontal radial direction from the waist centerline (zero for non-tubular cloth).
    out_rest: Vec3,
    nodes: Box<[(usize, f32)]>,
    attachment_weight: f32,
    radius: f32,
    half_edge: f32,
    margins: Vec<f32>,
}

/// Length constraints on the rendered triangles. A UV split has one physical endpoint.
struct SurfaceEdges {
    /// `(a, b, share_of_a, rest_len_sq)`
    edges: Vec<(usize, usize, f32, f32)>,
    copies: Vec<(usize, usize)>,
    leg_floors: Vec<(usize, Vec<f32>)>,
}

impl SurfaceEdges {
    fn bind(rest: &[Vec3], indices: &[u32], binds: &[Bind], bodies: &[LegContact], limb_signs: &[f32], scale: f32) -> Self {
        let mut mobility = vec![0.; rest.len()];
        for bind in binds { mobility[bind.vertex] = bind.attachment_weight; }
        let mut at = HashMap::new();
        let mut copies = Vec::new();
        let mut vertex = vec![None; rest.len()];
        let mut pairs = Vec::new();
        for face in indices.chunks_exact(3) {
            let [a, b, c] = [face[0], face[1], face[2]].map(|v| {
                let v = v as usize;
                *vertex[v].get_or_insert_with(|| {
                    let key = (rest[v].to_array().map(|x| (x * 5000.0).round() as i64), mobility[v] > 0.);
                    let first = *at.entry(key).or_insert(v);
                    if first != v && mobility[v] > 0. { copies.push((first, v)); }
                    first
                })
            });
            for (a, b) in [(a, b), (b, c), (c, a)] {
                if a != b && mobility[a] + mobility[b] > 0. { pairs.push((a.min(b), a.max(b))); }
            }
        }
        pairs.sort_unstable();
        pairs.dedup();
        let mut edges = Vec::with_capacity(pairs.len());
        for (a, b) in pairs {
            let share = mobility[a] / (mobility[a] + mobility[b]);
            let rest_sq = rest[a].distance_squared(rest[b]);
            edges.push((a, b, share, rest_sq));
        }
        let capsule_eps_sq = (0.01 * scale).powi(2);
        let leg_floors = bodies.iter().zip(limb_signs).enumerate()
            .filter(|(_, (_, sign))| sign.is_finite())
            .map(|(ci, (body, &sign))| {
                let is_pelvis_cap = sign == 0.0 && body.start.distance_squared(body.end) > capsule_eps_sq;
                let floors = edges.iter().map(|&(a, b, _, _)| {
                    let mid = (rest[a] + rest[b]) * 0.5;
                    let base_clr = clearance(body, mid);
                    let (wc, _, wr) = nearest_body_wall(body, is_pelvis_cap, Vec3::Y, scale, mid);
                    let wall_clr = mid.distance(wc) - wr;
                    base_clr.min(wall_clr).min(0.)
                }).collect();
                (ci, floors)
            }).collect();
        Self { edges, copies, leg_floors }
    }

    /// Keep the span between vertices on the thigh/pelvis without pulling a fixed endpoint loose.
    fn lift_edges(&self, points: &mut [Vec3], eval: &ColliderEval<'_>) {
        let scale = eval.scale;
        for (ci, floors) in &self.leg_floors {
            let Some(body) = eval.bodies.get(*ci) else { continue };
            let Some(meta) = eval.cols.get(*ci) else { continue };
            let r_max = body.start_radius.max(body.end_radius);
            if r_max <= 0. {
                continue;
            }
            let (bmin, bmax) = (meta.c_min, meta.c_max);
            for (&(a, b, share, rest_sq), floor) in self.edges.iter().zip(floors) {
                let mid = (points[a] + points[b]) * 0.5;
                if mid.x <= bmin.x
                    || mid.x >= bmax.x
                    || mid.y <= bmin.y
                    || mid.y >= bmax.y
                    || mid.z <= bmin.z
                    || mid.z >= bmax.z
                {
                    continue;
                }
                let (centre, _, radius) = nearest_body_wall(body, meta.is_pelvis_cap, eval.up_dir, scale, mid);
                let reach = radius + floor - 0.0005 * scale;
                let normal = mid - centre;
                let distance_sq = normal.length_squared();
                if reach <= 0. || distance_sq >= reach * reach || distance_sq < 1e-14 { continue; }
                let distance = distance_sq.sqrt();
                let mut shift = (2. * (reach - distance)).min(0.008 * scale);
                if share == 0. || share == 1. {
                    let limit = if rest_sq >= (0.03 * scale).powi(2) { 1.25 } else { 2.5 };
                    shift = shift.min((rest_sq.sqrt() * limit - points[a].distance(points[b])).max(0.));
                }
                let correction = normal * (shift / distance);
                points[a] += correction * share;
                points[b] += correction * (1. - share);
            }
        }
    }

    fn limit(&self, points: &mut [Vec3], animated: &[Vec3], scale: f32, contact: impl Fn(&mut [Vec3])) {
        if self.edges.is_empty() {
            for &(first, v) in &self.copies {
                points[v] = points[first] + (animated[v] - animated[first]);
            }
            return;
        }
        // The rendered triangles keep the calibrated 2% stretch allowance (while capping loose-loose
        // edges against leg-bone animated stretch) and sync UV-split copies AFTER the final contact pass.
        let limits: Vec<_> = self
            .edges
            .iter()
            .map(|&(a, b, _, rest_sq)| {
                let anim_sq = animated[a].distance_squared(animated[b]);
                let base_sq = anim_sq.min(rest_sq * 1.15_f32.powi(2));
                base_sq * 1.02_f32.powi(2)
            })
            .collect();
        let short_thresh_sq = (0.015 * scale).powi(2);
        let max_passes = if self.edges.len() > 5000 { 12 } else { 40 };
        for pass in 0..max_passes {
            let mut strained = false;
            for j in 0..self.edges.len() {
                let i = if pass % 2 == 0 { j } else { self.edges.len() - 1 - j };
                let (a, b, share, _) = self.edges[i];
                let limit = limits[i];
                let delta = points[b] - points[a];
                let squared = delta.length_squared();
                if squared > limit && squared > 1e-14 {
                    let correction = delta * (1. - (limit / squared).sqrt());
                    points[a] += correction * share;
                    points[b] -= correction * (1. - share);
                    strained |= squared > limit * 1.05_f32.powi(2);
                }
            }
            if pass % 4 == 3 || !strained {
                // Before final contact projection, settle short pleat/lace edges (< 15 mm) that
                // were pulled open by adjacent panel edges without disturbing long convergence.
                if pass + 1 == max_passes || !strained {
                    for (i, &(a, b, share, rest_sq)) in self.edges.iter().enumerate() {
                        if rest_sq >= short_thresh_sq {
                            continue;
                        }
                        let limit = limits[i];
                        let delta = points[b] - points[a];
                        let squared = delta.length_squared();
                        if squared > limit * 1.15_f32.powi(2) && squared > 1e-14 {
                            let correction = delta * (1. - (limit / squared).sqrt());
                            points[a] += correction * share;
                            points[b] -= correction * (1. - share);
                        }
                    }
                }
                contact(points);
                if !strained && self.edges.iter().zip(&limits).all(|(&(a, b, _, _), &limit)| {
                    points[a].distance_squared(points[b]) <= limit * 1.05_f32.powi(2) + 1e-14
                }) {
                    break;
                }
            }
        }
        for &(first, v) in &self.copies {
            points[v] = points[first] + (animated[v] - animated[first]);
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum PhysicsKind {
    UpperCloth,
    LowerCloth,
    EarsTails,
    Breasts,
    Hair,
}

pub(super) struct Mesh {
    nodes: Vec<Node>,
    links: Vec<Link>,
    /// 1-ring simulation neighbors per node (from `links`).
    neighbors: Vec<Vec<usize>>,
    /// Pairs of nodes one node apart: kept from closing, they keep the cloth from folding.
    folds: Vec<Link>,
    binds: Vec<Bind>,
    surface: SurfaceEdges,
    /// Per-collider bind-pose limb orientation sign (`+1` downward limb, `-1` upward, `0` non-limb).
    limb_signs: Vec<f32>,
    /// Per-collider lateral limb group (`+1` left/positive-X limb, `-1` right/negative-X limb, `0` non-limb).
    limb_sides: Vec<i8>,
    rest_axes: Vec<Vec3>,
    /// Lowest endpoint of a leg collider on either side of the bind-pose waistband.
    feet: [Option<(usize, bool, Vec3)>; 2],
    thighs: [Option<(usize, LegContact)>; 2],
    swing: Option<SwingResponse>,
    drop: f32,
    /// Nearest node of every bound vertex.
    owner: HashMap<usize, usize>,
    grabbable: Vec<bool>,
    /// The loose nodes from the fixed edge down: every node after the one it hangs by.
    order: Vec<usize>,
    pub(super) kind: PhysicsKind,
}

fn relative_lift(rest_axes: &[Vec3], i: usize, body: &LegContact, carried: Quat) -> f32 {
    let Some(rest) = rest_axes.get(i) else { return 0.0 };
    let Some(posed) = (body.end - body.start).try_normalize() else { return 0.0 };
    if *rest == Vec3::ZERO { return 0.0; }
    1.0 - posed.dot(carried * *rest).clamp(0.0, 1.0)
}

/// The outer panel stays on the side of the thigh that it covered before the leg moved.
struct ThighSupport {
    rest: LegContact,
    prev: LegContact,
    posed: LegContact,
    rotation: Quat,
    sweep: Vec3,
    axis: Vec3,
    strength: f32,
}

impl ThighSupport {
    fn project(&self, point: &mut Vec3, rest_point: Vec3, outward: Vec3, radius: f32) -> Option<(Vec3, Vec3)> {
        let side = outward.dot(self.sweep);
        if side <= 0. { return None; }
        let (centre, t, rest_radius) = nearest_param(&self.rest, rest_point);
        if t <= 0. || t >= 1. { return None; }
        let offset = rest_point - centre;
        let Some(normal) = offset.try_normalize() else { return None };
        let facing = normal.dot(self.sweep).min(side);
        if facing <= 0. { return None; }
        let normal = self.rotation * normal;
        let tracking_t = if self.axis.dot(self.posed.end - self.posed.start) > 0. {
            t.min(0.5)
        } else { t.max(0.5) };
        let centre = self.posed.start.lerp(self.posed.end, tracking_t);
        let r = self.posed.start_radius + tracking_t * (self.posed.end_radius - self.posed.start_radius);
        let margin = (offset.length() - rest_radius).min(radius);
        let hip_fraction = if self.axis.dot(self.posed.end - self.posed.start) > 0. { t } else { 1. - t };
        let weight = self.strength * (facing * 3.).clamp(0., 1.) * (hip_fraction / 0.15).min(1.);
        let slack = (1. - weight) * self.rest.start.distance(self.rest.end);
        let from = *point - centre;
        let n_push = (r + margin - from.dot(normal) - slack).max(0.);
        let a_push = (-from.dot(self.axis) - radius - slack).max(0.);
        let delta = normal * n_push + self.axis * a_push;
        if delta.length_squared() > 1e-12 {
            *point += delta;
            let prev_centre = self.prev.start.lerp(self.prev.end, tracking_t);
            Some((delta.normalize(), centre - prev_centre))
        } else {
            None
        }
    }
}

impl Mesh {
    /// `bodies` are the colliders in the bind pose, in the same space as `rest`.
    /// `paint` marks the vertices that move; without it the lower part of the mesh does.
    pub fn bind(
        rest: &[Vec3],
        indices: &[u32],
        paint: Option<&[bool]>,
        settings: Option<&SkirtSettings>,
        scale: f32,
        fabric: &Fabric,
        bodies: &[LegContact],
    ) -> Option<Self> {
        if scale <= 0. || !scale.is_finite() {
            return None;
        }
        let mut used = vec![false; rest.len()];
        for &i in indices {
            *used.get_mut(i as usize)? = true;
        }
        let paint = paint.filter(|p| p.len() == rest.len());
        let (low, high) = rest.iter().zip(&used).filter(|(_, &u)| u)
            .fold((Vec3::splat(f32::INFINITY), Vec3::splat(f32::NEG_INFINITY)),
                |(lo, hi), (&p, _)| (lo.min(p), hi.max(p)));
        let mut movable: Vec<bool> = (0..rest.len())
            .map(|i| used[i] && paint.map_or(rest[i].y < low.y + (high.y - low.y) * 0.75, |p| p[i]))
            .collect();
        if !movable.iter().any(|&m| m) {
            return None;
        }
        // Fixed vertices that share a triangle with the cloth hold its upper edge.
        let mut edge = vec![false; rest.len()];
        for tri in indices.chunks_exact(3) {
            if tri.iter().any(|&i| movable[i as usize]) {
                for &i in tri {
                    edge[i as usize] = !movable[i as usize];
                }
            }
        }
        let spacing = match fabric.reduction {
            Some(ratio) => ((high - low).max_element() * ratio).max(0.024 * scale),
            None if fabric.spacing > 1e-4 => fabric.spacing * scale,
            None => SPACING * scale,
        };
        let mut fixed_edge = Grid::new(spacing);
        for (i, &boundary) in edge.iter().enumerate() {
            if boundary { fixed_edge.insert(rest[i], i); }
        }
        if let Some(anchors) = settings.and_then(|s| s.anchors.as_deref()) {
            edge.fill(false);
            for &i in anchors {
                if used.get(i).copied().unwrap_or(false) {
                    edge[i] = true;
                    movable[i] = false;
                } else {
                    return None;
                }
            }
        }
        // Welded connected components of active cloth triangles so UV seams on one continuous
        // shell stay in the same component while physically separate waist straps/tabs cannot
        // steal waist pins from the main skirt within `spacing`.
        let mut uf: Vec<usize> = (0..rest.len()).collect();
        let find = |uf: &mut [usize], mut x: usize| -> usize {
            while uf[x] != x {
                uf[x] = uf[uf[x]];
                x = uf[x];
            }
            x
        };
        let union = |uf: &mut [usize], a: usize, b: usize| {
            let (ra, rb) = (find(uf, a), find(uf, b));
            if ra != rb {
                if ra < rb { uf[rb] = ra; } else { uf[ra] = rb; }
            }
        };
        let weld_tol = (2e-4 * scale).max(1e-7);
        let weld_tol_sq = weld_tol * weld_tol;
        let mut weld_grid = Grid::new(weld_tol);
        for v in (0..rest.len()).filter(|&v| movable[v] || edge[v]) {
            for u in weld_grid.around(rest[v], 1) {
                if rest[u].distance_squared(rest[v]) <= weld_tol_sq {
                    union(&mut uf, u, v);
                }
            }
            weld_grid.insert(rest[v], v);
        }
        let mut v_max_edge = vec![0.0f32; rest.len()];
        for tri in indices.chunks_exact(3) {
            let [a, b, c] = [tri[0] as usize, tri[1] as usize, tri[2] as usize];
            for (u, v) in [(a, b), (b, c), (c, a)] {
                if (movable[u] || edge[u]) && (movable[v] || edge[v]) {
                    union(&mut uf, u, v);
                }
            }
            if movable[a] || movable[b] || movable[c] {
                for (u, v) in [(a, b), (b, c), (c, a)] {
                    let len = rest[u].distance(rest[v]);
                    v_max_edge[u] = v_max_edge[u].max(len);
                    v_max_edge[v] = v_max_edge[v].max(len);
                }
            }
        }
        let comp: Vec<usize> = (0..rest.len()).map(|v| find(&mut uf, v)).collect();
        let mov_comps: HashSet<usize> = (0..rest.len())
            .filter(|&v| movable[v])
            .map(|v| comp[v])
            .collect();
        if (0..rest.len()).any(|v| edge[v] && mov_comps.contains(&comp[v])) {
            for v in 0..rest.len() {
                if edge[v] && !mov_comps.contains(&comp[v]) {
                    edge[v] = false;
                }
            }
        }
        // Keep proxy node count bounded (~135 nodes) so dense skirt meshes never stall CPU on fast dances.
        let mut spacing = spacing;
        let (mut nodes, grid) = loop {
            let mut nodes: Vec<Node> = Vec::new();
            let mut grid = Grid::new(spacing);
            for pinned in [true, false] {
                let first = nodes.len();
                let candidates = if pinned { &edge } else { &movable };
                for v in (0..rest.len()).filter(|&v| candidates[v]) {
                    let taken = grid.around(rest[v], 1).any(|n| {
                        n >= first
                            && comp[nodes[n].vertex] == comp[v]
                            && rest[nodes[n].vertex].distance(rest[v]) < spacing
                    });
                    if !taken {
                        grid.insert(rest[v], nodes.len());
                        nodes.push(Node { vertex: v, pinned, depth: 0., reach: 0., root: 0, parent: None, rest: rest[v], out_rest: Vec3::ZERO, tether: 0., swing_depth: 0., radius: 0., half_edge: 0., margins: Vec::new() });
                    }
                }
            }
            let node_cap = if fabric.reduction.is_some() { 150 } else { 360 };
            if nodes.len() > node_cap && spacing < 0.18 * scale {
                let target = node_cap as f32 * 0.9;
                spacing *= ((nodes.len() as f32 / target).sqrt()).clamp(1.08, 1.8);
                continue;
            }
            break (nodes, grid);
        };
        if !nodes.iter().any(|n| n.pinned) {
            // A cloth without a fixed neighbour hangs from its own top, per connected component.
            let mut comp_top: HashMap<usize, f32> = HashMap::new();
            for node in &nodes {
                let c = comp[node.vertex];
                comp_top
                    .entry(c)
                    .and_modify(|y| *y = y.max(rest[node.vertex].y))
                    .or_insert(rest[node.vertex].y);
            }
            for node in &mut nodes {
                let top = comp_top[&comp[node.vertex]];
                node.pinned = rest[node.vertex].y > top - spacing;
            }
        }
        let place = |n: usize| rest[nodes[n].vertex];
        let support_sq = (2. * spacing).powi(2);
        // The nodes around every vertex of the cloth and of its fixed edge.
        let around = |v: usize| {
            let mut near: Vec<_> = grid.around(rest[v], 2)
                .map(|n| (n, place(n).distance_squared(rest[v])))
                .filter(|&(_, d)| d < support_sq)
                .collect();
            near.sort_by(|a, b| a.1.total_cmp(&b.1));
            near
        };
        let mut owner = HashMap::new();
        let mut near_nodes = HashMap::new();
        for v in (0..rest.len()).filter(|&v| movable[v] || edge[v]) {
            let near = around(v);
            if let Some(&(n, _)) = near.first() {
                owner.insert(v, n);
                near_nodes.insert(v, near);
            }
        }
        let mut pairs = HashSet::new();
        for tri in indices.chunks_exact(3) {
            for (a, b) in [(tri[0], tri[1]), (tri[1], tri[2]), (tri[2], tri[0])] {
                if let (Some(&a), Some(&b)) = (owner.get(&(a as usize)), owner.get(&(b as usize))) {
                    if a != b {
                        pairs.insert((a.min(b), a.max(b)));
                    }
                }
            }
        }
        // Neighbours in space are tied as well: layers and separate pieces move as one cloth.
        for a in 0..nodes.len() {
            for b in grid.around(place(a), 2) {
                if a < b && place(a).distance(place(b)) < spacing * 1.6 {
                    pairs.insert((a, b));
                }
            }
        }
        pairs.retain(|&(a, b)| !(nodes[a].pinned && nodes[b].pinned));
        let (mut reach, mut roots, mut parents) = Self::reach(&nodes, &pairs, &place);
        // A piece nothing ties to the fixed edge is hung from the nearest node that is tied.
        while let Some(loose) = (0..nodes.len()).find(|&n| !reach[n].is_finite()) {
            let anchor = (0..nodes.len())
                .filter(|&n| reach[n].is_finite())
                .min_by(|&a, &b| place(a).distance(place(loose)).total_cmp(&place(b).distance(place(loose))))?;
            pairs.insert((loose.min(anchor), loose.max(anchor)));
            (reach, roots, parents) = Self::reach(&nodes, &pairs, &place);
        }
        let longest = reach.iter().copied().fold(0., f32::max).max(1e-6);
        let mut links: Vec<Link> = pairs.iter().map(|&(a, b)| Link { a, b, rest: place(a).distance(place(b)) }).collect();
        links.sort_by_key(|l| (l.a, l.b));
        let mut neighbors = vec![Vec::new(); nodes.len()];
        for link in &links {
            neighbors[link.a].push(link.b);
            neighbors[link.b].push(link.a);
        }
        let mut folds = Vec::new();
        if fabric.bending > 0. {
            let mut across = HashSet::new();
            for near in &neighbors {
                for (i, &a) in near.iter().enumerate() {
                    for &b in &near[i + 1..] {
                        let pair = (a.min(b), a.max(b));
                        if !pairs.contains(&pair) && !(nodes[a].pinned && nodes[b].pinned) && across.insert(pair) {
                            folds.push(Link { a: pair.0, b: pair.1, rest: place(a).distance(place(b)) });
                        }
                    }
                }
            }
            folds.sort_by_key(|l| (l.a, l.b));
        }
        let positions: Vec<Vec3> = (0..nodes.len()).map(place).collect();
        let pin_count = nodes.iter().filter(|n| n.pinned).count().max(1) as f32;
        let belt_center = nodes.iter().filter(|n| n.pinned).map(|n| n.rest).sum::<Vec3>() / pin_count;
        let belt_y = belt_center.y;
        let (pin_lo, pin_hi) = nodes.iter().filter(|n| n.pinned).fold(
            (Vec3::splat(f32::INFINITY), Vec3::splat(f32::NEG_INFINITY)),
            |(lo, hi), n| (lo.min(n.rest), hi.max(n.rest)),
        );
        let tubular = (pin_hi.x - pin_lo.x) > 0.10 * scale && (pin_hi.z - pin_lo.z) > 0.06 * scale;
        let waist_r = nodes
            .iter()
            .filter(|n| n.pinned)
            .map(|n| (n.rest.x - belt_center.x).hypot(n.rest.z - belt_center.z))
            .fold(0.14 * scale, f32::max);
        let limb_signs: Vec<f32> = bodies
            .iter()
            .map(|body| {
                let axis = body.end - body.start;
                let len = axis.length();
                // Classify each collider relative to the skirt interior at rest:
                // - internal vertical leg capsules: +1 / -1
                // - internal pelvis / spherical buttocks colliders: 0
                // - external colliders outside the skirt cylinder (e.g. arms/elbows): NaN
                let upper = if body.start.y >= body.end.y { body.start } else { body.end };
                let mid = (body.start + body.end) * 0.5;
                let horiz = (upper.x - belt_center.x)
                    .hypot(upper.z - belt_center.z)
                    .min((mid.x - belt_center.x).hypot(mid.z - belt_center.z));
                // Spherical colliders (a == b, zero segment length) are never leg capsules;
                // buttocks spheres near hip height always retain torso/buttocks classification (0.0).
                if len <= 1e-4 * scale {
                    let in_buttocks_zone = mid.y >= belt_y - 0.30 * scale
                        && mid.y <= belt_y + 0.12 * scale
                        && horiz <= waist_r * 1.65;
                    return if in_buttocks_zone { 0.0 } else { f32::NAN };
                }
                let in_skirt_zone = upper.y <= belt_y + 0.08 * scale && horiz <= waist_r * 1.35;
                if !in_skirt_zone {
                    f32::NAN
                } else if len > 0.10 * scale {
                    let ny = axis.y / len;
                    if ny < -0.5 {
                        1.0
                    } else if ny > 0.5 {
                        -1.0
                    } else {
                        0.0
                    }
                } else {
                    0.0
                }
            })
            .collect();
        for (i, node) in nodes.iter_mut().enumerate() {
            node.reach = reach[i];
            node.root = roots[i];
            node.parent = parents[i];
            node.tether = positions[i].distance(positions[roots[i]]);
            node.swing_depth = (belt_y - positions[i].y).clamp(0., reach[i]);
            node.depth = reach[i] / longest;
            node.radius = fabric.radius_at(node.depth) * scale;
            let me = v_max_edge[node.vertex];
            node.half_edge = if me > 0.022 * scale { 0.5 * me.min(0.068 * scale) } else { 0.0 };
            node.margins = margins_with_sag(positions[i], node.radius, me, scale, &limb_signs, bodies);
            if tubular {
                let radial = Vec3::new(positions[i].x - belt_center.x, 0., positions[i].z - belt_center.z);
                if radial.length() > 0.03 * scale {
                    node.out_rest = radial.normalize();
                }
            }
        }
        let mut binds = Vec::new();
        let mut grabbable = vec![false; rest.len()];
        for v in (0..rest.len()).filter(|&v| movable[v]) {
            let Some(near) = near_nodes.get(&v) else { continue };
            // Fade a node's weight to zero where it leaves the neighbourhood. Dropping the
            // fourth-nearest node at full weight used to pull adjacent lace vertices apart.
            let mut picked: Box<[_]> = near.iter().map(|&(n, d)| (n, (1. - d / support_sq).powi(3))).collect();
            let total: f32 = picked.iter().map(|&(_, w)| w).sum();
            for (_, weight) in &mut picked { *weight /= total; }
            // The render mesh can have stitches much shorter than a simulation cell.
            // Approach the painted attachment continuously across that cell.
            let gap = fixed_edge.around(rest[v], 1)
                .map(|i| rest[i].distance_squared(rest[v])).fold(spacing * spacing, f32::min);
            let t = (gap.sqrt() / spacing).clamp(0., 1.);
            let attachment_weight = t * t * (3. - 2. * t);
            let skin = fabric.radius[0] * 0.5 * scale;
            grabbable[v] = !nodes[near[0].0].pinned && nodes[near[0].0].reach >= GRAB_REACH * spacing;
            let out_rest = if tubular {
                let radial = Vec3::new(rest[v].x - belt_center.x, 0., rest[v].z - belt_center.z);
                if radial.length() > 0.03 * scale { radial.normalize() } else { Vec3::ZERO }
            } else {
                Vec3::ZERO
            };
            let me = v_max_edge[v];
            let half_edge = if me > 0.022 * scale { 0.5 * me.min(0.068 * scale) } else { 0.0 };
            binds.push(Bind {
                vertex: v,
                rest: rest[v],
                out_rest,
                nodes: picked,
                attachment_weight,
                radius: skin,
                half_edge,
                margins: margins_with_sag(rest[v], skin, me, scale, &limb_signs, bodies),
            });
        }
        let mut order: Vec<usize> = (0..nodes.len()).filter(|&n| !nodes[n].pinned && nodes[n].parent.is_some()).collect();
        order.sort_by(|&a, &b| nodes[a].reach.total_cmp(&nodes[b].reach));
        let surface = SurfaceEdges::bind(rest, indices, &binds, bodies, &limb_signs, scale);
        let drop = nodes.iter().map(|n| n.swing_depth).fold(0., f32::max);
        let swing = settings.and_then(|s| s.swing).filter(|_| drop > 1e-5 * scale);
        let mut feet: [Option<(usize, bool, Vec3)>; 2] = [None; 2];
        let mut thighs: [Option<(usize, LegContact)>; 2] = [None; 2];
        for (ci, (body, sign)) in bodies.iter().zip(&limb_signs).enumerate() {
            if !sign.is_finite() || *sign == 0. { continue; }
            let end = body.end.y < body.start.y;
            let point = if end { body.end } else { body.start };
            let slot = &mut feet[usize::from(point.x > belt_center.x)];
            if slot.is_none_or(|(_, _, previous)| point.y < previous.y) { *slot = Some((ci, end, point)); }
            let slot = &mut thighs[usize::from(point.x > belt_center.x)];
            let hip = body.start.y.max(body.end.y);
            if slot.is_none_or(|(_, previous)| hip > previous.start.y.max(previous.end.y)) { *slot = Some((ci, *body)); }
        }
        let limb_sides: Vec<i8> = bodies
            .iter()
            .zip(&limb_signs)
            .map(|(body, &sign)| {
                if !sign.is_finite() || sign == 0. {
                    0
                } else if (body.start.x + body.end.x) * 0.5 >= belt_center.x {
                    1
                } else {
                    -1
                }
            })
            .collect();
        Some(Self {
            nodes,
            links,
            neighbors,
            folds,
            binds,
            surface,
            limb_signs,
            limb_sides,
            rest_axes: bodies.iter().map(|b| (b.end - b.start).normalize_or_zero()).collect(),
            feet,
            thighs,
            swing,
            drop,
            owner,
            grabbable,
            order,
            kind: PhysicsKind::LowerCloth,
        })
    }

    /// Length of cloth from every node to the nearest fixed one; infinite where nothing ties them.
    fn reach(nodes: &[Node], pairs: &HashSet<(usize, usize)>, place: &dyn Fn(usize) -> Vec3) -> (Vec<f32>, Vec<usize>, Vec<Option<usize>>) {
        let mut neighbours = vec![Vec::new(); nodes.len()];
        for &(a, b) in pairs {
            let length = place(a).distance(place(b));
            neighbours[a].push((b, length));
            neighbours[b].push((a, length));
        }
        // Equal-length paths to different anchors must choose the same parent on each load.
        for connected in &mut neighbours { connected.sort_unstable_by_key(|&(other, _)| other); }
        let mut reach: Vec<f32> = nodes.iter().map(|n| if n.pinned { 0. } else { f32::INFINITY }).collect();
        let mut roots: Vec<usize> = (0..nodes.len()).collect();
        let mut parents: Vec<Option<usize>> = vec![None; nodes.len()];
        let mut open: Vec<usize> = (0..nodes.len()).filter(|&n| nodes[n].pinned).collect();
        while let Some(n) = open.pop() {
            for &(m, length) in &neighbours[n] {
                if reach[n] + length < reach[m] - 1e-7 {
                    reach[m] = reach[n] + length;
                    roots[m] = roots[n];
                    parents[m] = Some(n);
                    open.push(m);
                }
            }
        }
        (reach, roots, parents)
    }

    /// Length of cloth between `vertex` and the fixed edge it hangs from.
    pub fn length(&self, vertex: usize) -> f32 {
        self.owner.get(&vertex).map_or(0., |&n| self.nodes[n].reach)
    }
    pub fn can_grab(&self, vertex: usize) -> bool {
        self.grabbable.get(vertex).copied().unwrap_or(false)
    }
    pub fn is_movable(&self, vertex: usize) -> bool {
        self.binds.binary_search_by_key(&vertex, |b| b.vertex).is_ok()
    }
    fn raised_side(&self, bodies: &[LegContact], turn: Quat) -> f32 {
        let [Some(a), Some(b)] = self.feet else { return 0. };
        let endpoint = |(ci, end, _): (usize, bool, Vec3)| bodies.get(ci).map(|c| if end { c.end } else { c.start });
        let (Some(pa), Some(pb)) = (endpoint(a), endpoint(b)) else { return 0. };
        let displacement = turn.inverse() * (pb - pa) - (b.2 - a.2);
        let span = (0.4 * self.drop).max(1e-5);
        // A sideways step separates the legs before the ankle gains appreciable height.
        let height = (displacement.y.abs() / span).min(1.).sqrt();
        let separation = (displacement.x.abs() / (0.15 * span)).min(1.);
        displacement.y.signum() * height * separation
    }
    fn thigh_supports(&self, prev_bodies: &[LegContact], bodies: &[LegContact], turn: Quat) -> [Option<ThighSupport>; 2] {
        let raised = self.raised_side(bodies, turn);
        [0, 1].map(|side| {
            let entry = self.thighs[side];
            let (ci, rest) = entry?;
            let posed = *bodies.get(ci)?;
            let prev = prev_bodies.get(ci).copied().unwrap_or(posed);
            let bind_axis = (rest.end - rest.start).try_normalize()?;
            let posed_axis = (posed.end - posed.start).try_normalize()?;
            let axis = posed_axis * self.limb_signs[ci];
            let local = turn.inverse() * axis;
            let shift = local - bind_axis * self.limb_signs[ci];
            let sweep = Vec3::new(shift.x, 0., shift.z).try_normalize()?;
            let raised_weight = if side == 0 { -raised } else { raised };
            let strength = ((1. - (turn * bind_axis).dot(posed_axis) - 0.005) / 0.15).clamp(0., 1.) * raised_weight.max(0.);
            (strength > 0.).then(|| ThighSupport { rest, prev, posed, axis, sweep, strength,
                rotation: Quat::from_rotation_arc(turn * bind_axis, posed_axis) * turn })
        })
    }
    #[cfg(test)]
    pub(super) fn is_bound(&self, vertex: usize) -> bool {
        self.binds.iter().any(|b| b.vertex == vertex)
    }
}

#[derive(Clone, Copy)]
struct ArmPivot {
    parent_node: usize,
    axis_local: Vec3,
}

struct Bone {
    node: usize,
    /// Index of the parent bone in the chain.
    parent: Option<usize>,
    /// Distance to the parent, metres.
    length: f32,
    depth: f32,
    /// Stays where the animation puts it relative to its parent.
    rigid: bool,
    /// The particle this bone turns to: a child bone or its own tail.
    aim: Option<usize>,
    /// Tail of a bone without children, in the space of that bone.
    tail: Option<Vec3>,
    /// The bone of the body this strand hangs from, and the straight distance to it as made.
    root: usize,
    tether: f32,
    radius: f32,
    margins: Vec<f32>,
    mid_margins: Vec<f32>,
    /// For sleeve roots offset far off an arm bone (e.g. Miyabi's Sleeve_0_*_R), allows the root
    /// itself to pivot around the arm axis toward gravity instead of sticking rigidly upward.
    arm_pivot: Option<ArmPivot>,
}

pub(super) struct Chain {
    /// A bone the strands hang from and the way that is down in its own space, as made.
    upright: (usize, Vec3),
    fabric: Fabric,
    colliders: Vec<usize>,
    /// Bones with parents first, then the tails of the last bones.
    bones: Vec<Bone>,
    /// Distance constraints of a sewn panel, including its longitudinal segments.
    seams: Vec<(Link, f32)>,
    /// Corresponding segments of neighbouring columns bend together across the panel.
    bends: Vec<(usize, usize, usize, usize)>,
    /// The tangent across each column's fixed edge, in the authored root order.
    cross_roots: Vec<(usize, usize)>,
    /// Free-draping cloth (sleeves, back capes, coat flaps) that hangs naturally under gravity
    /// instead of holding an elevated T-pose rest angle horizontally.
    pub(super) drape: bool,
    pub(super) kind: PhysicsKind,
    /// Optional VRM `center` reference bone whose translation is carried rigidly into the strand
    /// (matching VRM SpringBone `centerTransformIndex`).
    pub(super) center: Option<usize>,
    /// Native VRM SpringBone skirt chain that runs automatically when the forced mesh-skirt
    /// solver (`PhysicsKind::LowerCloth`) is disabled by the user.
    pub(super) skirt_fallback: bool,
}

impl Chain {
    pub(super) fn sewn_panel_nodes(&self) -> impl Iterator<Item = usize> + '_ {
        let panel = self.kind == PhysicsKind::UpperCloth && self.fabric.connection() >= 2;
        self.bones.iter().filter(move |b| panel && b.tail.is_none()
            && (b.parent.is_some() || self.fabric.root_rotation > 0.)).map(|b| b.node)
    }

    pub fn nodes(&self) -> impl Iterator<Item = usize> + '_ {
        self.bones.iter().map(|b| b.node)
    }

    /// Attach gravity-pivoting arm anchors to drape roots that sit significantly off their parent
    /// arm bone axis (e.g. wide kimono sleeves whose first spring bone starts 7-8 cm below the arm).
    pub fn attach_arm_pivots(
        &mut self,
        parents: &[Option<usize>],
        rest: &[Mat4],
        arm_segments: &[(usize, usize)],
    ) {
        for bone in &mut self.bones {
            if bone.parent.is_some() || bone.tail.is_some() {
                continue;
            }
            // Rigify may insert a split arm bone (e.g. .001) between the root and the segment.
            let mut node = bone.node;
            let mut arm_segment = None;
            for _ in 0..2 {
                let Some(parent) = parents.get(node).copied().flatten() else { break };
                if let Some(&segment) = arm_segments.iter().find(|&&(arm, _)| arm == parent) {
                    arm_segment = Some(segment);
                    break;
                }
                node = parent;
            }
            let Some((parent_node, child_node)) = arm_segment else { continue };
            let inv = rest[parent_node].inverse();
            let t_local = inv.transform_point3(rest[bone.node].w_axis.truncate());
            let child_local = inv.transform_point3(rest[child_node].w_axis.truncate());
            let Some(axis_local) = child_local.try_normalize() else {
                continue;
            };
            let axial = t_local.dot(axis_local);
            let radial = t_local - axis_local * axial;
            let radial_len = radial.length();
            if radial_len > 0.035 && radial_len < 0.25 {
                bone.arm_pivot = Some(ArmPivot {
                    parent_node,
                    axis_local,
                });
            }
        }
    }
    /// `order` lists nodes with parents first; `rest` are their bind-pose matrices and
    /// `bodies` every collider in that pose, both in metres.
    pub fn bind(
        roots: &[usize],
        tips: &HashMap<usize, Vec3>,
        parents: &[Option<usize>],
        order: &[usize],
        rest: &[Mat4],
        fabric: Fabric,
        colliders: Vec<usize>,
        bodies: &[LegContact],
    ) -> Option<Self> {
        Self::bind_excluding(roots, &HashSet::new(), tips, parents, order, rest, fabric, colliders, bodies)
    }

    /// Like `bind`, but stops descending whenever a child node is listed in `exclude` (e.g. a root
    /// owned by another spring group) so no bone subtree is ever simulated twice.
    pub fn bind_excluding(
        roots: &[usize],
        exclude: &HashSet<usize>,
        tips: &HashMap<usize, Vec3>,
        parents: &[Option<usize>],
        order: &[usize],
        rest: &[Mat4],
        fabric: Fabric,
        colliders: Vec<usize>,
        bodies: &[LegContact],
    ) -> Option<Self> {
        let origin = |node: usize| rest[node].w_axis.truncate();
        let mut slots: HashMap<usize, usize> = HashMap::new();
        let mut bones: Vec<Bone> = Vec::new();
        for &node in order {
            let is_root = roots.contains(&node);
            if !is_root && exclude.contains(&node) {
                continue;
            }
            let parent = if is_root {
                None
            } else {
                parents[node].and_then(|p| slots.get(&p).copied())
            };
            if parent.is_none() && !is_root {
                continue;
            }
            slots.insert(node, bones.len());
            bones.push(Bone {
                node,
                parent,
                length: parent.map_or(0., |p| origin(node).distance(origin(bones[p].node))),
                depth: 0.,
                rigid: parent.is_none(),
                aim: None,
                tail: None,
                root: parent.map_or(bones.len(), |p| bones[p].root),
                tether: 0.,
                radius: 0.,
                margins: Vec::new(),
                mid_margins: Vec::new(),
                arm_pivot: None,
            });
        }
        if bones.is_empty() {
            return None;
        }
        let mut children = vec![Vec::new(); bones.len()];
        for (i, bone) in bones.iter().enumerate() {
            if let Some(p) = bone.parent {
                children[p].push(i);
            }
        }
        for (i, kids) in children.iter().enumerate() {
            match kids.as_slice() {
                [] => {
                    let node = bones[i].node;
                    let tail = if let Some(&tip) = tips.get(&node) {
                        tip
                    } else if fabric.connection() >= 2 {
                        continue;
                    } else {
                        // A strand without an authored end continues along its last segment.
                        let from = bones[i].parent.map(|p| bones[p].node).or(parents[node]);
                        let along = from.map_or(Vec3::NEG_Y, |p| origin(node) - origin(p));
                        let offset = along.try_normalize().unwrap_or(Vec3::NEG_Y) * along.length().clamp(0.02, 0.12);
                        rest[node].inverse().transform_vector3(offset)
                    };
                    let length = rest[node].transform_vector3(tail).length();
                    let root = bones[i].root;
                    bones[i].aim = Some(bones.len());
                    bones.push(Bone {
                        node,
                        parent: Some(i),
                        length,
                        depth: 0.,
                        rigid: false,
                        aim: None,
                        tail: Some(tail),
                        root,
                        tether: 0.,
                        radius: 0.,
                        margins: Vec::new(),
                        mid_margins: Vec::new(),
                        arm_pivot: None,
                    });
                }
                &[only] if bones[only].length > 1e-5 => bones[i].aim = Some(only),
                // Branching chain joint (e.g. split hair strands `G_Hair08b`): aim along the
                // longest child and keep all child branches dynamic instead of freezing them rigid.
                kids => {
                    bones[i].aim = kids
                        .iter()
                        .copied()
                        .max_by(|&a, &b| bones[a].length.total_cmp(&bones[b].length))
                        .filter(|&k| bones[k].length > 1e-5);
                }
            }
        }
        let mut travelled = vec![0f32; bones.len()];
        for i in 0..bones.len() {
            travelled[i] = bones[i].parent.map_or(0., |p| travelled[p] + bones[i].length);
        }
        let longest = travelled.iter().copied().fold(0., f32::max).max(1e-6);
        let listed: Vec<LegContact> = colliders.iter().filter_map(|&i| bodies.get(i).copied()).collect();
        let position = |bone: &Bone| bone.tail.map_or_else(|| origin(bone.node), |tail| rest[bone.node].transform_point3(tail));
        for i in 0..bones.len() {
            let place = position(&bones[i]);
            bones[i].depth = travelled[i] / longest;
            bones[i].tether = place.distance(origin(bones[bones[i].root].node));
            bones[i].radius = fabric.radius_at(bones[i].depth);
            bones[i].margins = margins(place, bones[i].radius, &listed);
            if let Some(p) = bones[i].parent {
                let mid_place = (place + position(&bones[p])) * 0.5;
                bones[i].mid_margins = margins(mid_place, bones[i].radius, &listed);
            }
        }
        let mut seams = Vec::new();
        let mut bends = Vec::new();
        let mode = fabric.connection();
        let mut cross_roots: Vec<_> = if mode >= 2 { (0..bones.len()).map(|i| (i, i)).collect() } else { Vec::new() };
        if mode != 0 {
            // Adjacent roots are listed across the panel. Crosswise and diagonal links
            // keep each row from sliding sideways relative to the row above it.
            let mut row = vec![0usize; bones.len()];
            for i in 0..bones.len() {
                row[i] = bones[i].parent.map_or(0, |p| row[p] + 1);
            }
            let mut columns = roots.to_vec();
            if mode == 2 && roots.len() > 2 {
                columns.push(roots[0]);
            }
            for pair in columns.windows(2).filter(|_| mode >= 2) {
                let (Some(&a), Some(&b)) = (slots.get(&pair[0]), slots.get(&pair[1])) else { continue };
                cross_roots[a].1 = b;
                cross_roots[b].0 = a;
                for (i, left) in bones.iter().enumerate().filter(|(_, bone)| bone.root == a) {
                    for (j, right) in bones.iter().enumerate().filter(|(_, bone)| bone.root == b) {
                        let neighbours = row[i] == row[j] || row[i] == row[j] + 1
                            || (left.aim.is_none() && row[j] == row[i] + 1);
                        if neighbours && !(left.rigid && right.rigid) {
                            let stiffness = fabric.distance_at((left.depth + right.depth) * 0.5);
                            // The diagonal carries shear across the cell. The longitudinal and
                            // transverse threads carry the stronger axial length constraint.
                            let stiffness = if row[i] == row[j] { stiffness } else { stiffness * std::f32::consts::FRAC_1_SQRT_2 };
                            seams.push((Link { a: i, b: j, rest: position(left).distance(position(right)) }, stiffness));
                        }
                        if row[i] == row[j] && !left.rigid && !right.rigid && fabric.bending > 0. {
                            if let (Some(p), Some(q)) = (left.parent, right.parent) {
                                bends.push((i, p, j, q));
                            }
                        }
                    }
                }
            }
            if mode == 1 {
                // Automatic cloth and older packages with only a sewn flag use proximity.
                for (i, left) in bones.iter().enumerate().filter(|(_, bone)| !bone.rigid) {
                    let mut near: Vec<_> = bones.iter().enumerate()
                        .filter(|(j, right)| !right.rigid && left.root != right.root && row[i] == row[*j])
                        .map(|(j, right)| (j, position(left).distance(position(right)))).collect();
                    near.sort_by(|a, b| a.1.total_cmp(&b.1));
                    for &(j, length) in near.iter().take(2) {
                        let (a, b) = (i.min(j), i.max(j));
                        if !seams.iter().any(|(link, _)| (a, b) == (link.a, link.b)) {
                            seams.push((Link { a, b, rest: length }, 0.68));
                        }
                    }
                }
            }
            if mode >= 2 {
                for (i, bone) in bones.iter().enumerate().filter(|(_, b)| !b.rigid) {
                    if let Some(p) = bone.parent {
                        let stiffness = fabric.distance_at((bones[p].depth + bone.depth) * 0.5);
                        seams.push((Link { a: p, b: i, rest: bone.length }, stiffness));
                    }
                }
            }
        }
        let carrier = bones[0].node;
        let upright = (carrier, Quat::from_mat4(&rest[carrier]).inverse() * Vec3::NEG_Y);
        Some(Self {
            upright,
            fabric,
            colliders,
            bones,
            seams,
            bends,
            cross_roots,
            drape: false,
            kind: PhysicsKind::UpperCloth,
            center: None,
            skirt_fallback: false,
        })
    }
}

struct Cloth {
    points: Vec<Vec3>,
    previous: Vec<Vec3>,
    previous_h: f32,
    was_touched: Vec<bool>,
    shown_blend: f32,
    surface_offsets: Vec<Vec3>,
    rendered: Vec<Vec3>,
    #[cfg(test)]
    displayed_bodies: Vec<LegContact>,
    surface_turn: Quat,
    surface_ms: u64,
    leg_recovery: Vec<f32>,
    surface_release: f32,
    animated: Vec<Vec3>,
    bodies: Vec<LegContact>,
    held: Vec<(usize, Vec3)>,
    shown_nodes: Vec<Vec3>,
    grab: Option<HemGrab>,
    /// Smooth 0..1 lifted-leg contact envelope per node (prevents binary on/off chattering
    /// when a node rests near the surface of a stationary raised thigh).
    contact_hold: Vec<f32>,
    display: Deformation,
    swing: Swing,
    /// How what carries the cloth is turned from the shape the cloth was made in.
    turn: Quat,
}

struct HemGrab {
    vertex: usize,
    start: Vec3,
    goal_start: Vec3,
    axis_center: Vec3,
    up_dir: Vec3,
    out_dir: Vec3,
    /// `(vertex_idx, start_node_pos, outward_unit_dir, start_radial_dist, weight)`.
    patch: Vec<(usize, Vec3, Vec3, f32, f32)>,
}

/// Computes smooth 2D local-neighborhood surface frames via polar decomposition over each node's
/// 1-ring simulation neighbors, eliminating 1D spanning-tree flip singularities and branch twist.
fn update_local_turns(mesh: &Mesh, points: &[Vec3], carried: Quat, turns: &mut [Quat]) {
    for &i in &mesh.order {
        let node = &mesh.nodes[i];
        let parent = node.parent.unwrap();
        let seed = turns[parent];
        let mut a = glam::Mat3::ZERO;
        let mut count = 0usize;
        for &j in &mesh.neighbors[i] {
            let q = mesh.nodes[j].rest - node.rest;
            let p = points[j] - points[i];
            if q.length_squared() > 1e-10 && p.length_squared() > 1e-10 {
                a.x_axis += p * q.x;
                a.y_axis += p * q.y;
                a.z_axis += p * q.z;
                count += 1;
            }
        }
        if count == 0 {
            turns[i] = seed;
            continue;
        }
        let s_mat = glam::Mat3::from_quat(seed);
        let reg = 1e-4;
        a.x_axis += s_mat.x_axis * reg;
        a.y_axis += s_mat.y_axis * reg;
        a.z_axis += s_mat.z_axis * reg;

        let mut turn = seed;
        for _ in 0..6 {
            let r = glam::Mat3::from_quat(turn);
            let trace = r.x_axis.dot(a.x_axis) + r.y_axis.dot(a.y_axis) + r.z_axis.dot(a.z_axis);
            let cross = r.x_axis.cross(a.x_axis) + r.y_axis.cross(a.y_axis) + r.z_axis.cross(a.z_axis);
            let omega = cross / (trace.abs() + 1e-6);
            let angle = omega.length();
            if angle < 1e-5 || !angle.is_finite() {
                break;
            }
            let step = angle.min(0.6);
            turn = (Quat::from_axis_angle(omega / angle, step) * turn).normalize();
        }
        if !turn.is_finite() {
            turn = seed;
        }
        let rel = (carried.inverse() * turn).normalize();
        let rel_angle = 2.0 * rel.w.abs().clamp(0.0, 1.0).acos();
        if rel_angle > 1.35 {
            turn = carried.slerp(turn, 1.35 / rel_angle).normalize();
        }
        turns[i] = turn;
    }
}

/// The turn that best takes the fixed edge of the made shape to where the body holds it now.
/// Adds the loose-cloth centroid vector relative to the pinned centroid so flat waistbands
/// still define a full-rank 3D orientation and can never flip upside down during a dance.
fn carrier(mesh: &Mesh, animated: &[Vec3], turn: Quat) -> Quat {
    let fixed: Vec<usize> = (0..mesh.nodes.len()).filter(|&n| mesh.nodes[n].pinned).collect();
    if fixed.len() < 3 {
        return if turn.is_finite() && turn.length_squared() > 1e-8 { turn.normalize() } else { Quat::IDENTITY };
    }
    let count = fixed.len() as f32;
    let made = fixed.iter().map(|&n| mesh.nodes[n].rest).sum::<Vec3>() / count;
    let held = fixed.iter().map(|&n| animated[n]).sum::<Vec3>() / count;
    let mut a = glam::Mat3::ZERO;
    for &n in &fixed {
        let (p, q) = (animated[n] - held, mesh.nodes[n].rest - made);
        a.x_axis += p * q.x;
        a.y_axis += p * q.y;
        a.z_axis += p * q.z;
    }
    // Anchor the vertical axis using the skinned movable cloth centroid so planar waistbands
    // cannot flip 180° upside down when spinning or bending in a dance.
    let loose_count = mesh.nodes.len().saturating_sub(fixed.len());
    if loose_count > 0 {
        let inv = 1. / loose_count as f32;
        let made_loose = mesh.nodes.iter().filter(|n| !n.pinned).map(|n| n.rest).sum::<Vec3>() * inv;
        let held_loose = mesh.nodes.iter().enumerate().filter(|(_, n)| !n.pinned).map(|(i, _)| animated[i]).sum::<Vec3>() * inv;
        let (p_down, q_down) = (held_loose - held, made_loose - made);
        let weight = count * 0.25;
        a.x_axis += p_down * (q_down.x * weight);
        a.y_axis += p_down * (q_down.y * weight);
        a.z_axis += p_down * (q_down.z * weight);
    }
    let score = |q: Quat| {
        let r = glam::Mat3::from_quat(q);
        r.x_axis.dot(a.x_axis) + r.y_axis.dot(a.y_axis) + r.z_axis.dot(a.z_axis)
    };
    let prev = if turn.is_finite() && turn.length_squared() > 1e-8 {
        turn.normalize()
    } else {
        Quat::IDENTITY
    };
    let seeds = [
        prev,
        Quat::IDENTITY,
        Quat::from_rotation_y(std::f32::consts::PI),
        Quat::from_rotation_y(std::f32::consts::FRAC_PI_2),
        Quat::from_rotation_y(-std::f32::consts::FRAC_PI_2),
        Quat::from_rotation_x(std::f32::consts::FRAC_PI_2),
        Quat::from_rotation_x(-std::f32::consts::FRAC_PI_2),
        Quat::from_rotation_z(std::f32::consts::FRAC_PI_2),
        Quat::from_rotation_z(-std::f32::consts::FRAC_PI_2),
    ];
    let mut turn = prev;
    let prev_score = score(prev);
    let mut best_score = prev_score;
    for &seed in &seeds[1..] {
        let s = score(seed);
        if s > best_score {
            best_score = s;
            turn = seed;
        }
    }
    if prev_score > 0. && prev_score >= best_score * 0.999 {
        turn = prev;
    }
    for _ in 0..16 {
        let r = glam::Mat3::from_quat(turn);
        let trace = r.x_axis.dot(a.x_axis) + r.y_axis.dot(a.y_axis) + r.z_axis.dot(a.z_axis);
        let cross = r.x_axis.cross(a.x_axis) + r.y_axis.cross(a.y_axis) + r.z_axis.cross(a.z_axis);
        let omega = cross / (trace.abs() + 1e-6);
        let angle = omega.length();
        if angle < 1e-6 || !angle.is_finite() {
            break;
        }
        let step = angle.min(0.8);
        turn = (Quat::from_axis_angle(omega / angle, step) * turn).normalize();
    }
    if turn.is_finite() { turn } else { Quat::IDENTITY }
}

/// `from` turned towards `to` by `share` of the angle between them, and then as much further
/// as it takes to stand within `limit` of `to`. Both are unit vectors.
fn towards(from: Vec3, to: Vec3, share: f32, limit: Option<f32>) -> Vec3 {
    let angle = from.angle_between(to);
    if !(angle > 1e-5) {
        return to;
    }
    let mut left = angle * (1. - share.clamp(0., 1.));
    if let Some(limit) = limit {
        left = left.min(limit);
    }
    let axis = to.cross(from);
    if axis.length_squared() < 1e-12 {
        // Opposite: any way round is as good.
        return if left < angle { to } else { from };
    }
    (Quat::from_axis_angle(axis.normalize(), left) * to).normalize()
}

struct Strand {
    points: Vec<Vec3>,
    previous: Vec<Vec3>,
    animated: Vec<Vec3>,
    root_turns: Vec<Quat>,
    bodies: Vec<LegContact>,
    display: Deformation,
    tipped: f32,
    center_pos: Vec3,
    was_touched: Vec<bool>,
    contact_hold: Vec<f32>,
}

fn bone_rot(m: &Mat4) -> Quat {
    let x = m.x_axis.truncate().try_normalize();
    let y = m.y_axis.truncate().try_normalize();
    let z = m.z_axis.truncate().try_normalize();
    if let (Some(x), Some(y), Some(z)) = (x, y, z) {
        let q = Quat::from_mat3(&glam::Mat3::from_cols(x, y, z));
        if q.is_finite() && q.length_squared() > 1e-8 {
            return q.normalize();
        }
    }
    Quat::IDENTITY
}

/// Offsets from the animated pose at the last two ticks. Interpolating those offsets keeps
/// the attachment on the current animation even on a frame without a physics tick.
struct Deformation {
    previous: Vec<(Vec3, Quat)>,
    current: Vec<(Vec3, Quat)>,
}

impl Deformation {
    fn new(count: usize, turn: Quat) -> Self {
        let current = vec![(Vec3::ZERO, turn); count];
        Self { previous: current.clone(), current }
    }

    fn record(&mut self, points: &[Vec3], targets: &[Vec3], turns: &[Quat]) {
        std::mem::swap(&mut self.previous, &mut self.current);
        for i in 0..points.len() {
            self.current[i] = (points[i] - targets[i], turns[i]);
        }
    }

    fn at(&self, index: usize, t: f32) -> (Vec3, Quat) {
        let (a, b) = (self.previous[index], self.current[index]);
        (a.0.lerp(b.0, t), a.1.slerp(b.1, t))
    }
}

/// The air reaches this far around the pointer, metres.
const WIND_RADIUS: f32 = 0.22;
/// Acceleration of a free end in a wind of one metre per second.
const WIND_PUSH: f32 = 1.2;

/// Air stirred by the pointer: it blows the way the pointer moves, around where the pointer is.
#[derive(Clone, Copy, Default)]
pub(super) struct Wind {
    /// Where it blows, metres.
    pub place: Vec3,
    pub direction: Vec3,
    /// View forward axis so depth offset from hips plane does not kill wind on hair/ears.
    pub forward: Vec3,
    /// Effective radius around `place`, metres (falls back to `WIND_RADIUS` when <= 0).
    pub radius: f32,
    /// Metres per second.
    pub strength: f32,
    /// How uneven it is, 0..1.
    pub turbulence: f32,
}
impl Wind {
    /// The push on a particle `depth` of the way down its cloth, at `point` in metres.
    fn at(&self, point: Vec3, index: usize, time: f32, share: f32) -> Vec3 {
        let radius = if self.radius > 0.02 { self.radius } else { WIND_RADIUS };
        let delta = point - self.place;
        let dist = if self.forward.length_squared() > 0.5 {
            let depth = delta.dot(self.forward);
            let planar = delta - self.forward * depth;
            (planar.length_squared() + (depth * 0.35).powi(2)).sqrt()
        } else {
            delta.length()
        };
        let near = (1. - dist / radius).clamp(0., 1.);
        if self.strength <= 0. || near <= 0. {
            return Vec3::ZERO;
        }
        let falloff = near * near;
        let phase = index as f32 * 1.618;
        let gust = 0.5 + 0.5 * (time * 7.3 + phase).sin();
        let swirl = Vec3::new((time * 5.1 + phase * 2.3).sin(), (time * 6.7 + phase * 1.7).sin(), (time * 4.3 + phase * 3.1).sin());
        (self.direction * (1. - self.turbulence + self.turbulence * 2. * gust) + swirl * self.turbulence * 0.5)
            * (self.strength * WIND_PUSH * falloff * share)
    }
}

fn smooth_damp(current: f32, target: f32, rate: &mut f32, time: f32, dt: f32) -> f32 {
    if dt <= 0. {
        return current;
    }
    let omega = 2. / time.max(0.0001);
    let x = omega * dt;
    let decay = 1. / (1. + x + 0.48 * x * x + 0.235 * x * x * x);
    let change = current - target;
    let step = (*rate + omega * change) * dt;
    *rate = (*rate - omega * step) * decay;
    let mut next = target + (change + step) * decay;
    if (target - current > 0.) == (next > target) {
        next = target;
        *rate = 0.;
    }
    next
}
fn smooth_damp3(current: Vec3, target: Vec3, rate: &mut Vec3, time: f32, dt: f32) -> Vec3 {
    Vec3::new(
        smooth_damp(current.x, target.x, &mut rate.x, time, dt),
        smooth_damp(current.y, target.y, &mut rate.y, time, dt),
        smooth_damp(current.z, target.z, &mut rate.z, time, dt),
    )
}

/// Turns the pointer's motion in front of her into wind.
#[derive(Default)]
pub(super) struct Stir {
    previous: Option<Vec3>,
    velocity: Vec3,
    velocity_rate: Vec3,
    speed: f32,
    speed_rate: f32,
    strength_rate: f32,
    turbulence_rate: f32,
    place_rate: Vec3,
    wind: Wind,
}
impl Stir {
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    /// `pointer` and `anchor`, the middle of her body, are in metres. `axes` are the view's
    /// right, up and forward.
    pub fn update(
        &mut self,
        pointer: Option<Vec3>,
        anchor: Vec3,
        axes: [Vec3; 3],
        dt: f32,
        radius: f32,
        max_turbulence: f32,
    ) -> Wind {
        let [right, up, forward] = axes;
        // The pointer moves on the plane through her that faces the viewer.
        let raw = pointer.map(|point| point - forward * (point - anchor).dot(forward));
        let mut engagement = 0.;
        let mut next_prev = None;
        if let Some(raw) = raw {
            // The air only stirs near her: full inside a box around the body, fading beyond it.
            let offset = raw - anchor;
            let local = Vec3::new(offset.dot(right), offset.dot(up), offset.dot(forward));
            let extent = Vec3::new(0.55, 1., 0.4);
            let outside = (local.abs() - extent).max(Vec3::ZERO).length();
            let t = (outside / 1.2).clamp(0., 1.);
            engagement = 1. - t * t * (3. - 2. * t);
            let held = anchor + right * local.x.clamp(-extent.x, extent.x) + up * local.y.clamp(-extent.y, extent.y);
            if let (Some(prev_local), true) = (self.previous, dt > 0.) {
                let dl = local - prev_local;
                let travel = right * dl.x + up * dl.y + forward * dl.z;
                self.velocity = smooth_damp3(self.velocity, travel / dt, &mut self.velocity_rate, 0.08, dt);
                self.speed = smooth_damp(self.speed, travel.length() / dt, &mut self.speed_rate, 0.08, dt);
            }
            next_prev = Some(local);
            self.wind.place = smooth_damp3(self.wind.place, held, &mut self.place_rate, 0.06, dt);
        } else {
            self.speed = smooth_damp(self.speed, 0., &mut self.speed_rate, 0.08, dt);
        }
        self.wind.forward = forward;
        self.wind.radius = radius.clamp(0.08, 0.55);
        self.previous = next_prev;
        if self.velocity.length() > 0.05 {
            self.wind.direction = self.velocity.normalize();
        }
        self.wind.strength = smooth_damp(self.wind.strength, (self.speed * 1.4).clamp(0., 3.5) * engagement, &mut self.strength_rate, 0.12, dt);
        let turb_cap = max_turbulence.clamp(0., 1.);
        self.wind.turbulence = smooth_damp(self.wind.turbulence, (self.speed * 0.6 * turb_cap).clamp(0., turb_cap) * engagement, &mut self.turbulence_rate, 0.22, dt);
        self.wind
    }
}

#[derive(Default)]
pub(super) struct Simulation {
    physics: crate::profile::PhysicsSettings,
    chest_touch: Option<(crate::Target, Vec3)>,
    wind: Wind,
    /// The rig's own space against the scaled one cloth is posed in: its origin there.
    origin: Vec3,
    cloths: HashMap<usize, Cloth>,
    strands: HashMap<usize, Strand>,
    last: Option<u64>,
    now: u64,
    steps: FrameSteps,
    settle_until: u64,
}

impl Simulation {
    pub fn enabled(&self) -> bool {
        self.physics.any()
    }

    pub fn is_original_mode(&self) -> bool {
        self.physics.enabled && self.physics.mode == crate::profile::PhysicsMode::Author
    }

    pub fn physics(&self) -> crate::profile::PhysicsSettings {
        self.physics
    }

    pub fn enabled_for(&self, kind: PhysicsKind) -> bool {
        if !self.physics.enabled {
            return false;
        }
        if self.physics.mode == crate::profile::PhysicsMode::Author {
            return true;
        }
        match kind {
            PhysicsKind::UpperCloth => self.physics.upper_cloth,
            PhysicsKind::LowerCloth => self.physics.lower_cloth,
            PhysicsKind::EarsTails => self.physics.ears_tails,
            PhysicsKind::Breasts => self.physics.breasts,
            PhysicsKind::Hair => self.physics.hair,
        }
    }

    fn tuning_for(&self, kind: PhysicsKind) -> crate::profile::PhysicsTuning {
        if self.physics.mode == crate::profile::PhysicsMode::Author {
            return crate::profile::PhysicsTuning::default();
        }
        match kind {
            PhysicsKind::UpperCloth => self.physics.upper_tuning,
            PhysicsKind::LowerCloth => self.physics.lower_tuning,
            PhysicsKind::EarsTails => self.physics.ears_tails_tuning,
            PhysicsKind::Breasts => self.physics.breasts_tuning,
            PhysicsKind::Hair => self.physics.hair_tuning,
        }
    }

    pub fn set_physics(&mut self, physics: crate::profile::PhysicsSettings) {
        if self.physics != physics {
            let toggles_changed = !self.physics.toggles_eq(physics);
            self.physics = physics;
            if toggles_changed {
                self.reset();
            } else if self.physics.any() {
                self.keep_awake(true);
            }
        }
    }
    #[cfg(test)]
    pub(super) fn surface_offset(&self, id: usize, mesh: &Mesh, v: usize) -> Option<Vec3> {
        let k = mesh.binds.binary_search_by_key(&v, |b| b.vertex).ok()?;
        self.cloths.get(&id)?.surface_offsets.get(k).copied()
    }
    #[cfg(test)]
    pub(super) fn rendered_cloth(&self, id: usize) -> (&[Vec3], &[LegContact]) {
        let cloth = &self.cloths[&id];
        (&cloth.rendered, &cloth.displayed_bodies)
    }
    /// Keep the fold under the pointer and move neighboring nodes by the pointer's displacement.
    pub fn grab_hem(&mut self, id: usize, mesh: &Mesh, fabric: &Fabric, scale: f32,
        vertex: usize, goal: Vec3, patch: Vec<(usize, f32)>) -> Vec<(usize, Vec3)> {
        let Some(cloth) = self.cloths.get_mut(&id) else { return Vec::new() };
        if cloth.grab.as_ref().is_none_or(|g| g.vertex != vertex) {
            let Some(&start) = cloth.rendered.get(vertex) else { return Vec::new() };
            let up_dir = (cloth.turn * Vec3::Y).try_normalize().unwrap_or(Vec3::Y);
            let mut pin_sum = Vec3::ZERO;
            let mut pin_cnt = 0usize;
            for (i, n) in mesh.nodes.iter().enumerate() {
                if n.pinned {
                    if let Some(&p) = cloth.shown_nodes.get(i).or_else(|| cloth.animated.get(i)) {
                        pin_sum += p;
                        pin_cnt += 1;
                    }
                }
            }
            let axis_center = if pin_cnt > 0 {
                pin_sum / pin_cnt as f32
            } else {
                start - Vec3::Z * (0.12 * scale)
            };
            let radial_of = |pt: Vec3, fallback: Vec3| -> (Vec3, f32) {
                let rel = pt - axis_center;
                let perp = rel - up_dir * rel.dot(up_dir);
                let r = perp.length();
                if r > 1e-4 {
                    (perp / r, r)
                } else {
                    (fallback, 0.0)
                }
            };
            let default_out = (cloth.turn * Vec3::Z).try_normalize().unwrap_or(Vec3::Z);
            let (out_dir, _) = radial_of(start, default_out);
            let patch = patch
                .into_iter()
                .filter(|&(v, _)| mesh.can_grab(v))
                .filter_map(|(v, w)| {
                    let n = *mesh.owner.get(&v)?;
                    let p = *cloth.shown_nodes.get(n)?;
                    let (u_i, r_i) = radial_of(p, out_dir);
                    Some((v, p, u_i, r_i, w))
                })
                .collect();
            cloth.grab = Some(HemGrab {
                vertex,
                start,
                goal_start: goal,
                axis_center,
                up_dir,
                out_dir,
                patch,
            });
        }
        let grip = cloth.grab.as_ref().unwrap();
        let drag = goal - grip.goal_start;
        let drag_len = drag.length();
        if drag_len < 0.0005 * scale {
            return Vec::new();
        }
        let raw_delta = fabric.held(grip.start, grip.start + drag, scale, mesh.length(vertex)) - grip.start;
        if raw_delta.length_squared() < (0.0001 * scale).powi(2) {
            return Vec::new();
        }
        let ramp = ((drag_len - 0.0005 * scale) / (0.025 * scale)).clamp(0.0, 1.0);
        // Strictly lock the lifted hem outward from the pelvis/skirt axis and upward toward the
        // cursor so the cloth can never fold inward into the thighs or self-intersect.
        let dy = raw_delta.dot(grip.up_dir).max(-0.04 * scale * ramp);
        let raw_out = raw_delta.dot(grip.out_dir);
        let min_out = if dy > 0.0 {
            (dy * 0.42).max(0.015 * scale * ramp)
        } else {
            0.008 * scale * ramp
        };
        let dout = raw_out.max(min_out);
        let dtan = raw_delta - grip.up_dir * raw_delta.dot(grip.up_dir) - grip.out_dir * raw_out;
        let safe_delta = grip.up_dir * dy + grip.out_dir * dout + dtan * 0.85;
        let lift_flare = dy.max(0.0) * 0.30;
        grip.patch
            .iter()
            .map(|&(v, p, u_i, r_i, w)| {
                let mut target = p + safe_delta * w;
                let cur_r = (target - grip.axis_center).dot(u_i);
                let min_r = r_i + lift_flare * w;
                if cur_r < min_r {
                    target += u_i * (min_r - cur_r);
                }
                (v, target)
            })
            .collect()
    }

    pub fn end_hem_grab(&mut self, id: usize) {
        if let Some(cloth) = self.cloths.get_mut(&id) { cloth.grab = None; }
    }
    pub fn reset(&mut self) {
        self.cloths.clear();
        self.strands.clear();
        self.wind = Wind::default();
        self.settle_until = 0;
    }

    pub fn touch_chest(&mut self, target: Option<crate::Target>, displacement: Vec3) {
        let touch = target.filter(|t| matches!(t, crate::Target::Breast { .. }))
            .filter(|_| displacement.length_squared() > 0.000001).map(|t| (t, displacement));
        self.keep_awake(touch.is_some() || self.chest_touch.is_some());
        self.chest_touch = touch;
    }
    pub fn active(&self) -> bool {
        self.now < self.settle_until
    }

    pub fn begin(&mut self, now: u64) {
        self.steps.advance(self.last.map(|last| now.saturating_sub(last)));
        self.last = Some(now);
        self.now = now;
    }

    /// Let the pointer's wind in. `origin` is the rig's own place of the scaled space's zero.
    pub fn blow(&mut self, wind: Wind, origin: Vec3) {
        self.wind = wind;
        self.origin = origin;
        if self.physics.any() {
            self.keep_awake(wind.strength > 0.05);
        }
    }

    fn keep_awake(&mut self, moved: bool) {
        if moved {
            self.settle_until = self.now.saturating_add(SETTLE_MS);
        }
    }

    /// Positions for every vertex of the skinned group `id`. `controls` hold a vertex
    /// taken by a hand or the cursor and where it is held.
    ///
    /// The cloth hangs from its fixed edge by lines that run down it. Every step the loose
    /// nodes fall and keep their speed, and then are brought back within what cloth allows:
    /// each line turns part of the way back to the angle it was made with against the line
    /// above it and no further from it than its limit, neighbours keep their distance, no node
    /// goes farther from the fixed edge than the cloth is long nor folds up closer than it may,
    /// and none enters the body.
    pub fn pose(
        &mut self,
        id: usize,
        mesh: &Mesh,
        fabric: &Fabric,
        skinned: &[Vec3],
        controls: &[(usize, Vec3)],
        bodies: &[LegContact],
        scale: f32,
    ) -> Vec<Vec3> {
        let animated: Vec<Vec3> = mesh.nodes.iter().map(|n| skinned[n.vertex]).collect();
        let fresh = || {
            let turn = carrier(mesh, &animated, Quat::IDENTITY);
            let mut points = animated.clone();
            let mut init_hold = vec![0.0; animated.len()];
            if !bodies.is_empty() {
                let up_dir = (turn * Vec3::Y).try_normalize().unwrap_or(Vec3::Y);
                let impale_tol = 0.003 * scale;
                let any_impaled = mesh.nodes.iter().enumerate().any(|(i, node)| {
                    if node.pinned {
                        return false;
                    }
                    bodies.iter().enumerate().any(|(ci, body)| {
                        let (centre, body_radius) = nearest(body, points[i]);
                        if body_radius <= 0. {
                            return false;
                        }
                        let margin = if node.margins.len() == bodies.len() { node.margins[ci] } else { node.radius };
                        let reach = body_radius + margin - impale_tol;
                        reach > 0. && points[i].distance_squared(centre) < reach * reach
                    })
                });
                if any_impaled {
                    // When a skirt spawns or resets into an already-posed body (e.g. startup intro
                    // dance at t=0), push impaled loose nodes cleanly out along their continuous
                    // exterior `pref_dir` (ignoring impaled interior normals that could straddle
                    // a leg axis and wrap the skirt around one leg on frame 0).
                    for pass in 0..32 {
                        for sub in 0..2 {
                            let rev = (pass + sub) % 2 == 1;
                            for j in 0..mesh.links.len() {
                                let idx = if rev { mesh.links.len() - 1 - j } else { j };
                                let link = &mesh.links[idx];
                                let (wa, wb) = (!mesh.nodes[link.a].pinned as u8 as f32, !mesh.nodes[link.b].pinned as u8 as f32);
                                if wa + wb == 0. {
                                    continue;
                                }
                                let off = points[link.b] - points[link.a];
                                let len = off.length();
                                if len < 1e-7 {
                                    continue;
                                }
                                let depth = (mesh.nodes[link.a].depth + mesh.nodes[link.b].depth) * 0.5;
                                let stretch = len - link.rest;
                                let stiff = if stretch > 0. { 1. } else { fabric.distance_at(depth) };
                                let shift = off / len * stretch * stiff / (wa + wb);
                                points[link.a] += shift * wa;
                                points[link.b] -= shift * wb;
                            }
                        }
                        for &i in &mesh.order {
                            let parent = mesh.nodes[i].parent.unwrap();
                            let rest_len = mesh.nodes[i].rest.distance(mesh.nodes[parent].rest);
                            let delta = points[i] - points[parent];
                            let len = delta.length();
                            if len > rest_len && len > 1e-7 {
                                let excess = len - rest_len;
                                if mesh.nodes[parent].pinned {
                                    points[i] -= delta * (excess / len);
                                } else {
                                    points[i] -= delta * (0.75 * excess / len);
                                    points[parent] += delta * (0.25 * excess / len);
                                }
                            }
                        }
                        for (i, node) in mesh.nodes.iter().enumerate() {
                            if node.pinned {
                                continue;
                            }
                            let out_dir = (node.out_rest != Vec3::ZERO).then(|| (turn * node.out_rest).normalize_or_zero());
                            for (ci, body) in bodies.iter().enumerate() {
                                let (centre, axis_t, body_radius) = nearest_param(body, points[i]);
                                if body_radius <= 0. {
                                    continue;
                                }
                                let margin = if node.margins.len() == bodies.len() { node.margins[ci] } else { node.radius };
                                let reach = body_radius + margin;
                                if reach <= 0. {
                                    continue;
                                }
                                let off = points[i] - centre;
                                if off.length_squared() < reach * reach {
                                    let limb_sign = mesh.limb_signs.get(ci).copied().unwrap_or(0.0);
                                    let ext = pref_dir(body, limb_sign, axis_t, out_dir, up_dir)
                                        .or_else(|| off.try_normalize())
                                        .unwrap_or(Vec3::Z);
                                    points[i] = centre + ext * reach;
                                    init_hold[i] = 1.0;
                                }
                            }
                        }
                    }
                }
            }
            let mut init_turns = vec![turn; mesh.nodes.len()];
            update_local_turns(mesh, &points, turn, &mut init_turns);
            let mut display = Deformation::new(animated.len(), turn);
            display.record(&points, &animated, &init_turns);
            display.record(&points, &animated, &init_turns);
            Cloth {
                points: points.clone(),
                previous: points,
                previous_h: 1.0 / (FREQUENCY as usize * SUBSTEPS) as f32,
                was_touched: vec![false; mesh.nodes.len()],
                shown_blend: 0.0,
                surface_offsets: Vec::new(),
                rendered: Vec::new(),
                #[cfg(test)]
                displayed_bodies: Vec::new(),
                surface_turn: turn,
                surface_ms: self.now,
                leg_recovery: vec![0.; bodies.len()],
                surface_release: 0.,
                animated: animated.clone(),
                bodies: bodies.to_vec(),
                held: Vec::new(),
                shown_nodes: Vec::new(),
                grab: None,
                contact_hold: init_hold,
                display,
                swing: Swing::default(),
                turn,
            }
        };
        let tune = self.tuning_for(mesh.kind);
        let (wind, origin) = (self.wind, self.origin);
        let cloth = self.cloths.entry(id).or_insert_with(fresh);
        // Measure teleport jump on pinned waistband nodes so fast leg kicks never reset loose cloth.
        let jump = mesh
            .nodes
            .iter()
            .enumerate()
            .filter(|(_, n)| n.pinned)
            .map(|(i, _)| cloth.animated.get(i).zip(animated.get(i)).map_or(0.0, |(a, b)| a.distance(*b)))
            .fold(0.0f32, f32::max);
        let finite = cloth.points.iter().all(|p| p.is_finite())
            && cloth.previous.iter().all(|p| p.is_finite())
            && cloth.turn.is_finite()
            && cloth.swing.offset.is_finite()
            && cloth.swing.velocity.is_finite();
        let mut turned = carrier(mesh, &animated, cloth.turn);
        let turn_dot = cloth.turn.dot(turned).abs();
        let flipped = turn_dot < 0.25;
        let reset_reason: Option<&'static str> = if cloth.points.len() != animated.len() {
            Some("len")
        } else if jump > TELEPORT * scale {
            Some("jump")
        } else if !finite {
            Some("nan")
        } else if flipped {
            Some("flipped")
        } else {
            None
        };
        if reset_reason.is_some() {
            *cloth = fresh();
            turned = cloth.turn;
        }
        let mut held_map: HashMap<usize, Vec3> = HashMap::new();
        for &(vertex, goal) in controls {
            let Some(&n) = mesh.owner.get(&vertex) else { continue };
            let node = &mesh.nodes[n];
            if node.pinned {
                continue;
            }
            // The cloth is no longer than it was made, in a hand as well: what is held stays
            // within its length of the fixed node it hangs from and never pulls inside a leg.
            let top = animated[node.root];
            let mut clamped = top + (goal - top).clamp_length_max(node.reach * 1.03);
            resolve(&mut clamped, node.radius, &node.margins, bodies);
            held_map
                .entry(n)
                .and_modify(|prev| {
                    if clamped.y > prev.y {
                        *prev = clamped;
                    }
                })
                .or_insert(clamped);
        }
        let held: Vec<(usize, Vec3)> = held_map.into_iter().collect();
        let fixed: Vec<bool> = mesh.nodes.iter().enumerate().map(|(i, n)| n.pinned || held.iter().any(|h| h.0 == i)).collect();
        // What carries the cloth is its fixed edge: the cloth goes along with a part of its travel.
        let edge = mesh.nodes.iter().filter(|n| n.pinned).count().max(1) as f32;
        let pivot_prev_frame = mesh.nodes.iter().enumerate().filter(|(_, n)| n.pinned)
            .map(|(i, _)| cloth.animated[i]).sum::<Vec3>() / edge;
        let pivot_next_frame = mesh.nodes.iter().enumerate().filter(|(_, n)| n.pinned)
            .map(|(i, _)| animated[i]).sum::<Vec3>() / edge;
        let frame_travel = pivot_next_frame - pivot_prev_frame;
        let mut frame_drot = (turned * cloth.turn.inverse()).normalize();
        if frame_drot.w < 0. {
            frame_drot = -frame_drot;
        }
        let rel_col_move = if cloth.bodies.len() == bodies.len() {
            cloth.bodies.iter().zip(bodies).fold(0.0f32, |acc, (a, b)| {
                let carried_start = pivot_prev_frame + frame_drot * (a.start - pivot_prev_frame) + frame_travel;
                let carried_end = pivot_prev_frame + frame_drot * (a.end - pivot_prev_frame) + frame_travel;
                let dr = (a.start_radius - b.start_radius)
                    .abs()
                    .max((a.end_radius - b.end_radius).abs());
                acc.max(carried_start.distance(b.start))
                    .max(carried_end.distance(b.end))
                    .max(dr)
            })
        } else {
            0.0
        };
        let subdiv = ((rel_col_move / (0.015 * scale)).ceil() as usize).clamp(SUBSTEPS, 5);
        let h = 1. / (FREQUENCY as usize * subdiv) as f32;
        let substep_scale = SUBSTEPS as f32 / subdiv as f32;
        let gravity = Vec3::NEG_Y * (fabric.gravity * tune.gravity) * scale;
        let pose_damping = (fabric.damping * tune.damping).clamp(0.02, 0.95);
        let keep = (1. - pose_damping).powf(h / STEP);
        let speed = fabric.inertia.speed() * scale;
        let attenuation = fabric.attenuation.clamp(0., 1.);
        let mut turns = vec![cloth.turn; mesh.nodes.len()];
        let mut fastest = 0f32;
        let mut prev_turn = cloth.turn;
        let mut prev_colliders = Vec::with_capacity(bodies.len().max(cloth.bodies.len()));
        prev_colliders.extend_from_slice(&cloth.bodies);
        let mut colliders = Vec::with_capacity(bodies.len());
        let mut targets = Vec::with_capacity(animated.len());
        let mut prev_tilt = if mesh.swing.is_some() {
            cloth.swing.rotation(mesh.drop) * Vec3::NEG_Y - Vec3::NEG_Y
        } else {
            Vec3::ZERO
        };
        let node_count = mesh.nodes.len();
        let mut vel_ref = vec![Vec3::ZERO; node_count];
        let mut carry_disp = vec![Vec3::ZERO; node_count];
        let mut prev_world_pos = vec![Vec3::ZERO; node_count];
        let mut fold_sum = vec![Vec3::ZERO; node_count];
        let mut fold_cnt = vec![0u32; node_count];
        let mut touched = vec![false; node_count];
        let mut contact_n = vec![Vec3::ZERO; node_count];
        for (t, time, tick_end, frame_end) in self.steps.samples(self.now, subdiv) {
            between_into(&cloth.bodies, bodies, t, &mut colliders);
            let carried = cloth.turn.slerp(turned, t);
            let mut lifted_cols = Vec::new();
            let mut any_limb_tilted = false;
            let raised_side = mesh.raised_side(&colliders, carried);
            let thigh_supports = mesh.thigh_supports(&prev_colliders, &colliders, carried);
            for (ci, body) in colliders.iter().enumerate() {
                let sign = mesh.limb_signs.get(ci).copied().unwrap_or(0.);
                if !sign.is_finite() || sign == 0. {
                    continue;
                }
                let lift = relative_lift(&mesh.rest_axes, ci, body, carried);
                any_limb_tilted |= lift > 0.005;
                if lift > 0.02 {
                    let strength = ((lift - 0.02) / 0.14).clamp(0., 1.);
                    lifted_cols.push((ci, strength));
                }
            }
            let max_hold = cloth.contact_hold.iter().copied().fold(0.0f32, f32::max);
            let leg_support = any_limb_tilted || max_hold > 0.01;
            targets.clear();
            targets.extend(cloth.animated.iter().zip(&animated).map(|(a, b)| a.lerp(*b, t)));
            let pivot_prev = mesh.nodes.iter().enumerate().filter(|(_, n)| n.pinned)
                .map(|(i, _)| cloth.points[i]).sum::<Vec3>() / edge;
            let travel = mesh.nodes.iter().enumerate().filter(|(_, n)| n.pinned)
                .map(|(i, _)| targets[i] - cloth.points[i]).sum::<Vec3>() / edge;
            let lateral = if mesh.swing.is_some() { Vec3::new(travel.x, 0., travel.z) } else { Vec3::ZERO };
            let rotation = mesh.swing.map_or(Quat::IDENTITY, |response| {
                if leg_support {
                    return cloth.swing.release(response, mesh.drop, h);
                }
                cloth.swing.travel *= h / cloth.previous_h;
                let driving = lateral.clamp_length_max(fabric.inertia.movement.unwrap_or(f32::INFINITY) * h * scale);
                cloth.swing.advance(driving * fabric.inertia.world.clamp(0., 1.), response, mesh.drop,
                    fabric.friction.clamp(0., 1.) * gravity.length(), h)
            });
            cloth.swing.contact = false;
            // A continuous tilt through the fabric. Rotating around each node's nearest
            // pin separately would split a panel along the boundary between two pins.
            let tilt = rotation * Vec3::NEG_Y - Vec3::NEG_Y;
            let delta_tilt = tilt - prev_tilt;
            let old_tilt = prev_tilt;
            prev_tilt = tilt;
            let offset = |i: usize| tilt * mesh.nodes[i].swing_depth;
            let world_held: Vec<_> = held.iter().map(|&(n, goal)| {
                let mut goal = cloth.held.iter().find(|&&(last, _)| last == n)
                    .map_or(goal, |&(_, from)| from.lerp(goal, t));
                let node = &mesh.nodes[n];
                resolve(&mut goal, node.radius, &node.margins, &colliders);
                (n, goal)
            }).collect();
            let held: Vec<_> = world_held.iter().map(|&(i, goal)| (i, goal - offset(i))).collect();
            let up_dir = (carried * Vec3::Y).try_normalize().unwrap_or(Vec3::Y);
            let mut delta_rot = (carried * prev_turn.inverse()).normalize();
            if delta_rot.w < 0. {
                delta_rot = -delta_rot;
            }
            let rot_angle = 2. * delta_rot.w.clamp(-1., 1.).acos();
            prev_turn = carried;
            for (i, node) in mesh.nodes.iter().enumerate() {
                if node.pinned {
                    cloth.points[i] = targets[i];
                    cloth.previous[i] = targets[i];
                    vel_ref[i] = targets[i];
                    carry_disp[i] = Vec3::ZERO;
                    prev_world_pos[i] = targets[i] + offset(i);
                    turns[i] = carried;
                } else if !fixed[i] {
                    let pre_carry = cloth.points[i];
                    prev_world_pos[i] = pre_carry + old_tilt * node.swing_depth;
                    let along = lateral + fabric.inertia.carried(travel - lateral, h, node.depth, scale);
                    if rot_angle > 1e-5 {
                        // Carry waistband spin onto loose nodes so fast 360° turns trail smoothly
                        // (~20°) without winding the hem into a twisted knot around the legs.
                        let left = (fabric.inertia.world * fabric.inertia.local).clamp(0., 1.)
                            * (1. - fabric.inertia.depth.clamp(0., 1.) * (1. - node.depth.clamp(0., 1.)));
                        let mut rot_carry = 1. - 0.14 * left;
                        let ang_speed = rot_angle / h;
                        if ang_speed > 2.5 {
                            rot_carry = rot_carry.max(1. - 0.35 / ang_speed);
                        }
                        let spin = Quat::IDENTITY.slerp(delta_rot, rot_carry.clamp(0., 1.));
                        cloth.points[i] = pivot_prev + spin * (cloth.points[i] - pivot_prev);
                        cloth.previous[i] = pivot_prev + spin * (cloth.previous[i] - pivot_prev);
                    }
                    cloth.points[i] += along;
                    cloth.previous[i] += along;
                    carry_disp[i] = (cloth.points[i] - pre_carry) + delta_tilt * node.swing_depth;
                    let air = wind.at((cloth.points[i] + offset(i)) / scale + origin, i, time, fabric.blown(node.depth) * tune.cursor) * scale;
                    let mut velocity = (cloth.points[i] - cloth.previous[i]) / cloth.previous_h;
                    let contact_drag = if !bodies.is_empty() && held.is_empty() && (leg_support || mesh.swing.is_none()) {
                        (-18. * h).exp()
                    } else { 1. };
                    let falling = !cloth.was_touched[i] && (cloth.points[i] - targets[i]).dot(up_dir) > node.radius;
                    let down = velocity.y.min(0.);
                    velocity *= keep * contact_drag;
                    if falling { velocity.y += down * (1. - keep * contact_drag); }
                    let rest_load = (1. - cloth.points[i].distance(targets[i]) / node.radius.max(0.001 * scale)).clamp(0., 1.);
                    let v_plus = (velocity + (gravity - turns[i] * gravity * rest_load + air) * h).clamp_length_max(speed);
                    vel_ref[i] = cloth.points[i];
                    cloth.points[i] += v_plus * h;
                }
            }
            for &(n, goal) in &held {
                cloth.points[n] = goal;
                cloth.previous[n] = goal;
                vel_ref[n] = goal;
                carry_disp[n] = Vec3::ZERO;
                prev_world_pos[n] = goal + offset(n);
            }
            let pre_lifted = !lifted_cols.is_empty();
            let any_hold = pre_lifted || max_hold > 0.01;
            let smooth_w = if mesh.swing.is_none() || any_limb_tilted || rel_col_move > 0.0005 * scale || max_hold > 0.0 {
                1.0
            } else {
                0.0
            };
            let substep_eval = ColliderEval::new(
                up_dir,
                smooth_w,
                &[],
                scale,
                &mesh.limb_signs,
                &mesh.limb_sides,
                &mesh.rest_axes,
                carried,
                &prev_colliders,
                &colliders,
            );
            // The lines of the cloth, from the fixed edge down. Nodes near/contacting a lifted
            // leg smoothly relax their angular cone limit continuously via `contact_hold`
            // (zero binary cliff when lowering!) and reject restoration into the body wall.
            update_local_turns(mesh, &cloth.points, carried, &mut turns);
            let gamma_rest = if leg_support { 1.0 } else { attenuation };
            for &i in &mesh.order {
                let node = &mesh.nodes[i];
                let parent = node.parent.unwrap();
                let made = node.rest - mesh.nodes[parent].rest;
                let line = cloth.points[i] - cloth.points[parent];
                let (span, length) = (made.length(), line.length());
                if span < 1e-7 || length < 1e-7 {
                    turns[i] = turns[parent];
                    continue;
                }
                // When legs are lowered (!any_hold), cap parent restoration frame gently so any
                // hem flipped up over the waist during a high kick unfurls smoothly back down.
                let rest_parent = if smooth_w > 0.5 && !any_hold {
                    let rel = (carried.inverse() * turns[parent]).normalize();
                    let rel_angle = 2. * rel.w.abs().clamp(0., 1.).acos();
                    if rel_angle > 0.70 {
                        carried.slerp(turns[parent], 0.70 / rel_angle).normalize()
                    } else {
                        turns[parent]
                    }
                } else {
                    turns[parent]
                };
                let mut wanted = rest_parent * (made / span);
                // Prevent a flared skirt's rest cone from cantilevering upward above horizontal
                // when lifted over a raised knee or unfurling from a high kick.
                let rest_up = (made.y / span).clamp(0.0, 1.0);
                if smooth_w > 0.5 && wanted.dot(up_dir) > rest_up {
                    if let Some(level) = (wanted - up_dir * wanted.dot(up_dir)).try_normalize() {
                        wanted = level * (1.0 - rest_up * rest_up).sqrt() + up_dir * rest_up;
                    }
                }
                let now = line / length;
                if !fixed[i] && held.is_empty() {
                    let c_hold = cloth.contact_hold[i].max(cloth.contact_hold[parent]);
                    let on_body = cloth.was_touched[i] || cloth.was_touched[parent];
                    let restore_share = (fabric.restoration_at(node.depth) * tune.stiffness).clamp(0., 0.98)
                        * if on_body { 0.20_f32.min(1.0 - 0.85 * c_hold) } else { 1.0 - 0.85 * c_hold };
                    let bend_limit = if on_body { None } else {
                        fabric.bend(node.depth).map(|lim| lim + (std::f32::consts::PI - lim) * c_hold)
                    };
                    let mut next_dir = towards(now, wanted, restored(restore_share, SHEET_CORRECTIONS * substep_scale), bend_limit);
                    let max_step = if smooth_w > 0.5 {
                        let hold_env = (max_hold / 0.15).clamp(0.0, 1.0);
                        let free_rate = if bodies.is_empty() { 0.160 } else { 0.045 };
                        (free_rate * (1.0 - hold_env) + 0.018 * hold_env) * substep_scale
                    } else {
                        0.25
                    };
                    if now.angle_between(next_dir) > max_step {
                        let axis = now.cross(next_dir).try_normalize()
                            .unwrap_or_else(|| now.any_orthonormal_vector());
                        next_dir = Quat::from_axis_angle(axis, max_step) * now;
                    }
                    let candidate = cloth.points[parent] + next_dir * length;
                    let world_cand = candidate + offset(i);
                    let accept = !hits_any(&substep_eval, world_cand, node.radius, &node.margins);
                    if accept {
                        let moved = candidate - cloth.points[i];
                        cloth.points[i] = candidate;
                        // Direct per-constraint velocity-baseline attenuation.
                        vel_ref[i] += moved * gamma_rest;
                    }
                }
            }
            touched.fill(false);
            let mut last_pass_touched = vec![false; node_count];
            let mut touched_lifted = vec![0.0f32; node_count];
            contact_n.fill(Vec3::ZERO);
            let mut contact_disp = vec![Vec3::ZERO; node_count];
            let mut any_lifted_contact = false;
            let passes = if any_hold { 7 } else { PASSES };
            // Scale soft-constraint compliance by `substep_scale` so adaptive `subdiv` (2..4)
            // keeps consistent per-frame cloth stiffness without collapsing into accordion folds.
            let fold_pass_scale = (PASSES as f32 / passes as f32) * substep_scale;
            // Extend `contact_hold` by two local hops for in-plane compression softening and
            // stationary hold damping ONLY so compressed pleats adjacent to a raised leg wrinkle
            // softly without weakening restoration or affecting the opposite standing leg.
            let comp_env: Vec<f32> = if any_hold {
                let mut env = cloth.contact_hold.clone();
                for hop_factor in [0.82f32, 0.72f32] {
                    let prev_env = env.clone();
                    for i in 0..node_count {
                        let nbr = mesh.neighbors[i].iter().map(|&j| prev_env[j]).fold(0.0f32, f32::max);
                        env[i] = env[i].max(nbr * hop_factor);
                    }
                }
                env
            } else {
                Vec::new()
            };
            for pass in 0..passes {
                // Valence-capped Jacobi 2-hop bending `folds` (`fold_cnt.min(2)`): prevents single-axis
                // 2-fold overshoot on coarse skirts while keeping full 2D orthogonal bending stiffness.
                if !mesh.folds.is_empty() {
                    fold_sum.fill(Vec3::ZERO);
                    fold_cnt.fill(0);
                    for fold in &mesh.folds {
                        let (wa, wb) = (!fixed[fold.a] as u8 as f32, !fixed[fold.b] as u8 as f32);
                        let offset_v = cloth.points[fold.b] - cloth.points[fold.a];
                        let length = offset_v.length();
                        if wa + wb == 0. || length < 1e-7 || length >= fold.rest {
                            continue;
                        }
                        let ratio = (length / fold.rest).clamp(0., 1.);
                        let drape = if ratio < 0.85 {
                            0.55 + 0.45 * (ratio / 0.85).powi(2)
                        } else {
                            1.
                        };
                        let fold_depth = (mesh.nodes[fold.a].depth + mesh.nodes[fold.b].depth) * 0.5;
                        let lower_zone = ((fold_depth - 0.12) / 0.25).clamp(0.0, 1.0);
                        let fold_hold = cloth.contact_hold[fold.a]
                            .max(cloth.contact_hold[fold.b])
                            .max(touched_lifted[fold.a])
                            .max(touched_lifted[fold.b])
                            .max(max_hold * 0.85)
                            * lower_zone;
                        let fold_contact = (touched[fold.a] || touched[fold.b] || cloth.was_touched[fold.a] || cloth.was_touched[fold.b])
                            && lower_zone > 0.25;
                        let hold_soften = if fold_contact { 0.65 } else if !held.is_empty() { 0.45 } else { 1.0 - 0.35 * fold_hold };
                        let mut delta_mag = (length - fold.rest) * (fabric.bending.clamp(0., 1.) * 0.5 * drape * hold_soften * fold_pass_scale);
                        if any_hold && lower_zone > 0.25 {
                            let hold_env = (max_hold / 0.15).clamp(0.0, 1.0) * lower_zone;
                            let cap = (0.0018 + 0.015 * (1.0 - hold_env)) * scale * fold_pass_scale;
                            delta_mag = delta_mag.max(-cap);
                        }
                        let shift = offset_v / length * delta_mag / (wa + wb);
                        if wa > 0.0 {
                            fold_sum[fold.a] += shift * wa;
                            fold_cnt[fold.a] += 1;
                        }
                        if wb > 0.0 {
                            fold_sum[fold.b] -= shift * wb;
                            fold_cnt[fold.b] += 1;
                        }
                    }
                    for i in 0..node_count {
                        if fold_cnt[i] > 0 {
                            let avg_dx = fold_sum[i] / fold_cnt[i] as f32;
                            cloth.points[i] += avg_dx;
                            let gamma_fold = if leg_support {
                                1.0
                            } else if mesh.swing.is_some() {
                                attenuation
                            } else {
                                0.85
                            };
                            vel_ref[i] += avg_dx * gamma_fold;
                        }
                    }
                }
                for j in 0..mesh.links.len() {
                    let idx = if any_hold && pass % 2 == 1 { mesh.links.len() - 1 - j } else { j };
                    let link = &mesh.links[idx];
                    let (wa, wb) = (!fixed[link.a] as u8 as f32, !fixed[link.b] as u8 as f32);
                    if wa + wb == 0. {
                        continue;
                    }
                    let offset_v = cloth.points[link.b] - cloth.points[link.a];
                    let length = offset_v.length();
                    if length < 1e-7 {
                        continue;
                    }
                    // Cloth does not stretch. Against closing up, neighbours keep their distance
                    // as firmly as the cloth is stiff there, softening compression smoothly while
                    // bunched over a lifted leg so compressed pleats wrinkle instead of buckling.
                    let depth = (mesh.nodes[link.a].depth + mesh.nodes[link.b].depth) * 0.5;
                    let stretch = length - link.rest;
                    let stiffness = if stretch > 0. {
                        1.
                    } else if any_hold {
                        let lower_zone = ((depth - 0.12) / 0.25).clamp(0.0, 1.0);
                        let comp_hold = comp_env[link.a]
                            .max(comp_env[link.b])
                            .max(touched_lifted[link.a])
                            .max(touched_lifted[link.b])
                            * lower_zone;
                        fabric.distance_at(depth) * (1.0 - 0.35 * comp_hold) * fold_pass_scale
                    } else {
                        fabric.distance_at(depth)
                    };
                    let shift = offset_v / length * stretch * stiffness / (wa + wb);
                    if wa > 0.0 {
                        let dx_a = shift * wa;
                        cloth.points[link.a] += dx_a;
                        let gamma_a = if leg_support || touched[link.a] || cloth.was_touched[link.a] { 1.0 } else { attenuation };
                        vel_ref[link.a] += dx_a * gamma_a;
                    }
                    if wb > 0.0 {
                        let dx_b = -shift * wb;
                        cloth.points[link.b] += dx_b;
                        let gamma_b = if leg_support || touched[link.b] || cloth.was_touched[link.b] { 1.0 } else { attenuation };
                        vel_ref[link.b] += dx_b * gamma_b;
                    }
                }
                for (i, node) in mesh.nodes.iter().enumerate() {
                    if fixed[i] {
                        continue;
                    }
                    let before_tether = cloth.points[i];
                    // The cloth is no longer than it was made: a node stays within its length of
                    // the fixed node it hangs from. Smoothly relax the anti-bunching `near` tether
                    // while draped over a lifted thigh, keeping the upper pelvis band from accordion-folding.
                    let hung = cloth.points[i] - cloth.points[node.root];
                    let far = node.reach * 1.03;
                    let lower_zone = ((node.depth - 0.12) / 0.25).clamp(0.0, 1.0);
                    let c_hold = cloth.contact_hold[i].max(touched_lifted[i]) * lower_zone;
                    let near = if held.is_empty() {
                        let base_near = (node.tether * (1. - fabric.compression.clamp(0., 1.))).min(far);
                        let floor = if touched[i] || cloth.was_touched[i] { 0.62 } else { 1.0 - 0.38 * c_hold };
                        base_near * floor
                    } else {
                        0.
                    };
                    let distance = hung.length();
                    if distance > far {
                        cloth.points[i] = cloth.points[node.root] + hung * (far / distance);
                    } else if distance < near && distance > 1e-7 {
                        if smooth_w > 0.5 {
                            // Softly unfurl bunched cloth when `contact_hold` decays instead of
                            // hard-teleporting it radially outward/downward in a single frame.
                            let push = ((near - distance) * 0.06 * fold_pass_scale).min(0.0012 * scale);
                            cloth.points[i] += hung * (push / distance);
                        } else {
                            cloth.points[i] = cloth.points[node.root] + hung * (near / distance);
                        }
                    }
                    if let (Some(reach), true) = (fabric.reach, held.is_empty()) {
                        cloth.points[i] = targets[i] + (cloth.points[i] - targets[i]).clamp_length_max(reach * scale);
                    }
                    // A unilateral lift can bunch the contacting panel. The unsupported panel
                    // retains its hanging length from the waistband before collision projection.
                    let opposite = (-node.out_rest.x * raised_side.signum() * 4.).clamp(0., 1.) * raised_side.abs();
                    if opposite > 0. && held.is_empty() {
                        let displacement = cloth.points[i] - targets[i];
                        let slack = node.radius + node.reach * (1. - opposite);
                        cloth.points[i] = targets[i] + displacement.clamp_length_max(slack);
                    }
                    let dx_tether = cloth.points[i] - before_tether;
                    if dx_tether != Vec3::ZERO {
                        let gamma_tether = if leg_support || touched[i] || cloth.was_touched[i] { 1.0 } else { attenuation };
                        vel_ref[i] += dx_tether * gamma_tether;
                    }

                    // Collider contact projections modify `cloth.points[i]` ONLY (never `vel_ref[i]`).
                    let mut pass_hit = false;
                    let mut world = cloth.points[i] + offset(i);
                    for thigh in thigh_supports.iter().flatten() {
                        if let Some((tn, tdisp)) = thigh.project(&mut world, node.rest, node.out_rest, node.radius) {
                            contact_n[i] = tn;
                            contact_disp[i] = tdisp;
                            touched[i] = true;
                            pass_hit = true;
                        }
                    }
                    cloth.points[i] = world - offset(i);
                    let outward = (node.out_rest != Vec3::ZERO).then(|| (carried * node.out_rest).normalize_or_zero());
                    let nbr_hint = (!mesh.neighbors[i].is_empty()).then(|| {
                        let sum: Vec3 = mesh.neighbors[i].iter().map(|&j| cloth.points[j] + offset(j)).sum();
                        sum / mesh.neighbors[i].len() as f32
                    });
                    let (hit, lift_str, smooth_n, smooth_disp) = resolve_smooth_cached(
                        &substep_eval,
                        &mut world,
                        prev_world_pos[i],
                        nbr_hint,
                        outward,
                        node.radius,
                        node.half_edge,
                        &node.margins,
                    );
                    if hit {
                        contact_n[i] = smooth_n;
                        contact_disp[i] = smooth_disp;
                        cloth.swing.contact = true;
                        touched[i] = true;
                        pass_hit = true;
                        if lift_str > 0.0 {
                            touched_lifted[i] = touched_lifted[i].max(lift_str);
                            any_lifted_contact = true;
                        }
                        cloth.points[i] = world - offset(i);
                    }
                    if pass + 1 == passes {
                        last_pass_touched[i] = pass_hit;
                    }
                }
                for &(n, goal) in &held {
                    cloth.points[n] = goal;
                    cloth.previous[n] = goal;
                    vel_ref[n] = goal;
                }
            }
            // End-of-substep relative contact velocity filtering against the clean `vel_ref` baseline.
            let lifted_mode = any_lifted_contact || any_hold;
            let friction = if lifted_mode {
                fabric.friction.max(0.42).clamp(0., 0.72)
            } else {
                fabric.friction.clamp(0., 1.)
            };
            let friction_keep = (1. - friction).powf(substep_scale);
            let static_hold = lifted_mode && rel_col_move < 0.002 * scale;
            let pop_keep = (1.0 - 0.85 * substep_scale).clamp(0.0, 0.35);
            for (i, node) in mesh.nodes.iter().enumerate() {
                if fixed[i] || node.pinned {
                    continue;
                }
                let mut vel = (cloth.points[i] - vel_ref[i]) / h;
                if touched[i] {
                    let standing_swing = mesh.swing.is_some() && !leg_support;
                    let u = if standing_swing {
                        Vec3::ZERO
                    } else {
                        (contact_disp[i] - carry_disp[i]) / h
                    };
                    let v_rel = vel - u;
                    if let Some(normal) = contact_n[i].try_normalize() {
                        let mut v_n = v_rel.dot(normal);
                        let mut v_t = v_rel - normal * v_n;
                        if v_n < 0.0 {
                            v_n = 0.0;
                        } else if !standing_swing && (leg_support || cloth.was_touched[i] || last_pass_touched[i]) {
                            v_n *= pop_keep;
                        }
                        v_t *= friction_keep;
                        if touched_lifted[i] > 0.0 && static_hold && v_t.length() < 0.25 * scale {
                            v_t = Vec3::ZERO;
                        }
                        vel = u + normal * v_n + v_t;
                    } else {
                        let mut v_p = v_rel * friction_keep;
                        if static_hold && v_p.length() < 0.25 * scale {
                            v_p = Vec3::ZERO;
                        }
                        vel = u + v_p;
                    }
                } else {
                    let damp_env = if any_hold { comp_env[i] } else { cloth.contact_hold[i] };
                    if static_hold && damp_env > 0.0 {
                        let hold_damp = (1.0 - 0.8 * damp_env).clamp(0.0, 1.0);
                        vel *= hold_damp.powf(substep_scale);
                    }
                }
                vel = vel.clamp_length_max(speed);
                cloth.previous[i] = cloth.points[i] - vel * h;
            }
            // Update continuous lifted-leg contact envelope with 10 mm proximity hold + 0.25 s decay,
            // ramping target hold smoothly with leg tilt (`11..37 deg`) so lowering never dumps
            // restoration/folds in a sudden burst, and propagating locally on the lifted-leg side.
            let decay = h / 0.14;
            let prox = 0.010 * scale;
            for (i, node) in mesh.nodes.iter().enumerate() {
                let mut target_hold = touched_lifted[i];
                if pre_lifted && !node.pinned {
                    let wp = cloth.points[i] + offset(i);
                    for &(ci, strength) in &lifted_cols {
                        if strength <= target_hold {
                            continue;
                        }
                        let margin = if node.margins.len() == colliders.len() { node.margins[ci] } else { node.radius };
                        if clearance(&colliders[ci], wp) < margin + prox {
                            target_hold = target_hold.max(strength);
                        }
                    }
                }
                let decayed = (cloth.contact_hold[i] - decay).max(0.0);
                cloth.contact_hold[i] = target_hold.max(decayed);
            }
            for &i in mesh.order.iter().rev() {
                let p = mesh.nodes[i].parent.unwrap();
                if !mesh.nodes[p].pinned {
                    cloth.contact_hold[p] = cloth.contact_hold[p].max(cloth.contact_hold[i] * 0.95);
                }
            }
            if pre_lifted {
                for hop_factor in [0.85f32, 0.78f32] {
                    let prev_hold = cloth.contact_hold.clone();
                    for (i, node) in mesh.nodes.iter().enumerate() {
                        if node.pinned {
                            continue;
                        }
                        let max_nbr = mesh.neighbors[i].iter().map(|&j| prev_hold[j]).fold(0.0f32, f32::max);
                        cloth.contact_hold[i] = cloth.contact_hold[i].max(max_nbr * hop_factor);
                    }
                }
            }
            // Always refresh 2D local-neighborhood surface frames after XPBD passes so render
            // vertex skinning uses post-pass node orientations (eliminating stale pre-pass twist).
            update_local_turns(mesh, &cloth.points, carried, &mut turns);
            std::mem::swap(&mut cloth.was_touched, &mut touched);
            cloth.previous_h = h;
            for i in 0..cloth.points.len() {
                fastest = fastest.max((cloth.points[i] - cloth.previous[i]).length() / h);
            }
            if tick_end {
                if mesh.swing.is_some() {
                    let world: Vec<_> = cloth.points.iter().enumerate().map(|(i, &p)| p + offset(i)).collect();
                    let rec_turns: Vec<Quat> = turns.iter().map(|&q| rotation * q).collect();
                    cloth.display.record(&world, &targets, &rec_turns);
                    fastest = fastest.max(cloth.swing.velocity.length());
                } else {
                    cloth.display.record(&cloth.points, &targets, &turns);
                }
            }
            if frame_end {
                std::mem::swap(&mut cloth.animated, &mut targets);
                std::mem::swap(&mut cloth.bodies, &mut colliders);
                cloth.held = world_held;
                cloth.turn = carried;
            } else {
                std::mem::swap(&mut prev_colliders, &mut colliders);
            }
        }
        // Every vertex rides the nodes around it, each carrying it where it stood beside that node
        // in the made shape, turned as the cloth is turned there. A vertex only shifted with its
        // nodes would keep its old slant wherever the cloth swings or is lifted.
        let mut out = skinned.to_vec();
        let blend = fabric.blend.clamp(0., 1.);
        let eff_blend = self.steps.blend().max((rel_col_move / (0.015 * scale)).clamp(0., 1.));
        // Between physics ticks the same two poses are displayed. Do not replay an older offset.
        cloth.shown_blend = if self.steps.count == 0 { cloth.shown_blend.max(eff_blend) } else { eff_blend };
        let mut shown_pos: Vec<Vec3> = Vec::with_capacity(animated.len());
        let mut shown_turn: Vec<Quat> = Vec::with_capacity(animated.len());
        for (i, &target) in animated.iter().enumerate() {
            let (off, turn) = cloth.display.at(i, cloth.shown_blend);
            let point = held.iter().find(|&&(n, _)| n == i).map_or(target + off, |&(_, goal)| goal);
            shown_pos.push(point);
            shown_turn.push(turn);
        }
        let final_up = (turned * Vec3::Y).try_normalize().unwrap_or(Vec3::Y);
        let dt = self.now.saturating_sub(cloth.surface_ms) as f32 * 0.001;
        cloth.leg_recovery.resize(bodies.len(), 0.);
        let mut final_limb_tilted = false;
        for (ci, body) in bodies.iter().enumerate() {
            let sign = mesh.limb_signs.get(ci).copied().unwrap_or(0.);
            let lift = if sign.is_finite() && sign != 0. { relative_lift(&mesh.rest_axes, ci, body, turned) } else { 0. };
            final_limb_tilted |= lift > 0.005;
            let strength = ((lift - 0.005) / 0.075).clamp(0., 1.);
            cloth.leg_recovery[ci] = strength.max(cloth.leg_recovery[ci] - dt / 0.30);
        }
        let final_hold = cloth.contact_hold.iter().copied().fold(0.0f32, f32::max);
        cloth.surface_release = if final_limb_tilted { 1. } else { (cloth.surface_release - dt / 0.30).max(0.) };
        let recovery = cloth.surface_release;
        let final_smooth_w = if mesh.swing.is_none() || final_limb_tilted || rel_col_move > 0.0005 * scale || final_hold > 0.0 {
            1.0
        } else {
            0.0
        };
        let bind_eval = ColliderEval::new(
            final_up,
            final_smooth_w,
            &cloth.leg_recovery,
            scale,
            &mesh.limb_signs,
            &mesh.limb_sides,
            &mesh.rest_axes,
            turned,
            bodies,
            bodies,
        );
        // Interpolation can leave a display node inside a collider even after the leg stops.
        let any_shown_hit = !bodies.is_empty()
            && mesh.nodes.iter().enumerate().any(|(i, node)| {
                !fixed[i] && hits_any(&bind_eval, shown_pos[i], node.radius, &node.margins)
            });
        if any_shown_hit {
            let shown_eval = ColliderEval::new(
                final_up,
                final_smooth_w,
                &cloth.leg_recovery,
                scale,
                &mesh.limb_signs,
                &mesh.limb_sides,
                &mesh.rest_axes,
                turned,
                &cloth.bodies,
                bodies,
            );
            for _ in 0..3 {
                for link in &mesh.links {
                    let (wa, wb) = (!fixed[link.a] as u8 as f32, !fixed[link.b] as u8 as f32);
                    if wa + wb == 0. {
                        continue;
                    }
                    let offset_v = shown_pos[link.b] - shown_pos[link.a];
                    let length = offset_v.length();
                    if length < 1e-7 {
                        continue;
                    }
                    let depth = (mesh.nodes[link.a].depth + mesh.nodes[link.b].depth) * 0.5;
                    let stretch = length - link.rest;
                    let stiffness = if stretch > 0. { 1. } else { fabric.distance_at(depth) };
                    let shift = offset_v / length * stretch * stiffness / (wa + wb);
                    shown_pos[link.a] += shift * wa;
                    shown_pos[link.b] -= shift * wb;
                }
                for (i, node) in mesh.nodes.iter().enumerate() {
                    if fixed[i] {
                        continue;
                    }
                    let outward = (node.out_rest != Vec3::ZERO).then(|| (turned * node.out_rest).normalize_or_zero());
                    let nbr_hint = (!mesh.neighbors[i].is_empty()).then(|| {
                        let sum: Vec3 = mesh.neighbors[i].iter().map(|&j| shown_pos[j]).sum();
                        sum / mesh.neighbors[i].len() as f32
                    });
                    resolve_smooth_cached(
                        &shown_eval,
                        &mut shown_pos[i],
                        cloth.points[i],
                        nbr_hint,
                        outward,
                        node.radius,
                        node.half_edge,
                        &node.margins,
                    );
                }
            }
            if final_smooth_w > 0.01 {
                update_local_turns(mesh, &shown_pos, turned, &mut shown_turn);
            }
        }
        // Keep final rendered vertices smoothly outside each leg collider using their C1 weighted
        // simulation driver and analytical chord-sag margins (zero single-node Voronoi splits).
        let thigh_supports = mesh.thigh_supports(bodies, bodies, turned);
        let raised_side = mesh.raised_side(bodies, turned);
        let bind_drivers: Vec<(Vec3, Option<Vec3>)> = if bodies.is_empty() {
            Vec::new()
        } else {
            mesh.binds
                .iter()
                .map(|bind| {
                    let driver: Vec3 = bind.nodes.iter().map(|&(n, w)| shown_pos[n] * w).sum();
                    let out_dir = (bind.out_rest != Vec3::ZERO)
                        .then(|| (turned * bind.out_rest).normalize_or_zero());
                    (driver, out_dir)
                })
                .collect()
        };
        let guide_bind = |point: &mut Vec3, bind: &Bind| {
            let opposite = (-bind.out_rest.x * raised_side.signum() * 4.).clamp(0., 1.) * raised_side.abs();
            if opposite > 0. && held.is_empty() {
                let reach: f32 = bind.nodes.iter().map(|&(n,w)| mesh.nodes[n].reach * w).sum();
                let skin = skinned[bind.vertex];
                *point = skin + (*point - skin).clamp_length_max(bind.radius + reach * (1. - opposite));
            }
        };
        let resolve_bind_surface = |point: &mut Vec3, j: usize, bind: &Bind| {
            if let Some(&(driver, out_dir)) = bind_drivers.get(j) {
                let _ = resolve_smooth_cached(
                    &bind_eval,
                    point,
                    driver,
                    Some(driver),
                    out_dir,
                    bind.radius,
                    bind.half_edge,
                    &bind.margins,
                );
            }
        };
        let resolve_bind = |point: &mut Vec3, j: usize, bind: &Bind| {
            for thigh in thigh_supports.iter().flatten() {
                let _ = thigh.project(point, bind.rest, bind.out_rest, bind.radius);
            }
            resolve_bind_surface(point, j, bind);
        };
        let carry = turned * cloth.surface_turn.inverse();
        let share = 1.0 - (-30.0 * dt).exp();
        for (j, bind) in mesh.binds.iter().enumerate() {
            let carried_pt: Vec3 = bind.nodes.iter().map(|&(n, w)| {
                (shown_pos[n] + shown_turn[n] * (bind.rest - mesh.nodes[n].rest)) * w
            }).sum();
            out[bind.vertex] = out[bind.vertex].lerp(carried_pt, blend * bind.attachment_weight);
            if recovery > 0.0 && !bind.nodes.iter().any(|&(n, _)| held.iter().any(|&(i, _)| i == n)) {
                if let Some(&previous) = cloth.surface_offsets.get(j) {
                    let previous = skinned[bind.vertex] + carry * previous;
                    out[bind.vertex] = previous.lerp(out[bind.vertex], 1.0 - (1.0 - share) * recovery);
                }
            }
            guide_bind(&mut out[bind.vertex], bind);
            resolve_bind(&mut out[bind.vertex], j, bind);
        }
        mesh.surface.limit(&mut out, skinned, scale, |points| {
            if !bodies.is_empty() {
                mesh.surface.lift_edges(points, &bind_eval);
                for (j, bind) in mesh.binds.iter().enumerate() {
                    resolve_bind_surface(&mut points[bind.vertex], j, bind);
                }
            }
        });
        let moved = fastest > QUIET * scale || !held.is_empty() || jump > 1e-5 * scale;
        if skirt_trace_active() && (reset_reason.is_some() || self.now.saturating_sub(cloth.surface_ms) >= 40) {
            let max_disp_mm = mesh
                .nodes
                .iter()
                .enumerate()
                .filter(|(_, n)| !n.pinned)
                .map(|(i, _)| shown_pos[i].distance(animated[i]) / scale.max(1e-5) * 1000.0)
                .fold(0.0f32, f32::max);
            let max_stretch_pct = mesh
                .links
                .iter()
                .filter(|l| l.rest > 1e-5)
                .map(|l| ((shown_pos[l.a].distance(shown_pos[l.b]) / l.rest) - 1.0).abs() * 100.0)
                .fold(0.0f32, f32::max);
            let max_pen_mm = mesh
                .nodes
                .iter()
                .enumerate()
                .filter(|(_, n)| !n.pinned)
                .map(|(i, node)| {
                    bodies
                        .iter()
                        .enumerate()
                        .map(|(ci, body)| {
                            let margin = if node.margins.len() == bodies.len() { node.margins[ci] } else { node.radius };
                            let (c, _, r) = nearest_body_wall(
                                body,
                                bind_eval.cols[ci].is_pelvis_cap,
                                bind_eval.up_dir,
                                bind_eval.scale,
                                shown_pos[i],
                            );
                            ((r + margin) - shown_pos[i].distance(c)).max(0.0) / scale.max(1e-5) * 1000.0
                        })
                        .fold(0.0f32, f32::max)
                })
                .fold(0.0f32, f32::max);
            let frame_jump_mm = if cloth.rendered.len() == out.len() {
                mesh.binds
                    .iter()
                    .map(|b| out[b.vertex].distance(cloth.rendered[b.vertex]) / scale.max(1e-5) * 1000.0)
                    .fold(0.0f32, f32::max)
            } else {
                0.0
            };
            let touched_n = cloth.was_touched.iter().filter(|&&v| v).count();
            let max_hold_now = cloth.contact_hold.iter().copied().fold(0.0f32, f32::max);
            let thigh_n = thigh_supports.iter().filter(|t| t.is_some()).count();
            skirt_trace_line(&format!(
                "{{\"kind\":\"skirt\",\"t_ms\":{},\"id\":{},\"nodes\":{},\"pinned\":{},\"reset\":{},\"jump_mm\":{:.2},\"turn_dot\":{:.3},\"rel_col_mm\":{:.2},\"subdiv\":{},\"fastest\":{:.2},\"max_disp_mm\":{:.2},\"max_stretch_pct\":{:.2},\"max_pen_mm\":{:.2},\"frame_jump_mm\":{:.2},\"touched\":{},\"max_hold\":{:.3},\"raised_side\":{:.3},\"thigh_n\":{},\"recovery\":{:.3},\"shown_hit\":{},\"blend\":{:.3},\"swing\":[{:.3},{:.3}]}}",
                self.now,
                id,
                mesh.nodes.len(),
                mesh.nodes.iter().filter(|n| n.pinned).count(),
                reset_reason.map_or("null".to_owned(), |r| format!("\"{r}\"")),
                jump / scale.max(1e-5) * 1000.0,
                turn_dot,
                rel_col_move / scale.max(1e-5) * 1000.0,
                subdiv,
                fastest / scale.max(1e-5),
                max_disp_mm,
                max_stretch_pct,
                max_pen_mm,
                frame_jump_mm,
                touched_n,
                max_hold_now,
                raised_side,
                thigh_n,
                recovery,
                any_shown_hit,
                blend,
                cloth.swing.offset.x,
                cloth.swing.offset.z,
            ));
        }
        cloth.surface_offsets.clear();
        cloth.surface_offsets.extend(mesh.binds.iter().map(|b| out[b.vertex] - skinned[b.vertex]));
        cloth.surface_turn = turned;
        cloth.surface_ms = self.now;
        cloth.shown_nodes = shown_pos;
        cloth.rendered.clone_from(&out);
        #[cfg(test)]
        bodies.clone_into(&mut cloth.displayed_bodies);
        self.keep_awake(moved);
        out
    }

    /// Swings the bones of chain `id` and writes their matrices back into `world` (metres).
    pub fn sway(
        &mut self,
        id: usize,
        chain: &Chain,
        world: &mut [Mat4],
        bodies: &[LegContact],
        zones: &[Option<crate::Target>],
    ) {
        let fabric = &chain.fabric;
        let g_dir = fabric.gravity_dir.try_normalize().unwrap_or(Vec3::NEG_Y);
        // For wide kimono sleeve roots offset off the arm axis, apply a gentle, bounded rigid
        // roll around the arm axis in arm-local space (rotating both root and descendants
        // coherently so skinning never shears or flips at 180° during dances).
        let mut root_pivots_xf: Vec<Option<Mat4>> = vec![None; chain.bones.len()];
        for (i, bone) in chain.bones.iter().enumerate() {
            let Some(piv) = bone.arm_pivot else { continue };
            if bone.tail.is_some() {
                continue;
            }
            let arm_m = world[piv.parent_node];
            let det = arm_m.determinant();
            if !det.is_finite() || det.abs() < 1e-8 {
                continue;
            }
            let inv_arm = arm_m.inverse();
            let raw = world[bone.node].w_axis.truncate();
            let p_local = inv_arm.transform_point3(raw);
            let a = piv.axis_local;
            let c_local = a * p_local.dot(a);
            let r_local = p_local - c_local;
            let Some(r_hat) = r_local.try_normalize() else { continue };
            let g_local = inv_arm.transform_vector3(g_dir);
            let g_perp = g_local - a * g_local.dot(a);
            let g_len = g_perp.length();
            if g_len < 0.12 {
                continue;
            }
            let g_hat = g_perp / g_len;
            let cos_t = r_hat.dot(g_hat).clamp(-1.0, 1.0);
            let sin_t = a.dot(r_hat.cross(g_hat));
            let theta = sin_t.atan2(cos_t);
            // Smoothly fade to zero when arm is vertical (g_len -> 0) or near 180° opposition
            // (cos_t -> -1) so fast dance swings never snap across the ±π branch cut or tear seams.
            let g_fade = ((g_len - 0.12) / 0.35).clamp(0.0, 1.0);
            let opp_fade = ((cos_t + 0.92) / 0.42).clamp(0.0, 1.0);
            let delta = (0.42 * theta).clamp(-0.66, 0.66) * g_fade * opp_fade;
            if delta.abs() < 1e-4 {
                continue;
            }
            let Some(arm_axis_w) = arm_m.transform_vector3(a).try_normalize() else { continue };
            let anchor_w = arm_m.transform_point3(c_local);
            let rot_w = Quat::from_axis_angle(arm_axis_w, delta);
            let xf = Mat4::from_translation(anchor_w)
                * Mat4::from_quat(rot_w)
                * Mat4::from_translation(-anchor_w);
            root_pivots_xf[i] = Some(xf);
        }
        for bone in &chain.bones {
            if bone.tail.is_none() {
                if let Some(xf) = root_pivots_xf[bone.root] {
                    world[bone.node] = xf * world[bone.node];
                }
            }
        }
        let animated: Vec<Vec3> = chain
            .bones
            .iter()
            .map(|bone| match bone.tail {
                Some(tail) => world[bone.node].transform_point3(tail),
                None => world[bone.node].w_axis.truncate(),
            })
            .collect();
        let root_turns: Vec<Quat> = chain
            .bones
            .iter()
            .map(|bone| {
                if bone.parent.is_none() {
                    bone_rot(&world[bone.node])
                } else {
                    Quat::IDENTITY
                }
            })
            .collect();
        let gentle_breasts = !self.is_original_mode();
        let listed: Vec<LegContact> = chain.colliders.iter().filter_map(|&i| bodies.get(i).copied()).collect();
        let center_now = chain
            .center
            .and_then(|c| world.get(c))
            .map_or(Vec3::ZERO, |m| m.w_axis.truncate());
        let tipped = (Quat::from_mat4(&world[chain.upright.0]) * chain.upright.1).dot(g_dir).clamp(0., 1.);
        let fresh = || {
            let mut init = animated.clone();
            if chain.drape {
                // Free-draping cloth (sleeves, back capes) starts hanging cleanly under gravity
                // rather than sticking out horizontally from a T-pose bind orientation.
                for (i, bone) in chain.bones.iter().enumerate() {
                    let Some(p) = bone.parent else { continue };
                    if bone.rigid {
                        init[i] = init[p] + (animated[i] - animated[p]);
                        continue;
                    }
                    let raw = (animated[i] - animated[p]).try_normalize().unwrap_or(g_dir);
                    let dir = raw.lerp(g_dir, 0.85).try_normalize().unwrap_or(g_dir);
                    let mut pt = init[p] + dir * bone.length;
                    resolve(&mut pt, bone.radius, &bone.margins, &listed);
                    if let Some(d) = (pt - init[p]).try_normalize() {
                        pt = init[p] + d * bone.length;
                    }
                    init[i] = pt;
                }
            }
            Strand {
                points: init.clone(),
                previous: init,
                animated: animated.clone(),
                root_turns: root_turns.clone(),
                bodies: listed.clone(),
                display: Deformation::new(animated.len(), Quat::IDENTITY),
                tipped,
                center_pos: center_now,
                was_touched: vec![false; animated.len()],
                contact_hold: vec![0.0; animated.len()],
            }
        };
        let tune = self.tuning_for(chain.kind);
        let hair_hang = if self.physics.mode == crate::profile::PhysicsMode::Author {
            1.0
        } else {
            self.physics.hair_gravity_hang.clamp(0., 1.)
        };
        let wind = self.wind;
        let strand = self.strands.entry(id).or_insert_with(fresh);
        let jump = strand.animated.iter().zip(&animated).map(|(a, b)| a.distance(*b)).fold(0., f32::max);
        let finite = strand.points.iter().all(|p| p.is_finite())
            && strand.previous.iter().all(|p| p.is_finite())
            && strand.root_turns.len() == root_turns.len()
            && strand.root_turns.iter().all(|q| q.is_finite())
            && strand.was_touched.len() == animated.len()
            && strand.contact_hold.len() == animated.len();
        if strand.points.len() != animated.len() || jump > TELEPORT || !finite {
            *strand = fresh();
        }
        let panel = fabric.connection() >= 2;
        // Fixed substep count for panels & strands alike so moving arms never change `h`,
        // Verlet velocity scale, damping rate, or restoration stiffness per 60 Hz tick.
        let subdivisions = SUBSTEPS;
        let h = 1. / (FREQUENCY as usize * subdivisions) as f32;
        let raw_damping = fabric.damping;
        let is_short_hair = chain.kind == PhysicsKind::Hair && chain.bones.len() <= 2;
        let min_damping = match chain.kind {
            PhysicsKind::EarsTails => 0.28,
            PhysicsKind::Hair if is_short_hair => 0.35,
            PhysicsKind::Hair => 0.16,
            _ => 0.02,
        };
        let damping = (raw_damping * tune.damping).clamp(min_damping, 0.95);
        let keep = (1. - damping).powf(h / STEP);
        let coupling = fabric.bending.clamp(0., 1.);
        let shear_keep = (1. - damping * 0.5).clamp(0.05, 1.).powf(h / STEP);
        let depth_inertia = fabric.inertia.depth.clamp(0., 1.);
        let depth_share = depth_inertia / (1. + depth_inertia);
        let speed = fabric.inertia.speed();
        let attenuation = fabric.attenuation.clamp(0., 1.);
        let bend_share = restored(coupling, 1. / PASSES as f32) * 0.5;
        let mut turns = vec![Quat::IDENTITY; chain.bones.len()];
        let mut fastest = 0f32;
        let mut prev_colliders = Vec::with_capacity(listed.len().max(strand.bodies.len()));
        prev_colliders.extend_from_slice(&strand.bodies);
        let mut colliders = Vec::with_capacity(listed.len());
        let mut prev_root_turns = strand.root_turns.clone();
        let mut prev_targets = strand.animated.clone();
        let mut targets = Vec::with_capacity(animated.len());
        let mut touched = vec![false; chain.bones.len()];
        let mut contact_normal = vec![Vec3::ZERO; chain.bones.len()];
        let mut restored_shift = vec![Vec3::ZERO; chain.bones.len()];
        let mut prev_center = strand.center_pos;
        for (t, time, tick_end, frame_end) in self.steps.samples(self.now, subdivisions) {
            let cur_center = strand.center_pos.lerp(center_now, t);
            let center_step = if chain.center.is_some() { cur_center - prev_center } else { Vec3::ZERO };
            prev_center = cur_center;
            between_into(&strand.bodies, &listed, t, &mut colliders);
            targets.clear();
            targets.extend(strand.animated.iter().zip(&animated).map(|(a, b)| a.lerp(*b, t)));
            let root_pivots: Vec<Vec3> = strand.points.clone();
            let root_travel: Vec<Vec3> = chain.bones.iter().enumerate()
                .map(|(i, b)| if b.parent.is_none() { (targets[i] - strand.points[i]) - center_step } else { Vec3::ZERO })
                .collect();
            let carried_root_turns: Vec<Quat> = strand
                .root_turns
                .iter()
                .zip(&root_turns)
                .map(|(&a, &b)| a.slerp(b, t))
                .collect();
            let root_deltas: Vec<(Quat, f32)> = carried_root_turns
                .iter()
                .zip(&prev_root_turns)
                .map(|(&cur, &prev)| {
                    let mut d = (cur * prev.inverse()).normalize();
                    if d.w < 0. {
                        d = -d;
                    }
                    let angle = 2. * d.w.clamp(-1., 1.).acos();
                    (d, angle)
                })
                .collect();
            prev_root_turns = carried_root_turns;
            let parent_travel: Vec<_> = if panel {
                chain.bones.iter().enumerate().map(|(i, b)| {
                    if b.rigid { targets[i] - strand.points[i] } else { strand.points[i] - strand.previous[i] }
                }).collect()
            } else { Vec::new() };
            let upright = strand.tipped + (tipped - strand.tipped) * t;
            let gravity = g_dir * (fabric.gravity * tune.gravity) * (1. - fabric.falloff.clamp(0., 1.) * upright);
            let down = gravity.normalize_or_zero();
            for (i, bone) in chain.bones.iter().enumerate() {
                if bone.parent.is_none() {
                    strand.points[i] = targets[i];
                    strand.previous[i] = targets[i];
                } else if !bone.rigid {
                    if center_step != Vec3::ZERO {
                        strand.points[i] += center_step;
                        strand.previous[i] += center_step;
                    }
                    let is_breast = chain.kind == PhysicsKind::Breasts
                        || matches!(zones[bone.node], Some(crate::Target::Breast { .. }));
                    if is_breast {
                        // Bounded breast response in Engine mode so default grabs/motion never over-deform.
                        let p = bone.parent.unwrap();
                        let tip_step = (targets[i] - prev_targets[i]) - center_step;
                        let follow = if gentle_breasts { 0.65 } else { 0.28 };
                        let along = tip_step * follow;
                        strand.points[i] += along;
                        strand.previous[i] += along;
                        let wind_gain = if gentle_breasts { 1.0 } else { 3.2 };
                        let air = wind.at(
                            strand.points[i],
                            id * 31 + i,
                            time,
                            fabric.blown(bone.depth) * wind_gain * tune.cursor,
                        );
                        let touch = self
                            .chest_touch
                            .filter(|(target, _)| zones[bone.node] == Some(*target))
                            .map(|(_, offset)| {
                                if gentle_breasts {
                                    (offset * 0.35).clamp_length_max(0.010)
                                } else {
                                    offset
                                }
                            });
                        let touch_offset = touch.map_or(Vec3::ZERO, |off| off * (bone.length / 0.055));
                        let rest_dir = ((targets[i] - targets[p]) + touch_offset)
                            .try_normalize()
                            .unwrap_or(Vec3::NEG_Y);
                        let goal_pt = strand.points[p] + rest_dir * bone.length;
                        let omega = 18.0 * tune.stiffness.clamp(0.4, 2.5).sqrt();
                        let base_zeta = if gentle_breasts { 0.55 } else { 0.22 };
                        let zeta = (base_zeta * tune.damping.clamp(0.3, 2.5)).clamp(0.08, 0.85);
                        let bone_keep = (-2.0 * zeta * omega * h).exp();
                        let spring_acc = (goal_pt - strand.points[i])
                            * (omega * omega)
                            * tune.gravity.clamp(0.4, 2.5);
                        let velocity = ((strand.points[i] - strand.previous[i]) / h
                            + (spring_acc + air) * h)
                            * bone_keep;
                        strand.previous[i] = strand.points[i];
                        strand.points[i] += velocity.clamp_length_max(speed.min(2.4)) * h;
                    } else {
                        if !panel && !chain.drape && chain.kind != PhysicsKind::Hair {
                            let (delta_rot, rot_angle) = root_deltas[bone.root];
                            let ang_speed = rot_angle / h;
                            let min_ang = 1.8;
                            if rot_angle > 1e-4 && ang_speed > min_ang {
                                let ramp = ((ang_speed - min_ang) / 2.6).clamp(0., 1.);
                                let carry_scale = match chain.kind {
                                    PhysicsKind::EarsTails => 0.40,
                                    PhysicsKind::Hair if is_short_hair => 0.25,
                                    _ => 0.75,
                                };
                                let rot_carry = (carry_scale * ramp).clamp(0., 0.85);
                                let spin = Quat::IDENTITY.slerp(delta_rot, rot_carry);
                                let pivot = root_pivots[bone.root];
                                strand.points[i] = pivot + spin * (strand.points[i] - pivot);
                                strand.previous[i] = pivot + spin * (strand.previous[i] - pivot);
                            }
                        }
                        let along = fabric.inertia.carried(root_travel[bone.root], h, bone.depth, 1.);
                        strand.points[i] += along;
                        strand.previous[i] += along;
                        let raw_blown = fabric.blown(bone.depth);
                        let base_blown = match chain.kind {
                            PhysicsKind::EarsTails => {
                                raw_blown.max(0.35 * (0.45 + 0.55 * bone.depth))
                            }
                            PhysicsKind::Hair if !is_short_hair && raw_blown > 0.01 => {
                                raw_blown.max(0.28 * (0.45 + 0.55 * bone.depth))
                            }
                            _ => raw_blown,
                        };
                        let chain_wind_gain = match chain.kind {
                            PhysicsKind::EarsTails => 5.5,
                            PhysicsKind::Hair if is_short_hair => 1.0,
                            PhysicsKind::Hair => 3.5,
                            PhysicsKind::UpperCloth | PhysicsKind::LowerCloth => 4.0,
                            _ => 1.0,
                        };
                        let air = wind.at(
                            strand.points[i],
                            id * 31 + i,
                            time,
                            base_blown * chain_wind_gain * tune.cursor,
                        );
                        let velocity = (strand.points[i] - strand.previous[i]) / h;
                        let velocity = if panel {
                            let carrier_velocity = (parent_travel[bone.parent.unwrap()] - along) * (coupling / h);
                            let damped = carrier_velocity + (velocity - carrier_velocity) * keep;
                            let (l, r) = chain.cross_roots[bone.root];
                            let across = (targets[r] - targets[l]).normalize_or_zero();
                            let shear_coupling = if bone.aim.is_none() {
                                let free_edge = 0.5 * coupling;
                                free_edge + (1. - free_edge) * across.dot(down).abs()
                            } else { 1. };
                            let dragged = carrier_velocity.dot(across) * shear_coupling * (1. - depth_share * bone.depth);
                            let shear_speed = dragged + (velocity.dot(across) - dragged) * shear_keep;
                            damped + across * (shear_speed - damped.dot(across)) + (gravity + air) * h
                        } else { (velocity + (gravity + air) * h) * keep };
                        strand.previous[i] = strand.points[i];
                        strand.points[i] += velocity.clamp_length_max(speed) * h;
                    }
                }
            }
            let pre_pass: Vec<Vec3> = strand.points.clone();
            restored_shift.fill(Vec3::ZERO);
            touched.fill(false);
            contact_normal.fill(Vec3::ZERO);
            let mut any_contact = false;
            for pass in 0..PASSES {
                for &(i, p, j, q) in &chain.bends {
                    let swing = |i: usize, p: usize| {
                        let made = (targets[i] - targets[p]).try_normalize()?;
                        let now = (strand.points[i] - strand.points[p]).try_normalize()?;
                        Some((made, Quat::from_rotation_arc(made, now)))
                    };
                    if let (Some((a, left)), Some((b, right))) = (swing(i, p), swing(j, q)) {
                        for (i, p, made, turn) in [(i, p, a, left.slerp(right, bend_share)), (j, q, b, right.slerp(left, bend_share))] {
                            let span = strand.points[i].distance(strand.points[p]);
                            let moved = strand.points[p] + (turn * made) * span - strand.points[i];
                            strand.points[i] += moved;
                            strand.previous[i] += moved * attenuation;
                        }
                    }
                }
                for &(Link { a, b, rest }, seam_share) in &chain.seams {
                    let offset = strand.points[b] - strand.points[a];
                    let length = offset.length();
                    if length > 1e-7 {
                        let wa = !chain.bones[a].rigid as u8 as f32;
                        let wb = !chain.bones[b].rigid as u8 as f32;
                        if wa + wb <= 0.0 {
                            continue;
                        }
                        let axial = chain.bones[b].parent == Some(a);
                        let share = if panel && axial && rest > 1e-7 {
                            let strain = (length / rest - 1.).abs();
                            (seam_share + strain).min(1.)
                        } else {
                            seam_share
                        };
                        let shift = offset / length * (length - rest) * share / (wa + wb);
                        strand.points[a] += shift * wa;
                        strand.points[b] -= shift * wb;
                        strand.previous[a] += shift * (wa * attenuation);
                        strand.previous[b] -= shift * (wb * attenuation);
                    }
                }
                for (i, bone) in chain.bones.iter().enumerate() {
                    let Some(p) = bone.parent else {
                        strand.points[i] = targets[i];
                        strand.previous[i] = targets[i];
                        turns[i] = Quat::IDENTITY;
                        continue;
                    };
                    if bone.rigid {
                        turns[i] = turns[p];
                        strand.points[i] = strand.points[p] + turns[p] * (targets[i] - targets[p]);
                        strand.previous[i] = strand.points[i];
                        continue;
                    }
                    let is_breast = chain.kind == PhysicsKind::Breasts
                        || matches!(zones[bone.node], Some(crate::Target::Breast { .. }));
                    let inherited_raw = chain.bones[p].parent.map_or(Quat::IDENTITY, |g| turns[g]);
                    let inherited = if panel || is_breast {
                        inherited_raw
                    } else if chain.drape {
                        Quat::IDENTITY.slerp(inherited_raw, 0.70)
                    } else if chain.kind == PhysicsKind::EarsTails {
                        Quat::IDENTITY.slerp(inherited_raw, 0.45)
                    } else if chain.kind == PhysicsKind::Hair {
                        Quat::IDENTITY.slerp(inherited_raw, 0.35)
                    } else if chain.kind == PhysicsKind::UpperCloth {
                        Quat::IDENTITY.slerp(inherited_raw, 0.55)
                    } else {
                        Quat::IDENTITY
                    };
                    let touch = self
                        .chest_touch
                        .filter(|(target, _)| zones[bone.node] == Some(*target))
                        .map(|(_, offset)| {
                            if is_breast && gentle_breasts {
                                (offset * 0.35).clamp_length_max(0.010)
                            } else {
                                offset
                            }
                        });
                    let span = if panel { strand.points[i].distance(strand.points[p]) } else { bone.length };
                    let touch_offset = touch.map_or(Vec3::ZERO, |offset| {
                        if is_breast { offset * (span / 0.055) } else { offset }
                    });
                    let goal_vec = if chain.drape {
                        // Let cloth hang near horizontal, but follow the animated direction as
                        // the arm rises so the sleeve cannot fold back toward the neck.
                        let raw = (inherited * (targets[i] - targets[p])).try_normalize().unwrap_or(Vec3::NEG_Y);
                        let non_down = (raw.y.min(-0.1) + 0.85).max(0.0);
                        let hang = 0.65 + 0.35 * non_down;
                        let raised = ((raw.y + 0.1) / 0.75).clamp(0.0, 1.0);
                        let fade = raised * raised * (3.0 - 2.0 * raised);
                        raw.lerp(Vec3::NEG_Y, hang + (0.15 - hang) * fade)
                    } else if chain.kind == PhysicsKind::Hair {
                        // Keep styled direction near the scalp, but let gravity dominate down the strand
                        // so tilting the head never lifts hanging hair up into the air like rigid plastic.
                        let raw = (inherited * (targets[i] - targets[p])).try_normalize().unwrap_or(Vec3::NEG_Y);
                        let grav_weight = ((fabric.gravity * tune.gravity) / 6.0).clamp(0.25, 1.0);
                        let gravity_share = (bone.depth * 1.15 * grav_weight * hair_hang).clamp(0.0, 0.92);
                        raw.lerp(Vec3::NEG_Y, gravity_share).try_normalize().unwrap_or(Vec3::NEG_Y)
                    } else {
                        inherited * (targets[i] - targets[p])
                    };
                    let reference = (goal_vec + touch_offset).try_normalize().unwrap_or(Vec3::NEG_Y);
                    let cone_limit = if is_breast {
                        if gentle_breasts {
                            let cap = (if touch.is_some() { 10.0_f32 } else { 8.0_f32 }).to_radians();
                            Some(fabric.bend(bone.depth).map_or(cap, |lim| lim.min(cap)))
                        } else {
                            let cap = if touch.is_some() {
                                22.0_f32
                            } else {
                                (14.0_f32 / tune.stiffness.clamp(0.4, 2.5)).clamp(6.0, 22.0)
                            }.to_radians();
                            Some(fabric.bend(bone.depth).map_or(cap, |lim| lim.max(cap * 0.85).min(24.0_f32.to_radians())))
                        }
                    } else if chain.drape {
                        Some(fabric.bend(bone.depth).map_or(68_f32.to_radians(), |b| b.max(46_f32.to_radians())))
                    } else {
                        fabric.bend(bone.depth)
                    };
                    let aim = |point: Vec3, share: f32| {
                        let along = (point - strand.points[p]).try_normalize().unwrap_or(reference);
                        strand.points[p] + towards(along, reference, share, cone_limit) * span
                    };
                    let mut point = if pass == 0 {
                        let kept = aim(strand.points[i], 0.);
                        if is_breast {
                            // Spring acceleration already drives tangential bounce at ~2.9 Hz;
                            // project radial/cone drift onto `previous` without damping tangential velocity.
                            let d_proj = kept - strand.points[i];
                            restored_shift[i] = d_proj;
                            strand.previous[i] += d_proj;
                            kept
                        } else {
                            let sub_f = subdivisions.max(1) as f32;
                            let corrections = if panel {
                                1. / sub_f
                            } else if chain.drape {
                                0.55 / sub_f
                            } else {
                                STRAND_CORRECTIONS / sub_f
                            };
                            let mut restore_strength =
                                (fabric.restoration_at(bone.depth) * tune.stiffness).clamp(0., 0.98);
                            // Continuous contact hold envelope eliminates 30 Hz binary flip-flop
                            // between touched (0.35x) and untouched (1.0x) restoration.
                            restore_strength *= 1.0 - 0.65 * strand.contact_hold[i];
                            let bone_attenuation = attenuation;
                            let restored_pt = aim(strand.points[i], restored(restore_strength, corrections));
                            let d_restore = restored_pt - kept;
                            restored_shift[i] = d_restore;
                            strand.previous[i] += d_restore * bone_attenuation;
                            restored_pt
                        }
                    } else if touched[i] {
                        let dir = (strand.points[i] - strand.points[p]).try_normalize().unwrap_or(reference);
                        strand.points[p] + dir * span
                    } else {
                        aim(strand.points[i], 0.)
                    };
                    let hung = point - strand.points[bone.root];
                    let base_near = bone.tether * (1. - fabric.compression.clamp(0., 1.));
                    let near = if touched[i] { base_near * 0.62 } else { base_near };
                    if hung.length() < near && hung.length_squared() > 1e-12 {
                        let target_pt = strand.points[bone.root] + hung.normalize() * near;
                        point = if touched[i] { target_pt } else { aim(target_pt, 0.) };
                    }
                    if matches!(chain.kind, PhysicsKind::Hair | PhysicsKind::UpperCloth | PhysicsKind::LowerCloth)
                        && span > 0.035 && !colliders.is_empty()
                    {
                        // Prevent long hair and cloth segments from crossing a collider between joints.
                        let mut mid = (strand.points[p] + point) * 0.5;
                        let prev_mid = (strand.previous[p] + strand.previous[i]) * 0.5;
                        let tgt_mid = (targets[p] + targets[i]) * 0.5;
                        if let Some(nm) = resolve_contact(
                            &mut mid,
                            prev_mid,
                            tgt_mid,
                            None,
                            bone.radius,
                            if bone.mid_margins.len() == colliders.len() {
                                &bone.mid_margins
                            } else {
                                &bone.margins
                            },
                            &prev_colliders,
                            &colliders,
                        ) {
                            let push = mid - (strand.points[p] + point) * 0.5;
                            point += push * 1.5;
                            touched[i] = true;
                            any_contact = true;
                            contact_normal[i] += nm;
                            if let Some(dir) = (point - strand.points[p]).try_normalize() {
                                point = strand.points[p] + dir * span;
                            }
                        }
                    }
                    if let Some(n) = resolve_contact(
                        &mut point,
                        strand.previous[i],
                        targets[i],
                        None,
                        bone.radius,
                        &bone.margins,
                        &prev_colliders,
                        &colliders,
                    ) {
                        touched[i] = true;
                        any_contact = true;
                        contact_normal[i] += n;
                        if let Some(dir) = (point - strand.points[p]).try_normalize() {
                            point = strand.points[p] + dir * span;
                            if pass + 1 == PASSES {
                                if let Some(n2) = resolve_contact(
                                    &mut point,
                                    strand.previous[i],
                                    targets[i],
                                    None,
                                    bone.radius,
                                    &bone.margins,
                                    &prev_colliders,
                                    &colliders,
                                ) {
                                    contact_normal[i] += n2;
                                }
                            }
                        }
                    }
                    strand.points[i] = point;
                    if chain.bones[p].aim == Some(i) {
                        let from = targets[i] - targets[p];
                        let to = point - strand.points[p];
                        if let (Some(from), Some(to)) = (from.try_normalize(), to.try_normalize()) {
                            let mut turn = if panel {
                                Quat::from_rotation_arc(from, to)
                            } else {
                                let expected = inherited_raw * from;
                                (Quat::from_rotation_arc(expected, to) * inherited_raw).normalize()
                            };
                            if !panel && !is_breast {
                                let max_turn = if chain.drape { 1.55 } else { 1.35 };
                                let rel_angle = 2. * turn.w.abs().clamp(0., 1.).acos();
                                if rel_angle > max_turn {
                                    turn = Quat::IDENTITY.slerp(turn, max_turn / rel_angle).normalize();
                                }
                            }
                            turns[p] = turn;
                        }
                    }
                    turns[i] = turns[p];
                }
            }
            if any_contact {
                let friction_keep = 1. - fabric.friction.clamp(0., 1.);
                for (i, bone) in chain.bones.iter().enumerate() {
                    if bone.parent.is_none() || bone.rigid || !touched[i] {
                        continue;
                    }
                    let is_breast = chain.kind == PhysicsKind::Breasts
                        || matches!(zones[bone.node], Some(crate::Target::Breast { .. }));
                    let bone_attenuation = if is_breast { attenuation.clamp(0.35, 0.50) } else { attenuation };
                    let true_prev = strand.previous[i] - restored_shift[i] * bone_attenuation;
                    let mut vel = pre_pass[i] - true_prev;
                    if let Some(normal) = contact_normal[i].try_normalize() {
                        let inward = vel.dot(normal);
                        if inward < 0. {
                            vel -= normal * inward;
                        }
                    }
                    let rest_eps = 0.10 * h;
                    let kept_vel = vel * friction_keep;
                    strand.previous[i] = if kept_vel.length_squared() < rest_eps * rest_eps {
                        strand.points[i]
                    } else {
                        strand.points[i] - kept_vel
                    };
                }
            }
            let hold_decay = (h / 0.15).clamp(0., 1.);
            for (ch, &t_now) in strand.contact_hold.iter_mut().zip(&touched) {
                *ch = if t_now { 1.0 } else { (*ch - hold_decay).max(0.0) };
            }
            std::mem::swap(&mut strand.was_touched, &mut touched);
            for i in 0..strand.points.len() {
                fastest = fastest.max((strand.points[i] - strand.previous[i]).length() / h);
            }
            if tick_end {
                if panel {
                    for (i, bone) in chain.bones.iter().enumerate().rev() {
                        let (from, share) = match bone.parent {
                            None => (Quat::IDENTITY, fabric.root_rotation),
                            Some(p) => (turns[p], if bone.aim.is_some() { fabric.rotational_interpolation } else { 0. }),
                        };
                        turns[i] = from.slerp(turns[i], share.clamp(0., 1.));
                    }
                }
                strand.display.record(&strand.points, &targets, &turns);
            }
            if frame_end {
                std::mem::swap(&mut strand.animated, &mut targets);
                strand.root_turns = root_turns.clone();
                std::mem::swap(&mut strand.bodies, &mut colliders);
                strand.tipped = upright;
                strand.center_pos = cur_center;
            } else {
                std::mem::swap(&mut prev_targets, &mut targets);
                std::mem::swap(&mut prev_colliders, &mut colliders);
            }
        }
        let blend = fabric.blend.clamp(0., 1.);
        for (i, bone) in chain.bones.iter().enumerate() {
            if bone.tail.is_none() {
                // A fixed sewn edge follows its animated arm exactly, including between simulation ticks.
                if panel && bone.parent.is_none() && fabric.root_rotation == 0. { continue; }
                let (mut offset, mut turn) = strand.display.at(i, self.steps.blend());
                if chain.kind == PhysicsKind::Breasts
                    || matches!(zones[bone.node], Some(crate::Target::Breast { .. }))
                {
                    // Pure rotation around the breast root (zero root translation), bounded in Engine mode.
                    offset = Vec3::ZERO;
                    turn = Quat::IDENTITY.slerp(turn, 0.95);
                    if gentle_breasts {
                        let held = self
                            .chest_touch
                            .is_some_and(|(target, _)| zones[bone.node] == Some(target));
                        let cap = (if held { 10.0_f32 } else { 8.0_f32 }).to_radians();
                        let angle = 2.0 * turn.w.abs().clamp(0.0, 1.0).acos();
                        if angle > cap && angle > 1e-5 {
                            turn = Quat::IDENTITY.slerp(turn, cap / angle);
                        }
                    }
                } else if bone.parent.is_none()
                    && chain.kind == PhysicsKind::UpperCloth
                    && !chain.drape
                    && !panel
                    && fabric.restoration[0] >= 0.24
                {
                    offset = Vec3::ZERO;
                }
                world[bone.node] = Mat4::from_translation(animated[i] + offset * blend)
                    * Mat4::from_quat(Quat::IDENTITY.slerp(turn, blend))
                    * Mat4::from_translation(-animated[i])
                    * world[bone.node];
            }
        }
        if skirt_trace_active() && self.now % 80 < 18 {
            let max_off_mm = strand
                .points
                .iter()
                .zip(&animated)
                .map(|(p, a)| p.distance(*a) * 1000.0)
                .fold(0.0f32, f32::max);
            let touched_n = strand.was_touched.iter().filter(|&&v| v).count();
            skirt_trace_line(&format!(
                "{{\"kind\":\"sway\",\"t_ms\":{},\"id\":{},\"cat\":\"{:?}\",\"drape\":{},\"bones\":{},\"subdiv\":{},\"fastest\":{:.2},\"max_off_mm\":{:.2},\"jump_mm\":{:.2},\"touched\":{}}}",
                self.now,
                id,
                chain.kind,
                chain.drape,
                chain.bones.len(),
                subdivisions,
                fastest,
                max_off_mm,
                jump * 1000.0,
                touched_n,
            ));
        }
        self.keep_awake(fastest > QUIET || jump > 1e-5);
    }
}

fn skirt_trace_sink() -> Option<&'static std::sync::Mutex<std::io::BufWriter<std::fs::File>>> {
    use std::sync::{Mutex, OnceLock};
    static SINK: OnceLock<Option<Mutex<std::io::BufWriter<std::fs::File>>>> = OnceLock::new();
    SINK.get_or_init(|| {
        let path = std::env::var_os("OPENANIMATES_SKIRT_LOG")?;
        if path.is_empty() {
            return None;
        }
        let file = std::fs::OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(true)
            .open(path)
            .ok()?;
        Some(Mutex::new(std::io::BufWriter::new(file)))
    })
    .as_ref()
}

fn skirt_trace_active() -> bool {
    skirt_trace_sink().is_some()
}

fn skirt_trace_line(line: &str) {
    use std::io::Write;
    if let Some(sink) = skirt_trace_sink() {
        if let Ok(mut w) = sink.lock() {
            let _ = writeln!(w, "{line}");
            let _ = w.flush();
        }
    }
}

/// A skirt on a stand: the same motions for any solver, measured in numbers.
#[cfg(test)]
mod stand {
    use super::*;

    const ROWS: usize = 11;
    const COLS: usize = 32;
    const LENGTH: f32 = 0.36;

    #[test]
    fn arm_pivots_match_direct_and_split_arm_parents() {
        let parents = [None, Some(0), Some(1), Some(0), Some(1), Some(2), Some(0)];
        let rest = [
            (0., 0.), (0.10, 0.), (0.20, 0.),
            (0.05, -0.08), (0.15, -0.08), (0.25, -0.08), (0.30, 0.),
        ].map(|(x, y)| Mat4::from_translation(Vec3::new(x, y, 0.)));
        let mut chain = Chain::bind(
            &[3, 4, 5], &HashMap::new(), &parents, &[0, 1, 2, 3, 4, 5, 6],
            &rest, Fabric::default(), vec![], &[],
        ).unwrap();
        chain.attach_arm_pivots(&parents, &rest, &[(0, 6)]);
        let root = |node| chain.bones.iter().find(|b| b.node == node && b.parent.is_none()).unwrap();
        for node in [3, 4] {
            let pivot = root(node).arm_pivot.unwrap();
            assert_eq!(pivot.parent_node, 0);
            assert!(pivot.axis_local.dot(Vec3::X) > 0.999);
        }
        assert!(root(5).arm_pivot.is_none());
    }

    #[test]
    fn penetration_check_includes_the_expanded_pelvis_wall() {
        let bodies = [LegContact {
            start: Vec3::ZERO,
            end: Vec3::X * 0.2,
            start_radius: 0.05,
            end_radius: 0.05,
        }];
        let eval = ColliderEval::new(
            Vec3::Z, 1.0, &[], 1.0, &[0.0], &[], &[], Quat::IDENTITY, &bodies, &bodies,
        );
        let point = Vec3::new(0.1, 0.02, 0.08);
        assert!(clearance(&bodies[0], point) > 0.003);
        assert!(hits_any(&eval, point, 0.003, &[0.003]));
        assert!(!hits_any(&eval, Vec3::new(0.1, 0.08, 0.08), 0.003, &[0.003]));
    }

    #[test]
    fn package_depth_curves_and_relative_reduction() {
        let legacy: Fabric = serde_json::from_str(r#"{"radius":[0.01,0.03],"spacing":0.045}"#).unwrap();
        let fabric: Fabric = serde_json::from_str(
            r#"{"radius":[0.01,0.03],"slopes":{"radius":[0,0]},"reduction":0.09}"#,
        ).unwrap();
        assert!((legacy.radius_at(0.25) - 0.015).abs() < 1e-6);
        assert!((fabric.radius_at(0.25) - 0.013125).abs() < 1e-6);
        let (rest, indices, paint) = skirt();
        let count = |points: &[Vec3], f: &Fabric| Mesh::bind(points, &indices, Some(&paint), None, 1., f, &[]).unwrap().nodes.len();
        let twice: Vec<_> = rest.iter().map(|&p| p * 2.).collect();
        assert_eq!(count(&rest, &fabric), count(&twice, &fabric));
        assert!(count(&twice, &legacy) > count(&rest, &legacy));
    }

    pub(super) fn skirt() -> (Vec<Vec3>, Vec<u32>, Vec<bool>) {
        let mut rest = Vec::new();
        let mut paint = Vec::new();
        for row in 0..ROWS {
            let t = row as f32 / (ROWS - 1) as f32;
            let radius = 0.15 + 0.13 * t;
            for col in 0..COLS {
                let angle = col as f32 / COLS as f32 * std::f32::consts::TAU;
                rest.push(Vec3::new(radius * angle.cos(), 1.0 - LENGTH * t, radius * angle.sin()));
                paint.push(row >= 2);
            }
        }
        let mut indices = Vec::new();
        for row in 0..ROWS - 1 {
            for col in 0..COLS {
                let (a, b) = ((row * COLS + col) as u32, (row * COLS + (col + 1) % COLS) as u32);
                let (c, d) = (a + COLS as u32, b + COLS as u32);
                indices.extend([a, c, b, b, c, d]);
            }
        }
        (rest, indices, paint)
    }

    /// Lengths of the mesh edges against their rest lengths: shortest and longest ratio.
    fn strain(rest: &[Vec3], now: &[Vec3]) -> (f32, f32) {
        let mut range = (f32::MAX, f32::MIN);
        for row in 0..ROWS {
            for col in 0..COLS {
                let a = row * COLS + col;
                let mut pairs = vec![row * COLS + (col + 1) % COLS];
                if row + 1 < ROWS { pairs.push(a + COLS); }
                for b in pairs {
                    let ratio = now[a].distance(now[b]) / rest[a].distance(rest[b]);
                    range = (range.0.min(ratio), range.1.max(ratio));
                }
            }
        }
        range
    }

    /// The sharpest bend along a column of the cloth, degrees: a crease reads as a large one.
    fn crease(now: &[Vec3]) -> (f32, f32) {
        let (mut worst, mut sum, mut count) = (0f32, 0f32, 0f32);
        for row in 1..ROWS - 1 {
            for col in 0..COLS {
                let (a, b, c) = (now[(row - 1) * COLS + col], now[row * COLS + col], now[(row + 1) * COLS + col]);
                let angle = (b - a).angle_between(c - b).to_degrees();
                if angle.is_finite() { worst = worst.max(angle); sum += angle; count += 1.; }
            }
        }
        (worst, sum / count.max(1.))
    }

    struct Run { mesh: Mesh, fabric: Fabric, rest: Vec<Vec3>, simulation: Simulation, now: u64, last: Vec<Vec3>, bodies: Vec<LegContact>, leg: f32 }
    /// A thigh from the hip, swung forward by `angle`.
    fn thigh(angle: f32) -> LegContact {
        let hip = Vec3::new(0.09, 0.93, 0.);
        LegContact { start: hip, end: hip + Quat::from_rotation_x(-angle) * Vec3::new(0., -0.43, 0.), start_radius: 0.089, end_radius: 0.056 }
    }
    impl Run {
        fn new() -> Self {
            let (rest, indices, paint) = skirt();
            // The settings of the dress skirt the package carries.
            let fabric = Fabric { bending: 1., spacing: 0.045, wind: [0.2, 0.], settle: 0.1, ..Fabric::default() };
            let bodies = vec![thigh(0.)];
            let mesh = Mesh::bind(&rest, &indices, Some(&paint), None, 1., &fabric, &bodies).unwrap();
            Self { mesh, fabric, last: rest.clone(), rest, simulation: Simulation::default(), now: 0, bodies, leg: 0. }
        }
        /// One frame at 60 a second: the carrier is turned and moved, a vertex may be held.
        fn frame(&mut self, turn: Quat, shift: Vec3, held: Option<(usize, Vec3)>) -> (Vec<Vec3>, Vec<Vec3>) {
            self.frame_at(self.now + 16, turn, shift, held)
        }
        fn frame_at(&mut self, now: u64, turn: Quat, shift: Vec3, held: Option<(usize, Vec3)>) -> (Vec<Vec3>, Vec<Vec3>) {
            self.now = now;
            self.simulation.begin(self.now);
            let skinned: Vec<Vec3> = self.rest.iter().map(|&p| turn * (p - Vec3::Y) + Vec3::Y + shift).collect();
            let controls: Vec<(usize, Vec3)> = held.map(|(v, lift)| (v, skinned[v] + lift)).into_iter().collect();
            // The leg goes with the body it belongs to.
            let leg = thigh(self.leg);
            let carried = |p: Vec3| turn * (p - Vec3::Y) + Vec3::Y + shift;
            self.bodies = vec![LegContact { start: carried(leg.start), end: carried(leg.end), ..leg }];
            let out = self.simulation.pose(1, &self.mesh, &self.fabric, &skinned, &controls, &self.bodies, 1.);
            self.last = out.clone();
            (skinned, out)
        }
    }
    fn ease(t: f32) -> f32 { let t = t.clamp(0., 1.); t * t * (3. - 2. * t) }
    fn hem(points: &[Vec3]) -> Vec3 { points[(ROWS - 1) * COLS..].iter().copied().sum::<Vec3>() / COLS as f32 }
    fn apart(a: &[Vec3], b: &[Vec3]) -> f32 { a.iter().zip(b).map(|(p, q)| p.distance(*q)).fold(0., f32::max) }

    #[test]
    fn balancing_on_one_leg_does_not_restart_waistband_swing() {
        let mut run = Run::new();
        run.mesh.swing = Some(SwingResponse { period: 0.805, decay: 2.8, smoothing: 0.13, coupling: 1.85 });
        for frame in 0..20 {
            run.frame(Quat::IDENTITY, Vec3::X * (frame as f32 * 0.002), None);
        }
        let mut offset = run.simulation.cloths[&1].swing.offset;
        assert!(offset.length() > 0.001);
        run.leg = 1.1;
        for frame in 20..100 {
            let shift = Vec3::X * (frame.min(40) as f32 * 0.002);
            run.frame(Quat::IDENTITY, shift, None);
            let next = run.simulation.cloths[&1].swing.offset;
            assert!(next.dot(offset) >= 0. && next.length() <= offset.length() + 1e-7);
            offset = next;
        }
        assert!(offset.length() < 0.0001);
    }

    #[test]
    fn fixed_ticks_follow_the_carrier_at_all_frame_rates() {
        let mut reference = Vec::new();
        for fps in [60, 30, 120] {
            let mut run = Run::new();
            let mut ticks = 0;
            let mut difference = 0f32;
            for frame in 0..=fps * 2 {
                let ms = frame * 1000 / fps;
                let shift = Vec3::X * (ms as f32 * 0.001).min(0.3);
                let (_, out) = run.frame_at(ms, Quat::IDENTITY, shift, None);
                ticks += run.simulation.steps.count;
                assert!(run.simulation.steps.count <= MAX_STEPS);
                if frame % (fps / 30) == 0 {
                    let tip = hem(&out);
                    if fps == 60 { reference.push(tip); }
                    else { difference = difference.max(tip.distance(reference[(frame * 30 / fps) as usize])); }
                }
            }
            assert_eq!(ticks, 121);
            println!("{fps} FPS: hem path differs from 60 FPS by {:.2} mm", difference * 1000.);
            assert!(difference < 0.002, "{fps} FPS: hem paths differ by {difference} m");
        }
    }

    #[test]
    fn grab_and_teleport_work_between_ticks() {
        let mut run = Run::new();
        let grip = (ROWS - 1) * COLS;
        let lift = Some((grip, Vec3::Y * 0.15));
        run.frame_at(0, Quat::IDENTITY, Vec3::ZERO, None);
        let (rigid, held) = run.frame_at(8, Quat::IDENTITY, Vec3::ZERO, lift);
        assert_eq!(run.simulation.steps.count, 0);
        assert!(held[grip].y > rigid[grip].y + 0.01);
        run.frame_at(17, Quat::IDENTITY, Vec3::ZERO, lift);
        let cloth = &run.simulation.cloths[&1];
        let node = run.mesh.owner[&grip];
        assert_eq!(cloth.points[node], cloth.previous[node]);
        let (rigid, moved) = run.frame_at(17, Quat::IDENTITY, Vec3::X, None);
        assert_eq!(run.simulation.steps.count, 0);
        assert!(apart(&rigid, &moved) < 0.0001);
        run.frame_at(5017, Quat::IDENTITY, Vec3::X, None);
        assert_eq!(run.simulation.steps.count, MAX_STEPS);
        run.frame_at(5017, Quat::IDENTITY, Vec3::X, None);
        assert_eq!(run.simulation.steps.count, 0);
    }

    #[test]
    fn measured() {
        // Rest: three seconds of standing still.
        let mut run = Run::new();
        let (mut sag, mut tremor) = (0f32, 0f32);
        for frame in 0..180 {
            let before = run.last.clone();
            let (skinned, out) = run.frame(Quat::IDENTITY, Vec3::ZERO, None);
            sag = apart(&skinned, &out);
            if frame >= 150 { tremor = tremor.max(apart(&before, &out)); }
        }
        println!("rest      sag {:.1} mm, tremor {:.2} mm/frame, strain {:?}", sag * 1e3, tremor * 1e3, strain(&run.rest, &run.last));

        // A shove: 30 cm to the side in 0.3 s, then still.
        let mut run = Run::new();
        let (mut lag, mut over, mut settled, mut worst, mut speed) = (0f32, 0f32, 0f32, (f32::MAX, f32::MIN), 0f32);
        for frame in 0..180 {
            let t = frame as f32 / 60.;
            let shift = Vec3::X * 0.3 * ease(t / 0.3);
            let before = run.last.clone();
            let (skinned, out) = run.frame(Quat::IDENTITY, shift, None);
            let offset = (hem(&out) - hem(&skinned)).x;
            lag = lag.max(-offset);
            if t > 0.3 { over = over.max(offset); if apart(&skinned, &out) > 0.005 { settled = t - 0.3; } }
            let s = strain(&run.rest, &out); worst = (worst.0.min(s.0), worst.1.max(s.1));
            speed = speed.max(apart(&before, &out) * 60.);
        }
        println!("shove     lag {:.0} mm, overshoot {:.0} mm, settles in {:.2} s, strain {:.2}..{:.2}, top speed {:.1} m/s", lag * 1e3, over * 1e3, settled, worst.0, worst.1, speed);

        // A turn: a quarter about the vertical in half a second, then still.
        let mut run = Run::new();
        let (mut lag, mut settled, mut worst) = (0f32, 0f32, (f32::MAX, f32::MIN));
        for frame in 0..180 {
            let t = frame as f32 / 60.;
            let (skinned, out) = run.frame(Quat::from_rotation_y(std::f32::consts::FRAC_PI_2 * ease(t / 0.5)), Vec3::ZERO, None);
            let error = apart(&skinned[(ROWS - 1) * COLS..], &out[(ROWS - 1) * COLS..]);
            lag = lag.max(error);
            if t > 0.5 && error > 0.005 { settled = t - 0.5; }
            let s = strain(&run.rest, &out); worst = (worst.0.min(s.0), worst.1.max(s.1));
        }
        println!("turn      hem lags {:.0} mm, settles in {:.2} s, strain {:.2}..{:.2}", lag * 1e3, settled, worst.0, worst.1);

        // A lift: the front of the hem is raised 25 cm for 1.5 s, then let go.
        let mut run = Run::new();
        let grip = (ROWS - 1) * COLS;
        assert!(run.mesh.can_grab(grip));
        let (mut worst, mut fold, mut risen, mut settled) = ((f32::MAX, f32::MIN), (0f32, 0f32), 0f32, 0f32);
        for frame in 0..240 {
            let t = frame as f32 / 60.;
            let held = (t < 1.5).then(|| (grip, Vec3::Y * 0.25 * ease(t / 0.5)));
            let (skinned, out) = run.frame(Quat::IDENTITY, Vec3::ZERO, held);
            if frame == 89 {
                let cloth = &run.simulation.cloths[&1];
                let links = run.mesh.links.iter().map(|l| cloth.points[l.a].distance(cloth.points[l.b]) / l.rest);
                let (low, high) = links.fold((f32::MAX, f32::MIN), |(lo, hi), r| (lo.min(r), hi.max(r)));
                println!("lift      solver links {low:.2}..{high:.2}, nodes {}, links {}, folds {}", run.mesh.nodes.len(), run.mesh.links.len(), run.mesh.folds.len());
                worst = strain(&run.rest, &out);
                fold = crease(&out);
                risen = out[grip].y - skinned[grip].y;
            }
            if t > 1.5 && apart(&skinned, &out) > 0.005 { settled = t - 1.5; }
        }
        println!("lift      rises {:.0} mm, strain {:.2}..{:.2}, sharpest bend {:.0} deg, mean bend {:.1} deg, settles in {:.2} s", risen * 1e3, worst.0, worst.1, fold.0, fold.1, settled);

        // A leg: the thigh swings 70 degrees forward under the skirt in 0.6 s, holds, comes back.
        let mut run = Run::new();
        let (mut deepest, mut worst, mut fold, mut raised, mut settled) = (0f32, (f32::MAX, f32::MIN), (0f32, 0f32), 0f32, 0f32);
        for frame in 0..270 {
            let t = frame as f32 / 60.;
            let angle = 70f32.to_radians() * (ease(t / 0.6) - ease((t - 2.) / 0.6));
            run.leg = angle;
            let (skinned, out) = run.frame(Quat::IDENTITY, Vec3::ZERO, None);
            for (v, p) in out.iter().enumerate() {
                // How far inside the thigh a vertex of the loose cloth is, beyond where it was made.
                if v >= 2 * COLS { deepest = deepest.max(-run.bodies[0].clearance(*p) - (-thigh(0.).clearance(run.rest[v])).max(0.)); }
            }
            if frame == 110 {
                worst = strain(&run.rest, &out);
                fold = crease(&out);
                let front = (ROWS - 1) * COLS + COLS / 4;
                raised = out[front].y - skinned[front].y;
            }
            if t > 2.6 && apart(&skinned, &out) > 0.005 { settled = t - 2.6; }
        }
        println!("leg       deepest inside {:.1} mm, hem in front rises {:.0} mm, strain {:.2}..{:.2}, sharpest bend {:.0} deg, mean {:.1} deg, settles in {:.2} s", deepest * 1e3, raised * 1e3, worst.0, worst.1, fold.0, fold.1, settled);
        assert!(raised > 0.10 && deepest < 0.001, "the moving thigh lost the hem");
    }
}

/// Strands of hair on a stand: the same motions for any solver, measured in numbers.
#[cfg(test)]
mod strands {
    use super::*;

    const BONES: usize = 6;
    const STEP: f32 = 0.06;

    /// A head node and two strands under it: one straight down, one slanting out at 45 degrees.
    fn rest() -> (Vec<Mat4>, Vec<Option<usize>>) {
        let mut mats = vec![Mat4::from_translation(Vec3::new(0., 1.5, 0.))];
        let mut parents = vec![None];
        for (side, along) in [(0.1, Vec3::NEG_Y), (-0.1, Vec3::new(-1., -1., 0.).normalize())] {
            for k in 0..BONES {
                parents.push(Some(if k == 0 { 0 } else { mats.len() - 1 }));
                mats.push(Mat4::from_translation(Vec3::new(side, 1.5, 0.) + along * STEP * k as f32));
            }
        }
        (mats, parents)
    }
    fn fabrics() -> [(&'static str, Fabric); 3] {
        // The short and the long strands of the hair the package carries.
        [("short", Fabric { gravity: 3.5, falloff: 1., damping: 0.213, restoration: [0.195, 0.039], attenuation: 0.459,
                             limit: Some([0., 30.]), compression: 0.2, blend: 0.8, wind: [1., 0.], ..Fabric::default() }),
         ("long", Fabric { gravity: 1.26, falloff: 0., damping: 0.1, restoration: [0.164, 0.016], attenuation: 0.8,
                            limit: Some([16.7, 80.]), compression: 0.4, blend: 0.64, wind: [1., 0.75], ..Fabric::default() }),
         // The heavy sleeve of the kimono.
         ("sleeve", Fabric { gravity: 10., falloff: 0., damping: 0.88, restoration: [0.1, 0.006], attenuation: 0.9,
                            limit: Some([16., 80.]), compression: 0.15, blend: 1., wind: [0.2, 0.], ..Fabric::default() })]
    }
    fn ease(t: f32) -> f32 { let t = t.clamp(0., 1.); t * t * (3. - 2. * t) }

    struct Run { chain: Chain, rest: Vec<Mat4>, simulation: Simulation, now: u64 }
    impl Run {
        fn new(fabric: Fabric) -> Self {
            let (rest, parents) = rest();
            let order: Vec<usize> = (0..rest.len()).collect();
            let chain = Chain::bind(&[1, 1 + BONES], &HashMap::new(), &parents, &order, &rest, fabric, Vec::new(), &[]).unwrap();
            Self { chain, rest, simulation: Simulation::default(), now: 0 }
        }
        /// One frame: the head is turned and moved. Answers where the tips would be carried
        /// rigidly and where they are, straight strand first.
        fn frame(&mut self, turn: Quat, shift: Vec3) -> ([Vec3; 2], [Vec3; 2]) {
            self.frame_at(self.now + 16, turn, shift)
        }
        fn frame_at(&mut self, now: u64, turn: Quat, shift: Vec3) -> ([Vec3; 2], [Vec3; 2]) {
            self.now = now;
            self.simulation.begin(self.now);
            let pivot = Vec3::new(0., 1.5, 0.);
            let carry = Mat4::from_translation(pivot + shift) * Mat4::from_quat(turn) * Mat4::from_translation(-pivot);
            let mut world: Vec<Mat4> = self.rest.iter().map(|&m| carry * m).collect();
            let tips = |w: &[Mat4]| [w[BONES].w_axis.truncate(), w[2 * BONES].w_axis.truncate()];
            let rigid = tips(&world);
            let zones = vec![None; world.len()];
            self.simulation.sway(1, &self.chain, &mut world, &[], &zones);
            (rigid, tips(&world))
        }
    }

    #[test]
    fn sewn_panel_connects_neighbouring_columns_in_authored_order() {
        let world: Vec<_> = [0., 0.1, 0.2].into_iter().flat_map(|x|
            [0., -0.05].map(|y| Mat4::from_translation(Vec3::new(x, y, 0.)))).collect();
        let parents = [None, Some(0), None, Some(2), None, Some(4)];
        let fabric = Fabric { connection_mode: Some(3), ..Fabric::default() };
        let chain = Chain::bind(&[0, 4, 2], &HashMap::new(), &parents, &[0, 1, 2, 3, 4, 5], &world, fabric, vec![], &[]).unwrap();
        assert_eq!(chain.bones.len(), world.len());
        let edges: HashSet<_> = chain.seams.iter().map(|(link, _)| (link.a.min(link.b), link.a.max(link.b))).collect();
        assert_eq!(edges, HashSet::from([(0, 1), (2, 3), (4, 5), (1, 4), (1, 5), (2, 5), (3, 5)]));
    }

    #[test]
    fn unweighted_end_transforms_complete_the_open_sleeve() {
        let mut world = Vec::new();
        let mut parents = Vec::new();
        let mut roots = Vec::new();
        let mut tips = HashMap::new();
        for (column, count) in [3, 3, 3, 2].into_iter().enumerate() {
            let root = world.len();
            roots.push(root);
            for row in 0..count {
                let point = Vec3::new(column as f32 * 0.1, -(row as f32) * 0.04, 0.);
                world.push(Mat4::from_translation(point));
                parents.push((row != 0).then(|| root + row - 1));
            }
            tips.insert(root + count - 1, Vec3::new(0.003, -0.08, 0.));
        }
        let order: Vec<_> = (0..world.len()).collect();
        let fabric = Fabric { connection_mode: Some(3), ..Fabric::default() };
        let chain = Chain::bind(&roots, &tips, &parents, &order, &world, fabric, vec![], &[]).unwrap();
        assert_eq!(chain.bones.len(), 15);
        assert_eq!(chain.seams.len() + roots.len() - 1, 31);
        for bone in chain.bones.iter().filter(|b| b.tail.is_some()) {
            assert_eq!(bone.tail, tips.get(&bone.node).copied());
        }
    }

    #[test]
    fn strand_tips_follow_the_same_path_at_all_frame_rates() {
        let mut reference = Vec::new();
        for fps in [60, 30, 120] {
            let mut fabric = fabrics()[1].1.clone();
            fabric.inertia.world = 0.6;
            let mut run = Run::new(fabric);
            let mut difference = 0f32;
            for frame in 0..=fps * 2 {
                let ms = frame * 1000 / fps;
                let t = ms as f32 * 0.001;
                let (_, tips) = run.frame_at(ms, Quat::from_rotation_y(0.7 * t.min(0.6)), Vec3::X * t.min(0.3));
                if frame % (fps / 30) == 0 {
                    if fps == 60 { reference.push(tips); }
                    else {
                        let baseline = reference[(frame * 30 / fps) as usize];
                        difference = difference.max(tips[0].distance(baseline[0])).max(tips[1].distance(baseline[1]));
                    }
                }
            }
            println!("{fps} FPS: strand tip paths differ from 60 FPS by {:.2} mm", difference * 1000.);
            assert!(difference < 0.002, "{fps} FPS: strand paths differ by {difference} m");
        }
    }

    #[test]
    fn measured() {
        for (name, fabric) in fabrics() {
            // Rest: three seconds of standing still. How far the tips droop from where they were made.
            let mut run = Run::new(fabric.clone());
            let (mut droop, mut tremor, mut last) = ([0f32; 2], 0f32, [Vec3::ZERO; 2]);
            for frame in 0..180 {
                let (rigid, now) = run.frame(Quat::IDENTITY, Vec3::ZERO);
                droop = [rigid[0].distance(now[0]), rigid[1].distance(now[1])];
                if frame >= 150 { tremor = tremor.max(now[1].distance(last[1])); }
                last = now;
            }
            println!("{name:6} rest   droop straight {:.1} mm, slanted {:.1} mm, tremor {:.2} mm/frame", droop[0] * 1e3, droop[1] * 1e3, tremor * 1e3);

            // A shove: 30 cm to the side in 0.3 s, then still.
            let mut run = Run::new(fabric.clone());
            let (mut lag, mut over, mut settled, mut swings, mut side) = (0f32, 0f32, 0f32, 0, 0f32);
            for frame in 0..240 {
                let t = frame as f32 / 60.;
                let (rigid, now) = run.frame(Quat::IDENTITY, Vec3::X * 0.3 * ease(t / 0.3));
                let offset = (now[0] - rigid[0]).x;
                lag = lag.max(-offset);
                if t > 0.3 {
                    over = over.max(offset);
                    if offset.abs() > 0.005 { settled = t - 0.3; }
                    if offset.abs() > 0.003 && offset.signum() != side { swings += 1; side = offset.signum(); }
                }
            }
            println!("{name:6} shove  lag {:.0} mm, overshoot {:.0} mm, swings {swings}, settles in {:.2} s", lag * 1e3, over * 1e3, settled);

            // A turn of the head: 60 degrees about the vertical in 0.3 s, then still.
            let mut run = Run::new(fabric.clone());
            let (mut lag, mut settled) = (0f32, 0f32);
            for frame in 0..240 {
                let t = frame as f32 / 60.;
                let (rigid, now) = run.frame(Quat::from_rotation_y(60f32.to_radians() * ease(t / 0.3)), Vec3::ZERO);
                let error = rigid[1].distance(now[1]);
                lag = lag.max(error);
                if t > 0.3 && error > 0.005 { settled = t - 0.3; }
            }
            println!("{name:6} turn   slanted tip lags {:.0} mm, settles in {:.2} s", lag * 1e3, settled);

            // A nod: the head tips 60 degrees forward in 0.5 s and stays. Hair should hang, not stick out.
            let mut run = Run::new(fabric.clone());
            let (mut hang, mut length) = ([0f32; 2], 0f32);
            for frame in 0..240 {
                let t = frame as f32 / 60.;
                let (rigid, now) = run.frame(Quat::from_rotation_x(60f32.to_radians() * ease(t / 0.5)), Vec3::ZERO);
                hang = [rigid[0].distance(now[0]), rigid[1].distance(now[1])];
                length = now[0].distance(Mat4::from_quat(Quat::from_rotation_x(60f32.to_radians())).transform_point3(Vec3::new(0.1, 0., 0.)) + Vec3::new(0., 1.5, 0.));
            }
            println!("{name:6} nod    tips leave the carried pose by {:.0} mm and {:.0} mm; straight strand spans {:.0} mm of its {:.0}", hang[0] * 1e3, hang[1] * 1e3, length * 1e3, STEP * (BONES - 1) as f32 * 1e3);
        }
    }

    #[test]
    fn carrier_recovers_from_180_degree_inversion_and_pose_settles_after_spin() {
        let (rest, indices, paint) = super::stand::skirt();
        let fabric = Fabric::default();
        let mesh = Mesh::bind(&rest, &indices, Some(&paint), None, 1., &fabric, &[]).unwrap();
        let flipped_180: Vec<Vec3> = rest.iter().map(|&p| Quat::from_rotation_y(std::f32::consts::PI) * p).collect();
        let animated: Vec<Vec3> = mesh.nodes.iter().map(|n| flipped_180[n.vertex]).collect();
        // Starting from IDENTITY when the waistband is rotated 180° must recover the 180° turn,
        // not stay stuck at IDENTITY.
        let found = carrier(&mesh, &animated, Quat::IDENTITY);
        assert!(found.angle_between(Quat::from_rotation_y(std::f32::consts::PI)) < 0.02, "got {found:?}");
        // And returning to unrotated rest from 180° must recover IDENTITY cleanly.
        let back_anim: Vec<Vec3> = mesh.nodes.iter().map(|n| rest[n.vertex]).collect();
        let back = carrier(&mesh, &back_anim, Quat::from_rotation_y(std::f32::consts::PI));
        assert!(back.angle_between(Quat::IDENTITY) < 0.02, "got {back:?}");

        let mut sim = Simulation::default();
        let mut ms = 0u64;
        // Spin 180 degrees during a dance, then snap straight back to rest.
        for frame in 0..30 {
            ms += 16;
            sim.begin(ms);
            let q = Quat::from_rotation_y(std::f32::consts::PI * (frame as f32 / 29.));
            let spun: Vec<Vec3> = rest.iter().map(|&p| q * p).collect();
            let out = sim.pose(0, &mesh, &fabric, &spun, &[], &[], 1.);
            assert!(out.iter().all(|p| p.is_finite()));
        }
        // Snap back to rest and settle.
        let mut prev = rest.clone();
        let mut tremor = 0f32;
        for frame in 0..90 {
            ms += 16;
            sim.begin(ms);
            let out = sim.pose(0, &mesh, &fabric, &rest, &[], &[], 1.);
            assert!(out.iter().all(|p| p.is_finite()));
            if frame >= 60 {
                for (a, b) in out.iter().zip(&prev) {
                    tremor = tremor.max(a.distance(*b));
                }
            }
            prev = out;
        }
        assert!(tremor < 0.002, "cloth still jittering after spin snap: tremor={tremor}");
    }

    #[test]
    fn hair_strand_does_not_clip_or_jitter_against_head_collider_after_spin() {
        let mut fabric = fabrics()[1].1.clone();
        fabric.limit = Some([0., 15.]);
        fabric.radius = [0.015, 0.015];
        fabric.friction = 0.05;
        let head = LegContact {
            start: Vec3::new(0., 1.42, 0.),
            end: Vec3::new(0., 1.50, 0.),
            start_radius: 0.095,
            end_radius: 0.095,
        };
        let rest_world = |rot: Quat| {
            let pivot = Vec3::new(0., 1.5, 0.);
            let mut w = Vec::new();
            for side in [-1f32, 1f32] {
                for b in 0..BONES {
                    let local = Vec3::new(side * 0.11, -(b as f32) * STEP, 0.02);
                    w.push(Mat4::from_translation(pivot + rot * local) * Mat4::from_quat(rot));
                }
            }
            w
        };
        let w0 = rest_world(Quat::IDENTITY);
        let parents: Vec<Option<usize>> = (0..2 * BONES).map(|i| (i % BONES != 0).then(|| i - 1)).collect();
        let order: Vec<usize> = (0..2 * BONES).collect();
        let chain = Chain::bind(&[0, BONES], &HashMap::new(), &parents, &order, &w0, fabric, vec![0], &[head]).unwrap();
        let mut sim = Simulation::default();
        let zones = vec![None; 2 * BONES];
        let mut ms = 0u64;
        // Spin head 180 degrees, then snap back to rest.
        for frame in 0..30 {
            ms += 16;
            sim.begin(ms);
            let mut w = rest_world(Quat::from_rotation_y(std::f32::consts::PI * (frame as f32 / 29.)));
            sim.sway(0, &chain, &mut w, &[head], &zones);
            assert!(w.iter().all(|m| m.is_finite()));
        }
        let mut last = Vec::new();
        let mut tremor = 0f32;
        for frame in 0..120 {
            ms += 16;
            sim.begin(ms);
            let mut w = rest_world(Quat::IDENTITY);
            sim.sway(0, &chain, &mut w, &[head], &zones);
            let pts: Vec<Vec3> = w.iter().map(|m| m.w_axis.truncate()).collect();
            assert!(pts.iter().all(|p| p.is_finite()));
            if frame >= 90 {
                for (a, b) in pts.iter().zip(&last) {
                    tremor = tremor.max(a.distance(*b));
                }
                for (i, bone) in chain.bones.iter().enumerate() {
                    if bone.parent.is_some() && bone.tail.is_none() {
                        let c = clearance(&head, pts[bone.node]);
                        assert!(c > -0.002, "hair bone {i} clipped inside head collider: clearance={c}");
                    }
                }
            }
            last = pts;
        }
        assert!(tremor < 0.002, "hair jittering after spin: tremor={tremor}");
    }

    #[test]
    fn skirt_survives_full_720_dance_spin_without_twisting_or_freezing() {
        let (rest, indices, paint) = super::stand::skirt();
        let fabric = Fabric {
            inertia: Inertia { world: 1., local: 1., movement: Some(5.), local_movement: Some(3.), depth: 0.7, particle: Some(4.) },
            ..Fabric::default()
        };
        let mesh = Mesh::bind(&rest, &indices, Some(&paint), None, 1., &fabric, &[]).unwrap();
        let mut sim = Simulation::default();
        let mut ms = 0u64;
        // Spin 720 degrees with dance tilt and leg colliders, then stop and verify hem stays unknotted.
        for frame in 0..180 {
            ms += 16;
            sim.begin(ms);
            let t = frame as f32 / 60.;
            let yaw = if frame < 120 { std::f32::consts::TAU * 2. * (frame as f32 / 120.) } else { std::f32::consts::TAU * 2. };
            let tilt = if frame < 120 { 0.25 * (t * 6.).sin() } else { 0. };
            let q = Quat::from_rotation_y(yaw) * Quat::from_rotation_x(tilt);
            let spun: Vec<Vec3> = rest.iter().map(|&p| q * p).collect();
            let out = sim.pose(0, &mesh, &fabric, &spun, &[], &[], 1.);
            assert!(out.iter().all(|p| p.is_finite()));
            // Check hem never collapses inward or winds past 90° behind the spun waist.
            let hem_err: f32 = out.iter().zip(&spun).map(|(a, b)| a.distance(*b)).fold(0., f32::max);
            assert!(hem_err < 0.28, "skirt twisted at frame {frame}: max_err={hem_err}");
        }
        // After stopping for 1 second, hem settles cleanly back near rest without staying twisted.
        let out = sim.pose(0, &mesh, &fabric, &rest, &[], &[], 1.);
        let final_err: f32 = out.iter().zip(&rest).map(|(a, b)| a.distance(*b)).fold(0., f32::max);
        assert!(final_err < 0.04, "skirt remained twisted after spin: final_err={final_err}");
    }

    #[test]
    fn skirt_drapes_over_rising_knee_without_flying_stiffening_or_inverting() {
        let (rest, indices, paint) = super::stand::skirt();
        let fabric = Fabric {
            bending: 1.0,
            limit: Some([12., 60.]),
            restoration: [0.7, 0.14],
            attenuation: 0.7,
            ..Fabric::default()
        };
        let thigh_at = |lift: f32| {
            // Left thigh capsule swinging forward (+Z) and upward (+Y) into the front of the skirt.
            let hip = Vec3::new(0.08, 0.96, 0.0);
            let angle = lift * 1.35; // up to ~77 degrees forward/upward kick
            let knee = hip + Vec3::new(0., -0.34 * angle.cos(), 0.34 * angle.sin());
            LegContact { start: hip, end: knee, start_radius: 0.075, end_radius: 0.06 }
        };
        let bind_bodies = [thigh_at(0.)];
        let mesh = Mesh::bind(&rest, &indices, Some(&paint), None, 1., &fabric, &bind_bodies).unwrap();
        let mut sim = Simulation::default();
        let mut ms = 0u64;
        // Front-left hem vertices that sit directly in front of the rising left knee.
        let front_hem: Vec<usize> = rest.iter().enumerate()
            .filter(|&(i, p)| paint[i] && p.y < 0.72 && p.z > 0.18 && p.x > 0.0)
            .map(|(i, _)| i)
            .collect();
        assert!(!front_hem.is_empty());

        // Phase 1: Lift leg rapidly over 25 frames, hold at peak for 35 frames, then lower back down.
        let mut max_y = f32::NEG_INFINITY;
        let mut max_y_info = (0usize, 0usize, Vec3::ZERO);
        for frame in 0..160 {
            ms += 16;
            sim.begin(ms);
            let lift = if frame < 25 {
                frame as f32 / 25.
            } else if frame < 60 {
                1.
            } else if frame < 85 {
                1. - (frame - 60) as f32 / 25.
            } else {
                0.
            };
            let body = [thigh_at(lift)];
            let out = sim.pose(0, &mesh, &fabric, &rest, &[], &body, 1.);
            assert!(out.iter().all(|p| p.is_finite()));
            for &v in &front_hem {
                if out[v].y > max_y {
                    max_y = out[v].y;
                    max_y_info = (frame, v, out[v]);
                }
                if lift > 0.5 {
                    // Front hem must drape on the FRONT (+Z) of the rising knee, never pop behind it (-Z).
                    assert!(
                        out[v].z > 0.05,
                        "front hem inverted behind knee at frame {frame} (lift={lift:.2}): pos={:?}",
                        out[v]
                    );
                }
            }
        }
        // Skirt must not fly way above the waist (waist is at y = 1.0).
        assert!(max_y < 1.06, "skirt flew upward off the knee: max_y={max_y} info={max_y_info:?}");
        // After the leg lowers back down, the skirt must settle smoothly back near rest (not stiff/inverted).
        let final_out = sim.pose(0, &mesh, &fabric, &rest, &[], &bind_bodies, 1.);
        let final_err: f32 = final_out.iter().zip(&rest).map(|(a, b)| a.distance(*b)).fold(0., f32::max);
        assert!(final_err < 0.035, "skirt stayed stiff or inverted after knee lowered: final_err={final_err}");
    }

    #[test]
    fn coarse_narrow_skirt_handles_fast_kick_side_lift_and_spin_without_spikes() {
        // Coarse Miyabi-like narrow pleated skirt: 50-60 mm vertical/circumferential edges,
        // 16 columns x 8 rings from waist y=1.02 (r=0.14) to hem y=0.60 (r=0.18).
        let cols = 16usize;
        let rings = 8usize;
        let mut rest = Vec::with_capacity(cols * rings);
        let mut paint = Vec::with_capacity(cols * rings);
        for r in 0..rings {
            let t = r as f32 / (rings - 1) as f32;
            let y = 1.02 - 0.42 * t;
            let rad = 0.145 + 0.040 * t;
            for c in 0..cols {
                let ang = std::f32::consts::TAU * c as f32 / cols as f32;
                rest.push(Vec3::new(rad * ang.cos(), y, rad * ang.sin()));
                paint.push(r > 0);
            }
        }
        let mut indices = Vec::new();
        let mut edges = Vec::new();
        for r in 0..rings - 1 {
            for c in 0..cols {
                let cn = (c + 1) % cols;
                let a = (r * cols + c) as u32;
                let b = (r * cols + cn) as u32;
                let d = ((r + 1) * cols + c) as u32;
                let e = ((r + 1) * cols + cn) as u32;
                indices.extend_from_slice(&[a, d, b, b, d, e]);
                edges.push((a as usize, b as usize));
                edges.push((a as usize, d as usize));
                edges.push((b as usize, d as usize));
            }
        }
        let rest_lens: Vec<f32> = edges.iter().map(|&(a, b)| rest[a].distance(rest[b])).collect();
        let fabric = Fabric {
            gravity: 1.3,
            damping: 0.12,
            radius: [0.008, 0.018],
            restoration: [0.58, 0.14],
            attenuation: 0.7,
            limit: Some([25.0, 75.0]),
            bending: 0.9,
            compression: 0.3,
            distance: [1.0, 0.5],
            friction: 0.12,
            reduction: Some(0.045),
            ..Fabric::default()
        };
        let make_legs = |fwd_rad: f32, side_rad: f32, knee_rad: f32| {
            // Anatomically realistic hip height (~12 cm below fixed waist ring y=1.02,
            // matching real humanoid proportions like Miyabi/Mita/Ani).
            let l_hip = Vec3::new(0.085, 0.90, 0.0);
            let r_hip = Vec3::new(-0.085, 0.90, 0.0);
            let thigh_len = 0.38;
            let shin_len = 0.40;
            let q_hip = Quat::from_rotation_z(side_rad) * Quat::from_rotation_x(-fwd_rad);
            let l_knee = l_hip + q_hip * Vec3::new(0.0, -thigh_len, 0.0);
            let q_knee = q_hip * Quat::from_rotation_x(knee_rad);
            let l_ankle = l_knee + q_knee * Vec3::new(0.0, -shin_len, 0.0);
            let r_knee = r_hip + Vec3::new(0.0, -thigh_len, 0.0);
            let r_ankle = r_knee + Vec3::new(0.0, -shin_len, 0.0);
            vec![
                LegContact { start: l_hip + q_hip * Vec3::new(0.0, -0.04, 0.0), end: l_knee, start_radius: 0.074, end_radius: 0.058 },
                LegContact { start: r_hip + Vec3::new(0.0, -0.04, 0.0), end: r_knee, start_radius: 0.074, end_radius: 0.058 },
                LegContact { start: l_knee, end: l_ankle, start_radius: 0.060, end_radius: 0.044 },
                LegContact { start: r_knee, end: r_ankle, start_radius: 0.060, end_radius: 0.044 },
            ]
        };
        let rest_bodies = make_legs(0.0, 0.0, 0.0);
        let mesh = Mesh::bind(&rest, &indices, Some(&paint), None, 1.0, &fabric, &rest_bodies).unwrap();
        let rest_v_pen: Vec<f32> = (0..rest.len())
            .map(|v| rest_bodies.iter().map(|b| (-clearance(b, rest[v])).max(0.0)).fold(0.0f32, f32::max))
            .collect();
        let rest_m_pen: Vec<f32> = edges
            .iter()
            .map(|&(a, b)| {
                let m = (rest[a] + rest[b]) * 0.5;
                rest_bodies.iter().map(|c| (-clearance(c, m)).max(0.0)).fold(0.0f32, f32::max)
            })
            .collect();

        // 1. Idle rest check: 0 inflation
        let mut sim = Simulation::default();
        let mut ms = 0u64;
        let mut out = rest.clone();
        for _ in 0..60 {
            ms += 16;
            sim.begin(ms);
            out = sim.pose(0, &mesh, &fabric, &rest, &[], &rest_bodies, 1.0);
        }
        let idle_err = out.iter().zip(&rest).map(|(a, b)| a.distance(*b)).fold(0.0f32, f32::max);
        assert!(idle_err < 0.003, "rest-pose inflation detected: idle_err={:.2}mm", idle_err * 1000.0);
        for (v, &point) in out.iter().enumerate().filter(|(v, _)| paint[*v]) {
            let pen = rest_bodies.iter().map(|b| -clearance(b, point)).fold(0.0f32, f32::max);
            assert!(pen - rest_v_pen[v] <= 0.0015, "idle vertex {v} penetrated a leg");
        }

        // 2. Fast 105-deg forward kick + 90-deg knee bend (12f ramp, 45f hold, 30f lower, 60f settle)
        let mut prev = out.clone();
        let mut max_stretch = 0.0f32;
        let mut worst_stretch_info = (0usize, 0usize, 0usize, Vec3::ZERO, Vec3::ZERO, 0.0f32, 0.0f32);
        let mut max_long_stretch = 0.0f32;
        let mut max_jump = 0.0f32;
        let mut jump_at = (0, 0);
        let mut max_hold_jump = 0.0f32;
        let mut max_v_pen = 0.0f32;
        let mut max_m_pen = 0.0f32;
        for f in 0..147 {
            ms += 16;
            sim.begin(ms);
            let k = if f < 12 {
                (f + 1) as f32 / 12.0
            } else if f < 57 {
                1.0
            } else if f < 87 {
                1.0 - (f - 56) as f32 / 30.0
            } else {
                0.0
            };
            let bodies = make_legs(k * 105.0_f32.to_radians(), 0.0, k * 90.0_f32.to_radians());
            out = sim.pose(0, &mesh, &fabric, &rest, &[], &bodies, 1.0);
            assert!(out.iter().all(|p| p.is_finite()), "NaN/inf at forward kick frame {f}");
            let (v, jump) = out.iter().zip(&prev).map(|(a,b)| a.distance(*b)).enumerate()
                .max_by(|a,b| a.1.total_cmp(&b.1)).unwrap();
            if jump > max_jump {
                max_jump = jump;
                jump_at = (f, v);
            }
            if (20..57).contains(&f) {
                max_hold_jump = max_hold_jump.max(jump);
            }
            for (ei, &(a, b)) in edges.iter().enumerate() {
                let rl = rest_lens[ei];
                if rl >= 0.005 {
                    let s = out[a].distance(out[b]) / rl;
                    if s > max_stretch {
                        max_stretch = s;
                        worst_stretch_info = (f, a, b, out[a], out[b], rl, out[a].distance(out[b]));
                    }
                    if rl >= 0.030 {
                        max_long_stretch = max_long_stretch.max(s);
                    }
                }
                let mid = (out[a] + out[b]) * 0.5;
                let mp = bodies.iter().map(|c| (-clearance(c, mid)).max(0.0)).fold(0.0f32, f32::max) - rest_m_pen[ei];
                max_m_pen = max_m_pen.max(mp);
            }
            for v in 0..rest.len() {
                if !paint[v] { continue; }
                let vp = bodies.iter().map(|c| (-clearance(c, out[v])).max(0.0)).fold(0.0f32, f32::max) - rest_v_pen[v];
                max_v_pen = max_v_pen.max(vp);
            }
            prev = out.clone();
        }
        let kick_settle = out.iter().zip(&rest).map(|(a, b)| a.distance(*b)).fold(0.0f32, f32::max);
        assert!(max_stretch <= 2.5, "kick stretch spike: {max_stretch:.2}x info={worst_stretch_info:?} m_pen={:.2}mm v_pen={:.2}mm jump={:.1}mm", max_m_pen * 1000.0, max_v_pen * 1000.0, max_jump * 1000.0);
        assert!(max_long_stretch <= 1.25, "kick long-edge stretch spike: {max_long_stretch:.2}x info={worst_stretch_info:?} m_pen={:.2}mm v_pen={:.2}mm jump={:.1}mm", max_m_pen * 1000.0, max_v_pen * 1000.0, max_jump * 1000.0);
        assert!(max_jump <= 0.065, "kick frame {} vertex {} jumped {:.1}mm", jump_at.0, jump_at.1, max_jump * 1000.0);
        assert!(max_hold_jump <= 0.015, "kick stationary hold oscillated: {:.1}mm/f", max_hold_jump * 1000.0);
        assert!(max_v_pen <= 0.0015, "kick vertex penetration: {:.2}mm", max_v_pen * 1000.0);
        assert!(max_m_pen <= 0.0040, "kick midpoint penetration: {:.2}mm", max_m_pen * 1000.0);
        assert!(kick_settle < 0.020, "kick did not settle cleanly: {:.1}mm", kick_settle * 1000.0);

        // 3. 70-deg sideways lift + hold + return (30f ramp, 30f hold, 30f lower, 60f settle)
        let outer_hem: Vec<usize> = (0..rest.len())
            .filter(|&v| paint[v] && rest[v].y < 0.65 && rest[v].x > 0.115)
            .collect();
        assert!(!outer_hem.is_empty());
        let rest_outer_y = outer_hem.iter().map(|&v| rest[v].y).sum::<f32>() / outer_hem.len() as f32;
        let mut hold_jump = 0.0f32;
        let mut held_outer_y = f32::INFINITY;
        let mut min_outer_x_lower = f32::INFINITY;
        for f in 0..150 {
            ms += 16;
            sim.begin(ms);
            let k = if f < 30 {
                (f + 1) as f32 / 30.0
            } else if f < 60 {
                1.0
            } else if f < 90 {
                1.0 - (f - 59) as f32 / 30.0
            } else {
                0.0
            };
            let bodies = make_legs(0.0, k * 70.0_f32.to_radians(), 0.0);
            out = sim.pose(0, &mesh, &fabric, &rest, &[], &bodies, 1.0);
            assert!(out.iter().all(|p| p.is_finite()));
            let jump = out.iter().zip(&prev).map(|(a, b)| a.distance(*b)).fold(0.0f32, f32::max);
            assert!(jump <= 0.035, "side lift frame {f} jumped {:.1}mm", jump * 1000.0);
            for (ei, &(a, b)) in edges.iter().enumerate() {
                let len = rest_lens[ei];
                if len >= 0.005 {
                    let limit = if len >= 0.030 { 1.25 } else { 2.5 };
                    assert!(out[a].distance(out[b]) <= len * limit, "side frame {f}: edge {a}-{b} stretched");
                }
                let mid = (out[a] + out[b]) * 0.5;
                let pen = bodies.iter().map(|c| -clearance(c, mid)).fold(0.0f32, f32::max);
                assert!(pen - rest_m_pen[ei] <= 0.004, "side frame {f}: edge {a}-{b} penetrated a leg");
            }
            for (v, &point) in out.iter().enumerate().filter(|(v, _)| paint[*v]) {
                let pen = bodies.iter().map(|c| -clearance(c, point)).fold(0.0f32, f32::max);
                assert!(pen - rest_v_pen[v] <= 0.0015, "side frame {f}: vertex {v} penetrated a leg");
            }
            if (35..60).contains(&f) {
                hold_jump = hold_jump.max(jump);
                let mean_y = outer_hem.iter().map(|&v| out[v].y).sum::<f32>() / outer_hem.len() as f32;
                held_outer_y = held_outer_y.min(mean_y);
            }
            if f >= 60 {
                for &v in &outer_hem {
                    min_outer_x_lower = min_outer_x_lower.min(out[v].x);
                }
            }
            prev = out.clone();
        }
        let side_settle = out.iter().zip(&rest).map(|(a, b)| a.distance(*b)).fold(0.0f32, f32::max);
        assert!(hold_jump <= 0.015, "stationary 70-deg side hold oscillated: {:.1}mm/f", hold_jump * 1000.0);
        assert!(held_outer_y - rest_outer_y > 0.10, "outer hem slipped under raised leg: rise={:.1}mm", (held_outer_y - rest_outer_y) * 1000.0);
        assert!(min_outer_x_lower > 0.0, "outer hem shoveled inward across x=0: min_x={:.1}mm", min_outer_x_lower * 1000.0);
        assert!(side_settle < 0.020, "side lift did not settle cleanly: {:.1}mm", side_settle * 1000.0);

        for frame in 1..=120 {
            ms += 16;
            sim.begin(ms);
            let angle = std::f32::consts::TAU * frame.min(60) as f32 / 60.0;
            let turn = Quat::from_rotation_y(angle);
            let spun = rest.iter().map(|&p| turn * p).collect::<Vec<_>>();
            let bodies = rest_bodies.iter().map(|b| LegContact {
                start: turn * b.start,
                end: turn * b.end,
                ..*b
            }).collect::<Vec<_>>();
            out = sim.pose(0, &mesh, &fabric, &spun, &[], &bodies, 1.0);
            assert!(out.iter().all(|p| p.is_finite()), "non-finite spin frame {frame}");
        }
        assert!(out.iter().zip(&rest).all(|(p, r)| p.distance(*r) < 0.020), "skirt remained twisted after spin");
    }

    #[test]
    fn disconnected_belt_strap_cannot_steal_main_skirt_waist_pins() {
        // Place a tiny disconnected belt-strap quad BEFORE main skirt vertices in vertex order,
        // overlapping the left-hip waist zone (-60..+60 deg) within `spacing`.
        let mut rest = Vec::new();
        let mut paint = Vec::new();
        let mut indices = Vec::new();
        // Component 0 (indices 0..4): small belt strap right next to left hip waist (x = +0.15, y = 1.00)
        rest.extend_from_slice(&[
            Vec3::new(0.148, 1.00, -0.02),
            Vec3::new(0.148, 1.00, 0.02),
            Vec3::new(0.152, 0.96, -0.02),
            Vec3::new(0.152, 0.96, 0.02),
        ]);
        paint.extend_from_slice(&[false, false, true, true]);
        indices.extend_from_slice(&[0, 2, 1, 1, 2, 3]);

        // Component 1: main tubular skirt (12 cols x 4 rings)
        let base = rest.len() as u32;
        let cols = 12usize;
        let rings = 4usize;
        for r in 0..rings {
            let y = 1.00 - 0.10 * r as f32;
            let rad = 0.15 + 0.01 * r as f32;
            for c in 0..cols {
                let ang = std::f32::consts::TAU * c as f32 / cols as f32;
                rest.push(Vec3::new(rad * ang.cos(), y, rad * ang.sin()));
                paint.push(r > 0);
            }
        }
        for r in 0..rings - 1 {
            for c in 0..cols {
                let cn = (c + 1) % cols;
                let a = base + (r * cols + c) as u32;
                let b = base + (r * cols + cn) as u32;
                let d = base + ((r + 1) * cols + c) as u32;
                let e = base + ((r + 1) * cols + cn) as u32;
                indices.extend_from_slice(&[a, d, b, b, d, e]);
            }
        }
        let mesh = Mesh::bind(&rest, &indices, Some(&paint), None, 1.0, &Fabric::default(), &[]).unwrap();
        let main_left_hip_pins = mesh
            .nodes
            .iter()
            .filter(|n| n.pinned && n.vertex >= base as usize && rest[n.vertex].x > 0.12 && rest[n.vertex].z.abs() < 0.05)
            .count();
        assert!(
            main_left_hip_pins >= 1,
            "belt strap stole main skirt's left-hip waist pin! main_left_hip_pins={main_left_hip_pins}"
        );
    }

    #[test]
    fn dual_thigh_pinch_cancels_opposing_pushes_without_velocity_blowup() {
        // Build a smooth narrow skirt panel whose front/back midline hangs closely between two
        // thigh capsules (`|z| ~ 18..34 mm` at `x = 0`), then rapidly close both thighs from
        // `±105 mm` (`> r = 72 mm`, clear at rest) to `±30 mm` (`36 mm < 72 mm`, deep dual-capsule
        // overlap) so opposing capsule surfaces pinch the cloth simultaneously.
        let (mut rest, indices, paint) = super::stand::skirt();
        for p in &mut rest {
            let t_x = (p.x.abs() / 0.14).clamp(0.0, 1.0);
            let smooth = t_x * t_x * (3.0 - 2.0 * t_x);
            p.z *= 0.12 + 0.88 * smooth;
        }
        let fabric = Fabric {
            bending: 0.9,
            friction: 0.25,
            ..Fabric::default()
        };
        let thighs_at = |close: f32| {
            let x = 0.105 * (1.0 - 0.71 * close); // 105 mm -> 30.45 mm (deep overlap with r = 72 mm)
            [
                LegContact {
                    start: Vec3::new(x, 0.94, 0.0),
                    end: Vec3::new(x * 0.85, 0.56, 0.01),
                    start_radius: 0.072,
                    end_radius: 0.058,
                },
                LegContact {
                    start: Vec3::new(-x, 0.94, 0.0),
                    end: Vec3::new(-x * 0.85, 0.56, 0.01),
                    start_radius: 0.072,
                    end_radius: 0.058,
                },
            ]
        };
        let rest_bodies = thighs_at(0.0);
        let mesh = Mesh::bind(&rest, &indices, Some(&paint), None, 1.0, &fabric, &rest_bodies).unwrap();
        let mut sim = Simulation::default();
        let mut ms = 0u64;
        let mut prev = rest.clone();
        let mut max_jump = 0.0f32;
        let mut max_jump_frame = 0usize;
        let mut hold_tremor = 0.0f32;
        let mut max_ejection_z = 0.0f32;
        let midline: Vec<usize> = (0..rest.len())
            .filter(|&i| paint[i] && rest[i].x.abs() < 0.04)
            .collect();
        assert!(!midline.is_empty());

        for f in 0..120 {
            ms += 16;
            sim.begin(ms);
            let close = if f < 18 {
                f as f32 / 18.0
            } else if f < 68 {
                1.0
            } else if f < 95 {
                1.0 - (f - 67) as f32 / 28.0
            } else {
                0.0
            };
            let bodies = thighs_at(close);
            let out = sim.pose(0, &mesh, &fabric, &rest, &[], &bodies, 1.0);
            assert!(out.iter().all(|p| p.is_finite()), "non-finite vertex during pinch at frame {f}");
            let jump = out.iter().zip(&prev).map(|(a, b)| a.distance(*b)).fold(0.0f32, f32::max);
            if jump > max_jump {
                max_jump = jump;
                max_jump_frame = f;
            }
            if (38..68).contains(&f) {
                hold_tremor = hold_tremor.max(jump);
            }
            for &v in &midline {
                max_ejection_z = max_ejection_z.max((out[v].z - rest[v].z).abs());
            }
            prev = out;
        }
        assert!(
            max_jump <= 0.050,
            "pinch caused velocity spike at frame {max_jump_frame}: max_jump={:.1}mm/f",
            max_jump * 1000.0
        );
        assert!(hold_tremor <= 0.008, "closed pinch oscillated: hold_tremor={:.2}mm/f", hold_tremor * 1000.0);
        assert!(max_ejection_z <= 0.12, "pinched midline vertices ejected sideways: dz={:.1}mm", max_ejection_z * 1000.0);
    }

    #[test]
    fn corset_anchors_and_rigid_islands_do_not_explode_nodes_or_binds() {
        // Dense corset (multi-row explicit anchors) + skirt with a UV seam split along col 0/cols
        // plus a disconnected rigid corset ornament island also listed in `anchors`.
        let mut rest = Vec::new();
        let mut paint = Vec::new();
        let mut indices = Vec::new();
        let mut anchors = Vec::new();

        let cols = 32usize;
        let stride = cols + 1; // duplicated seam column to exercise 27-neighborhood welding
        let corset_rings = 8usize;
        let skirt_rings = 8usize;
        let total_rings = corset_rings + skirt_rings;
        for r in 0..total_rings {
            let y = 1.15 - 0.03 * r as f32;
            let rad = if r < corset_rings {
                0.15
            } else {
                0.15 + 0.012 * (r - corset_rings + 1) as f32
            };
            for c in 0..stride {
                let ang = std::f32::consts::TAU * (c % cols) as f32 / cols as f32;
                let seam_eps = if c == cols { 1.0e-4 } else { 0.0 };
                let idx = rest.len();
                rest.push(Vec3::new(rad * ang.cos() + seam_eps, y, rad * ang.sin()));
                let is_skirt = r >= corset_rings;
                paint.push(is_skirt);
                if !is_skirt {
                    anchors.push(idx);
                }
            }
        }
        for r in 0..total_rings - 1 {
            for c in 0..cols {
                let a = (r * stride + c) as u32;
                let b = (r * stride + c + 1) as u32;
                let d = ((r + 1) * stride + c) as u32;
                let e = ((r + 1) * stride + c + 1) as u32;
                indices.extend_from_slice(&[a, d, b, b, d, e]);
            }
        }

        // Disconnected purely rigid island (buckle/trim) in `anchors` with zero movable vertices.
        let island_base = rest.len() as u32;
        let i_cols = 8usize;
        let i_rows = 8usize;
        for r in 0..i_rows {
            for c in 0..i_cols {
                let idx = rest.len();
                rest.push(Vec3::new(
                    -0.04 + 0.01 * c as f32,
                    1.12 - 0.01 * r as f32,
                    0.185,
                ));
                paint.push(false);
                anchors.push(idx);
            }
        }
        for r in 0..i_rows - 1 {
            for c in 0..i_cols - 1 {
                let a = island_base + (r * i_cols + c) as u32;
                let b = island_base + (r * i_cols + c + 1) as u32;
                let d = island_base + ((r + 1) * i_cols + c) as u32;
                let e = island_base + ((r + 1) * i_cols + c + 1) as u32;
                indices.extend_from_slice(&[a, d, b, b, d, e]);
            }
        }

        let settings = SkirtSettings {
            anchors: Some(anchors),
            swing: None,
        };
        let fabric = Fabric {
            reduction: Some(0.05),
            ..Fabric::default()
        };
        let mesh = Mesh::bind(&rest, &indices, Some(&paint), Some(&settings), 1.0, &fabric, &[]).unwrap();
        let total_bind_pairs: usize = mesh.binds.iter().map(|b| b.nodes.len()).sum();
        let avg_nodes_per_bind = total_bind_pairs as f32 / mesh.binds.len().max(1) as f32;
        assert!(
            mesh.nodes.len() <= 150,
            "corset anchors exploded node count: nodes={}",
            mesh.nodes.len()
        );
        assert!(
            avg_nodes_per_bind <= 35.0,
            "corset anchors exploded bind density: avg_nodes_per_bind={avg_nodes_per_bind:.2}"
        );
        assert!(
            mesh.nodes.iter().all(|n| n.vertex < island_base as usize),
            "rigid anchor island without movable vertices leaked into simulation nodes"
        );
    }
}
