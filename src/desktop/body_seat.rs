//! Universal post-skinning tight-garment seating against the animated body surface (P0.2).
//!
//! Tight upper garments (sweaters, shirts, vests) authored on arbitrary VRM/GLB avatars frequently
//! diverge from the underlying body mesh under torso leans because their skinning weights or
//! SpringBone parent bones (`chest` vs `hips`/`spine`) do not match the skin directly beneath them.
//!
//! At load time this module binds each closely-fitting non-skirt upper garment vertex to its
//! closest body surface triangle (`body_tri`, barycentric weights `beta`, local-frame rest offset,
//! and surface-smoothed adherence weight `q`). At runtime it reconstructs the seated anchor
//! `A = B_pose + F_pose * offset_rest`, preserves secondary deformation (`sway` residual) without
//! double-applying morphs, blends by `q`, and enforces one-sided non-penetration against the
//! anchor triangle and its local neighbors (including triangle midpoints for coarse cloth meshes).
//! The underlying body mesh is never mutated.

use glam::{Mat3, Vec3};
use std::collections::{HashMap, HashSet};

#[derive(Clone, Copy)]
struct BodyTri {
    part_index: usize,
    vertex_group: usize,
    verts: [u32; 3],
    rest_frame: Mat3,
    neighbors: [u32; 4],
    neighbor_count: u8,
}

#[derive(Clone, Copy)]
struct SeatedVertex {
    vert: u32,
    body_tri: u32,
    bary: [f32; 3],
    /// Rest offset `(p_cloth - B_rest)` expressed in `BodyTri::rest_frame`.
    offset_local: Vec3,
    /// Minimum outward clearance `d_min` in model (scaled) units, bounded by rest clearance.
    min_clearance: f32,
    /// Smooth surface adherence weight `q in (0, 1]`.
    weight: f32,
}

#[derive(Clone, Copy)]
struct SeatedTri {
    verts: [u32; 3],
    body_tri: u32,
    min_clearance: f32,
    max_weight: f32,
}

struct PartSeating {
    vertices: Vec<SeatedVertex>,
    /// Coarse cloth triangles whose interior centroid is checked against local body triangles.
    interior_tris: Vec<SeatedTri>,
    /// Body `vertex_group` indices required to evaluate this garment part.
    required_body_groups: Vec<usize>,
}

#[derive(Default)]
pub(super) struct BodySeating {
    body_tris: Vec<BodyTri>,
    /// Per `part_index` seating binding (only populated for garment parts that have seated vertices).
    parts: HashMap<usize, PartSeating>,
}

/// Input descriptor for one primitive when building `BodySeating` at load time.
pub(super) struct PartInput<'a> {
    pub part_index: usize,
    pub vertex_group: usize,
    pub is_body_skin: bool,
    pub is_garment_candidate: bool,
    pub indices: &'a [u32],
    /// Rest-pose skinned vertices in normalized model space (`(world - center) * scale`).
    pub rest_positions: &'a [Vec3],
    /// Per-vertex fraction of skinning weight on torso bones (hips/spine/chest/shoulders/breasts).
    pub torso_weights: &'a [f32],
    /// Per-vertex fraction of skinning weight on movable skirt bones.
    pub skirt_weights: &'a [f32],
    /// Per-vertex fraction of skinning weight on limb/head bones (arms/legs/neck/head).
    pub limb_head_weights: &'a [f32],
}

fn tri_frame(a: Vec3, b: Vec3, c: Vec3) -> Option<Mat3> {
    let e1 = b - a;
    let e2 = c - a;
    let n = e1.cross(e2).try_normalize()?;
    let t = e1.try_normalize()?;
    let bitan = n.cross(t).try_normalize()?;
    Some(Mat3::from_cols(t, bitan, n))
}

/// Closest point on triangle `(a, b, c)` to `p`, returning `(closest_point, barycentric_weights)`.
fn closest_point_on_tri(p: Vec3, a: Vec3, b: Vec3, c: Vec3) -> (Vec3, [f32; 3]) {
    let ab = b - a;
    let ac = c - a;
    let ap = p - a;
    let d1 = ab.dot(ap);
    let d2 = ac.dot(ap);
    if d1 <= 0.0 && d2 <= 0.0 {
        return (a, [1.0, 0.0, 0.0]);
    }
    let bp = p - b;
    let d3 = ab.dot(bp);
    let d4 = ac.dot(bp);
    if d3 >= 0.0 && d4 <= d3 {
        return (b, [0.0, 1.0, 0.0]);
    }
    let vc = d1 * d4 - d3 * d2;
    if vc <= 0.0 && d1 >= 0.0 && d3 <= 0.0 {
        let v = d1 / (d1 - d3);
        return (a + ab * v, [1.0 - v, v, 0.0]);
    }
    let cp = p - c;
    let d5 = ab.dot(cp);
    let d6 = ac.dot(cp);
    if d6 >= 0.0 && d5 <= d6 {
        return (c, [0.0, 0.0, 1.0]);
    }
    let vb = d5 * d2 - d1 * d6;
    if vb <= 0.0 && d2 >= 0.0 && d6 <= 0.0 {
        let w = d2 / (d2 - d6);
        return (a + ac * w, [1.0 - w, 0.0, w]);
    }
    let va = d3 * d6 - d5 * d4;
    if va <= 0.0 && (d4 - d3) >= 0.0 && (d5 - d6) >= 0.0 {
        let denom = (d4 - d3) + (d5 - d6);
        let w = if denom > 1e-12 { (d4 - d3) / denom } else { 0.0 };
        return (b + (c - b) * w, [0.0, 1.0 - w, w]);
    }
    let denom = 1.0 / (va + vb + vc).max(1e-12);
    let v = vb * denom;
    let w = vc * denom;
    let u = 1.0 - v - w;
    (a * u + b * v + c * w, [u, v, w])
}

fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

impl BodySeating {
    pub(super) fn is_empty(&self) -> bool {
        self.parts.is_empty()
    }

    pub(super) fn has_part(&self, part_index: usize) -> bool {
        self.parts.contains_key(&part_index)
    }

    pub(super) fn required_body_groups(&self, part_index: usize) -> &[usize] {
        self.parts
            .get(&part_index)
            .map_or(&[], |p| p.required_body_groups.as_slice())
    }

    /// Build universal body-surface bindings for all closely-fitting torso garment primitives.
    /// All geometric thresholds are expressed in normalized model space via `scale` (`metres * scale`).
    pub(super) fn build(
        inputs: &[PartInput<'_>],
        hips_pos: Vec3,
        neck_pos: Vec3,
        shoulder_half: f32,
        scale: f32,
    ) -> Self {
        let mut out = Self::default();
        if neck_pos.y <= hips_pos.y + 0.08 * scale {
            return out;
        }
        let y_lo = hips_pos.y - 0.06 * scale;
        let y_hi = neck_pos.y + 0.04 * scale;
        let x_lim = (shoulder_half * 1.25).max(0.14 * scale);

        // 1. Collect torso body triangles and build a 3D spatial hash grid for fast lookup.
        let mut tri_verts_rest: Vec<[Vec3; 3]> = Vec::new();
        let mut tri_normals: Vec<Vec3> = Vec::new();
        let mut tri_centers: Vec<Vec3> = Vec::new();
        let cell = (0.03 * scale).max(1e-4);
        let inv_cell = 1.0 / cell;
        let mut grid: HashMap<[i32; 3], Vec<u32>> = HashMap::new();

        for inp in inputs {
            if !inp.is_body_skin {
                continue;
            }
            let pos = inp.rest_positions;
            for tri in inp.indices.chunks_exact(3) {
                let [ia, ib, ic] = [tri[0] as usize, tri[1] as usize, tri[2] as usize];
                if ia >= pos.len() || ib >= pos.len() || ic >= pos.len() {
                    continue;
                }
                let tw = inp.torso_weights[ia]
                    .max(inp.torso_weights[ib])
                    .max(inp.torso_weights[ic]);
                if tw < 0.35 {
                    continue;
                }
                let (a, b, c) = (pos[ia], pos[ib], pos[ic]);
                let center = (a + b + c) * (1.0 / 3.0);
                if center.y < y_lo || center.y > y_hi || (center.x - hips_pos.x).abs() > x_lim {
                    continue;
                }
                let Some(frame) = tri_frame(a, b, c) else {
                    continue;
                };
                let tid = out.body_tris.len() as u32;
                out.body_tris.push(BodyTri {
                    part_index: inp.part_index,
                    vertex_group: inp.vertex_group,
                    verts: [tri[0], tri[1], tri[2]],
                    rest_frame: frame,
                    neighbors: [0; 4],
                    neighbor_count: 0,
                });
                tri_verts_rest.push([a, b, c]);
                tri_normals.push(frame.z_axis);
                tri_centers.push(center);

                let lo = a.min(b).min(c);
                let hi = a.max(b).max(c);
                let gx0 = (lo.x * inv_cell).floor() as i32;
                let gx1 = (hi.x * inv_cell).floor() as i32;
                let gy0 = (lo.y * inv_cell).floor() as i32;
                let gy1 = (hi.y * inv_cell).floor() as i32;
                let gz0 = (lo.z * inv_cell).floor() as i32;
                let gz1 = (hi.z * inv_cell).floor() as i32;
                for gx in gx0..=gx1 {
                    for gy in gy0..=gy1 {
                        for gz in gz0..=gz1 {
                            grid.entry([gx, gy, gz]).or_default().push(tid);
                        }
                    }
                }
            }
        }
        if out.body_tris.is_empty() {
            return out;
        }

        // Populate up to 4 topological/spatial neighbor body triangles per body triangle so
        // runtime one-sided contact catches skin sliding from adjacent body triangles too.
        let mut edge_map: HashMap<(usize, u32, u32), Vec<u32>> = HashMap::new();
        for (tid, bt) in out.body_tris.iter().enumerate() {
            let [a, b, c] = bt.verts;
            for (u, v) in [(a, b), (b, c), (c, a)] {
                let key = (bt.part_index, u.min(v), u.max(v));
                edge_map.entry(key).or_default().push(tid as u32);
            }
        }
        for tid in 0..out.body_tris.len() {
            let bt = out.body_tris[tid];
            let [a, b, c] = bt.verts;
            let mut nbrs = [0u32; 4];
            let mut count = 0usize;
            for (u, v) in [(a, b), (b, c), (c, a)] {
                let key = (bt.part_index, u.min(v), u.max(v));
                if let Some(list) = edge_map.get(&key) {
                    for &other in list {
                        if other as usize != tid && !nbrs[..count].contains(&other) && count < 4 {
                            nbrs[count] = other;
                            count += 1;
                        }
                    }
                }
            }
            if count < 4 {
                // Fill remaining slots with closest co-oriented nearby body triangles.
                let ctr = tri_centers[tid];
                let nrm = tri_normals[tid];
                let gx = (ctr.x * inv_cell).floor() as i32;
                let gy = (ctr.y * inv_cell).floor() as i32;
                let gz = (ctr.z * inv_cell).floor() as i32;
                let mut cands: Vec<(f32, u32)> = Vec::new();
                for dx in -1..=1 {
                    for dy in -1..=1 {
                        for dz in -1..=1 {
                            if let Some(list) = grid.get(&[gx + dx, gy + dy, gz + dz]) {
                                for &other in list {
                                    let oi = other as usize;
                                    if oi == tid || nbrs[..count].contains(&other) {
                                        continue;
                                    }
                                    if tri_normals[oi].dot(nrm) > 0.3 {
                                        cands.push((tri_centers[oi].distance_squared(ctr), other));
                                    }
                                }
                            }
                        }
                    }
                }
                cands.sort_by(|x, y| x.0.total_cmp(&y.0));
                for (_, other) in cands {
                    if count >= 4 {
                        break;
                    }
                    if !nbrs[..count].contains(&other) {
                        nbrs[count] = other;
                        count += 1;
                    }
                }
            }
            out.body_tris[tid].neighbors = nbrs;
            out.body_tris[tid].neighbor_count = count as u8;
        }

        // 2. For each garment candidate primitive, locate closely-fitting torso vertices and
        // smooth their adherence weight along the garment mesh's own surface topology.
        let max_dist = 0.042 * scale;
        let max_dist_sq = max_dist * max_dist;
        let full_dist = 0.020 * scale;
        let neg_tol = -0.004 * scale;
        let cloth_y_lo = hips_pos.y - 0.03 * scale;
        let cloth_y_hi = neck_pos.y + 0.02 * scale;
        let cloth_x_lim = (shoulder_half * 1.18).max(0.13 * scale);
        let coarse_edge = 0.012 * scale;

        for inp in inputs {
            if !inp.is_garment_candidate {
                continue;
            }
            let pos = inp.rest_positions;
            let n_verts = pos.len();
            if n_verts == 0 || inp.indices.len() < 3 {
                continue;
            }

            // Build vertex normals & 1-ring surface adjacency exclusively from this garment's triangles.
            let mut used = vec![false; n_verts];
            let mut v_normals = vec![Vec3::ZERO; n_verts];
            let mut adj: Vec<Vec<usize>> = vec![Vec::new(); n_verts];
            for tri in inp.indices.chunks_exact(3) {
                let [ia, ib, ic] = [tri[0] as usize, tri[1] as usize, tri[2] as usize];
                if ia >= n_verts || ib >= n_verts || ic >= n_verts {
                    continue;
                }
                used[ia] = true;
                used[ib] = true;
                used[ic] = true;
                let fnrm = (pos[ib] - pos[ia]).cross(pos[ic] - pos[ia]);
                v_normals[ia] += fnrm;
                v_normals[ib] += fnrm;
                v_normals[ic] += fnrm;
                for (u, v) in [(ia, ib), (ib, ic), (ic, ia)] {
                    if !adj[u].contains(&v) {
                        adj[u].push(v);
                    }
                    if !adj[v].contains(&u) {
                        adj[v].push(u);
                    }
                }
            }

            let mut raw_match: Vec<Option<(u32, [f32; 3], Vec3, f32, f32)>> = vec![None; n_verts];
            let mut q_arr = vec![0.0f32; n_verts];
            let mut seen_tris = HashSet::new();

            for vi in 0..n_verts {
                if !used[vi] {
                    continue;
                }
                // Skip movable skirt vertices and limb/head-dominated sleeves/collars.
                if inp.skirt_weights[vi] > 0.10 || inp.limb_head_weights[vi] > 0.55 {
                    continue;
                }
                let p = pos[vi];
                if p.y < cloth_y_lo || p.y > cloth_y_hi || (p.x - hips_pos.x).abs() > cloth_x_lim {
                    continue;
                }
                let vn = v_normals[vi].try_normalize().unwrap_or(Vec3::ZERO);

                let gx = (p.x * inv_cell).floor() as i32;
                let gy = (p.y * inv_cell).floor() as i32;
                let gz = (p.z * inv_cell).floor() as i32;
                seen_tris.clear();
                let mut best: Option<(f32, u32, [f32; 3], Vec3, f32)> = None;
                for dx in -2..=2 {
                    for dy in -2..=2 {
                        for dz in -2..=2 {
                            let Some(list) = grid.get(&[gx + dx, gy + dy, gz + dz]) else {
                                continue;
                            };
                            for &tid in list {
                                if !seen_tris.insert(tid) {
                                    continue;
                                }
                                let ti = tid as usize;
                                let [ba, bb, bc] = tri_verts_rest[ti];
                                let (closest, bary) = closest_point_on_tri(p, ba, bb, bc);
                                let delta = p - closest;
                                let d2 = delta.length_squared();
                                if d2 > max_dist_sq {
                                    continue;
                                }
                                let bn = tri_normals[ti];
                                let signed = delta.dot(bn);
                                if signed < neg_tol || signed > max_dist {
                                    continue;
                                }
                                // Accept outer garment shell (vn.dot(bn) > 0.25) and paired inner
                                // lining (vn.dot(bn) < -0.25) so double-walled sweaters move as
                                // one coherent layer, while rejecting perpendicular tabs/lapels.
                                if vn != Vec3::ZERO && vn.dot(bn).abs() < 0.22 {
                                    continue;
                                }
                                // Slightly favor outward-aligned normals and closer matches.
                                let score = d2 + if vn.dot(bn) < 0.0 { 1e-5 * scale * scale } else { 0.0 };
                                if best.is_none_or(|b| score < b.0) {
                                    best = Some((score, tid, bary, delta, signed));
                                }
                            }
                        }
                    }
                }

                if let Some((_, tid, bary, delta, signed)) = best {
                    let dist = delta.length();
                    let q_dist = 1.0 - smoothstep(full_dist, max_dist, dist);
                    // Taper adherence smoothly as limb/head weight approaches 0.55 so sleeve
                    // roots and necklines blend seamlessly without creases.
                    let q_bone = 1.0 - smoothstep(0.25, 0.55, inp.limb_head_weights[vi]);
                    let q = q_dist * q_bone;
                    if q > 0.02 {
                        let frame = out.body_tris[tid as usize].rest_frame;
                        let offset_local = frame.transpose() * delta;
                        let min_clr = signed.clamp(0.0012 * scale, 0.012 * scale);
                        raw_match[vi] = Some((tid, bary, offset_local, min_clr, q));
                        q_arr[vi] = q;
                    }
                }
            }

            // Require continuity along garment surface: isolated single-vertex matches with no
            // matched neighbors are dropped, and weights are smoothed along surface edges only.
            let mut q_smooth = q_arr.clone();
            for _ in 0..3 {
                let prev = q_smooth.clone();
                for vi in 0..n_verts {
                    if raw_match[vi].is_none() || adj[vi].is_empty() {
                        q_smooth[vi] = 0.0;
                        continue;
                    }
                    let mut sum = prev[vi] * 2.0;
                    let mut cnt = 2.0f32;
                    for &nb in &adj[vi] {
                        sum += prev[nb];
                        cnt += 1.0;
                    }
                    q_smooth[vi] = (sum / cnt).min(prev[vi]);
                }
            }

            let mut vertices = Vec::new();
            let mut v_to_seated: HashMap<usize, usize> = HashMap::new();
            let mut req_groups_set: HashSet<usize> = HashSet::new();
            for vi in 0..n_verts {
                let q = q_smooth[vi];
                if q <= 0.04 {
                    continue;
                }
                let Some((tid, bary, offset_local, min_clr, _)) = raw_match[vi] else {
                    continue;
                };
                // Drop completely isolated matches.
                if adj[vi].iter().all(|&nb| q_smooth[nb] <= 0.04) {
                    continue;
                }
                v_to_seated.insert(vi, vertices.len());
                req_groups_set.insert(out.body_tris[tid as usize].vertex_group);
                for k in 0..out.body_tris[tid as usize].neighbor_count as usize {
                    let nb_tid = out.body_tris[tid as usize].neighbors[k] as usize;
                    req_groups_set.insert(out.body_tris[nb_tid].vertex_group);
                }
                vertices.push(SeatedVertex {
                    vert: vi as u32,
                    body_tri: tid,
                    bary,
                    offset_local,
                    min_clearance: min_clr,
                    weight: q,
                });
            }

            if vertices.is_empty() {
                continue;
            }

            // Collect coarse cloth triangles with seated vertices for interior centroid contact.
            let mut interior_tris = Vec::new();
            for tri in inp.indices.chunks_exact(3) {
                let [ia, ib, ic] = [tri[0] as usize, tri[1] as usize, tri[2] as usize];
                let s_list = [v_to_seated.get(&ia), v_to_seated.get(&ib), v_to_seated.get(&ic)];
                let best_s = s_list
                    .into_iter()
                    .flatten()
                    .map(|&si| &vertices[si])
                    .max_by(|a, b| a.weight.total_cmp(&b.weight));
                let Some(rep) = best_s else { continue };
                let max_e = pos[ia]
                    .distance(pos[ib])
                    .max(pos[ib].distance(pos[ic]))
                    .max(pos[ic].distance(pos[ia]));
                if max_e >= coarse_edge {
                    interior_tris.push(SeatedTri {
                        verts: [tri[0], tri[1], tri[2]],
                        body_tri: rep.body_tri,
                        min_clearance: rep.min_clearance,
                        max_weight: rep.weight,
                    });
                }
            }

            let mut required_body_groups: Vec<usize> = req_groups_set.into_iter().collect();
            required_body_groups.sort_unstable();
            out.parts.insert(
                inp.part_index,
                PartSeating {
                    vertices,
                    interior_tris,
                    required_body_groups,
                },
            );
        }

        out
    }

    /// Apply seated garment correction into `cloth_out` (normalized model space) using the
    /// already-skinned body vertex groups.
    ///
    /// - `cloth_out`: starts as the final skinned garment positions (including any SpringBone sway).
    /// - `cloth_pre_sway`: optional skinned garment positions in the same pose *before* SpringBone
    ///   sway; when provided, the secondary-motion residual `(cloth_out - cloth_pre_sway)` is
    ///   preserved on top of the body-seated anchor without double-applying morphs.
    /// - `body_group_points`: lookup returning the posed body positions for a `vertex_group`.
    pub(super) fn apply<'a>(
        &self,
        part_index: usize,
        cloth_out: &mut [Vec3],
        cloth_pre_sway: Option<&[Vec3]>,
        body_group_points: impl Fn(usize) -> Option<&'a [Vec3]>,
        scale: f32,
    ) -> bool {
        let Some(ps) = self.parts.get(&part_index) else {
            return false;
        };

        let eval_tri = |tid: u32| -> Option<([Vec3; 3], Mat3)> {
            let bt = self.body_tris.get(tid as usize)?;
            let pts = body_group_points(bt.vertex_group)?;
            let [a, b, c] = bt.verts.map(|i| pts.get(i as usize).copied());
            let (a, b, c) = (a?, b?, c?);
            let frame = tri_frame(a, b, c).unwrap_or(bt.rest_frame);
            Some(([a, b, c], frame))
        };

        let max_push = 0.045 * scale;
        let back_tol = -0.025 * scale;

        // Pass 1: reconstruct body-seated anchor + preserve sway residual + local vertex contact.
        for sv in &ps.vertices {
            let vi = sv.vert as usize;
            if vi >= cloth_out.len() {
                continue;
            }
            let Some(([a, b, c], frame)) = eval_tri(sv.body_tri) else {
                continue;
            };
            let b_pt = a * sv.bary[0] + b * sv.bary[1] + c * sv.bary[2];
            let anchor = b_pt + frame * sv.offset_local;
            let g_pose = cloth_out[vi];
            let residual = cloth_pre_sway
                .and_then(|pre| pre.get(vi).copied())
                .map_or(Vec3::ZERO, |g_base| g_pose - g_base);
            let target = anchor + residual;
            let mut p = g_pose.lerp(target, sv.weight);

            // One-sided local contact against anchor body triangle and its neighbors.
            let bt = &self.body_tris[sv.body_tri as usize];
            let mut best_pen = 0.0f32;
            let mut best_n = Vec3::ZERO;
            let mut check_body_tri = |check_tid: u32| {
                if let Some(([ta, tb, tc], tf)) = eval_tri(check_tid) {
                    let (cp, _) = closest_point_on_tri(p, ta, tb, tc);
                    let delta = p - cp;
                    let n = tf.z_axis;
                    let signed = delta.dot(n);
                    let tang_sq = (delta - n * signed).length_squared();
                    if signed >= back_tol && signed < sv.min_clearance && tang_sq < (0.03 * scale).powi(2) {
                        let pen = sv.min_clearance - signed;
                        if pen > best_pen {
                            best_pen = pen;
                            best_n = n;
                        }
                    }
                }
            };
            check_body_tri(sv.body_tri);
            for k in 0..bt.neighbor_count as usize {
                check_body_tri(bt.neighbors[k]);
            }
            if best_pen > 0.0 {
                p += best_n * (best_pen.min(max_push) * sv.weight);
            }
            cloth_out[vi] = p;
        }

        // Pass 2: interior centroid check for coarse garment triangles (catches skin protruding
        // between three cloth vertices and distributes pushout across the triangle's vertices).
        for st in &ps.interior_tris {
            let [ia, ib, ic] = st.verts.map(|i| i as usize);
            if ia >= cloth_out.len() || ib >= cloth_out.len() || ic >= cloth_out.len() {
                continue;
            }
            let mid = (cloth_out[ia] + cloth_out[ib] + cloth_out[ic]) * (1.0 / 3.0);
            let bt = &self.body_tris[st.body_tri as usize];
            let mut best_pen = 0.0f32;
            let mut best_n = Vec3::ZERO;
            let mut check_body_tri = |check_tid: u32| {
                if let Some(([ta, tb, tc], tf)) = eval_tri(check_tid) {
                    let (cp, _) = closest_point_on_tri(mid, ta, tb, tc);
                    let delta = mid - cp;
                    let n = tf.z_axis;
                    let signed = delta.dot(n);
                    let tang_sq = (delta - n * signed).length_squared();
                    if signed >= back_tol && signed < st.min_clearance && tang_sq < (0.03 * scale).powi(2) {
                        let pen = st.min_clearance - signed;
                        if pen > best_pen {
                            best_pen = pen;
                            best_n = n;
                        }
                    }
                }
            };
            check_body_tri(st.body_tri);
            for k in 0..bt.neighbor_count as usize {
                check_body_tri(bt.neighbors[k]);
            }
            if best_pen > 0.0 {
                let shift = best_n * (best_pen.min(max_push) * st.max_weight);
                cloth_out[ia] += shift;
                cloth_out[ib] += shift;
                cloth_out[ic] += shift;
            }
        }

        true
    }
}
