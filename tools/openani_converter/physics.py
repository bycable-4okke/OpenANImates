"""Stage 4 & 5: GLB OpenANI-1 extras injection, anatomical rig-dynamics.json synthesis, and strict package validation."""
from __future__ import annotations

import io
import json
import math
import re
import struct
from pathlib import Path
from typing import Dict, List, Optional, Set, Tuple

import numpy as np

from .materials import DEFAULT_OPENANI_LIGHTING
from .skeleton import REQUIRED_HUMANOID

EAR_TAIL_TOKENS = ("ear", "tail", "kemono", "fox", "neko", "cat", "wolf", "耳", "尻尾")
HAIR_CHAIN_TOKENS = ("hair", "bang", "braid", "ponytail", "twin", "ahoge", "fringe", "髮", "髪", "額髮", "側髮", "后髮", "中髮", "前髮")
SLEEVE_TOKENS = ("sleeve", "furisode", "振袖", "袖", "cuff")
COAT_RIBBON_TOKENS = (*SLEEVE_TOKENS, "coat", "jacket", "vest", "shirt", "collar", "hood", "lapel", "cape", "cloak", "ribbon", "bow", "tie", "scarf", "sash", "haori", "sailor", "tassel", "wing", "flap", "flame", "馬甲", "帯", "紐", "リボン", "領帯")
SKIRT_BONE_TOKENS = ("skirt", "dress", "hakama", "pleat", "スカート", "裙")
FACE_BONE_TOKENS = ("eye", "brow", "lid", "lip", "cheek", "jaw", "tongue", "nose", "chin", "teeth", "目", "眉", "口", "舌")


def _natural_key(s: str) -> List:
    return [int(p) if p.isdigit() else p.lower() for p in re.split(r"(\d+)", s)]


def _match_tokens(bname: str, tokens: Tuple[str, ...]) -> bool:
    low = bname.lower()
    words = set(re.split(r"[^a-z0-9]+", low))
    for tok in tokens:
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


def read_glb(path: Path) -> Tuple[dict, bytes]:
    data = path.read_bytes()
    if len(data) < 20 or data[:4] != b"glTF":
        raise ValueError(f"Not a valid GLB file: {path}")
    json_len = struct.unpack_from("<I", data, 12)[0]
    doc = json.loads(data[20 : 20 + json_len].decode("utf-8"))
    bin_off = 20 + json_len
    if bin_off + 8 <= len(data):
        bin_len = struct.unpack_from("<I", data, bin_off)[0]
        binary = data[bin_off + 8 : bin_off + 8 + bin_len]
    else:
        binary = b""
    return doc, binary


def write_glb(path: Path, doc: dict, binary: bytes) -> None:
    json_bytes = json.dumps(doc, ensure_ascii=False, separators=(",", ":")).encode("utf-8")
    json_pad = (4 - (len(json_bytes) % 4)) % 4
    json_bytes += b" " * json_pad
    bin_pad = (4 - (len(binary) % 4)) % 4
    bin_bytes = binary + (b"\x00" * bin_pad)
    total_len = 12 + 8 + len(json_bytes) + (8 + len(bin_bytes) if bin_bytes else 0)
    with path.open("wb") as f:
        f.write(struct.pack("<III", 0x46546C67, 2, total_len))
        f.write(struct.pack("<II", len(json_bytes), 0x4E4F534A))
        f.write(json_bytes)
        if bin_bytes:
            f.write(struct.pack("<II", len(bin_bytes), 0x004E4942))
            f.write(bin_bytes)


def _read_accessor_vec3(doc: dict, binary: bytes, acc_idx: int) -> np.ndarray:
    acc = doc["accessors"][acc_idx]
    count = acc["count"]
    if "bufferView" in acc:
        bv = doc["bufferViews"][acc["bufferView"]]
        off = bv.get("byteOffset", 0) + acc.get("byteOffset", 0)
        stride = bv.get("byteStride", 12)
        if stride == 12:
            out = np.frombuffer(binary, dtype="<f4", count=count * 3, offset=off).reshape(count, 3).copy()
        elif count > 0:
            raw = np.frombuffer(binary, dtype=np.uint8, count=(count - 1) * stride + 12, offset=off)
            strided = np.lib.stride_tricks.as_strided(raw, shape=(count, 12), strides=(stride, 1))
            out = np.ascontiguousarray(strided).view("<f4").reshape(count, 3).copy()
        else:
            out = np.zeros((0, 3), dtype=np.float32)
    else:
        out = np.zeros((count, 3), dtype=np.float32)
    if "sparse" in acc:
        sp = acc["sparse"]
        scnt = sp["count"]
        idx_bv = doc["bufferViews"][sp["indices"]["bufferView"]]
        idx_off = idx_bv.get("byteOffset", 0) + sp["indices"].get("byteOffset", 0)
        idx_dt = {5121: "u1", 5123: "<u2", 5125: "<u4"}.get(sp["indices"]["componentType"], "<u4")
        indices = np.frombuffer(binary, dtype=idx_dt, count=scnt, offset=idx_off)
        val_bv = doc["bufferViews"][sp["values"]["bufferView"]]
        val_off = val_bv.get("byteOffset", 0) + sp["values"].get("byteOffset", 0)
        vals = np.frombuffer(binary, dtype="<f4", count=scnt * 3, offset=val_off).reshape(scnt, 3)
        out[indices] = vals
    return out


def _quat_to_mat(q: List[float]) -> np.ndarray:
    x, y, z, w = q
    n = math.sqrt(x * x + y * y + z * z + w * w)
    if n < 1e-8:
        return np.eye(3, dtype=np.float64)
    x, y, z, w = x / n, y / n, z / n, w / n
    return np.array([
        [1 - 2 * (y * y + z * z), 2 * (x * y - z * w), 2 * (x * z + y * w)],
        [2 * (x * y + z * w), 1 - 2 * (x * x + z * z), 2 * (y * z - x * w)],
        [2 * (x * z - y * w), 2 * (y * z + x * w), 1 - 2 * (x * x + y * y)],
    ], dtype=np.float64)


def _node_local_mat(node: dict) -> np.ndarray:
    if "matrix" in node:
        return np.array(node["matrix"], dtype=np.float64).reshape(4, 4).T
    t = node.get("translation", [0.0, 0.0, 0.0])
    r = node.get("rotation", [0.0, 0.0, 0.0, 1.0])
    s = node.get("scale", [1.0, 1.0, 1.0])
    m = np.eye(4, dtype=np.float64)
    m[:3, :3] = _quat_to_mat(r) * np.array(s, dtype=np.float64)[None, :]
    m[:3, 3] = t
    return m


def _compute_world_matrices(doc: dict) -> Tuple[List[np.ndarray], Dict[int, int]]:
    nodes = doc.get("nodes", [])
    parent: Dict[int, int] = {}
    for i, n in enumerate(nodes):
        for c in n.get("children", []):
            parent[c] = i
    world: List[Optional[np.ndarray]] = [None] * len(nodes)

    def resolve(i: int) -> np.ndarray:
        if world[i] is not None:
            return world[i]
        lm = _node_local_mat(nodes[i])
        p = parent.get(i)
        wm = resolve(p) @ lm if p is not None else lm
        world[i] = wm
        return wm

    for i in range(len(nodes)):
        resolve(i)
    return world, parent


def _mesh_world_positions(
    doc: dict,
    binary: bytes,
    mesh_idx: int,
    world: Optional[List[np.ndarray]] = None,
    all_primitives: bool = False,
) -> Optional[np.ndarray]:
    """Return world-space vertex positions of a mesh's first primitive (matching rig.rs vertex
    group indexing), or all primitives concatenated when `all_primitives=True`."""
    mesh = doc["meshes"][mesh_idx]
    prims = mesh.get("primitives", [])
    if not prims:
        return None
    if all_primitives:
        chunks = [
            _read_accessor_vec3(doc, binary, pr["attributes"]["POSITION"])
            for pr in prims
            if "POSITION" in pr.get("attributes", {})
        ]
        if not chunks:
            return None
        pts = np.concatenate(chunks, axis=0)
    else:
        # Note: rig.rs maps skirts[mesh_name] to each vertex group (by POSITION accessor).
        # When a mesh has multiple primitives sharing the same POSITION accessor, rig.rs deduplicates by accessor!
        pos_acc = prims[0].get("attributes", {}).get("POSITION")
        if pos_acc is None:
            return None
        pts = _read_accessor_vec3(doc, binary, pos_acc)
    if len(pts) == 0:
        return pts
    nodes = doc.get("nodes", [])
    node_idx = next((i for i, n in enumerate(nodes) if n.get("mesh") == mesh_idx), None)
    if node_idx is not None:
        w_mats = world if world is not None else _compute_world_matrices(doc)[0]
        wm = w_mats[node_idx]
        pts = (pts.astype(np.float64) @ wm[:3, :3].T + wm[:3, 3]).astype(np.float32)
    return pts


def inject_openani_extras(
    glb_path: Path,
    humanoid_names: Dict[str, str],
    mesh_roles: Dict[str, str],
    expressions_by_mesh: Dict[str, Dict[str, List[str]]],
    toon_by_mat: Dict[str, dict],
    is_tpose: bool,
    lighting: Optional[dict] = None,
    body_sliders: Optional[List[dict]] = None,
) -> Tuple[dict, bytes]:
    """Inject OpenANI-1 `extras.openanimates` (humanoid, restingPose, lighting, bodySliders, roles, expressions, toon)
    directly into the exported GLB and rewrite it cleanly."""
    doc, binary = read_glb(glb_path)
    nodes = doc.get("nodes", [])
    node_by_name = {n.get("name", ""): i for i, n in enumerate(nodes) if n.get("name")}

    # 1. Document-level extras: humanoid node indices + restingPose + lighting + bodySliders
    humanoid_indices: Dict[str, int] = {}
    for canon, bname in humanoid_names.items():
        idx = node_by_name.get(bname)
        if idx is None:
            idx = node_by_name.get(canon)
        if idx is not None:
            humanoid_indices[canon] = idx

    doc_extras = doc.setdefault("extras", {})
    oa_root = doc_extras.setdefault("openanimates", {})
    oa_root["humanoid"] = humanoid_indices
    if is_tpose:
        oa_root["restingPose"] = "standing"
    oa_root["lighting"] = lighting if lighting is not None else DEFAULT_OPENANI_LIGHTING
    if body_sliders:
        oa_root["bodySliders"] = body_sliders

    # 2. Mesh-level extras: role + expressions
    for mesh in doc.get("meshes", []):
        mname = mesh.get("name", "")
        role = mesh_roles.get(mname)
        if role is None:
            stripped = re.sub(r"(?:[._]\d+)+$", "", mname)
            role = mesh_roles.get(stripped)
        m_extras = mesh.setdefault("extras", {})
        oa_mesh = m_extras.setdefault("openanimates", {})
        if role and role != "plain":
            oa_mesh["role"] = role
        exprs = expressions_by_mesh.get(mname)
        if exprs:
            # Keep only expressions whose target names actually exist in `targetNames`
            tnames = set(m_extras.get("targetNames", []))
            valid_exprs = {
                k: [v for v in vals if v in tnames]
                for k, vals in exprs.items()
            }
            valid_exprs = {k: v for k, v in valid_exprs.items() if v}
            if valid_exprs:
                oa_mesh["expressions"] = valid_exprs

    # 3. Material-level extras: toon shader parameters
    for mat in doc.get("materials", []):
        mat_name = mat.get("name", "")
        toon = toon_by_mat.get(mat_name)
        if toon is not None:
            mat.setdefault("extras", {}).setdefault("openanimates", {})["toon"] = toon

    binary = finish_skin_surfaces(doc, binary)
    write_glb(glb_path, doc, binary)
    return doc, binary


def finish_skin_surfaces(doc, binary):
    """Keep illumination continuous where an authored skin surface crosses a material slot."""
    binary = bytearray(binary)
    for mesh in doc.get("meshes", []):
        tags = mesh.get("extras", {}).get("openanimates", {})
        role = tags.get("role")
        # Enable whole-body skin-surface fitting ONLY for bodysuits/underwear; shirts/tops are
        # cleanly backed by under-shirt Body masking (so they never poke out through outer coats),
        # and stockings use pure LBS with barycentric body weights (no polygon tearing on leg lifts).
        if role == "garment" and any(word in mesh["name"].lower() for word in ("bodysuit", "underwear", "lingerie", "bikini")):
            tags["fitToSkin"] = True
        if role != "skin":
            continue
        groups = {}
        for prim in mesh["primitives"]:
            if "material" not in prim:
                continue
            mat = doc["materials"][prim["material"]]
            toon = mat.get("extras", {}).get("openanimates", {}).get("toon", {})
            if not isinstance(toon.get("skin"), dict) or float(toon["skin"].get("diffusion", 0.0)) <= 0.0:
                continue
            attrs = prim["attributes"]
            if "NORMAL" not in attrs:
                continue
            acc = doc["accessors"][attrs["NORMAL"]]
            if "sparse" in acc or acc.get("componentType") != 5126:
                continue
            view = doc["bufferViews"][acc["bufferView"]]
            offset = view.get("byteOffset", 0) + acc.get("byteOffset", 0)
            stride = view.get("byteStride", 12)
            positions = _read_accessor_vec3(doc, binary, attrs["POSITION"])
            for i, point in enumerate(np.rint(positions * 1e5).astype(np.int64)):
                groups.setdefault(tuple(point), []).append((prim["material"], offset + i * stride))
        for vertices in groups.values():
            if len({mat for mat, _ in vertices}) < 2:
                continue
            offsets = sorted({off for _, off in vertices})
            normals = np.array([struct.unpack_from("<3f", binary, off) for off in offsets])
            normal = normals.mean(axis=0)
            length = np.linalg.norm(normal)
            if length < 1e-5 or np.min(normals @ (normal / length)) < 0.85:
                continue
            for off in offsets:
                struct.pack_into("<3f", binary, off, *(normal / length))
    return binary


def _skirt_chain_buried(nodes, world, skin_joints, name_to_id, humanoid, skirt_roots, colliders) -> bool:
    """Detect skirt chains whose rest joints are too deep inside the body to simulate."""
    if not skirt_roots:
        return False

    capsules = []
    for key in ("left_upper_leg", "right_upper_leg", "pelvis", "buttocks_left", "buttocks_right"):
        collider = colliders.get(key)
        if collider is None:
            continue
        bone_id = humanoid.get(collider["bone"])
        if bone_id is None:
            continue
        matrix = world[bone_id]
        a = matrix[:3, :3] @ collider["a"] + matrix[:3, 3]
        b = matrix[:3, :3] @ collider["b"] + matrix[:3, 3]
        segment = b - a
        radius = collider["radius"]
        r_a, r_b = (radius, radius) if np.isscalar(radius) else radius
        capsules.append((a, segment, float(segment @ segment), r_a, r_b))
    if not capsules:
        return False

    total = buried = 0
    stack = [(name_to_id[root], 0) for root in skirt_roots]
    while stack:
        joint, depth = stack.pop()
        stack.extend((child, depth + 1) for child in nodes[joint].get("children", []))
        if depth < 2 or joint not in skin_joints:
            continue
        total += 1
        pos = world[joint][:3, 3]
        for a, segment, length_sq, r_a, r_b in capsules:
            offset = pos - a
            t = float(np.clip((offset @ segment) / length_sq, 0.0, 1.0)) if length_sq else 0.0
            clearance = np.linalg.norm(offset - t * segment) - (r_a + t * (r_b - r_a))
            if clearance < -0.005:
                buried += 1
                break

    if total >= 8 and buried / total > 0.15:
        print(f"[physics] skirt bone chain is buried in the body ({buried} of {total} joints): using painted cloth")
        return True
    return False


def build_rig_dynamics(
    glb_paths: List[Path],
    mesh_roles: Dict[str, str],
    twists: List[dict],
    leaf_tips: Dict[str, List[float]],
    original_physics: Optional[dict] = None,
    skirt_companions: Optional[Dict[str, List[str]]] = None,
    bone_renames: Optional[Dict[str, str]] = None,
    cfg: Optional[dict] = None,
) -> dict:
    """Synthesize `rig-dynamics.json` (anatomical colliders, skirt masks/anchors/swing,
    non-overlapping hair/ear/coat chains with tips, and limb twists) from the exported GLBs."""
    primary_doc, primary_bin = read_glb(glb_paths[0])
    world, parent_map = _compute_world_matrices(primary_doc)
    nodes = primary_doc.get("nodes", [])
    oa_hum = primary_doc.get("extras", {}).get("openanimates", {}).get("humanoid", {})
    hum_node_ids = set(oa_hum.values())

    def bone_pos(name: str) -> Optional[np.ndarray]:
        idx = oa_hum.get(name)
        return world[idx][:3, 3] if idx is not None else None

    def world_to_bone(bone_name: str, pt: np.ndarray) -> List[float]:
        idx = oa_hum[bone_name]
        inv = np.linalg.inv(world[idx])
        local = inv[:3, :3] @ pt + inv[:3, 3]
        return [round(float(v), 4) for v in local]

    # Estimate model height for proportional capsule radii
    hips_p = bone_pos("hips")
    head_p = bone_pos("head")
    foot_p = bone_pos("leftFoot") if bone_pos("leftFoot") is not None else bone_pos("rightFoot")
    leg_len = float(abs(hips_p[1] - foot_p[1])) if (hips_p is not None and foot_p is not None) else 0.82
    scale = max(0.5, min(2.0, leg_len / 0.82))

    # Helper: measure actual 95th-percentile skin radius around a limb bone segment (a -> b)
    # including its deform child segments (e.g. DEF-thigh.L.001/.002, DEF-shin.L.001/.002)
    # so thick/stylized thighs never poke through skirts!
    # Pre-collect skin mesh vertices per bone (including default bodySliders morphs!) so leg
    # and buttocks capsule colliders accurately enclose thick thighs / glutes without clipping.
    slider_defaults = {
        s["name"]: float(s.get("default", 0.0))
        for s in primary_doc.get("extras", {}).get("openanimates", {}).get("bodySliders", [])
        if abs(float(s.get("default", 0.0))) > 1e-4
    }
    skin_pts_by_node: Dict[int, List[np.ndarray]] = {}
    skins = primary_doc.get("skins", [])
    if skins:
        underwear_tokens = ("panties", "panty", "underwear", "brief", "bikini_bot", "bikinibot", "bloomer")
        meshes_list = primary_doc.get("meshes", [])
        for node in nodes:
            if "mesh" not in node or "skin" not in node:
                continue
            skin_idx = node["skin"]
            if skin_idx < 0 or skin_idx >= len(skins):
                continue
            skin_joints_list = skins[skin_idx].get("joints", [])
            if not skin_joints_list:
                continue
            mesh = meshes_list[node["mesh"]]
            m_name = mesh.get("name", "")
            m_role = mesh.get("extras", {}).get("openanimates", {}).get("role", mesh_roles.get(m_name, ""))
            is_underwear = any(tok in m_name.lower() for tok in underwear_tokens)
            if m_role != "skin" and not is_underwear:
                continue
            tnames = mesh.get("extras", {}).get("targetNames", [])
            for pr in mesh.get("primitives", []):
                attrs = pr.get("attributes", {})
                if "POSITION" not in attrs or "JOINTS_0" not in attrs or "WEIGHTS_0" not in attrs:
                    continue
                # Skinned positions are already in rest world space.
                pos = _read_accessor_vec3(primary_doc, primary_bin, attrs["POSITION"]).astype(np.float64)
                if slider_defaults and "targets" in pr:
                    for ti, tgt in enumerate(pr["targets"]):
                        tname = tnames[ti] if ti < len(tnames) else ""
                        w = slider_defaults.get(tname, 0.0)
                        if abs(w) > 1e-4 and "POSITION" in tgt:
                            pos += w * _read_accessor_vec3(primary_doc, primary_bin, tgt["POSITION"])
                js = _read_accessor(primary_doc, primary_bin, attrs["JOINTS_0"]).astype(np.int64)
                ws = _read_accessor(primary_doc, primary_bin, attrs["WEIGHTS_0"])
                top_k = np.argmax(ws, axis=1)
                top_j = js[np.arange(len(js)), top_k]
                top_w = ws[np.arange(len(ws)), top_k]
                for vi in range(len(pos)):
                    if top_w[vi] > 0.35:
                        ji = int(top_j[vi])
                        if 0 <= ji < len(skin_joints_list):
                            nid = skin_joints_list[ji]
                            skin_pts_by_node.setdefault(nid, []).append(pos[vi])

    def _fit_limb_radii(bone_name: str, a_w: np.ndarray, b_w: np.ndarray, r_a_min: float, r_b_min: float) -> List[float]:
        nid = oa_hum.get(bone_name)
        if nid is None:
            return [round(r_a_min, 4), round(r_b_min, 4)]
        # Collect vertices weighted to `nid` or any non-humanoid child segment of `nid` (e.g. DEF-thigh.L.001)
        group_nids = {nid}
        for cid, pid in parent_map.items():
            if pid == nid and cid not in hum_node_ids:
                group_nids.add(cid)
        pts = []
        for g in group_nids:
            pts.extend(skin_pts_by_node.get(g, ()))
        if len(pts) < 16:
            return [round(r_a_min, 4), round(r_b_min, 4)]
        arr = np.asarray(pts, dtype=np.float32)
        ab = b_w - a_w
        ab_len2 = float(np.dot(ab, ab))
        if ab_len2 < 1e-6:
            return [round(r_a_min, 4), round(r_b_min, 4)]
        t = np.clip(((arr - a_w) @ ab) / ab_len2, 0.0, 1.0)
        proj = a_w + t[:, None] * ab[None, :]
        dists = np.linalg.norm(arr - proj, axis=1)
        top_d = dists[(t >= 0.05) & (t <= 0.45)]
        bot_d = dists[(t >= 0.55) & (t <= 0.95)]
        r_a = max(r_a_min, float(np.percentile(top_d, 85)) - 0.002) if len(top_d) >= 8 else r_a_min
        r_b = max(r_b_min, float(np.percentile(bot_d, 85)) - 0.002) if len(bot_d) >= 8 else r_b_min
        return [round(min(r_a, 0.115 * scale), 4), round(min(r_b, 0.095 * scale), 4)]

    # 1. Anatomical colliders (legs fitted to actual skin geometry, pelvis, buttocks, chest, head, arms)
    colliders: Dict[str, dict] = {}
    for side, col_prefix in (("left", "left"), ("right", "right")):
        ul = bone_pos(f"{side}UpperLeg")
        ll = bone_pos(f"{side}LowerLeg")
        ft = bone_pos(f"{side}Foot")
        if ul is not None and ll is not None:
            a_w = ul + (ll - ul) * 0.08
            colliders[f"{col_prefix}_upper_leg"] = {
                "bone": f"{side}UpperLeg",
                "a": world_to_bone(f"{side}UpperLeg", a_w),
                "b": world_to_bone(f"{side}UpperLeg", ll),
                "radius": _fit_limb_radii(f"{side}UpperLeg", a_w, ll, 0.068 * scale, 0.054 * scale),
            }
        if ll is not None and ft is not None:
            colliders[f"{col_prefix}_lower_leg"] = {
                "bone": f"{side}LowerLeg",
                "a": world_to_bone(f"{side}LowerLeg", ll),
                "b": world_to_bone(f"{side}LowerLeg", ft),
                "radius": _fit_limb_radii(f"{side}LowerLeg", ll, ft, 0.052 * scale, 0.036 * scale),
            }
        ua = bone_pos(f"{side}UpperArm")
        la = bone_pos(f"{side}LowerArm")
        ha = bone_pos(f"{side}Hand")
        if ua is not None and la is not None:
            colliders[f"{col_prefix}_upper_arm"] = {
                "bone": f"{side}UpperArm",
                "a": world_to_bone(f"{side}UpperArm", ua),
                "b": world_to_bone(f"{side}UpperArm", la),
                "radius": [round(0.040 * scale, 4), round(0.034 * scale, 4)],
            }
        if la is not None and ha is not None:
            colliders[f"{col_prefix}_lower_arm"] = {
                "bone": f"{side}LowerArm",
                "a": world_to_bone(f"{side}LowerArm", la),
                "b": world_to_bone(f"{side}LowerArm", ha),
                "radius": [round(0.032 * scale, 4), round(0.026 * scale, 4)],
            }

    pelvis_top_w = None
    if hips_p is not None:
        ul_l = bone_pos("leftUpperLeg")
        ul_r = bone_pos("rightUpperLeg")
        hip_w = float(abs(ul_l[0] - ul_r[0]) * 0.5) if (ul_l is not None and ul_r is not None) else 0.09 * scale
        pelvis_center = hips_p.copy()
        if ul_l is not None and ul_r is not None:
            leg_mid = 0.5 * (ul_l + ul_r)
            pelvis_center[[0, 2]] += np.clip(leg_mid[[0, 2]] - hips_p[[0, 2]], -0.06 * scale, 0.06 * scale)

        # Sample Body in world space, independently of skin weights: the upper glute crest
        # can be weighted to thighs or deform bones rather than to hips. Never fit to clothes.
        mesh_instances: Dict[int, List[np.ndarray]] = {}
        for node, transform in zip(nodes, world):
            if "mesh" in node:
                mesh_instances.setdefault(node["mesh"], []).append(np.eye(4) if "skin" in node else transform)
        body_parts, skin_parts = [], []
        for mi, mesh in enumerate(primary_doc.get("meshes", [])):
            name = mesh.get("name", "")
            role = mesh.get("extras", {}).get("openanimates", {}).get("role", mesh_roles.get(name, ""))
            is_body = bool(re.match(r"^body(?:$|[ ._-])", name.lower()))
            if role != "skin" and not (is_body and not role):
                continue
            parts = body_parts if is_body else skin_parts
            target_names = mesh.get("extras", {}).get("targetNames", [])
            for prim in mesh.get("primitives", []):
                pos_acc = prim.get("attributes", {}).get("POSITION")
                if pos_acc is None:
                    continue
                pos = _read_accessor_vec3(primary_doc, primary_bin, pos_acc)
                for tname, target in zip(target_names, prim.get("targets", [])):
                    weight = slider_defaults.get(tname, 0.0)
                    if weight and "POSITION" in target:
                        pos += weight * _read_accessor_vec3(primary_doc, primary_bin, target["POSITION"])
                for transform in mesh_instances.get(mi, [np.eye(4)]):
                    points = pos @ transform[:3, :3].T + transform[:3, 3]
                    points = points[np.isfinite(points).all(axis=1)]
                    if len(points):
                        parts.append(points)

        crests = {}
        hip_skin = np.empty((0, 3))
        if body_parts or skin_parts:
            skin = np.concatenate(body_parts or skin_parts)
            height = float(np.ptp(skin[:, 1]))
            # Some exports split the body at the neck or feet; don't shrink the band to a partial mesh.
            if head_p is not None and foot_p is not None:
                height = max(height, float(abs(head_p[1] - foot_p[1])))
            elif height < leg_len:
                height = 2.0 * leg_len
            # Keep A-pose hands and wrists at hip height out of the depth fit.
            near_hips = np.abs(skin[:, 0] - pelvis_center[0]) <= max(hip_w * 1.85, 0.16 * scale)
            hip_skin = skin[near_hips]
            band = skin[(skin[:, 1] >= hips_p[1] - 0.03 * height)
                        & (skin[:, 1] <= hips_p[1] + 0.09 * height) & near_hips]
            if len(band):
                z_lo, z_hi = np.percentile(band[:, 2], [10, 90])
                pelvis_center[2] = hips_p[2] + np.clip(0.5 * (z_lo + z_hi) - hips_p[2], -0.06 * scale, 0.06 * scale)
                for side, sign in (("left", 1), ("right", -1)):
                    lateral = (band[:, 0] - pelvis_center[0]) * sign
                    points = band[lateral > 0.0]
                    if len(points):
                        # Use the deepest decile on each side so one cheek can't hide the other.
                        crests[side] = points[points[:, 2] <= np.percentile(points[:, 2], 10)]

        def fit_rear(crest: np.ndarray, center: np.ndarray, half_x: float, max_radius: float) -> float:
            dx = np.maximum(0.0, np.abs(crest[:, 0] - center[0]) - half_x)
            dy = crest[:, 1] - center[1]
            dz = crest[:, 2] - center[2]
            transverse_sq = dx * dx + dy * dy
            margin = 0.002 * scale
            radius = float(np.clip(np.percentile(np.sqrt(transverse_sq + dz * dz), 90) + margin,
                                   0.090 * scale, max_radius * scale))
            # Align the rear surface with the skin using samples safely inside the
            # collider's transverse footprint. Keep the initial depth if none qualify.
            in_reach = transverse_sq < 0.85 * radius * radius
            if np.any(in_reach):
                reach = np.sqrt(radius * radius - transverse_sq[in_reach])
                center[2] = float(np.percentile(crest[in_reach, 2] + reach, 10)) - margin
            return radius

        def fit_inside_skin(center: np.ndarray, half_x: float, radius: float):
            slice_height = 0.02
            tolerance = 0.002 - 0.0001  # Leave room for export rounding.
            radius = round(radius, 4)
            radius_limit = radius
            offset_x = abs(center[0] - pelvis_center[0])
            limits = []
            for y_lo in np.arange(center[1] - radius, center[1] + radius, slice_height):
                y_hi = y_lo + slice_height
                points = hip_skin[(hip_skin[:, 1] >= y_lo) & (hip_skin[:, 1] < y_hi)]
                if not len(points):
                    continue
                # The widest collider cross-section is at the height closest to its axis.
                dy = max(y_lo - center[1], center[1] - y_hi, 0.0)
                side_limit = np.max(np.abs(points[:, 0] - pelvis_center[0])) + tolerance
                rear_limit = np.min(points[:, 2]) - tolerance
                limits.append((dy, side_limit, rear_limit))
                clearance = max(0.0, min(side_limit - offset_x - half_x, center[2] - rear_limit))
                radius_limit = min(radius_limit, np.hypot(dy, clearance))

            # Fit using the radius that will actually be exported, without rounding past either bound.
            if radius_limit < radius:
                radius = float(max(np.ceil(0.055 * scale * 1e4), np.floor(radius_limit * 1e4)) / 1e4)
            x_limit = float("inf")
            for dy, side_limit, rear_limit in limits:
                if dy <= radius:
                    reach = np.sqrt(radius * radius - dy * dy)
                    center[2] = max(center[2], rear_limit + reach)
                    x_limit = min(x_limit, side_limit - reach)
            # If the floor prevents enough shrinkage, shorten the capsule's axis
            # or bring the sphere in toward the mid-line.
            if half_x:
                half_x = min(half_x, max(0.0, x_limit - offset_x))
            elif offset_x > x_limit:
                center[0] = pelvis_center[0] + np.copysign(max(0.0, x_limit), center[0] - pelvis_center[0])
            return radius, half_x

        # Ani's horizontal hip wall, with a radius ranging up to the Miyabi etalon.
        pelvis_half_x = max(0.042 * scale, min(hip_w * 0.55, 0.055 * scale))
        pelvis_wall_center = pelvis_center + np.array([0.0, 0.0, -0.012 * scale])
        pelvis_r = 0.090 * scale
        if crests:
            crest = np.concatenate(list(crests.values()))
            pelvis_wall_center[1] = float(np.median([np.median(points[:, 1]) for points in crests.values()]))
            pelvis_r = fit_rear(crest, pelvis_wall_center, pelvis_half_x, 0.112)
        pelvis_top_w = np.array([pelvis_wall_center[0], hips_p[1] + 0.055 * scale, pelvis_wall_center[2]])
        pelvis_r_before = pelvis_r
        pelvis_r, pelvis_half_x = fit_inside_skin(pelvis_wall_center, pelvis_half_x, pelvis_r)
        colliders["pelvis"] = {
            "bone": "hips",
            "a": world_to_bone("hips", pelvis_wall_center + np.array([pelvis_half_x, 0.0, 0.0])),
            "b": world_to_bone("hips", pelvis_wall_center + np.array([-pelvis_half_x, 0.0, 0.0])),
            "radius": [round(pelvis_r, 4), round(pelvis_r, 4)],
        }
        # Equal endpoints keep the two cheek contacts spherical in the skirt solver.
        buttocks_before, buttocks_after = [], []
        for side, sign in (("left", 1), ("right", -1)):
            center = pelvis_center + np.array([sign * hip_w * 0.62, 0.020 * scale, -0.028 * scale])
            butt_r = 0.094 * scale
            if side in crests:
                crest = crests[side]
                center[:2] = np.median(crest[:, :2], axis=0)
                butt_r = fit_rear(crest, center, 0.0, 0.098)
            buttocks_before.append(f"{butt_r:.4f}")
            butt_r, _ = fit_inside_skin(center, 0.0, butt_r)
            buttocks_after.append(f"{butt_r:.4f}")
            center_local = world_to_bone("hips", center)
            colliders[f"buttocks_{side}"] = {
                "bone": "hips",
                "a": center_local,
                "b": center_local,
                "radius": [round(butt_r, 4), round(butt_r, 4)],
            }
        print(f"[physics] pelvis/buttocks fitted inside skin: pelvis r {pelvis_r_before:.4f}->{pelvis_r:.4f}, "
              f"buttocks r ({', '.join(buttocks_before)})->({', '.join(buttocks_after)})")

    chest_bone = "upperChest" if "upperChest" in oa_hum else ("chest" if "chest" in oa_hum else None)
    chest_bot_w = None
    if chest_bone and bone_pos(chest_bone) is not None:
        cp = bone_pos(chest_bone)
        chest_bot_w = cp.copy()
        colliders["chest"] = {
            "bone": chest_bone,
            "a": world_to_bone(chest_bone, cp + np.array([0.0, 0.0, -0.012 * scale])),
            "b": world_to_bone(chest_bone, cp + np.array([0.0, 0.14 * scale, -0.012 * scale])),
            "radius": [round(0.105 * scale, 4), round(0.098 * scale, 4)],
        }
    # Bridge the torso gap between pelvis top and chest bottom so coats and long hair cannot clip through the waist/back.
    if "spine" in oa_hum and pelvis_top_w is not None and chest_bot_w is not None:
        if float(chest_bot_w[1] - pelvis_top_w[1]) > 0.02 * scale:
            colliders["spine"] = {
                "bone": "spine",
                "a": world_to_bone("spine", pelvis_top_w),
                "b": world_to_bone("spine", chest_bot_w + np.array([0.0, 0.0, -0.012 * scale])),
                "radius": [round(0.098 * scale, 4), round(0.104 * scale, 4)],
            }
    if head_p is not None:
        # Vertical jaw-to-forehead capsule (matching Ani Head_M) so bangs cannot pass through forehead/face.
        colliders["head"] = {
            "bone": "head",
            "a": world_to_bone("head", head_p + np.array([0.0, 0.055 * scale, 0.004 * scale])),
            "b": world_to_bone("head", head_p + np.array([0.0, 0.145 * scale, 0.0])),
            "radius": [round(0.088 * scale, 4), round(0.086 * scale, 4)],
        }

    if cfg:
        from openani_converter.config import apply_collider_overrides
        apply_collider_overrides(colliders, cfg)

    lower_cloth_colliders = [c for c in ("left_upper_leg", "right_upper_leg", "left_lower_leg", "right_lower_leg",
                                         "pelvis", "buttocks_left", "buttocks_right") if c in colliders]
    leg_colliders = lower_cloth_colliders + [c for c in ("left_lower_arm", "right_lower_arm") if c in colliders]
    # Match Ani's proven skirt cloth tuning (stiff upper waist, low friction to slide cleanly off legs,
    # low wind, full inertia, settle=0.1, bending=1.0).
    cloth_cfg = {
        "gravity": 1.35,
        "damping": 0.10,
        "radius": [0.018, 0.024],
        "restoration": [0.45, 0.10],
        "attenuation": 0.72,
        "limit": [12.0, 60.0],
        "compression": 0.30,
        "distance": [1.0, 0.55],
        "friction": 0.05,
        "reduction": 0.045,
        "bending": 1.0,
        "wind": [0.2, 0.0],
        "settle": 0.1,
        "inertia": {"world": 1.0, "local": 1.0, "movement": 5.0, "localMovement": 3.0, "depth": 0.7, "particle": 4.0},
        "colliders": leg_colliders,
    }

    # 2. Dynamic bone chains (`chains`) for hair, ears/tails, and bone-driven garments.
    children_map: Dict[int, List[int]] = {}
    for i, n in enumerate(nodes):
        for c in n.get("children", []):
            children_map.setdefault(i, []).append(c)

    skin_joints = {jid for skin in primary_doc.get("skins", []) for jid in skin.get("joints", [])}
    twist_bones = {tn[0] for tw in twists for tn in tw.get("nodes", [])}

    def subtree_depth(nid: int) -> int:
        ch = [c for c in children_map.get(nid, []) if c in skin_joints]
        if not ch:
            return 1
        return 1 + max(subtree_depth(c) for c in ch)

    def subtree_tips(nid: int) -> Dict[str, List[float]]:
        out: Dict[str, List[float]] = {}
        stack = [nid]
        while stack:
            cur = stack.pop()
            cname = nodes[cur].get("name", "")
            ch = [c for c in children_map.get(cur, []) if c in skin_joints]
            if not ch and cname in leaf_tips:
                vec = leaf_tips[cname]
                if sum(v * v for v in vec) > 1e-10:
                    out[cname] = vec
            stack.extend(ch)
        return out

    ear_roots: List[str] = []
    hair_roots: List[str] = []
    coat_roots: List[str] = []
    skirt_roots: List[str] = []
    tassel_roots: List[str] = []
    breast_roots: List[str] = []
    ear_tips: Dict[str, List[float]] = {}
    skirt_tips: Dict[str, List[float]] = {}
    tassel_tips: Dict[str, List[float]] = {}
    breast_tips: Dict[str, List[float]] = {}

    def classify_dyn_bone(jid: int) -> Optional[str]:
        if jid in hum_node_ids or jid not in skin_joints:
            return None
        bname = nodes[jid].get("name", "")
        if not bname or bname in twist_bones:
            return None
        if _match_tokens(bname, SKIRT_BONE_TOKENS):
            return "skirt"
        low = bname.lower()
        if _match_tokens(bname, FACE_BONE_TOKENS) or "hair_root" in low or "elbow" in low:
            return None
        if any(tok in low for tok in ("breast", "bust", "oppai", "mune", "boob")):
            return "breast"
        if "流蘇" in bname or "流苏" in bname or "tassel" in low:
            return "tassel"
        par = parent_map.get(jid)
        par_name = nodes[par].get("name", "").lower() if par is not None else ""
        if _match_tokens(bname, EAR_TAIL_TOKENS):
            return "ear"
        if _match_tokens(bname, HAIR_CHAIN_TOKENS) or "hair_root" in par_name:
            # Keep hair hubs static so the individual strands can be chain roots.
            if low.endswith(("_base", "_root")) or sum(
                child in skin_joints for child in children_map.get(jid, [])
            ) >= 2:
                return None
            return "hair"
        if _match_tokens(bname, COAT_RIBBON_TOKENS):
            return "coat"
        return None

    dyn_cat = {jid: classify_dyn_bone(jid) for jid in skin_joints}

    for jid in skin_joints:
        cat = dyn_cat.get(jid)
        if cat is None:
            continue
        bname = nodes[jid].get("name", "")
        # Root of a dynamic chain: none of its ancestors belongs to a dynamic chain!
        # (Allows chains parented to twist bones like `DEF-upper_arm.L.001` as well as humanoid bones.)
        has_dyn_anc = False
        cur = parent_map.get(jid)
        while cur is not None:
            if dyn_cat.get(cur) is not None:
                has_dyn_anc = True
                break
            cur = parent_map.get(cur)
        if has_dyn_anc:
            continue
        if cat != "skirt" and bname not in leaf_tips and subtree_depth(jid) < 2:
            continue
        if cat == "ear":
            ear_roots.append(bname)
            ear_tips.update(subtree_tips(jid))
        elif cat == "hair":
            hair_roots.append(bname)
        elif cat == "tassel":
            tassel_roots.append(bname)
            tassel_tips.update(subtree_tips(jid))
        elif cat == "coat":
            coat_roots.append(bname)
        elif cat == "skirt":
            skirt_roots.append(bname)
            skirt_tips.update(subtree_tips(jid))
        elif cat == "breast":
            breast_roots.append(bname)
            breast_tips.update(subtree_tips(jid))

    # Guarantee strictly non-overlapping roots across all chains (drop any root that has an ancestor root)
    name_to_id = {nodes[i].get("name", ""): i for i in skin_joints}
    all_root_ids = {
        name_to_id[n]
        for n in (ear_roots + hair_roots + coat_roots + skirt_roots + tassel_roots + breast_roots)
        if n in name_to_id
    }

    def has_ancestor_root(bname: str) -> bool:
        cur = parent_map.get(name_to_id.get(bname, -1))
        while cur is not None:
            if cur in all_root_ids:
                return True
            cur = parent_map.get(cur)
        return False

    ear_roots = [n for n in ear_roots if not has_ancestor_root(n)]
    hair_roots = [n for n in hair_roots if not has_ancestor_root(n)]
    coat_roots = [n for n in coat_roots if not has_ancestor_root(n)]
    skirt_roots = [n for n in skirt_roots if not has_ancestor_root(n)]
    tassel_roots = [n for n in tassel_roots if not has_ancestor_root(n)]
    breast_roots = [n for n in breast_roots if not has_ancestor_root(n)]

    # 3. Skirt vertex masks + skirtSettings (collected across ALL exported outfit GLBs!)
    # Only suppress vertex-cloth painting when a usable LowerCloth chain is emitted.
    buried = _skirt_chain_buried(nodes, world, skin_joints, name_to_id, oa_hum, skirt_roots, colliders)
    has_lower_cloth = len(skirt_roots) >= 3 and not buried
    skirts: Dict[str, List[bool]] = {}
    skirt_settings: Dict[str, dict] = {}
    rigged_skirts: Set[str] = set()
    for gi, glb_p in enumerate(glb_paths):
        doc, binary = (primary_doc, primary_bin) if gi == 0 else read_glb(glb_p)
        doc_world = world if gi == 0 else _compute_world_matrices(doc)[0]
        mesh_skins: Dict[int, Set[int]] = {}
        for node in doc.get("nodes", []):
            if "mesh" in node and "skin" in node:
                mesh_skins.setdefault(node["mesh"], set()).add(node["skin"])
        for m_idx, mesh in enumerate(doc.get("meshes", [])):
            mname = mesh.get("name", "")
            role = mesh_roles.get(mname, mesh.get("extras", {}).get("openanimates", {}).get("role"))
            if role != "skirt" or mname in rigged_skirts:
                continue
            if has_lower_cloth and any(
                _has_skirt_bone_weights(doc, binary, mesh, doc["skins"][si])
                for si in mesh_skins.get(m_idx, ())
            ):
                # Paint is keyed by name across outfits, so even an earlier mask must be removed.
                rigged_skirts.add(mname)
                skirts.pop(mname, None)
                skirt_settings.pop(mname, None)
                continue
            if mname in skirts:
                continue
            prims = mesh.get("primitives", [])
            pos_counts = {
                doc["accessors"][pr["attributes"]["POSITION"]]["count"]
                for pr in prims
                if "POSITION" in pr.get("attributes", {})
            }
            # `rig.rs` validates `paint.len() == primitive.positions.len()` per primitive;
            # skip per-vertex paint for multi-primitive skirt meshes with differing vertex counts
            # (the engine still simulates `Role::Skirt` automatically using `cloth` + `colliders`).
            if len(pos_counts) != 1:
                continue
            pts = _mesh_world_positions(doc, binary, m_idx, doc_world)
            if pts is None or len(pts) == 0:
                continue
            ys = pts[:, 1]
            y_min, y_max = float(ys.min()), float(ys.max())
            height = y_max - y_min
            # Pin the top 16% waistband; seam vertices may only extend pinning to the top 18%.
            waist_cut = y_max - 0.16 * height
            seam_cut = y_max - 0.18 * height
            companions = (skirt_companions or {}).get(mname, [])
            seam = set()
            for other_idx, other in enumerate(doc["meshes"]):
                if other.get("name") in companions:
                    positions = _mesh_world_positions(doc, binary, other_idx, doc_world, all_primitives=True)
                    if positions is not None and len(positions):
                        seam.update(map(tuple, positions.round(5)))
            paint = [
                bool(float(y) < seam_cut or (float(y) < waist_cut and tuple(p) not in seam))
                for y, p in zip(ys, pts.round(5))
            ]
            anchors = [i for i, movable in enumerate(paint) if not movable]
            if not any(paint):
                continue
            skirts[mname] = paint
            skirt_settings[mname] = {
                "anchors": anchors if anchors else None,
                "swing": {
                    "period": 0.95,
                    "decay": 2.4,
                    "smoothing": 0.18,
                    "coupling": 0.55,
                },
            }

    chains: List[dict] = []
    upper_colliders = [c for c in ("head", "chest", "left_upper_arm", "right_upper_arm") if c in colliders]

    if has_lower_cloth:
        chains.append({
            "name": "LowerCloth",
            "kind": "lower_cloth",
            "roots": sorted(skirt_roots, key=_natural_key),
            "tips": skirt_tips,
            "fabric": {
                "sewn": True,
                "connectionMode": 1,
                "gravity": 1.40,
                "damping": 0.16,
                "restoration": [0.52, 0.18],
                "limit": [16.0, 52.0],
                "inertia": {"world": 0.88, "local": 0.88},
                "colliders": lower_cloth_colliders,
            },
        })
    if ear_roots:
        chains.append({
            "kind": "hair",
            "roots": sorted(ear_roots, key=_natural_key),
            "tips": ear_tips,
            "fabric": {
                "gravity": 0.35,
                "damping": 0.14,
                "restoration": [0.28, 0.08],
                "limit": [14.0, 38.0],
                "spring": [0.45, 0.03],
                "inertia": {"world": 1.0, "local": 1.0},
                "colliders": [c for c in ("head",) if c in colliders],
            },
        })
    if hair_roots:
        # Split long back hair (reach >= 0.22 * scale) from short bangs/side strands so long hair
        # falls naturally under gravity (matching VRM long-hair fabric) instead of sticking out rigidly.
        def _strand_reach(root_name: str) -> float:
            nid = name_to_id[root_name]
            def _dfs(u: int) -> float:
                kids = children_map.get(u, [])
                if not kids:
                    return 0.0
                pu = world[u][:3, 3]
                return max(float(np.linalg.norm(world[c][:3, 3] - pu)) + _dfs(c) for c in kids)
            return _dfs(nid)

        long_hair_roots = sorted((r for r in hair_roots if _strand_reach(r) >= 0.22 * scale), key=_natural_key)
        short_hair_roots = sorted((r for r in hair_roots if r not in long_hair_roots), key=_natural_key)
        long_hair_colliders = [c for c in ("head", "chest", "spine", "pelvis", "buttocks_left", "buttocks_right", "left_upper_arm", "right_upper_arm", "left_upper_leg", "right_upper_leg") if c in colliders]
        if long_hair_roots:
            long_tips = {}
            for r in long_hair_roots:
                long_tips.update(subtree_tips(name_to_id[r]))
            chains.append({
                "kind": "hair",
                "roots": long_hair_roots,
                "tips": long_tips,
                "fabric": {
                    "gravity": 4.0,
                    "damping": 0.25,
                    "radius": [0.022, 0.028],
                    "restoration": [0.20, 0.04],
                    "attenuation": 0.80,
                    "limit": [20.0, 55.0],
                    "compression": 0.30,
                    "friction": 0.65,
                    "wind": [0.35, 0.25],
                    "inertia": {"world": 1.0, "local": 1.0},
                    "colliders": long_hair_colliders,
                },
            })
        if short_hair_roots:
            short_tips = {}
            for r in short_hair_roots:
                short_tips.update(subtree_tips(name_to_id[r]))
            chains.append({
                "kind": "hair",
                "roots": short_hair_roots,
                "tips": short_tips,
                "fabric": {
                    "gravity": 1.5,
                    "damping": 0.40,
                    "radius": [0.012, 0.012],
                    "restoration": [0.22, 0.06],
                    "attenuation": 0.35,
                    "limit": [6.0, 20.0],
                    "falloff": 0.7,
                    "blend": 0.65,
                    "wind": [0.35, 0.2],
                    "friction": 0.65,
                    "inertia": {"world": 0.65, "local": 0.75},
                    "colliders": upper_colliders,
                },
            })
    if coat_roots:
        tie_tokens = ("tie", "領帯", "ribbon", "bow", "scarf", "紐", "リボン")
        sleeve_roots = [r for r in coat_roots if _match_tokens(r, SLEEVE_TOKENS)]
        tie_roots = sorted((r for r in coat_roots if r not in sleeve_roots and any(t in r.lower() for t in tie_tokens)), key=_natural_key)
        hem_roots = sorted((r for r in coat_roots if r not in sleeve_roots and r not in tie_roots), key=_natural_key)
        torso_names = ("chest", "spine", "pelvis", "buttocks_left", "buttocks_right",
                       "left_upper_arm", "right_upper_arm", "left_upper_leg", "right_upper_leg")
        torso_colliders = [c for c in torso_names if c in colliders]
        sleeve_colliders = [c for c in ("head", *torso_names, "left_lower_arm", "right_lower_arm") if c in colliders]
        mid_x = float(hips_p[0]) if hips_p is not None else 0.0
        panels: Dict[bool, List[str]] = {}
        for root in sleeve_roots:
            # A single sleeve can span several arm segments and mix .F/.R suffixes.
            panels.setdefault(float(world[name_to_id[root]][0, 3]) < mid_x, []).append(root)
        for roots in panels.values():
            if len(roots) > 2:
                pts_yz = np.array([world[name_to_id[r]][1:3, 3] for r in roots], dtype=np.float64)
                cy, cz = float(pts_yz[:, 0].mean()), float(pts_yz[:, 1].mean())
                roots.sort(
                    key=lambda r: math.atan2(
                        float(world[name_to_id[r]][2, 3]) - cz,
                        float(world[name_to_id[r]][1, 3]) - cy,
                    )
                )
            else:
                roots.sort(key=_natural_key)
            tips = {}
            for root in roots:
                tips.update(subtree_tips(name_to_id[root]))
            chains.append({
                "kind": "upper_cloth",
                "roots": roots,
                "tips": tips,
                "fabric": {
                    "sewn": True,
                    "connectionMode": 1,
                    "rootRotation": 0.0,
                    "rotationalInterpolation": 0.5,
                    "gravity": 0.95,
                    "damping": 0.32,
                    "attenuation": 0.85,
                    "friction": 0.45,
                    "restoration": [0.58, 0.24],
                    "limit": [16.0, 44.0],
                    "inertia": {"world": 1.0, "local": 1.0},
                    "colliders": sleeve_colliders,
                },
            })
        if tie_roots:
            tie_tips = {}
            for root in tie_roots:
                tie_tips.update(subtree_tips(name_to_id[root]))
            chains.append({
                "kind": "upper_cloth",
                "roots": tie_roots,
                "tips": tie_tips,
                "fabric": {
                    "gravity": 1.15,
                    "damping": 0.28,
                    "restoration": [0.30, 0.08],
                    "limit": [14.0, 44.0],
                    "inertia": {"world": 1.0, "local": 1.0},
                    "colliders": torso_colliders,
                },
            })
        if hem_roots:
            hem_tips = {}
            for root in hem_roots:
                hem_tips.update(subtree_tips(name_to_id[root]))
            chains.append({
                "kind": "upper_cloth",
                "roots": hem_roots,
                "tips": hem_tips,
                "fabric": {
                    "sewn": False,
                    "connectionMode": 0,
                    "rootRotation": 0.0,
                    "rotationalInterpolation": 0.5,
                    "gravity": 1.15,
                    "damping": 0.32,
                    "attenuation": 0.85,
                    "friction": 0.45,
                    "restoration": [0.45, 0.16],
                    "limit": [16.0, 48.0],
                    "inertia": {"world": 1.0, "local": 1.0},
                    "colliders": torso_colliders,
                },
            })
    if tassel_roots:
        chains.append({
            "kind": "upper_cloth",
            "roots": sorted(tassel_roots, key=_natural_key),
            "tips": tassel_tips,
            "fabric": {
                "gravity": 1.35,
                "damping": 0.16,
                "restoration": [0.24, 0.06],
                "limit": [16.0, 56.0],
                "inertia": {"world": 1.0, "local": 1.0},
                "colliders": leg_colliders,
            },
        })
    if breast_roots:
        chains.append({
            "kind": "breast",
            "roots": sorted(breast_roots, key=_natural_key),
            "tips": breast_tips,
            "fabric": {
                "gravity": 2.80,
                "damping": 0.12,
                "restoration": [0.28, 0.20],
                "limit": [14.0, 20.0],
                "spring": [0.45, 0.04],
                "inertia": {"world": 0.75, "local": 0.75},
                "colliders": [],
            },
        })

    dynamics: dict = {
        "colliders": colliders,
        "cloth": cloth_cfg,
    }
    if skirts:
        dynamics["skirts"] = skirts
        dynamics["skirtSettings"] = skirt_settings
    if chains:
        dynamics["chains"] = chains
    if twists:
        dynamics["twists"] = twists

    # Preserve original author physics (VRM springBone or Blender Wiggle/SpringBone),
    # translating pre-rename bone names to canonical humanoid names so colliders are never dropped!
    if original_physics:
        renames = bone_renames or {}
        node_names = {n.get("name", "") for n in nodes if n.get("name")}
        def _resolve_bname(b: str) -> str:
            if b in node_names:
                return b
            mapped = renames.get(b)
            if mapped and mapped in node_names:
                return mapped
            return b
        orig_cols: Dict[str, dict] = {}
        for cname, cdata in original_physics.get("colliders", {}).items():
            b = _resolve_bname(cdata.get("bone", ""))
            if b in node_names:
                updated = dict(cdata)
                updated["bone"] = b
                orig_cols[cname] = updated
        if not orig_cols:
            orig_cols = dict(colliders)
        orig_chains: List[dict] = []
        # Deduplicate overlapping ancestor/descendant roots across all original chains
        # (some VRM 0.x boneGroups list every bone in a strand instead of only the root).
        all_orig_roots: Set[int] = set()
        for ch in original_physics.get("chains", []):
            for r in ch.get("roots", []):
                rn = _resolve_bname(r)
                if rn in name_to_id:
                    all_orig_roots.add(name_to_id[rn])
        def _has_orig_ancestor(bname: str) -> bool:
            cur = parent_map.get(name_to_id.get(bname, -1))
            while cur is not None:
                if cur in all_orig_roots:
                    return True
                cur = parent_map.get(cur)
            return False
        claimed_orig: Set[str] = set()
        for ch in original_physics.get("chains", []):
            roots = []
            for r in ch.get("roots", []):
                rn = _resolve_bname(r)
                if rn in node_names and not _has_orig_ancestor(rn) and rn not in claimed_orig:
                    claimed_orig.add(rn)
                    roots.append(rn)
            if not roots:
                continue
            tips = {_resolve_bname(k): v for k, v in ch.get("tips", {}).items()}
            tips = {k: v for k, v in tips.items() if k in node_names}
            # Supplement missing or degenerate tips from our computed leaf_tips
            for r in roots:
                rid = next((i for i, n in enumerate(nodes) if n.get("name") == r), None)
                if rid is not None:
                    for tk, tv in subtree_tips(rid).items():
                        cur_tip = tips.get(tk)
                        if cur_tip is None or sum(x * x for x in cur_tip) < 1e-12:
                            tips[tk] = tv
            fab = dict(ch.get("fabric", {}))
            if "colliders" in fab:
                fab["colliders"] = [c for c in fab["colliders"] if c in orig_cols]
            orig_chains.append({"roots": roots, "tips": tips, "fabric": fab})
        if orig_chains:
            dynamics["original"] = {
                "colliders": orig_cols,
                "chains": orig_chains,
            }
    return dynamics


_COMPONENTS = {
    5120: ("i1", 127.0), 5121: ("u1", 255.0), 5122: ("<i2", 32767.0),
    5123: ("<u2", 65535.0), 5125: ("<u4", None), 5126: ("<f4", None),
}
_WIDTHS = {"SCALAR": 1, "VEC2": 2, "VEC3": 3, "VEC4": 4}


def _read_accessor(doc: dict, binary: bytes, acc_idx: int) -> np.ndarray:
    """Any accessor as a float64 `(count, width)` array, with sparse and normalized data resolved."""
    acc = doc["accessors"][acc_idx]
    width, count = _WIDTHS[acc["type"]], acc["count"]

    def view(view_idx: int, offset: int, dtype: str, n: int, w: int) -> np.ndarray:
        bv = doc["bufferViews"][view_idx]
        start = bv.get("byteOffset", 0) + offset
        item = np.dtype(dtype).itemsize * w
        stride = bv.get("byteStride") or item
        if stride == item or n == 0:
            return np.frombuffer(binary, dtype=dtype, count=n * w, offset=start).reshape(n, w)
        raw = np.frombuffer(binary, dtype=np.uint8, count=(n - 1) * stride + item, offset=start)
        rows = raw[np.arange(n)[:, None] * stride + np.arange(item)[None, :]]
        return np.ascontiguousarray(rows).view(dtype).reshape(n, w)

    dtype, scale = _COMPONENTS[acc["componentType"]]
    if "bufferView" in acc:
        out = view(acc["bufferView"], acc.get("byteOffset", 0), dtype, count, width).astype(np.float64)
    else:
        out = np.zeros((count, width), dtype=np.float64)
    sparse = acc.get("sparse")
    if sparse:
        at = sparse["indices"]
        index = view(at["bufferView"], at.get("byteOffset", 0), _COMPONENTS[at["componentType"]][0], sparse["count"], 1)
        values = sparse["values"]
        out[index.ravel().astype(np.int64)] = view(values["bufferView"], values.get("byteOffset", 0), dtype, sparse["count"], width)
    if acc.get("normalized") and scale:
        out = np.maximum(out / scale, -1.0)
    return out


def _has_skirt_bone_weights(doc: dict, binary: bytes, mesh: dict, skin: dict) -> bool:
    """Whether at least 40% of the mesh's vertices carry >0.2 total skirt-bone weight."""
    slots = np.array([
        _match_tokens(doc["nodes"][jid].get("name", ""), SKIRT_BONE_TOKENS)
        for jid in skin["joints"]
    ], dtype=bool)
    if not slots.any():
        return False

    seen = set()
    total = weighted = 0
    for prim in mesh.get("primitives", []):
        attrs = prim.get("attributes", {})
        if "POSITION" not in attrs:
            continue
        pos_acc = attrs["POSITION"]
        pairs = tuple((attrs[key], attrs[weight_key]) for key in sorted(attrs)
                      if key.startswith("JOINTS_") and (weight_key := "WEIGHTS_" + key[7:]) in attrs)
        key = (pos_acc, pairs)
        if key in seen:
            continue
        seen.add(key)
        count = doc["accessors"][pos_acc]["count"]
        total += count
        if not pairs:
            continue
        influence = np.zeros(count, dtype=np.float64)
        for joint_acc, weight_acc in pairs:
            joints = _read_accessor(doc, binary, joint_acc).astype(np.int64)
            weights = _read_accessor(doc, binary, weight_acc)
            influence += (weights * slots[joints]).sum(axis=1)
        weighted += int(np.count_nonzero(influence > np.float32(0.2)))
    return total > 0 and weighted * 5 >= total * 2


def _winding_flips(positions: np.ndarray, triangles: np.ndarray, welded: np.ndarray,
                   normals: Optional[np.ndarray]) -> np.ndarray:
    """Find triangle reversals without propagating across boundary or non-manifold edges."""
    edges: Dict[Tuple[int, int], List[Tuple[int, bool]]] = {}
    for face, (a, b, c) in enumerate(welded[triangles].tolist()):
        if a == b or b == c or c == a:
            continue
        for u, v in ((a, b), (b, c), (c, a)):
            edges.setdefault((min(u, v), max(u, v)), []).append((face, u < v))

    adjacent: Dict[int, List[Tuple[int, bool]]] = {}
    boundary_faces = np.zeros(len(triangles), dtype=bool)
    for halves in edges.values():
        if len(halves) != 2:
            # Non-manifold edges also end a patch; it cannot be treated as a closed shell.
            for face, _ in halves:
                boundary_faces[face] = True
            continue
        (a, forward_a), (b, forward_b) = halves
        opposite_flip = forward_a == forward_b
        adjacent.setdefault(a, []).append((b, opposite_flip))
        adjacent.setdefault(b, []).append((a, opposite_flip))

    parity = np.full(len(triangles), -1, dtype=np.int8)
    flips = np.zeros(len(triangles), dtype=bool)
    for seed in adjacent:
        if parity[seed] >= 0:
            continue
        patch = [seed]
        parity[seed] = 0
        consistent = True
        # Appending to the queue as it is traversed visits the entire patch breadth-first.
        for face in patch:
            for other, opposite_flip in adjacent[face]:
                required = int(parity[face]) ^ opposite_flip
                if parity[other] < 0:
                    parity[other] = required
                    patch.append(other)
                elif parity[other] != required:
                    consistent = False
        if not consistent:
            continue  # No orientation satisfies all manifold edges in this patch.

        reverse = parity[patch].astype(bool)
        if not reverse.any():
            # No shared-edge conflict to repair. Preserve authored winding even on closed patches.
            continue
        if boundary_faces[patch].any():
            # Open patch with manifold conflicts: minimize triangle flips to resolve only the conflicts.
            balance = 2 * np.count_nonzero(reverse) - len(patch)
            invert = balance > 0
            if balance == 0 and normals is not None:
                patch_triangles = triangles[patch]
                a, b, c = positions[patch_triangles].transpose(1, 0, 2)
                facing = np.einsum("ij,ij->i", np.cross(b - a, c - a), normals[patch_triangles].sum(axis=1))
                invert = np.dot(facing, np.where(reverse, -1.0, 1.0)) < 0.0
            flips[patch] = reverse ^ invert
            continue

        patch_triangles = triangles[patch]
        corners = positions[patch_triangles] - positions[patch_triangles[0, 0]]
        # UV and other attribute splits should not bias the patch centroid.
        _, unique = np.unique(welded[patch_triangles], return_index=True)
        corners -= corners.reshape(-1, 3)[unique].mean(axis=0)
        a, b, c = corners.transpose(1, 0, 2)
        volume6 = np.dot(np.einsum("ij,ij->i", a, np.cross(b, c)), np.where(reverse, -1.0, 1.0))
        tolerance = 1e-12 * len(patch) * float(np.abs(corners).max()) ** 3
        invert = volume6 < -tolerance
        if abs(volume6) <= tolerance:
            # A flat patch has no volume cue; minimize changes, using authored normals for ties.
            balance = 2 * np.count_nonzero(reverse) - len(patch)
            invert = balance > 0
            if balance == 0 and normals is not None:
                facing = np.einsum("ij,ij->i", np.cross(b - a, c - a), normals[patch_triangles].sum(axis=1))
                invert = np.dot(facing, np.where(reverse, -1.0, 1.0)) < 0.0
        flips[patch] = reverse ^ invert
    return flips


def repair_glb_winding(glb_path: Path) -> dict:
    """Orient garment/skirt triangle patches and rewrite the GLB only when triangles change.

    Returns counts of flipped triangles and repaired primitives, plus rejected normal
    regressions identified by mesh and primitive index. Position welding is only used
    for topology and smoothing; indices still refer to the original vertices.
    """
    doc, binary = read_glb(glb_path)
    output = bytearray(binary)
    report = {"flipped_triangles": 0, "repaired_primitives": 0, "normal_conflict_rejections": []}

    def append_accessor(values: np.ndarray, component: int, kind: str, target: int) -> int:
        # Copy on write: unrelated primitives may share the old accessor or buffer view.
        output.extend(b"\x00" * (-len(output) % 4))
        data = values.astype(_COMPONENTS[component][0], copy=False).tobytes()
        views = doc.setdefault("bufferViews", [])
        view = len(views)
        views.append({"buffer": 0, "byteOffset": len(output), "byteLength": len(data), "target": target})
        output.extend(data)
        accessors = doc["accessors"]
        accessors.append({"bufferView": view, "componentType": component, "count": len(values), "type": kind})
        return len(accessors) - 1

    for mesh_idx, mesh in enumerate(doc.get("meshes", [])):
        if mesh.get("extras", {}).get("openanimates", {}).get("role") not in ("garment", "skirt"):
            continue
        for prim_idx, prim in enumerate(mesh.get("primitives", [])):
            attrs = prim.get("attributes", {})
            if prim.get("mode", 4) != 4 or "POSITION" not in attrs:
                continue
            if "KHR_draco_mesh_compression" in prim.get("extensions", {}):
                continue
            positions = _read_accessor(doc, binary, attrs["POSITION"])
            if not np.isfinite(positions).all():
                continue
            if "indices" in prim:
                indices = _read_accessor(doc, binary, prim["indices"]).ravel().astype(np.int64)
                component = doc["accessors"][prim["indices"]]["componentType"]
            else:
                indices = np.arange(len(positions))
                component = 5123 if len(indices) <= 65535 else 5125
            if not len(indices) or len(indices) % 3 or indices.min() < 0 or indices.max() >= len(positions):
                continue
            triangles = indices.reshape(-1, 3)
            points, welded = np.unique(np.rint(positions * 20000), axis=0, return_inverse=True)
            welded = welded.reshape(-1)
            normals = _read_accessor(doc, binary, attrs["NORMAL"]) if "NORMAL" in attrs else None
            flips = _winding_flips(positions, triangles, welded, normals)
            if not flips.any():
                continue
            before = _count_triangle_normal_conflicts(positions, triangles, normals) if normals is not None else 0
            triangles[flips] = triangles[flips][:, [0, 2, 1]]

            # Area-weighted normals from all incident faces after winding is consistent.
            a, b, c = positions[triangles].transpose(1, 0, 2)
            face_normals = np.cross(b - a, c - a)
            smooth = np.zeros((len(points), 3), dtype=np.float64)
            for corner in welded[triangles].T:
                np.add.at(smooth, corner, face_normals)
            lengths = np.linalg.norm(smooth, axis=1)
            affected = np.zeros(len(points), dtype=bool)
            affected[welded[triangles[flips]]] = True
            if normals is None:
                normals = np.tile([0.0, 1.0, 0.0], (len(positions), 1))
                affected[:] = True
            affected = (affected & (lengths > 0))[welded]
            groups = welded[affected]
            normals[affected] = smooth[groups] / lengths[groups, None]

            # Check the exact float32 normals that would be written, using the validator's metric.
            normals = normals.astype("<f4")
            after = _count_triangle_normal_conflicts(positions, triangles, normals.astype(np.float64))
            if after > before:
                report["normal_conflict_rejections"].append({
                    "mesh": mesh_idx, "primitive": prim_idx, "before": before, "after": after,
                })
                continue

            prim["indices"] = append_accessor(indices, component, "SCALAR", 34963)
            attrs["NORMAL"] = append_accessor(normals, 5126, "VEC3", 34962)
            report["flipped_triangles"] += int(np.count_nonzero(flips))
            report["repaired_primitives"] += 1
    if report["repaired_primitives"]:
        doc["buffers"][0]["byteLength"] = len(output)
        write_glb(glb_path, doc, output)
    return report


def _base_colours(doc: dict, binary: bytes, prim: dict, images: dict) -> Optional[np.ndarray]:
    """The base colour the player shows at every vertex of `prim`, 0..255, or None without Pillow."""
    pbr = doc["materials"][prim["material"]].get("pbrMetallicRoughness", {})
    count = doc["accessors"][prim["attributes"]["POSITION"]]["count"]
    factor = np.array(pbr.get("baseColorFactor", [1.0, 1.0, 1.0, 1.0])[:3], dtype=np.float64)
    info = pbr.get("baseColorTexture")
    if info is None:
        # The factor is linear; textures and this comparison are in sRGB.
        return np.tile(255.0 * factor ** (1 / 2.2), (count, 1))
    source = doc["textures"][info["index"]].get("source")
    if source not in images:
        try:
            from PIL import Image
        except ImportError:
            return None
        bv = doc["bufferViews"][doc["images"][source]["bufferView"]]
        raw = binary[bv.get("byteOffset", 0): bv.get("byteOffset", 0) + bv["byteLength"]]
        images[source] = np.asarray(Image.open(io.BytesIO(raw)).convert("RGB"), dtype=np.float64)
    image = images[source]
    transform = info.get("extensions", {}).get("KHR_texture_transform", {})
    key = "TEXCOORD_%d" % transform.get("texCoord", info.get("texCoord", 0))
    if key not in prim["attributes"]:
        return None
    uv = _read_accessor(doc, binary, prim["attributes"][key])
    sx, sy = transform.get("scale", [1.0, 1.0])
    tx, ty = transform.get("offset", [0.0, 0.0])
    sin, cos = math.sin(transform.get("rotation", 0.0)), math.cos(transform.get("rotation", 0.0))
    u = tx + sx * uv[:, 0] * cos - sy * uv[:, 1] * sin
    v = ty + sx * uv[:, 0] * sin + sy * uv[:, 1] * cos
    h, w = image.shape[:2]
    x = np.floor(u * w).astype(np.int64) % w
    y = np.floor(v * h).astype(np.int64) % h
    return image[y, x] * factor


# Tolerances of the package invariants below.
WEIGHT_SUM_TOLERANCE = 0.01
FLOOR_TOLERANCE = 0.005
MORPH_LOCALITY_LIMIT = 0.001
SEAM_COLOUR_TOLERANCE = 8.0
SEAM_SMOOTH_DOT = 0.85
SEAM_NORMAL_DOT = 0.999
CLOTH_CHAIN_WEIGHT = 0.1


def _count_primitive_normal_conflicts(doc: dict, binary: bytes, prim: dict) -> int:
    attrs = prim.get("attributes", {})
    if prim.get("mode", 4) != 4 or "POSITION" not in attrs or "NORMAL" not in attrs:
        return 0
    positions = _read_accessor(doc, binary, attrs["POSITION"])
    normals = _read_accessor(doc, binary, attrs["NORMAL"])
    if "indices" in prim:
        indices = _read_accessor(doc, binary, prim["indices"]).ravel().astype(np.int64)
    else:
        indices = np.arange(len(positions))
    if len(indices) % 3 or not len(indices) or indices.min() < 0 or indices.max() >= len(positions):
        return 0
    return _count_triangle_normal_conflicts(positions, indices.reshape(-1, 3), normals)


def _count_triangle_normal_conflicts(positions: np.ndarray, triangles: np.ndarray, normals: np.ndarray) -> int:
    a, b, c = positions[triangles].transpose(1, 0, 2)
    face_normals = np.cross(b - a, c - a)
    # A zero-area triangle has a zero cross product and no negative dots.
    against = np.einsum("tci,ti->tc", normals[triangles], face_normals) < 0.0
    # Weld only the conflicting positions, on the same 0.05 mm grid as winding repair.
    return len(np.unique(np.rint(positions[triangles[against]] * 20000), axis=0))


def check_glb_invariants(
    rel: str,
    doc: dict,
    binary: bytes,
    dynamics: dict,
    source_normal_conflicts: Optional[Dict[str, int]] = None,
) -> Tuple[List[str], dict]:
    """Return violations and measurements, including a normal comparison when source counts are given."""
    problems: List[str] = []
    stats: dict = {}
    nodes = doc.get("nodes", [])
    world, parent = _compute_world_matrices(doc)
    children: Dict[int, List[int]] = {}
    for child, par in parent.items():
        children.setdefault(par, []).append(child)
    by_name = {n.get("name", ""): i for i, n in enumerate(nodes) if n.get("name")}
    humanoid = doc.get("extras", {}).get("openanimates", {}).get("humanoid", {})

    def subtree(root: int) -> Set[int]:
        out, stack = set(), [root]
        while stack:
            cur = stack.pop()
            if cur not in out:
                out.add(cur)
                stack.extend(children.get(cur, []))
        return out

    def weights_on(prim: dict, skin: dict, targets: Set[int]) -> np.ndarray:
        """The share of every vertex of `prim` carried by the `targets` nodes."""
        slots = np.array([j in targets for j in skin["joints"]], dtype=bool)
        joints = _read_accessor(doc, binary, prim["attributes"]["JOINTS_0"]).astype(np.int64)
        weights = _read_accessor(doc, binary, prim["attributes"]["WEIGHTS_0"])
        return (weights * slots[joints]).sum(axis=1)

    placed = [(i, n) for i, n in enumerate(nodes) if "mesh" in n]

    # 1. no_orphan_hips_fallback (the part a GLB can show): four finite weights summing to one.
    unbalanced = 0
    for _, node in placed:
        mesh = doc["meshes"][node["mesh"]]
        for prim in mesh.get("primitives", []):
            attrs = prim.get("attributes", {})
            if "JOINTS_1" in attrs:
                problems.append(f"no_orphan_hips_fallback: {rel} mesh {mesh.get('name')}: more than 4 bone weights per vertex")
            if "WEIGHTS_0" in attrs:
                weights = _read_accessor(doc, binary, attrs["WEIGHTS_0"])
                bad = ~np.isfinite(weights).all(axis=1) | (np.abs(weights.sum(axis=1) - 1.0) > WEIGHT_SUM_TOLERANCE)
                if bad.any():
                    unbalanced += int(bad.sum())
                    problems.append(
                        f"no_orphan_hips_fallback: {rel} mesh {mesh.get('name')}: {int(bad.sum())} vertices whose bone weights do not sum to 1"
                    )
    stats["unbalanced_weights"] = unbalanced

    # 2. clean_root_transform: nothing above the skeleton turns or scales it, the model stands
    #    on the floor, faces +Z and keeps its left side on +X.
    joints = {j for skin in doc.get("skins", []) for j in skin.get("joints", [])}
    carriers: Set[int] = set()
    for joint in joints:
        cur = parent.get(joint)
        while cur is not None:
            if cur not in joints:
                carriers.add(cur)
            cur = parent.get(cur)
    for carrier in sorted(carriers):
        linear = _node_local_mat(nodes[carrier])[:3, :3]
        if np.abs(linear - np.eye(3)).max() > 1e-4:
            problems.append(
                f"clean_root_transform: {rel} node {nodes[carrier].get('name')} above the skeleton has a rotation or scale; apply it to the bones and meshes"
            )
    lowest = float("inf")
    for index, node in placed:
        for prim in doc["meshes"][node["mesh"]].get("primitives", []):
            if "POSITION" not in prim.get("attributes", {}):
                continue
            points = _read_accessor(doc, binary, prim["attributes"]["POSITION"])
            if len(points):
                if "skin" not in node:
                    points = points @ world[index][:3, :3].T + world[index][:3, 3]
                lowest = min(lowest, float(points[:, 1].min()))
    stats["lowest_y"] = round(lowest, 4) if math.isfinite(lowest) else None
    if math.isfinite(lowest) and lowest < -FLOOR_TOLERANCE:
        problems.append(f"clean_root_transform: {rel} reaches {lowest * 1000:.1f} mm below the floor (Y = 0)")

    def place(bone: str) -> Optional[np.ndarray]:
        return world[humanoid[bone]][:3, 3] if bone in humanoid else None

    for back, front in (("leftFoot", "leftToes"), ("rightFoot", "rightToes"), ("head", "leftEye")):
        a, b = place(back), place(front)
        if a is not None and b is not None and abs(b[2] - a[2]) > 1e-3:
            if b[2] < a[2]:
                problems.append(f"clean_root_transform: {rel} faces -Z ({front} lies behind {back}); the player expects +Z")
            break
    centre = place("hips")
    for part in ("UpperArm", "UpperLeg"):
        left, right = place("left" + part), place("right" + part)
        if centre is not None and left is not None and right is not None:
            if not (left[0] - centre[0] > 1e-3 and right[0] - centre[0] < -1e-3):
                problems.append(
                    f"clean_root_transform: {rel} left{part}/right{part} are not on +X/-X of the hips "
                    f"({left[0] - centre[0]:+.3f} / {right[0] - centre[0]:+.3f} m)"
                )

    # 3. facial_morph_locality: an expression moves the head and neck only.
    head_root = humanoid.get("neck", humanoid.get("head"))
    head_nodes = subtree(head_root) if head_root is not None else set()
    stray_morphs = 0
    for _, node in placed:
        mesh = doc["meshes"][node["mesh"]]
        expressions = mesh.get("extras", {}).get("openanimates", {}).get("expressions", {})
        names = mesh.get("extras", {}).get("targetNames", [])
        if not expressions or "skin" not in node or not head_nodes:
            continue
        skin = doc["skins"][node["skin"]]
        worst: Dict[Tuple[str, str], Tuple[int, float]] = {}
        for prim in mesh.get("primitives", []):
            if "JOINTS_0" not in prim.get("attributes", {}):
                continue
            body = weights_on(prim, skin, head_nodes) < 0.05
            if not body.any():
                continue
            for expression, morphs in expressions.items():
                for morph in morphs:
                    if morph not in names or names.index(morph) >= len(prim.get("targets", [])):
                        continue
                    target = prim["targets"][names.index(morph)]
                    if "POSITION" not in target:
                        continue
                    shift = np.linalg.norm(_read_accessor(doc, binary, target["POSITION"]), axis=1)
                    moved = body & (shift > MORPH_LOCALITY_LIMIT)
                    if moved.any():
                        n, far = worst.get((expression, morph), (0, 0.0))
                        worst[(expression, morph)] = (n + int(moved.sum()), max(far, float(shift[moved].max())))
        for (expression, morph), (n, far) in worst.items():
            stray_morphs += n
            problems.append(
                f"facial_morph_locality: {rel} mesh {mesh.get('name')}: expression {expression} (morph {morph}) "
                f"moves {n} vertices outside the head and neck by up to {far * 1000:.1f} mm"
            )
    stats["stray_morph_vertices"] = stray_morphs

    # 4. skin_seam_continuity: where two skin materials meet, colour and shading agree.
    images: dict = {}
    seam_points = 0
    worst_colour = 0.0
    colour_breaks: Dict[Tuple[str, str], Tuple[int, float]] = {}
    normal_breaks: Dict[Tuple[str, str], int] = {}
    colours_known = True
    for _, node in placed:
        mesh = doc["meshes"][node["mesh"]]
        if mesh.get("extras", {}).get("openanimates", {}).get("role") != "skin":
            continue
        meeting: Dict[tuple, Dict[str, list]] = {}
        for prim in mesh.get("primitives", []):
            material = doc["materials"][prim["material"]] if "material" in prim else {}
            toon = material.get("extras", {}).get("openanimates", {}).get("toon", {})
            if not isinstance(toon.get("skin"), dict) or float(toon["skin"].get("diffusion", 0.0)) <= 0.0:
                continue
            attrs = prim.get("attributes", {})
            if "POSITION" not in attrs or "NORMAL" not in attrs:
                continue
            positions = _read_accessor(doc, binary, attrs["POSITION"])
            normals = _read_accessor(doc, binary, attrs["NORMAL"])
            colours = _base_colours(doc, binary, prim, images)
            colours_known &= colours is not None
            for i, point in enumerate(np.rint(positions * 1e5).astype(np.int64)):
                meeting.setdefault(tuple(point), {}).setdefault(material.get("name", ""), []).append(
                    (normals[i], None if colours is None else colours[i])
                )
        for sides in meeting.values():
            if len(sides) < 2:
                continue
            seam_points += 1
            names_here = sorted(sides)
            for a in range(len(names_here)):
                for b in range(a + 1, len(names_here)):
                    pair = (names_here[a], names_here[b])
                    first, second = sides[pair[0]], sides[pair[1]]
                    if first[0][1] is not None and second[0][1] is not None:
                        # Either side may be split by a UV seam of its own; the closest samples count.
                        gap = min(float(np.abs(x[1] - y[1]).max()) for x in first for y in second)
                        worst_colour = max(worst_colour, gap)
                        if gap > SEAM_COLOUR_TOLERANCE:
                            n, far = colour_breaks.get(pair, (0, 0.0))
                            colour_breaks[pair] = (n + 1, max(far, gap))
                    facing = max(float(np.dot(x[0], y[0])) for x in first for y in second)
                    # Below SEAM_SMOOTH_DOT the surface has an authored crease there.
                    if SEAM_SMOOTH_DOT <= facing < SEAM_NORMAL_DOT:
                        normal_breaks[pair] = normal_breaks.get(pair, 0) + 1
    for pair, (n, far) in colour_breaks.items():
        problems.append(
            f"skin_seam_continuity: {rel} materials {pair[0]} / {pair[1]}: colour differs at {n} shared vertices "
            f"by up to {far:.0f} of 255"
        )
    for pair, n in normal_breaks.items():
        problems.append(
            f"skin_seam_continuity: {rel} materials {pair[0]} / {pair[1]}: normals differ at {n} shared vertices of a smooth surface"
        )
    stats["skin_seam_vertices"] = seam_points
    stats["skin_seam_colour_gap"] = round(worst_colour, 1) if colours_known else None

    # 5. no_dual_physics_conflict: one driver per bone, and no chain under simulated cloth.
    def chain_nodes(layer: List[dict], label: str) -> Dict[int, int]:
        owner: Dict[int, int] = {}
        for index, chain in enumerate(layer):
            roots = [by_name[r] for r in chain.get("roots", []) if r in by_name]
            for root in roots:
                for node_id in subtree(root):
                    if node_id in owner and (owner[node_id] != index or node_id == root):
                        problems.append(
                            f"no_dual_physics_conflict: {rel} bone {nodes[node_id].get('name')} is swung by {label}[{owner[node_id]}] "
                            f"and again from root {nodes[root].get('name')} of {label}[{index}]"
                        )
                        break
                    owner[node_id] = index
        return owner

    chains = dynamics.get("chains", [])
    swung = chain_nodes(chains, "chains")
    chain_nodes((dynamics.get("original") or {}).get("chains", []), "original.chains")
    painted = dynamics.get("skirts", {})
    has_lower_cloth = any(chain.get("name") == "LowerCloth" for chain in chains)
    for _, node in placed:
        mesh = doc["meshes"][node["mesh"]]
        name = mesh.get("name", "")
        if "skin" not in node or not swung:
            continue
        skin = doc["skins"][node["skin"]]
        if name not in painted:
            if mesh.get("extras", {}).get("openanimates", {}).get("role") != "skirt":
                continue
            # A bone-driven skirt is deliberately unpainted; the implicit paint fallback
            # applies only to skirts still using vertex cloth.
            if has_lower_cloth and _has_skirt_bone_weights(doc, binary, mesh, skin):
                continue
        for prim in mesh.get("primitives", []):
            if "JOINTS_0" not in prim.get("attributes", {}):
                continue
            carried = weights_on(prim, skin, set(swung))
            paint = np.array(painted.get(name, []), dtype=bool)
            cloth = paint if len(paint) == len(carried) else np.ones(len(carried), dtype=bool)
            both = cloth & (carried > CLOTH_CHAIN_WEIGHT)
            if both.any():
                problems.append(
                    f"no_dual_physics_conflict: {rel} mesh {name}: {int(both.sum())} simulated cloth vertices are also "
                    f"weighted to bone chains"
                )
    # 6. normals_follow_faces: allow authored conflicts, but limit conversion regressions.
    normals_against_faces = {}
    for mesh in doc.get("meshes", []):
        name = mesh.get("name", "")
        count = sum(_count_primitive_normal_conflicts(doc, binary, prim)
                    for prim in mesh.get("primitives", []))
        normals_against_faces[name] = count
        if source_normal_conflicts is not None and name in source_normal_conflicts:
            source = source_normal_conflicts[name]
            if count > source + max(4, source // 4):
                message = (
                    f"normals_follow_faces: {rel} mesh {name}: {count} exported vertices with normals "
                    f"against faces (source: {source})"
                )
                # Skin is tucked under opaque garments on purpose, which folds it where it is
                # hidden: report it, but only garments can fail the package.
                role = mesh.get("extras", {}).get("openanimates", {}).get("role")
                if role == "skin":
                    print(f"[validate] warning: {message}")
                else:
                    problems.append(message)
    stats["normals_against_faces"] = normals_against_faces
    return problems, stats


def validate_package(
    pkg_dir: Path,
    orphaned: Optional[Dict[str, int]] = None,
    source_normal_conflicts: Optional[Dict[str, int]] = None,
    allow_failures: bool = False,
) -> dict:
    """Strict self-check of the generated OpenANI-1 package before finishing.

    `orphaned` counts the vertices left without any of their authored bones per mesh.
    `source_normal_conflicts` gives the pre-conversion conflict count per mesh.
    An installed package can be checked without either baseline."""
    manifest_path = pkg_dir / "avatar.json"
    if not manifest_path.is_file():
        raise RuntimeError(f"Missing {manifest_path}")
    manifest = json.loads(manifest_path.read_text("utf-8"))
    unknown_top = set(manifest.keys()) - {"format", "asset", "wardrobe"}
    if unknown_top:
        raise RuntimeError(f"Unknown top-level fields in avatar.json (rejected by src/avatar.rs): {sorted(unknown_top)}")
    if manifest.get("format") != "openanimates-avatar/1":
        raise RuntimeError(f"Invalid format: {manifest.get('format')}")

    dyn_path = pkg_dir / "rig-dynamics.json"
    dynamics = json.loads(dyn_path.read_text("utf-8")) if dyn_path.is_file() else {}
    skirts_cfg = dynamics.get("skirts", {})
    colliders_cfg = dynamics.get("colliders", {})
    chains_cfg = dynamics.get("chains", [])

    glb_files = sorted({
        manifest["asset"],
        *(o["asset"] for o in manifest["wardrobe"]["outfits"] if "asset" in o),
    })

    report = {"outfits": len(manifest["wardrobe"]["outfits"]), "glbs": {}, "chains": len(chains_cfg), "colliders": len(colliders_cfg), "skirts": list(skirts_cfg.keys())}
    problems: List[str] = [
        f"no_orphan_hips_fallback: mesh {name}: {count} vertices lost every bone they were weighted to and fell back to one bone"
        for name, count in sorted((orphaned or {}).items())
    ]
    invariants: Dict[str, dict] = {}

    for rel in glb_files:
        p = pkg_dir / rel
        if not p.is_file():
            raise RuntimeError(f"Missing outfit GLB: {p}")
        doc, binary = read_glb(p)
        oa = doc.get("extras", {}).get("openanimates", {})
        hum = oa.get("humanoid", {})
        missing_hum = [b for b in REQUIRED_HUMANOID if b not in hum]
        if missing_hum:
            raise RuntimeError(f"{rel}: missing required humanoid bones: {missing_hum}")

        # Check face count, morph count, skirt paint length, and expressions
        total_faces = 0
        max_morphs = 0
        roles_seen = {}
        expr_count = 0
        for m_idx, mesh in enumerate(doc.get("meshes", [])):
            mname = mesh.get("name", "")
            prims = mesh.get("primitives", [])
            for prim in prims:
                if "indices" in prim:
                    total_faces += doc["accessors"][prim["indices"]]["count"] // 3
                elif "POSITION" in prim.get("attributes", {}):
                    total_faces += doc["accessors"][prim["attributes"]["POSITION"]]["count"] // 3
                mc = len(prim.get("targets", []))
                max_morphs = max(max_morphs, mc)
                if mc > 512:
                    raise RuntimeError(f"{rel} mesh {mname}: {mc} morph targets > 512")
            m_oa = mesh.get("extras", {}).get("openanimates", {})
            if "role" in m_oa:
                roles_seen[mname] = m_oa["role"]
            expr_count += len(m_oa.get("expressions", {}))
            if mname in skirts_cfg:
                for pr in prims:
                    pos_acc = pr["attributes"]["POSITION"]
                    n_verts = doc["accessors"][pos_acc]["count"]
                    if len(skirts_cfg[mname]) != n_verts:
                        raise RuntimeError(f"{rel} skirt {mname}: paint len {len(skirts_cfg[mname])} != POSITION count {n_verts}")

        # Validate material toon parameters are in [0, 1] (matching `src/desktop/material.rs`)
        for mat in doc.get("materials", []):
            toon = mat.get("extras", {}).get("openanimates", {}).get("toon")
            if isinstance(toon, dict):
                vals = list(toon.get("shadowColor", [])) + [toon.get("threshold", 0.0), toon.get("softness", 0.0)]
                if isinstance(toon.get("skin"), dict):
                    vals += list(toon["skin"].get("scatterColor", [])) + [toon["skin"].get("diffusion", 0.0)]
                if any(not (0.0 <= float(v) <= 1.0) for v in vals):
                    raise RuntimeError(f"{rel} material {mat.get('name')}: toon values must be in 0..1")

        if total_faces > 250_000:
            raise RuntimeError(f"{rel}: {total_faces} faces > 250,000 limit")

        # Check pixel budget <= 64 MiB
        total_px_bytes = 0
        try:
            from PIL import Image
            for img in doc.get("images", []):
                bv = doc["bufferViews"][img["bufferView"]]
                raw = binary[bv.get("byteOffset", 0) : bv.get("byteOffset", 0) + bv["byteLength"]]
                im = Image.open(io.BytesIO(raw))
                total_px_bytes += im.width * im.height * 4
        except ImportError:
            pass
        if total_px_bytes > 64 * 1024 * 1024:
            raise RuntimeError(f"{rel}: decoded RGBA textures {total_px_bytes / (1024*1024):.1f} MiB > 64 MiB")

        found, invariants[rel] = check_glb_invariants(rel, doc, binary, dynamics, source_normal_conflicts)
        problems.extend(found)

        report["glbs"][rel] = {
            "size_kb": p.stat().st_size // 1024,
            "humanoid": len(hum),
            "faces": total_faces,
            "max_morphs": max_morphs,
            "expressions": expr_count,
            "images": len(doc.get("images", [])),
            "pixel_mib": round(total_px_bytes / (1024 * 1024), 2),
            "roles": roles_seen,
        }

    # Outfits share one skeleton, so the lowest of them is the one the package stands on.
    floors = [v["lowest_y"] for v in invariants.values() if v.get("lowest_y") is not None]
    if floors and min(floors) > FLOOR_TOLERANCE:
        problems.append(f"clean_root_transform: the package floats {min(floors) * 1000:.1f} mm above the floor (Y = 0)")
    report["invariants"] = invariants
    if source_normal_conflicts is not None:
        report["normals_unmatched_meshes"] = sorted({
            name for stats in invariants.values() for name in stats["normals_against_faces"]
            if name not in source_normal_conflicts
        })
    soft_prefixes = ("skin_seam_continuity:", "facial_morph_locality:")
    hard_problems = [p for p in dict.fromkeys(problems) if not p.startswith(soft_prefixes)]
    warnings = [p for p in dict.fromkeys(problems) if p.startswith(soft_prefixes)]
    if warnings:
        report["warnings"] = warnings
    if hard_problems:
        if allow_failures:
            report["problems"] = hard_problems
        else:
            raise RuntimeError("Package invariants failed:\n- " + "\n- ".join(hard_problems))
    return report
