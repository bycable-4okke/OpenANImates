"""Stage 1: Universal skeleton normalization, weight repair, and expression/morph cleaning."""
from __future__ import annotations

import math
import re
from typing import Dict, List, Optional, Set, Tuple

import numpy as np
try:
    import bpy
    from mathutils import Matrix, Vector
except ImportError:  # Allow standalone Python tools to import constants/validators without Blender
    bpy = None  # type: ignore[assignment]
    Matrix = None  # type: ignore[assignment]
    Vector = None  # type: ignore[assignment]

# Canonical humanoid bone names expected by OpenANImates (`src/desktop/humanoid.rs` + `rig.rs`).
REQUIRED_HUMANOID = (
    "hips",
    "spine",
    "chest",
    "neck",
    "head",
    "leftUpperArm",
    "leftLowerArm",
    "leftHand",
    "rightUpperArm",
    "rightLowerArm",
    "rightHand",
    "leftUpperLeg",
    "leftLowerLeg",
    "leftFoot",
    "rightUpperLeg",
    "rightLowerLeg",
    "rightFoot",
)

# Priority-ordered aliases per canonical bone (covers Rigify, ARP, MMD JP/EN, Mixamo, Unreal, DAZ, VRM).
HUMANOID_ALIASES: Dict[str, Tuple[str, ...]] = {
    "hips": (
        "DEF-spine", "c_root_master.x", "pelvis", "hips", "Hips", "mixamorig:Hips",
        "J_Bip_C_Hips", "bip_pelvis", "hip", "Root_M", "下半身", "センター", "グルーブ",
        "lower_body", "Bip001 Pelvis", "Bip01 Pelvis",
    ),
    "spine": (
        "DEF-spine.001", "c_spine_01.x", "spine_01", "spine", "Spine", "mixamorig:Spine",
        "J_Bip_C_Spine", "abdomenLower", "Spine1_M", "上半身", "Bip001 Spine", "Bip01 Spine",
    ),
    "chest": (
        "DEF-spine.002", "c_spine_02.x", "spine_02", "chest", "Chest", "mixamorig:Spine1",
        "J_Bip_C_Chest", "abdomenUpper", "Spine2_M", "上半身2", "Bip001 Spine1", "Bip01 Spine1",
    ),
    "upperChest": (
        "DEF-spine.003", "c_spine_03.x", "spine_03", "upperChest", "UpperChest", "mixamorig:Spine2",
        "J_Bip_C_UpperChest", "chestUpper", "Chest_M", "上半身3", "Bip001 Spine2", "Bip01 Spine2",
    ),
    "neck": (
        "DEF-spine.004", "c_neck.x", "neck_01", "neck", "Neck", "mixamorig:Neck",
        "J_Bip_C_Neck", "neckLower", "Neck_M", "首", "Bip001 Neck", "Bip01 Neck",
    ),
    "head": (
        "DEF-spine.006", "DEF-spine.005", "c_head.x", "Head", "head", "mixamorig:Head",
        "J_Bip_C_Head", "Head_M", "頭", "Bip001 Head", "Bip01 Head",
    ),
    "jaw": ("DEF-jaw", "jaw", "Jaw", "J_Adj_C_Jaw", "顎"),
    "leftEye": ("目.L", "左目", "eye.L", "Eye.L", "leftEye", "LeftEye", "J_Adj_L_FaceEye", "eye_l", "lEye"),
    "rightEye": ("目.R", "右目", "eye.R", "Eye.R", "rightEye", "RightEye", "J_Adj_R_FaceEye", "eye_r", "rEye"),
    "leftShoulder": (
        "DEF-shoulder.L", "c_shoulder.l", "clavicle_l", "leftShoulder", "LeftShoulder",
        "mixamorig:LeftShoulder", "J_Bip_L_Shoulder", "lCollar", "Scapula_L", "左肩", "shoulder.L",
    ),
    "rightShoulder": (
        "DEF-shoulder.R", "c_shoulder.r", "clavicle_r", "rightShoulder", "RightShoulder",
        "mixamorig:RightShoulder", "J_Bip_R_Shoulder", "rCollar", "Scapula_R", "右肩", "shoulder.R",
    ),
    "leftUpperArm": (
        "DEF-upper_arm.L", "arm_stretch.l", "upperarm_l", "leftUpperArm", "LeftUpperArm",
        "mixamorig:LeftArm", "J_Bip_L_UpperArm", "lShldrBend", "Shoulder_L", "左腕", "upper_arm.L",
    ),
    "rightUpperArm": (
        "DEF-upper_arm.R", "arm_stretch.r", "upperarm_r", "rightUpperArm", "RightUpperArm",
        "mixamorig:RightArm", "J_Bip_R_UpperArm", "rShldrBend", "Shoulder_R", "右腕", "upper_arm.R",
    ),
    "leftLowerArm": (
        "DEF-forearm.L", "forearm_stretch.l", "lowerarm_l", "leftLowerArm", "LeftLowerArm",
        "mixamorig:LeftForeArm", "J_Bip_L_LowerArm", "lForearmBend", "Elbow_L", "左ひじ", "forearm.L",
    ),
    "rightLowerArm": (
        "DEF-forearm.R", "forearm_stretch.r", "lowerarm_r", "rightLowerArm", "RightLowerArm",
        "mixamorig:RightForeArm", "J_Bip_R_LowerArm", "rForearmBend", "Elbow_R", "右ひじ", "forearm.R",
    ),
    "leftHand": (
        "DEF-hand.L", "hand.l", "hand_l", "leftHand", "LeftHand",
        "mixamorig:LeftHand", "J_Bip_L_Hand", "lHand", "Wrist_L", "左手首", "hand.L",
    ),
    "rightHand": (
        "DEF-hand.R", "hand.r", "hand_r", "rightHand", "RightHand",
        "mixamorig:RightHand", "J_Bip_R_Hand", "rHand", "Wrist_R", "右手首", "hand.R",
    ),
    "leftUpperLeg": (
        "DEF-thigh.L", "thigh_stretch.l", "thigh_l", "leftUpperLeg", "LeftUpperLeg",
        "mixamorig:LeftUpLeg", "J_Bip_L_UpperLeg", "lThighBend", "Hip_L", "左足", "thigh.L",
    ),
    "rightUpperLeg": (
        "DEF-thigh.R", "thigh_stretch.r", "thigh_r", "rightUpperLeg", "RightUpperLeg",
        "mixamorig:RightUpLeg", "J_Bip_R_UpperLeg", "rThighBend", "Hip_R", "右足", "thigh.R",
    ),
    "leftLowerLeg": (
        "DEF-shin.L", "leg_stretch.l", "calf_l", "leftLowerLeg", "LeftLowerLeg",
        "mixamorig:LeftLeg", "J_Bip_L_LowerLeg", "lShin", "Knee_L", "左ひざ", "shin.L",
    ),
    "rightLowerLeg": (
        "DEF-shin.R", "leg_stretch.r", "calf_r", "rightLowerLeg", "RightLowerLeg",
        "mixamorig:RightLeg", "J_Bip_R_LowerLeg", "rShin", "Knee_R", "右ひざ", "shin.R",
    ),
    "leftFoot": (
        "DEF-foot.L", "foot.l", "foot_l", "leftFoot", "LeftFoot",
        "mixamorig:LeftFoot", "J_Bip_L_Foot", "lFoot", "Ankle_L", "左足首", "foot.L",
    ),
    "rightFoot": (
        "DEF-foot.R", "foot.r", "foot_r", "rightFoot", "RightFoot",
        "mixamorig:RightFoot", "J_Bip_R_Foot", "rFoot", "Ankle_R", "右足首", "foot.R",
    ),
    "leftToes": (
        "DEF-toe.L", "toes_01.l", "ball_l", "leftToes", "LeftToes",
        "mixamorig:LeftToeBase", "J_Bip_L_ToeBase", "lToe", "Toes_L", "左つま先", "toe.L",
    ),
    "rightToes": (
        "DEF-toe.R", "toes_01.r", "ball_r", "rightToes", "RightToes",
        "mixamorig:RightToeBase", "J_Bip_R_ToeBase", "rToe", "Toes_R", "右つま先", "toe.R",
    ),
}

# Add finger aliases (Rigify, Mixamo, VRM, MMD JP)
for _side_b, _side_h, _side_jp, _side_m in (
    (".L", "left", "左", "Left"),
    (".R", "right", "右", "Right"),
):
    for _f_b, _f_h, _f_jp, _f_m in (
        ("f_index", "Index", "人指", "Index"),
        ("f_middle", "Middle", "中指", "Middle"),
        ("f_ring", "Ring", "薬指", "Ring"),
        ("f_pinky", "Little", "小指", "Pinky"),
        ("thumb", "Thumb", "親指", "Thumb"),
    ):
        for _j_idx, (_j_b, _seg, _j_m) in enumerate((("01", "Proximal", "1"), ("02", "Intermediate", "2"), ("03", "Distal", "3"))):
            _jp_num = ("０", "１", "２")[_j_idx] if _f_h == "Thumb" else ("１", "２", "３")[_j_idx]
            HUMANOID_ALIASES[f"{_side_h}{_f_h}{_seg}"] = (
                f"DEF-{_f_b}.{_j_b}{_side_b}",
                f"{_side_h}{_f_h}{_seg}",
                f"mixamorig:{_side_m}Hand{_f_m}{_j_m}",
                f"J_Bip_{_side_b[1]}_{_f_h}{_j_m}",
                f"{_side_jp}{_f_jp}{_jp_num}",
                f"{_f_b.replace('f_', '')}_0{_j_m}_{_side_b[1].lower()}",
            )

# Control/mechanical bone prefixes & tokens that should NEVER be exported as deform joints
CONTROL_PREFIXES = ("ORG-", "MCH-", "VIS_", "WGT-", "WGT.", "cs_", "CTRL_", "CTRL-", "IK_", "FK_")
CONTROL_SUBSTRINGS = ("_ik", "_tweak", "_pole", "widget", "neck_old")

# Body-slider shape key keywords (MustardUI / NSFW / static fit morphs to bake & strip)
BODY_SLIDER_TOKENS = (
    "pregnant", "bodybuilder", "voluptuous", "fitness", "petite", "mommy", "pear figure",
    "thick legs", "body size", "body tone", "strong shoulder", "strong clavicle",
    "angled shoulder", "narrow shoulder", "thin neck", "thin waist", "stocking squish",
    "breast", "areola", "nipple", "glute", "gutles", "hip size", "vagina", "anus", "penis", "balls",
    "pubic", "labia", "clit", "belly", "waist", "thigh", "calf", "muscul", "-gen-", "-body-",
    "-breast-", "-glutes-", "dick", "crotch", "cameltoe", "boob", "butt",
    "basictweaks", "basic tweaks", "chubby",
)

# Expression mapping table: canonical OpenANImates expression -> candidate morph names (lowercased)
EXPRESSION_PATTERNS: Dict[str, Tuple[str, ...]] = {
    "blink": ("まばたき", "blink", "eye_close", "eyes_closed", "close_eyes", "vrc.blink"),
    "blinkLeft": ("ウィンク", "ウィンク２", "eyeblinkleft", "blink_l", "wink_l", "wink", "blinkleft"),
    "blinkRight": ("ウィンク右", "ウィンク２右", "eyeblinkright", "blink_r", "wink_r", "winkright", "blinkright"),
    "happy": ("笑い", "にこり", "にっこり", "happy", "joy", "smile", "mouthsmileleft", "fun"),
    "angry": ("怒り", "怒り目", "angry", "anger", "browdownleft", "mad"),
    "sad": ("悲しむ", "困る", "sad", "sorrow", "cry", "troubled"),
    "surprised": ("びっくり", "surprised", "surprise", "shock", "jawopen"),
    "relaxed": ("なごみ", "relaxed", "calm", "gentle"),
    "blush": ("照れ", "blush", "shy", "赤面"),
    "aa": ("あ", "viseme_a", "vrc.v_aa", "aa", "a", "mouth_a", "あ２"),
    "ih": ("い", "viseme_i", "vrc.v_ih", "ih", "i", "mouth_i", "い２"),
    "ou": ("う", "viseme_u", "vrc.v_ou", "ou", "u", "mouth_u"),
    "ee": ("え", "viseme_e", "vrc.v_ee", "ee", "e", "mouth_e", "え２"),
    "oh": ("お", "viseme_o", "vrc.v_oh", "oh", "o", "mouth_o", "お２"),
    "lookUp": ("eyelookup", "lookup", "目上"),
    "lookDown": ("eyelookdown", "lookdown", "目下"),
    "lookLeft": ("eyelookleft", "lookleft", "目左"),
    "lookRight": ("eyelookright", "lookright", "目右"),
}

# ARKit direct 1:1 facial morph names to keep if present
ARKIT_NAMES = {
    "browdownleft", "browdownright", "browinnerup", "browouterupleft", "browouterupright",
    "cheekpuff", "cheeksquintleft", "cheeksquintright", "eyeblinkleft", "eyeblinkright",
    "eyelookdownleft", "eyelookdownright", "eyelookinleft", "eyelookinright",
    "eyelookoutleft", "eyelookoutright", "eyelookupleft", "eyelookupright",
    "eyesquintleft", "eyesquintright", "eyewideleft", "eyewideright",
    "jawforward", "jawleft", "jawopen", "jawright",
    "mouthclose", "mouthdimpleleft", "mouthdimpleright", "mouthfrownleft", "mouthfrownright",
    "mouthfunnel", "mouthleft", "mouthlowerdownleft", "mouthlowerdownright",
    "mouthpressleft", "mouthpressright", "mouthpucker", "mouthright",
    "mouthrolllower", "mouthrollupper", "mouthshruglower", "mouthshrugupper",
    "mouthsmileleft", "mouthsmileright", "mouthstretchleft", "mouthstretchright",
    "mouthupperupleft", "mouthupperupright", "nosesneerleft", "nosesneerright", "tongueout",
}


def _strip_bone_prefix(name: str) -> str:
    """Strip numeric/punctuation prefixes like '12.!joint_RightHip'."""
    return re.sub(r"^\d+\.\!?joint_", "", name, flags=re.IGNORECASE).strip()


def _is_control_bone_name(name: str) -> bool:
    low = name.lower()
    if name.startswith(CONTROL_PREFIXES):
        return True
    return any(tok in low for tok in CONTROL_SUBSTRINGS)


def find_primary_armature(meshes: List[bpy.types.Object]) -> Optional[bpy.types.Object]:
    """Find the armature driving the largest number of renderable meshes."""
    counts: Dict[bpy.types.Object, int] = {}
    for m in meshes:
        for mod in m.modifiers:
            if mod.type == "ARMATURE" and mod.object is not None:
                counts[mod.object] = counts.get(mod.object, 0) + 1
        if m.parent is not None and m.parent.type == "ARMATURE":
            counts[m.parent] = counts.get(m.parent, 0) + 1
    if counts:
        return max(counts.items(), key=lambda kv: (kv[1], len(kv[0].data.bones)))[0]
    arms = [o for o in bpy.data.objects if o.type == "ARMATURE" and "metarig" not in o.name.lower()]
    if not arms:
        arms = [o for o in bpy.data.objects if o.type == "ARMATURE"]
    return max(arms, key=lambda o: len(o.data.bones)) if arms else None


def normalize_skinned_mesh_transforms(
    arm_obj: bpy.types.Object,
    meshes: List[bpy.types.Object],
) -> None:
    """Bake non-identity mesh-to-armature object transforms (e.g. `Senketsu Skirt` offset or
    `Hair_Default` 0.94 scale) directly into mesh vertices & shape keys so every skinned mesh
    shares the exact coordinate frame of `arm_obj` throughout weight transfer, clearance, and export."""
    arm_inv = arm_obj.matrix_world.inverted_safe()
    ident = Matrix.Identity(4)
    for m in meshes:
        if m.parent == arm_obj and m.parent_type == "BONE":
            continue
        if not any(mod.type == "ARMATURE" for mod in m.modifiers):
            continue
        rel = arm_inv @ m.matrix_world
        max_diff = max(abs(rel[r][c] - ident[r][c]) for r in range(4) for c in range(4))
        if max_diff <= 1e-5:
            continue
        det = rel.to_3x3().determinant()
        if abs(det) <= 1e-6:
            continue
        if m.data.users > 1:
            m.data = m.data.copy()
        m.data.transform(rel, shape_keys=True)
        if det < 0.0:
            m.data.flip_normals()
        m.data.update()
        m.matrix_world = arm_obj.matrix_world.copy()


def _remap_foreign_vertex_groups(
    meshes: List[bpy.types.Object],
    arm_obj: bpy.types.Object,
    mapping: Dict[str, str],
    preserve_bones: Optional[Set[str]] = None,
    face_mode: str = "auto",
) -> None:
    """Remap known foreign vertex groups (Daz Genesis 8/9, game-port `G_*` spine/head/pelvis groups,
    and missing facial micro-bones) onto existing rig deform bones BEFORE unknown group pruning."""
    bones = arm_obj.data.bones
    hips_b = mapping.get("hips")
    spine_b = mapping.get("spine") or hips_b
    chest_b = mapping.get("chest") or spine_b
    uchest_b = mapping.get("upperChest") or chest_b
    neck_b = mapping.get("neck") or uchest_b
    head_b = mapping.get("head") or neck_b
    l_breast = "DEF-breast.L" if "DEF-breast.L" in bones else uchest_b
    r_breast = "DEF-breast.R" if "DEF-breast.R" in bones else uchest_b
    l_ua_tw = "DEF-upper_arm.L.001" if "DEF-upper_arm.L.001" in bones else mapping.get("leftUpperArm")
    r_ua_tw = "DEF-upper_arm.R.001" if "DEF-upper_arm.R.001" in bones else mapping.get("rightUpperArm")
    l_fa_tw = "DEF-forearm.L.001" if "DEF-forearm.L.001" in bones else mapping.get("leftLowerArm")
    r_fa_tw = "DEF-forearm.R.001" if "DEF-forearm.R.001" in bones else mapping.get("rightLowerArm")
    l_th_tw = "DEF-thigh.L.001" if "DEF-thigh.L.001" in bones else mapping.get("leftUpperLeg")
    r_th_tw = "DEF-thigh.R.001" if "DEF-thigh.R.001" in bones else mapping.get("rightUpperLeg")

    alias_to_src: Dict[str, Optional[str]] = {
        "pelvis": hips_b,
        "butt.l": hips_b,
        "butt.r": hips_b,
        "g_buttocks_l": hips_b,
        "g_buttocks_r": hips_b,
        "g_siri_l": hips_b,
        "g_siri_r": hips_b,
        "g_pelvisdown": hips_b,
        "g_pelvisdown_sld": hips_b,
        "g_belt_root": spine_b,
        "g_beltback": spine_b,
        "g_beltfront_l": spine_b,
        "g_beltfront_r": spine_b,
        "abdomenlower": spine_b,
        "g_spine01": spine_b,
        "abdomenupper": chest_b,
        "chestlower": chest_b,
        "g_spine02": chest_b,
        "chestupper": uchest_b,
        "g_spine03": uchest_b,
        "necklower": neck_b,
        "neckupper": neck_b,
        "g_neck": neck_b,
        "g_head": head_b,
        "g_hair_base": head_b,
        "lcollar": mapping.get("leftShoulder") or uchest_b,
        "rcollar": mapping.get("rightShoulder") or uchest_b,
        "lpectoral": l_breast,
        "rpectoral": r_breast,
        "lshldrbend": mapping.get("leftUpperArm"),
        "rshldrbend": mapping.get("rightUpperArm"),
        "lshldrtwist": l_ua_tw,
        "rshldrtwist": r_ua_tw,
        "lforearmbend": mapping.get("leftLowerArm"),
        "rforearmbend": mapping.get("rightLowerArm"),
        "lforearmtwist": l_fa_tw,
        "rforearmtwist": r_fa_tw,
        "lhand": mapping.get("leftHand"),
        "rhand": mapping.get("rightHand"),
        "lcarpal1": mapping.get("leftHand"),
        "lcarpal2": mapping.get("leftHand"),
        "lcarpal3": mapping.get("leftHand"),
        "lcarpal4": mapping.get("leftHand"),
        "rcarpal1": mapping.get("rightHand"),
        "rcarpal2": mapping.get("rightHand"),
        "rcarpal3": mapping.get("rightHand"),
        "rcarpal4": mapping.get("rightHand"),
        "g_fist_l": mapping.get("leftHand"),
        "g_fist_r": mapping.get("rightHand"),
        "lthighbend": mapping.get("leftUpperLeg"),
        "rthighbend": mapping.get("rightUpperLeg"),
        "lthightwist": l_th_tw,
        "rthightwist": r_th_tw,
        "lshin": mapping.get("leftLowerLeg"),
        "rshin": mapping.get("rightLowerLeg"),
        "lfoot": mapping.get("leftFoot"),
        "rfoot": mapping.get("rightFoot"),
        "g_heel_l": mapping.get("leftFoot"),
        "g_heel_r": mapping.get("rightFoot"),
        "ltoe": mapping.get("leftToes"),
        "rtoe": mapping.get("rightToes"),
    }

    for m in meshes:
        mask_vgs = {
            mod.vertex_group
            for mod in m.modifiers
            if mod.type == "MASK" and getattr(mod, "vertex_group", "")
        }
        for vg in list(m.vertex_groups):
            vname = vg.name
            if vname in bones or vname in mask_vgs:
                continue
            if preserve_bones and vname in preserve_bones:
                continue
            low = vname.lower()
            dst = alias_to_src.get(low)
            if (
                dst is None
                and head_b
                and face_mode not in ("bones", "hybrid")
                and re.match(r"^def-(ear|jaw|lip|cheek|brow|lid|nose|chin|forehead|temple)\b", low)
            ):
                dst = head_b
            if dst and dst in bones and dst != vname:
                merge_vertex_group(m, vname, dst)


def merge_vertex_group(mesh_obj: bpy.types.Object, src: str, dst: str) -> None:
    """Merge vertex group `src` weights into `dst` and remove `src`."""
    vgs = mesh_obj.vertex_groups
    src_vg = vgs.get(src)
    if src_vg is None or src == dst:
        return
    dst_vg = vgs.get(dst) or vgs.new(name=dst)
    src_idx = src_vg.index
    dst_idx = dst_vg.index
    for v in mesh_obj.data.vertices:
        src_w = 0.0
        dst_w = 0.0
        for g in v.groups:
            if g.group == src_idx:
                src_w = g.weight
            elif g.group == dst_idx:
                dst_w = g.weight
        if src_w > 0.0:
            dst_vg.add([v.index], min(1.0, dst_w + src_w), "REPLACE")
    vgs.remove(src_vg)


def detect_humanoid_mapping(
    arm_obj: bpy.types.Object,
    used_vgs: Set[str],
    vrm_humanoid_map: Optional[Dict[str, str]] = None,
) -> Dict[str, str]:
    """Return `{canonical_humanoid_name: existing_bone_name}`."""
    bones = arm_obj.data.bones
    by_exact = {b.name: b.name for b in bones}
    by_lower = {b.name.lower(): b.name for b in bones}
    by_stripped = {_strip_bone_prefix(b.name).lower(): b.name for b in bones}

    mapping: Dict[str, str] = {}
    used_src: Set[str] = set()

    # 1. Explicit VRM humanoid mapping takes highest priority when present
    if vrm_humanoid_map:
        for canon, bname in vrm_humanoid_map.items():
            if bname in by_exact and bname not in used_src:
                mapping[canon] = bname
                used_src.add(bname)

    # 2. Alias matching (preferring deform / vertex-group-used bones over control bones!)
    for canon, aliases in HUMANOID_ALIASES.items():
        if canon in mapping:
            continue
        best: Optional[str] = None
        for alias in aliases:
            cand = by_exact.get(alias) or by_lower.get(alias.lower()) or by_stripped.get(alias.lower())
            if cand is None or cand in used_src:
                continue
            b = bones[cand]
            # Avoid matching Rigify control bones like `hips`, `chest`, `neck`, `head` when `DEF-*` exists
            if _is_control_bone_name(cand) and cand not in used_vgs:
                continue
            if not b.use_deform and cand not in used_vgs:
                # Only accept non-deform if no deform alias matches later
                if best is None:
                    best = cand
                continue
            best = cand
            break
        if best is not None:
            mapping[canon] = best
            used_src.add(best)

    # 3. Fallback: if `upperChest` wasn't found but `chest` has a child before `neck`, leave as-is;
    # if `chest` wasn't found but `upperChest` was, promote `upperChest` -> `chest`.
    if "chest" not in mapping and "upperChest" in mapping:
        mapping["chest"] = mapping.pop("upperChest")

    return mapping


def normalize_skeleton(
    arm_obj: bpy.types.Object,
    meshes: List[bpy.types.Object],
    vrm_humanoid_map: Optional[Dict[str, str]] = None,
    mesh_roles: Optional[Dict[str, str]] = None,
    ground_mesh_names: Optional[Set[str]] = None,
    preserve_bones: Optional[Set[str]] = None,
    face_mode: str = "auto",
) -> Tuple[Dict[str, str], List[dict], Dict[str, List[float]], bool, Dict[str, int]]:
    """Clean control bones, merge Rigify sub-segments, rename humanoid bones without collisions,
    and return `(humanoid_bone_names, twists, leaf_tips, is_tpose, orphaned)`, where `orphaned`
    counts per mesh the vertices whose every authored bone was removed."""
    authored_bones = {b.name for b in arm_obj.data.bones}
    used_vgs: Set[str] = set()
    bone_parents: Set[str] = set()
    for m in meshes:
        if m.parent == arm_obj and m.parent_type == "BONE" and m.parent_bone:
            bone_parents.add(m.parent_bone)
        mask_vgs = {
            mod.vertex_group
            for mod in m.modifiers
            if mod.type == "MASK" and getattr(mod, "vertex_group", "")
        }
        nonempty_vg_ids: Set[int] = set()
        for v in m.data.vertices:
            for g in v.groups:
                if g.weight > 1e-6:
                    nonempty_vg_ids.add(g.group)
        for vg in m.vertex_groups:
            if vg.index in nonempty_vg_ids and vg.name not in mask_vgs:
                used_vgs.add(vg.name)

    # 1. Detect humanoid mapping BEFORE touching bone names, then fold foreign/legacy vertex groups
    mapping = detect_humanoid_mapping(arm_obj, used_vgs, vrm_humanoid_map)
    _remap_foreign_vertex_groups(meshes, arm_obj, mapping, preserve_bones=preserve_bones, face_mode=face_mode)
    # Refresh `used_vgs` after foreign alias folding
    used_vgs.clear()
    for m in meshes:
        mask_vgs = {
            mod.vertex_group
            for mod in m.modifiers
            if mod.type == "MASK" and getattr(mod, "vertex_group", "")
        }
        nonempty_vg_ids = {
            g.group
            for v in m.data.vertices
            for g in v.groups
            if g.weight > 1e-6
        }
        for vg in m.vertex_groups:
            if vg.index in nonempty_vg_ids and vg.name not in mask_vgs:
                used_vgs.add(vg.name)
    src_to_canon = {src: canon for canon, src in mapping.items()}

    # 2. Identify Rigify/MustardUI helper & micro-split bones to merge into their canonical/parent deform bone
    merges: List[Tuple[str, str]] = []
    bones_all = arm_obj.data.bones
    if "hips" in mapping:
        for b in bones_all:
            if b.name in src_to_canon:
                continue
            if (
                re.match(r"^DEF-pelvis\.[LR](\.\d+)?$", b.name)
                or re.match(r"^DEF-spine\.0(0[7-9]|1\d)$", b.name)
                or re.match(r"^(Penis|Balls|Anus|Vagina|Labia|Clit)(\b|\.)", b.name, flags=re.IGNORECASE)
            ):
                merges.append((b.name, mapping["hips"]))
    # MustardUI radial 12-bone breast cage (`DEF-breast.L.001..012`) -> `DEF-breast.L/R`
    for side in ("L", "R"):
        b_root = f"DEF-breast.{side}"
        if b_root in bones_all:
            for b in bones_all:
                if b.name != b_root and re.match(rf"^DEF-breast\.{side}\.\d+$", b.name):
                    merges.append((b.name, b_root))
    # Extra limb twist micro-splits (`.002+`) -> `.001` (or canonical limb bone)
    for prefix, side, canon_fb in (
        ("DEF-thigh", "L", mapping.get("leftUpperLeg")),
        ("DEF-thigh", "R", mapping.get("rightUpperLeg")),
        ("DEF-shin", "L", mapping.get("leftLowerLeg")),
        ("DEF-shin", "R", mapping.get("rightLowerLeg")),
    ):
        dst_split = f"{prefix}.{side}.001" if f"{prefix}.{side}.001" in bones_all else canon_fb
        if dst_split:
            for b in bones_all:
                if b.name not in src_to_canon and re.match(rf"^{prefix}\.{side}\.00[2-9]$", b.name):
                    merges.append((b.name, dst_split))
    # Merge Rigify upper-arm split segments (`DEF-upper_arm.L.001` / `.R.001`) into canonical
    # `leftUpperArm` / `rightUpperArm` so biceps, sleeves, and upper-arm attachments move as one
    # unified segment without mid-biceps twist separation.
    for side, canon_ua in (("L", mapping.get("leftUpperArm")), ("R", mapping.get("rightUpperArm"))):
        if canon_ua:
            for b in bones_all:
                if b.name != canon_ua and b.name not in src_to_canon and re.match(rf"^DEF-upper_arm\.{side}\.\d+$", b.name):
                    merges.append((b.name, canon_ua))
    # Rigify upper neck split DEF-spine.005 -> neck
    if "neck" in mapping and "DEF-spine.005" in bones_all and "DEF-spine.005" not in src_to_canon:
        merges.append(("DEF-spine.005", mapping["neck"]))

    # Rigify 2-segment limb splits (`.001`): reparent under the canonical limb bone so the
    # hierarchy stays clean (`upper -> lower -> hand/foot`). Only distal splits (`forearm.001`,
    # `shin.001`) take axial twist from the wrist/ankle.
    twists: List[dict] = []
    LIMB_TWIST_PAIRS = (
        ("leftLowerArm", "DEF-forearm.L.001", "leftHand", 0.5),
        ("rightLowerArm", "DEF-forearm.R.001", "rightHand", 0.5),
        ("leftUpperLeg", "DEF-thigh.L.001", None, 0.0),
        ("rightUpperLeg", "DEF-thigh.R.001", None, 0.0),
        ("leftLowerLeg", "DEF-shin.L.001", "leftFoot", 0.4),
        ("rightLowerLeg", "DEF-shin.R.001", "rightFoot", 0.4),
    )

    for src_b, dst_b in merges:
        for m in meshes:
            merge_vertex_group(m, src_b, dst_b)
        used_vgs.discard(src_b)
        used_vgs.add(dst_b)

    # IMPORTANT: Free canonical vertex-group names on all meshes BEFORE renaming EditBones!
    # In Rigify .blend files, meshes like `Body` or `Kisaragi Top` can have a leftover `'head'`
    # vertex group alongside `'DEF-spine.006'`, which blocks Blender's automatic VG rename when
    # `DEF-spine.006` is renamed to `head`. Merging `canon -> src` first makes `canon` 100% free!
    for canon, src in mapping.items():
        if src != canon:
            for m in meshes:
                merge_vertex_group(m, canon, src)

    # Snapshot world transforms of BONE-parented meshes whose parent bone will be merged or renamed
    merge_map = dict(merges)
    bone_parent_fixups: List[Tuple[bpy.types.Object, str, Matrix]] = []
    for m in meshes:
        if m.parent == arm_obj and m.parent_type == "BONE" and m.parent_bone:
            pb_name = m.parent_bone
            if pb_name in mapping and mapping[pb_name] != pb_name:
                # Mesh was parented to a Rigify control bone named like `head` while deform `DEF-spine.006` -> `head`
                bone_parent_fixups.append((m, pb_name, m.matrix_world.copy()))
                bone_parents.discard(pb_name)
                continue
            target_b = merge_map.get(pb_name, pb_name)
            target_b = src_to_canon.get(target_b, target_b)
            if target_b != pb_name:
                bone_parent_fixups.append((m, target_b, m.matrix_world.copy()))
                bone_parents.discard(pb_name)
                bone_parents.add(merge_map.get(pb_name, pb_name))

    # 3. Clear pose constraints referencing control bones so depsgraph stays clean & fast
    for pb in arm_obj.pose.bones:
        for con in list(pb.constraints):
            pb.constraints.remove(con)
    # Edit armature: mark only real deform bones, remove non-deform control/ORG/MCH bones
    bpy.ops.object.select_all(action="DESELECT")
    arm_obj.hide_viewport = False
    arm_obj.hide_set(False)
    arm_obj.select_set(True)
    bpy.context.view_layer.objects.active = arm_obj
    bpy.ops.object.mode_set(mode="EDIT")
    ebones = arm_obj.data.edit_bones

    # Determine which bones to keep: all canonical humanoid bones + bone parents + weighted deform bones
    if preserve_bones:
        merges = [(s, d) for s, d in merges if s not in preserve_bones]
    merged_srcs = {s for s, _ in merges}
    keep_names: Set[str] = set(mapping.values()) | (bone_parents - merged_srcs)
    if preserve_bones:
        keep_names |= {b for b in preserve_bones if b in ebones}
    for b in ebones:
        if b.name in merged_srcs:
            continue
        if b.name in used_vgs and not b.name.startswith(("WGT-", "WGT.")):
            keep_names.add(b.name)

    # First apply explicit clean humanoid parent links BEFORE walking ancestors so merged splits
    # (like `DEF-spine.005` between `neck` and `head`) are never pulled back into `keep_names`!
    explicit_canon_parents = [
        ("spine", "hips"),
        ("chest", "spine"),
        ("upperChest", "chest"),
        ("neck", "upperChest" if "upperChest" in mapping else "chest"),
        ("head", "neck"),
        ("leftEye", "head"),
        ("rightEye", "head"),
        ("jaw", "head"),
        ("leftShoulder", "upperChest" if "upperChest" in mapping else "chest"),
        ("rightShoulder", "upperChest" if "upperChest" in mapping else "chest"),
        ("leftUpperArm", "leftShoulder" if "leftShoulder" in mapping else ("upperChest" if "upperChest" in mapping else "chest")),
        ("rightUpperArm", "rightShoulder" if "rightShoulder" in mapping else ("upperChest" if "upperChest" in mapping else "chest")),
        ("leftLowerArm", "leftUpperArm"),
        ("rightLowerArm", "rightUpperArm"),
        ("leftHand", "leftLowerArm"),
        ("rightHand", "rightLowerArm"),
        ("leftUpperLeg", "hips"),
        ("rightUpperLeg", "hips"),
        ("leftLowerLeg", "leftUpperLeg"),
        ("rightLowerLeg", "rightUpperLeg"),
        ("leftFoot", "leftLowerLeg"),
        ("rightFoot", "rightLowerLeg"),
        ("leftToes", "leftFoot"),
        ("rightToes", "rightFoot"),
    ]
    for child_c, parent_c in explicit_canon_parents:
        if child_c in mapping and parent_c in mapping:
            cb = ebones.get(mapping[child_c])
            pb = ebones.get(mapping[parent_c])
            if cb and pb and cb != pb:
                cb.use_connect = False
                cb.parent = pb

    # Also keep intermediate chain bones that connect kept dynamic chains (e.g. Hair_Root)
    for name in list(keep_names):
        cur = ebones.get(name)
        while cur is not None and cur.parent is not None:
            p = cur.parent
            if p.name in keep_names:
                break
            if (
                p.name not in merged_srcs
                and not p.name.startswith(("ORG-", "MCH-", "WGT-", "WGT."))
                and not _is_control_bone_name(p.name)
            ):
                keep_names.add(p.name)
            cur = p

    # First reparent every kept bone to its nearest kept ancestor
    def nearest_kept_ancestor(eb):
        p = eb.parent
        while p is not None:
            if p.name in keep_names and p.name != eb.name:
                return p
            p = p.parent
        return None

    # Reparent only the root of each breast chain under upperChest/chest (preserve multi-bone breast chains)
    chest_src = mapping.get("upperChest") or mapping.get("chest")
    if chest_src and chest_src in ebones:
        for b in ebones:
            if b.name in keep_names and "breast" in b.name.lower() and b.name not in src_to_canon:
                parent_is_breast = (
                    b.parent is not None
                    and b.parent.name in keep_names
                    and "breast" in b.parent.name.lower()
                )
                if not parent_is_breast:
                    b.use_connect = False
                    b.parent = ebones[chest_src]

    # Reparent Rigify `.001` limb twist bones as leaf children of their parent limb bone
    for parent_c, twist_b, child_c, share in LIMB_TWIST_PAIRS:
        if parent_c in mapping and twist_b in keep_names and twist_b in ebones:
            eb_t = ebones[twist_b]
            eb_p = ebones[mapping[parent_c]]
            eb_t.use_connect = False
            eb_t.parent = eb_p
            if child_c and child_c in mapping and abs(share) > 1e-6:
                twists.append({"source": child_c, "nodes": [[twist_b, share]]})

    # Reparent all other kept bones off non-kept control/ORG bones
    for name in list(keep_names):
        eb = ebones.get(name)
        if eb is None or eb.parent is None:
            continue
        if eb.parent.name not in keep_names:
            anc = nearest_kept_ancestor(eb)
            eb.use_connect = False
            eb.parent = anc

    # Remove all non-kept bones FIRST so canonical names (`hips`, `chest`, `neck`, `head`, ...) are 100% free!
    for b in list(ebones):
        if b.name not in keep_names:
            ebones.remove(b)

    # Mark all remaining kept bones as deform
    for b in ebones:
        b.use_deform = True

    # Two-phase collision-free rename of canonical humanoid bones
    temp_map: List[Tuple[str, str]] = []
    for canon, src in mapping.items():
        if src == canon:
            continue
        eb = ebones.get(src)
        if eb is None:
            continue
        # If another kept bone happens to occupy `canon`, move it out of the way first
        if canon in ebones and ebones[canon] != eb:
            ebones[canon].name = f"{canon}_aux"
        tmp = f"__tmp_{canon}__"
        eb.name = tmp
        temp_map.append((tmp, canon))
    for tmp, canon in temp_map:
        if tmp in ebones:
            ebones[tmp].name = canon

    bpy.ops.object.mode_set(mode="OBJECT")
    arm_obj.data.pose_position = "REST"
    for m, new_pb, saved_mw in bone_parent_fixups:
        if new_pb in arm_obj.data.bones:
            m.parent_bone = new_pb
            m.matrix_world = saved_mw

    # 4. Orientation & height normalization (+Y up in glTF = +Z up in Blender; +Z forward in glTF = -Y forward in Blender)
    #    Bake transforms cleanly into EditBones and mesh vertices so Armature carrier stays identity!
    _normalize_orientation_and_ground(arm_obj, meshes, ground_mesh_names)

    # Compute leaf_tips and T-pose detection AFTER orientation & unit-scale normalization (in metres!)
    bpy.ops.object.select_all(action="DESELECT")
    arm_obj.select_set(True)
    bpy.context.view_layer.objects.active = arm_obj
    bpy.ops.object.mode_set(mode="EDIT")
    ebones = arm_obj.data.edit_bones

    canon_set = set(mapping.keys())
    leaf_tips: Dict[str, List[float]] = {}
    for b in ebones:
        if b.name in canon_set:
            continue
        if len(b.children) == 0:
            vec = b.tail - b.head
            if vec.length > 1e-4:
                leaf_tips[b.name] = [0.0, round(float(vec.length), 5), 0.0]

    # Detect T-pose / A-pose in normalized world space (matches Rust rig.rs: arm_dir.dot(down) < 0.5,
    # i.e. d.z > -0.5 in Blender Z-up where down is (0, 0, -1))
    arm_checks = []
    for ua_name, la_name in (("leftUpperArm", "leftLowerArm"), ("rightUpperArm", "rightLowerArm")):
        if ua_name in ebones and la_name in ebones:
            ua = arm_obj.matrix_world @ ebones[ua_name].head
            la = arm_obj.matrix_world @ ebones[la_name].head
            d = (la - ua).normalized()
            arm_checks.append(d.length > 0.5 and d.z > -0.5)
    is_tpose = bool(arm_checks) and all(arm_checks)

    # Keep Skirt.* bone roots parented under hips (not spine/chest) so counter-phase torso twist
    # never shears the skirt waistband target shape.
    if "hips" in ebones:
        hips_eb = ebones["hips"]
        for b in ebones:
            if "skirt" in b.name.lower() and b.parent is not None:
                if b.parent.name in ("spine", "chest", "upperChest"):
                    b.use_connect = False
                    b.parent = hips_eb

    bpy.ops.object.mode_set(mode="OBJECT")
    arm_obj.data.pose_position = "REST"

    # 5. Merge stray dynamic hair/coat/skirt weights off skin & limb/footwear meshes into rigid ancestors,
    #    then normalize skinning weights (<= 4 influences, finite, sum == 1.0), transferring nearest
    #    anatomical body/neighbor weights onto any vertex whose foreign helper groups were removed.
    if mesh_roles:
        _clean_stray_dynamic_weights(meshes, mesh_roles, arm_obj)
    _fix_cross_side_limb_weights(meshes, arm_obj)
    body_kd_info = _build_body_weight_kdtree(meshes, mesh_roles, arm_obj)
    orphaned: Dict[str, int] = {}
    for m in meshes:
        lost = _normalize_mesh_weights(m, arm_obj, authored_bones, body_kd_info)
        if lost:
            orphaned[m.name] = lost

    final_humanoid = {canon: canon for canon in mapping if canon in arm_obj.data.bones}
    # Record original -> canonical bone renames on armature custom property for downstream physics
    arm_obj["_openani_bone_renames"] = {src: canon for canon, src in mapping.items() if src != canon}
    return final_humanoid, twists, leaf_tips, is_tpose, orphaned


def _bake_world_transform(arm_obj: bpy.types.Object, meshes: List[bpy.types.Object], xform: Matrix) -> None:
    """Bake a world-space rotation/scale transform into Armature EditBones and skinned mesh vertices,
    without double-transforming bone-parented rigid meshes."""
    bpy.ops.object.select_all(action="DESELECT")
    arm_obj.hide_viewport = False
    arm_obj.hide_set(False)
    arm_obj.select_set(True)
    bpy.context.view_layer.objects.active = arm_obj
    bpy.ops.object.mode_set(mode="EDIT")
    arm_xform = arm_obj.matrix_world.inverted() @ xform @ arm_obj.matrix_world
    for eb in arm_obj.data.edit_bones:
        eb.transform(arm_xform, scale=True, roll=True)
    bpy.ops.object.mode_set(mode="OBJECT")

    seen_data = set()
    for m in meshes:
        if m.parent == arm_obj and m.parent_type == "BONE":
            continue
        if m.data in seen_data:
            continue
        seen_data.add(m.data)
        local_xform = m.matrix_world.inverted() @ xform @ m.matrix_world
        m.data.transform(local_xform, shape_keys=True)
        m.data.update()


def _normalize_orientation_and_ground(
    arm_obj: bpy.types.Object,
    meshes: List[bpy.types.Object],
    ground_mesh_names: Optional[Set[str]] = None,
) -> None:
    """Ensure model faces -Y in Blender (= +Z forward in glTF), feet on Z=0, scale in metres.
    Rotation/scale are baked into geometry so carrier nodes have identity rotation/scale;
    pure vertical grounding is applied as a clean root translation so non-connected child bones
    (like eyes) and bone-parented rigid accessories never double-translate."""
    mw = arm_obj.matrix_world
    bones = arm_obj.data.bones
    fwd_y = None
    if "leftFoot" in bones and "leftToes" in bones:
        p_foot = mw @ bones["leftFoot"].head_local
        p_toe = mw @ bones["leftToes"].head_local
        fwd_y = (p_toe - p_foot).y
    elif "head" in bones and "leftEye" in bones:
        p_head = mw @ bones["head"].head_local
        p_eye = mw @ bones["leftEye"].head_local
        fwd_y = (p_eye - p_head).y

    if fwd_y is not None and fwd_y > 0.01:
        _bake_world_transform(arm_obj, meshes, Matrix.Rotation(math.pi, 4, "Z"))

    foot_z_vals = []
    for fname in ("leftFoot", "rightFoot", "leftToes", "rightToes"):
        if fname in bones:
            foot_z_vals.append((mw @ bones[fname].head_local).z)
            foot_z_vals.append((mw @ bones[fname].tail_local).z)
    head_z = (mw @ bones["head"].tail_local).z if "head" in bones else None
    foot_floor_ref = min(foot_z_vals) if foot_z_vals else None
    approx_span = (
        abs(head_z - foot_floor_ref)
        if (head_z is not None and foot_floor_ref is not None and abs(head_z - foot_floor_ref) > 1e-3)
        else None
    )
    # Keep the outlier rejection for the legacy unit-scale estimate only. A low
    # triangle still counts toward the GLB floor even if it is below the feet.
    z_floor_cut = (
        foot_floor_ref - max(0.08 * approx_span, 0.08)
        if (foot_floor_ref is not None and approx_span is not None)
        else -float("inf")
    )

    ground_meshes = (
        [m for m in meshes if m.name in ground_mesh_names]
        if ground_mesh_names
        else [m for m in meshes if not m.hide_viewport and not m.hide_render]
    ) or meshes
    scale_min_z = float("inf")
    scale_max_z = float("-inf")
    for m in ground_meshes:
        for v in m.data.vertices:
            wz = (m.matrix_world @ v.co).z
            if wz < z_floor_cut:
                continue
            if wz < scale_min_z:
                scale_min_z = wz
            if wz > scale_max_z:
                scale_max_z = wz
    height = scale_max_z - scale_min_z
    if math.isfinite(height) and height >= 1e-4 and (height > 10.0 or height < 0.3):
        scale_factor = 1.65 / height
        if abs(scale_factor - 1.0) > 1e-3:
            _bake_world_transform(arm_obj, meshes, Matrix.Scale(scale_factor, 4))

    # Measure after the bake and refresh bone-parented object transforms. The
    # exporter uses base geometry (export_apply=False), not the active morph or
    # modifier stack. Loose vertices are not part of its triangle primitives.
    bpy.context.view_layer.update()
    floor_z = float("inf")
    for m in ground_meshes:
        data = m.data
        shape_keys = data.shape_keys
        basis = shape_keys.reference_key if shape_keys else None
        coords = basis.data if basis is not None else data.vertices
        matrix = m.matrix_world
        face_vertices = {i for poly in data.polygons for i in poly.vertices}
        for i in face_vertices:
            z = (matrix @ coords[i].co).z
            if math.isfinite(z):
                floor_z = min(floor_z, z)

    if not math.isfinite(floor_z) or abs(floor_z) <= 0.005:
        return

    # All outfits receive the same world-space offset. Move each hierarchy
    # only once, including meshes attached through intermediate parents.
    tmat = Matrix.Translation(Vector((0.0, 0.0, -floor_z)))
    carriers = {arm_obj, *meshes}
    for obj in carriers:
        parent = obj.parent
        while parent is not None and parent not in carriers:
            parent = parent.parent
        if parent is None:
            obj.matrix_world = tmat @ obj.matrix_world
    bpy.context.view_layer.update()


def _clean_stray_dynamic_weights(
    meshes: List[bpy.types.Object],
    mesh_roles: Dict[str, str],
    arm_obj: bpy.types.Object,
) -> None:
    """Redirect accidental hair/coat/skirt dynamic chain weights on `skin` and limb/prosthetic/footwear
    meshes onto their nearest rigid ancestor bone (e.g. `馬甲_0_16` -> `upperChest` on `Mecha Arm_L`,
    `額髮*_0` -> `head` on `Body`) so invisible garment/hair chains never tug skin or limbs."""
    dyn_tokens = (
        "hair", "bang", "braid", "ponytail", "twin", "ahoge", "fringe", "髮", "髪",
        "coat", "cape", "cloak", "ribbon", "bow", "tie", "sleeve", "scarf", "tassel",
        "馬甲", "振袖", "袖", "帯", "紐", "リボン", "領帯", "流蘇", "流苏",
        "skirt", "dress", "hakama", "pleat", "スカート", "裙",
    )
    limb_mesh_tokens = ("mecha", "prosthetic", "glove", "gauntlet", "wrist", "elbow", "shoe", "boot", "heel", "foot")
    bones = arm_obj.data.bones

    def is_dyn_garment_or_hair_bone(bname: str) -> bool:
        low = bname.lower()
        if "hair_root" in low or "elbow" in low:
            return False
        words = set(re.split(r"[^a-z0-9]+", low))
        for tok in dyn_tokens:
            if any(ord(c) > 127 for c in tok):
                if tok in bname:
                    return True
            elif len(tok) <= 3:
                if tok in words:
                    return True
            else:
                if tok in low:
                    return True
        return False

    dyn_bones = {b.name for b in bones if is_dyn_garment_or_hair_bone(b.name)}
    if not dyn_bones:
        return

    rigid_anc_cache: Dict[str, Optional[str]] = {}
    for bname in dyn_bones:
        cur = bones[bname].parent
        while cur is not None and cur.name in dyn_bones:
            cur = cur.parent
        rigid_anc_cache[bname] = cur.name if cur is not None else None

    for m in meshes:
        role = mesh_roles.get(m.name, "plain")
        mlow = m.name.lower()
        is_skin_or_limb = (
            role in ("skin", "stockings")
            or any(tok in mlow for tok in limb_mesh_tokens)
        )
        if not is_skin_or_limb:
            continue
        mask_vgs = {
            mod.vertex_group
            for mod in m.modifiers
            if mod.type == "MASK" and getattr(mod, "vertex_group", "")
        }
        for vg in list(m.vertex_groups):
            if vg.name in dyn_bones and vg.name not in mask_vgs:
                anc = rigid_anc_cache.get(vg.name)
                if anc:
                    merge_vertex_group(m, vg.name, anc)

    # On vertex-simulated skirt meshes, fold upper-torso (`spine`/`chest`/`upperChest`) waistband
    # weights into `hips` so counter-phase spine/hips sway does not warp the skirt's rest cone.
    # Skip one-piece dresses and bone-driven skirts so they keep proper torso deformation.
    if "hips" in bones:
        skirt_bone_tokens = ("skirt", "dress", "hakama", "pleat", "スカート", "裙")
        skirt_bone_names = {
            b.name for b in bones
            if any(tok in b.name.lower() or tok in b.name for tok in skirt_bone_tokens)
        }
        for m in meshes:
            if mesh_roles.get(m.name) != "skirt":
                continue
            if "dress" in m.name.lower():
                continue
            if skirt_bone_names and len(m.data.vertices) > 0:
                skirt_vg_ids = {vg.index for vg in m.vertex_groups if vg.name in skirt_bone_names}
                if skirt_vg_ids:
                    weighted = sum(
                        1 for v in m.data.vertices
                        if sum(g.weight for g in v.groups if g.group in skirt_vg_ids) > 0.2
                    )
                    if weighted * 5 >= len(m.data.vertices) * 2:
                        continue
            mask_vgs = {
                mod.vertex_group
                for mod in m.modifiers
                if mod.type == "MASK" and getattr(mod, "vertex_group", "")
            }
            for torso_b in ("spine", "chest", "upperChest"):
                if torso_b in m.vertex_groups and torso_b not in mask_vgs:
                    merge_vertex_group(m, torso_b, "hips")


def _fix_cross_side_limb_weights(
    meshes: List[bpy.types.Object],
    arm_obj: bpy.types.Object,
) -> None:
    """Repair mirrored cross-side limb weights authored in .blend files (e.g. left shoe cuff
    vertices weighted to `rightLowerLeg` or left shirt vertices weighted to `rightShoulder`).
    Only reassigns a weight when the vertex is clearly on the opposite side (`|x| > 3cm`) AND
    the mirror bone is strictly closer in 3D space (< 0.70x distance)."""
    bones = arm_obj.data.bones
    arm_mw = arm_obj.matrix_world
    bone_names = {b.name for b in bones}
    bone_centers: Dict[str, Vector] = {
        b.name: arm_mw @ ((b.head_local + b.tail_local) * 0.5)
        for b in bones
    }

    def _mirror_name(name: str) -> Optional[str]:
        if name.startswith("left"):
            cand = "right" + name[4:]
            return cand if cand in bone_names else None
        if name.startswith("right"):
            cand = "left" + name[5:]
            return cand if cand in bone_names else None
        for a, b in ((".L", ".R"), (".R", ".L"), ("_L", "_R"), ("_R", "_L")):
            if a in name:
                cand = name.replace(a, b, 1)
                if cand in bone_names and cand != name:
                    return cand
        return None

    # Precompute pelvis midline X so cross-side checks stay valid on offset rigs
    hips_b = bones.get("hips")
    mid_x = float(bone_centers["hips"].x) if hips_b is not None else 0.0

    # Precompute only clearly lateral limb/clavicle/toe bones (center |x - mid_x| > 2.5cm)
    lateral_mirror: Dict[str, Tuple[int, str]] = {}  # bone -> (side_sign +1=L/-1=R, mirror_name)
    for bname, bc in bone_centers.items():
        dx = bc.x - mid_x
        if abs(dx) < 0.025:
            continue
        mname = _mirror_name(bname)
        if mname and (bone_centers[mname].x - mid_x) * dx < 0.0:
            lateral_mirror[bname] = (1 if dx > 0.0 else -1, mname)
    if not lateral_mirror:
        return

    bc_np = {k: np.array([v.x, v.y, v.z], dtype=np.float32) for k, v in bone_centers.items()}
    for m in meshes:
        if not m.vertex_groups or not any(mod.type == "ARMATURE" for mod in m.modifiers):
            continue
        nv = len(m.data.vertices)
        if nv == 0:
            continue
        mw = np.asarray(m.matrix_world, dtype=np.float32)
        co = np.empty((nv, 3), dtype=np.float32)
        m.data.vertices.foreach_get("co", co.ravel())
        wco_all = (co @ mw[:3, :3].T) + mw[:3, 3]
        vdx_all = wco_all[:, 0] - mid_x
        lat_indices = np.flatnonzero(np.abs(vdx_all) >= 0.030)
        if len(lat_indices) == 0:
            continue
        # Pre-filter vertex groups to only lateral mirrored bone groups
        vg_info = {}
        for vg in m.vertex_groups:
            info = lateral_mirror.get(vg.name)
            if info is not None:
                vg_info[vg.index] = (vg.name, info[0], info[1], bc_np[vg.name], bc_np[info[1]])
        if not vg_info:
            continue
        verts_data = m.data.vertices
        transfers: List[Tuple[int, str, str, float]] = []
        for vi in lat_indices.tolist():
            v_side = 1 if vdx_all[vi] > 0.0 else -1
            wco = wco_all[vi]
            for g in verts_data[vi].groups:
                if g.weight <= 1e-4:
                    continue
                entry = vg_info.get(g.group)
                if entry is None:
                    continue
                vg_name, b_side, mname, c_cur, c_mir = entry
                if b_side == v_side:
                    continue
                d_cur_sq = float(np.sum((wco - c_cur) ** 2))
                d_mir_sq = float(np.sum((wco - c_mir) ** 2))
                if d_mir_sq < d_cur_sq * 0.49:
                    transfers.append((vi, vg_name, mname, float(g.weight)))
        if not transfers:
            continue
        for vi, src_n, dst_n, wt in transfers:
            src_vg = m.vertex_groups.get(src_n)
            dst_vg = m.vertex_groups.get(dst_n) or m.vertex_groups.new(name=dst_n)
            if src_vg is not None:
                src_vg.remove([vi])
            existing = 0.0
            for g in m.data.vertices[vi].groups:
                if g.group == dst_vg.index:
                    existing = float(g.weight)
                    break
            dst_vg.add([vi], existing + wt, "REPLACE")


def _build_body_weight_kdtree(
    meshes: List[bpy.types.Object],
    mesh_roles: Optional[Dict[str, str]],
    arm_obj: bpy.types.Object,
):
    """Build a world-space KDTree of valid torso/limb deform weights on `skin` meshes so orphaned
    garment vertices (e.g. `School Straps` weighted to non-rig `G_Belt*` groups) inherit smooth
    anatomical weights instead of collapsing onto `hips`."""
    from mathutils import kdtree

    valid_bones = {b.name for b in arm_obj.data.bones if b.use_deform}
    skip_bones = {
        b for b in valid_bones
        if any(tok in b.lower() for tok in ("breast", "eye", "jaw", "thumb", "index", "middle", "ring", "little", "pinky", "toe"))
    }
    pts: List[Vector] = []
    wts: List[Dict[str, float]] = []
    for m in meshes:
        role = (mesh_roles or {}).get(m.name, "plain")
        if role != "skin" or "nail" in m.name.lower():
            continue
        mw = m.matrix_world
        vgs = m.vertex_groups
        for v in m.data.vertices:
            vw: Dict[str, float] = {}
            for g in v.groups:
                if g.weight > 1e-5 and g.group < len(vgs):
                    bname = vgs[g.group].name
                    if bname in valid_bones and bname not in skip_bones:
                        vw[bname] = vw.get(bname, 0.0) + float(g.weight)
            tot = sum(vw.values())
            if tot > 1e-5:
                pts.append(mw @ v.co)
                wts.append({k: val / tot for k, val in vw.items()})
    if not pts:
        return None
    kd = kdtree.KDTree(len(pts))
    for idx, co in enumerate(pts):
        kd.insert(co, idx)
    kd.balance()
    return (kd, wts)


def _normalize_mesh_weights(
    mesh_obj: bpy.types.Object,
    arm_obj: bpy.types.Object,
    authored_bones: Optional[Set[str]] = None,
    body_kd_info=None,
) -> int:
    """Guarantee <= 4 finite positive bone weights per vertex summing to 1.0,
    while preserving non-bone vertex groups used by MASK modifiers (e.g. HeelsMask, MechaArmMask).

    When a vertex on a skinned mesh loses all weights because its foreign/non-deform groups were
    pruned, transfer smooth weights from the nearest Body skin / same-mesh weighted vertices
    via KDTree instead of dumping onto `hips`."""
    from mathutils import kdtree

    valid_bones = {b.name for b in arm_obj.data.bones if b.use_deform}
    has_armature_mod = any(mod.type == "ARMATURE" for mod in mesh_obj.modifiers)
    mask_vgs = {
        mod.vertex_group
        for mod in mesh_obj.modifiers
        if mod.type == "MASK" and getattr(mod, "vertex_group", "")
    } | {
        vg.name
        for vg in mesh_obj.vertex_groups
        if vg.name.lower().startswith("mask_") or vg.name.lower().endswith("mask")
    }
    removed_bones = {
        vg.index for vg in mesh_obj.vertex_groups
        if vg.name in (authored_bones or ()) and vg.name not in valid_bones and vg.name not in mask_vgs
    }
    bereft = {
        v.index for v in mesh_obj.data.vertices
        if any(g.group in removed_bones and g.weight > 1e-6 for g in v.groups)
    } if removed_bones else set()
    orphaned = 0
    # Remove vertex groups matching neither any valid deform bone nor any Mask modifier
    for vg in list(mesh_obj.vertex_groups):
        if vg.name not in valid_bones and vg.name not in mask_vgs:
            mesh_obj.vertex_groups.remove(vg)

    bone_vg_ids = {vg.index for vg in mesh_obj.vertex_groups if vg.name in valid_bones}
    if not bone_vg_ids and not (has_armature_mod and body_kd_info is not None):
        return 0

    vgs = mesh_obj.vertex_groups
    mw = mesh_obj.matrix_world
    self_pts: List[Vector] = []
    self_wts: List[Dict[str, float]] = []
    missing_verts: List[int] = []

    for v in mesh_obj.data.vertices:
        pairs = [
            (g.group, g.weight)
            for g in v.groups
            if g.group in bone_vg_ids and math.isfinite(g.weight) and g.weight > 1e-6
        ]
        if not pairs:
            missing_verts.append(v.index)
            continue
        pairs.sort(key=lambda kv: kv[1], reverse=True)
        keep = pairs[:4]
        drop = pairs[4:]
        for gid, _ in drop:
            vgs[gid].remove([v.index])
        total = sum(w for _, w in keep)
        if total <= 1e-6:
            missing_verts.append(v.index)
            continue
        if abs(total - 1.0) > 1e-4 or drop:
            for gid, w in keep:
                vgs[gid].add([v.index], w / total, "REPLACE")
        self_pts.append(mw @ v.co)
        self_wts.append({vgs[gid].name: w / total for gid, w in keep})

    if missing_verts:
        self_kd = None
        if self_pts:
            self_kd = kdtree.KDTree(len(self_pts))
            for idx, co in enumerate(self_pts):
                self_kd.insert(co, idx)
            self_kd.balance()

        fallback_vg = (
            vgs.get("hips")
            or (next((vg for vg in vgs if vg.index in bone_vg_ids), None))
        )
        for vi in missing_verts:
            vw = mw @ mesh_obj.data.vertices[vi].co
            transferred: Dict[str, float] = {}
            # Prefer Body KDTree when within 8 cm of body skin; otherwise same-mesh weighted neighbors
            used_source = None
            if body_kd_info is not None:
                bkd, bwts = body_kd_info
                bfound = bkd.find_n(vw, 6)
                if bfound and (bfound[0][2] <= 0.08 or self_kd is None):
                    used_source = (bfound, bwts)
            if used_source is None and self_kd is not None:
                sfound = self_kd.find_n(vw, 6)
                if sfound:
                    used_source = (sfound, self_wts)
            if used_source is not None:
                found, src_wts = used_source
                for _, nidx, dist in found:
                    inv_d = 1.0 / max(dist, 0.002)
                    for bname, bw in src_wts[nidx].items():
                        transferred[bname] = transferred.get(bname, 0.0) + bw * inv_d
            top4 = sorted(transferred.items(), key=lambda kv: -kv[1])[:4]
            norm = sum(w for _, w in top4)
            if norm > 1e-8:
                for bname, w in top4:
                    vg_dst = vgs.get(bname) or vgs.new(name=bname)
                    vg_dst.add([vi], w / norm, "REPLACE")
            elif fallback_vg is not None:
                fallback_vg.add([vi], 1.0, "REPLACE")
                orphaned += vi in bereft
    return orphaned


def transfer_tight_garment_weights(skin_meshes, tight_meshes, arm_obj):
    """Match skin-tight fabric (stockings/bodysuits) to barycentric body weights, with normal &
    left/right anatomical guards so opposite legs or torso/arms never bleed into each other."""
    from mathutils.bvhtree import BVHTree
    from mathutils.geometry import area_tri

    if not tight_meshes:
        return
    deform = {bone.name for bone in arm_obj.data.bones if bone.use_deform}
    # Exclude head/face/hand/nail skin meshes from garment weight transfer targets
    exclude_skin = ("head", "face", "eye", "lash", "brow", "mouth", "teeth", "tongue", "nail")
    exclude_bones = {"head", "neck", "jaw", "leftEye", "rightEye", "leftHand", "rightHand"}
    points, normals, weights, triangles = [], [], [], []
    for obj in skin_meshes:
        if any(tok in obj.name.lower() for tok in exclude_skin):
            continue
        mesh = obj.data
        mesh.calc_loop_triangles()
        offset = len(points)
        nmat = obj.matrix_world.to_3x3().inverted_safe().transposed()
        for vertex in mesh.vertices:
            points.append(obj.matrix_world @ vertex.co)
            normals.append((nmat @ vertex.normal).normalized())
            weights.append({obj.vertex_groups[g.group].name: g.weight for g in vertex.groups
                            if g.weight > 1e-5 and obj.vertex_groups[g.group].name in deform
                            and obj.vertex_groups[g.group].name not in exclude_bones})
        triangles.extend(tuple(offset + i for i in tri.vertices) for tri in mesh.loop_triangles)
    if not triangles:
        return
    surface = BVHTree.FromPolygons(points, triangles, all_triangles=True)
    skin_bones = set().union(*(w.keys() for w in weights))
    for obj in tight_meshes:
        groups = obj.vertex_groups
        nmat = obj.matrix_world.to_3x3().inverted_safe().transposed()
        for vertex in obj.data.vertices:
            current = [(g.group, groups[g.group].name) for g in vertex.groups
                       if g.weight > 1e-5 and groups[g.group].name in deform]
            if not current or any(name not in skin_bones for _, name in current):
                continue
            vw = obj.matrix_world @ vertex.co
            vn = (nmat @ vertex.normal).normalized()
            hit, hit_n, face, distance = surface.find_nearest(vw, 0.020)
            if face is None:
                continue
            # Reject back-facing or opposite-side body hits (e.g. inner thigh picking up opposite leg)
            if hit_n.length_squared > 0.25 and vn.dot(hit_n) < 0.2:
                continue
            if abs(vw.x) > 0.02 and vw.x * hit.x < -0.005:
                continue
            indices = triangles[face]
            a, b, c = (points[i] for i in indices)
            areas = (area_tri(hit, b, c), area_tri(a, hit, c), area_tri(a, b, hit))
            merged = {}
            for i, area in zip(indices, areas):
                for name, weight in weights[i].items():
                    merged[name] = merged.get(name, 0.) + area * weight
            total = sum(merged.values())
            if total <= 1e-12:
                continue
            blend = min(1., (0.020 - distance) / 0.010)
            merged = {name: blend * w / total for name, w in merged.items()}
            for gid, name in current:
                merged[name] = merged.get(name, 0.) + (1. - blend) * groups[gid].weight(vertex.index)
            top = sorted(merged.items(), key=lambda item: -item[1])[:4]
            norm = sum(w for _, w in top)
            if norm <= 1e-12:
                continue
            for gid, _ in current:
                groups[gid].remove([vertex.index])
            for name, weight in top:
                if weight > 0.:
                    (groups.get(name) or groups.new(name=name)).add([vertex.index], weight / norm, "REPLACE")


def _matches_expr_pattern(klow: str, pat: str) -> bool:
    """Match morph names cleanly on exact equality, standard VRoid/VRC prefixes, or token boundaries."""
    if klow == pat:
        return True
    # Strip numeric prefix like '0.まばたき', '12_blink', and VRoid/VRC/Blender prefixes
    stripped = re.sub(r"^\d+[._\-\s]+", "", klow).strip()
    for pref in ("fcl_all_", "fcl_eye_", "fcl_mth_", "fcl_brw_", "fcl_ha_", "vrc.v_", "vrc.", "blendshape1.", "basis_"):
        if stripped.startswith(pref):
            stripped = stripped[len(pref):].strip()
    if stripped == pat:
        return True
    # CJK match: exact token after delimiter or substring for >= 2 chars
    if any(ord(ch) > 127 for ch in pat):
        if len(pat) >= 2 and pat in stripped:
            return True
        return pat in re.split(r"[._\-\s]+", stripped)
    # Short ASCII tokens match on delimiter boundaries (e.g. 'joy' in 'fcl_all_joy', 'a' in 'mth_a')
    tokens = [t for t in re.split(r"[^a-z0-9]+", stripped) if t]
    if pat in tokens:
        return True
    return len(pat) >= 5 and pat in stripped


def _is_body_slider(name: str) -> bool:
    low = name.lower().strip()
    if low in ARKIT_NAMES:
        return False
    for pats in EXPRESSION_PATTERNS.values():
        if any(_matches_expr_pattern(low, p) for p in pats):
            return False
    return any(tok in low for tok in BODY_SLIDER_TOKENS)


def _bake_body_sliders(mesh, blocks, sliders):
    """Keep each surviving relative key's authored delta when replacing Basis."""
    basis = blocks[0]

    def coords(key):
        values = np.empty((len(key.data), 3), dtype=np.float32)
        key.data.foreach_get("co", values.ravel())
        return values

    original = coords(basis)
    baked = original.copy()
    def delta(key):
        parent = key.relative_key
        return coords(key) - (original if parent == basis else coords(parent))

    for key in blocks[1:]:
        if key.name not in sliders or key.mute or not key.value:
            continue
        change = delta(key) * key.value
        group = mesh.vertex_groups.get(key.vertex_group) if key.vertex_group else None
        if group is not None:
            weights = [next((g.weight for g in v.groups if g.group == group.index), 0.)
                       for v in mesh.data.vertices]
            change *= np.asarray(weights, dtype=np.float32)[:, None]
        baked += change

    # Snapshot dependent keys before changing any of their reference shapes.
    dependent = {key.name: delta(key) for key in blocks[1:]
                 if key.name not in sliders and key.relative_key != basis}
    for key in blocks[1:]:
        if key.name in sliders:
            continue
        offset = dependent[key.name] if key.name in dependent else coords(key) - original
        key.relative_key = basis
        key.data.foreach_set("co", (baked + offset).ravel())
    basis.data.foreach_set("co", baked.ravel())
    mesh.data.vertices.foreach_set("co", baked.ravel())
    mesh.data.update()
    return baked


def _extract_mustard_body_sliders(arm_obj: Optional[bpy.types.Object]) -> Set[str]:
    """Read non-Face MustardUI custom property shape keys (e.g. `Spine`, `Plus Gutles`, `Chubby`) if present."""
    out: Set[str] = set()
    if arm_obj is None or arm_obj.data is None:
        return out
    for holder in (arm_obj, arm_obj.data):
        props = holder.get("MustardUI_CustomProperties")
        if not props:
            continue
        for item in props:
            if not hasattr(item, "get"):
                continue
            sec = str(item.get("section", "")).strip().lower()
            rna = str(item.get("rna", ""))
            if sec == "face" or "key_blocks[" not in rna:
                continue
            m = re.search(r'key_blocks\["([^"]+)"\]', rna)
            if m:
                out.add(m.group(1))
    return out


# Live interactive MustardUI body/breast sliders preserved on Body AND transferred to garments
# (canonical name, Russian UI label, min, max)
LIVE_BODY_SLIDERS: Tuple[Tuple[str, str, float, float], ...] = (
    ("Breast Size", "Размер груди", -0.5, 1.0),
    ("Breasts Natural", "Естественная грудь", 0.0, 1.0),
    ("Breasts Perky", "Упругая грудь", 0.0, 1.0),
    ("Breasts Implants", "Объёмная грудь", 0.0, 1.0),
    ("Breasts Soggy", "Мягкая грудь", 0.0, 1.0),
    ("Breasts Gone", "Уменьшить грудь", 0.0, 1.0),
    ("Thin Waist", "Талия", 0.0, 1.0),
    ("Hip Size", "Ширина бёдер", 0.0, 1.0),
    ("Thick legs", "Объём ног", 0.0, 1.0),
    ("Glutes Size", "Объём ягодиц", 0.0, 2.0),
    ("Voluptuous", "Пышность", 0.0, 1.0),
)
LIVE_BODY_SLIDER_BY_LOW = {name.lower(): (name, label, lo, hi) for name, label, lo, hi in LIVE_BODY_SLIDERS}


def _transfer_body_sliders_to_garments(
    meshes: List[bpy.types.Object],
    mesh_roles: Dict[str, str],
    mustard_sliders: Set[str],
) -> List[dict]:
    """Transfer both active static body sliders (e.g. Narrow Shoulders, BasicTweaks, Fitness)
    and live interactive body/breast sliders (Breast Size, Breasts Natural/Perky/Implants/Soggy,
    Thick legs, etc.) from Body to all rigged clothing meshes via 8-NN Gaussian KD-tree + 4.5%
    outward normal margin (matching `ryuko-pose-studio/tools/export_ryuko_v2.py`).
    Returns metadata list for `extras.openanimates.bodySliders`."""
    from mathutils import kdtree

    skin_candidates = [
        m for m in meshes
        if mesh_roles.get(m.name) == "skin"
        and m.data.shape_keys is not None
        and len(m.data.shape_keys.key_blocks) > 1
        and "nail" not in m.name.lower()
    ]
    if not skin_candidates:
        return []
    body = max(skin_candidates, key=lambda m: len(m.data.vertices))
    body_sk = body.data.shape_keys.key_blocks
    body_mw = np.asarray(body.matrix_world, dtype=np.float32)
    body_basis_local = np.empty((len(body_sk[0].data), 3), dtype=np.float32)
    body_sk[0].data.foreach_get("co", body_basis_local.ravel())
    body_basis_world = (body_basis_local @ body_mw[:3, :3].T) + body_mw[:3, 3]

    body_nrm_local = np.empty((len(body.data.vertices), 3), dtype=np.float32)
    body.data.vertices.foreach_get("normal", body_nrm_local.ravel())
    body_nrm_world = body_nrm_local @ np.linalg.pinv(body_mw[:3, :3])
    body_nrm_world /= np.maximum(np.linalg.norm(body_nrm_world, axis=1, keepdims=True), 1e-6)

    # Identify live sliders present on Body + active static sliders to propagate to clothes lacking them
    live_meta: List[dict] = []
    live_defaults: Dict[str, float] = {}
    live_deltas_world: Dict[str, np.ndarray] = {}
    static_active_deltas_world: Dict[str, Tuple[float, np.ndarray]] = {}
    body_active_world = body_basis_world.copy()
    for kb in body_sk[1:]:
        low = kb.name.strip().lower()
        arr_local = np.empty((len(kb.data), 3), dtype=np.float32)
        kb.data.foreach_get("co", arr_local.ravel())
        delta_local = arr_local - body_basis_local
        max_disp = float(np.max(np.linalg.norm(delta_local, axis=1)))
        if max_disp < 1e-3:
            continue
        delta_world = delta_local @ body_mw[:3, :3].T
        if not kb.mute and abs(kb.value) > 1e-4:
            if not any(tok in low for tok in ("vagina", "anus", "areola", "nipple", "labia", "clit", "pubic", "penis", "balls")):
                body_active_world += float(kb.value) * delta_world
        if low in LIVE_BODY_SLIDER_BY_LOW:
            canon_name, label, lo, hi = LIVE_BODY_SLIDER_BY_LOW[low]
            default_val = float(max(lo, min(hi, kb.value)))
            live_meta.append({
                "name": kb.name,
                "label": label,
                "default": round(default_val, 4),
                "min": lo,
                "max": hi,
            })
            live_defaults[kb.name] = default_val
            live_deltas_world[kb.name] = delta_world
        elif (_is_body_slider(kb.name) or kb.name in mustard_sliders) and not kb.mute and abs(kb.value) > 1e-4:
            # Skip internal/genital/nipple micro-sliders when adapting outer clothing
            if any(tok in low for tok in ("vagina", "anus", "areola", "nipple", "labia", "clit", "pubic", "penis", "balls")):
                continue
            static_active_deltas_world[kb.name] = (float(kb.value), delta_world)

    if not live_deltas_world and not static_active_deltas_world:
        return live_meta

    skip_garment = ("shoe", "boot", "heel", "nail", "plate", "spike", "glove", "mecha", "hair")
    garment_targets = [
        m for m in meshes
        if m != body
        and mesh_roles.get(m.name) in ("garment", "skirt", "stockings")
        and any(mod.type == "ARMATURE" for mod in m.modifiers)
        and not any(tok in m.name.lower() for tok in skip_garment)
    ]
    if not garment_targets:
        return live_meta

    kd_basis = kdtree.KDTree(len(body_basis_world))
    for i, co in enumerate(body_basis_world):
        kd_basis.insert(co, i)
    kd_basis.balance()

    kd_active = kdtree.KDTree(len(body_active_world))
    for i, co in enumerate(body_active_world):
        kd_active.insert(co, i)
    kd_active.balance()

    body_slider_keys = set(live_deltas_world.keys()) | set(static_active_deltas_world.keys())
    K_NEIGHBORS = 8
    for cobj in garment_targets:
        cmw = np.asarray(cobj.matrix_world, dtype=np.float32)
        cinv = np.linalg.inv(cmw[:3, :3])
        c_local = np.empty((len(cobj.data.vertices), 3), dtype=np.float32)
        cobj.data.vertices.foreach_get("co", c_local.ravel())
        c_world = (c_local @ cmw[:3, :3].T) + cmw[:3, 3]

        existing_sk_names = set(cobj.data.shape_keys.key_blocks.keys()) if cobj.data.shape_keys else set()
        has_own_body_sks = bool(existing_sk_names & body_slider_keys)

        # In Blender MustardUI/Rigify scenes, any garment without its own body shape keys
        # is authored directly around the scene's active visible Body state (kb.value).
        # Shifting its Basis by -sum(default_k * delta_k) prevents double-applying default
        # body sliders and static active sliders (Narrow Shoulders, Fitness, etc.).
        authored_on_active = not has_own_body_sks

        kd = kd_active if authored_on_active else kd_basis
        n_verts = len(c_world)
        idx_mat = np.zeros((n_verts, K_NEIGHBORS), dtype=np.int32)
        w_mat = np.zeros((n_verts, K_NEIGHBORS), dtype=np.float32)
        falloff = np.zeros((n_verts, 1), dtype=np.float32)
        for vi, pt in enumerate(c_world):
            found = kd.find_n(pt, K_NEIGHBORS)
            d0 = found[0][2]
            f = max(0.0, min(1.0, 1.0 - (d0 - 0.025) / 0.12))
            falloff[vi, 0] = f
            sigma = max(d0 * 0.85, 0.012)
            ws = [(bi, math.exp(-(dist * dist) / (2.0 * sigma * sigma))) for (_, bi, dist) in found]
            wsum = sum(w for _, w in ws) or 1.0
            for ki, (bi, w) in enumerate(ws):
                idx_mat[vi, ki] = bi
                w_mat[vi, ki] = w / wsum

        avg_nrm = np.einsum("vk,vkd->vd", w_mat, body_nrm_world[idx_mat])
        avg_nrm /= np.maximum(np.linalg.norm(avg_nrm, axis=1, keepdims=True), 1e-6)

        if not cobj.data.shape_keys:
            cobj.shape_key_add(name="Basis", from_mix=False)

        if authored_on_active:
            # Garment was sculpted over Body's active slider state:
            # 1. Static active sliders (Narrow Shoulders, Fitness, etc.) are ALREADY baked in — skip them!
            # 2. For live sliders, compute deltas at Body_active, subtract sum(default_k * delta_k)
            #    from Basis, and add live keys relative to that shifted Basis. At runtime default
            #    sliders, the garment evaluates to its EXACT original author-sculpted geometry!
            computed_live: Dict[str, np.ndarray] = {}
            default_offset_l = np.zeros_like(c_local)
            for lname, b_delta in live_deltas_world.items():
                if lname in existing_sk_names:
                    continue
                c_delta_w = np.einsum("vk,vkd->vd", w_mat, b_delta[idx_mat]) * falloff
                if float(np.max(np.linalg.norm(c_delta_w, axis=1))) < 4e-4:
                    continue
                outward = np.sum(c_delta_w * avg_nrm, axis=1, keepdims=True)
                extra = avg_nrm * np.maximum(outward, 0.0) * 0.025
                c_delta_l = (c_delta_w + extra) @ cinv.T
                computed_live[lname] = c_delta_l
                dval = live_defaults.get(lname, 0.0)
                if abs(dval) > 1e-4:
                    default_offset_l += dval * c_delta_l

            base_l = c_local - default_offset_l
            cobj.data.vertices.foreach_set("co", base_l.ravel())
            cobj.data.shape_keys.key_blocks[0].data.foreach_set("co", base_l.ravel())
            # Translate any pre-existing garment shape keys by the same rebase offset
            # so their deltas relative to Basis stay unchanged.
            for existing_kb in cobj.data.shape_keys.key_blocks[1:]:
                ek_co = np.empty_like(c_local)
                existing_kb.data.foreach_get("co", ek_co.ravel())
                existing_kb.data.foreach_set("co", (ek_co - default_offset_l).ravel())
            for lname, c_delta_l in computed_live.items():
                kb = cobj.shape_key_add(name=lname, from_mix=False)
                kb.data.foreach_set("co", (base_l + c_delta_l).ravel())
                kb.value = 0.0
            cobj.data.update()
        else:
            # 1. Transfer missing static active body sliders (e.g. Narrow Shoulders, Fitness, BasicTweaks)
            for sname, (sval, b_delta) in static_active_deltas_world.items():
                if sname in existing_sk_names:
                    continue
                c_delta_w = np.einsum("vk,vkd->vd", w_mat, b_delta[idx_mat]) * falloff
                if float(np.max(np.linalg.norm(c_delta_w, axis=1))) < 4e-4:
                    continue
                outward = np.sum(c_delta_w * avg_nrm, axis=1, keepdims=True)
                extra = avg_nrm * np.maximum(outward, 0.0) * 0.045
                c_delta_l = (c_delta_w + extra) @ cinv.T
                kb = cobj.shape_key_add(name=sname, from_mix=False)
                kb.data.foreach_set("co", (c_local + c_delta_l).ravel())
                kb.value = sval

            # 2. Transfer live interactive body/breast sliders onto every garment mesh
            for lname, b_delta in live_deltas_world.items():
                if lname in existing_sk_names:
                    continue
                c_delta_w = np.einsum("vk,vkd->vd", w_mat, b_delta[idx_mat]) * falloff
                if float(np.max(np.linalg.norm(c_delta_w, axis=1))) < 4e-4:
                    continue
                outward = np.sum(c_delta_w * avg_nrm, axis=1, keepdims=True)
                extra = avg_nrm * np.maximum(outward, 0.0) * 0.045
                c_delta_l = (c_delta_w + extra) @ cinv.T
                kb = cobj.shape_key_add(name=lname, from_mix=False)
                kb.data.foreach_set("co", (c_local + c_delta_l).ravel())
                kb.value = 0.0

    return live_meta


def fix_garment_face_normals(
    meshes: List[bpy.types.Object],
    mesh_roles: Dict[str, str],
) -> None:
    """Reverse whole garment islands only when their authored faces point inward."""
    from mathutils import kdtree
    from mathutils.bvhtree import BVHTree

    skin_candidates = [m for m in meshes if mesh_roles.get(m.name) == "skin"]
    if not skin_candidates:
        return
    body = max(skin_candidates, key=lambda m: len(m.data.vertices))
    body_mw = np.asarray(body.matrix_world, dtype=np.float32)
    # Use the body's evaluated shape-keyed positions (if any) for the outward reference.
    if body.data.shape_keys and len(body.data.shape_keys.key_blocks) > 1:
        body_basis_local = np.empty((len(body.data.vertices), 3), dtype=np.float32)
        body.data.shape_keys.key_blocks[0].data.foreach_get("co", body_basis_local.ravel())
        body_pos_local = body_basis_local.copy()
        for kb in body.data.shape_keys.key_blocks[1:]:
            if not kb.mute and abs(kb.value) > 1e-4:
                arr = np.empty_like(body_basis_local)
                kb.data.foreach_get("co", arr.ravel())
                body_pos_local += float(kb.value) * (arr - body_basis_local)
    else:
        body_pos_local = np.empty((len(body.data.vertices), 3), dtype=np.float32)
        body.data.vertices.foreach_get("co", body_pos_local.ravel())
    body_pos_w = (body_pos_local @ body_mw[:3, :3].T) + body_mw[:3, 3]
    body_nrm_local = np.empty((len(body.data.vertices), 3), dtype=np.float32)
    body.data.vertices.foreach_get("normal", body_nrm_local.ravel())
    body_nrm_w = body_nrm_local @ np.linalg.pinv(body_mw[:3, :3])
    body_nrm_w /= np.maximum(np.linalg.norm(body_nrm_w, axis=1, keepdims=True), 1e-6)

    kd = kdtree.KDTree(len(body_pos_w))
    for i, co in enumerate(body_pos_w):
        kd.insert(co, i)
    kd.balance()

    for obj in meshes:
        if obj == body or mesh_roles.get(obj.name) not in ("garment", "skirt", "stockings"):
            continue
        me = obj.data
        n_polys = len(me.polygons)
        n_verts = len(me.vertices)
        if n_polys == 0 or n_verts == 0:
            continue

        # Weld for adjacency only (0.05mm quantization), so UV seams don't split islands.
        mw = obj.matrix_world
        mw_np = np.asarray(mw, dtype=np.float64)
        rot_nrm = mw.to_3x3().inverted_safe().transposed()
        v_local = np.empty((n_verts, 3), dtype=np.float32)
        me.vertices.foreach_get("co", v_local.ravel())
        v_world = (v_local.astype(np.float64) @ mw_np[:3, :3].T) + mw_np[:3, 3]
        _, welded = np.unique(np.rint(v_world * 20000.0).astype(np.int64), axis=0, return_inverse=True)
        welded = welded.reshape(-1)

        edge_to_polys: Dict[Tuple[int, int], List[int]] = {}
        for pi, poly in enumerate(me.polygons):
            verts = poly.vertices
            for k in range(len(verts)):
                wa = int(welded[verts[k]])
                wb = int(welded[verts[(k + 1) % len(verts)]])
                if wa != wb:
                    edge_to_polys.setdefault((min(wa, wb), max(wa, wb)), []).append(pi)

        adj: List[List[int]] = [[] for _ in range(n_polys)]
        for faces in edge_to_polys.values():
            if len(faces) == 2 and faces[0] != faces[1]:
                p0, p1 = faces
                adj[p0].append(p1)
                adj[p1].append(p0)

        visited = [False] * n_polys
        to_flip: List[int] = []
        surface = None
        for start in range(n_polys):
            if visited[start]:
                continue
            island = [start]
            visited[start] = True
            for pi in island:
                for nb in adj[pi]:
                    if not visited[nb]:
                        visited[nb] = True
                        island.append(nb)

            near_count = 0
            near_area = inward_area = 0.0
            inward_faces = []
            for pi in island:
                poly = me.polygons[pi]
                c_w = mw @ poly.center
                _, bi, d = kd.find(c_w)
                if d >= 0.16:
                    continue
                n_w = rot_nrm @ poly.normal
                # The transform's absolute determinant is common to all faces and cancels.
                area = poly.area * n_w.length
                if area <= 0.0:
                    continue
                n_w = n_w.normalized()
                bp = body_pos_w[bi]
                ox, oy, oz = c_w.x - bp[0], c_w.y - bp[1], c_w.z - bp[2]
                olen = (ox * ox + oy * oy + oz * oz) ** 0.5
                if olen > 0.004:
                    dot = (n_w.x * ox + n_w.y * oy + n_w.z * oz) / olen
                else:
                    bn = body_nrm_w[bi]
                    dot = n_w.x * bn[0] + n_w.y * bn[1] + n_w.z * bn[2]
                near_count += 1
                near_area += area
                if dot < -0.10:
                    inward_area += area
                    inward_faces.append((pi, c_w, -n_w, area))

            threshold = 0.75 * near_area
            if near_count < 3 or inward_area <= threshold:
                continue

            # A lining can face the body legitimately. Cast toward the outside (opposite
            # the authored inward normal), and don't count faces covered by another layer.
            if surface is None:
                surface = BVHTree.FromPolygons(v_world.tolist(), [tuple(p.vertices) for p in me.polygons])
            for pi, center, outward, area in inward_faces:
                _, _, hit, _ = surface.ray_cast(center + outward * 1e-5, outward)
                if hit is not None and hit != pi:
                    inward_area -= area
                    if inward_area <= threshold:
                        break
            if inward_area > threshold:
                to_flip.extend(island)

        for pi in to_flip:
            me.polygons[pi].flip()
        if to_flip:
            me.update()


def sync_bust_garment_weights(
    skin_meshes: List[bpy.types.Object],
    meshes: List[bpy.types.Object],
    mesh_roles: Dict[str, str],
    arm_obj: bpy.types.Object,
) -> None:
    """Align breast-region skin weights on fitted torso tops (Shirt/Blouse/Top) with Body's
    DEF-breast.L/R weights so moving shoulders/arms or running breast physics never tears
    the shirt off the breasts."""
    from mathutils.bvhtree import BVHTree

    deform = {b.name for b in arm_obj.data.bones if b.use_deform}
    breast_bones = {b for b in deform if "breast" in b.lower()}
    if not breast_bones:
        return
    tops = [
        m for m in meshes
        if mesh_roles.get(m.name) == "garment"
        and any(w in m.name.lower() for w in ("shirt", "blouse", "top", "sweater", "vest", "bikini", "bra", "bodysuit", "corset"))
        and any(mod.type == "ARMATURE" for mod in m.modifiers)
    ]
    if not tops:
        return

    points, weights, triangles = [], [], []
    for obj in skin_meshes:
        if "nail" in obj.name.lower():
            continue
        mesh = obj.data
        mesh.calc_loop_triangles()
        off = len(points)
        mw = obj.matrix_world
        for v in mesh.vertices:
            points.append(mw @ v.co)
            weights.append({
                obj.vertex_groups[g.group].name: g.weight
                for g in v.groups
                if g.weight > 1e-5 and obj.vertex_groups[g.group].name in deform
            })
        triangles.extend(tuple(off + i for i in tri.vertices) for tri in mesh.loop_triangles)
    if not triangles:
        return
    from mathutils.geometry import area_tri
    surface = BVHTree.FromPolygons(points, triangles, all_triangles=True)

    for obj in tops:
        groups = obj.vertex_groups
        mw = obj.matrix_world
        for v in obj.data.vertices:
            hit, _, face, dist = surface.find_nearest(mw @ v.co, 0.035)
            if face is None:
                continue
            indices = triangles[face]
            a, b, c = (points[i] for i in indices)
            areas = (area_tri(hit, b, c), area_tri(a, hit, c), area_tri(a, b, hit))
            body_w: Dict[str, float] = {}
            for i, ar in zip(indices, areas):
                for bn, bw in weights[i].items():
                    body_w[bn] = body_w.get(bn, 0.0) + ar * bw
            tot = sum(body_w.values())
            if tot <= 1e-12:
                continue
            body_w = {bn: bw / tot for bn, bw in body_w.items()}
            breast_share = sum(bw for bn, bw in body_w.items() if bn in breast_bones)
            if breast_share < 0.30:
                continue
            # Never overwrite dynamic garment chain weights (e.g. neckties, vest flaps, tassels)
            cur_pairs = [(g.group, groups[g.group].name, g.weight) for g in v.groups if g.weight > 1e-5 and groups[g.group].name in deform]
            dyn_share = sum(
                bw for _, bn, bw in cur_pairs
                if bn not in breast_bones and any(tok in bn.lower() or tok in bn for tok in _DYN_GARMENT_BONE_TOKENS)
            )
            if dyn_share >= 0.20:
                continue
            # Never overwrite sleeve/upper-arm vertices with breast weights!
            arm_share = sum(
                bw for _, bn, bw in cur_pairs
                if any(tok in bn.lower() for tok in ("upperarm", "upper_arm", "shoulder", "forearm", "lowerarm"))
            )
            if arm_share >= 0.25:
                body_arm_share = sum(
                    bw for bn, bw in body_w.items()
                    if any(tok in bn.lower() for tok in ("upperarm", "upper_arm", "shoulder", "forearm", "lowerarm"))
                )
                if body_arm_share >= 0.50 and dist < 0.025:
                    blend_arm = 0.65 * min(1.0, (0.025 - dist) / 0.012)
                    merged = {bn: bw * blend_arm for bn, bw in body_w.items() if bn not in breast_bones}
                    for _, bn, bw in cur_pairs:
                        if bn not in breast_bones:
                            merged[bn] = merged.get(bn, 0.0) + bw * (1.0 - blend_arm)
                    top4 = sorted(merged.items(), key=lambda kv: -kv[1])[:4]
                    norm = sum(w for _, w in top4)
                    if norm > 1e-12:
                        for gid, _, _ in cur_pairs:
                            groups[gid].remove([v.index])
                        for bn, w in top4:
                            g = groups.get(bn) or groups.new(name=bn)
                            g.add([v.index], w / norm, "REPLACE")
                continue
            # Strongly lock bust-front vertices of Shirt to Body's breast/chest weights
            # (stripping stray arm/shoulder/tie pull off the breasts).
            blend = min(1.0, (breast_share - 0.25) / 0.35) * min(1.0, (0.035 - dist) / 0.015)
            merged = {bn: bw * blend for bn, bw in body_w.items()}
            for _, bn, bw in cur_pairs:
                merged[bn] = merged.get(bn, 0.0) + bw * (1.0 - blend)
            top4 = sorted(merged.items(), key=lambda kv: -kv[1])[:4]
            norm = sum(w for _, w in top4)
            if norm <= 1e-12:
                continue
            for gid, _, _ in cur_pairs:
                groups[gid].remove([v.index])
            for bn, bw in top4:
                if bw > 0.0:
                    (groups.get(bn) or groups.new(name=bn)).add([v.index], bw / norm, "REPLACE")


def sync_layered_garment_weights(
    meshes: List[bpy.types.Object],
    mesh_roles: Dict[str, str],
    outfits: List[dict],
    arm_obj: bpy.types.Object,
) -> None:
    """Blend rigid weights where an outer garment rests on an inner one in the same outfit."""
    from mathutils.bvhtree import BVHTree
    from mathutils.geometry import area_tri

    # Hard pieces mounted on a limb (prosthetic arm, plates, spikes, gloves, footwear) are part
    # of the body here: cloth never drives them, and they never pull a hanging sleeve along.
    limb_mesh_tokens = ("mecha", "prosthetic", "cyber", "glove", "gauntlet", "wrist", "elbow",
                        "plate", "spike", "shoe", "boot", "heel", "foot")

    def is_limb_piece(obj) -> bool:
        return any(tok in obj.name.lower() for tok in limb_mesh_tokens)

    skin = [obj for obj in meshes if mesh_roles.get(obj.name) == "skin" or is_limb_piece(obj)]
    if not skin:
        return
    garments = {
        obj.name: obj for obj in meshes
        if mesh_roles.get(obj.name) == "garment" and not is_limb_piece(obj)
    }
    neighbors: Dict[str, Set[str]] = {}
    for outfit in outfits:
        names = garments.keys() & set(outfit.get("meshes", []))
        if len(names) >= 2:
            for name in names:
                neighbors.setdefault(name, set()).update(names - {name})
    if not neighbors:
        return

    def world_triangles(obj):
        obj.data.calc_loop_triangles()
        triangles = [tuple(tri.vertices) for tri in obj.data.loop_triangles]
        points = [obj.matrix_world @ v.co for v in obj.data.vertices] if triangles else []
        return points, triangles

    geometry = {}
    bounds = {}
    for name in neighbors:
        points, triangles = world_triangles(garments[name])
        if triangles:
            geometry[name] = (points, triangles)
            coords = np.array([tuple(co) for co in points])
            bounds[name] = (coords.min(axis=0) - 0.03, coords.max(axis=0) + 0.03)

    nearby = {}
    for name, candidates in neighbors.items():
        if name not in bounds:
            continue
        lo, hi = bounds[name]
        overlap = [
            other for other in sorted(candidates) if other in bounds
            and np.all(lo <= bounds[other][1]) and np.all(bounds[other][0] <= hi)
        ]
        if overlap:
            nearby[name] = overlap
    if not nearby:
        return

    skin_points, skin_triangles = [], []
    for obj in skin:
        points, triangles = world_triangles(obj)
        offset = len(skin_points)
        skin_points.extend(points)
        skin_triangles.extend(tuple(offset + i for i in tri) for tri in triangles)
    if not skin_triangles:
        return
    body = BVHTree.FromPolygons(skin_points, skin_triangles, all_triangles=True)
    surfaces = {
        name: BVHTree.FromPolygons(*geometry[name], all_triangles=True) for name in nearby
    }

    deform = {b.name for b in arm_obj.data.bones if b.use_deform}
    dynamic = {
        bn for bn in deform
        if any(tok in bn.lower() or tok in bn for tok in _DYN_GARMENT_BONE_TOKENS)
    }
    # Sample the original weights throughout the pass, even when a donor also follows
    # another layer. A shared garment must not be blended repeatedly across outfits.
    weights = {}
    for name in nearby:
        obj = garments[name]
        bone_groups = {vg.index: vg.name for vg in obj.vertex_groups if vg.name in deform}
        weights[name] = [
            {bone_groups[g.group]: g.weight for g in v.groups if g.group in bone_groups and g.weight > 0.0}
            for v in obj.data.vertices
        ]

    near, far = 0.008, 0.022
    limb_bone_tokens = ("upperarm", "lowerarm", "upperleg", "lowerleg", "upper_arm", "forearm", "thigh", "shin")
    for name, candidates in nearby.items():
        obj = garments[name]
        groups = obj.vertex_groups
        mask_vgs = {
            mod.vertex_group for mod in obj.modifiers
            if mod.type == "MASK" and getattr(mod, "vertex_group", "")
        }
        fixed_bones = dynamic | mask_vgs
        donors: Set[str] = set()
        changed = 0
        for i, co in enumerate(geometry[name][0]):
            own = weights[name][i]
            fixed = [w for bn, w in own.items() if bn in fixed_bones]
            slots = 4 - len(fixed)
            rigid_share = 1.0 - sum(fixed)
            if slots <= 0 or rigid_share <= 0.0:
                continue

            best_dist, best_blend = far, 0.0
            body_dist = None
            donor = None
            inner = {}
            for other in candidates:
                hit, _, face, dist = surfaces[other].find_nearest(co, best_dist)
                if face is None or dist >= best_dist:
                    continue
                blend = max(0.0, min(1.0, (far - dist) / (far - near)))
                if blend < 0.05:
                    continue
                if body_dist is None:
                    body_dist = body.find_nearest(co)[3]
                hit_body_dist = body.find_nearest(hit)[3]
                if body_dist is None or hit_body_dist is None or hit_body_dist >= body_dist:
                    continue

                points, triangles = geometry[other]
                indices = triangles[face]
                a, b, c = (points[j] for j in indices)
                # Areas opposite each triangle vertex are proportional to its barycentric weight.
                areas = (area_tri(hit, b, c), area_tri(a, hit, c), area_tri(a, b, hit))
                sampled: Dict[str, float] = {}
                for j, area in zip(indices, areas):
                    if area <= 0.0:
                        continue
                    for bn, w in weights[other][j].items():
                        if bn not in fixed_bones:
                            sampled[bn] = sampled.get(bn, 0.0) + area * w
                # Only a layer that moves with a limb is worth following: on the torso both
                # layers already share the trunk, and bust or belt weights must stay authored.
                limb_share = sum(w for bn, w in sampled.items() if any(tok in bn.lower() for tok in limb_bone_tokens))
                if sampled and limb_share >= 0.25 * sum(sampled.values()):
                    best_dist, best_blend = dist, blend
                    donor, inner = other, sampled

            if donor is None:
                continue
            own_rigid = {bn: w for bn, w in own.items() if bn not in fixed_bones}
            own_total = sum(own_rigid.values())
            inner_total = sum(inner.values())
            blend = best_blend if own_total else 1.0
            merged = {bn: blend * (w / inner_total) for bn, w in inner.items()}
            if own_total and blend < 1.0:
                for bn, w in own_rigid.items():
                    merged[bn] = merged.get(bn, 0.0) + (1.0 - blend) * (w / own_total)
            keep = sorted(merged.items(), key=lambda kv: -kv[1])[:slots]
            total = sum(w for _, w in keep)
            # Renormalize only the retained rigid weights, leaving fixed weights exactly as-is.
            new = {bn: rigid_share * (w / total) for bn, w in keep}
            if own_rigid.keys() == new.keys() and all(abs(own_rigid[bn] - w) <= 1e-7 for bn, w in new.items()):
                continue
            for bn in own_rigid.keys() - new.keys():
                groups[bn].remove([i])
            for bn, w in new.items():
                (groups.get(bn) or groups.new(name=bn)).add([i], w, "REPLACE")
            donors.add(donor)
            changed += 1
        if changed:
            print(f"[layered-weights] {name} follows {', '.join(sorted(donors))}: {changed} vertices")


def clean_shape_keys_and_map_expressions(
    meshes: List[bpy.types.Object],
    mesh_roles: Dict[str, str],
    arm_obj: Optional[bpy.types.Object] = None,
) -> Tuple[Dict[str, Dict[str, List[str]]], List[dict]]:
    """Transfer MustardUI body sliders to garments, preserve live interactive body/breast sliders,
    bake static active body sliders into Basis, map facial expressions, and return
    (expressions_by_mesh, body_sliders_meta)."""
    expressions_by_mesh: Dict[str, Dict[str, List[str]]] = {}
    mustard_sliders = _extract_mustard_body_sliders(arm_obj)
    body_sliders_meta = _transfer_body_sliders_to_garments(meshes, mesh_roles, mustard_sliders)
    live_slider_names = {s["name"] for s in body_sliders_meta}

    for m in meshes:
        sk = m.data.shape_keys
        if sk is None or len(sk.key_blocks) <= 1:
            continue
        role = mesh_roles.get(m.name, "plain")
        blocks = sk.key_blocks
        basis = blocks[0]
        n_verts = len(basis.data)

        # 1. Bake any non-zero STATIC body sliders into Basis (keep LIVE sliders intact!)
        baked_coords = None
        to_remove: List[str] = []
        sliders = {
            kb.name
            for kb in blocks[1:]
            if sk.use_relative
            and kb.name not in live_slider_names
            and (_is_body_slider(kb.name) or kb.name in mustard_sliders)
        }
        if sliders:
            baked_coords = _bake_body_sliders(m, blocks, sliders)

        # 2. Decide which shape keys to drop (never drop live body sliders!)
        for kb in blocks[1:]:
            if kb.name in live_slider_names:
                continue
            if kb.name in sliders:
                to_remove.append(kb.name)
                continue
            # Garments, skirts, stockings, hair don't need facial morphs with zero deltas
            if role in ("skirt", "stockings", "garment", "hair"):
                max_d2 = 0.0
                for i in range(0, n_verts, max(1, n_verts // 256)):
                    d2 = (kb.data[i].co - basis.data[i].co).length_squared
                    if d2 > max_d2:
                        max_d2 = d2
                if max_d2 < 1e-8:
                    to_remove.append(kb.name)

        # Remove selected shape keys via direct RNA API (fast, no per-key operator overhead)
        if len(to_remove) >= len(blocks) - 1:
            m.shape_key_clear()
            if baked_coords is not None:
                m.data.vertices.foreach_set("co", baked_coords.ravel())
                m.data.update()
            continue

        for name in to_remove:
            kb = sk.key_blocks.get(name)
            if kb is not None and kb != sk.key_blocks[0]:
                m.shape_key_remove(kb)

        # If only Basis remains, clear shape keys while preserving baked mesh vertices
        if m.data.shape_keys and len(m.data.shape_keys.key_blocks) <= 1:
            m.shape_key_clear()
            if baked_coords is not None:
                m.data.vertices.foreach_set("co", baked_coords.ravel())
                m.data.update()
            continue

        # Reset all surviving shape key values to 0.0 so saved .blend expressions are never baked into rest pose
        if m.data.shape_keys:
            for kb in m.data.shape_keys.key_blocks[1:]:
                kb.value = 0.0

        # 3. Map remaining facial morphs BEFORE any count pruning so mapped expressions are never deleted
        mlow = m.name.lower()
        is_nail_or_garment = role in ("skirt", "stockings", "garment", "hair") or "nail" in mlow
        protected_keys: Set[str] = set(live_slider_names)
        if m.data.shape_keys and not is_nail_or_garment:
            kept_names = [kb.name for kb in m.data.shape_keys.key_blocks[1:]]
            expr_map: Dict[str, List[str]] = {}
            bilateral_pairs = {
                "happy": ("mouthsmileleft", "mouthsmileright"),
                "angry": ("browdownleft", "browdownright"),
                "sad": ("mouthfrownleft", "mouthfrownright"),
                "surprised": ("eyewideleft", "eyewideright"),
            }
            for expr, patterns in EXPRESSION_PATTERNS.items():
                matched = []
                for pat in patterns:
                    hit = next((kn for kn in kept_names if _matches_expr_pattern(kn.lower().strip(), pat)), None)
                    if hit is not None:
                        matched.append(hit)
                        # If we matched one half of an ARKit bilateral pair, include the mirror half too
                        pair = bilateral_pairs.get(expr)
                        if pair and hit.lower().strip() == pair[0]:
                            other = next((kn for kn in kept_names if kn.lower().strip() == pair[1]), None)
                            if other and other not in matched:
                                matched.append(other)
                        break
                if matched:
                    expr_map[expr] = matched
                    protected_keys.update(matched)
            # Direct ARKit 1:1 mappings
            for kn in kept_names:
                if kn.lower().strip() in ARKIT_NAMES and kn not in expr_map:
                    expr_map[kn] = [kn]
                    protected_keys.add(kn)
            if expr_map:
                expressions_by_mesh[m.name] = expr_map

        # Cap at 256 morph targets (well within engine limit of 512), pruning only unmapped keys first
        if m.data.shape_keys and len(m.data.shape_keys.key_blocks) - 1 > 256:
            removable = [kb for kb in reversed(m.data.shape_keys.key_blocks[1:]) if kb.name not in protected_keys]
            for kb in removable:
                if len(m.data.shape_keys.key_blocks) - 1 <= 256:
                    break
                m.shape_key_remove(kb)
            while m.data.shape_keys and len(m.data.shape_keys.key_blocks) - 1 > 256:
                m.shape_key_remove(m.data.shape_keys.key_blocks[-1])

    return expressions_by_mesh, body_sliders_meta


_DYN_GARMENT_BONE_TOKENS = (
    "振袖", "馬甲", "領帯", "流蘇", "髮", "髪", "耳", "尻尾", "尾巴", "しっぽ",
    "sleeve", "furisode", "ribbon", "tassel", "tie", "coattail", "cape", "cloak",
    "pendulum", "dangle", "physics", "spring", "jiggle",
)

_SKIP_CLEARANCE_MESH_TOKENS = (
    "glove", "mitten", "gauntlet", "shoe", "boot", "heel", "sandal", "slipper", "sock",
    "mecha", "prosthe", "plate", "spike", "weapon", "sword", "katana", "scabbard",
    "hair", "ear", "hat", "glasses", "nail",
)


def _seg_hits_tris(p0: np.ndarray, p1: np.ndarray, tris: np.ndarray) -> bool:
    d = p1 - p0
    e1 = tris[:, 1] - tris[:, 0]
    e2 = tris[:, 2] - tris[:, 0]
    h = np.cross(d[None, :], e2)
    a = np.sum(e1 * h, axis=1)
    ok = np.abs(a) > 1e-9
    if not np.any(ok):
        return False
    f = np.zeros_like(a)
    f[ok] = 1.0 / a[ok]
    s = p0[None, :] - tris[:, 0]
    u = f * np.sum(s * h, axis=1)
    ok &= (u >= 0.0) & (u <= 1.0)
    if not np.any(ok):
        return False
    q = np.cross(s, e1)
    v = f * np.sum(d[None, :] * q, axis=1)
    ok &= (v >= 0.0) & (u + v <= 1.0)
    if not np.any(ok):
        return False
    t = f * np.sum(e2 * q, axis=1)
    return bool(np.any(ok & (t > 1e-6) & (t < 1.0 - 1e-6)))


def _find_intersecting_tris(
    gv: np.ndarray,
    gf: np.ndarray,
    bt: np.ndarray,
    b_min: np.ndarray,
    b_max: np.ndarray,
) -> List[Tuple[int, np.ndarray]]:
    gt = gv[gf]
    g_min = gt.min(axis=1) - 1e-6
    g_max = gt.max(axis=1) + 1e-6
    hits: List[Tuple[int, np.ndarray]] = []
    for gi in range(len(gf)):
        cand = np.where(
            (b_max[:, 0] >= g_min[gi, 0]) & (b_min[:, 0] <= g_max[gi, 0])
            & (b_max[:, 1] >= g_min[gi, 1]) & (b_min[:, 1] <= g_max[gi, 1])
            & (b_max[:, 2] >= g_min[gi, 2]) & (b_min[:, 2] <= g_max[gi, 2])
        )[0]
        if not len(cand):
            continue
        ctris = bt[cand]
        t0, t1, t2 = gt[gi]
        hit = (
            _seg_hits_tris(t0, t1, ctris)
            or _seg_hits_tris(t1, t2, ctris)
            or _seg_hits_tris(t2, t0, ctris)
        )
        if not hit:
            gtri = gt[gi : gi + 1]
            for c in ctris:
                if (
                    _seg_hits_tris(c[0], c[1], gtri)
                    or _seg_hits_tris(c[1], c[2], gtri)
                    or _seg_hits_tris(c[2], c[0], gtri)
                ):
                    hit = True
                    break
        if hit:
            hits.append((gi, cand))
    return hits


def _closest_point_on_tris(
    p: np.ndarray,
    A: np.ndarray,
    B: np.ndarray,
    C: np.ndarray,
) -> np.ndarray:
    ab = B - A
    ac = C - A
    ap = p - A
    d1 = np.sum(ab * ap, axis=1)
    d2 = np.sum(ac * ap, axis=1)
    bp = p - B
    d3 = np.sum(ab * bp, axis=1)
    d4 = np.sum(ac * bp, axis=1)
    cp = p - C
    d5 = np.sum(ab * cp, axis=1)
    d6 = np.sum(ac * cp, axis=1)
    vc = d1 * d4 - d3 * d2
    vb = d5 * d2 - d1 * d6
    va = d3 * d6 - d5 * d4
    denom = 1.0 / np.maximum(va + vb + vc, 1e-15)

    q = np.empty_like(A)
    m1 = (d1 <= 0) & (d2 <= 0)
    q[m1] = A[m1]
    m2 = (~m1) & (d3 >= 0) & (d4 <= d3)
    q[m2] = B[m2]
    m3 = (~m1) & (~m2) & (vc <= 0) & (d1 >= 0) & (d3 <= 0)
    w3 = (d1 / np.maximum(d1 - d3, 1e-15))[:, None]
    q[m3] = A[m3] + w3[m3] * ab[m3]
    m4 = (~m1) & (~m2) & (~m3) & (d6 >= 0) & (d5 <= d6)
    q[m4] = C[m4]
    m5 = (~m1) & (~m2) & (~m3) & (~m4) & (vb <= 0) & (d2 >= 0) & (d6 <= 0)
    w5 = (d2 / np.maximum(d2 - d6, 1e-15))[:, None]
    q[m5] = A[m5] + w5[m5] * ac[m5]
    m6 = (~m1) & (~m2) & (~m3) & (~m4) & (~m5) & (va <= 0) & ((d4 - d3) >= 0) & ((d5 - d6) >= 0)
    w6 = ((d4 - d3) / np.maximum((d4 - d3) + (d5 - d6), 1e-15))[:, None]
    q[m6] = B[m6] + w6[m6] * (C[m6] - B[m6])
    m7 = ~(m1 | m2 | m3 | m4 | m5 | m6)
    v7 = (vb * denom)[:, None]
    w7 = (vc * denom)[:, None]
    q[m7] = A[m7] + ab[m7] * v7[m7] + ac[m7] * w7[m7]
    return q


def _solve_garment_clearance(
    gv: np.ndarray,
    gf: np.ndarray,
    bt: np.ndarray,
    fn: np.ndarray,
    bt_vnrm: np.ndarray,
    locked_verts: np.ndarray,
    margin: float = 0.0020,
    max_depth: float = 0.034,
    max_shift: float = 0.035,
) -> np.ndarray:
    gv0 = gv.copy()
    gv = gv.copy()
    rounded = np.round(gv, 5)
    _, weld_inv = np.unique(rounded, axis=0, return_inverse=True)
    n_welds = int(weld_inv.max()) + 1
    weld_members: List[List[int]] = [[] for _ in range(n_welds)]
    weld_locked = np.zeros(n_welds, dtype=bool)
    for vi, wi in enumerate(weld_inv):
        weld_members[int(wi)].append(vi)
        if locked_verts[vi]:
            weld_locked[int(wi)] = True

    adj: List[Set[int]] = [set() for _ in range(n_welds)]
    for t0, t1, t2 in gf:
        w0, w1, w2 = int(weld_inv[t0]), int(weld_inv[t1]), int(weld_inv[t2])
        if w0 != w1:
            adj[w0].add(w1)
            adj[w1].add(w0)
        if w1 != w2:
            adj[w1].add(w2)
            adj[w2].add(w1)
        if w2 != w0:
            adj[w2].add(w0)
            adj[w0].add(w2)

    b_min = bt.min(axis=1)
    b_max = bt.max(axis=1)
    b_pad_min = b_min - max_depth
    b_pad_max = b_max + max_depth

    weld_disp = np.zeros((n_welds, 3), dtype=np.float64)
    for wi in range(n_welds):
        if weld_locked[wi]:
            continue
        p = gv[weld_members[wi][0]]
        cand = np.where(
            (p[0] >= b_pad_min[:, 0]) & (p[0] <= b_pad_max[:, 0])
            & (p[1] >= b_pad_min[:, 1]) & (p[1] <= b_pad_max[:, 1])
            & (p[2] >= b_pad_min[:, 2]) & (p[2] <= b_pad_max[:, 2])
        )[0]
        if not len(cand):
            continue
        q = _closest_point_on_tris(p, bt[cand, 0], bt[cand, 1], bt[cand, 2])
        diff = p - q
        d2 = np.sum(diff * diff, axis=1)
        best = int(np.argmin(d2))
        dist = float(np.sqrt(d2[best]))
        if dist > max_depth:
            continue
        out_n = fn[cand[best]] + bt_vnrm[cand[best]].mean(axis=0)
        out_n /= max(float(np.linalg.norm(out_n)), 1e-12)
        sgn_val = float(np.dot(diff[best], fn[cand[best]]))
        signed_d = -dist if sgn_val < 0.0 else dist
        if signed_d < margin and signed_d > -max_depth:
            push = min(max_shift, margin - signed_d)
            weld_disp[wi] = out_n * push

    for decay in (0.45, 0.25):
        next_disp = weld_disp.copy()
        for wi in range(n_welds):
            if weld_locked[wi] or not adj[wi]:
                continue
            nbr_vecs = [weld_disp[nb] for nb in adj[wi] if np.dot(weld_disp[nb], weld_disp[nb]) > 1e-10]
            if not nbr_vecs:
                continue
            avg_nbr = np.mean(nbr_vecs, axis=0) * decay
            if np.linalg.norm(avg_nbr) > np.linalg.norm(next_disp[wi]):
                next_disp[wi] = avg_nbr
        weld_disp = next_disp

    for wi, vis in enumerate(weld_members):
        if not weld_locked[wi] and np.dot(weld_disp[wi], weld_disp[wi]) > 0:
            gv[vis] += weld_disp[wi]

    for _ in range(12):
        hits = _find_intersecting_tris(gv, gf, bt, b_min, b_max)
        rigid_hits = [
            (gi, cand)
            for gi, cand in hits
            if not any(weld_locked[int(weld_inv[v])] for v in gf[gi])
        ]
        if not rigid_hits:
            break
        step_push = np.zeros((n_welds, 3), dtype=np.float64)
        for gi, cand in rigid_hits:
            tri_v = gf[gi]
            gtri_pts = gv[tri_v]
            out_n = bt_vnrm[cand].reshape(-1, 3).mean(axis=0)
            nlen = float(np.linalg.norm(out_n))
            if nlen < 1e-9:
                continue
            out_n /= nlen
            b_proj = float(np.max(bt[cand].reshape(-1, 3) @ out_n))
            g_proj = float(np.min(gtri_pts @ out_n))
            needed = min(0.009, max(0.0012, (b_proj - g_proj) * 0.60 + 0.0010))
            vec = out_n * needed
            for vi in tri_v:
                wi = int(weld_inv[vi])
                if not weld_locked[wi] and np.linalg.norm(vec) > np.linalg.norm(step_push[wi]):
                    step_push[wi] = vec
        blended = step_push.copy()
        for wi in range(n_welds):
            if weld_locked[wi]:
                continue
            nbrs = [step_push[nb] for nb in adj[wi] if np.dot(step_push[nb], step_push[nb]) > 1e-12]
            if nbrs:
                cand_v = np.mean(nbrs, axis=0) * 0.35
                if np.linalg.norm(cand_v) > np.linalg.norm(blended[wi]):
                    blended[wi] = cand_v
        for wi, vis in enumerate(weld_members):
            if not weld_locked[wi] and np.dot(blended[wi], blended[wi]) > 0:
                new_pos = gv[vis[0]] + blended[wi]
                tot_vec = new_pos - gv0[vis[0]]
                tlen = float(np.linalg.norm(tot_vec))
                if tlen > max_shift:
                    new_pos = gv0[vis[0]] + tot_vec * (max_shift / tlen)
                gv[vis] = new_pos

    return gv


def _mesh_world_verts_and_tris(
    obj: bpy.types.Object,
    hidden_verts: Optional[Set[int]] = None,
) -> Tuple[np.ndarray, np.ndarray, np.ndarray]:
    mesh = obj.data
    mesh.calc_loop_triangles()
    n_v = len(mesh.vertices)
    co_local = np.empty((n_v, 3), dtype=np.float32)
    if mesh.shape_keys and len(mesh.shape_keys.key_blocks) >= 1:
        kbs = mesh.shape_keys.key_blocks
        kbs[0].data.foreach_get("co", co_local.ravel())
        base = co_local.copy()
        for kb in kbs[1:]:
            if not kb.mute and abs(kb.value) > 1e-6:
                kc = np.empty((n_v, 3), dtype=np.float32)
                kb.data.foreach_get("co", kc.ravel())
                co_local += (kc - base) * float(kb.value)
    else:
        mesh.vertices.foreach_get("co", co_local.ravel())

    nrm_local = np.empty((n_v, 3), dtype=np.float32)
    mesh.vertices.foreach_get("normal", nrm_local.ravel())

    mw = np.asarray(obj.matrix_world, dtype=np.float64)
    rot = mw[:3, :3]
    co_w = co_local.astype(np.float64) @ rot.T + mw[:3, 3]
    nrm_mat = np.linalg.inv(rot).T
    nrm_w = nrm_local.astype(np.float64) @ nrm_mat.T
    nrm_w /= np.maximum(np.linalg.norm(nrm_w, axis=1, keepdims=True), 1e-12)

    n_t = len(mesh.loop_triangles)
    tris = np.empty((n_t, 3), dtype=np.int32)
    mesh.loop_triangles.foreach_get("vertices", tris.ravel())
    if np.linalg.det(rot) < 0.0:
        tris = tris[:, [0, 2, 1]]
    if hidden_verts:
        keep_mask = np.ones(n_v, dtype=bool)
        for hv in hidden_verts:
            if 0 <= hv < n_v:
                keep_mask[hv] = False
        tris = tris[keep_mask[tris[:, 0]] & keep_mask[tris[:, 1]] & keep_mask[tris[:, 2]]]

    return co_w, nrm_w, tris


def settle_shading_normals(meshes: List[bpy.types.Object]) -> Dict[str, int]:
    """Bring every corner normal onto the front side of the triangles it shades.

    A fold is often modelled as faces turned back on themselves and smoothed with normals
    that point the other way. The player tells the outside of a triangle by its winding and
    draws outlines on a shell pushed out along the normals, so such a corner shades as the
    inside of the cloth and its outline shows through the surface. A normal behind its
    triangle is mirrored in that triangle's plane, which keeps its lean along the surface.
    Returns the corners corrected, per mesh."""
    changed: Dict[str, int] = {}
    for obj in meshes:
        mesh = obj.data
        if not mesh.polygons:
            continue
        mesh.calc_loop_triangles()
        count = len(mesh.loop_triangles)
        corners = np.empty((len(mesh.loops), 3), dtype=np.float32)
        mesh.corner_normals.foreach_get("vector", corners.ravel())
        loops = np.empty((count, 3), dtype=np.int32)
        mesh.loop_triangles.foreach_get("loops", loops.ravel())
        faces = np.empty((count, 3), dtype=np.float32)
        mesh.loop_triangles.foreach_get("normal", faces.ravel())
        turned = np.zeros(len(mesh.loops), dtype=bool)
        # A corner of a quad shades two triangles; the second pass settles it against the other.
        for _ in range(2):
            for corner in range(3):
                ids = loops[:, corner]
                facing = np.einsum("ij,ij->i", corners[ids], faces)
                behind = facing < 0.0
                corners[ids[behind]] -= 2.0 * facing[behind, None] * faces[behind]
                turned[ids[behind]] = True
        if not turned.any():
            continue
        lengths = np.linalg.norm(corners, axis=1, keepdims=True)
        corners /= np.where(lengths > 1e-8, lengths, 1.0)
        mesh.normals_split_custom_set([tuple(n) for n in corners])
        mesh.update()
        changed[obj.name] = int(turned.sum())
    return changed


def repair_garment_rest_clearance(
    meshes: List[bpy.types.Object],
    mesh_roles: Dict[str, str],
    outfits: Optional[List[dict]] = None,
) -> None:
    """Eliminate rest-pose skin poke-through on rigid LBS torso/limb garments (e.g. when body
    fitness/chest sliders were baked on `Body` while garments lacked matching shape keys),
    locking dynamic bone-chain tails and skirt-to-belt seams."""
    skin_objs = [
        m for m in meshes
        if mesh_roles.get(m.name) == "skin" and "nail" not in m.name.lower()
    ]
    if not skin_objs:
        return

    garment_objs = [
        m for m in meshes
        if mesh_roles.get(m.name) in ("garment", "stockings")
        and len(m.vertex_groups) > 0
        and any(mod.type == "ARMATURE" for mod in m.modifiers)
        and not any(tok in m.name.lower() for tok in _SKIP_CLEARANCE_MESH_TOKENS)
    ]
    if not garment_objs:
        return

    # Collect body obstacle triangles (excluding vertices hidden in EVERY outfit, e.g. prosthetic stump mask)
    bv_list, bn_list, bf_list = [], [], []
    v_offset = 0
    for sm in skin_objs:
        always_hidden: Set[int] = set()
        if outfits:
            per_outfit_hidden: List[Set[int]] = []
            vg_map = {vg.name: vg.index for vg in sm.vertex_groups}
            for outf in outfits:
                if sm.name not in outf.get("meshes", []):
                    continue
                masks = (outf.get("active_masks") or {}).get(sm.name) or []
                hset: Set[int] = set()
                for mk in masks:
                    vgi = vg_map.get(mk.vertex_group)
                    if vgi is None:
                        continue
                    for v in sm.data.vertices:
                        w = next((g.weight for g in v.groups if g.group == vgi), 0.0)
                        in_grp = w > mk.threshold
                        if in_grp if mk.invert else (not in_grp):
                            hset.add(v.index)
                per_outfit_hidden.append(hset)
            if per_outfit_hidden:
                always_hidden = set.intersection(*per_outfit_hidden)

        sv, sn, sf = _mesh_world_verts_and_tris(sm, always_hidden or None)
        if len(sf) == 0:
            continue
        bv_list.append(sv)
        bn_list.append(sn)
        bf_list.append(sf + v_offset)
        v_offset += len(sv)

    if not bf_list:
        return

    bv = np.concatenate(bv_list, axis=0)
    bn = np.concatenate(bn_list, axis=0)
    bf = np.concatenate(bf_list, axis=0)
    bt = bv[bf]
    fn = np.cross(bt[:, 1] - bt[:, 0], bt[:, 2] - bt[:, 0])
    fn /= np.maximum(np.linalg.norm(fn, axis=1, keepdims=True), 1e-12)
    vn_avg = bn[bf].mean(axis=1)
    fn[np.sum(fn * vn_avg, axis=1) < 0.0] *= -1.0

    # Smooth vertex normals across UV/material seams on `Body`
    _, skin_weld_inv = np.unique(np.round(bv, 5), axis=0, return_inverse=True)
    weld_nrm = np.zeros((int(skin_weld_inv.max()) + 1, 3), dtype=np.float64)
    for k in range(3):
        np.add.at(weld_nrm, skin_weld_inv[bf[:, k]], fn)
    weld_nrm /= np.maximum(np.linalg.norm(weld_nrm, axis=1, keepdims=True), 1e-12)
    bt_vnrm = weld_nrm[skin_weld_inv][bf]

    # Collect skirt seam positions so belt/corset meshes stay 100% welded to skirt hems/waists
    seam_pts: Set[Tuple[float, float, float]] = set()
    for skm in meshes:
        if mesh_roles.get(skm.name) != "skirt":
            continue
        sk_v, _, _ = _mesh_world_verts_and_tris(skm)
        for row in np.round(sk_v, 5):
            seam_pts.add((float(row[0]), float(row[1]), float(row[2])))

    for gm in garment_objs:
        gv, _, gf = _mesh_world_verts_and_tris(gm)
        if len(gf) == 0:
            continue
        vg_names = [vg.name for vg in gm.vertex_groups]
        dyn_vg_ids = {
            idx
            for idx, name in enumerate(vg_names)
            if any(tok in name.lower() or tok in name for tok in _DYN_GARMENT_BONE_TOKENS)
        }
        locked = np.zeros(len(gv), dtype=bool)
        gv_round = np.round(gv, 5)
        for vi, v in enumerate(gm.data.vertices):
            if seam_pts and (float(gv_round[vi, 0]), float(gv_round[vi, 1]), float(gv_round[vi, 2])) in seam_pts:
                locked[vi] = True
                continue
            if dyn_vg_ids:
                dw = sum(g.weight for g in v.groups if g.group in dyn_vg_ids and g.weight > 1e-3)
                if dw > 0.05:
                    locked[vi] = True

        gv_new = _solve_garment_clearance(gv, gf, bt, fn, bt_vnrm, locked)
        delta_w = gv_new - gv
        if float(np.max(np.abs(delta_w))) < 1e-7:
            continue

        mw = np.asarray(gm.matrix_world, dtype=np.float64)
        rot_inv = np.linalg.inv(mw[:3, :3])
        delta_local = (delta_w @ rot_inv.T).astype(np.float32)

        cur_local = np.empty((len(gv), 3), dtype=np.float32)
        gm.data.vertices.foreach_get("co", cur_local.ravel())
        gm.data.vertices.foreach_set("co", (cur_local + delta_local).ravel())
        if gm.data.shape_keys:
            for kb in gm.data.shape_keys.key_blocks:
                kc = np.empty((len(gv), 3), dtype=np.float32)
                kb.data.foreach_get("co", kc.ravel())
                kb.data.foreach_set("co", (kc + delta_local).ravel())
        gm.data.update()
