use crate::{Activity, Companion, HairColor, Outfit, Reaction, Target, Zone};
use eframe::egui::Color32;
use glam::Vec3;
use serde_json::Value;
use std::collections::HashMap;
use std::f32::consts::TAU;

pub fn extras(raw: &gltf::json::Extras) -> Result<Value, String> {
    raw.as_ref()
        .map(|v| serde_json::from_str(v.get()).map_err(|e| e.to_string()))
        .unwrap_or(Ok(Value::Null))
}
#[derive(Default, Clone, Copy, PartialEq, Debug)]
pub enum Role {
    #[default]
    Plain,
    Skirt,
    Stockings,
    Skin,
    Hair,
    Garment,
}
#[derive(Default, Clone)]
pub struct Tags {
    pub fit_to_skin: bool,
    pub role: Role,
    pub outfits: Option<Vec<String>>,
    pub hairstyles: Option<Vec<String>>,
}
impl Tags {
    pub fn visible(&self, s: &Companion) -> bool {
        self.outfits.as_ref().is_none_or(|list| {
            list.iter()
                .any(|v| v == s.outfit_id() || (s.legacy && Outfit::parse(v) == Some(s.outfit)))
        }) && self
            .hairstyles
            .as_ref()
            .is_none_or(|list| list.contains(&s.hairstyle))
    }
    pub fn parse(layers: [&Value; 3]) -> Result<Self, String> {
        let mut out = Self::default();
        for layer in layers {
            let Some(tags) = layer.get("openanimates") else {
                continue;
            };
            if let Some(flag) = tags.get("fitToSkin") {
                out.fit_to_skin = flag.as_bool().ok_or("fitToSkin должен быть логическим значением")?;
            }
            if let Some(role) = tags.get("role") {
                out.role = match role.as_str() {
                    Some("skirt") => Role::Skirt,
                    Some("stockings") => Role::Stockings,
                    Some("skin") => Role::Skin,
                    Some("hair") => Role::Hair,
                    Some("garment") => Role::Garment,
                    _ => return Err("Неизвестная роль материала или меша".into()),
                };
            }
            for (key, field) in [
                ("outfits", &mut out.outfits),
                ("hairstyles", &mut out.hairstyles),
            ] {
                if let Some(list) = tags.get(key) {
                    *field = Some(
                        list.as_array()
                            .ok_or("outfits должен быть массивом")?
                            .iter()
                            .map(|v| {
                                v.as_str()
                                    .filter(|s| !s.trim().is_empty())
                                    .map(str::to_owned)
                                    .ok_or_else(|| format!("Некорректный ID в extras.{key}"))
                            })
                            .collect::<Result<_, _>>()?,
                    );
                }
            }
        }
        Ok(out)
    }
}
pub fn hair_tint(color: HairColor, alpha: u8) -> Color32 {
    let [r, g, b] = match color {
        HairColor::Default => [235, 238, 244],
        HairColor::Blond => [255, 226, 171],
        HairColor::DarkGreen => [65, 124, 83],
        HairColor::AcidGreen => [165, 255, 60],
        HairColor::Purple => [191, 132, 232],
        HairColor::Pink => [255, 157, 199],
    };
    Color32::from_rgba_unmultiplied(r, g, b, alpha)
}
pub struct Expression {
    pub name: String,
    pub channels: Vec<usize>,
}
impl Expression {
    pub(super) fn named(mesh: &Value, count: usize) -> Vec<Self> {
        mesh["targetNames"]
            .as_array()
            .into_iter()
            .flatten()
            .take(count)
            .enumerate()
            .filter_map(|(i, v)| {
                let name = v.as_str()?.trim();
                (!name.is_empty()).then(|| Self {
                    name: name.to_owned(),
                    channels: vec![i],
                })
            })
            .collect()
    }
    pub fn parse(mesh: &Value, count: usize) -> Result<Vec<Self>, String> {
        let Some(map) = mesh.pointer("/openanimates/expressions") else {
            return Ok(vec![]);
        };
        let mut out = vec![];
        for (name, entry) in map.as_object().ok_or("expressions должен быть объектом")?
        {
            let entries = entry
                .as_array()
                .map(Vec::as_slice)
                .unwrap_or(std::slice::from_ref(entry));
            let mut channels = vec![];
            for v in entries {
                let idx = if let Some(s) = v.as_str() {
                    mesh["targetNames"]
                        .as_array()
                        .and_then(|a| a.iter().position(|v| v.as_str() == Some(s)))
                } else {
                    v.as_u64().and_then(|i| usize::try_from(i).ok())
                };
                channels.push(
                    idx.filter(|&i| i < count)
                        .ok_or_else(|| format!("Неизвестный morph target в {name}: {v}"))?,
                );
            }
            out.push(Self {
                name: name.clone(),
                channels,
            });
        }
        Ok(out)
    }
    pub(super) fn strength_for(name: &str, s: &Companion, gaze: Vec3) -> f32 {
        let low = name.to_ascii_lowercase();
        let key = low.as_str();
        let r = s.reaction();
        let lift = matches!(s.activity(), Activity::Lift(_));
        if r == Reaction::Embarrassed {
            let recent_effect = s.events().iter().rev()
                .take_while(|e| s.now().saturating_sub(e.ms) < 900)
                .find(|e| e.kind == "interaction_effect Embarrassed")
                .map_or(0., |e| {
                    let age = s.now().saturating_sub(e.ms) as f32;
                    (age / 140.).min(1.) * ((900. - age) / 270.).min(1.)
                });
            let t = s
                .back_recoil()
                .max(recent_effect)
                .max((s.reaction_age_ms() as f32 / 180.).clamp(0., 1.));
            let facial = match key {
                "blush" | "embarrassed" => 0.65 * t,
                "blink" | "blinkleft" | "eyeblinkleft" => 0.51 * t * t,
                "blinkright" | "eyeblinkright" => 0.45 * t * t,
                "browinnerup" => 0.18 * t,
                "mouthsmileleft" | "mouthsmileright" => 0.09 * t,
                "ih" => 0.09 * t,
                "eyelookdownleft" | "eyelookdownright" => 0.27 * t,
                _ => 0.,
            };
            if facial > 0. || key == "blush" {
                return facial;
            }
        }
        let warmth = (s.affection * 2.5).min(1.);
        let warmth = warmth * warmth * (3. - 2. * warmth);
        let pet = match key {
            "blink" | "blinkleft" | "blinkright" | "eyeblinkleft" | "eyeblinkright" => 1.0 * warmth,
            "eyesquintleft" | "eyesquintright" => 0.35 * warmth,
            "mouthsmileleft" | "mouthsmileright" => 0.42 * warmth,
            "blush" => 0.65 * s.affection,
            "happy" => 0.7 * warmth,
            "ih" => 0.16 * warmth,
            _ => 0.,
        };
        let other: f32 = match key {
            "blink" | "blinkleft" | "blinkright" | "eyeblinkleft" | "eyeblinkright"
                if r == Reaction::Happy => 0.85,
            "blink" | "blinkleft" | "blinkright" | "eyeblinkleft" | "eyeblinkright"
                if s.head_impact.angle > 0. => (s.head_impact.angle * 5.).min(0.96),
            "blink" | "blinkleft" | "blinkright" | "eyeblinkleft" | "eyeblinkright"
                if lift => 0.35,
            "happy" | "mouthsmileleft" | "mouthsmileright" if r == Reaction::Happy => 0.7,
            "angry" | "browdownleft" | "browdownright" if lift || matches!(r, Reaction::Irritated | Reaction::BrokeFree) => 0.78,
            "nosesneerleft" | "nosesneerright" if lift || matches!(r, Reaction::Irritated | Reaction::HammerComplaint) => 0.48,
            "mouthfrownleft" | "mouthfrownright" if lift || matches!(r, Reaction::Irritated | Reaction::BrokeFree) => 0.52,
            "angry" | "browdownleft" | "browdownright" if r == Reaction::HammerComplaint => (s.head_impact.angle.abs() * 3.).clamp(0.45, 0.85),
            "sad" | "mouthfrownleft" | "mouthfrownright" if r == Reaction::Frustrated => 0.68,
            "browinnerup" if r == Reaction::Frustrated => 0.62,
            "eyelookdownleft" | "eyelookdownright" if r == Reaction::Frustrated => 0.38,
            "surprised" | "eyewideleft" | "eyewideright" if matches!(r, Reaction::BrokeFree | Reaction::Puzzled) => 0.65,
            "oh" if matches!(r, Reaction::Puzzled | Reaction::BrokeFree) => 0.24,
            "ih" if r == Reaction::Happy => 0.16,
            "aa" if r == Reaction::HammerComplaint => s.head_impact.angle.clamp(0., 0.32),
            "lookleft" | "eyelookoutleft" | "eyelookinright" => gaze.x.max(0.),
            "lookright" | "eyelookinleft" | "eyelookoutright" => (-gaze.x).max(0.),
            "lookup" | "eyelookupleft" | "eyelookupright" => gaze.y.max(0.),
            "lookdown" | "eyelookdownleft" | "eyelookdownright" => (-gaze.y).max(0.),
            _ => 0.,
        };
        other.max(pet)
    }
}
#[derive(Default)]
pub struct Cloth {
    faces: Vec<Option<Target>>,
    vertices: Vec<Vertex>,
    anchors: Vec<(Target, usize)>,
    hem: Vec<(f32, usize, f32)>,
    stretch_edges: Vec<[usize; 2]>,
}

#[derive(Clone, Copy)]
pub(super) struct LegContact {
    pub start: Vec3,
    pub end: Vec3,
    pub start_radius: f32,
    pub end_radius: f32,
}

impl LegContact {
    /// Signed distance from `point` to the surface: negative inside.
    pub fn clearance(self, point: Vec3) -> f32 {
        let axis = self.end - self.start;
        let t = ((point - self.start).dot(axis) / axis.length_squared().max(1e-10)).clamp(0., 1.);
        (point - self.start - axis * t).length()
            - (self.start_radius + (self.end_radius - self.start_radius) * t)
    }

    pub fn separate(self, point: Vec3, previous: Vec3, gap: f32) -> Vec3 {
        let axis = self.end - self.start;
        let at = |p: Vec3| ((p - self.start).dot(axis) / axis.length_squared().max(1e-10)).clamp(0., 1.);
        let t = at(point);
        let center = self.start + axis * t;
        let dir = point - center;
        let width = self.start_radius + (self.end_radius - self.start_radius) * t + gap;
        if dir.length_squared() >= width * width { return point; }
        let before = previous - (self.start + axis * at(previous));
        let normal = dir.try_normalize().filter(|n| n.dot(before) >= 0.)
            .or_else(|| before.try_normalize()).unwrap_or(Vec3::Z);
        center + normal * width
    }

    pub fn constrain(self, original: Vec3, point: Vec3) -> Vec3 {
        let axis = self.end - self.start;
        let sample = |p: Vec3| {
            let t = ((p - self.start).dot(axis) / axis.length_squared().max(1e-8)).clamp(0., 1.);
            (p - self.start - axis * t, self.start_radius + (self.end_radius - self.start_radius) * t)
        };
        let (before, old_radius) = sample(original);
        // Keep the authored fit where the stocking already sits closer than the collider.
        let clearance = (before.length() - old_radius).min(0.);
        let stride = (point - original) * 0.25;
        let mut current = original;
        for _ in 0..4 {
            let next = current + stride;
            let (radial, radius) = sample(next);
            let limit = (radius + clearance).max(0.002);
            current = if radial.length() < limit {
                let last = sample(current).0;
                let normal = radial.try_normalize().filter(|v| v.dot(last) > 0.)
                    .or_else(|| last.try_normalize()).unwrap_or(Vec3::Z);
                next - radial + normal * limit
            } else {
                next
            };
        }
        current
    }
}

#[derive(Default, Clone, Copy)]
struct Vertex {
    angle: f32,
    weight: f32,
    left: bool,
}
fn angle(p: Vec3, center: Vec3) -> f32 {
    (p.z - center.z).atan2(p.x - center.x).rem_euclid(TAU)
}
fn sector(a: f32, n: u8) -> u8 {
    ((a / TAU * n as f32) as u8).min(n - 1)
}

// Weld UV seams in bind space and exclude small disconnected ornaments.
fn skirt_component(rest: &[Vec3], indices: &[u32]) -> Vec<bool> {
    fn root(parent: &mut [usize], mut i: usize) -> usize {
        while parent[i] != i {
            parent[i] = parent[parent[i]];
            i = parent[i];
        }
        i
    }
    let mut parents: Vec<_> = (0..rest.len()).collect();
    let mut welded = HashMap::new();
    for &idx in indices {
        let i = idx as usize;
        let key = rest[i].to_array().map(|v| (v * 100_000.).round() as i32);
        if let Some(&other) = welded.get(&key) {
            let a = root(&mut parents, i);
            let b = root(&mut parents, other);
            parents[a] = b;
        } else {
            welded.insert(key, i);
        }
    }
    for t in indices.chunks_exact(3) {
        let a = root(&mut parents, t[0] as usize);
        for &i in &t[1..] {
            let b = root(&mut parents, i as usize);
            parents[b] = a;
        }
    }
    let mut areas = HashMap::<usize, f32>::new();
    for t in indices.chunks_exact(3) {
        let [a, b, c] = [t[0], t[1], t[2]].map(|i| rest[i as usize]);
        *areas.entry(root(&mut parents, t[0] as usize)).or_default() +=
            (b - a).cross(c - a).length();
    }
    let max = areas.values().copied().fold(0., f32::max);
    (0..rest.len())
        .map(|i| {
            areas
                .get(&root(&mut parents, i))
                .is_some_and(|a| *a >= max * 0.18)
        })
        .collect()
}
pub fn lift_uses_hand(zone: Zone, sign: f32) -> bool {
    match zone {
        Zone::Center => true,
        Zone::Left => sign < 0.,
        Zone::Right => sign > 0.,
    }
}

impl Cloth {
    pub fn bind(role: Role, rest: &[Vec3], indices: &[u32], feet: [Vec3; 2], paint: Option<&[bool]>, scale: f32) -> Self {
        if !matches!(role, Role::Skirt | Role::Stockings) || indices.is_empty() {
            return Self::default();
        }
        let used = if role == Role::Skirt {
            if let Some(mask) = paint {
                // On combined meshes (e.g. VRM cloth containing both sweater and skirt), restrict
                // component detection to triangles touched by the skirt paint mask so another
                // garment island never crowds out the skirt.
                let filtered: Vec<u32> = indices
                    .chunks_exact(3)
                    .filter(|t| t.iter().any(|&i| mask.get(i as usize).copied().unwrap_or(false)))
                    .flatten()
                    .copied()
                    .collect();
                if filtered.is_empty() {
                    skirt_component(rest, indices)
                } else {
                    skirt_component(rest, &filtered)
                }
            } else {
                skirt_component(rest, indices)
            }
        } else {
            let mut used = vec![false; rest.len()];
            for &i in indices {
                used[i as usize] = true;
            }
            used
        };
        let mut lo = Vec3::splat(f32::INFINITY);
        let mut hi = Vec3::splat(f32::NEG_INFINITY);
        for (&p, &active) in rest.iter().zip(&used) {
            if active {
                lo = lo.min(p);
                hi = hi.max(p);
            }
        }
        let center = (lo + hi) * 0.5;
        let height = (hi.y - lo.y).max(1e-5);
        let mid = (feet[0].x + feet[1].x) * 0.5;
        let dir = (feet[0].x - feet[1].x).signum();
        let side = |p: Vec3| (p.x - mid) * dir >= 0.;
        let mut edges = [f32::INFINITY; 24];
        let mut tops = [f32::NEG_INFINITY; 24];
        for (i, (&p, &u)) in rest.iter().zip(&used).enumerate() {
            if u && paint.is_none_or(|m| m[i]) {
                let k = sector(angle(p, center), 24) as usize;
                edges[k] = edges[k].min(p.y);
                tops[k] = tops[k].max(p.y);
            }
        }
        let mut cloth = Self::default();
        for (i, (&p, &u)) in rest.iter().zip(&used).enumerate() {
            let a = angle(p, center);
            let edge = edges[sector(a, 24) as usize];
            let w = if u && edge.is_finite() && paint.is_none_or(|m| m[i]) {
                (1. - (p.y - edge).max(0.) / (height * 0.8))
                    .clamp(0., 1.)
                    .powi(2)
            } else {
                0.
            };
            cloth.vertices.push(Vertex {
                angle: a,
                weight: w,
                left: side(p),
            });
        }
        let mut selected = HashMap::<Target, (usize, f32)>::new();
        for t in indices.chunks_exact(3) {
            let ids = [t[0], t[1], t[2]].map(|i| i as usize);
            let p = (rest[ids[0]] + rest[ids[1]] + rest[ids[2]]) / 3.;
            let (target, i) = if role == Role::Skirt {
                let i = *ids
                    .iter()
                    .max_by(|&&a, &&b| {
                        cloth.vertices[a]
                            .weight
                            .total_cmp(&cloth.vertices[b].weight)
                    })
                    .unwrap();
                let k = sector(cloth.vertices[i].angle, 24);
                let edge = edges[k as usize];
                let reach = ((tops[k as usize] - edge) * 0.38).clamp(0.035 * scale, 0.08 * scale);
                if cloth.vertices[i].weight <= 0. || !used[i] || rest[i].y > edge + reach {
                    cloth.faces.push(None);
                    continue;
                }
                (Target::Hem(k), i)
            } else {
                let left = side(p);
                let row = (((p.y - lo.y) / height * 8.) as u8).min(7);
                let col = sector(angle(p, feet[usize::from(!left)]), 16);
                let i = *ids
                    .iter()
                    .min_by(|&&a, &&b| {
                        rest[a]
                            .distance_squared(p)
                            .total_cmp(&rest[b].distance_squared(p))
                    })
                    .unwrap();
                (Target::Stocking { left, row, col }, i)
            };
            let score = match target {
                Target::Hem(k) => {
                    rest[i].y
                        + (cloth.vertices[i].angle - (k as f32 + 0.5) * TAU / 24.).abs() * 0.01
                }
                _ => rest[i].distance_squared(p),
            };
            let entry = selected.entry(target).or_insert((i, score));
            if score < entry.1 {
                *entry = (i, score);
            }
            cloth.faces.push(Some(target));
        }
        cloth.anchors = selected.into_iter().map(|(t, (i, _))| (t, i)).collect();
        cloth.anchors.sort_by_key(|(t, _)| match t {
            Target::Hem(k) => *k as usize,
            Target::Stocking { left, row, col } => {
                24 + usize::from(*left) * 128 + *row as usize * 16 + *col as usize
            }
            _ => 0,
        });
        if role == Role::Skirt {
            cloth.hem = cloth
                .anchors
                .iter()
                .map(|&(_, i)| (cloth.vertices[i].angle, i, cloth.vertices[i].weight))
                .collect();
            for triangle in indices.chunks_exact(3) {
                let [a, b, c] = [triangle[0], triangle[1], triangle[2]].map(|i| i as usize);
                for [a, b] in [[a, b], [b, c], [c, a]] {
                    if a != b && used[a] && used[b] {
                        cloth.stretch_edges.push([a.min(b), a.max(b)]);
                    }
                }
            }
            // Duplicated vertices at UV seams must move together.
            let mut seams = HashMap::new();
            for (i, (&p, &active)) in rest.iter().zip(&used).enumerate() {
                if active {
                    let key = p.to_array().map(|v| (v * 100_000.).round() as i32);
                    if let Some(j) = seams.insert(key, i) {
                        cloth.stretch_edges.push([j, i]);
                    }
                }
            }
            cloth.stretch_edges.sort_unstable();
            cloth.stretch_edges.dedup();
        }
        cloth
    }
    pub fn lift_grips(
        &self,
        zone: Zone,
        sign: f32,
        amount: f32,
    ) -> impl Iterator<Item = (f32, usize, Vec3)> + '_ {
        let active = lift_uses_hand(zone, sign);
        let direction = match zone {
            Zone::Center => TAU * 0.25,
            Zone::Left => TAU * 0.5 - 0.35,
            Zone::Right => 0.35,
        };
        let grip = match zone {
            Zone::Center => direction - sign * 0.34,
            Zone::Left | Zone::Right => direction,
        };
        let displacement = Vec3::new(direction.cos() * 0.05, 0.24, 0.09);
        self.hem
            .iter()
            .filter(move |_| active)
            .map(move |&(a, i, w)| {
                (
                    (a - grip).cos(),
                    i,
                    displacement * (a - direction).cos().max(0.).powi(3) * amount * w,
                )
            })
            .filter(|(score, _, _)| *score > 0.1)
    }
    pub fn targets(&self) -> impl Iterator<Item = Target> + '_ {
        self.anchors.iter().map(|(t, _)| *t)
    }
    pub fn target(&self, face: usize) -> Option<Target> {
        self.faces.get(face).copied().flatten()
    }
    pub fn anchor_index(&self, target: Target) -> Option<usize> {
        self.anchors.iter().find_map(|&(kind, i)| (kind == target).then_some(i))
    }
    /// Broad, smooth hem grip around `target` so lifting a skirt with the pointer raises a
    /// natural fabric fold across neighbouring hem sectors rather than pulling a single sharp spike.
    pub fn hem_grab_targets(&self, target: Target) -> Vec<(usize, f32)> {
        let Some(grip) = self.anchor_index(target) else {
            return Vec::new();
        };
        if !matches!(target, Target::Hem(_)) {
            return vec![(grip, 1.0)];
        }
        let grip_angle = self.vertices[grip].angle;
        let mut out = Vec::new();
        for &(a, idx, _) in &self.hem {
            if idx == grip {
                out.push((idx, 1.0));
                continue;
            }
            let c = (a - grip_angle).cos();
            if c > 0.35 {
                let t = ((c - 0.35) / 0.65).clamp(0.0, 1.0);
                let w = t * t * (3.0 - 2.0 * t);
                if w > 0.05 {
                    out.push((idx, w));
                }
            }
        }
        if out.is_empty() {
            out.push((grip, 1.0));
        }
        out
    }
    pub fn append_anchors(&self, points: &[Vec3], state: &Companion, anchors: &mut Vec<(Target, Vec3)>) {
        anchors.extend(self.anchors.iter()
            .filter(|(target, _)| state.permits_target(*target) && !state.torn(*target))
            .map(|&(target, i)| (target, points[i])));
    }
    pub fn animate(
        &self,
        points: &mut [Vec3],
        state: &Companion,
        reach: Option<(Target, Vec3)>,
        anchors: &mut Vec<(Target, Vec3)>,
        colliders: &[LegContact],
    ) {
        if self.vertices.is_empty() || !self.targets().any(|t| state.permits_target(t)) {
            return;
        }
        let drag = reach.and_then(|(t, goal)| {
            self.anchors
                .iter()
                .find(|(a, _)| *a == t)
                .map(|&(_, i)| (t, i, points[i], goal))
        });
        let hem = matches!(self.anchors.first(), Some((Target::Hem(_), _)));
        let hem_constraints = match drag {
            Some((Target::Hem(_), grip, _, _)) => {
                let lengths: Vec<_> = self.stretch_edges.iter()
                    .map(|&[a, b]| points[a].distance(points[b]) * 1.02)
                    .collect();
                Some((grip, lengths))
            }
            _ => None,
        };
        let active = drag.is_some() || (hem && matches!(state.activity(), Activity::Lift(_)));
        let originals = active.then(|| points.to_vec());
        for (index, (&v, p)) in self.vertices.iter().zip(points.iter_mut()).enumerate() {
            if let Some((Target::Hem(_), grip, origin, goal)) = drag {
                let w = if index == grip {
                    1.
                } else {
                    (v.angle - self.vertices[grip].angle).cos().max(0.).powi(5) * v.weight
                };
                *p += (goal - origin)
                    .clamp(Vec3::new(-0.09, 0., -0.08), Vec3::new(0.09, 0.28, 0.16))
                    * w;
            } else if let Some((Target::Stocking { left, .. }, _, origin, goal)) = drag {
                if v.left == left {
                    let w = (1. - p.distance(origin) / 0.16).clamp(0., 1.).powi(2);
                    *p += (goal - origin).clamp_length_max(0.095) * w;
                }
            } else if let Activity::Lift(z) = state.activity() {
                if hem {
                    let a = match z {
                        Zone::Center => TAU * 0.25,
                        Zone::Left => TAU * 0.5 - 0.35,
                        Zone::Right => 0.35,
                    };
                    let w = (v.angle - a).cos().max(0.).powi(3) * v.weight * state.lift_amount();
                    *p += Vec3::new(a.cos() * 0.05, 0.24, 0.09) * w;
                }
            }
        }
        let resolve_contact = |points: &mut [Vec3]| {
            if let Some(originals) = &originals {
                for (p, &before) in points.iter_mut().zip(originals) {
                    if p.distance_squared(before) <= 1e-12 {
                        continue;
                    }
                    for collider in colliders {
                        *p = collider.constrain(before, *p);
                    }
                    if hem {
                        p.y = p.y.max(before.y);
                    }
                }
            }
        };
        if let Some((grip, lengths)) = hem_constraints {
            for _ in 0..8 {
                for (&[a, b], limit) in self.stretch_edges.iter().zip(lengths.iter().copied()) {
                    let delta = points[b] - points[a];
                    let squared = delta.length_squared();
                    if squared <= limit * limit {
                        continue;
                    }
                    let a_weight = self.vertices[a].weight * f32::from(a != grip);
                    let b_weight = self.vertices[b].weight * f32::from(b != grip);
                    let total = a_weight + b_weight;
                    if total > 0. {
                        let correction = delta * ((1. - limit / squared.sqrt()) / total);
                        points[a] += correction * a_weight;
                        points[b] -= correction * b_weight;
                    }
                }
                resolve_contact(points);
            }
        } else {
            resolve_contact(points);
        }
        self.append_anchors(points, state, anchors);
    }
}
