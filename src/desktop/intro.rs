//! Startup mini-dance with spin and neutral idle sway adapted from the CC0
//! Universal Animation Library (`UAL1.glb`: `Dance_Loop` + `Idle_Loop`).
//! Retargets via world-space deltas from canonical T-pose onto any humanoid rig.
use super::{Rig, Trs};
use glam::{Mat4, Quat, Vec3};
use serde::Deserialize;
use std::{
    collections::{BTreeMap, HashMap},
    sync::OnceLock,
};

/// Duration of the welcome mini-dance + 360° spin played on character load/switch (seconds).
pub(in crate::ui) const INTRO_DURATION: f32 = 2.6;

/// Duration of the universal humanoid screen-knock clip (seconds, `HOLD_BEFORE=6, HOLD_AFTER=9, RATE=30`).
pub(in crate::ui) const KNOCK_DURATION: f32 = 8.1333;

#[derive(Deserialize)]
struct Pack {
    dance: ClipData,
    idle: ClipData,
}

#[derive(Deserialize)]
struct KnockData {
    duration: f32,
    frames: usize,
    hips: Vec<[f32; 3]>,
    bones: HashMap<String, Vec<[f32; 4]>>,
    shapes: HashMap<String, Vec<f32>>,
}

struct KnockClip {
    duration: f32,
    frames: usize,
    hips: Vec<Vec3>,
    bones: HashMap<String, Vec<Quat>>,
    shapes: HashMap<String, Vec<f32>>,
}

impl KnockClip {
    fn from_data(d: KnockData) -> Self {
        let hips = d.hips.into_iter().map(Vec3::from_array).collect();
        let bones = d
            .bones
            .into_iter()
            .map(|(k, v)| (k, v.into_iter().map(|q| Quat::from_array(q).normalize()).collect()))
            .collect();
        Self {
            duration: d.duration.max(1e-3),
            frames: d.frames.max(1),
            hips,
            bones,
            shapes: d.shapes,
        }
    }

    fn frame_index(&self, time: f32) -> (usize, usize, f32) {
        let max_f = (self.frames.saturating_sub(1)) as f32;
        let scaled = (time.clamp(0., self.duration) / self.duration) * max_f;
        let i0 = (scaled.floor() as usize).min(self.frames.saturating_sub(1));
        let i1 = (i0 + 1).min(self.frames.saturating_sub(1));
        (i0, i1, scaled.fract())
    }

    fn hips_at(&self, time: f32) -> Vec3 {
        let (i0, i1, f) = self.frame_index(time);
        self.hips[i0].lerp(self.hips[i1], f)
    }

    fn rot_at(&self, bone: &str, time: f32) -> Option<Quat> {
        let track = self.bones.get(bone)?;
        let (i0, i1, f) = self.frame_index(time);
        Some(track[i0].slerp(track[i1], f).normalize())
    }

    fn shape_at(&self, name: &str, time: f32) -> f32 {
        let Some(track) = self.shapes.get(name) else { return 0. };
        let (i0, i1, f) = self.frame_index(time);
        let a = track.get(i0).copied().unwrap_or(0.);
        let b = track.get(i1).copied().unwrap_or(a);
        a + (b - a) * f
    }
}

fn knock_clip() -> &'static KnockClip {
    static CLIP: OnceLock<KnockClip> = OnceLock::new();
    CLIP.get_or_init(|| {
        let data: KnockData = serde_json::from_str(include_str!("knock_motion.json"))
            .expect("bundled knock_motion.json must be valid");
        KnockClip::from_data(data)
    })
}

#[derive(Deserialize)]
struct ClipData {
    duration: f32,
    frames: usize,
    hips: Vec<[f32; 3]>,
    bones: HashMap<String, Vec<[f32; 4]>>,
}

struct Clip {
    duration: f32,
    frames: usize,
    hips: Vec<Vec3>,
    bones: HashMap<String, Vec<Quat>>,
}

struct Library {
    dance: Clip,
    idle: Clip,
}

impl Clip {
    fn from_data(d: ClipData) -> Self {
        let hips = d.hips.into_iter().map(Vec3::from_array).collect();
        let bones = d
            .bones
            .into_iter()
            .map(|(k, v)| (k, v.into_iter().map(|q| Quat::from_array(q).normalize()).collect()))
            .collect();
        Self { duration: d.duration.max(1e-3), frames: d.frames.max(1), hips, bones }
    }

    fn frame_index(&self, time: f32) -> (usize, usize, f32) {
        let phase = time.rem_euclid(self.duration) / self.duration;
        let scaled = phase * self.frames as f32;
        let i0 = (scaled.floor() as usize) % self.frames;
        let i1 = (i0 + 1) % self.frames;
        (i0, i1, scaled.fract())
    }

    fn hips_at(&self, time: f32) -> Vec3 {
        let (i0, i1, f) = self.frame_index(time);
        self.hips[i0].lerp(self.hips[i1], f)
    }

    fn rot_at(&self, bone: &str, time: f32) -> Option<Quat> {
        let track = self.bones.get(bone)?;
        let (i0, i1, f) = self.frame_index(time);
        Some(track[i0].slerp(track[i1], f).normalize())
    }
}

fn library() -> &'static Library {
    static LIB: OnceLock<Library> = OnceLock::new();
    LIB.get_or_init(|| {
        let pack: Pack = serde_json::from_str(include_str!("intro_motion.json"))
            .expect("bundled intro_motion.json must be valid");
        Library {
            dance: Clip::from_data(pack.dance),
            idle: Clip::from_data(pack.idle),
        }
    })
}

fn smoother(x: f32) -> f32 {
    let u = x.clamp(0., 1.);
    u * u * u * (u * (u * 6. - 15.) + 10.)
}

/// Sanitizes a T-pose shin delta `clip_ll` relative to its parent thigh delta `clip_ul`:
/// prevents knee hyperextension (`genu recurvatum`, `d.z > 0` in thigh T-pose frame where `-Y`
/// is down the thigh and `-Z` is anatomical knee flexion) and caps excessive tibial twist/valgus.
fn clamp_anatomical_knee(clip_ul: Quat, clip_ll: Quat) -> Quat {
    let q_knee = (clip_ul.inverse() * clip_ll).normalize();
    let d = q_knee * Vec3::NEG_Y;
    let dx = d.x.clamp(-0.05, 0.05);
    let dz = d.z.min(-0.050);
    let dy = if d.y <= -0.10 {
        -(1.0 - dx * dx - dz * dz).max(0.01).sqrt()
    } else {
        d.y.min(-0.10)
    };
    let d_clean = Vec3::new(dx, dy, dz).try_normalize().unwrap_or(Vec3::NEG_Y);
    let swing_fix = Quat::from_rotation_arc(d, d_clean);
    let q_swung = (swing_fix * q_knee).normalize();
    let pure_swing = Quat::from_rotation_arc(Vec3::NEG_Y, d_clean);
    let mut twist_q = (pure_swing.inverse() * q_swung).normalize();
    if twist_q.w < 0.0 {
        twist_q = -twist_q;
    }
    let twist_angle = (2.0 * twist_q.y.atan2(twist_q.w)).clamp(-0.24, 0.24);
    let q_clean = (pure_swing * Quat::from_rotation_y(twist_angle)).normalize();
    (clip_ul * q_clean).normalize()
}

/// Prevents downward clavicle depression from compounding onto avatars whose bind-pose clavicles
/// are already horizontal or sloped downward (e.g. Rigify / VRM A-pose), and scales angular
/// excursion on long clavicles so shoulder sockets never sink into the ribcage.
fn clamp_clavicle_clip(
    rig: &Rig,
    neutral: &[Mat4],
    side_sign: f32,
    chest_q: Quat,
    clav_q: Quat,
) -> Quat {
    let (sh_name, ua_name) = if side_sign > 0.0 {
        ("leftShoulder", "leftUpperArm")
    } else {
        ("rightShoulder", "rightUpperArm")
    };
    let (Some(&sh_i), Some(&ua_i)) = (rig.bones.get(sh_name), rig.bones.get(ua_name)) else {
        return clav_q;
    };
    let cvec = neutral[ua_i].w_axis.truncate() - neutral[sh_i].w_axis.truncate();
    let clen = cvec.length();
    if clen < 1e-4 {
        return clav_q;
    }
    let celev = (cvec.y / clen).clamp(-1.0, 1.0).asin();
    let mut rel = (chest_q.inverse() * clav_q).normalize();
    if rel.w < 0.0 {
        rel = -rel;
    }
    let (axis, angle) = rel.to_axis_angle();
    let mut rv = if angle.is_finite() { axis * angle } else { Vec3::ZERO };
    let len_scale = (0.085 / clen.max(0.04)).min(1.0);
    let mut elev_rot = side_sign * rv.z;
    if celev <= 1.0_f32.to_radians() {
        elev_rot = if elev_rot < 0.0 {
            (elev_rot * 0.15).max(-1.5_f32.to_radians())
        } else {
            elev_rot * len_scale
        };
    } else {
        let min_drop = -(celev * 0.65).min(10.0_f32.to_radians());
        elev_rot = if elev_rot < 0.0 {
            (elev_rot * len_scale).max(min_drop)
        } else {
            elev_rot * len_scale
        };
    }
    rv.z = side_sign * elev_rot;
    rv.y *= len_scale;
    rv.x *= 0.35 * len_scale;
    let new_ang = rv.length();
    let clean_rel = if new_ang > 1e-6 {
        Quat::from_axis_angle(rv / new_ang, new_ang)
    } else {
        Quat::IDENTITY
    };
    (chest_q * clean_rel).normalize()
}

/// Computes per-bone world-space corrections bringing an A-pose or lowered-arm model to canonical
/// T-pose (`+X` left arm, `-X` right arm, `-Y` legs, palms down `-Y` / knuckles `+Z`).
pub(super) fn compute_to_tpose(rig: &Rig, neutral: &[Mat4]) -> HashMap<String, Quat> {
    let mut map = HashMap::new();
    let pos = |name: &str| rig.bones.get(name).map(|&i| neutral[i].w_axis.truncate());
    let thresh = 4.0_f32.to_radians();
    for (side, sign) in [("left", 1.0_f32), ("right", -1.0_f32)] {
        let target = Vec3::X * sign;
        let mut cur_ua = Quat::IDENTITY;
        let ua = format!("{side}UpperArm");
        let la = format!("{side}LowerArm");
        let ha = format!("{side}Hand");
        let idx_p = format!("{side}IndexProximal");
        let lit_p = format!("{side}LittleProximal");
        if let (Some(p_ua), Some(p_la)) = (pos(&ua), pos(&la)) {
            if let Some(dir) = (p_la - p_ua).try_normalize() {
                let arc = Quat::from_rotation_arc(dir, target);
                if arc.angle_between(Quat::IDENTITY) > thresh {
                    cur_ua = arc;
                }
            }
        }
        let mut cur_la = cur_ua;
        if let (Some(p_la), Some(p_ha)) = (pos(&la), pos(&ha)) {
            if let Some(dir) = (cur_ua * (p_ha - p_la)).try_normalize() {
                let arc = Quat::from_rotation_arc(dir, target);
                if arc.angle_between(Quat::IDENTITY) > thresh {
                    cur_la = (arc * cur_ua).normalize();
                }
            }
        }
        // Align axial limb roll around `target` (`±X`) using the hand knuckle plane (`+Z`),
        // synced with `models/openani-1/rig.py` (0.40 share on upper arm, 30° cap).
        if let (Some(p_idx), Some(p_lit)) = (pos(&idx_p), pos(&lit_p)) {
            let mut knuckle = cur_la * (p_idx - p_lit);
            knuckle.x = 0.0;
            if let Some(k_dir) = knuckle.try_normalize() {
                let mut roll_q = Quat::from_rotation_arc(k_dir, Vec3::Z);
                if roll_q.w < 0.0 {
                    roll_q = -roll_q;
                }
                let (_r_axis, r_ang) = roll_q.to_axis_angle();
                if r_ang.is_finite() && r_ang > 1.5_f32.to_radians() && r_ang <= 30.0_f32.to_radians() {
                    // Keep hand pronation alignment strictly on LowerArm/Hand so
                    // UpperArm does not receive parasitic axial twist at the shoulder.
                    cur_la = (roll_q * cur_la).normalize();
                }
            }
        }
        map.insert(ua, cur_ua);
        map.insert(la, cur_la);
        map.insert(ha, cur_la);

        let mut leg_cur = Quat::IDENTITY;
        let ul = format!("{side}UpperLeg");
        let ll = format!("{side}LowerLeg");
        let ft = format!("{side}Foot");
        if let (Some(p_ul), Some(p_ll)) = (pos(&ul), pos(&ll)) {
            if let Some(dir) = (p_ll - p_ul).try_normalize() {
                let arc = Quat::from_rotation_arc(dir, Vec3::NEG_Y);
                if arc.angle_between(Quat::IDENTITY) > thresh {
                    leg_cur = arc;
                }
            }
        }
        map.insert(ul, leg_cur);
        if let (Some(p_ll), Some(p_ft)) = (pos(&ll), pos(&ft)) {
            if let Some(dir) = (leg_cur * (p_ft - p_ll)).try_normalize() {
                let arc = Quat::from_rotation_arc(dir, Vec3::NEG_Y);
                if arc.angle_between(Quat::IDENTITY) > thresh {
                    leg_cur = (arc * leg_cur).normalize();
                }
            }
        }
        map.insert(ll, leg_cur);
        map.insert(ft, leg_cur);
    }
    map
}

impl Rig {
    /// Applies the startup mini-dance with a graceful 360° spin (`0..INTRO_DURATION`),
    /// then smoothly crossfades into neutral idle sway (`Idle_Loop`) with natural blinking.
    pub(super) fn apply_intro(
        &self,
        local: &mut [Trs],
        world: &mut Vec<Mat4>,
        vrm_channels: &mut HashMap<String, f32>,
        t: f32,
        weight: f32,
    ) {
        if weight <= 1e-4 {
            return;
        }
        let lib = library();
        let dance_mix = (1. - smoother((t - (INTRO_DURATION - 0.65)) / 0.65)).clamp(0., 1.);
        let spin_phase = smoother((t - 0.70) / 1.45);
        let spin = if t < INTRO_DURATION {
            Quat::from_rotation_y(std::f32::consts::TAU * spin_phase)
        } else {
            Quat::IDENTITY
        };

        let neutral = self.world(&self.rest);
        let root_rot = self.basis.to_scale_rotation_translation().1;
        let mut goal_w = vec![Quat::IDENTITY; self.rest.len()];
        let mut driven: HashMap<usize, &str> = HashMap::new();
        for (name, &node) in &self.bones {
            if lib.idle.bones.contains_key(name.as_str()) {
                driven.insert(node, name.as_str());
            }
        }

        let sample_clip = |bname: &str| -> Quat {
            let idle_q = lib.idle.rot_at(bname, t).unwrap_or(Quat::IDENTITY);
            if dance_mix > 1e-4 {
                let dance_q = lib.dance.rot_at(bname, t).unwrap_or(idle_q);
                idle_q.slerp(dance_q, dance_mix).normalize()
            } else {
                idle_q
            }
        };

        let chest_track = if lib.idle.bones.contains_key("upperChest") && self.bones.contains_key("upperChest") {
            "upperChest"
        } else {
            "chest"
        };
        for &node in &self.order {
            let goal_parent = self.parents[node].map_or(root_rot, |p| goal_w[p]);
            if let Some(&bname) = driven.get(&node) {
                let raw_clip_q = sample_clip(bname);
                let clip_q = match bname {
                    "leftShoulder" => clamp_clavicle_clip(&self, &neutral, 1.0, sample_clip(chest_track), raw_clip_q),
                    "rightShoulder" => clamp_clavicle_clip(&self, &neutral, -1.0, sample_clip(chest_track), raw_clip_q),
                    "leftLowerLeg" => clamp_anatomical_knee(sample_clip("leftUpperLeg"), raw_clip_q),
                    "rightLowerLeg" => clamp_anatomical_knee(sample_clip("rightUpperLeg"), raw_clip_q),
                    _ => raw_clip_q,
                };
                let to_t = self.to_tpose.get(bname).copied().unwrap_or(Quat::IDENTITY);
                let target_world = (spin * clip_q * to_t * self.rest_rotations[node]).normalize();
                let goal_local = (goal_parent.inverse() * target_world).normalize();
                goal_w[node] = target_world;
                local[node].r = local[node].r.slerp(goal_local, weight).normalize();
            } else {
                goal_w[node] = (goal_parent * local[node].r).normalize();
            }
        }

        // Apply normalized hips sway and plant the lowest foot onto rest ground level.
        if let Some(&hips) = self.bones.get("hips") {
            let rest_hips_y = neutral[hips].w_axis.y;
            let foot_rest_y = ["leftFoot", "rightFoot"]
                .into_iter()
                .filter_map(|k| self.bones.get(k).map(|&i| neutral[i].w_axis.y))
                .reduce(f32::min);
            let leg_h = foot_rest_y
                .map(|fy| (rest_hips_y - fy).abs())
                .filter(|&h| h > 0.1)
                .unwrap_or(0.85);
            let idle_h = lib.idle.hips_at(t);
            let clip_h = if dance_mix > 1e-4 {
                idle_h.lerp(lib.dance.hips_at(t), dance_mix)
            } else {
                idle_h
            };
            let shift = (spin * (clip_h * leg_h)) * weight;
            let parent_inv = self.parents[hips].map_or(self.basis, |p| neutral[p]).inverse();
            local[hips].t = self.rest[hips].t + parent_inv.transform_vector3(shift);

            *world = self.world(local);
            if let Some(rest_fy) = foot_rest_y {
                let posed_fy = ["leftFoot", "rightFoot"]
                    .into_iter()
                    .filter_map(|k| self.bones.get(k).map(|&i| world[i].w_axis.y))
                    .reduce(f32::min);
                if let Some(fy) = posed_fy {
                    let lift_y = (rest_fy - fy) * weight;
                    if lift_y.abs() > 1e-4 {
                        local[hips].t += parent_inv.transform_vector3(Vec3::Y * lift_y);
                        *world = self.world(local);
                    }
                }
            }
        } else {
            *world = self.world(local);
        }

        // Subtle cheerful welcome smile during the intro dance + natural periodic blinks.
        let smile = (0.30 * dance_mix * smoother(t / 0.30) * weight).clamp(0., 1.);
        let blink_cycle = (t + 1.4) % 4.2;
        let blink = if blink_cycle < 0.07 {
            smoother(blink_cycle / 0.07) * weight
        } else if blink_cycle < 0.17 {
            (1. - smoother((blink_cycle - 0.07) / 0.10)) * weight
        } else {
            0.
        };
        let mut arkit = BTreeMap::<String, f32>::new();
        if blink > 0.002 {
            arkit.insert("eyeBlinkLeft".into(), blink);
            arkit.insert("eyeBlinkRight".into(), blink);
        }
        if smile > 0.002 {
            arkit.insert("mouthSmileLeft".into(), smile);
            arkit.insert("mouthSmileRight".into(), smile);
            arkit.insert("cheekSquintLeft".into(), smile * 0.45);
            arkit.insert("cheekSquintRight".into(), smile * 0.45);
        }
        if !arkit.is_empty() {
            super::accumulate_arkit_into_vrm(&arkit, vrm_channels);
        }
        if smile > 0.002 {
            let e = vrm_channels.entry("happy".into()).or_insert(0.);
            *e = e.max(smile * 0.65);
        }
    }

    /// World-space hips position during the universal humanoid knock clip (in rig space).
    pub(super) fn knock_middle(&self, t: f32) -> Vec3 {
        let rest = self.middle();
        let Some(&hips) = self.bones.get("hips") else { return rest };
        let neutral = self.world(&self.rest);
        let rest_hips_y = neutral[hips].w_axis.y;
        let foot_rest_y = ["leftFoot", "rightFoot"]
            .into_iter()
            .filter_map(|k| self.bones.get(k).map(|&i| neutral[i].w_axis.y))
            .reduce(f32::min);
        let leg_h = foot_rest_y
            .map(|fy| (rest_hips_y - fy).abs())
            .filter(|&h| h > 0.1)
            .unwrap_or(0.85);
        rest + knock_clip().hips_at(t) * leg_h
    }

    /// Applies the universal humanoid screen-knock clip (retargeted from `UAL1.glb` via T-pose deltas)
    /// for models without a custom `clips/knock.json`.
    pub(super) fn apply_knock(
        &self,
        local: &mut [Trs],
        world: &mut Vec<Mat4>,
        vrm_channels: &mut HashMap<String, f32>,
        t: f32,
    ) {
        let clip = knock_clip();
        let neutral = self.world(&self.rest);
        let root_rot = self.basis.to_scale_rotation_translation().1;
        let mut w_rot = vec![Quat::IDENTITY; self.rest.len()];
        let vrm1_thumb = ["leftThumbMetacarpal", "rightThumbMetacarpal"]
            .iter()
            .any(|name| self.bones.contains_key(*name));
        let mut driven: HashMap<usize, (&str, &str)> = HashMap::new();
        for (name, &node) in &self.bones {
            let track_name = if vrm1_thumb {
                match name.as_str() {
                    "leftThumbMetacarpal" => "leftThumbProximal",
                    "leftThumbProximal" => "leftThumbIntermediate",
                    "rightThumbMetacarpal" => "rightThumbProximal",
                    "rightThumbProximal" => "rightThumbIntermediate",
                    other => other,
                }
            } else {
                name.as_str()
            };
            if clip.bones.contains_key(track_name) {
                let tpose_key = if name.starts_with("right")
                    && (name.contains("Thumb")
                        || name.contains("Index")
                        || name.contains("Middle")
                        || name.contains("Ring")
                        || name.contains("Little"))
                {
                    "rightHand"
                } else if name.starts_with("left")
                    && (name.contains("Thumb")
                        || name.contains("Index")
                        || name.contains("Middle")
                        || name.contains("Ring")
                        || name.contains("Little"))
                {
                    "leftHand"
                } else {
                    name.as_str()
                };
                driven.insert(node, (track_name, tpose_key));
            }
        }

        let chest_track = if clip.bones.contains_key("upperChest") && self.bones.contains_key("upperChest") {
            "upperChest"
        } else {
            "chest"
        };
        for &node in &self.order {
            let parent_rot = self.parents[node].map_or(root_rot, |p| w_rot[p]);
            if let Some(&(track_name, tpose_key)) = driven.get(&node) {
                let raw_clip_q = clip.rot_at(track_name, t).unwrap_or(Quat::IDENTITY);
                let clip_q = match track_name {
                    "leftShoulder" => clamp_clavicle_clip(
                        &self,
                        &neutral,
                        1.0,
                        clip.rot_at(chest_track, t).unwrap_or(Quat::IDENTITY),
                        raw_clip_q,
                    ),
                    "rightShoulder" => clamp_clavicle_clip(
                        &self,
                        &neutral,
                        -1.0,
                        clip.rot_at(chest_track, t).unwrap_or(Quat::IDENTITY),
                        raw_clip_q,
                    ),
                    "leftLowerLeg" => clamp_anatomical_knee(
                        clip.rot_at("leftUpperLeg", t).unwrap_or(Quat::IDENTITY),
                        raw_clip_q,
                    ),
                    "rightLowerLeg" => clamp_anatomical_knee(
                        clip.rot_at("rightUpperLeg", t).unwrap_or(Quat::IDENTITY),
                        raw_clip_q,
                    ),
                    _ => raw_clip_q,
                };
                let to_t = self.to_tpose.get(tpose_key).copied().unwrap_or(Quat::IDENTITY);
                let target_world = (clip_q * to_t * self.rest_rotations[node]).normalize();
                local[node].r = (parent_rot.inverse() * target_world).normalize();
                w_rot[node] = (parent_rot * local[node].r).normalize();
            } else {
                w_rot[node] = (parent_rot * local[node].r).normalize();
            }
        }

        if let Some(&hips) = self.bones.get("hips") {
            let rest_hips_y = neutral[hips].w_axis.y;
            let foot_rest_y = ["leftFoot", "rightFoot"]
                .into_iter()
                .filter_map(|k| self.bones.get(k).map(|&i| neutral[i].w_axis.y))
                .reduce(f32::min);
            let leg_h = foot_rest_y
                .map(|fy| (rest_hips_y - fy).abs())
                .filter(|&h| h > 0.1)
                .unwrap_or(0.85);
            let shift = clip.hips_at(t) * leg_h;
            let parent_inv = self.parents[hips].map_or(self.basis, |p| neutral[p]).inverse();
            local[hips].t = self.rest[hips].t + parent_inv.transform_vector3(shift);

            *world = self.world(local);
            if let Some(rest_fy) = foot_rest_y {
                let posed_fy = ["leftFoot", "rightFoot"]
                    .into_iter()
                    .filter_map(|k| self.bones.get(k).map(|&i| world[i].w_axis.y))
                    .reduce(f32::min);
                if let Some(fy) = posed_fy {
                    let lift_y = rest_fy - fy;
                    if lift_y.abs() > 1e-4 {
                        local[hips].t += parent_inv.transform_vector3(Vec3::Y * lift_y);
                        *world = self.world(local);
                    }
                }
            }
        } else {
            *world = self.world(local);
        }

        let mut arkit = BTreeMap::<String, f32>::new();
        for name in clip.shapes.keys() {
            let val = clip.shape_at(name, t);
            if val > 0.002 {
                arkit.insert(name.clone(), val);
            }
        }
        if !arkit.is_empty() {
            super::accumulate_arkit_into_vrm(&arkit, vrm_channels);
            let brow = arkit
                .get("browDownLeft")
                .copied()
                .unwrap_or(0.)
                .max(arkit.get("browDownRight").copied().unwrap_or(0.));
            if brow > 0.01 {
                let e = vrm_channels.entry("angry".into()).or_insert(0.);
                *e = e.max(brow * 0.85);
            }
        }
    }
}
