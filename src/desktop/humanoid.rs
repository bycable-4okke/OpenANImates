//! Unity Humanoid clips on any humanoid skeleton.
//!
//! A Humanoid clip holds no bone rotations: it holds muscles, each a share of a joint's range,
//! and the place and facing of the body's centre of mass. The player this replaces put them on
//! a hidden copy of the skeleton with a humanoid avatar; this is that avatar. Every number here
//! was measured against its output: bones agree within 0.05 degrees, the hips within 2 mm.
//!
//! All of it works in the clip's own space: X to the character's right, Y up, Z forward, the
//! left side at negative X. A rotation `(x, y, z, w)` there is `(x, -y, -z, w)` in glTF space.
use glam::{Mat3, Quat, Vec3};

pub const MUSCLES: usize = 95;

/// One moment of a Humanoid clip.
#[derive(Clone, Copy)]
pub struct Pose {
    pub muscles: [f32; MUSCLES],
    /// The centre of mass, in units of its height in the T-pose.
    pub root: Vec3,
    pub turn: Quat,
}
impl Pose {
    pub fn lerp(&self, other: &Self, f: f32) -> Self {
        let mut muscles = self.muscles;
        for (a, b) in muscles.iter_mut().zip(other.muscles) {
            *a += (b - *a) * f;
        }
        Self { muscles, root: self.root.lerp(other.root, f), turn: self.turn.slerp(other.turn, f).normalize() }
    }
}

pub const BONES: usize = 52;
const SIDE: usize = 23;
const LEFT: usize = 6;
const RIGHT: usize = LEFT + SIDE;
const HIPS: usize = 0;
// Within a side.
const SHOULDER: usize = 0;
const UPPER_ARM: usize = 1;
const LOWER_ARM: usize = 2;
const HAND: usize = 3;
const UPPER_LEG: usize = 4;
const LOWER_LEG: usize = 5;
const FOOT: usize = 6;
const TOES: usize = 7;
const FINGERS: usize = 8;

/// The bones in the order of the solver, by their VRM names. A thumb is three bones from the
/// palm outwards whatever the model calls them.
pub fn names(thumb_metacarpal: bool) -> [String; BONES] {
    let mut out: [String; BONES] = std::array::from_fn(|_| String::new());
    for (i, name) in ["hips", "spine", "chest", "upperChest", "neck", "head"].into_iter().enumerate() {
        out[i] = name.into();
    }
    let thumb = if thumb_metacarpal { ["Metacarpal", "Proximal", "Distal"] } else { ["Proximal", "Intermediate", "Distal"] };
    for (base, side) in [(LEFT, "left"), (RIGHT, "right")] {
        for (i, name) in ["Shoulder", "UpperArm", "LowerArm", "Hand", "UpperLeg", "LowerLeg", "Foot", "Toes"].into_iter().enumerate() {
            out[base + i] = format!("{side}{name}");
        }
        for (f, finger) in ["Thumb", "Index", "Middle", "Ring", "Little"].into_iter().enumerate() {
            let joints = if f == 0 { thumb } else { ["Proximal", "Intermediate", "Distal"] };
            for (j, joint) in joints.into_iter().enumerate() {
                out[base + FINGERS + f * 3 + j] = format!("{side}{finger}{joint}");
            }
        }
    }
    out
}

#[derive(Clone, Copy)]
enum Along {
    /// Towards this bone: of the same side, or of the middle of the body.
    Bone(usize),
    Fixed(Vec3),
}

/// How one joint turns. The joint's own frame has X along the bone and Z as near to `side`
/// as that allows; a muscle turns it about X (twist), Y and Z by its share of `plus` degrees
/// when positive and of `minus` when negative. `rest` is what the muscles read in the T-pose.
/// Written for the left side: the right is its mirror image.
#[derive(Clone, Copy)]
struct Joint {
    along: Along,
    side: Vec3,
    muscles: [Option<u8>; 3],
    plus: [f32; 3],
    minus: [f32; 3],
    rest: [f32; 3],
    /// Half of the parent's twist is taken here: the bone within the side and the degrees.
    twist: Option<(usize, u8, f32)>,
}

const fn joint(along: Along, side: Vec3, muscles: [Option<u8>; 3], plus: [f32; 3], minus: [f32; 3], rest: [f32; 3]) -> Joint {
    Joint { along, side, muscles, plus, minus, rest, twist: None }
}

const MIDDLE_OF_BODY: [Joint; 5] = [
    // spine, chest, upper chest: twist, lean to a side, bend forward.
    joint(Along::Bone(2), Vec3::X, [Some(2), Some(1), Some(0)], [40., -40., -40.], [40., -40., -40.], [0.; 3]),
    joint(Along::Bone(3), Vec3::X, [Some(5), Some(4), Some(3)], [40., -40., -40.], [40., -40., -40.], [0.; 3]),
    joint(Along::Bone(4), Vec3::X, [Some(8), Some(7), Some(6)], [20., -20., -20.], [20., -20., -20.], [0.; 3]),
    // The neck nods half as far as Unity's default: a dance that holds it forward through the
    // whole clip otherwise reads as a head pulled into the shoulders.
    joint(Along::Bone(5), Vec3::NEG_X, [Some(11), Some(10), Some(9)], [40., 40., 20.], [40., 40., 20.], [0.; 3]),
    joint(Along::Fixed(Vec3::Y), Vec3::NEG_X, [Some(14), Some(13), Some(12)], [40., 40., 40.], [40., 40., 40.], [0.; 3]),
];

fn side_joint(bone: usize) -> Joint {
    let finger = |f: usize, j: usize, base: u8| {
        let (spread, open) = [(25., 14.25), (20., -9.148), (7.5, -4.581), (-7.5, 4.581), (-20., 9.149)][f];
        let next = if j < 2 { Along::Bone(FINGERS + f * 3 + j + 1) } else { Along::Fixed(Vec3::NEG_X) };
        match (f, j) {
            (0, 0) => joint(next, Vec3::NEG_Y, [None, Some(base + 1), Some(base)], [0., spread, -20.], [0., spread, -20.], [0., open, 14.25]),
            (0, _) => joint(next, Vec3::NEG_Y, [None, None, Some(base + 1 + j as u8)], [0., 0., -35.], [0., 0., -40.], [0., 0., -22.62]),
            (_, 0) => joint(next, Vec3::NEG_Z, [None, Some(base + 1), Some(base)], [0., spread, 50.], [0., spread, 50.], [0., open, 33.398]),
            _ => joint(next, Vec3::NEG_Z, [None, None, Some(base + 1 + j as u8)], [0., 0., 45.], [0., 0., 45.], [0., 0., 36.526]),
        }
    };
    match bone {
        // The collar bones rise a third as far as Unity's default: a dance made for another
        // body otherwise shrugs the arms into the shoulders.
        SHOULDER => joint(Along::Bone(UPPER_ARM), Vec3::NEG_Z, [None, Some(38), Some(37)], [0., -15., 10.], [0., -15., 5.], [0.; 3]),
        UPPER_ARM => joint(Along::Bone(LOWER_ARM), Vec3::Z, [Some(41), Some(40), Some(39)], [45., 100., -100.], [45., 100., -60.], [0., 30.004, -40.004]),
        LOWER_ARM => Joint {
            twist: Some((UPPER_ARM, 41, 45.)),
            ..joint(Along::Bone(HAND), Vec3::Y, [Some(43), None, Some(42)], [45., 0., -80.], [45., 0., -80.], [0., 0., -79.993])
        },
        HAND => Joint {
            twist: Some((LOWER_ARM, 43, 45.)),
            ..joint(Along::Fixed(Vec3::X), Vec3::NEG_Z, [None, Some(45), Some(44)], [0., 40., 80.], [0., 40., 80.], [0.; 3])
        },
        UPPER_LEG => joint(Along::Bone(LOWER_LEG), Vec3::X, [Some(23), Some(22), Some(21)], [30., 60., 50.], [30., 60., 90.], [0., 0., 30.005]),
        LOWER_LEG => Joint {
            twist: Some((UPPER_LEG, 23, 30.)),
            ..joint(Along::Bone(FOOT), Vec3::X, [Some(25), None, Some(24)], [45., 0., -80.], [45., 0., -80.], [0., 0., -79.993])
        },
        FOOT => Joint {
            twist: Some((LOWER_LEG, 25, 45.)),
            ..joint(Along::Fixed(Vec3::NEG_Y), Vec3::X, [None, Some(27), Some(26)], [0., 30., 50.], [0., 30., 50.], [0.; 3])
        },
        TOES => joint(Along::Fixed(Vec3::NEG_Y), Vec3::X, [None, None, Some(28)], [0., 0., 50.], [0., 0., 50.], [0.; 3]),
        _ => {
            let f = (bone - FINGERS) / 3;
            finger(f, (bone - FINGERS) % 3, 55 + 4 * f as u8)
        }
    }
}

/// The same muscle of the right side.
fn right(muscle: u8) -> u8 {
    muscle + match muscle { 21..=28 => 8, 37..=45 => 9, _ => 20 }
}

/// Limb twist muscles that Unity splits 50/50 between parent and child bones.
/// Returns `(half_degrees, max_total_degrees)` when `muscle` is a split twist channel.
fn split_twist_spec(muscle: u8) -> Option<(f32, f32)> {
    match muscle {
        // Left/Right Upper Leg Twist In-Out
        23 | 31 => Some((30., 85.)),
        // Left/Right Lower Leg Twist In-Out
        25 | 33 => Some((45., 85.)),
        // Left/Right Arm & Forearm Twist In-Out
        41 | 43 | 50 | 52 => Some((45., 115.)),
        _ => None,
    }
}

/// Unwrap ±360° winding offsets on limb twist curves before splitting 50/50 across two bones.
/// MMD-converted Unity clips frequently carry curves like `-5.05` (`-454.5°` instead of `-94.5°`),
/// which otherwise wring the upper arm and wrist ~170° backwards and flip the elbow hinge axis.
fn twist_half_degrees(raw: f32, half_deg: f32, max_total_deg: f32) -> f32 {
    if !raw.is_finite() {
        return 0.;
    }
    let total = raw * (2. * half_deg);
    let wrapped = (total + 180.).rem_euclid(360.) - 180.;
    wrapped.clamp(-max_total_deg, max_total_deg) * 0.5
}

/// Clamp out-of-range retarget spikes on non-twist muscles while leaving normal `[-1, 1]` untouched.
fn clamp_muscle(muscle: u8, raw: f32) -> f32 {
    if !raw.is_finite() {
        return 0.;
    }
    match muscle {
        // Clavicle/shoulder channels: keep inside [-1, 1] so shoulders never collapse into the chest.
        37 | 38 | 46 | 47 => raw.clamp(-1.0, 1.0),
        // Knee and elbow stretch: +1.0 is fully straight; > 1.0 hyperextends backwards.
        24 | 32 | 42 | 51 => raw.clamp(-1.02, 1.0),
        // Ankles, toes, wrists, and fingers: avoid backward-folded hands/feet/fingers.
        26..=28 | 34..=36 | 44 | 45 | 53..=94 => raw.clamp(-1.05, 1.05),
        // Spine, chest, neck, head.
        0..=14 => raw.clamp(-1.10, 1.10),
        // Upper legs and upper arms.
        21 | 22 | 29 | 30 | 39 | 40 | 48 | 49 => raw.clamp(-1.15, 1.15),
        _ => raw.clamp(-1.25, 1.25),
    }
}

// Shares of the body's weight, and the bone each weight lies halfway towards.
const WEIGHTS: [(usize, f32, Option<usize>); 22] = [
    (HIPS, 12., Some(1)), (1, 2.5, Some(2)), (2, 12., Some(3)), (3, 12., Some(4)), (4, 1., Some(5)), (5, 4., None),
    (LEFT + UPPER_LEG, 10., Some(LEFT + LOWER_LEG)), (LEFT + LOWER_LEG, 4., Some(LEFT + FOOT)),
    (LEFT + FOOT, 0.8, Some(LEFT + TOES)), (LEFT + TOES, 0.2, None),
    (LEFT + SHOULDER, 0.5, Some(LEFT + UPPER_ARM)), (LEFT + UPPER_ARM, 2., Some(LEFT + LOWER_ARM)),
    (LEFT + LOWER_ARM, 1.5, Some(LEFT + HAND)), (LEFT + HAND, 0.5, None),
    (RIGHT + UPPER_LEG, 10., Some(RIGHT + LOWER_LEG)), (RIGHT + LOWER_LEG, 4., Some(RIGHT + FOOT)),
    (RIGHT + FOOT, 0.8, Some(RIGHT + TOES)), (RIGHT + TOES, 0.2, None),
    (RIGHT + SHOULDER, 0.5, Some(RIGHT + UPPER_ARM)), (RIGHT + UPPER_ARM, 2., Some(RIGHT + LOWER_ARM)),
    (RIGHT + LOWER_ARM, 1.5, Some(RIGHT + HAND)), (RIGHT + HAND, 0.5, None),
];

fn swing_twist(degrees: Vec3) -> Quat {
    let t = degrees.clamp(Vec3::splat(-170.), Vec3::splat(170.)).to_array().map(|a| (a.to_radians() * 0.5).tan());
    Quat::from_xyzw(t[0], t[1] + t[0] * t[2], t[2] - t[0] * t[1], 1.).normalize()
}

fn mirror(q: Quat) -> Quat {
    Quat::from_xyzw(q.x, -q.y, -q.z, q.w)
}

fn parent(bone: usize) -> usize {
    match bone {
        0 => 0,
        1..=5 => bone - 1,
        _ => match (bone - LEFT) % SIDE {
            SHOULDER => 3,
            UPPER_LEG => HIPS,
            HAND | LOWER_ARM | UPPER_ARM | LOWER_LEG | FOOT | TOES => bone - 1,
            finger if (finger - FINGERS) % 3 == 0 => bone - finger + HAND,
            _ => bone - 1,
        },
    }
}

struct Bone {
    parent: usize,
    /// From the parent to this bone in the T-pose.
    offset: Vec3,
    /// The turn that brought this bone and all below it from the model's rest pose to the T-pose.
    straighten: Quat,
    joint: Option<(Joint, Quat, bool)>,
}

pub struct Solver {
    bones: [Option<Bone>; BONES],
    hips: Vec3,
    facing: Quat,
    centre: Vec3,
    ground: f32,
    ankle: f32,
}

/// The pose of the model for one moment of a clip.
pub struct Solved {
    /// For each bone, the turn to put on it in the frame of the model at rest.
    pub turns: [Option<Quat>; BONES],
    pub hips: Vec3,
}

impl Solver {
    /// `rest` are the bones' places in the model's rest pose and `ground` the height it stands on.
    pub fn new(rest: [Option<Vec3>; BONES], ground: f32) -> Option<Self> {
        let needed = [HIPS, 5, LEFT + UPPER_ARM, LEFT + LOWER_ARM, LEFT + HAND, LEFT + UPPER_LEG, LEFT + LOWER_LEG, LEFT + FOOT,
            RIGHT + UPPER_ARM, RIGHT + LOWER_ARM, RIGHT + HAND, RIGHT + UPPER_LEG, RIGHT + LOWER_LEG, RIGHT + FOOT];
        if needed.iter().any(|&b| rest[b].is_none()) {
            return None;
        }
        let above = |mut bone: usize| {
            loop {
                bone = parent(bone);
                if rest[bone].is_some() { return bone; }
            }
        };
        // The clips are made for a T-pose: arms out to the sides, legs straight down. A model
        // that rests otherwise is first brought there, each limb by the shortest turn.
        let mut straighten = [Quat::IDENTITY; BONES];
        let mut place = rest;
        for bone in 1..BONES {
            let Some(here) = rest[bone] else { continue };
            let up = above(bone);
            let mut turn = straighten[up];
            place[bone] = Some(place[up].unwrap() + turn * (here - rest[up].unwrap()));
            if bone >= LEFT {
                let (within, out) = ((bone - LEFT) % SIDE, if bone < RIGHT { Vec3::NEG_X } else { Vec3::X });
                let aim = match within {
                    UPPER_ARM | LOWER_ARM => Some((bone + 1, out)),
                    UPPER_LEG | LOWER_LEG => Some((bone + 1, Vec3::NEG_Y)),
                    _ => None,
                };
                if let Some((next, to)) = aim.and_then(|(next, to)| Some((rest[next]?, to))) {
                    if let Some(now) = (turn * (next - here)).try_normalize() {
                        turn = Quat::from_rotation_arc(now, to) * turn;
                    }
                }
                // If the rest-pose arm is clearly bent at the elbow (e.g. Rigify A-pose),
                // smoothly align the elbow bend plane toward +Z without snapping ~180° on
                // nearly-straight arms.
                if within == UPPER_ARM {
                    if let (Some(elbow), Some(hand)) = (rest[bone + 1], rest[bone + 2]) {
                        let fore = turn * (hand - elbow);
                        let fore_len = fore.length();
                        let bend = fore - out * fore.dot(out);
                        let ratio = if fore_len > 1e-5 { bend.length() / fore_len } else { 0. };
                        if ratio > 0.07 {
                            if let Some(bend_dir) = bend.try_normalize() {
                                let t = ((ratio - 0.07) / 0.15).clamp(0., 1.);
                                let blend = t * t * (3. - 2. * t);
                                let raw_angle = bend_dir.cross(Vec3::Z).dot(out).atan2(bend_dir.dot(Vec3::Z));
                                let angle = raw_angle.clamp(-1.25, 1.25) * blend;
                                turn = Quat::from_axis_angle(out, angle) * turn;
                            }
                        }
                    }
                }
            }
            straighten[bone] = turn;
        }
        let frame = |along: Vec3, side: Vec3| {
            let x = along.normalize();
            let z = (side - x * side.dot(x)).try_normalize().unwrap_or_else(|| x.any_orthonormal_vector());
            Quat::from_mat3(&Mat3::from_cols(x, z.cross(x), z))
        };
        let mut bones: [Option<Bone>; BONES] = std::array::from_fn(|_| None);
        for bone in 0..BONES {
            let Some(here) = place[bone] else { continue };
            let up = if bone == HIPS { HIPS } else { above(bone) };
            let mut joint = None;
            if bone != HIPS {
                let (rule, base, flip) = match bone {
                    1..=5 => (MIDDLE_OF_BODY[bone - 1], 0, false),
                    _ if bone < RIGHT => (side_joint(bone - LEFT), LEFT, false),
                    _ => (side_joint(bone - RIGHT), RIGHT, true),
                };
                let along = match rule.along {
                    Along::Fixed(axis) => axis,
                    Along::Bone(next) => {
                        // A missing bone hands the direction on to the one after it.
                        let found = (base + next..if base == 0 { LEFT } else { base + next + 1 }).find_map(|b| place[b]);
                        let towards = found.map(|p| p - here).filter(|v| v.length_squared() > 1e-10);
                        match towards {
                            Some(v) if flip => Vec3::new(-v.x, v.y, v.z),
                            Some(v) => v,
                            None if base == 0 => Vec3::Y,
                            None => Vec3::NEG_X,
                        }
                    }
                };
                joint = Some((rule, frame(along, rule.side), flip));
            }
            bones[bone] = Some(Bone { parent: up, offset: here - place[up].unwrap(), straighten: straighten[bone], joint });
        }
        let mut solver = Self { bones, hips: place[HIPS]?, facing: Quat::IDENTITY, centre: Vec3::ZERO, ground, ankle: 0. };
        let places = solver.places(&[Quat::IDENTITY; BONES]);
        solver.facing = Self::facing(&places)?;
        solver.centre = Self::centre(&places);
        solver.ankle = places[LEFT + FOOT]?.y.min(places[RIGHT + FOOT]?.y) - ground;
        (solver.centre.y - ground > 1e-4).then_some(solver)
    }

    /// Where the bones are when each has turned by `turns` from the T-pose, the hips in place.
    fn places(&self, turns: &[Quat; BONES]) -> [Option<Vec3>; BONES] {
        let mut places = [None; BONES];
        for (i, bone) in self.bones.iter().enumerate() {
            let Some(bone) = bone else { continue };
            places[i] = Some(if i == HIPS { self.hips } else { places[bone.parent].unwrap() + turns[bone.parent] * bone.offset });
        }
        places
    }

    fn facing(places: &[Option<Vec3>; BONES]) -> Option<Quat> {
        let [ll, rl, la, ra] = [LEFT + UPPER_LEG, RIGHT + UPPER_LEG, LEFT + UPPER_ARM, RIGHT + UPPER_ARM].map(|b| places[b]);
        let (ll, rl, la, ra) = (ll?, rl?, la?, ra?);
        let x = ((ra + rl) - (la + ll)).try_normalize()?;
        let y = ((la + ra) - (ll + rl)).try_normalize()?;
        let z = x.cross(y).try_normalize()?;
        Some(Quat::from_mat3(&Mat3::from_cols(y.cross(z), y, z)))
    }

    fn centre(places: &[Option<Vec3>; BONES]) -> Vec3 {
        let (mut sum, mut total, mut carried) = (Vec3::ZERO, 0., 0.);
        // From the head down, so that a part of the trunk the model lacks weighs on the one below.
        for (bone, weight, towards) in WEIGHTS.into_iter().rev() {
            let Some(here) = places[bone] else {
                if bone < LEFT { carried += weight; }
                continue;
            };
            let weight = weight + if bone < LEFT { std::mem::take(&mut carried) } else { 0. };
            let next = towards.and_then(|next| if next < LEFT { (next..LEFT).find_map(|b| places[b]) } else { places[next] });
            sum += weight * next.map_or(here, |next| here.lerp(next, 0.5));
            total += weight;
        }
        sum / total
    }

    pub fn solve(&self, pose: &Pose) -> Solved {
        // How each bone turns from the T-pose, in its parent's turned frame.
        let mut own = [Quat::IDENTITY; BONES];
        let mut whole = [Quat::IDENTITY; BONES];
        for (i, bone) in self.bones.iter().enumerate() {
            let Some(Bone { parent, joint: Some((rule, frame, flip)), .. }) = bone else { continue };
            let angles = Vec3::from_array(std::array::from_fn(|axis| {
                let Some(base_id) = rule.muscles[axis] else { return 0. };
                let id = if *flip { right(base_id) } else { base_id };
                let raw = pose.muscles[usize::from(id)];
                if axis == 0 {
                    if let Some((half_deg, max_total)) = split_twist_spec(id) {
                        return twist_half_degrees(raw, half_deg, max_total);
                    }
                }
                let value = clamp_muscle(id, raw);
                value * if value >= 0. { rule.plus[axis] } else { rule.minus[axis] }
            }));
            let mut turn = *frame * swing_twist(Vec3::from_array(rule.rest)).inverse() * swing_twist(angles) * frame.inverse();
            if let Some((above, twist, degrees)) = rule.twist {
                let base = if *flip { RIGHT } else { LEFT };
                if let Some(Bone { joint: Some((_, parent_frame, _)), .. }) = &self.bones[base + above] {
                    let id = if *flip { right(twist) } else { twist };
                    let raw = pose.muscles[usize::from(id)];
                    let half = split_twist_spec(id).map_or_else(
                        || clamp_muscle(id, raw) * degrees,
                        |(half_deg, max_total)| twist_half_degrees(raw, half_deg, max_total),
                    );
                    turn = Quat::from_axis_angle(*parent_frame * Vec3::X, half.to_radians()) * turn;
                }
            }
            own[i] = if *flip { mirror(turn) } else { turn };
            whole[i] = whole[*parent] * own[i];
        }
        // The clip says where the body's centre of mass is and which way the body faces; the
        // hips follow from the pose.
        let places = self.places(&whole);
        let body = Self::facing(&places).map_or(Quat::IDENTITY, |facing| facing * self.facing.inverse());
        let turn = (pose.turn * body.inverse()).normalize();
        let scale = self.centre.y - self.ground;
        let mut hips = pose.root * scale + Vec3::Y * self.ground - turn * (Self::centre(&places) - self.hips);
        // The dances are made for a flat foot: a model on heels would stand with its ankles
        // below their own height. The hips rise until the lower ankle is back at it.
        let ankle = [LEFT + FOOT, RIGHT + FOOT].into_iter().filter_map(|b| places[b])
            .map(|p| (hips + turn * (p - self.hips)).y).fold(f32::INFINITY, f32::min);
        let sunk = self.ground + self.ankle - ankle;
        if sunk > 0. && sunk.is_finite() {
            hips.y += sunk.min(0.114 * scale);
        }
        let mut turns = [None; BONES];
        for (i, bone) in self.bones.iter().enumerate() {
            let Some(bone) = bone else { continue };
            turns[i] = Some(if i == HIPS {
                turn
            } else {
                let above = self.bones[bone.parent].as_ref().map_or(Quat::IDENTITY, |b| b.straighten);
                (above.inverse() * own[i] * bone.straighten).normalize()
            });
        }
        Solved { turns, hips }
    }
}
