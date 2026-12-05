//! AniNylon's fabric solver, ported from the owner's Animates Linux implementation.
use glam::{Mat3, Mat4, Vec2, Vec3};
use std::{
    cmp::Ordering,
    collections::{BinaryHeap, HashMap},
    sync::Arc,
};

const LEVELS: usize = 2;
const KEEP: f32 = 0.05;
const REACH: f32 = 0.075;
const SIDE_REACH: f32 = 0.060;
const EDGE_GRAB: f32 = 0.009;
const MAX_PULL: f32 = 0.045;
const FOLLOW: f32 = 12.;
const RETURN: f32 = 18.;
const LANDED: f32 = 0.002;
const TEAR_STRAIN: f32 = 0.52;
const RIP_STEP: f32 = 0.0025;
const PITCH: f32 = 0.0032;
const THREAD: f32 = 0.42;
const RUN_SPEED: f32 = 0.35;

fn inv(a: f32, b: f32, x: f32) -> f32 {
    ((x - a) / (b - a)).clamp(0., 1.)
}
fn smooth(t: f32) -> f32 {
    t * t * (3. - 2. * t)
}
fn hash(a: f32, b: f32) -> f32 {
    ((a * 12.9898 + b * 78.233).sin() * 43758.5453).rem_euclid(1.)
}
fn noise(x: f32, y: f32) -> f32 {
    let (a, b) = (x.floor(), y.floor());
    let (s, t) = (smooth(x - a), smooth(y - b));
    let low = hash(a, b) * (1. - s) + hash(a + 1., b) * s;
    let high = hash(a, b + 1.) * (1. - s) + hash(a + 1., b + 1.) * s;
    low * (1. - t) + high * t
}
fn blend(p: [Vec3; 3], w: Vec3) -> Vec3 {
    p[0] * w.x + p[1] * w.y + p[2] * w.z
}
fn quantize(x: f32) -> i32 {
    (x * 1e5).round() as i32
}
type Weights = ([u16; 4], [f32; 4]);

fn mix_weights(a: Weights, b: Weights) -> Weights {
    let mut bones = [(0, 0.); 8];
    let mut used = 0;
    for (joints, weights) in [a, b] {
        for (joint, weight) in joints.into_iter().zip(weights).filter(|&(_, w)| w > 0.) {
            if let Some((_, share)) = bones[..used].iter_mut().find(|(index, _)| *index == joint) {
                *share += weight;
            } else {
                bones[used] = (joint, weight);
                used += 1;
            }
        }
    }
    bones[..used].sort_by(|a, b| b.1.total_cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    let sum: f32 = bones[..4].iter().map(|w| w.1).sum();
    (
        std::array::from_fn(|i| bones[i].0),
        std::array::from_fn(|i| bones[i].1 / sum.max(1e-8)),
    )
}

#[derive(Clone, Copy)]
pub(super) struct Hit {
    pub part: usize,
    pub face: usize,
    pub bary: Vec3,
    pub world: Vec3,
    pub side: bool,
    pub lip: Option<Lip>,
}

#[derive(Clone, Copy)]
pub(super) struct Lip {
    face: usize,
    bary: Vec3,
    direction: Vec3,
    width: f32,
    world: Vec3,
}

#[derive(Clone, Copy)]
pub(super) struct Face {
    pub part: usize,
    pub source: usize,
    pub bary: [Vec3; 3],
    pub mask_uv: [Vec2; 3],
}

#[derive(Clone, Copy)]
pub(super) struct FineFace {
    pub source: usize,
    pub ids: [usize; 3],
    pub bary: [Vec3; 3],
}

#[derive(Clone, Copy)]
enum Parent {
    Corner(usize),
    Midpoint(usize, usize),
}

pub(super) struct Mesh {
    scale: f32,
    vertices: Vec<Vec3>,
    normals: Vec<Vec3>,
    weights: Vec<Weights>,
    uv: Vec<Vec2>,
    parents: Vec<Parent>,
    coarse: Vec<[usize; 3]>,
    pub fine: Vec<FineFace>,
    fine_per_face: usize,
    seams: Vec<(usize, usize)>,
    neighbours: Vec<Vec<usize>>,
    axis: Vec3,
    axis_point: Vec3,
    across: [Vec3; 2],
    two_legs: bool,
    has_midline: bool,
    mid_x: f32,
    side_dir: f32,
    leg_axes: [(Vec3, Vec3); 2],
    low: f32,
    high: f32,
    size: [usize; 2],
    texels_per_uv: Vec2,
    origin: Vec2,
}

impl Mesh {
    pub fn fine_per_face(&self) -> usize {
        self.fine_per_face
    }

    pub fn bind(
        rest: &[Vec3],
        normals: &[Vec3],
        weights: &[Weights],
        uv: &[eframe::egui::Pos2],
        indices: &[u32],
        scale: f32,
        size: [usize; 2],
        feet: [Vec3; 2],
    ) -> Option<Self> {
        if uv.len() != rest.len()
            || indices.is_empty()
            || size.contains(&0)
            || indices.len() / 3 > 32_768
            || scale <= 0.
        {
            return None;
        }
        let mut x_lo = f32::INFINITY;
        let mut x_hi = f32::NEG_INFINITY;
        for &idx in indices {
            let x = rest[idx as usize].x;
            x_lo = x_lo.min(x);
            x_hi = x_hi.max(x);
        }
        let has_midline = (feet[0].x - feet[1].x).abs() > 1e-4;
        let (mid_x, side_dir) = if has_midline {
            ((feet[0].x + feet[1].x) * 0.5, (feet[0].x - feet[1].x).signum())
        } else {
            ((x_lo + x_hi) * 0.5, 1.0)
        };
        let mut face_is_left = Vec::with_capacity(indices.len() / 3);
        let (mut left_clear, mut right_clear) = (0usize, 0usize);
        let mut uv_lo = Vec2::splat(f32::INFINITY);
        let mut uv_hi = Vec2::splat(f32::NEG_INFINITY);
        let mut left_max_u = f32::NEG_INFINITY;
        let mut right_min_u = f32::INFINITY;
        for corners in indices.chunks_exact(3) {
            let ids = [corners[0] as usize, corners[1] as usize, corners[2] as usize];
            let cx = (rest[ids[0]].x + rest[ids[1]].x + rest[ids[2]].x) / 3.0;
            let signed = (cx - mid_x) * side_dir;
            let is_left = signed >= 0.0;
            face_is_left.push(is_left);
            if signed > 0.015 * scale {
                left_clear += 1;
            } else if signed < -0.015 * scale {
                right_clear += 1;
            }
            for i in ids {
                let u = Vec2::new(uv[i].x, uv[i].y);
                uv_lo = uv_lo.min(u);
                uv_hi = uv_hi.max(u);
                if is_left {
                    left_max_u = left_max_u.max(u.x);
                } else {
                    right_min_u = right_min_u.min(u.x);
                }
            }
        }
        let two_legs = left_clear > 0 && right_clear > 0;
        let right_u_shift = if two_legs {
            const GRID: usize = 128;
            let mut grid = vec![0u8; GRID * GRID];
            let uv_span = (uv_hi - uv_lo).max(Vec2::splat(1e-5));
            let to_grid = |u: Vec2| ((u - uv_lo) / uv_span) * (GRID as f32 - 1.0);
            for (corners, &is_left) in indices.chunks_exact(3).zip(&face_is_left) {
                let bit = if is_left { 1u8 } else { 2u8 };
                let [a, b, c] = [corners[0], corners[1], corners[2]]
                    .map(|v| to_grid(Vec2::new(uv[v as usize].x, uv[v as usize].y)));
                let ctr = (a + b + c) / 3.0;
                let gx = (ctr.x.floor() as usize).min(GRID - 1);
                let gy = (ctr.y.floor() as usize).min(GRID - 1);
                grid[gy * GRID + gx] |= bit;
                let ab = b - a;
                let ac = c - a;
                let det = ab.perp_dot(ac);
                if det.abs() < 1e-6 {
                    continue;
                }
                let lo = a.min(b).min(c).floor().max(Vec2::ZERO);
                let hi = a.max(b).max(c).ceil().min(Vec2::splat(GRID as f32));
                for y in (lo.y as usize)..(hi.y as usize) {
                    for x in (lo.x as usize)..(hi.x as usize) {
                        let p = Vec2::new(x as f32 + 0.5, y as f32 + 0.5) - a;
                        let u = p.perp_dot(ac) / det;
                        let v = ab.perp_dot(p) / det;
                        if u >= 0.0 && v >= 0.0 && u + v <= 1.0 {
                            grid[y * GRID + x] |= bit;
                        }
                    }
                }
            }
            let overlap = grid.iter().filter(|&&b| b == 3).count();
            if overlap >= 8 && left_max_u.is_finite() && right_min_u.is_finite() {
                let gutter_u = 12.0 / (size[0] as f32).max(1.0);
                (left_max_u - right_min_u) + gutter_u
            } else {
                0.0
            }
        } else {
            0.0
        };
        let n_tris = indices.len() / 3;
        let levels = if n_tris <= 2500 {
            LEVELS
        } else if n_tris <= 8192 {
            1
        } else {
            0
        };
        let fine_per_face = 1usize << (2 * levels);
        let mut mesh = Self {
            scale,
            vertices: Vec::new(),
            normals: Vec::new(),
            weights: Vec::new(),
            uv: Vec::new(),
            parents: Vec::new(),
            coarse: Vec::new(),
            fine: Vec::new(),
            fine_per_face,
            seams: Vec::new(),
            neighbours: Vec::new(),
            axis: Vec3::Y,
            axis_point: Vec3::ZERO,
            across: [Vec3::X, Vec3::Z],
            two_legs,
            has_midline,
            mid_x,
            side_dir,
            leg_axes: [(Vec3::ZERO, Vec3::Y); 2],
            low: 0.,
            high: 0.,
            size,
            texels_per_uv: Vec2::new(size[0] as f32, size[1] as f32),
            origin: Vec2::ZERO,
        };
        let mut welded = HashMap::new();
        let seam_tol = 0.008 * scale;
        for (source, (corners, &is_left)) in indices.chunks_exact(3).zip(&face_is_left).enumerate() {
            let crosses_center = [corners[0], corners[1], corners[2]]
                .iter()
                .any(|&v| (rest[v as usize].x - mid_x).abs() < seam_tol);
            let u_shift = if !is_left && !crosses_center { right_u_shift } else { 0.0 };
            let ids = [corners[0], corners[1], corners[2]].map(|v| {
                let i = v as usize;
                let p = rest[i];
                let tex = Vec2::new(uv[i].x + u_shift, uv[i].y);
                *welded
                    .entry([p.x, p.y, p.z, tex.x, tex.y].map(quantize))
                    .or_insert_with(|| {
                        let index = mesh.vertices.len();
                        mesh.vertices.push(p);
                        mesh.normals
                            .push(normals.get(i).copied().unwrap_or(Vec3::ZERO));
                        mesh.weights.push(
                            weights
                                .get(i)
                                .copied()
                                .unwrap_or(([0; 4], [1., 0., 0., 0.])),
                        );
                        mesh.uv.push(tex);
                        mesh.parents.push(Parent::Corner(i));
                        index
                    })
            });
            mesh.coarse.push(ids);
            mesh.fine.push(FineFace {
                source,
                ids,
                bary: [Vec3::X, Vec3::Y, Vec3::Z],
            });
        }
        let (least, most) = mesh.uv.iter().fold(
            (Vec2::splat(f32::INFINITY), Vec2::splat(f32::NEG_INFINITY)),
            |(lo, hi), &uv| (lo.min(uv), hi.max(uv)),
        );
        let span_uv = (most - least).max(Vec2::splat(1e-4));
        let mut dims = mesh.texels_per_uv;
        let max_inner = 2040.0_f32;
        if span_uv.x * dims.x > max_inner {
            dims.x = max_inner / span_uv.x;
        }
        if span_uv.y * dims.y > max_inner {
            dims.y = max_inner / span_uv.y;
        }
        mesh.texels_per_uv = dims;
        let origin_px = (least * dims).floor() - Vec2::splat(4.);
        let end_px = (most * dims).ceil() + Vec2::splat(4.);
        mesh.origin = origin_px / dims;
        mesh.size = [
            (end_px.x - origin_px.x).max(1.) as usize,
            (end_px.y - origin_px.y).max(1.) as usize,
        ];
        let bounds = mesh.vertices.iter().fold(
            (Vec3::splat(f32::INFINITY), Vec3::splat(f32::NEG_INFINITY)),
            |(lo, hi), &p| (lo.min(p), hi.max(p)),
        );
        let span = bounds.1 - bounds.0;
        let axis = if span.y >= span.x.max(span.z) {
            1
        } else if span.x >= span.z {
            0
        } else {
            2
        };
        let average = |top: bool| {
            let mut sum = Vec3::ZERO;
            let mut count = 0;
            for &p in &mesh.vertices {
                if if top {
                    p[axis] >= bounds.1[axis] - scale * 0.04
                } else {
                    p[axis] <= bounds.0[axis] + scale * 0.04
                } {
                    sum += p;
                    count += 1;
                }
            }
            sum / count.max(1) as f32
        };
        mesh.axis_point = average(false);
        mesh.axis = (average(true) - mesh.axis_point).try_normalize()?;
        let a = mesh
            .axis
            .cross(if mesh.axis.x.abs() < 0.9 {
                Vec3::X
            } else {
                Vec3::Z
            })
            .normalize();
        mesh.across = [a, mesh.axis.cross(a)];
        mesh.low = f32::INFINITY;
        mesh.high = f32::NEG_INFINITY;
        for &p in &mesh.vertices {
            let height = mesh.height(p);
            mesh.low = mesh.low.min(height);
            mesh.high = mesh.high.max(height);
        }
        if mesh.two_legs {
            let h_span = (mesh.high - mesh.low).max(1e-4);
            let leg_axis = |sign: f32| -> (Vec3, Vec3) {
                let mut lo_sum = Vec3::ZERO;
                let mut lo_cnt = 0usize;
                let mut hi_sum = Vec3::ZERO;
                let mut hi_cnt = 0usize;
                let lo_cut = mesh.low + (0.06 * scale).min(h_span * 0.25);
                let hi_min = mesh.low + h_span * 0.55;
                let hi_max = mesh.low + h_span * 0.72;
                for &p in &mesh.vertices {
                    if (p.x - mesh.mid_x) * mesh.side_dir * sign <= 0.01 * scale {
                        continue;
                    }
                    let h = mesh.height(p);
                    if h <= lo_cut {
                        lo_sum += p;
                        lo_cnt += 1;
                    } else if h >= hi_min && h <= hi_max {
                        hi_sum += p;
                        hi_cnt += 1;
                    }
                }
                if lo_cnt > 0 && hi_cnt > 0 {
                    let p0 = lo_sum / lo_cnt as f32;
                    let p1 = hi_sum / hi_cnt as f32;
                    if let Some(dir) = (p1 - p0).try_normalize() {
                        return (p0, dir);
                    }
                }
                (mesh.axis_point, mesh.axis)
            };
            mesh.leg_axes = [leg_axis(1.0), leg_axis(-1.0)];
        } else {
            mesh.leg_axes = [(mesh.axis_point, mesh.axis); 2];
        }
        for _ in 0..levels {
            let mut midpoints = HashMap::new();
            let faces = std::mem::take(&mut mesh.fine);
            mesh.fine.reserve(faces.len() * 4);
            for FineFace {
                source,
                ids: [a, b, c],
                bary: [x, y, z],
            } in faces
            {
                let mut mid = |a: usize, b: usize| {
                    *midpoints.entry((a.min(b), a.max(b))).or_insert_with(|| {
                        let id = mesh.vertices.len();
                        mesh.vertices
                            .push((mesh.vertices[a] + mesh.vertices[b]) * 0.5);
                        mesh.normals
                            .push((mesh.normals[a] + mesh.normals[b]).normalize_or_zero());
                        mesh.weights
                            .push(mix_weights(mesh.weights[a], mesh.weights[b]));
                        mesh.uv.push((mesh.uv[a] + mesh.uv[b]) * 0.5);
                        mesh.parents.push(Parent::Midpoint(a, b));
                        id
                    })
                };
                let [ab, bc, ca] = [mid(a, b), mid(b, c), mid(c, a)];
                let [xy, yz, zx] = [(x + y) * 0.5, (y + z) * 0.5, (z + x) * 0.5];
                for (ids, bary) in [
                    ([a, ab, ca], [x, xy, zx]),
                    ([ab, b, bc], [xy, y, yz]),
                    ([ca, bc, c], [zx, yz, z]),
                    ([ab, bc, ca], [xy, yz, zx]),
                ] {
                    mesh.fine.push(FineFace { source, ids, bary });
                }
            }
        }
        let mut geometric = vec![Vec3::ZERO; mesh.vertices.len()];
        mesh.neighbours.resize_with(mesh.vertices.len(), Vec::new);
        let mut seams = HashMap::new();
        for (i, &p) in mesh.vertices.iter().enumerate() {
            let root = *seams.entry(p.to_array().map(quantize)).or_insert(i);
            if root != i {
                mesh.seams.push((root, i));
                mesh.neighbours[root].push(i);
                mesh.neighbours[i].push(root);
            }
        }
        for f in &mesh.fine {
            let [a, b, c] = f.ids;
            let [p, q, r] = f.ids.map(|i| mesh.vertices[i]);
            let n = (q - p).cross(r - p);
            for [i, j] in [[a, b], [b, c], [c, a]] {
                geometric[i] += n;
                if i != j && !mesh.neighbours[i].contains(&j) {
                    mesh.neighbours[i].push(j);
                    mesh.neighbours[j].push(i);
                }
            }
        }
        for &(root, copy) in &mesh.seams {
            let n = geometric[copy];
            geometric[root] += n;
        }
        for &(root, copy) in &mesh.seams {
            geometric[copy] = geometric[root];
        }
        for (n, fallback) in mesh.normals.iter_mut().zip(geometric) {
            *n = n
                .try_normalize()
                .unwrap_or_else(|| fallback.normalize_or_zero());
        }
        Some(mesh)
    }

    pub fn face_mask_uv(&self, source: usize, bary: [Vec3; 3]) -> [Vec2; 3] {
        let c = self.coarse[source].map(|i| self.uv[i]);
        bary.map(|w| c[0] * w.x + c[1] * w.y + c[2] * w.z)
    }

    pub fn leg_side(&self, p: Vec3) -> Option<f32> {
        if !self.two_legs {
            return None;
        }
        Some(if (p.x - self.mid_x) * self.side_dir >= 0.0 {
            1.0
        } else {
            -1.0
        })
    }

    pub fn mid_x(&self) -> f32 {
        self.mid_x
    }

    pub fn side_dir(&self) -> f32 {
        self.side_dir
    }

    fn leg_axis_for(&self, p: Vec3) -> (Vec3, Vec3) {
        if !self.two_legs {
            return (self.axis_point, self.axis);
        }
        if (p.x - self.mid_x) * self.side_dir >= 0.0 {
            self.leg_axes[0]
        } else {
            self.leg_axes[1]
        }
    }

    fn geodesic_within(&self, seeds: &[usize], limit: f32) -> Vec<bool> {
        let mut distances = vec![f32::INFINITY; self.vertices.len()];
        let mut reached = vec![false; self.vertices.len()];
        let mut queue = BinaryHeap::new();
        for &seed in seeds {
            if seed < self.vertices.len() && distances[seed] > 0.0 {
                distances[seed] = 0.0;
                queue.push(Distance(0.0, seed));
            }
        }
        while let Some(Distance(d, i)) = queue.pop() {
            if d > distances[i] {
                continue;
            }
            reached[i] = true;
            let p = self.vertices[i];
            for &v in &self.neighbours[i] {
                let next = d + p.distance(self.vertices[v]);
                if next <= limit && next < distances[v] {
                    distances[v] = next;
                    queue.push(Distance(next, v));
                }
            }
        }
        reached
    }

    fn height(&self, p: Vec3) -> f32 {
        (p - self.axis_point).dot(self.axis)
    }
    fn free(&self, p: Vec3, margin: f32) -> f32 {
        let y = self.height(p);
        let low = self.low + KEEP * self.scale;
        let high = self.high - KEEP * self.scale;
        inv(low, low + margin * self.scale, y) * inv(high, high - margin * self.scale, y)
    }

    fn posed(&self, corners: &[Vec3]) -> Vec<Vec3> {
        let mut out: Vec<Vec3> = Vec::with_capacity(self.parents.len());
        for &parent in &self.parents {
            out.push(match parent {
                Parent::Corner(i) => corners[i],
                Parent::Midpoint(a, b) => (out[a] + out[b]) * 0.5,
            });
        }
        out
    }

    fn skin(&self, vertex: usize, palette: &[Mat4], from_rest: Mat3) -> Mat3 {
        let (joints, weights) = self.weights[vertex];
        let mut matrix = Mat3::ZERO;
        for (joint, weight) in joints
            .into_iter()
            .zip(weights)
            .filter(|&(_, weight)| weight > 0.)
        {
            matrix += Mat3::from_mat4(palette[joint as usize]) * weight;
        }
        matrix * from_rest
    }

    pub fn normals(&self, points: &[Vec3]) -> Vec<Vec3> {
        let mut out = vec![Vec3::ZERO; points.len()];
        for face in &self.fine {
            let [a, b, c] = face.ids.map(|i| points[i]);
            let n = (b - a).cross(c - a);
            for i in face.ids {
                out[i] += n;
            }
        }
        for n in &mut out {
            *n = n.normalize_or_zero();
        }
        out
    }

    fn rung(&self, p: Vec3) -> (bool, f32) {
        let local = p / self.scale;
        let height = self.height(p) / self.scale;
        let position = (height
            + 0.0012
                * noise(
                    local.dot(self.across[0]) * 260. + height * 40.,
                    local.dot(self.across[1]) * 260.,
                ))
            / PITCH;
        let row = position.floor();
        (position - row < THREAD, row)
    }
}

#[derive(Clone, Copy, Default)]
struct Texel {
    point: Vec3,
    face_plus_one: usize,
    interior: bool,
}

pub(super) struct Mask {
    pub size: [usize; 2],
    pub origin: Vec2,
    pub texels_per_uv: Vec2,
    pub pixels: Vec<[u8; 2]>,
}

impl Mask {
    pub fn cover(&self, uv: Vec2) -> u8 {
        self.index(uv).map_or(255, |i| self.pixels[i][0])
    }

    fn index(&self, uv: Vec2) -> Option<usize> {
        let p = (uv - self.origin) * self.texels_per_uv;
        (p.x >= 0. && p.x < self.size[0] as f32 && p.y >= 0. && p.y < self.size[1] as f32)
            .then(|| p.y as usize * self.size[0] + p.x as usize)
    }
}

struct Chart {
    mask: Arc<Mask>,
    texels: Vec<Texel>,
    tiles: HashMap<[i32; 3], Vec<usize>>,
}

impl Chart {
    fn new(mesh: &Mesh) -> Self {
        let [width, height] = mesh.size;
        let mut texels = vec![Texel::default(); width * height];
        let dims = mesh.texels_per_uv;
        for (face, &ids) in mesh.coarse.iter().enumerate() {
            let [a, b, c] = ids.map(|i| (mesh.uv[i] - mesh.origin) * dims);
            let lo = (a.min(b).min(c) - Vec2::splat(2.)).floor();
            let hi = (a.max(b).max(c) + Vec2::splat(2.)).ceil();
            let ab = b - a;
            let ac = c - a;
            let det = ab.perp_dot(ac);
            if det.abs() < 1e-8 {
                continue;
            }
            let border = -2. * ab.length().max(ac.length()).max((c - b).length()) / det.abs();
            for y in (lo.y.max(0.) as usize)..(hi.y.max(0.) as usize).min(height) {
                for x in (lo.x.max(0.) as usize)..(hi.x.max(0.) as usize).min(width) {
                    let p = Vec2::new(x as f32 + 0.5, y as f32 + 0.5) - a;
                    let u = p.perp_dot(ac) / det;
                    let v = ab.perp_dot(p) / det;
                    let w = Vec3::new(1. - u - v, u, v);
                    let texel = &mut texels[y * width + x];
                    let inside = w.min_element() >= 0.;
                    if !inside && (texel.face_plus_one != 0 || w.min_element() < border) {
                        continue;
                    }
                    // Border texels inherit the triangle plane so damage can cross the UV seam.
                    *texel = Texel {
                        point: blend(ids.map(|i| mesh.vertices[i]), w),
                        face_plus_one: face + 1,
                        interior: inside,
                    };
                }
            }
        }
        let mut tiles = HashMap::<_, Vec<_>>::new();
        for (i, texel) in texels
            .iter()
            .enumerate()
            .filter(|(_, texel)| texel.face_plus_one != 0)
        {
            tiles
                .entry(Self::tile(texel.point, mesh.scale))
                .or_default()
                .push(i);
        }
        Self {
            mask: Arc::new(Mask {
                size: mesh.size,
                origin: mesh.origin,
                texels_per_uv: mesh.texels_per_uv,
                pixels: vec![[255, 0]; width * height],
            }),
            texels,
            tiles,
        }
    }
    fn tile(p: Vec3, scale: f32) -> [i32; 3] {
        (p / (0.018 * scale)).floor().to_array().map(|x| x as i32)
    }
    fn near(&self, p: Vec3, radius: f32, scale: f32) -> impl Iterator<Item = usize> + '_ {
        let [x0, y0, z0] = Self::tile(p - Vec3::splat(radius), scale);
        let [x1, y1, z1] = Self::tile(p + Vec3::splat(radius), scale);
        (x0..=x1)
            .flat_map(move |x| (y0..=y1).flat_map(move |y| (z0..=z1).map(move |z| [x, y, z])))
            .filter_map(|key| self.tiles.get(&key))
            .flatten()
            .copied()
    }
    fn between(&self, a: Vec2, b: Vec2) -> bool {
        let steps = ((b - a) * self.mask.texels_per_uv)
            .length()
            .ceil()
            .clamp(1., 1024.) as usize;
        (0..=steps).all(|i| self.mask.cover(a.lerp(b, i as f32 / steps as f32)) >= 128)
    }
}

impl Clone for Mask {
    fn clone(&self) -> Self {
        Self {
            size: self.size,
            origin: self.origin,
            texels_per_uv: self.texels_per_uv,
            pixels: self.pixels.clone(),
        }
    }
}

#[derive(Clone, Copy)]
struct Run {
    origin: Vec3,
    sign: f32,
    length: f32,
    grown: f32,
    half: f32,
}

#[derive(Default)]
struct Sheet {
    chart: Option<Chart>,
    tears: u32,
    runs: Vec<Run>,
}

impl Sheet {
    fn lip(
        &self,
        mesh: &Mesh,
        point: Vec3,
        corners: &[Vec3],
        screen_distance: impl Fn(Vec3) -> f32,
    ) -> Option<Lip> {
        let chart = self.chart.as_ref()?;
        let reach = EDGE_GRAB * mesh.scale;
        let hit_side = mesh.leg_side(point);
        let [width, height] = chart.mask.size;
        chart
            .near(point, reach, mesh.scale)
            .filter_map(|i| {
                let center = chart.texels[i];
                if !center.interior
                    || chart.mask.pixels[i][0] < 128
                    || center.point.distance_squared(point) > reach * reach
                    || hit_side.is_some_and(|want| {
                        (center.point.x - mesh.mid_x) * mesh.side_dir * want < -0.002 * mesh.scale
                    })
                {
                    return None;
                }
                let [x, y] = [i % width, i / width];
                let mut direction = Vec2::ZERO;
                for dy in -1isize..=1 {
                    for dx in -1isize..=1 {
                        let Some((x, y)) = x.checked_add_signed(dx).zip(y.checked_add_signed(dy))
                        else {
                            continue;
                        };
                        if x >= width || y >= height {
                            continue;
                        }
                        let j = y * width + x;
                        if chart.texels[j].interior
                            && chart.mask.pixels[j][0] < 128
                            && chart.texels[j].point.distance_squared(center.point) <= reach * reach
                        {
                            direction += Vec2::new(dx as f32, dy as f32);
                        }
                    }
                }
                if direction == Vec2::ZERO {
                    return None;
                }
                let direction = direction / direction.abs().max_element();
                let mut last = center.point;
                for step in 1..width.max(height) {
                    let step = (direction * step as f32).round();
                    let Some((x, y)) = x
                        .checked_add_signed(step.x as isize)
                        .zip(y.checked_add_signed(step.y as isize))
                    else {
                        break;
                    };
                    if x >= width || y >= height {
                        break;
                    }
                    let j = y * width + x;
                    let next = chart.texels[j];
                    if !next.interior || next.point.distance_squared(last) > reach * reach {
                        break;
                    }
                    last = next.point;
                    if chart.mask.pixels[j][0] >= 128
                        || last.distance(center.point) >= REACH * mesh.scale
                    {
                        break;
                    }
                }
                let face = center.face_plus_one - 1;
                let ids = mesh.coarse[face];
                let [a, b, c] = ids.map(|id| mesh.vertices[id]);
                let cross = (b - a).cross(c - a);
                let area = cross.length_squared();
                if area < 1e-16 {
                    return None;
                }
                let u = (center.point - a).cross(c - a).dot(cross) / area;
                let v = (b - a).cross(center.point - a).dot(cross) / area;
                let bary = Vec3::new(1. - u - v, u, v);
                if bary.min_element() < -0.001 {
                    return None;
                }
                let n = blend(ids.map(|id| mesh.normals[id]), bary).normalize_or_zero();
                let span = center.point - last;
                let span = span - n * span.dot(n);
                if span.length_squared() <= 1e-12 {
                    return None;
                }
                let world = blend(
                    ids.map(|i| match mesh.parents[i] {
                        Parent::Corner(i) => corners[i],
                        Parent::Midpoint(..) => unreachable!("coarse mesh vertex"),
                    }),
                    bary,
                );
                let pixels = screen_distance(world);
                (pixels <= 9.).then(|| {
                    (
                        pixels + 0.1 * center.point.distance_squared(point) / (reach * reach),
                        Lip {
                            face,
                            bary,
                            direction: span.normalize(),
                            width: span.length(),
                            world,
                        },
                    )
                })
            })
            .min_by(|a, b| a.0.total_cmp(&b.0))
            .map(|(_, lip)| lip)
    }
    fn burst(&mut self, mesh: &Mesh, point: Vec3, seeds: &[usize], n: Vec3, pull: Vec3) {
        self.tears += 1;
        let seed = 17.3 * self.tears as f32;
        let tangential = pull - n * pull.dot(n);
        let along = if tangential.length_squared() < 1e-6 * mesh.scale * mesh.scale {
            (mesh.axis - n * mesh.axis.dot(n)).normalize_or_zero()
        } else {
            tangential.normalize()
        };
        let across = n.cross(along);
        let load = inv(0.028, 0.05, pull.length() / mesh.scale);
        let length =
            (0.008 + 0.028 * (load * 0.75 + hash(seed, 2.) * 0.55).clamp(0., 1.)) * mesh.scale;
        let width = length * (0.18 + 0.72 * hash(seed, 1.3));
        let fray = hash(seed, 5.1);
        let radius = length * 1.65;
        let reached = mesh.geodesic_within(seeds, radius * 1.45 + 0.02 * mesh.scale);
        let descendants = mesh.fine_per_face;
        let chart = self.chart.get_or_insert_with(|| Chart::new(mesh));
        let indices = chart.near(point, radius, mesh.scale).collect::<Vec<_>>();
        let mask = Arc::make_mut(&mut chart.mask);
        for i in indices {
            let texel = chart.texels[i];
            if texel.face_plus_one == 0 || mask.pixels[i][0] == 0 {
                continue;
            }
            let f = texel.face_plus_one - 1;
            let on_surface = mesh.coarse[f].iter().any(|&v| reached[v])
                || mesh.fine[f * descendants..(f + 1) * descendants]
                    .iter()
                    .any(|ff| ff.ids.iter().any(|&v| reached[v]));
            if !on_surface {
                continue;
            }
            let p = texel.point;
            let d = p - point;
            if d.length_squared() > radius * radius {
                continue;
            }
            let [u, v] = [d.dot(along) / length, d.dot(across) / width];
            let n = noise(u * 3. + seed, v * 2. + seed);
            let part = u.hypot(v) + (n - 0.5) * (0.12 + 0.48 * fray);
            let (thread, row) = mesh.rung(p);
            let [cover, rim] = &mut mask.pixels[i];
            if part < 1. {
                if thread
                    && (hash(row, seed) < fray * 0.48 || part > 0.65 + 0.33 * hash(row, seed + 1.))
                {
                    *cover = (*cover).min(170);
                    *rim = (*rim).max((70. + 100. * fray) as u8);
                } else {
                    *cover = 0;
                }
            } else if part < 1.4 {
                let border = (1.4 - part) / 0.4;
                *rim = (*rim).max((215. * border * (0.45 + 0.55 * n)) as u8);
                if !thread {
                    *cover = (*cover).min((255. - fray * border * 110.) as u8);
                }
            }
        }
        if fray > 0.32 {
            self.ladder(mesh, point, if hash(seed, 7.) < 0.5 { 1. } else { -1. });
        }
        if fray > 0.72 {
            self.ladder(mesh, point + along * (length * 0.45), -1.);
        }
    }
    fn ladder(&mut self, mesh: &Mesh, origin: Vec3, sign: f32) {
        let chance = hash(origin.x * 311. + origin.y * 173., origin.z * 257. + sign);
        self.runs.push(Run {
            origin,
            sign,
            length: (0.02 + 0.05 * chance) * mesh.scale,
            grown: 0.,
            half: (0.0016 + 0.001 * hash(chance, sign)) * mesh.scale,
        });
    }
    fn grow(&mut self, mesh: &Mesh, dt: f32) {
        if self.runs.is_empty() || dt <= 0. {
            return;
        }
        let Some(chart) = &mut self.chart else { return };
        for run in &mut self.runs {
            let from = run.grown;
            run.grown = run.length.min(run.grown + RUN_SPEED * mesh.scale * dt);
            let (leg_point, leg_axis) = mesh.leg_axis_for(run.origin);
            let origin_side = mesh.leg_side(run.origin);
            let start = (run.origin - leg_point).dot(leg_axis);
            let spoke = (run.origin - leg_point - leg_axis * start).normalize_or_zero();
            let middle = run.origin + leg_axis * (run.sign * (from + run.grown) * 0.5);
            let radius = (run.grown - from) * 0.5 + 0.02 * mesh.scale;
            let indices = chart.near(middle, radius, mesh.scale).collect::<Vec<_>>();
            let pixels = &mut Arc::make_mut(&mut chart.mask).pixels;
            for i in indices {
                let p = chart.texels[i].point;
                if let Some(want_side) = origin_side {
                    if (p.x - mesh.mid_x) * mesh.side_dir * want_side < -0.005 * mesh.scale {
                        continue;
                    }
                }
                let height = (p - leg_point).dot(leg_axis);
                let length = (height - start) * run.sign;
                if length < from - 0.0005 * mesh.scale || length > run.grown {
                    continue;
                }
                let across = p - leg_point - leg_axis * height;
                let far = across.length();
                if far < 1e-5
                    || (across / far - spoke).length() * far
                        > run.half * (1. - 0.75 * length / run.length)
                {
                    continue;
                }
                pixels[i][0] = pixels[i][0].min(if mesh.rung(p).0 { 225 } else { 55 });
            }
        }
        self.runs.retain(|r| r.grown < r.length);
    }
}

#[derive(Clone, Copy)]
enum Mode {
    Snag,
    Side,
    Lip { direction: Vec3, width: f32 },
}

fn lip_distance(offset: Vec3, direction: Vec3) -> f32 {
    let along = offset.dot(direction);
    (0.36 * along * along + 3. * (offset - direction * along).length_squared()).sqrt()
}

#[derive(Clone, Copy)]
struct Distance(f32, usize);
impl PartialEq for Distance {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other).is_eq()
    }
}
impl Eq for Distance {}
impl PartialOrd for Distance {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}
impl Ord for Distance {
    fn cmp(&self, other: &Self) -> Ordering {
        other
            .0
            .total_cmp(&self.0)
            .then_with(|| self.1.cmp(&other.1))
    }
}

struct Patch {
    part: usize,
    face: usize,
    bary: Vec3,
    pointer_offset: Vec3,
    mode: Mode,
    weights: Vec<f32>,
    active: Vec<usize>,
    links: Vec<[usize; 2]>,
    gradients: Vec<Vec3>,
    pull: Vec3,
    displaced: Vec<Vec3>,
    velocity: Vec<Vec3>,
}

impl Patch {
    fn new(mesh: &Mesh, sheet: &Sheet, hit: Hit, pointer: Vec3) -> Option<Self> {
        let (face, bary, mode, world) = if let Some(Lip {
            face,
            bary,
            direction,
            width,
            world,
        }) = hit.lip
        {
            (face, bary, Mode::Lip { direction, width }, world)
        } else {
            (
                hit.face,
                hit.bary,
                if hit.side { Mode::Side } else { Mode::Snag },
                hit.world,
            )
        };
        let point = blend(mesh.coarse.get(face)?.map(|i| mesh.vertices[i]), bary);
        let height = mesh.height(point);
        let border = ((KEEP + 0.01) * mesh.scale).min(0.25 * (mesh.high - mesh.low));
        if height < mesh.low + border || height > mesh.high - border {
            return None;
        }
        let count = mesh.vertices.len();
        let mut patch = Self {
            part: hit.part,
            face,
            bary,
            pointer_offset: world - pointer,
            mode,
            weights: vec![0.; count],
            active: Vec::new(),
            links: Vec::new(),
            gradients: Vec::new(),
            pull: Vec3::ZERO,
            displaced: vec![Vec3::ZERO; count],
            velocity: vec![Vec3::ZERO; count],
        };
        let reach = mesh.scale
            * if matches!(mode, Mode::Snag) {
                REACH
            } else {
                SIDE_REACH
            };
        if let Mode::Lip { direction, width } = mode {
            let reached = mesh.geodesic_within(&mesh.coarse[face], reach * 1.6 + 0.015 * mesh.scale);
            for (i, &p) in mesh.vertices.iter().enumerate() {
                if !reached[i] {
                    continue;
                }
                let delta = p - point;
                let d = lip_distance(delta, direction);
                if d >= reach {
                    continue;
                }
                patch.weights[i] = (1. - smooth(d / reach))
                    * smooth(inv(-width, 0., delta.dot(direction)))
                    * mesh.free(p, 0.015);
                patch.active.push(i);
            }
            for f in &mesh.fine {
                let [a, b, c] = f.ids;
                let [p, q, r] = f.ids.map(|i| mesh.vertices[i]);
                let [du, dv] = [
                    patch.weights[b] - patch.weights[a],
                    patch.weights[c] - patch.weights[a],
                ];
                let cross = (q - p).cross(r - p);
                if (du != 0. || dv != 0.) && cross.length_squared() > 1e-14 {
                    patch
                        .gradients
                        .push((du * (r - p) - dv * (q - p)).cross(cross) / cross.length_squared());
                }
            }
        } else {
            let uvs = mesh.coarse[face].map(|i| mesh.uv[i]);
            let uv_point = uvs[0] * bary.x + uvs[1] * bary.y + uvs[2] * bary.z;
            let mut distances = vec![f32::INFINITY; count];
            let mut queue = BinaryHeap::new();
            let descendants = mesh.fine_per_face;
            let intact = |a, b| sheet.chart.as_ref().is_none_or(|chart| chart.between(a, b));
            for f in &mesh.fine[face * descendants..(face + 1) * descendants] {
                for i in f.ids {
                    let d = point.distance(mesh.vertices[i]);
                    if d < reach && d < distances[i] && intact(uv_point, mesh.uv[i]) {
                        distances[i] = d;
                        queue.push(Distance(d, i));
                    }
                }
            }
            while let Some(Distance(d, i)) = queue.pop() {
                if d > distances[i] {
                    continue;
                }
                patch.active.push(i);
                let p = mesh.vertices[i];
                let feed = (1. - d / reach).clamp(0., 1.);
                patch.weights[i] = mesh.free(p, 0.03)
                    * if matches!(mode, Mode::Snag) {
                        feed.powi(3)
                    } else {
                        smooth(feed)
                            * (-(d - point.distance(p)).max(0.) / (EDGE_GRAB * mesh.scale)).exp()
                    };
                for &v in &mesh.neighbours[i] {
                    let step = p.distance(mesh.vertices[v]);
                    let through = d + step;
                    if through < reach
                        && through < distances[v]
                        && intact(if step == 0. { mesh.uv[v] } else { mesh.uv[i] }, mesh.uv[v])
                    {
                        distances[v] = through;
                        queue.push(Distance(through, v));
                    }
                }
            }
        }
        for &i in &patch.active {
            for &v in &mesh.neighbours[i] {
                if v > i
                    && mesh.vertices[i] != mesh.vertices[v]
                    && patch.weights[v] > 0.
                    && sheet
                        .chart
                        .as_ref()
                        .is_none_or(|chart| chart.between(mesh.uv[i], mesh.uv[v]))
                {
                    patch.links.push([i, v]);
                }
            }
        }
        patch
            .active
            .iter()
            .any(|&i| patch.weights[i] > 0.)
            .then_some(patch)
    }

    fn draw(
        &mut self,
        mesh: &Mesh,
        posed: [Vec3; 3],
        pointer: Vec3,
        dt: f32,
        palette: &[Mat4],
        from_rest: Mat3,
    ) {
        let coarse = mesh.coarse[self.face];
        let [a, b, c] = coarse.map(|i| mesh.skin(i, palette, from_rest));
        let frame = a * self.bary.x + b * self.bary.y + c * self.bary.z;
        if frame.determinant().abs() < 1e-10 {
            return;
        }
        let inverse = frame.inverse();
        let frob = |m: Mat3| {
            (m.x_axis.length_squared() + m.y_axis.length_squared() + m.z_axis.length_squared()).sqrt()
        };
        if !inverse.is_finite() || frob(frame) * frob(inverse) > 1e4 {
            return;
        }
        let anchor = blend(posed, self.bary);
        let normal = blend(coarse.map(|i| mesh.normals[i]), self.bary).normalize_or_zero();
        let outward = (inverse.transpose() * normal).normalize_or_zero();
        let across = pointer + self.pointer_offset - anchor;
        let side = across.dot(outward).max(0.);
        let snug = matches!(self.mode, Mode::Snag);
        let tangent = across - outward * across.dot(outward);
        let tangent = if snug {
            tangent.clamp_length_max(0.024 * mesh.scale)
        } else {
            tangent
        };
        let mut wanted = tangent
            + outward
                * (0.004 * mesh.scale + side.max(if snug { across.length() * 0.6 } else { 0. }));
        if snug {
            wanted *= 0.6;
        }
        let far = wanted.length();
        let max = MAX_PULL * mesh.scale;
        if far > 1e-5 {
            if snug {
                wanted *= max * (1. - (-far / max).exp()) / far;
            } else if far > max * 0.6 {
                let slack = max * 0.6;
                let remaining = max - slack;
                wanted *= (slack + remaining * (1. - (-(far - slack) / remaining).exp())) / far;
            }
        }
        let mut rest_pull = inverse * wanted;
        if let Mode::Lip { direction, width } = self.mode {
            let n = blend(coarse.map(|i| mesh.normals[i]), self.bary).normalize_or_zero();
            let projected = rest_pull - n * rest_pull.dot(n);
            let mut slide = projected
                * (0.6 * SIDE_REACH * mesh.scale / lip_distance(projected, direction).max(1e-6))
                    .min(1.);
            let inward = -slide.dot(direction);
            if inward > 0.35 * width {
                slide += direction * (inward - 0.35 * width);
            }
            rest_pull = slide + n * rest_pull.dot(n).max(0.);
            let compression = self
                .gradients
                .iter()
                .map(|g| -g.dot(rest_pull))
                .fold(0., f32::max);
            if compression > 0.8 {
                rest_pull *= 0.8 / compression;
            }
        }
        self.pull = self.pull.lerp(rest_pull, 1. - (-FOLLOW * dt).exp());
    }

    fn apply(
        &mut self,
        mesh: &Mesh,
        posed: &[Vec3],
        collision: &Collision,
        dt: f32,
        palette: &[Mat4],
        from_rest: Mat3,
    ) -> (Vec<Vec3>, Option<(Vec3, Vec3, [usize; 2])>) {
        let mut points = posed.to_vec();
        let mut inverses = Vec::with_capacity(self.active.len());
        let omega = 2. / 0.035;
        let step = omega * dt;
        let decay = (1. + step + 0.48 * step * step + 0.235 * step * step * step).recip();
        for &i in &self.active {
            let skin = mesh.skin(i, palette, from_rest);
            let det = skin.determinant();
            let valid_skin = det.is_finite()
                && det.abs() >= 1e-10
                && skin.x_axis.is_finite()
                && skin.y_axis.is_finite()
                && skin.z_axis.is_finite();
            let inv = if valid_skin { skin.inverse() } else { Mat3::IDENTITY };
            let inv_ok = valid_skin
                && inv.x_axis.is_finite()
                && inv.y_axis.is_finite()
                && inv.z_axis.is_finite()
                && (skin.x_axis.length_squared() + skin.y_axis.length_squared() + skin.z_axis.length_squared()).sqrt()
                    * (inv.x_axis.length_squared() + inv.y_axis.length_squared() + inv.z_axis.length_squared()).sqrt()
                    <= 1e5;
            inverses.push(if inv_ok { inv } else { Mat3::IDENTITY });
            if !inv_ok {
                self.displaced[i] = Vec3::ZERO;
                self.velocity[i] = Vec3::ZERO;
                continue;
            }
            let target = self.pull * self.weights[i];
            let error = self.displaced[i] - target;
            let spring = self.velocity[i] + error * omega;
            let next = (error + spring * dt) * decay;
            if error.dot(next) < 0. {
                self.displaced[i] = target;
                self.velocity[i] = Vec3::ZERO;
            } else {
                self.displaced[i] = target + next;
                self.velocity[i] = (self.velocity[i] - omega * spring * dt) * decay;
            }
            let displaced = points[i] + skin * self.displaced[i];
            if displaced.is_finite() {
                points[i] = displaced;
            } else {
                self.displaced[i] = Vec3::ZERO;
                self.velocity[i] = Vec3::ZERO;
            }
        }
        for &[a, b] in &self.links {
            let delta = points[b] - points[a];
            let length = delta.length();
            let excess = length - posed[a].distance(posed[b]);
            if excess > 0. && length > 1e-5 {
                let step = delta * (0.25 * excess / length);
                let [wa, wb] = [self.weights[a], self.weights[b]];
                points[a] += step * (wa * (1. - wa));
                points[b] -= step * (wb * (1. - wb));
            }
        }
        for &(a, b) in &mesh.seams {
            if points[b].distance_squared(posed[b]) > points[a].distance_squared(posed[a]) {
                points[a] = points[b];
            }
        }
        for &(a, b) in &mesh.seams {
            points[b] = points[a];
        }
        for (&i, inverse) in self.active.iter().zip(inverses) {
            let normal = (inverse.transpose() * mesh.normals[i]).normalize_or_zero();
            points[i] = collision.outside(posed[i], points[i], normal, mesh.scale);
            self.displaced[i] = inverse * (points[i] - posed[i]);
        }
        let mut strain = TEAR_STRAIN;
        let mut failure = None;
        let can_tear = match self.mode {
            Mode::Snag => self.pull.length() >= 0.028 * mesh.scale,
            Mode::Side => self.pull.length() >= 0.036 * mesh.scale,
            Mode::Lip { .. } => false,
        };
        if can_tear {
            for &[a, b] in &self.links {
                let length = posed[a].distance(posed[b]);
                if length < RIP_STEP * mesh.scale {
                    continue;
                }
                let extension = points[a].distance(points[b]) / length - 1.;
                if extension > strain {
                    strain = extension;
                    failure = Some((
                        (mesh.vertices[a] + mesh.vertices[b]) * 0.5,
                        (mesh.normals[a] + mesh.normals[b]).normalize_or_zero(),
                        [a, b],
                    ));
                }
            }
        }
        (points, failure)
    }
}

struct Surface {
    corners: [Vec3; 3],
    other_leg: bool,
}
struct Node {
    bounds: [Vec3; 2],
    first: usize,
    end: usize,
    children: Option<[usize; 2]>,
}

#[derive(Default)]
pub(super) struct Collision {
    faces: Vec<Surface>,
    nodes: Vec<Node>,
}
impl Collision {
    pub fn new(faces: Vec<([Vec3; 3], bool)>) -> Self {
        let mut world = Self {
            faces: faces
                .into_iter()
                .map(|(corners, other_leg)| Surface { corners, other_leg })
                .collect(),
            nodes: Vec::new(),
        };
        if !world.faces.is_empty() {
            world.node(0, world.faces.len());
        }
        world
    }
    fn node(&mut self, first: usize, end: usize) -> usize {
        let bounds = self.faces[first..end].iter().flat_map(|f| f.corners).fold(
            [Vec3::splat(f32::INFINITY), Vec3::splat(f32::NEG_INFINITY)],
            |[lo, hi], p| [lo.min(p), hi.max(p)],
        );
        let id = self.nodes.len();
        self.nodes.push(Node {
            bounds,
            first,
            end,
            children: None,
        });
        if end - first > 8 {
            let span = bounds[1] - bounds[0];
            let axis = if span.y >= span.x.max(span.z) {
                1
            } else if span.x >= span.z {
                0
            } else {
                2
            };
            let middle = (first + end) / 2;
            self.faces[first..end].select_nth_unstable_by(middle - first, |a, b| {
                let at = |f: &Surface| f.corners.iter().map(|p| p[axis]).sum::<f32>();
                at(a).total_cmp(&at(b))
            });
            let left = self.node(first, middle);
            let right = self.node(middle, end);
            self.nodes[id].children = Some([left, right]);
        }
        id
    }
    fn ray(&self, start: Vec3, ray: Vec3, limit: f32, other_leg: bool) -> (f32, f32) {
        let mut hit = (limit, 0.);
        if !self.nodes.is_empty() {
            self.visit(0, start, ray, other_leg, &mut hit);
        }
        hit
    }
    fn visit(&self, id: usize, start: Vec3, ray: Vec3, other_leg: bool, hit: &mut (f32, f32)) {
        let node = &self.nodes[id];
        let [lo, hi] = node.bounds;
        let (mut near, mut far) = (0f32, hit.0);
        for i in 0..3 {
            if ray[i].abs() < 1e-8 {
                if start[i] < lo[i] || start[i] > hi[i] {
                    return;
                }
            } else {
                let (a, b) = ((lo[i] - start[i]) / ray[i], (hi[i] - start[i]) / ray[i]);
                near = near.max(a.min(b));
                far = far.min(a.max(b));
                if near > far {
                    return;
                }
            }
        }
        if let Some([a, b]) = node.children {
            self.visit(a, start, ray, other_leg, hit);
            self.visit(b, start, ray, other_leg, hit);
            return;
        }
        for f in self.faces[node.first..node.end]
            .iter()
            .filter(|f| f.other_leg == other_leg)
        {
            let [a, b, c] = f.corners;
            let ab = b - a;
            let ac = c - a;
            let n = ab.cross(ac);
            let facing = n.dot(ray);
            if if other_leg {
                facing.abs() < 1e-9
            } else {
                facing <= 1e-9
            } {
                continue;
            }
            let d = (a - start).dot(n) / facing;
            if d < 0. || d >= hit.0 {
                continue;
            }
            let p = start + ray * d - a;
            let (u, v) = (p.cross(ac).dot(n), ab.cross(p).dot(n));
            if u >= 0. && v >= 0. && u + v <= n.length_squared() {
                *hit = (d, facing);
            }
        }
    }
    fn outside(&self, start: Vec3, mut target: Vec3, outward: Vec3, scale: f32) -> Vec3 {
        let gap = 0.0008 * scale;
        let ray = target - outward * gap;
        let limit = target.distance(start) + 2. * gap;
        let (hit, _) = self.ray(ray, outward, limit, false);
        if hit < limit {
            target = ray + outward * (hit + gap);
        }
        let delta = target - start;
        let length = delta.length();
        let Some(direction) = delta.try_normalize() else {
            return target;
        };
        let (hit, _) = self.ray(start, direction, length + gap, true);
        let (behind, facing) = self.ray(start, -direction, MAX_PULL * scale, true);
        if facing > 0. && behind < hit {
            start
        } else {
            start + direction * (hit - gap).clamp(0., length)
        }
    }
}

#[derive(Default)]
pub(super) struct Simulator {
    sheets: HashMap<usize, Sheet>,
    patch: Option<Patch>,
    pointer: Option<Vec3>,
    dt: f32,
    pub ruptured: bool,
}

impl Simulator {
    pub fn active(&self) -> bool {
        self.patch.is_some() || self.sheets.values().any(|s| !s.runs.is_empty())
    }
    pub fn damaged(&self) -> bool {
        self.sheets.values().any(|s| s.tears > 0)
    }
    pub fn repair(&mut self) {
        *self = Self::default();
    }
    pub(super) fn release(&mut self) {
        self.patch = None;
        self.pointer = None;
    }
    pub fn damage(&mut self, part: usize, mesh: &Mesh, face: usize) {
        let ids = mesh.coarse[face];
        let center = blend(ids.map(|i| mesh.vertices[i]), Vec3::splat(1. / 3.));
        let normal = blend(ids.map(|i| mesh.normals[i]), Vec3::splat(1. / 3.)).normalize_or_zero();
        self.sheets.entry(part).or_default().burst(
            mesh,
            center,
            &ids,
            normal,
            mesh.axis * (0.04 * mesh.scale),
        );
    }
    pub fn lip(
        &self,
        mesh: &Mesh,
        hit: Hit,
        corners: &[Vec3],
        screen_distance: impl Fn(Vec3) -> f32,
    ) -> Option<Lip> {
        let point = blend(
            mesh.coarse.get(hit.face)?.map(|i| mesh.vertices[i]),
            hit.bary,
        );
        self.sheets
            .get(&hit.part)?
            .lip(mesh, point, corners, screen_distance)
    }
    pub fn input(&mut self, pointer: Option<Vec3>, elapsed_ms: u64) {
        self.pointer = pointer;
        self.dt = (elapsed_ms as f32 / 1000.).min(0.05);
        self.ruptured = false;
    }
    pub fn grab(&mut self, mesh: &Mesh, hit: Hit, pointer: Vec3) -> bool {
        let sheet = self.sheets.entry(hit.part).or_default();
        let patch = Patch::new(mesh, sheet, hit, pointer);
        if patch.is_none() {
            return false;
        }
        self.patch = patch;
        self.pointer = Some(pointer);
        true
    }
    pub fn affects(&self, part: usize) -> bool {
        self.patch.as_ref().is_some_and(|p| p.part == part)
    }
    pub fn active_leg_side(&self, part: usize, mesh: &Mesh) -> Option<f32> {
        let patch = self.patch.as_ref().filter(|p| p.part == part)?;
        let point = blend(mesh.coarse.get(patch.face)?.map(|i| mesh.vertices[i]), patch.bary);
        mesh.leg_side(point).or_else(|| {
            let signed = (point.x - mesh.mid_x) * mesh.side_dir;
            (mesh.has_midline && signed.abs() > 0.015 * mesh.scale).then(|| signed.signum())
        })
    }
    /// The coarse faces of `part` the pull reaches. Only these need their fine mesh drawn: the
    /// rest of the stocking lies where the coarse one does.
    pub fn reached(&self, part: usize, mesh: &Mesh) -> Option<Vec<bool>> {
        let patch = self.patch.as_ref().filter(|p| p.part == part)?;
        let mut moved = vec![false; mesh.vertices.len()];
        for &i in &patch.active {
            moved[i] = true;
        }
        Some(
            mesh.fine
                .chunks(mesh.fine_per_face().max(1))
                .map(|faces| faces.iter().any(|face| face.ids.iter().any(|&i| moved[i])))
                .collect(),
        )
    }
    pub fn frame(
        &mut self,
        part: usize,
        mesh: &Mesh,
        corners: &[Vec3],
        collision: &Collision,
        palette: &[Mat4],
        from_rest: Mat3,
    ) -> (Option<Vec<Vec3>>, Option<Arc<Mask>>) {
        let Some(sheet) = self.sheets.get_mut(&part) else {
            return (None, None);
        };
        sheet.grow(mesh, self.dt);
        let mut points = None;
        if let Some(patch) = self.patch.as_mut().filter(|p| p.part == part) {
            if let Some(chart) = sheet.chart.as_ref() {
                patch
                    .links
                    .retain(|&[a, b]| chart.between(mesh.uv[a], mesh.uv[b]));
            }
            let posed = mesh.posed(corners);
            let face = mesh.coarse[patch.face].map(|i| posed[i]);
            if let Some(pointer) = self.pointer {
                patch.draw(mesh, face, pointer, self.dt, palette, from_rest);
            } else {
                patch.pull *= (-RETURN * self.dt).exp();
            }
            if self.pointer.is_none() && patch.pull.length() < LANDED * mesh.scale {
                self.patch = None;
            } else {
                let (deformed, failure) =
                    patch.apply(mesh, &posed, collision, self.dt, palette, from_rest);
                if let Some((point, normal, seeds)) = failure.filter(|_| self.pointer.is_some()) {
                    sheet.burst(mesh, point, &seeds, normal, patch.pull);
                    self.patch = None;
                    self.ruptured = true;
                } else {
                    points = Some(deformed);
                }
            }
        }
        let mask = sheet.chart.as_ref().map(|chart| chart.mask.clone());
        (points, mask)
    }
}
