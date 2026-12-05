# Clean-Room Mathematical Specification: Skirt Dynamics & Upper-Garment Torso Fit

This specification defines the physical models, mathematical invariants, and integration contracts for `OpenANImates` (`src/desktop/skirt.rs`, `src/desktop/rig.rs`, and a new module `src/desktop/garment_fit.rs`).

> **Clean-Room Isolation Rule:** Implement strictly from first principles, standard published Position-Based Dynamics (PBD) mechanics, the open VRM 0.0 / 1.0 specification, and the existing `OpenANImates` source files listed below. Do NOT read or reference any files outside `/home/kosya/vibecoding/OpenANImates`, and do NOT read `docs/physics-vs-mateengine-research.md`, `docs/skirt_solver_spec.md`, or `src/desktop/body_seat.rs`.

---

## 1. Scope & Allowed Codebase Files

You may read and modify only:
- `src/desktop/skirt.rs`
- `src/desktop/rig.rs`
- `src/desktop/garment_fit.rs` (new file to create and wire into `src/desktop/rig.rs`)

You may read (read-only) for types and acceptance invariants:
- `src/desktop/wardrobe.rs`
- `src/profile.rs`
- `src/desktop/rig_cloth_acceptance.rs`
- `Cargo.toml`

Preserve all existing public/super signatures and working features:
- `Simulation::grab_hem` / `end_hem_grab` outward-locked pointer hem lift
- `ArmPivot` coherent sleeve root roll in `Chain::sway`
- `SwingResponse` calibrated root-translation pendulum response on standing skirts
- `SurfaceEdges::limit` & `lift_edges` post-interpolation stretch guard
- `allow_nylon` stockings tear toggle and existing IK / material pipelines in `rig.rs`

---

## 2. Part A — Skirt Mesh Solver (`src/desktop/skirt.rs`)

### 2.1 Problem Statement
In the baseline `Simulation::pose` Verlet/PBD loop:
1. **Elastic-to-Inertia Velocity Leakage:** Positional constraint corrections inside the substep (`links`, `folds`, `tether`) implicitly alter `(points[i] - previous[i]) / h` via a single post-pass `push = points[i] - pre_pass[i]` heuristic, which mixes elastic edge corrections with collider pushouts. On contact (`touched[i] == true`), elastic stretch/fold corrections during the 6–7 passes are discarded or misprojected relative to `previous[i]`, causing localized single-node popping/jumping.
2. **Sequential Multi-Collider Ping-Pong & Fast-Limb Axis Crossing:** `resolve_smooth` mutates `*point` sequentially across colliders. When two colliders (e.g., left/right thighs or pelvis + thigh) contact a particle from opposing sides, sequential pushouts fight one another. Furthermore, during a fast leg lift, evaluating closest-axis parameter only on the end-of-substep capsule allows a rapidly swinging capsule axis to cross past a node within a substep.
3. **Unaveraged Valence Scaling in `folds`:** Sequential 2-hop `folds` updates pull high-valence nodes harder than low-valence nodes.

### 2.2 Mathematical Specification

#### A1. Explicit Velocity-Reference Baseline (`vel_ref`)
Maintain a per-node substep reference position $p^{\text{vel}}_i \in \mathbb{R}^3$ alongside the solved position $x_i = \text{cloth.points}[i]$:

1. **Substep Prediction:**
   - For pinned or `held` nodes: $x_i = p^{\text{vel}}_i = \text{cloth.previous}[i] = \text{goal}_i$.
   - For free nodes (`!fixed[i]`):
     - Apply rigid waistband spin (`spin` around `pivot_prev`) and carrier translation (`along`) identically to both $x_i$ and `cloth.previous[i]`.
     - Compute pre-step velocity $v_i^{-} = (x_i - \text{cloth.previous}[i]) / h_{\text{prev}}$, apply air drag / damping (`keep * contact_drag`), gravity, and wind acceleration over substep $h$, and clamp speed to `speed`.
     - Set the velocity baseline **at the post-carry, pre-integration position**:
       $$p^{\text{vel}}_i \leftarrow x_i$$
     - Advance predicted position:
       $$x_i \leftarrow x_i + v_i^{+} h$$

2. **Direct Per-Constraint Velocity-Baseline Attenuation:**
   - Whenever an **internal non-contact constraint** modifies $x_i \leftarrow x_i + \Delta x_i$, immediately shift $p^{\text{vel}}_i$ by the damped share $\gamma \Delta x_i$ so internal elasticity does not convert positional projection into rebound velocity:
     - **Angular pose restoration** (`mesh.order` pass): $p^{\text{vel}}_i \leftarrow p^{\text{vel}}_i + \gamma_{\text{rest}} \Delta x_i$, with $\gamma_{\text{rest}} = 1.0$ if `leg_support` else `attenuation`.
     - **2-hop bending `folds`** (solved via **Jacobi averaging**: accumulate per-node shift $\Sigma \Delta x_i$ and count $n_i$, then apply $\bar{\Delta x}_i = \Sigma \Delta x_i / n_i$): shift $p^{\text{vel}}_i \leftarrow p^{\text{vel}}_i + \gamma_{\text{fold}} \bar{\Delta x}_i$ with $\gamma_{\text{fold}} = 0.85$ (or `1.0` when `leg_support`).
     - **Edge length `links`**: when shifting $x_a, x_b$ by $\Delta x_a, \Delta x_b$, shift $p^{\text{vel}}_a, p^{\text{vel}}_b$ by $\gamma_{\text{link}} \Delta x_{a,b}$, where $\gamma_{\text{link}} = 1.0$ if `leg_support` (or when clamping extension `stretch > 0` on a node with active/recent contact `touched` / `was_touched` / `contact_hold > 0.05`) and `attenuation` otherwise.
     - **Tether / reach / opposite-side slack clamps**: shift $p^{\text{vel}}_i$ by $\gamma_{\text{tether}} \Delta x_i$ with $\gamma_{\text{tether}} = 0.95$ (or `1.0` under `leg_support`).
   - **Collider Contact Projection (`ThighSupport::project` and `resolve_smooth`)**:
     - Modifies $x_i$ **ONLY** and does **NOT** shift $p^{\text{vel}}_i$!
     - Consequence: if a rising leg pushes $x_i$ outward from $p^{\text{vel}}_i$, $(x_i - p^{\text{vel}}_i)/h$ naturally equals the outward kinematic transport of the leg without accumulating multi-pass error!

3. **End-of-Substep Contact Velocity Filtering:**
   - Recover velocity from the clean baseline:
     $$v_i = \frac{x_i - p^{\text{vel}}_i}{h}$$
   - If node $i$ was contacted during the substep (`touched[i]` with unit contact normal $\hat{n}_i$ and effective collider velocity $u_i$ computed from `(curr_centre - prev_centre) / h` at the contacting collider's axial parameter $t \in [0, 1]$):
     - Relative velocity $v_{\text{rel}} = v_i - u_i$, normal speed $v_n = v_{\text{rel}} \cdot \hat{n}_i$, tangential velocity $v_t = v_{\text{rel}} - v_n \hat{n}_i$.
     - **Inward non-penetration:** if $v_n < 0$, set $v_n \leftarrow 0$.
     - **Outward depenetration pop suppression:** if $v_n > 0$, cap outward relative normal speed smoothly so static penetration recovery cannot launch a node off the surface (e.g., damp $v_n$ by `(1.0 - 0.85 * substep_scale).clamp(0.0, 0.35)` when `leg_support` or `was_touched[i]`, while keeping full $u_i \cdot \hat{n}_i$ so the node rides with a fast-lifting thigh!).
     - **Tangential friction:** scale $v_t$ by `friction_keep` (preserving exact `(1.0 - fabric.friction.clamp(0., 1.)).powf(substep_scale)` when `!lifted_mode` so calibrated standing swings match reference RMS, and applying enhanced lifted-leg friction + micro-creep static arrest when `static_hold` is true).
     - Reconstruct $v_i = u_i + v_n \hat{n}_i + v_t'$ and clamp $\|v_i\| \le \text{speed}$.
   - If `!touched[i]`, apply stationary `static_hold` envelope damping when `damp_env > 0`, clamp $\|v_i\| \le \text{speed}$, and set:
     $$\text{cloth.previous}[i] = x_i - v_i h$$

#### A2. Swept-Frame & Pinch-Safe Multi-Collider Contact (`resolve_smooth`)
1. **Swept Capsule Side Continuity:**
   - When `sw > 1e-4` and `prev_bodies.get(i)` is available for a leg collider (`is_leg`):
     - Evaluate closest point `pc` and axial ratio `prev_t` of `prev_point` on `prev_body`.
     - Transport `dir_prev = normalize(prev_point - pc)` into the current collider frame using the minimal rotation `rot = Quat::from_rotation_arc(prev_axis, curr_axis)` between capsule axes.
     - If `prev_point` was outside or on the exterior side of `prev_body` and the moving leg capsule swept across `*point` (`raw_n.dot(transported_dir) < 0.0`), blend/align the contact normal continuously toward `transported_dir` (and `pref_dir`) without discontinuous threshold jumps, ensuring the cloth stays on the exterior side of a fast-kicking thigh.
2. **Simultaneous Per-Group Jacobi Contact Averaging with Pinch Cancellation:**
   - Keep the two-stage ordering (`pass_legs == false` for pelvis/external colliders first, then `pass_legs == true` for leg capsules).
   - Within the leg-capsule stage (`pass_legs == true`), when `sw > 1e-4` and multiple leg capsules overlap `*point` simultaneously:
     - Evaluate each leg capsule against the **same** pre-leg-stage point $p_0$, recording each required push vector $\Delta p_m = (\text{centre}_m + \hat{n}_m \cdot \text{reach}_m) - p_0$, unit normal $\hat{n}_m$, and kinematic collider centre velocity $u_m = (\text{centre}_m - \text{prev\_centre}_m) / h$.
     - If $k = 1$, apply $\Delta p_1$ directly (exact single-collider projection).
     - If $k \ge 2$, compute mean push $\bar{\Delta p} = \frac{1}{k}\sum_{m=1}^k \Delta p_m$ and mean normal $\bar{n} = \frac{1}{k}\sum_{m=1}^k \hat{n}_m$. Scale the applied push by pinch cancellation $\sigma = \min(\|\bar{n}\|,\, 1.0)$:
       $$p \leftarrow p_0 + \sigma \, \bar{\Delta p}$$
       so two opposing thighs pinching cloth ($\bar{n} \to 0$) smoothly cancel opposing pushes instead of oscillating or ejecting the vertex!
   - Return `(touched, lifted_strength, contact_kinematics)` where `contact_kinematics` provides `(effective_normal, collider_velocity_u)` (or zero velocity when `prev_bodies` equals `bodies` in post-tick display projection).

---

## 3. Part B — VRM SpringBone Torso Classification & Rest-Invariant Garment Fit

### 3.1 VRM Torso Chain Classification (`src/desktop/rig.rs`)
1. **Root Cause:** In `bind_vrm_spring_bones` (`classify_root`), torso-parented bone chains (`has_ancestor(r, &torso_ancestors)`) currently return `VrmChainKind::Drape` whenever `grav >= 0.45 || drop >= 0.12`. Under VRM 0.0 / 1.0, a fitted torso garment (such as a sweater with `stiffiness = 3.0`, `gravityPower = 0.2`) has `drop >= 0.12` simply because the sweater spans the waist, NOT because it is a loose vertical cape. Misclassifying it as `Drape` overrides `gravity` to `>= 3.4` and aims bones toward world `-Y`, pulling the sweater straight through the belly on backward/lateral leans.
2. **Required Fix in `rig.rs` & `skirt.rs`:**
   - Pass each group's normalized stiffness `s` (or raw stiffness) into `classify_root` (or check `grav` and `s` at the call site): a torso-parented chain (`has_ancestor(r, &torso_ancestors)`, not arm-parented) must be classified as `VrmChainKind::Drape` **only when `grav >= 0.45` AND `s < 0.65`** (high-gravity loose capes/sleeves). Torso chains with `grav < 0.45` (such as `grav = 0.2, stiff = 3.0`) remain `VrmChainKind::Soft` (`chain.drape = false`).
   - In `vrm_fabric` for `VrmChainKind::Soft` (non-upright):
     - Respect authored gravity without artificial floor inflation: `fabric.gravity = if explicit_zero_gravity { 0.0 } else { (gravity_power.max(0.0) * g_len * 2.2).clamp(0.0, 2.0) };`
     - Scale `fabric.restoration` faithfully across full VRM stiffness `s in [0, 1]`: e.g. `[(0.24 + 0.46 * s).clamp(0.24, 0.70), (0.12 + 0.30 * s).clamp(0.12, 0.42)]`, so stiff VRM torso chains (`s = 0.75`) closely track their animated parent torso bone while still exhibiting subtle secondary motion.
   - In `Chain::sway` (`src/desktop/skirt.rs`): for non-panel chains (`!panel`), root bones (`bone.parent.is_none()`) already have `offset == Vec3::ZERO`, and child bones (`bone.parent.is_some()`) have exact segment length `bone.length`; ensure that when writing `world[bone.node]` for `PhysicsKind::UpperCloth` with `!chain.drape` and `!panel`, root translation offset is strictly zero so skinned joint origins on upper garments never drift away from their parent bind joints.

### 3.2 Rest-Invariant Torso Surface Guard (`src/desktop/garment_fit.rs`)

Create a self-contained module `src/desktop/garment_fit.rs` wired into `Rig` (`src/desktop/rig.rs`) to eliminate residual Linear Blend Skinning (LBS) torso skin poke-through on upper garments (both VRM models and `.glb` models without `SpringBone` extensions) during spine/chest leans.

#### B1. Bind-Time Construction (`GarmentFit::build`)
1. **Coordinate Space:** Work in `Rig`'s normalized render space (`rig.scaled(...)`, same space as `posed_part` output and `skirt::Simulation::pose`). Let `metre = rig.scale`.
2. **Torso Body Skin Surface:**
   - Identify body skin primitives: `(part.tags.role == Role::Skin || skin_bias(part_index)) && part.nylon.is_none()`.
   - Collect torso skin triangles whose rest centroid lies in the anatomical torso band:
     - Vertical range: `hips_y + 0.02 * metre <= c.y <= neck_y - 0.015 * metre`
     - Lateral range: `(c.x - hips_x).abs() <= shoulder_half * 1.15`
     - Exclude triangles weighted predominantly (`> 0.55`) to arm, leg, or head/neck bones (`leftUpperArm..`, `rightUpperArm..`, `leftUpperLeg..`, `rightUpperLeg..`, `neck`, `head`), so inner-armpit and thigh skin never act as torso colliders.
   - Weld coincident body skin vertices (within `0.1 mm * metre`) so UV splits on the body mesh share a single smooth normal, and compute **angle-weighted (or area-weighted) smooth vertex normals** $\hat{N}_u^{\text{rest}}$ on the welded body skin graph. Ensure torso normals point outward from the spine centerline `(hips_x, y, spine_z(y))` (flip if a body mesh has inverted winding).
3. **Candidate Upper-Garment Vertices:**
   - Eligible garment primitives: `!is_body_skin && !matches!(part.tags.role, Role::Skin | Role::Hair | Role::Stockings | Role::Skirt) && part.nylon.is_none()`.
     - Note: A combined primitive (like `0.Cloth` containing both sweater and skirt) has `Role::Plain` or `Role::Garment` while its vertex group may ALSO have an entry in `rig.skirts`. Such a primitive **IS** eligible, provided vertices driven by the skirt mesh (`skirt_mesh.can_grab(vi)` or `skirt_bone_weight > 0.25` or movable in `skirt_mesh`) are excluded per-vertex!
   - Per-vertex eligibility for vertex $v$ in an eligible garment primitive:
     1. Referenced by at least one triangle in `part.indices`.
     2. Bone-weight filter: `torso_or_upper_garment_weight >= 0.55`, `limb_or_head_weight <= 0.35`, `skirt_weight <= 0.20`, and not a movable vertex of `rig.skirts.get(&part.vertex_group)`.
     3. Rest-pose torso band: `hips_y + 0.025 * metre <= p_rest.y <= neck_y - 0.02 * metre` and `(p_rest.x - hips_x).abs() <= shoulder_half * 1.10`.
     4. Closest point $q^{\text{rest}}$ on the collected torso body triangles:
        - Unsigned distance $\|p_{\text{rest}} - q^{\text{rest}}\| \le 0.038 \cdot \text{metre}$ (`38 mm`).
        - Smooth interpolated body normal $\hat{n}^{\text{rest}} = \text{normalize}(b_0 \hat{N}_{i_0}^{\text{rest}} + b_1 \hat{N}_{i_1}^{\text{rest}} + b_2 \hat{N}_{i_2}^{\text{rest}})$.
        - Signed rest clearance $d_{\text{rest}}(v) = (p_{\text{rest}} - q^{\text{rest}}) \cdot \hat{n}^{\text{rest}} \ge -0.0010 \cdot \text{metre}$ (`-1.0 mm`). Any vertex deeper than `-1.0 mm` inside the body at rest (e.g., internal shorts, underwear, inner collar lining) is **excluded**!
        - If the garment has rest vertex normals, exclude inner-lining backfaces where `garment_rest_normal.dot(n_rest) < -0.25`.
4. **Strict Rest-Pose Zero-Shift Clearance Target:**
   - For every accepted garment vertex $v$, store:
     $$c_0(v) = \min\!\big(d_{\text{rest}}(v),\; 0.0025 \cdot \text{metre}\big) - 0.00005 \cdot \text{metre}$$
   - **Mathematical Guarantee:** At rest pose, runtime signed distance equals $d_{\text{rest}}(v) = c_0(v) + \ge 0.05\text{ mm} > c_0(v)$. Thus **zero vertices activate in rest pose**, guaranteeing `0.000 mm` rest-pose displacement and untouched authored normals!
5. **Welded Garment Adjacency for Smooth Fabric Diffusion:**
   - Build a local welded neighbor graph over the garment primitive's upper-torso vertices (including a 2-ring collar of adjacent non-skirt garment vertices so displacements feather smoothly to zero without a sharp step), grouping coincident UV-seam vertices (`<= 0.1 mm * metre`) so UV seams always move identically.

#### B2. Runtime Evaluation (`GarmentFit::apply`)
1. **True Posed Closest-Surface Query (No Fixed Bind-Triangle Plane Extrapolation):**
   - Given the posed body vertex positions `body_pts` for the required body `vertex_group`(s):
     - Recompute posed smooth welded body vertex normals $\hat{N}_u$ across the ~300–400 torso body triangles (takes microseconds).
     - Bucket posed torso triangles by their Y-interval `[y_min, y_max]` into uniform Y-bins (e.g., 16 bins across `[hips_y, neck_y]`) so each garment vertex only tests ~25–50 nearby triangles.
   - For each candidate garment vertex $v$ at current posed position $p_v$:
     - Find the exact closest point $q^*$ (minimizing $\|p_v - q\|^2$) across torso triangles overlapping $p_v.y \pm 0.045 \cdot \text{metre}$.
     - If $\|p_v - q^*\| > 0.042 \cdot \text{metre}$, skip ($v$ is nowhere near the torso skin).
     - Interpolate the posed smooth body normal $\hat{n}^*$ using the barycentric coordinates $(b_0, b_1, b_2)$ of $q^*$ on the winning triangle.
     - Compute true signed clearance:
       $$d(v) = (p_v - q^*) \cdot \hat{n}^*$$
     - If $d(v) < c_0(v)$, compute required outward shift for this vertex:
       $$\delta_v^{(0)} = \hat{n}^* \cdot \min\!\big(c_0(v) - d(v),\; 0.025 \cdot \text{metre}\big)$$
       (Strictly **one** shift per welded garment vertex — NEVER `+=` across multiple body triangles!)
2. **Weld-Coherent Jacobi Displacement Smoothing:**
   - If every $\delta_v^{(0)} == \mathbf{0}$ (e.g., standing/rest pose), return `false` immediately without allocating or touching vertices or normals!
   - Otherwise, run **2 Jacobi smoothing iterations** on the welded displacement vector $\delta$:
     - Each welded vertex averages its displacement with its 1-ring welded garment neighbors: $\delta_w^{\text{next}} = 0.5\,\delta_w + 0.5\,\bar{\delta}_{\text{nbr}(w)}$.
     - For any vertex that had active penetration ($d(v) < c_0(v)$), re-enforce $\delta_w^{\text{next}} \cdot \hat{n}^*_w \ge c_0(v) - d(v)$ so smoothing never allows skin to poke back through!
   - Apply $p_v \leftarrow p_v + \delta_{\text{weld}(v)}$ identically to all split UV vertices in each weld group.
3. **Preserving Author Normals & Combined Primitives in `rig.rs`:**
   - In `evaluate_inner` (`src/desktop/rig.rs`):
     - Ensure any body `vertex_group` needed by `garment_fit` is evaluated and kept alive until its dependent garment primitives finish rendering.
     - Compose cleanly on top of `skirt_points` if the garment primitive also has a dynamic skirt (`candidate_pts = skirt_points.unwrap_or(base)`), without mutating shared `groups[vg]` if another primitive shares `vg` without `garment_fit`.
     - When `garment_fit` returns `false` (no penetration occurred), use normal rendering with zero extra normal recomputation.
     - When `garment_fit` returns `true` (some torso vertices were pushed out), only rotate vertex normals (`Quat::from_rotation_arc(before_n, after_n)`) on vertices whose incident triangles actually changed (`max_corner_shift > 1e-5 * metre`), leaving all untouched vertices (collar, sleeves, buttons, face/skirt) with their exact original `skinned_normals`!

---

## 4. Quantitative Acceptance Targets

1. **Compilation & Existing Unit Tests:**
   - `cargo check --features desktop --bins` and `cargo test --features desktop --lib` pass with zero errors.
   - All existing `skirt::stand` and `skirt::strands` tests in `src/desktop/skirt.rs` pass (including `balancing_on_one_leg_does_not_restart_waistband_swing`, `fixed_ticks_follow_the_carrier_at_all_frame_rates`, `skirt_survives_full_720_dance_spin_without_twisting_or_freezing`, `skirt_drapes_over_rising_knee_without_flying_stiffening_or_inverting`, and `coarse_narrow_skirt_handles_fast_kick_side_lift_and_spin_without_spikes`).
2. **Skirt Velocity & Contact Stability:**
   - No single-node velocity spikes or tangential launch on fast 105° forward kicks or 70° side lifts (`max_jump <= 65 mm/frame`, stationary raised-leg hold oscillation `<= 8 mm/frame`, zero NaNs).
   - Dual-thigh pinch test (two opposing capsules closing around skirt cloth) produces bounded velocity and zero sideways ejection.
3. **Upper-Garment Fit & Rest Invariance:**
   - **Rest pose:** Maximum garment vertex shift from `GarmentFit` in neutral standing pose is **identically `0.000 mm`**, and `0` triangles alter authored normals at rest.
   - **Torso leans (±25°..30° forward, backward, and lateral spine/chest bends):** Active candidate torso garment vertices maintain signed clearance $\ge c_0(v) - 0.2\text{ mm}$ over posed torso skin triangles, UV-seam pairs have `0.000 mm` split divergence, and adjacent garment edges exhibit smooth strain without jagged steps.
