# Job A: Unified Skirt Cloth Solver Fix (`src/desktop/skirt.rs` ONLY)

## CRITICAL CONTEXT-BUDGET RULE
`src/desktop/skirt.rs` is 2951 lines (140 KB). **DO NOT read the entire file!**
Read ONLY these targeted line ranges:
- `1-125` (constants + `Swing::advance`)
- `300-470` (`margins`, `resolve_contact`, `FrameSteps`)
- `530-910` (`SurfaceEdges`, `Mesh::bind`)
- `1230-1350` (`carrier`, `Deformation`, `Cloth`)
- `1550-1925` (`Simulation::pose`, `resolve_bind`)
- `2880-2951` (end of `#[cfg(test)]`)
**DO NOT read or modify `Chain::sway` (`1930-2600`) or any public signature used by `rig.rs` (`Mesh::bind`, `Simulation::pose`, `Fabric`, `LegContact`).**

---

## Required Changes (6 Unified Components + Unit Tests)

### 1. Waist-Relative Adaptive Substeps
- In `Simulation::pose`, compute `rel_col_move` = max endpoint displacement of `bodies` relative to `cloth.bodies` AFTER removing waist carrier motion (`pivot_prev + delta_rot * (prev_p - pivot_prev) + travel`).
- Compute `subdiv = ((rel_col_move / (0.012 * scale)).ceil() as usize).clamp(SUBSTEPS, 6)` and `h = 1.0 / (FREQUENCY as usize * subdiv) as f32`.
- Update `Swing::advance` (`skirt.rs:89,96`) to accept `h: f32` instead of hardcoded `const SUBSTEP`.
- Scale per-substep angular restoration exponent to `SHEET_CORRECTIONS * (SUBSTEPS as f32 / subdiv as f32)` and contact friction keep factor to `friction_keep.powf(SUBSTEPS as f32 / subdiv as f32)`.
- When `rel_col_move ~ 0` (Ani root-motion tests and 360-deg rigid spins), `subdiv == SUBSTEPS (2)` -> bit-identical to current Ani behavior.

### 2. Contact-Safe Angular Restoration & XPBD Constraints
- Add `was_touched: Vec<bool>` on `Cloth` (copied from `touched` at the end of each substep; initialized/resized cleanly).
- In the angular restoration pass (`skirt.rs:1634-1682`):
  - When `was_touched[i] || was_touched[parent]`, skip hard `bend_limit` (`None`) and soften `restore_share` (`* 0.20`).
  - Cap single-substep angular restoration rotation to `<= 0.25 rad`.
  - Collision guard: if `candidate` penetrates any current substep collider, reject the inward restoration (keep pre-restoration `cloth.points[i]`) and let contact resolution slide smoothly on the surface.
- In the 6-pass XPBD loop (`skirt.rs:1686-1769`):
  - Skip `near` anti-bunching tether (`1737-1743`) whenever `touched[i] || was_touched[i]`.
  - Soften `folds` stiffness (`1691-1708`) by `0.20` whenever `touched[fold.a] || touched[fold.b] || was_touched[fold.a] || was_touched[fold.b]`.

### 3. Continuous, Leg-Axis-Aware, Neighbor-Coherent Contact Resolver
- Precompute per-node 1-ring neighbor list `neighbors: Vec<Vec<usize>>` on `Mesh` in `Mesh::bind` (from `links`).
- Replace discontinuous `resolve_contact` (`skirt.rs:349-405` — DELETE `+ out_dir * 0.35` and `if normal.dot(prev) < 0.0 { normal = prev }` snap branches!) with C0-continuous `resolve_smooth`:
  - `out_dir = (carried * node.out_rest).normalize_or_zero()`, `up_dir = (carried * Vec3::Y).normalize_or_zero()` (SE(3)-invariant across 360/720-deg spins).
  - Continuous `pref_dir(body, out_dir, up_dir)`:
    - For a capsule (`axis_len > 1e-4`, unit axis `u`):
      ```rust
      let lift = 1.0 - (-u.dot(up_dir)).clamp(0.0, 1.0);
      let out_perp = out_dir - u * out_dir.dot(u);
      let up_perp = up_dir - u * up_dir.dot(u);
      let pref = (out_perp + up_perp * (0.85 * lift)).try_normalize().or_else(|| out_dir.try_normalize());
      ```
    - For a sphere: `pref = out_dir.try_normalize()`.
  - Compute `raw_n = offset / d` and `depth_frac = (1.0 - d / reach).clamp(0.0, 1.0)`.
  - Build coherent fallback `fb_n` from weighted sum of:
    1. `guide`: radial direction of 1-ring neighbor centroid `nbr_avg` relative to `body` (when `|nbr_avg - nc| > 0.4 * reach`).
    2. `prev_side`: previous-substep radial direction against `prev_body`.
    3. `pref`: continuous leg-axis-aware exterior direction.
  - Smoothly blend `raw_n -> fb_n` as `d / reach -> 0` (when `d < 0.35 * reach`).
  - If `n.dot(pref) < 0.0` or `n.dot(guide) < 0.0`, apply a C0-continuous tangential slide along the component of `pref`/`guide` orthogonal to `n`, scaled by `(-dot) * (0.35 + 0.65 * depth_frac)` (strictly 0 at `dot == 0`, zero discontinuous flips/teleports).

### 4. Smooth Local-Neighborhood 2D Polar-Decomposition `turns[i]`
- Replace 1D spanning-tree `Quat::from_rotation_arc` updates (`skirt.rs:1675-1681, 1797-1816`) with 4-6 iterations of polar decomposition (`Mat3` rotational matching, matching `carrier()` at `skirt.rs:1242-1253`) over 1-ring `neighbors[i]`, matching `(rest[j] - rest[i]) -> (points[j] - points[i])`, seeded from `turns[parent]` and clamped `<= 1.35 rad` from `carried`.
- Must be exact identity at rest (`0.000 mm` rest error) and preserve outer/inner shell thickness rigidly across bends.

### 5. Delete `clear_midpoints` Completely + Analytical Chord-Sag Padding + Lag-Free Render Sync + Clean `resolve_bind` & `SurfaceEdges::limit`
- **DELETE** `SurfaceEdges::mid_checks` (`skirt.rs:536`), its construction (`564-575`), `SurfaceEdges::clear_midpoints` (`579-638`), and its call site (`1897-1898`) completely.
- **Analytical chord-sag padding baked into `margins`**:
  - In `Mesh::bind`, precompute per-vertex `max_edge[v]` (max incident rest triangle edge length, clamped `<= 0.068 * scale`) and per-node `max_edge[n]`.
  - When `max_edge > 0.022 * scale` (so Ani's fine ~19mm mesh gets `sag = 0.0`!), compute per-collider geometric chord sag:
    `sag = ((r * r + (0.5 * max_edge).powi(2)).sqrt() - r).clamp(0.0, 0.009 * scale)` (using capsule radius `r` at closest point on `rest_body`) and store `margins[i] = (base_radius + sag).min(clearance(rest_body[i], rest_point))`.
  - Guarantees `0.000 mm` rest-pose inflation and preserves `margin(outer) >= margin(inner)` on double-walled skirts.
- **Eliminate 1-tick lag desync on moving legs (`skirt.rs:1843-1847`)**:
  - Compute `eff_blend = self.steps.blend().max((rel_col_move / (0.015 * scale)).clamp(0.0, 1.0))`.
  - If any loose `shown_pos[n]` still penetrates current `bodies`, run 3 lightweight cohesive `links` + `resolve_smooth` passes on `shown_pos` (using `cloth.points[n]` as side reference) BEFORE skinning render vertices.
- **Smooth weighted-driver `resolve_bind` (`skirt.rs:1850-1886`)**:
  - Replace single nearest node `shown[bind.nodes[0].0].0` with C1-continuous weighted driver `driver = sum_k w_k * shown_pos[n_k]`.
  - Resolve contact via continuous `resolve_smooth` using `driver` as side reference and `bind.margins` (with chord-sag padding).
- **Clean `SurfaceEdges::limit` (`skirt.rs:640-668`)**:
  - Store `rest_len_sq` per edge; cap loose-loose edge limit to `animated_sq.min(rest_sq * 1.15_f32.powi(2)) * 1.06_f32.powi(2)`.
  - Move `copies` sync **AFTER** the final `contact(points)` call so UV seams are guaranteed `< 0.01 mm` and never re-split.

### 6. Fix `Mesh::bind` Waist Pin Theft Across Disconnected Components (`skirt.rs:740-749`)
- Compute welded connected components of active triangles (`movable` or `edge`) using quantized rest position (`1e-4 * scale`) so UV seams on one continuous cloth shell stay in the same component while physically separate belt straps/keepers/tabs get distinct component IDs.
- During node placement (`for pinned in [true, false]`), when `pinned == true`, check `taken` only against pinned nodes belonging to the **same welded component** (`comp[nodes[n].vertex] == comp[v]`).

### 7. Synthetic Unit Tests in `src/desktop/skirt.rs`
Add unit test(s) at the end of `#[cfg(test)] mod tests` testing:
1. A coarse 55-65mm-edge narrow-skirt stand (similar to Miyabi):
   - Idle rest: zero inflation (`max_err < 3.0 mm`, `v_pen <= 1.5 mm`).
   - Fast 105-deg forward kick + 90-deg knee bend (12f ramp, 45f hold, 30f lower, 60f settle): all finite, max stretch (edges >= 5mm) `<= 2.5x`, long edges (>= 30mm) `<= 1.25x`, max jump `<= 65 mm/f`, vertex penetration `<= 1.5 mm`, midpoint penetration `<= 4.0 mm`, settles `< 20 mm` from rest.
   - 70-deg sideways lift + hold + return (30f ramp, 30f hold, 30f lower, 60f settle): outer hem stays on top/outside of raised thigh while held (rises > 100mm, does not slip underneath), does not shovel inward across `x = 0` on lowering, max jump `<= 35 mm/f` (`<= 15 mm/f` held), settles `< 20 mm`.
   - 360-deg rigid spin + settle: settles cleanly without twist.
2. Disconnected belt-strap component preceding main skirt in vertex order: verify main skirt still receives full 360-deg waist pins without any unpinned hole.
All existing `skirt::*` tests MUST pass.
