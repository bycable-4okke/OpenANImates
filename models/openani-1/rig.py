"""Generated keyframes -> joint rotations for any humanoid GLB / VRM 0.x / VRM 1.0 avatar.

A keyframe of the generator holds 61 local rotations of its own T-pose humanoid skeleton.
The host expects, for every driven humanoid joint, the world-space rotation away from the
avatar's rest pose (in a basis where +X is character left, +Y up, +Z toward the viewer),
expressed relative to the nearest driven humanoid joint above it.

Because identity rotations in the generator correspond to the canonical T-pose, the world
delta from T-pose is purely `UPRIGHT * mirrored(world[bone]) * UPRIGHT.inv()` — completely
independent of bone names or single-avatar calibration tables. If an avatar's rest pose
already lowers its arms (A-pose) or tilts them away from horizontal, we measure the rest
pose geometrically and compensate automatically so arms never over-rotate.
"""
import json
import struct

import numpy as np
from scipy.spatial.transform import Rotation as R

PARENTS = (-1, 0, 1, 2, 3, 4, 5, 6, 7, 5, 9, 10, 11, 12, 13, 14, 12, 16, 17,
           12, 19, 20, 21, 12, 23, 24, 25, 12, 27, 28, 29, 5, 31, 32, 33, 34, 35,
           36, 34, 38, 39, 34, 41, 42, 43, 34, 45, 46, 47, 34, 49, 50, 51, 0, 53,
           54, 55, 0, 57, 58, 59)

# Standard VRM / glTF humanoid bone name -> generator bone index (0..60).
# Supports both VRM 1.0 thumb naming (Metacarpal/Proximal/Distal) and VRM 0.x
# (Proximal/Intermediate/Distal) cleanly.
HUMANOID_TO_BONE = {
    "hips": 0,
    "spine": 2,
    "chest": 5,
    "upperChest": 5,
    "neck": 6,
    "head": 8,
    # Left arm & fingers
    "leftShoulder": 9,
    "leftUpperArm": 10,
    "leftLowerArm": 11,
    "leftHand": 12,
    "leftThumbMetacarpal": 13,
    "leftThumbProximal": 14,
    "leftThumbDistal": 15,
    "leftIndexProximal": 16,
    "leftIndexIntermediate": 17,
    "leftIndexDistal": 18,
    "leftMiddleProximal": 20,
    "leftMiddleIntermediate": 21,
    "leftMiddleDistal": 22,
    "leftRingProximal": 24,
    "leftRingIntermediate": 25,
    "leftRingDistal": 26,
    "leftLittleProximal": 28,
    "leftLittleIntermediate": 29,
    "leftLittleDistal": 30,
    # Right arm & fingers
    "rightShoulder": 31,
    "rightUpperArm": 32,
    "rightLowerArm": 33,
    "rightHand": 34,
    "rightThumbMetacarpal": 35,
    "rightThumbProximal": 36,
    "rightThumbDistal": 37,
    "rightIndexProximal": 38,
    "rightIndexIntermediate": 39,
    "rightIndexDistal": 40,
    "rightMiddleProximal": 42,
    "rightMiddleIntermediate": 43,
    "rightMiddleDistal": 44,
    "rightRingProximal": 46,
    "rightRingIntermediate": 47,
    "rightRingDistal": 48,
    "rightLittleProximal": 50,
    "rightLittleIntermediate": 51,
    "rightLittleDistal": 52,
    # Legs
    "leftUpperLeg": 53,
    "leftLowerLeg": 54,
    "leftFoot": 55,
    "leftToes": 56,
    "rightUpperLeg": 57,
    "rightLowerLeg": 58,
    "rightFoot": 59,
    "rightToes": 60,
}

UPRIGHT = R.from_euler("x", 180, degrees=True)
UPRIGHT_INV = UPRIGHT.inv()


def mirrored(rotation):
    """A rotation of the left-handed Unity world as the right-handed avatar sees it."""
    quat = np.atleast_2d(rotation.as_quat()) * [1, -1, -1, 1]
    return R.from_quat(quat)


def _extract_humanoid(document):
    """Read standard humanoid bone mapping from VRM 1.0, VRM 0.x, or glTF extras."""
    nodes = document.get("nodes", [])
    n_nodes = len(nodes)
    humanoid = {}

    exts = document.get("extensions", {})
    vrm1 = exts.get("VRMC_vrm", {}).get("humanoid", {}).get("humanBones")
    if isinstance(vrm1, dict):
        for name, entry in vrm1.items():
            idx = entry.get("node") if isinstance(entry, dict) else None
            if isinstance(idx, int) and 0 <= idx < n_nodes:
                humanoid[name] = idx

    vrm0 = exts.get("VRM", {}).get("humanoid", {}).get("humanBones")
    if isinstance(vrm0, list):
        for entry in vrm0:
            if not isinstance(entry, dict):
                continue
            name, idx = entry.get("bone"), entry.get("node")
            if isinstance(name, str) and isinstance(idx, int) and 0 <= idx < n_nodes:
                humanoid.setdefault(name, idx)

    if not humanoid:
        extra = document.get("extras", {}).get("openanimates", {}).get("humanoid")
        if isinstance(extra, dict):
            for name, idx in extra.items():
                if isinstance(idx, int) and 0 <= idx < n_nodes:
                    humanoid[name] = idx

    is_vrm0 = "VRM" in exts and "VRMC_vrm" not in exts
    return humanoid, is_vrm0


def _world_positions(nodes, parent, is_vrm0):
    """Compute world-space rest positions of every node in the host's upright basis."""
    n = len(nodes)
    # Build topological order (parents before children)
    children = [[] for _ in range(n)]
    for i, node in enumerate(nodes):
        for c in node.get("children", []):
            children[i].append(c)
    order = []
    stack = [i for i in range(n) if i not in parent]
    while stack:
        u = stack.pop()
        order.append(u)
        stack.extend(children[u])

    basis = np.diag([-1.0, 1.0, -1.0, 1.0]) if is_vrm0 else np.eye(4)
    worlds = [None] * n
    for i in order:
        node = nodes[i]
        M = np.eye(4, dtype=np.float64)
        rot = node.get("rotation")
        scl = node.get("scale", [1.0, 1.0, 1.0])
        trn = node.get("translation", [0.0, 0.0, 0.0])
        if rot is not None:
            M[:3, :3] = R.from_quat(rot).as_matrix() * np.asarray(scl, dtype=np.float64)[None, :]
        else:
            M[:3, :3] = np.diag(scl)
        M[:3, 3] = trn
        worlds[i] = basis @ M if i not in parent else worlds[parent[i]] @ M
    return [w[:3, 3] for w in worlds]


def _rot_arc(u, v):
    """Shortest scipy Rotation taking unit vector u to unit vector v."""
    u = np.asarray(u, dtype=np.float64)
    v = np.asarray(v, dtype=np.float64)
    nu, nv = np.linalg.norm(u), np.linalg.norm(v)
    if nu < 1e-8 or nv < 1e-8:
        return R.identity()
    u, v = u / nu, v / nv
    dot = float(np.clip(np.dot(u, v), -1.0, 1.0))
    if dot > 1.0 - 1e-7:
        return R.identity()
    if dot < -1.0 + 1e-7:
        axis = np.cross(u, [0.0, 0.0, 1.0])
        if np.linalg.norm(axis) < 1e-6:
            axis = np.cross(u, [0.0, 1.0, 0.0])
        return R.from_rotvec(np.pi * axis / np.linalg.norm(axis))
    axis = np.cross(u, v)
    angle = np.arccos(dot)
    return R.from_rotvec(angle * axis / np.linalg.norm(axis))


class Rig:
    def __init__(self, avatar, constants=None, joints=None):
        with open(avatar, "rb") as source:
            source.read(12)
            size, _ = struct.unpack("<I4s", source.read(8))
            document = json.loads(source.read(size))
        nodes = document.get("nodes", [])
        parent = {child: index for index, node in enumerate(nodes) for child in node.get("children", [])}
        humanoid, is_vrm0 = _extract_humanoid(document)
        if not humanoid:
            raise ValueError(f"avatar has no humanoid bone mapping (VRM / VRMC_vrm / extras): {avatar}")

        # Build humanoid name -> generator bone index for this avatar.
        bone_for = dict(HUMANOID_TO_BONE)
        # If the model uses VRM 0.x thumb naming (Proximal/Intermediate/Distal without Metacarpal),
        # map them cleanly to generator thumb bones.
        for side, base in (("left", 13), ("right", 35)):
            if f"{side}ThumbMetacarpal" not in humanoid and f"{side}ThumbIntermediate" in humanoid:
                bone_for[f"{side}ThumbProximal"] = base
                bone_for[f"{side}ThumbIntermediate"] = base + 1
                bone_for[f"{side}ThumbDistal"] = base + 2
        # If both chest and upperChest exist, split spine/chest/upperChest cleanly across generator spine bones
        # (bone 5 `Chest_M` is the true parent of neck=6, leftShoulder=9, rightShoulder=31 in PARENTS).
        if "chest" in humanoid and "upperChest" in humanoid:
            bone_for["spine"] = 1
            bone_for["chest"] = 3
            bone_for["upperChest"] = 5

        # Measure limb, clavicle, and thumb rest geometry so A-pose arms, axial forearm/upper-arm roll,
        # pre-sloped/long clavicles, and narrow shoulders calibrate automatically without per-model tables.
        pos = _world_positions(nodes, parent, is_vrm0)
        hips_idx = humanoid.get("hips")
        neck_idx = humanoid.get("neck", humanoid.get("head"))
        foot_ys = [pos[humanoid[k]][1] for k in ("leftFoot", "rightFoot") if k in humanoid]
        body_span = (
            max(float(pos[neck_idx][1] - min(foot_ys)), 0.80)
            if (neck_idx is not None and foot_ys)
            else 1.35
        )
        hips_x = float(pos[hips_idx][0]) if hips_idx is not None else 0.0

        self._clavicle_meta = {}
        self._arm_abduct = {}
        straighten = {}
        for side, sign in (("left", 1.0), ("right", -1.0)):
            target_dir = np.array([sign, 0.0, 0.0], dtype=np.float64)
            sh = humanoid.get(f"{side}Shoulder")
            ua = humanoid.get(f"{side}UpperArm")
            la = humanoid.get(f"{side}LowerArm")
            ha = humanoid.get(f"{side}Hand")
            if sh is not None and ua is not None:
                cvec = pos[ua] - pos[sh]
                clen = float(np.linalg.norm(cvec))
                if clen > 1e-4:
                    celev = float(np.arcsin(np.clip(cvec[1] / clen, -1.0, 1.0)))
                    self._clavicle_meta[f"{side}Shoulder"] = (sign, clen, celev)
            if ua is not None:
                ua_ratio = abs(float(pos[ua][0]) - hips_x) / body_span
                # Generator T-pose shoulder half-width / neck-to-ankle span is ~0.118; narrower avatars
                # receive proportional outward clearance ONLY when arms hang down beside the ribcage.
                abduct = float(np.clip((0.118 - ua_ratio) * 3.8, np.radians(2.0), np.radians(8.5)))
                self._arm_abduct[side] = (sign, abduct)

            cur_ua = R.identity()
            if ua is not None and la is not None:
                vec = pos[la] - pos[ua]
                # Only straighten if the arm is noticeably tilted away from T-pose (> 4 deg).
                arc = _rot_arc(vec, target_dir)
                if float(np.asarray(arc.magnitude()).item()) > np.radians(4.0):
                    cur_ua = arc
            cur_la = cur_ua
            if la is not None and ha is not None:
                vec = cur_ua.apply(pos[ha] - pos[la])
                arc = _rot_arc(vec, target_dir)
                if float(np.asarray(arc.magnitude()).item()) > np.radians(4.0):
                    cur_la = arc * cur_ua

            # Align axial roll around target_dir ([+-1, 0, 0]) using the hand knuckle plane
            # (IndexProximal - LittleProximal -> +Z in canonical palm-down T-pose), eliminating
            # the ~12 deg upper-arm twist left by pure swing on bent Daz/Rigify A-poses.
            idx_p = humanoid.get(f"{side}IndexProximal")
            lit_p = humanoid.get(f"{side}LittleProximal")
            roll_rv = None
            if idx_p is not None and lit_p is not None:
                knuckle = cur_la.apply(pos[idx_p] - pos[lit_p])
                knuckle[0] = 0.0
                if np.linalg.norm(knuckle) > 1e-3:
                    roll_q = _rot_arc(knuckle, [0.0, 0.0, 1.0])
                    rv = roll_q.as_rotvec()
                    ang = float(np.linalg.norm(rv))
                    if ang > np.radians(1.5) and ang <= np.radians(30.0):
                        roll_rv = rv
            elif ua is not None and la is not None and ha is not None:
                fore_raw = cur_ua.apply(pos[ha] - pos[la])
                flen = float(np.linalg.norm(fore_raw))
                bend = fore_raw.copy()
                bend[0] = 0.0
                if flen > 1e-4 and np.linalg.norm(bend) / flen > 0.08:
                    roll_q = _rot_arc(bend, [0.0, 0.0, 1.0])
                    rv = roll_q.as_rotvec()
                    ang = float(np.linalg.norm(rv))
                    if ang > np.radians(1.5) and ang <= np.radians(30.0):
                        roll_rv = rv
            if roll_rv is not None:
                # Keep forearm/wrist pronation alignment strictly on LowerArm/Hand so
                # upper-arm bind rotation does not twist the deltoid/armpit.
                cur_la = R.from_rotvec(roll_rv) * cur_la

            straighten[f"{side}UpperArm"] = cur_ua
            straighten[f"{side}LowerArm"] = cur_la
            straighten[f"{side}Hand"] = cur_la
            cur = cur_la
            # Inherit hand straightening onto fingers; also straighten thumbs whose bind pose
            # is already angled forward (standard VRM 45 deg thumb vs canonical [+-1, 0, 0]).
            for finger in ("Index", "Middle", "Ring", "Little"):
                for joint in ("Proximal", "Intermediate", "Distal"):
                    straighten[f"{side}{finger}{joint}"] = cur
            thumb_names = (
                (f"{side}ThumbMetacarpal", f"{side}ThumbProximal", f"{side}ThumbDistal")
                if f"{side}ThumbMetacarpal" in humanoid
                else (f"{side}ThumbProximal", f"{side}ThumbIntermediate", f"{side}ThumbDistal")
            )
            t0, t1, t2 = (humanoid.get(n) for n in thumb_names)
            thumb_rot = cur
            if t0 is not None and t1 is not None:
                tvec = cur.apply(pos[t1] - pos[t0])
                arc = _rot_arc(tvec, target_dir)
                if float(np.asarray(arc.magnitude()).item()) > np.radians(8.0):
                    thumb_rot = arc * cur
            for n in thumb_names:
                straighten[n] = thumb_rot

        # The host (`src/desktop/rig.rs:apply_live`) leaves `hips` and leg joints stationary on the
        # floor, so `hips` MUST NOT be placed as `above` of `spine` (otherwise `out["spine"]` gets
        # pre-multiplied by `away[hips].inv()`, tilting the shoulders at rest and throwing elbows
        # backward when the pelvis leans into gestures like `heart-cheek`).
        order = [
            (node, name)
            for name, node in sorted(humanoid.items())
            if name in bone_for
            and name != "hips"
            and not name.endswith(("Leg", "Foot", "Toes"))
            and (joints is None or name in joints)
        ]
        # Parents first: walk every driven humanoid joint up to the nearest driven humanoid joint above it.
        node_to_name = {node: name for node, name in order}
        placed = {}
        pending = dict(order)
        self.joints = []  # (humanoid_name, generator_bone, straighten_rot, parent_joint_index_or_-1)
        while pending:
            progressed = False
            for node, name in list(pending.items()):
                above = parent.get(node)
                while above is not None and above not in node_to_name:
                    above = parent.get(above)
                if above is None or above in placed:
                    placed[node] = len(self.joints)
                    self.joints.append((
                        name,
                        bone_for[name],
                        straighten.get(name, R.identity()),
                        -1 if above is None else placed[above],
                    ))
                    del pending[node]
                    progressed = True
            if not progressed:
                break
        self._body_scale = body_span / 1.35
        self._heart_arms = {}
        for side in ("left", "right"):
            ua = humanoid.get(f"{side}UpperArm")
            la = humanoid.get(f"{side}LowerArm")
            ha = humanoid.get(f"{side}Hand")
            if ua is not None and la is not None and ha is not None:
                p_ua = np.asarray(pos[ua], dtype=np.float64)
                p_la = np.asarray(pos[la], dtype=np.float64)
                p_ha = np.asarray(pos[ha], dtype=np.float64)
                sh = humanoid.get(f"{side}Shoulder")
                p_sh = np.asarray(pos[sh], dtype=np.float64) if sh is not None else p_ua
                ch_idx = humanoid.get("upperChest", humanoid.get("chest", humanoid.get("spine")))
                p_ch = np.asarray(pos[ch_idx], dtype=np.float64) if ch_idx is not None else np.zeros(3)
                self._heart_arms[side] = {
                    "ch_to_sh": p_sh - p_ch,
                    "sh_to_ua": p_ua - p_sh,
                    "ua_to_la": p_la - p_ua,
                    "la_to_ha": p_ha - p_la,
                }
        self._joint_index = {name: idx for idx, (name, _, _, _) in enumerate(self.joints)}

    def rotations(self, frames, heart_weight=None):
        """[T,427] keyframes -> {joint: [T,4] xyzw} for the host."""
        quats = np.asarray(frames, np.float64)[:, 183:].reshape(len(frames), 61, 4)
        T = len(frames)
        hw = (
            np.clip(np.asarray(heart_weight, dtype=np.float64), 0.0, 1.0)
            if heart_weight is not None
            else np.zeros(T, dtype=np.float64)
        )
        has_heart = bool(np.any(hw > 1e-3))
        world = []
        for bone, above in enumerate(PARENTS):
            local = R.from_quat(quats[:, bone][:, [1, 2, 3, 0]])
            world.append(local if above < 0 else world[above] * local)
        # Strip global Y-heading drift from root `hips` so the upper body always faces +Z in the
        # host window while preserving exact generator world orientations for spine, head, and hands.
        hips_up = UPRIGHT * mirrored(world[0]) * UPRIGHT_INV
        hips_fwd = hips_up.apply([0.0, 0.0, 1.0])
        yaw = np.arctan2(hips_fwd[:, 0], hips_fwd[:, 2])
        yaw_inv = R.from_rotvec(np.column_stack([np.zeros_like(yaw), -yaw, np.zeros_like(yaw)]))

        away, out = [], {}
        arm_hang_cache = {}
        for name, bone, to_tpose, above in self.joints:
            world_delta = yaw_inv * (UPRIGHT * mirrored(world[bone]) * UPRIGHT_INV)
            # Keep spine/chest level and front-facing during symmetric two-handed heart gestures
            # so left/right shoulders never tilt to different heights.
            if has_heart and name in ("spine", "chest", "upperChest"):
                rv = world_delta.as_rotvec()
                keep = 1.0 - hw
                rv[:, 1] *= keep
                rv[:, 2] *= keep
                world_delta = R.from_rotvec(rv)
            # Compensate downward clavicle depression on pre-sloped / long clavicles
            if name in self._clavicle_meta and above >= 0:
                sign, clen, celev = self._clavicle_meta[name]
                chest_w = away[above]
                rv = (chest_w.inv() * world_delta).as_rotvec()
                len_scale = min(1.0, 0.085 / max(clen, 0.04))
                elev_rot = sign * rv[:, 2]
                if celev <= np.radians(1.0):
                    # Bind clavicle is already horizontal or downward-sloped: never compound downward drop
                    elev_rot = np.where(elev_rot < 0.0, np.maximum(elev_rot * 0.15, -np.radians(1.5)), elev_rot * len_scale)
                else:
                    min_drop = -min(celev * 0.65, np.radians(10.0))
                    elev_rot = np.where(elev_rot < 0.0, np.maximum(elev_rot * len_scale, min_drop), elev_rot * len_scale)
                rv_clamped = rv.copy()
                rv_clamped[:, 2] = sign * elev_rot
                rv_clamped[:, 1] *= len_scale
                rv_clamped[:, 0] *= 0.35 * len_scale
                if has_heart:
                    rv = rv_clamped * (1.0 - hw)[:, None] + rv * hw[:, None]
                else:
                    rv = rv_clamped
                world_delta = chest_w * R.from_rotvec(rv)
            # Gentle outward torso clearance ONLY when arms hang down beside the ribcage (fades to 0 in gestures).
            # In right-handed world (+X=left, +Y=up, +Z=front), rotating (0,-1,0) by +theta about +Z gives (+sin(theta), -cos(theta), 0),
            # so outward abduction is +sign * abduct * hang; apply the SAME delta to the entire arm subtree so elbow/wrist never bend sideways!
            elif name in ("leftUpperArm", "rightUpperArm"):
                side = "left" if name.startswith("left") else "right"
                if side in self._arm_abduct:
                    sign, abduct = self._arm_abduct[side]
                    arm_dir = world_delta.apply([sign, 0.0, 0.0])
                    t_low = np.clip((-arm_dir[:, 1] - 0.76) / 0.20, 0.0, 1.0)
                    t_out = np.clip((sign * arm_dir[:, 0] + 0.05) / 0.20, 0.0, 1.0)
                    u = t_low * t_out
                    hang = u * u * (3.0 - 2.0 * u)
                    if np.any(hang > 1e-4):
                        z_ang = sign * abduct * hang
                        abd_rot = R.from_rotvec(np.column_stack([np.zeros_like(z_ang), np.zeros_like(z_ang), z_ang]))
                        arm_hang_cache[side] = abd_rot
                        world_delta = abd_rot * world_delta
            elif name.startswith(("left", "right")) and any(
                k in name for k in ("LowerArm", "Hand", "Thumb", "Index", "Middle", "Ring", "Little")
            ):
                side = "left" if name.startswith("left") else "right"
                abd_rot = arm_hang_cache.get(side)
                if abd_rot is not None:
                    world_delta = abd_rot * world_delta

            away.append(world_delta * to_tpose)
            out[name] = (away[-1] if above < 0 else away[above].inv() * away[-1]).as_quat()

        # Analytical 2-bone symmetric wrist alignment during `heart` / `heart-send` so hands sit
        # at the exact same height and symmetric X spacing on any avatar's arm proportions.
        if has_heart and "left" in self._heart_arms and "right" in self._heart_arms:
            self._align_heart_arms(away, out, hw)
        return out

    def _align_heart_arms(self, away, out, hw):
        jidx = self._joint_index
        ch_name = "upperChest" if "upperChest" in jidx else ("chest" if "chest" in jidx else "spine")
        if ch_name not in jidx:
            return
        ch_rot = away[jidx[ch_name]]
        T = len(hw)
        wrists = {}
        shoulders = {}
        for side in ("left", "right"):
            ua_k, la_k = f"{side}UpperArm", f"{side}LowerArm"
            if ua_k not in jidx or la_k not in jidx:
                return
            g = self._heart_arms[side]
            sh_k = f"{side}Shoulder"
            sh_rot = away[jidx[sh_k]] if sh_k in jidx else ch_rot
            ua_rot = away[jidx[ua_k]]
            la_rot = away[jidx[la_k]]
            p_sh = ch_rot.apply(g["ch_to_sh"])
            p_ua = p_sh + sh_rot.apply(g["sh_to_ua"])
            p_la = p_ua + ua_rot.apply(g["ua_to_la"])
            p_ha = p_la + la_rot.apply(g["la_to_ha"])
            shoulders[side] = p_ua
            wrists[side] = p_ha

        mid_y = 0.5 * (wrists["left"][:, 1] + wrists["right"][:, 1])
        mid_z = 0.5 * (wrists["left"][:, 2] + wrists["right"][:, 2])
        # Target symmetric wrist X so curved index/thumb tips meet cleanly at x = 0.
        wrist_half_x = 0.056 * self._body_scale

        for side, sign in (("left", 1.0), ("right", -1.0)):
            ua_i = jidx[f"{side}UpperArm"]
            la_i = jidx[f"{side}LowerArm"]
            g = self._heart_arms[side]
            u1_rest = g["ua_to_la"]
            u2_rest = g["la_to_ha"]
            l1 = float(np.linalg.norm(u1_rest))
            l2 = float(np.linalg.norm(u2_rest))
            if l1 < 1e-4 or l2 < 1e-4:
                continue
            ua_rot = away[ua_i]
            la_rot = away[la_i]
            ua_mats = ua_rot.as_matrix()
            la_mats = la_rot.as_matrix()
            new_ua = ua_mats.copy()
            new_la = la_mats.copy()
            for t in range(T):
                w = float(hw[t])
                if w <= 1e-3:
                    continue
                p_s = shoulders[side][t]
                p_tgt = np.array([sign * wrist_half_x, mid_y[t], mid_z[t]], dtype=np.float64)
                to_t = p_tgt - p_s
                d = float(np.linalg.norm(to_t))
                d_clamped = float(np.clip(d, abs(l1 - l2) + 1e-3, l1 + l2 - 1e-3))
                if d < 1e-5:
                    continue
                dir_t = to_t / d
                cos_a = float(np.clip((l1 * l1 + d_clamped * d_clamped - l2 * l2) / (2.0 * l1 * d_clamped), -1.0, 1.0))
                sin_a = np.sqrt(max(0.0, 1.0 - cos_a * cos_a))
                # Symmetric outward-and-slightly-down elbow pole so elbows frame the heart naturally.
                pole = np.array([sign * 0.85, -0.50, 0.15], dtype=np.float64)
                perp = pole - np.dot(pole, dir_t) * dir_t
                pn = float(np.linalg.norm(perp))
                if pn < 1e-5:
                    continue
                perp /= pn
                elbow_dir = cos_a * dir_t + sin_a * perp
                p_e = p_s + elbow_dir * l1
                fore_dir = p_s + dir_t * d_clamped - p_e
                fn = float(np.linalg.norm(fore_dir))
                if fn < 1e-5:
                    continue
                fore_dir /= fn

                cur_u1 = ua_mats[t] @ u1_rest
                q_u1 = _rot_arc(cur_u1, elbow_dir)
                q_u1_blend = R.from_rotvec(q_u1.as_rotvec() * w)
                m_ua = q_u1_blend.as_matrix() @ ua_mats[t]

                # Carry forearm with upper arm delta, then swing forearm to exact target wrist.
                m_la_carry = q_u1_blend.as_matrix() @ la_mats[t]
                cur_u2 = m_la_carry @ u2_rest
                q_u2 = _rot_arc(cur_u2, fore_dir)
                q_u2_blend = R.from_rotvec(q_u2.as_rotvec() * w)
                m_la = q_u2_blend.as_matrix() @ m_la_carry

                new_ua[t] = m_ua
                new_la[t] = m_la

            away[ua_i] = R.from_matrix(new_ua)
            away[la_i] = R.from_matrix(new_la)
            ua_above = self.joints[ua_i][3]
            la_above = self.joints[la_i][3]
            out[f"{side}UpperArm"] = (away[ua_i] if ua_above < 0 else away[ua_above].inv() * away[ua_i]).as_quat()
            out[f"{side}LowerArm"] = (away[la_i] if la_above < 0 else away[la_above].inv() * away[la_i]).as_quat()
            ha_k = f"{side}Hand"
            if ha_k in jidx:
                ha_i = jidx[ha_k]
                ha_above = self.joints[ha_i][3]
                out[ha_k] = (away[ha_i] if ha_above < 0 else away[ha_above].inv() * away[ha_i]).as_quat()
