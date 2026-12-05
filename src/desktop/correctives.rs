use super::super::skirt::Fabric;
use super::{read, Trs};
use glam::{Quat, Vec3};
use serde::Deserialize;
use std::{collections::HashMap, path::Path};

#[derive(Default, Deserialize)]
#[serde(default)]
pub(super) struct OriginalDynamics {
    pub colliders: HashMap<String, ColliderShape>,
    pub chains: Vec<ChainShape>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
pub(super) struct Dynamics {
    correctives: Vec<Definition>,
    /// Bones along a limb that take a share of the turn of a joint about the limb's length.
    twists: Vec<TwistDefinition>,
    pub skirts: HashMap<String, Vec<bool>>,
    #[serde(rename = "skirtSettings")]
    pub skirt_settings: HashMap<String, super::super::skirt::SkirtSettings>,
    /// Capsules and spheres cloth rests on, keyed by the name cloth settings list them under.
    pub colliders: HashMap<String, ColliderShape>,
    /// Settings of the skirt cloth.
    pub cloth: Option<Fabric>,
    /// Other meshes that move as cloth, by name: which vertices move and how.
    #[serde(default)]
    pub cloths: HashMap<String, ClothShape>,
    pub chains: Vec<ChainShape>,
    /// Preserved original author physics (e.g. VRM spring bones or Blender wiggle bones).
    #[serde(default)]
    pub original: Option<OriginalDynamics>,
}

/// A capsule between `a` and `b` in the space of `bone`, in metres. A sphere has `a == b`.
#[derive(Deserialize)]
pub(super) struct ColliderShape {
    pub bone: String,
    pub a: [f32; 3],
    pub b: [f32; 3],
    pub radius: [f32; 2],
}

#[derive(Deserialize)]
pub(super) struct ClothShape {
    pub paint: Vec<bool>,
    #[serde(default)]
    pub fabric: Fabric,
}

/// Bones swung as cloth: every bone below a root moves, the roots follow the body.
#[derive(Deserialize)]
pub(super) struct ChainShape {
    pub roots: Vec<String>,
    /// Unweighted child transforms omitted from the skin, in their parent GLB joint's space.
    #[serde(default)]
    pub tips: HashMap<String, [f32; 3]>,
    #[serde(default)]
    pub fabric: Fabric,
    #[serde(default)]
    pub kind: Option<String>,
}

/// `nodes` are bones and their shares of the turn of `source`; a negative share turns the other way.
#[derive(Deserialize)]
struct TwistDefinition {
    source: String,
    nodes: Vec<(String, f32)>,
}

pub(super) struct Twist {
    source: usize,
    /// Unit bone axis in `source`'s local space about which axial twist is extracted.
    axis: Vec3,
    /// Target child nodes and their shares of `source`'s axial twist (negative = counter-twist).
    nodes: Vec<(usize, Vec3, f32)>,
    /// Rigify-style proximal split: offload a fraction of `source`'s axial roll from `source`
    /// onto all of its direct children (`offload_children`) so the proximal joint (armpit/shoulder)
    /// does not wring while distal children (`.001` lower biceps + elbow/hand) keep exact world pose.
    source_offload: f32,
    offload_children: Vec<usize>,
    /// Direct children of each segment in `nodes` so counter-rotating a non-leaf `.001` segment
    /// preserves the exact world orientation and position of its distal limb (`DEF-forearm.*`).
    node_children: Vec<Vec<usize>>,
}

impl Twist {
    pub fn source(&self) -> usize {
        self.source
    }
    pub fn target_nodes(&self) -> impl Iterator<Item = usize> + '_ {
        self.nodes.iter().map(|&(n, _, _)| n)
    }

    /// `rest` is the bind pose. The turn of the joint about its own length (`self.axis`) is found
    /// against that pose and handed to the bones along the limb, so the skin winds evenly
    /// instead of collapsing at the joint on any rig orientation.
    pub fn apply(&self, rest: &[Trs], pose: &mut [Trs]) {
        let src_r = pose[self.source].r;
        let src_len_sq = src_r.length_squared();
        if !src_r.is_finite() || !src_len_sq.is_finite() || src_len_sq < 1e-8 {
            return;
        }
        let q = rest[self.source].r.inverse() * (src_r / src_len_sq.sqrt());
        let rotated_axis = q * self.axis;
        let cos_swing = self.axis.dot(rotated_axis);
        // Smoothly fade twist extraction near the 180-degree swing singularity (`cos_swing -> -1`)
        // over a wide C1-continuous band so overhead arm lifts never pop twist abruptly.
        let t = ((cos_swing + 0.98) / 0.38).clamp(0., 1.);
        let stability = t * t * (3. - 2. * t);
        if stability < 1e-4 {
            return;
        }
        let swing = Quat::from_rotation_arc(self.axis, rotated_axis);
        let mut turn = (swing.inverse() * q).normalize();
        if turn.w < 0. {
            turn = -turn;
        }
        let angle = 2. * turn.w.clamp(-1., 1.).acos();
        let sign = if Vec3::new(turn.x, turn.y, turn.z).dot(self.axis) < 0. { -1. } else { 1. };
        let signed_angle = angle * sign * stability;
        if signed_angle.abs() < 1e-7 {
            return;
        }
        if self.source_offload.abs() >= 1e-6 && !self.offload_children.is_empty() {
            let offload = (signed_angle * self.source_offload.clamp(-1., 1.)).clamp(-0.55, 0.55);
            let remove = Quat::from_axis_angle(self.axis, -offload);
            let restore = Quat::from_axis_angle(self.axis, offload);
            pose[self.source].r = (pose[self.source].r * remove).normalize();
            for &child in &self.offload_children {
                pose[child].r = (restore * pose[child].r).normalize();
                pose[child].t = restore * pose[child].t;
            }
            // A segment further along the limb keeps only its share of the turn handed down to it;
            // counteract `back` on that segment's own direct children so distal joints (`DEF-forearm.*`,
            // hand, IK targets) preserve their exact world pose!
            for (ni, &(node, target_axis, share)) in self.nodes.iter().enumerate() {
                let back = Quat::from_axis_angle(target_axis, -offload * (1. - share.clamp(0., 1.)));
                let back_inv = back.inverse();
                pose[node].r = (pose[node].r * back).normalize();
                if let Some(children) = self.node_children.get(ni) {
                    for &dc in children {
                        pose[dc].r = (back_inv * pose[dc].r).normalize();
                        pose[dc].t = back_inv * pose[dc].t;
                    }
                }
            }
            return;
        }
        for &(node, target_axis, share) in &self.nodes {
            if share.abs() < 1e-6 {
                continue;
            }
            let twist = Quat::from_axis_angle(target_axis, signed_angle * share.clamp(-1., 1.));
            pose[node].r = (rest[node].r * twist).normalize();
        }
    }

    /// Resolves axial limb vectors from rest-pose joint positions for non-X-aligned skeletons
    /// (e.g. Blender/Rigify/VRM `+Y` bones), while preserving `Vec3::X` on X-aligned rigs (Ani).
    pub fn resolve_axes(&mut self, parents: &[Option<usize>], neutral: &[glam::Mat4]) {
        let Some(&(first_node, _, _)) = self.nodes.first() else {
            return;
        };
        let p_src = neutral[self.source].w_axis.truncate();
        let p_tgt = neutral[first_node].w_axis.truncate();
        let seg = if parents.get(first_node).copied().flatten() == Some(self.source) {
            p_tgt - p_src
        } else if let Some(par) = parents.get(first_node).copied().flatten() {
            p_src - neutral[par].w_axis.truncate()
        } else if let Some(par) = parents.get(self.source).copied().flatten() {
            p_src - neutral[par].w_axis.truncate()
        } else {
            Vec3::ZERO
        };
        let Some(u_dir) = seg.try_normalize() else {
            return;
        };
        let src_local = neutral[self.source]
            .inverse()
            .transform_vector3(u_dir)
            .normalize_or_zero();
        // Keep exact legacy +Vec3::X behavior for X-aligned sources (Ani), but ALWAYS
        // resolve each target node's own local axis independently so ±Y/-X helpers never
        // inherit a mismatched +X axis and turn swing into twist.
        if src_local.length_squared() < 0.5 {
            return;
        }
        self.axis = if src_local.x >= 0.80 { Vec3::X } else { src_local };
        for (node, target_axis, _) in &mut self.nodes {
            let tl = neutral[*node]
                .inverse()
                .transform_vector3(u_dir)
                .normalize_or_zero();
            if tl.length_squared() >= 0.5 {
                *target_axis = if tl.x >= 0.80 { Vec3::X } else { tl };
            }
        }
    }
}

#[derive(Deserialize)]
struct Definition {
    driver: String,
    epsilon: f64,
    targets: Vec<Target>,
    samples: Vec<Sample>,
}

#[derive(Deserialize)]
struct Target {
    bone: String,
    rotation: [f32; 4],
    position: [f32; 3],
    scale: [f32; 3],
}

#[derive(Deserialize)]
struct Sample {
    rotation: [f32; 4],
    offsets: Vec<[f32; 9]>,
}

pub(super) struct Corrective {
    driver: usize,
    epsilon: f64,
    targets: Vec<(usize, Trs)>,
    samples: Vec<(Quat, Vec<[f32; 9]>)>,
}

fn quaternion(values: [f32; 4]) -> Option<Quat> {
    let q = Quat::from_array(values);
    let len_sq = q.length_squared();
    (q.is_finite() && len_sq.is_finite() && len_sq > 1e-8).then(|| q / len_sq.sqrt())
}

impl Dynamics {
    pub fn load(directory: &Path) -> Result<Self, String> {
        let path = directory.join("rig-dynamics.json");
        if !path.try_exists().map_err(|e| e.to_string())? {
            return Ok(Self::default());
        }
        serde_json::from_slice(&read(&path, 2 * 1024 * 1024)?)
            .map_err(|e| format!("Некорректный файл {} ({e})", path.display()))
    }

    /// The twists whose bones the model has.
    pub fn bind_twists(&mut self, doc: &gltf::Document) -> Vec<Twist> {
        let mut by_name = HashMap::new();
        for n in doc.nodes() {
            if let Some(name) = n.name() {
                by_name.entry(name).or_insert(n.index());
            }
        }
        std::mem::take(&mut self.twists)
            .into_iter()
            .filter_map(|def| {
                let source = *by_name.get(def.source.as_str())?;
                let nodes: Vec<_> = def.nodes.iter()
                    .filter(|(_, share)| share.is_finite())
                    .filter_map(|(bone, share)| Some((*by_name.get(bone.as_str())?, Vec3::X, *share)))
                    .collect();
                (!nodes.is_empty()).then_some(Twist {
                    source,
                    axis: Vec3::X,
                    nodes,
                    source_offload: 0.,
                    offload_children: Vec::new(),
                    node_children: Vec::new(),
                })
            })
            .collect()
    }

    /// Sanitizes loaded twist rules (dropping broken hinge-driven proximal rules such as
    /// `LowerArm -> DEF-upper_arm.*.001`), resolves non-X bone axes, and fills any uncovered
    /// limbs with automatic twist / Rigify proximal-roll-offload rules.
    pub fn prepare_twists(
        twists: &mut Vec<Twist>,
        bones: &HashMap<String, usize>,
        node_names: &[&str],
        parents: &[Option<usize>],
        neutral: &[glam::Mat4],
    ) {
        let hinge_to_upper: Vec<(usize, usize)> = [
            ("leftLowerArm", "leftUpperArm"),
            ("rightLowerArm", "rightUpperArm"),
            ("leftLowerLeg", "leftUpperLeg"),
            ("rightLowerLeg", "rightUpperLeg"),
        ]
        .into_iter()
        .filter_map(|(l, u)| Some((*bones.get(l)?, *bones.get(u)?)))
        .collect();

        // Drop erroneous rules where a hinge joint (elbow/knee) drives a child of the upper limb
        // (e.g. legacy converter `rightLowerArm -> DEF-upper_arm.R.001`).
        twists.retain_mut(|tw| {
            if let Some(&(_, upper)) = hinge_to_upper.iter().find(|&&(lower, _)| lower == tw.source) {
                tw.nodes.retain(|&(node, _, _)| parents.get(node).copied().flatten() != Some(upper));
            }
            !tw.nodes.is_empty() || tw.source_offload.abs() >= 1e-6
        });

        for tw in twists.iter_mut() {
            tw.resolve_axes(parents, neutral);
        }

        let auto = Self::auto_twists(bones, node_names, parents, neutral);
        for candidate in auto {
            let source_covered = twists.iter().any(|existing| existing.source == candidate.source);
            let node_covered = !candidate.nodes.is_empty()
                && candidate
                    .nodes
                    .iter()
                    .any(|&(n, _, _)| twists.iter().any(|e| e.nodes.iter().any(|&(en, _, _)| en == n)));
            if !source_covered && !node_covered {
                twists.push(candidate);
            }
        }
    }

    /// Automatically binds twist/roll helper bones along arms and legs for any humanoid rig that
    /// does not provide authored twist rules in `rig-dynamics.json` (e.g. VRM/MMD/Rigify avatars).
    pub fn auto_twists(
        bones: &HashMap<String, usize>,
        node_names: &[&str],
        parents: &[Option<usize>],
        neutral: &[glam::Mat4],
    ) -> Vec<Twist> {
        let mut has_child = vec![false; parents.len()];
        for &p in parents.iter().flatten() {
            has_child[p] = true;
        }
        let is_twist_name = |raw: &str| {
            let lo = raw.to_ascii_lowercase();
            lo.contains("twist")
                || lo.contains("roll")
                || raw.contains("腕捩")
                || raw.contains("手捩")
                || (lo.starts_with("def-") && lo.ends_with(".001"))
        };
        // Rigify cuts a limb bone into deform segments (`DEF-upper_arm.L`, `.001`, `.002`): the first
        // follows the joint without any turn about the limb, the next ones take a growing share.
        let is_segment_name = |raw: &str| {
            let lo = raw.to_ascii_lowercase();
            lo.starts_with("def-")
                && lo.rsplit('.').next().is_some_and(|n| n.len() == 3 && n.bytes().all(|b| b.is_ascii_digit()))
        };
        let mut out = Vec::new();
        for (upper_k, lower_k, end_k, is_arm) in [
            ("leftUpperArm", "leftLowerArm", "leftHand", true),
            ("rightUpperArm", "rightLowerArm", "rightHand", true),
            ("leftUpperLeg", "leftLowerLeg", "leftFoot", false),
            ("rightUpperLeg", "rightLowerLeg", "rightFoot", false),
        ] {
            let (Some(&upper), Some(&lower), Some(&end)) = (bones.get(upper_k), bones.get(lower_k), bones.get(end_k)) else {
                continue;
            };
            let p_u = neutral[upper].w_axis.truncate();
            let p_l = neutral[lower].w_axis.truncate();
            let p_e = neutral[end].w_axis.truncate();

            // 1. Proximal limb twist (upper arm / thigh):
            //    - VRM-style: leaf counter-twist bone(s) near the shoulder/hip (`t < 0.35`)
            //      rotate opposite to `upper` (`share = -0.12..-0.75`).
            //    - Rigify-style: no proximal counter-twist near the shoulder/hip, only a distal
            //      `.001` split segment in the lower half (`0.35..=0.80`) while the armpit/shoulder
            //      skin is weighted directly to `upper`. Offload 60% (arm) / 50% (leg) of `upper`'s
            //      axial roll onto its direct children so the shoulder/armpit does not wring while
            //      `.001` and the elbow/hand preserve their exact world pose.
            let upper_vec = p_l - p_u;
            let upper_len = upper_vec.length();
            if upper_len > 0.05 {
                let u_dir = upper_vec / upper_len;
                let src_axis = neutral[upper].inverse().transform_vector3(u_dir).normalize_or_zero();
                if src_axis.length_squared() > 0.5 {
                    let mut vrm_nodes = Vec::new();
                    let mut segments = Vec::new();
                    let mut has_proximal_counter = false;
                    let mut has_distal_split = false;
                    for (idx, &par) in parents.iter().enumerate() {
                        if par != Some(upper) {
                            continue;
                        }
                        // Cloth may hang from a segment, so it is told apart by its name, not by being a leaf.
                        let segment = is_segment_name(node_names[idx]);
                        if !segment && (has_child[idx] || !is_twist_name(node_names[idx])) {
                            continue;
                        }
                        let rel = neutral[idx].w_axis.truncate() - p_u;
                        let t = rel.dot(u_dir) / upper_len;
                        let radial = (rel - u_dir * (t * upper_len)).length();
                        if radial > upper_len * 0.20 {
                            continue;
                        }
                        if segment {
                            let target_axis = neutral[idx].inverse().transform_vector3(u_dir).normalize_or_zero();
                            if (0.05..=0.95).contains(&t) && target_axis.length_squared() > 0.5 {
                                segments.push((idx, target_axis, t));
                            }
                            continue;
                        }
                        if (0.05..=0.80).contains(&t) {
                            if t < 0.35 {
                                has_proximal_counter = true;
                            } else {
                                has_distal_split = true;
                            }
                            let target_axis = neutral[idx].inverse().transform_vector3(u_dir).normalize_or_zero();
                            if target_axis.length_squared() > 0.5 {
                                let share = -((1. - t) * 0.90).clamp(0.12, 0.75);
                                vrm_nodes.push((idx, target_axis, share));
                            }
                        }
                    }
                    if !segments.is_empty() {
                        let node_children: Vec<Vec<usize>> = segments
                            .iter()
                            .map(|&(seg_idx, _, _)| {
                                parents
                                    .iter()
                                    .enumerate()
                                    .filter_map(|(c_idx, &par)| (par == Some(seg_idx)).then_some(c_idx))
                                    .collect()
                            })
                            .collect();
                        out.push(Twist {
                            source: upper,
                            axis: src_axis,
                            nodes: segments,
                            source_offload: 0.55,
                            offload_children: parents
                                .iter()
                                .enumerate()
                                .filter_map(|(idx, &par)| (par == Some(upper)).then_some(idx))
                                .collect(),
                            node_children,
                        });
                    } else if has_proximal_counter && !vrm_nodes.is_empty() {
                        out.push(Twist {
                            source: upper,
                            axis: src_axis,
                            nodes: vrm_nodes,
                            source_offload: 0.,
                            offload_children: Vec::new(),
                            node_children: Vec::new(),
                        });
                    } else if has_distal_split {
                        let offload_children: Vec<usize> = parents
                            .iter()
                            .enumerate()
                            .filter_map(|(idx, &par)| (par == Some(upper)).then_some(idx))
                            .collect();
                        if !offload_children.is_empty() {
                            out.push(Twist {
                                source: upper,
                                axis: src_axis,
                                nodes: Vec::new(),
                                source_offload: if is_arm { 0.60 } else { 0.50 },
                                offload_children,
                                node_children: Vec::new(),
                            });
                        }
                    }
                }
            }

            // 2. Distal limb twist distribution (forearm / shin): leaf twist bones under lower
            // limb take a proportional share (+t) of wrist/ankle axial rotation.
            let lower_vec = p_e - p_l;
            let lower_len = lower_vec.length();
            if lower_len > 0.05 {
                let l_dir = lower_vec / lower_len;
                let src_axis = neutral[end].inverse().transform_vector3(l_dir).normalize_or_zero();
                if src_axis.length_squared() > 0.5 {
                    let mut nodes = Vec::new();
                    for (idx, &par) in parents.iter().enumerate() {
                        if par != Some(lower) || has_child[idx] || !is_twist_name(node_names[idx]) {
                            continue;
                        }
                        let t = ((neutral[idx].w_axis.truncate() - p_l).dot(l_dir) / lower_len).clamp(0., 1.);
                        let share = (0.15 + 0.75 * t).clamp(0.15, 0.88);
                        let target_axis = neutral[idx].inverse().transform_vector3(l_dir).normalize_or_zero();
                        if target_axis.length_squared() > 0.5 {
                            nodes.push((idx, target_axis, share));
                        }
                    }
                    if !nodes.is_empty() {
                        out.push(Twist {
                            source: end,
                            axis: src_axis,
                            nodes,
                            source_offload: 0.,
                            offload_children: Vec::new(),
                            node_children: Vec::new(),
                        });
                    }
                }
            }
        }
        out
    }

    pub fn bind(&mut self, doc: &gltf::Document) -> Result<Vec<Corrective>, String> {
        let mut by_name = HashMap::new();
        for n in doc.nodes() {
            if let Some(name) = n.name() {
                by_name.entry(name).or_insert(n.index());
            }
        }
        let mut solvers = Vec::new();
        for def in std::mem::take(&mut self.correctives) {
            let Some(&driver) = by_name.get(def.driver.as_str()) else {
                continue;
            };
            if def.targets.is_empty()
                || def.targets.len() > 64
                || def.samples.is_empty()
                || def.samples.len() > 128
                || !def.epsilon.is_finite()
                || def.epsilon <= 0.
            {
                return Err(format!("Некорректный RBF для {}", def.driver));
            }
            let error = || format!("Некорректные данные корректирующей кости {}", def.driver);
            let mut targets = Vec::new();
            for (slot, target) in def.targets.into_iter().enumerate() {
                let Some(&node) = by_name.get(target.bone.as_str()) else {
                    continue;
                };
                let t = Vec3::from_array(target.position);
                let s = Vec3::from_array(target.scale);
                if !t.is_finite() || !s.is_finite() {
                    return Err(error());
                }
                targets.push((
                    slot,
                    node,
                    Trs {
                        r: quaternion(target.rotation).ok_or_else(error)?,
                        t,
                        s,
                    },
                ));
            }
            if targets.is_empty() {
                continue;
            }
            let mut samples = Vec::new();
            for sample in def.samples {
                if sample.offsets.iter().flatten().any(|f| !f.is_finite()) {
                    return Err(error());
                }
                let offsets = targets
                    .iter()
                    .map(|&(slot, _, _)| sample.offsets.get(slot).copied().ok_or_else(error))
                    .collect::<Result<_, _>>()?;
                samples.push((quaternion(sample.rotation).ok_or_else(error)?, offsets));
            }
            solvers.push(Corrective {
                driver,
                epsilon: def.epsilon,
                targets: targets
                    .into_iter()
                    .map(|(_, node, pose)| (node, pose))
                    .collect(),
                samples,
            });
        }
        Ok(solvers)
    }
}

impl Corrective {
    pub fn apply(&self, pose: &mut [Trs]) {
        let raw_q = pose[self.driver].r;
        let q_len_sq = raw_q.length_squared();
        if !raw_q.is_finite() || !q_len_sq.is_finite() || q_len_sq < 1e-8 {
            return;
        }
        let q = raw_q / q_len_sq.sqrt();
        let mut combined = vec![[0f64; 9]; self.targets.len()];
        let mut nearest = f64::INFINITY;
        for (center, weights) in &self.samples {
            let distance = 2. * f64::from(q.dot(*center).abs().clamp(0., 1.)).acos();
            nearest = nearest.min(distance);
            let influence = (-self.epsilon * distance * distance).exp();
            for (out, weights) in combined.iter_mut().zip(weights) {
                for (value, &weight) in out.iter_mut().zip(weights) {
                    *value += influence * f64::from(weight);
                }
            }
        }
        // Fade RBF output smoothly when the driver moves well outside all authored samples
        // so out-of-distribution dance poses never extrapolate extreme bone crushes.
        // Clamps sit safely above every authored sample (max authored: 2.20 rad, 7.33 cm,
        // scale 0.10..1.73) while still guarding against negative scales (e.g. Wrist -0.18).
        let envelope = if nearest > 1.35 {
            (-((nearest - 1.35) * 1.8).powi(2)).exp()
        } else {
            1.0_f64
        };
        for (&(node, rest), offset) in self.targets.iter().zip(combined) {
            let [rx, ry, rz, x, y, z, sx, sy, sz] =
                offset.map(|f| if f.is_finite() { (f * envelope).clamp(-10.0, 10.0) as f32 } else { 0.0 });
            let angle = Vec3::new(rx, ry, rz).clamp_length_max(2.35);
            let shift = Vec3::new(x, y, z).clamp_length_max(0.085);
            let lo = (rest.s * 0.08).max(Vec3::splat(0.05));
            let hi = (rest.s * 1.85).max(lo);
            let scale = (rest.s + Vec3::new(sx, sy, sz)).clamp(lo, hi);
            pose[node] = Trs {
                r: if angle.length_squared() < 1e-6 {
                    rest.r
                } else {
                    (rest.r * Quat::from_scaled_axis(angle)).normalize()
                },
                t: rest.t + shift,
                s: scale,
            };
        }
    }
}
