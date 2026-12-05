#!/usr/bin/env python3
"""Generate universal T-pose delta knock clip (`src/desktop/knock_motion.json`) from UAL1.glb.

Matches `animates-linux/tools/build_ani_ual.py` (`class Knock` + `walk_back`, `HOLD_BEFORE=6`,
`HOLD_AFTER=9`, `RATE=30`) in OpenANImates canonical T-pose coordinates (+X left, +Y up, +Z forward).
"""
import json
import os
import struct
from pathlib import Path

import numpy as np
from scipy.spatial.transform import Rotation as R

SOURCE = Path(os.environ.get("OPENANIMATES_UAL_GLB", "UAL1.glb"))
OUT = Path(__file__).resolve().parent.parent / "src/desktop/knock_motion.json"

RATE = 30
HOLD_BEFORE, HOLD_AFTER = 6, 9

HUMANOID_MAP = {
    "pelvis": "hips",
    "spine_01": "spine",
    "spine_02": "chest",
    "spine_03": "upperChest",
    "neck_01": "neck",
    "Head": "head",
    "clavicle_l": "leftShoulder",
    "upperarm_l": "leftUpperArm",
    "lowerarm_l": "leftLowerArm",
    "hand_l": "leftHand",
    "thigh_l": "leftUpperLeg",
    "calf_l": "leftLowerLeg",
    "foot_l": "leftFoot",
    "ball_l": "leftToes",
    "clavicle_r": "rightShoulder",
    "upperarm_r": "rightUpperArm",
    "lowerarm_r": "rightLowerArm",
    "hand_r": "rightHand",
    "thigh_r": "rightUpperLeg",
    "calf_r": "rightLowerLeg",
    "foot_r": "rightFoot",
    "ball_r": "rightToes",
}
for side_ual, side_hum in (("_l", "left"), ("_r", "right")):
    for f_ual, f_hum in (
        ("index", "Index"),
        ("middle", "Middle"),
        ("ring", "Ring"),
        ("pinky", "Little"),
        ("thumb", "Thumb"),
    ):
        for j, seg in ((1, "Proximal"), (2, "Intermediate"), (3, "Distal")):
            HUMANOID_MAP[f"{f_ual}_0{j}{side_ual}"] = f"{side_hum}{f_hum}{seg}"


def ease(x):
    x = np.clip(x, 0.0, 1.0)
    return x * x * (3.0 - 2.0 * x)


def about(axis, degrees):
    return R.from_rotvec(np.outer(np.radians(degrees), axis))


def blend(a, b, share):
    return a * R.from_rotvec((a.inv() * b).as_rotvec() * np.asarray(share, float)[:, None])


def unit(v):
    return v / np.linalg.norm(v)


def arc(a, b):
    a, b = unit(a), unit(b)
    axis = np.cross(a, b)
    s = np.linalg.norm(axis)
    c = float(np.clip(np.dot(a, b), -1.0, 1.0))
    if s < 1e-8:
        return R.identity() if c > 0 else R.from_rotvec(np.array([0.0, np.pi, 0.0]))
    return R.from_rotvec(axis / s * np.arctan2(s, c))


def part(rot, fraction):
    return R.from_rotvec(rot.as_rotvec() * fraction)


def smooth(rows, sigma):
    radius = int(np.ceil(3 * sigma))
    xs = np.arange(-radius, radius + 1)
    k = np.exp(-0.5 * (xs / sigma) ** 2)
    k /= k.sum()
    pad = np.pad(rows, ((radius, radius),) + ((0, 0),) * (rows.ndim - 1), mode="edge")
    return sum(k[i] * pad[i : i + len(rows)] for i in range(len(k)))


class Source:
    def __init__(self, path: Path):
        data = path.read_bytes()
        size = struct.unpack_from("<I", data, 12)[0]
        self.doc = json.loads(data[20 : 20 + size])
        self.binary = data[20 + size + 8 :]
        nodes = self.doc["nodes"]
        self.joints = self.doc["skins"][0]["joints"]
        self.name = {i: nodes[i]["name"] for i in self.joints}
        self.by_name = {nodes[i]["name"]: i for i in self.joints}
        self.parent = {c: i for i, node in enumerate(nodes) for c in node.get("children", [])}
        self.rest = {
            i: (
                np.array(nodes[i].get("translation", [0, 0, 0]), float),
                np.array(nodes[i].get("rotation", [0, 0, 0, 1]), float),
            )
            for i in self.joints
        }

    def accessor(self, index):
        a = self.doc["accessors"][index]
        view = self.doc["bufferViews"][a["bufferView"]]
        width = {"SCALAR": 1, "VEC3": 3, "VEC4": 4}[a["type"]]
        if a["componentType"] != 5126 or "byteStride" in view:
            raise ValueError("Unexpected accessor layout")
        return (
            np.frombuffer(
                self.binary,
                "<f4",
                a["count"] * width,
                view.get("byteOffset", 0) + a.get("byteOffset", 0),
            )
            .reshape(-1, width)
            .astype(float)
        )

    def world(self, clip=None):
        """World position and rotation of every joint in UAL canonical axes (+X left, +Y up, +Z fwd)."""
        count, moved = 1, {}
        if clip:
            animation = next(a for a in self.doc["animations"] if a["name"] == clip)
            count = max(self.doc["accessors"][s["input"]]["count"] for s in animation["samplers"])
            for channel in animation["channels"]:
                sampler = animation["samplers"][channel["sampler"]]
                times = self.accessor(sampler["input"])[:, 0]
                values = self.accessor(sampler["output"])
                if (
                    sampler.get("interpolation", "LINEAR") != "LINEAR"
                    or len(times) != count
                    or not np.allclose(times, np.arange(count) / RATE, atol=1e-3)
                ):
                    raise ValueError("Expected linear keys on every frame: " + clip)
                moved[channel["target"]["node"], channel["target"]["path"]] = values
        positions, rotations = {}, {}
        for i in self.joints:
            position = moved.get((i, "translation"), np.tile(self.rest[i][0], (count, 1)))
            rotation = R.from_quat(moved.get((i, "rotation"), np.tile(self.rest[i][1], (count, 1))))
            above = self.parent.get(i)
            if above in rotations:
                positions[i] = positions[above] + rotations[above].apply(position)
                rotations[i] = rotations[above] * rotation
            else:
                positions[i] = position
                rotations[i] = rotation
        return (
            {self.name[i]: positions[i] for i in self.joints},
            {self.name[i]: rotations[i] for i in self.joints},
        )


def build_knock():
    source = Source(SOURCE)
    rest_point_all, rest_world_all = source.world()
    rest_point = {name: rows[0] for name, rows in rest_point_all.items()}
    rest_world = {name: rot[0] for name, rot in rest_world_all.items()}
    rest_pos = {source.name[i]: source.rest[i][0] for i in source.joints}
    rest_rot = {source.name[i]: source.rest[i][1] for i in source.joints}
    joint_names = [source.name[i] for i in source.joints if source.name[i] != "root"]
    parent_name = {
        source.name[i]: source.name[source.parent[i]]
        for i in source.joints
        if source.parent.get(i) in source.name and source.name[source.parent[i]] != "root"
    }

    # Knock parameters (exact match to build_ani_ual.py, in +X left, +Y up, +Z forward)
    STOP, START, RAISE, LOWER = 8, 6, 10, 10
    READY = np.array([-0.09, 0.30, 0.55])
    RAP = np.array([0.0, -0.02, 0.09])
    COCKED, FLICK = -8.0, 24.0
    KNOCKS = (4, 9, 24, 29, 58, 63, 68)
    PROFILE = {-1: 0.45, 0: 1.0, 1: 0.45, 2: 0.1}
    LOOK, STAY = (33, 54), 78
    LEAN = {
        "spine_01": 4,
        "spine_02": 8,
        "spine_03": 14,
        "clavicle_l": 14,
        "clavicle_r": 14,
        "neck_01": 10,
        "Head": 3,
    }
    LOOK_LEAN, LOOK_TILT = 1.35, 11.0
    FACE = {
        "browDownLeft": (0.70, 1.00),
        "browDownRight": (0.70, 1.00),
        "eyeSquintLeft": (0.35, 0.60),
        "eyeSquintRight": (0.35, 0.60),
        "noseSneerLeft": (0.20, 0.55),
        "noseSneerRight": (0.20, 0.55),
        "mouthFrownLeft": (0.45, 0.75),
        "mouthFrownRight": (0.45, 0.75),
        "mouthPressLeft": (0.30, 0.45),
        "mouthPressRight": (0.30, 0.45),
        "cheekSquintLeft": (0.15, 0.35),
        "cheekSquintRight": (0.15, 0.35),
        "jawForward": (0.10, 0.25),
        "mouthShrugLower": (0.15, 0.30),
    }

    idle, walk = source.world("Idle_Loop"), source.world("Walk_Loop")
    cycle = len(walk[0]["pelvis"]) - 1
    stand = RAISE + STAY + LOWER

    ahead = walk[0]["foot_r"][:cycle, 2] - walk[0]["foot_l"][:cycle, 2]
    passing = [
        i
        for i in range(cycle)
        if ahead[i - 1] < 0 <= ahead[i] and walk[0]["ball_l"][i, 1] < walk[0]["ball_r"][i, 1]
    ]
    if len(passing) != 1:
        raise ValueError(f"Expected 1 passing frame, got {passing}")

    approach = [
        (
            (passing[0] + i) % cycle,
            0,
            max(1.0 - ease((i + 1) / START), ease((i - cycle + STOP) / STOP)),
        )
        for i in range(cycle + 1)
    ]
    up = len(approach)
    rows = approach + [(passing[0], i + 1, 1.0) for i in range(stand)]
    back = len(rows)
    rows += [(passing[0], stand, 1.0)] * (RATE * 3 + 1)

    a, b, share = (np.array(col) for col in zip(*rows))
    b = b % (len(idle[0]["pelvis"]) - 1)
    point = {
        name: walk[0][name][a] * (1.0 - share[:, None]) + idle[0][name][b] * share[:, None]
        for name in ("pelvis", "ball_l", "ball_r")
    }
    turn = {name: blend(walk[1][name][a], idle[1][name][b], share) for name in walk[1]}
    count = len(rows)
    impacts = [up + RAISE + frame for frame in KNOCKS]

    # World delta rotations relative to UAL rest pose
    world = {name: turn[name] * rest_world[name].inv() for name in joint_names}

    frames = np.arange(count)
    raised = ease((frames - up + 1) / RAISE) * (1.0 - ease((frames - up - RAISE - STAY + 1) / LOWER))
    look = up + RAISE + np.array(LOOK)
    looking = ease((frames - look[0]) / 5.0) * (1.0 - ease((frames - look[1]) / 5.0))
    lean = ease((frames - up + STOP) / (STOP + 4.0)) * (1.0 - ease((frames - back + LOWER) / (LOWER + 4.0)))
    lean = lean * (1.0 + (LOOK_LEAN - 1.0) * looking)

    for bone, degrees in LEAN.items():
        world[bone] = about([1.0, 0.0, 0.0], degrees * lean) * world[bone]
    world["Head"] = about([0.0, 0.0, -1.0], LOOK_TILT * looking) * world["Head"]

    # Right arm IK for knocking on glass
    rap = np.zeros(count)
    for frame in impacts:
        for offset, value in PROFILE.items():
            rap[frame + offset] = max(rap[frame + offset], value)

    lengths = (
        np.linalg.norm(rest_point["lowerarm_r"] - rest_point["upperarm_r"]),
        np.linalg.norm(rest_point["hand_r"] - rest_point["lowerarm_r"]),
    )
    target = (READY + rap[:, None] * RAP) * sum(lengths)
    reach = np.linalg.norm(target, axis=1)
    along = target / reach[:, None]
    pole = np.array([-0.5, -1.0, -0.2])  # out to her right (-X), down (-Y), a little back (-Z)
    side = pole - along * (along @ pole)[:, None]
    side /= np.linalg.norm(side, axis=1)[:, None]
    cosine = (lengths[0] ** 2 + reach ** 2 - lengths[1] ** 2) / (2.0 * lengths[0] * reach)
    elbow = lengths[0] * (cosine[:, None] * along + np.sqrt(1.0 - cosine ** 2)[:, None] * side)
    hinge = np.cross(elbow, target - elbow)
    hinge /= np.linalg.norm(hinge, axis=1)[:, None]

    def aimed(bone, end_bone, towards):
        rest_dir = unit(rest_point[end_bone] - rest_point[bone])
        # At rest her right arm points along -X and bends forward (+Z) about +Y.
        axis = np.array([0.0, 1.0, 0.0]) - rest_dir * rest_dir[1]
        axis = unit(axis)
        towards = towards / np.linalg.norm(towards, axis=1)[:, None]
        before = np.stack([rest_dir, axis, np.cross(rest_dir, axis)], axis=1)
        after = np.stack([towards, hinge, np.cross(towards, hinge)], axis=2)
        return R.from_matrix(after @ before)

    made = {
        "upperarm_r": aimed("upperarm_r", "lowerarm_r", elbow),
        "lowerarm_r": aimed("lowerarm_r", "hand_r", target - elbow),
    }
    forearm = (target - elbow) / np.linalg.norm(target - elbow, axis=1)[:, None]
    towards_glass = np.sign(np.cross(hinge, forearm)[:, 2])[:, None]
    flick = R.from_rotvec(hinge * towards_glass * np.radians(COCKED + FLICK * rap)[:, None])
    made["hand_r"] = flick * made["lowerarm_r"]

    forward = unit(rest_point["middle_01_r"] - rest_point["hand_r"])
    radial = rest_point["index_01_r"] - rest_point["pinky_01_r"]
    # In +X left, +Y up, +Z forward: right hand forward ~ -X, radial (index - pinky) ~ +Z,
    # cross(forward, radial) ~ (-X) x (+Z) = +Y (back of hand), so palm (-Y) is cross(radial, forward).
    palm = unit(np.cross(radial, forward))
    # Verify palm points downward (-Y) in T-pose
    if palm[1] > 0:
        palm = -palm
    curl_axis = unit(np.cross(forward, palm))

    # Present proximal knuckles (forward + palm) toward +Z glass
    contact = made["hand_r"][impacts[0]].apply(unit(forward + palm))
    correction = arc(contact, np.array([0.0, 0.0, 1.0]))
    mag = correction.magnitude()
    if mag > 1e-6:
        made["hand_r"] = part(correction, min(1.0, np.radians(22.0) / mag)) * made["hand_r"]

    walking_wrist = world["hand_r"]
    for bone, rotation in made.items():
        world[bone] = blend(world[bone], rotation, raised)

    # Fist curls on right fingers
    curls = {
        "index": (62, 68, 37),
        "middle": (67, 71, 36),
        "ring": (69, 68, 34),
        "pinky": (64, 65, 32),
    }
    thumb_dirs = (
        0.55 * forward + 0.60 * palm - 0.58 * curl_axis,
        0.87 * forward + 0.49 * palm + 0.04 * curl_axis,
        0.88 * forward + 0.45 * palm + 0.15 * curl_axis,
    )
    for digit in (*curls, "thumb"):
        old_parent, new_parent = walking_wrist, world["hand_r"]
        previous_thumb = R.identity()
        closure = ease((raised - 0.18) / 0.82) if digit == "thumb" else raised
        for joint in range(1, 4):
            name = f"{digit}_0{joint}_r"
            if digit == "thumb":
                end = f"thumb_04_leaf_r" if joint == 3 else f"thumb_0{joint + 1}_r"
                segment = rest_point[end] - rest_point[name]
                thumb = arc(unit(segment), unit(thumb_dirs[joint - 1]))
                closed = previous_thumb.inv() * thumb
                previous_thumb = thumb
            else:
                closed = R.from_rotvec(curl_axis * np.radians(curls[digit][joint - 1]))
            old = world[name]
            world[name] = new_parent * blend(old_parent.inv() * old, closed, closure)
            old_parent, new_parent = old, world[name]

    # Forward kinematics to compute local rotations and foot positions
    local, posed, places = {}, {}, {}
    for p in joint_names:
        above = posed.get(parent_name.get(p))
        posed[p] = world[p] * rest_world[p]
        local[p] = above.inv() * posed[p] if above is not None else posed[p]
        places[p] = (
            places[parent_name[p]] + above.apply(rest_pos[p]) if above is not None else np.zeros((count, 3))
        )

    # Sole contact points in bone space
    soles = []
    for side in ("_l", "_r"):
        for bone, offset in (
            ("ball_leaf", [0.0, 0.0, 0.0]),
            ("ball", [0.0, 0.0, 0.0]),
            ("foot", [0.0, -rest_point["foot" + side][1], -0.03]),
        ):
            p = bone + side
            soles.append((p, rest_world[p].inv().apply(offset), rest_point[p][1] + offset[1]))

    def feet(hip_positions):
        lowest = np.min(
            [hip_positions[:, 1] + places[p][:, 1] + posed[p].apply(at)[:, 1] - height for p, at, height in soles],
            axis=0,
        )
        return lowest

    hips = rest_point["pelvis"] + (point["pelvis"] - rest_point["pelvis"])
    lowest = feet(hips)
    lift = np.maximum(smooth(-lowest, 1.0), -lowest)

    # Anti-slide forward walk hips travel
    pts = [[hips + places[p] + posed[p].apply(at) for p, at, _ in soles[i : i + 3]] for i in (0, 3)]
    heights = [
        [pt[:, 1] - height for pt, (_, _, height) in zip(pts[k], soles[k * 3 : k * 3 + 3])]
        for k in (0, 1)
    ]
    low = [np.min(rows_, axis=0) for rows_ in heights]
    carrying, there = int(low[1][0] < low[0][0]), np.zeros((up, 3))
    for frame in range(up - 1):
        if frame < START or frame >= up - 1 - STOP:
            carrying = 0
        elif low[1 - carrying][frame] < low[carrying][frame] - 0.01:
            carrying = 1 - carrying
        contact_idx = int(np.argmin([rows_[frame] for rows_ in heights[carrying]]))
        there[frame + 1] = there[frame] - (pts[carrying][contact_idx][frame + 1] - pts[carrying][contact_idx][frame])
    there[:, 1] = 0.0
    travelled = np.concatenate([there, np.repeat(there[-1:], count - up, 0)])
    hips = hips + travelled
    hips[:, 1] += lift

    # 6 backward steps (walk_back from build_ani_ual.py, scaled to UAL leg length)
    leg_h = (
        np.linalg.norm(rest_point["calf_l"] - rest_point["thigh_l"])
        + np.linalg.norm(rest_point["foot_l"] - rest_point["calf_l"])
    )
    wb_frames = count - back
    phase = np.linspace(0.0, 6.0, wb_frames)
    swing = [ease(phase - step) for step in range(6)]
    travel = [
        (swing[0] + 2 * swing[2] + 2 * swing[4]) / 5.0,
        (2 * swing[1] + 2 * swing[3] + swing[5]) / 5.0,
    ]
    progress = (
        phase - 0.5 + 0.5 * np.maximum(1.0 - phase, 0.0) ** 2 - 0.5 * np.maximum(phase - 5.0, 0.0) ** 2
    ) / 5.0
    shift = np.sin(np.pi * phase) * np.sin(np.pi * phase / 6.0)
    start_hip, end_hip = hips[back - 1].copy(), hips[0].copy()
    hips[back:] = start_hip + progress[:, None] * (end_hip - start_hip)
    # In +X left: balance over supporting foot (-X is right)
    hips[back:, 0] -= 0.028 * shift
    hips[back:, 1] -= (0.038 + 0.018 * np.cos(np.pi * phase) ** 2) * np.sin(np.pi * phase / 6.0)

    wb_keys = {p: blend(local[p][back - 1], local[p][0], progress) for p in joint_names}
    for side, sign in (("_l", 1.0), ("_r", -1.0)):
        arm = "upperarm" + side
        # Counter-swing arms along world X
        wb_keys[arm] = wb_keys[arm] * about([1.0, 0.0, 0.0], sign * 9.0 * shift)

    wb_rot, wb_pos = {}, {}
    for p in joint_names:
        par = parent_name.get(p)
        if p == "spine_03":
            twist = about([0.0, -1.0, 0.0], 5.0 * np.cos(np.pi * phase) * np.sin(np.pi * phase / 6.0) ** 2)
            wb_keys[p] = wb_rot[par].inv() * twist * wb_rot[par] * wb_keys[p]
        wb_pos[p] = hips[back:] if par not in wb_rot else wb_pos[par] + wb_rot[par].apply(rest_pos[p])
        wb_rot[p] = wb_keys[p] if par not in wb_rot else wb_rot[par] * wb_keys[p]

    def aim(rotation, offset, target_vec):
        va = rotation.apply(offset)
        va /= np.linalg.norm(va, axis=1)[:, None]
        vb = target_vec / np.linalg.norm(target_vec, axis=1)[:, None]
        return R.from_quat(np.column_stack((np.cross(va, vb), 1.0 + (va * vb).sum(axis=1)))) * rotation

    steps = []
    lower_hips = np.zeros(wb_frames)
    for i, side in enumerate(("_l", "_r")):
        thigh, shin, foot = "thigh" + side, "calf" + side, "foot" + side
        direction = wb_pos[foot][-1] - wb_pos[foot][0]
        foot_target = wb_pos[foot][0] + travel[i][:, None] * direction
        foot_lift = sum(np.sin(np.pi * np.clip(phase - s, 0.0, 1.0)) ** 2 for s in range(i, 6, 2))
        foot_target[:, 1] += 0.052 * foot_lift
        upper_l, lower_l = np.linalg.norm(rest_pos[shin]), np.linalg.norm(rest_pos[foot])
        reach_limit = np.sqrt(upper_l ** 2 + lower_l ** 2 + 2.0 * upper_l * lower_l * np.cos(np.radians(12.0)))
        span = wb_pos[thigh] - foot_target
        height_limit = np.sqrt(np.maximum(0.0, reach_limit ** 2 - span[:, 0] ** 2 - span[:, 2] ** 2))
        lower_hips = np.maximum(lower_hips, span[:, 1] - height_limit)
        steps.append((thigh, shin, foot, foot_target, foot_lift, upper_l, lower_l))
    hips[back:, 1] -= lower_hips

    for thigh, shin, foot, foot_target, foot_lift, upper_l, lower_l in steps:
        hip_position = wb_pos[thigh].copy()
        hip_position[:, 1] -= lower_hips
        axis = foot_target - hip_position
        distance = np.linalg.norm(axis, axis=1)
        axis /= distance[:, None]
        reach_d = np.clip(distance, abs(upper_l - lower_l) + 1e-6, upper_l + lower_l - 1e-6)
        along_d = (upper_l ** 2 - lower_l ** 2 + reach_d ** 2) / (2.0 * reach_d)
        ends = [0, -1]
        guides = wb_pos[shin][ends] - wb_pos[thigh][ends]
        guides -= axis[ends] * (guides * axis[ends]).sum(axis=1)[:, None]
        guides /= np.linalg.norm(guides, axis=1)[:, None]
        pole_v = guides[0] + progress[:, None] * (guides[1] - guides[0])
        pole_v -= axis * (pole_v * axis).sum(axis=1)[:, None]
        pole_v /= np.linalg.norm(pole_v, axis=1)[:, None]
        knee = (
            hip_position
            + along_d[:, None] * axis
            + np.sqrt(np.maximum(0.0, upper_l ** 2 - along_d ** 2))[:, None] * pole_v
        )
        hip_turn = aim(wb_rot[thigh], rest_pos[shin], knee - hip_position)
        knee_turn = aim(wb_rot[shin], rest_pos[foot], foot_target - knee)
        wb_keys[thigh] = wb_rot[parent_name[thigh]].inv() * hip_turn
        wb_keys[shin] = hip_turn.inv() * knee_turn
        wb_keys[foot] = knee_turn.inv() * about([1.0, 0.0, 0.0], -8.0 * foot_lift) * wb_rot[foot]

    for p in joint_names:
        local[p] = R.from_quat(np.concatenate((local[p][:back].as_quat(), wb_keys[p].as_quat())))
    for p in joint_names:
        above = posed.get(parent_name.get(p))
        posed[p] = above * local[p] if above is not None else local[p]
        places[p] = (
            places[parent_name[p]] + above.apply(rest_pos[p]) if above is not None else np.zeros((count, 3))
        )
    floor = feet(hips)
    hips[back:, 1] -= floor[back:]

    # Facial expressions
    cross = ease((frames + 1) / 12.0) * (1.0 - ease((frames - back - 10) / 20.0))
    fierce = ease((frames - look[1] + 4) / 8.0) * (1.0 - ease((frames - back + 2) / 10.0))
    shapes = {
        name: np.round(base * cross + (peak - base) * fierce, 4) for name, (base, peak) in FACE.items()
    }

    def held(rows):
        return np.concatenate([np.repeat(rows[:1], HOLD_BEFORE, 0), rows, np.repeat(rows[-1:], HOLD_AFTER, 0)])

    # Convert posed world rotations back to world-space T-pose deltas (posed[p] * rest_world[p].inv())
    bones_out = {}
    for ual_name, hum_name in HUMANOID_MAP.items():
        if ual_name not in posed:
            continue
        delta = posed[ual_name] * rest_world[ual_name].inv()
        q = held(delta.as_quat())
        for i in range(1, len(q)):
            if np.dot(q[i], q[i - 1]) < 0:
                q[i] = -q[i]
        bones_out[hum_name] = [[round(float(v), 5) for v in row] for row in q]

    hips_norm = held((hips - rest_point["pelvis"]) / leg_h)
    total = count + HOLD_BEFORE + HOLD_AFTER
    seconds = lambda f: round((HOLD_BEFORE + f) / RATE, 3)

    payload = {
        "frameRate": RATE,
        "frames": total,
        "duration": round((total - 1) / RATE, 4),
        "impactsSeconds": [seconds(i) for i in impacts],
        "arrivesSeconds": seconds(up),
        "leavesSeconds": seconds(back),
        "hips": [[round(float(v), 5) for v in row] for row in hips_norm],
        "bones": bones_out,
        "shapes": {name: [round(float(v), 4) for v in held(vals)] for name, vals in shapes.items()},
    }
    OUT.write_text(json.dumps(payload, separators=(",", ":")))
    print(
        json.dumps(
            {
                "out": str(OUT),
                "frames": total,
                "duration": payload["duration"],
                "impactsSeconds": payload["impactsSeconds"],
                "arrivesSeconds": payload["arrivesSeconds"],
                "leavesSeconds": payload["leavesSeconds"],
                "walksForwardNorm": round(float(hips_norm[:, 2].max()), 3),
                "endsOffStartMm": round(float(np.linalg.norm((hips[-1] - hips[0])) * 1000.0), 1),
                "bonesCount": len(bones_out),
            },
            indent=2,
        )
    )


if __name__ == "__main__":
    build_knock()
