#!/usr/bin/env python3
"""Universal 3D character converter -> OpenANI-1 package (`openanimates-avatar/1`).

Run headless with Blender (factory-startup & disabled autoexec so user addons never hang):
    blender --background --factory-startup --disable-autoexec \
        --python tools/convert_to_openani.py -- <input_path> -o <output_dir> \
        [--name NAME] [--shader-preset soft-rim|crisp-cel] [--config CONFIG]
"""
from __future__ import annotations

import argparse
import json
import re
import shutil
import struct
import sys
import tempfile
import traceback
from pathlib import Path
from typing import Dict, List, Optional, Tuple

# Ensure `tools/` is on sys.path when executed by Blender `--python`
_THIS_DIR = Path(__file__).resolve().parent
if str(_THIS_DIR) not in sys.path:
    sys.path.insert(0, str(_THIS_DIR))

import addon_utils
import bpy

from openani_converter.config import (
    apply_mask_overrides,
    apply_role_overrides,
    face_config,
    load_config,
    resolve_config_path,
    shoulder_weights_config,
    skin_fit_policy,
)
from openani_converter.materials import compile_materials, lighting_for_preset
from openani_converter.physics import (
    build_rig_dynamics,
    inject_openani_extras,
    repair_glb_winding,
    validate_package,
)
from openani_converter.skeleton import (
    _fix_cross_side_limb_weights,
    clean_shape_keys_and_map_expressions,
    find_primary_armature,
    fix_garment_face_normals,
    normalize_skeleton,
    normalize_skinned_mesh_transforms,
    repair_garment_rest_clearance,
    settle_shading_normals,
    sync_bust_garment_weights,
    sync_layered_garment_weights,
    transfer_tight_garment_weights,
)
from openani_converter.wardrobe import (
    MaskModInfo,
    capture_author_visibility,
    classify_mesh_roles,
    collect_renderable_meshes,
    discover_outfits,
    split_merged_vrm_mesh,
    split_mixed_skirt_meshes,
    sync_mesh_datablock_names,
)


def _read_glb_json(path: Path) -> Optional[dict]:
    try:
        # Disable read-ahead so metadata extraction never touches the BIN chunk.
        with path.open("rb", buffering=0) as f:
            header = f.read(20)
            if len(header) < 20 or header[:4] != b"glTF" or header[16:20] != b"JSON":
                return None
            json_len = struct.unpack_from("<I", header, 12)[0]
            return json.loads(f.read(json_len).decode("utf-8"))
    except Exception:
        return None


def _extract_vrm_humanoid_map(doc: Optional[dict]) -> Optional[Dict[str, str]]:
    """Extract the explicit VRM 0.x or VRM 1.0 humanoid bone map from parsed GLB JSON."""
    if not doc:
        return None
    nodes = doc.get("nodes", [])
    ext = doc.get("extensions", {})
    out: Dict[str, str] = {}
    # VRM 0.x
    for entry in ext.get("VRM", {}).get("humanoid", {}).get("humanBones", []):
        bone = entry.get("bone")
        nid = entry.get("node")
        if bone and isinstance(nid, int) and 0 <= nid < len(nodes):
            name = nodes[nid].get("name")
            if name:
                out[bone] = name
    # VRM 1.0
    for bone, entry in ext.get("VRMC_vrm", {}).get("humanoid", {}).get("humanBones", {}).items():
        nid = entry.get("node") if isinstance(entry, dict) else None
        if isinstance(nid, int) and 0 <= nid < len(nodes):
            name = nodes[nid].get("name")
            if name:
                out[bone] = name
    return out or None


def _extract_vrm_original_physics(doc: Optional[dict]) -> Optional[dict]:
    """Extract original VRM 0.x (`secondaryAnimation`) or VRM 1.0 (`VRMC_springBone`) physics
    so OpenANImates can preserve them under `rig-dynamics.json` -> `original`."""
    if not doc:
        return None
    nodes = doc.get("nodes", [])
    ext = doc.get("extensions", {})

    def node_name(idx: int) -> Optional[str]:
        if isinstance(idx, int) and 0 <= idx < len(nodes):
            return nodes[idx].get("name")
        return None

    colliders: Dict[str, dict] = {}
    chains: List[dict] = []

    # VRM 0.x secondaryAnimation
    sec = ext.get("VRM", {}).get("secondaryAnimation")
    if isinstance(sec, dict):
        group_col_names: List[List[str]] = []
        for gi, cg in enumerate(sec.get("colliderGroups", [])):
            bname = node_name(cg.get("node"))
            names_in_grp: List[str] = []
            if bname:
                for ci, col in enumerate(cg.get("colliders", [])):
                    off = col.get("offset") or {}
                    pos = [
                        round(float(off.get("x", 0.0)), 4),
                        round(float(off.get("y", 0.0)), 4),
                        round(float(off.get("z", 0.0)), 4),
                    ]
                    rad = max(0.005, round(float(col.get("radius", 0.04)), 4))
                    cname = f"vrm_col_{gi}_{ci}"
                    colliders[cname] = {"bone": bname, "a": pos, "b": pos, "radius": [rad, rad]}
                    names_in_grp.append(cname)
            group_col_names.append(names_in_grp)

        for bg in sec.get("boneGroups", []):
            roots = [n for n in (node_name(i) for i in bg.get("bones", [])) if n]
            if not roots:
                continue
            stiff = max(0.05, min(2.0, float(bg.get("stiffiness", 1.0))))
            drag = max(0.05, min(0.95, float(bg.get("dragForce", 0.4))))
            grav = max(0.0, min(4.0, float(bg.get("gravityPower", 0.5))))
            col_list: List[str] = []
            for gi in bg.get("colliderGroups", []):
                if isinstance(gi, int) and 0 <= gi < len(group_col_names):
                    col_list.extend(group_col_names[gi])
            rest_root = round(min(0.92, max(0.20, 0.35 + stiff * 0.25)), 3)
            rest_tip = round(min(0.75, max(0.08, rest_root * 0.45)), 3)
            chains.append({
                "roots": roots,
                "tips": {},
                "fabric": {
                    "gravity": round(grav * 1.4, 3),
                    "damping": round(drag * 0.45, 3),
                    "restoration": [rest_root, rest_tip],
                    "limit": [14.0, 52.0],
                    "inertia": {"world": 0.85, "local": 0.85},
                    "colliders": col_list,
                },
            })

    # VRM 1.0 VRMC_springBone
    sb = ext.get("VRMC_springBone")
    if isinstance(sb, dict) and not chains:
        col_id_map: Dict[int, str] = {}
        for ci, col in enumerate(sb.get("colliders", [])):
            bname = node_name(col.get("node"))
            shape = col.get("shape") or {}
            if not bname:
                continue
            if "sphere" in shape:
                sp = shape["sphere"]
                off = [round(float(v), 4) for v in sp.get("offset", [0.0, 0.0, 0.0])[:3]]
                rad = max(0.005, round(float(sp.get("radius", 0.04)), 4))
                cname = f"vrm1_col_{ci}"
                colliders[cname] = {"bone": bname, "a": off, "b": off, "radius": [rad, rad]}
                col_id_map[ci] = cname
            elif "capsule" in shape:
                cap = shape["capsule"]
                off = [round(float(v), 4) for v in cap.get("offset", [0.0, 0.0, 0.0])[:3]]
                tail = [round(float(v), 4) for v in cap.get("tail", off)[:3]]
                rad = max(0.005, round(float(cap.get("radius", 0.04)), 4))
                cname = f"vrm1_col_{ci}"
                colliders[cname] = {"bone": bname, "a": off, "b": tail, "radius": [rad, rad]}
                col_id_map[ci] = cname

        cg_list: List[List[str]] = []
        for cg in sb.get("colliderGroups", []):
            cg_list.append([col_id_map[i] for i in cg.get("colliders", []) if i in col_id_map])

        for sp in sb.get("springs", []):
            joints = sp.get("joints", [])
            if not joints:
                continue
            rname = node_name(joints[0].get("node"))
            if not rname:
                continue
            j0 = joints[0]
            stiff = max(0.05, min(2.0, float(j0.get("stiffness", 1.0))))
            drag = max(0.05, min(0.95, float(j0.get("dragForce", 0.4))))
            grav = max(0.0, min(4.0, float(j0.get("gravityPower", 0.5))))
            col_list = []
            for gi in sp.get("colliderGroups", []):
                if isinstance(gi, int) and 0 <= gi < len(cg_list):
                    col_list.extend(cg_list[gi])
            rest_root = round(min(0.92, max(0.20, 0.35 + stiff * 0.25)), 3)
            rest_tip = round(min(0.75, max(0.08, rest_root * 0.45)), 3)
            chains.append({
                "roots": [rname],
                "tips": {},
                "fabric": {
                    "gravity": round(grav * 1.4, 3),
                    "damping": round(drag * 0.45, 3),
                    "restoration": [rest_root, rest_tip],
                    "limit": [14.0, 52.0],
                    "inertia": {"world": 0.85, "local": 0.85},
                    "colliders": col_list,
                },
            })

    return {"colliders": colliders, "chains": chains} if chains else None


def _extract_blend_wiggle_physics(arm_obj: bpy.types.Object) -> Optional[dict]:
    """Detect authored Wiggle Bones / Spring Bone properties on a Blender armature."""
    if arm_obj is None or arm_obj.pose is None:
        return None
    wiggle_bones = set()
    for pb in arm_obj.pose.bones:
        # Disabled bones retain their Wiggle settings and references in the .blend.
        wiggle = pb.get("wiggle_enable", pb.get("wiggle_head") or pb.get("wiggle_tail"))
        if wiggle or pb.get("sb_enable") or pb.get("spring_bone"):
            wiggle_bones.add(pb.name)
    if not wiggle_bones:
        return None
    # Keep only root wiggle bones (whose parent is not also a wiggle bone)
    roots = []
    for bname in sorted(wiggle_bones):
        pb = arm_obj.pose.bones.get(bname)
        if pb is not None and (pb.parent is None or pb.parent.name not in wiggle_bones):
            roots.append(bname)
    if not roots:
        return None
    return {
        "colliders": {},
        "chains": [{
            "roots": roots,
            "tips": {},
            "fabric": {
                "gravity": 1.0,
                "damping": 0.16,
                "restoration": [0.65, 0.25],
                "limit": [14.0, 48.0],
                "inertia": {"world": 0.82, "local": 0.82},
                "colliders": [],
            },
        }],
    }


def _unhide_all_collections() -> None:
    def walk(lc):
        lc.exclude = False
        lc.hide_viewport = False
        for ch in lc.children:
            walk(ch)

    walk(bpy.context.view_layer.layer_collection)
    for c in bpy.data.collections:
        for prop in ("hide_viewport", "hide_render"):
            try:
                c.driver_remove(prop)
            except Exception:
                pass
        c.hide_viewport = False
        c.hide_render = False
    for o in bpy.data.objects:
        if o.type == "MESH":
            for prop in ("hide_viewport", "hide_render"):
                try:
                    o.driver_remove(prop)
                except Exception:
                    pass
            o.hide_viewport = False
            o.hide_render = False
            try:
                o.hide_set(False)
            except Exception:
                pass
    bpy.context.view_layer.update()


def _load_source(input_path: Path) -> Tuple[Optional[Dict[str, str]], Optional[dict]]:
    ext = input_path.suffix.lower()
    vrm_map = None
    orig_phys = None
    if ext == ".blend":
        bpy.ops.wm.open_mainfile(filepath=str(input_path), load_ui=False)
    else:
        bpy.ops.wm.read_factory_settings(use_empty=True)
        if ext in (".vrm", ".glb", ".gltf"):
            if ext != ".gltf":  # Text glTF has no binary JSON chunk.
                doc = _read_glb_json(input_path)
                vrm_map = _extract_vrm_humanoid_map(doc)
                orig_phys = _extract_vrm_original_physics(doc)
            addon_utils.enable("io_scene_gltf2", default_set=False, persistent=False)
            bpy.ops.import_scene.gltf(filepath=str(input_path))
        elif ext == ".fbx":
            addon_utils.enable("io_scene_fbx", default_set=False, persistent=False)
            bpy.ops.import_scene.fbx(filepath=str(input_path))
        else:
            raise ValueError(f"Unsupported input format: {ext} (expected .blend, .vrm, .fbx, .glb, .gltf)")
    return vrm_map, orig_phys


def _make_masked_copy(obj: bpy.types.Object, masks: List[MaskModInfo]) -> Optional[bpy.types.Object]:
    """Create a temporary duplicate of `obj` with vertices hidden by `masks` deleted in Edit Mode
    (preserving all shape keys, UVs, materials and skin weights) so clothed presets never poke through."""
    if not masks or obj.type != "MESH" or obj.data is None:
        return None
    vg_indices = {vg.name: vg.index for vg in obj.vertex_groups}
    hide_verts: set = set()
    # Never delete vertices belonging to Head/Face material or weighted to neck/head bones
    protected_verts: set = set()
    head_mat_slots = {
        si for si, slot in enumerate(obj.material_slots)
        if slot.material and any(k in slot.material.name.lower() for k in ("head", "face", "eye", "mouth", "lip"))
    }
    mesh = obj.data
    if head_mat_slots and len(mesh.polygons):
        import numpy as np

        n_polys = len(mesh.polygons)
        material_indices = np.empty(n_polys, dtype=np.int32)
        mesh.polygons.foreach_get("material_index", material_indices)
        head_polys = np.isin(material_indices, list(head_mat_slots))
        if head_polys.any():
            loop_starts = np.empty(n_polys, dtype=np.int32)
            loop_totals = np.empty(n_polys, dtype=np.int32)
            loop_vertices = np.empty(len(mesh.loops), dtype=np.int32)
            mesh.polygons.foreach_get("loop_start", loop_starts)
            mesh.polygons.foreach_get("loop_total", loop_totals)
            mesh.loops.foreach_get("vertex_index", loop_vertices)

            # Mark each head polygon's half-open loop range via a prefix sum.
            head_starts = loop_starts[head_polys]
            head_ends = head_starts + loop_totals[head_polys]
            loop_deltas = np.zeros(len(loop_vertices) + 1, dtype=np.int32)
            np.add.at(loop_deltas, head_starts, 1)
            np.add.at(loop_deltas, head_ends, -1)
            head_loops = loop_deltas[:-1].cumsum(dtype=np.int32) > 0
            protected_verts.update(loop_vertices[head_loops].tolist())
    neck_head_vgs = {
        vg.index for vg in obj.vertex_groups
        if any(k in vg.name.lower() for k in ("neck", "head"))
    }
    if neck_head_vgs:
        for v in obj.data.vertices:
            if any(g.group in neck_head_vgs and g.weight > 0.1 for g in v.groups):
                protected_verts.add(v.index)

    for mk in masks:
        vgi = vg_indices.get(mk.vertex_group)
        if vgi is None:
            continue
        for v in obj.data.vertices:
            if v.index in protected_verts:
                continue
            w = 0.0
            for g in v.groups:
                if g.group == vgi:
                    w = g.weight
                    break
            in_group = w > mk.threshold
            # Mask modifier keeps vertices in group (unless inverted)
            hidden = in_group if mk.invert else (not in_group)
            if hidden:
                hide_verts.add(v.index)
    if not hide_verts or len(hide_verts) >= len(obj.data.vertices):
        return None

    tmp = obj.copy()
    tmp.data = obj.data.copy()
    bpy.context.scene.collection.objects.link(tmp)
    # Remove Mask modifiers on temporary copy so exporter sees exact geometry
    for mod in list(tmp.modifiers):
        if mod.type == "MASK":
            tmp.modifiers.remove(mod)
    bpy.ops.object.select_all(action="DESELECT")
    tmp.hide_viewport = False
    tmp.hide_render = False
    tmp.hide_set(False)
    tmp.select_set(True)
    if tmp.data.shape_keys:
        tmp.active_shape_key_index = 0
    bpy.context.view_layer.objects.active = tmp
    bpy.ops.object.mode_set(mode="EDIT")
    bpy.ops.mesh.select_all(action="DESELECT")
    bpy.ops.object.mode_set(mode="OBJECT")
    for idx in hide_verts:
        tmp.data.vertices[idx].select = True
    bpy.ops.object.mode_set(mode="EDIT")
    bpy.ops.mesh.delete(type="VERT")
    bpy.ops.object.mode_set(mode="OBJECT")
    return tmp


def _shrink_poking_skin_under_garments(
    skin_obj: bpy.types.Object,
    garment_objs: List[bpy.types.Object],
    body_sliders_meta: Optional[List[dict]] = None,
) -> bool:
    """Gently tuck any `Body` / nail vertices that poke outside opaque garments (gloves, shoes,
    shirts, panties, prosthetics) inward along the garment triangle normal on a per-outfit copy.
    Uses BVHTree triangle queries (2 passes) so coarse glove/shoe faces catch every interior poke.
    Keeps topology 100% closed (no cuff holes) and never affects `bare` or `stockings`."""
    import numpy as np
    from mathutils import Vector
    from mathutils.bvhtree import BVHTree

    if not garment_objs or len(skin_obj.data.vertices) == 0:
        return False

    slider_defaults = {
        s["name"]: float(s.get("default", 0.0))
        for s in (body_sliders_meta or ())
        if abs(float(s.get("default", 0.0))) > 1e-4
    }

    def _eval_default_local(obj: bpy.types.Object) -> np.ndarray:
        nv = len(obj.data.vertices)
        co = np.empty((nv, 3), dtype=np.float32)
        obj.data.vertices.foreach_get("co", co.ravel())
        if slider_defaults and obj.data.shape_keys:
            basis = np.empty((nv, 3), dtype=np.float32)
            obj.data.shape_keys.key_blocks[0].data.foreach_get("co", basis.ravel())
            kco = np.empty((nv, 3), dtype=np.float32)
            for kb in obj.data.shape_keys.key_blocks[1:]:
                w = slider_defaults.get(kb.name, 0.0)
                if abs(w) > 1e-4:
                    kb.data.foreach_get("co", kco.ravel())
                    co += w * (kco - basis)
        return co

    bvh_verts: List[Tuple[float, float, float]] = []
    bvh_polys: List[Tuple[int, ...]] = []
    v_off = 0
    for gobj in garment_objs:
        nv = len(gobj.data.vertices)
        if nv == 0 or len(gobj.data.polygons) == 0:
            continue
        co = _eval_default_local(gobj)
        mw = np.asarray(gobj.matrix_world, dtype=np.float32)
        wco = (co @ mw[:3, :3].T) + mw[:3, 3]
        bvh_verts.extend(map(tuple, wco.tolist()))
        for poly in gobj.data.polygons:
            bvh_polys.append(tuple(int(vi) + v_off for vi in poly.vertices))
        v_off += nv

    if not bvh_polys:
        return False
    bvh = BVHTree.FromPolygons(bvh_verts, bvh_polys, all_triangles=False)

    nsv = len(skin_obj.data.vertices)
    s_co = _eval_default_local(skin_obj)
    s_no = np.empty((nsv, 3), dtype=np.float32)
    skin_obj.data.vertices.foreach_get("normal", s_no.ravel())

    smw = np.asarray(skin_obj.matrix_world, dtype=np.float32)
    srot = smw[:3, :3]
    sinv = np.linalg.inv(srot)
    sw_co = (s_co @ srot.T) + smw[:3, 3]
    sw_no = s_no @ sinv
    sw_no /= np.maximum(np.linalg.norm(sw_no, axis=1, keepdims=True), 1e-6)

    shifts_w = np.zeros((nsv, 3), dtype=np.float32)
    moved_any = False
    for _pass in range(2):
        cur_co = sw_co + shifts_w
        pass_moved = 0
        for vi in range(nsv):
            loc, nrm, _idx, dist = bvh.find_nearest(Vector(cur_co[vi]), 0.018)
            if loc is None or nrm is None:
                continue
            gn = np.array((nrm.x, nrm.y, nrm.z), dtype=np.float32)
            if float(np.dot(sw_no[vi], gn)) <= 0.20:
                continue
            diff = cur_co[vi] - np.array((loc.x, loc.y, loc.z), dtype=np.float32)
            sd = float(np.dot(diff, gn))
            if sd > -0.0018:
                push = min(sd + 0.0038, 0.018)
                shifts_w[vi] -= gn * push
                # Cap total cumulative tuck per vertex to 22mm
                tot = float(np.linalg.norm(shifts_w[vi]))
                if tot > 0.022:
                    shifts_w[vi] *= 0.022 / tot
                pass_moved += 1
                moved_any = True
        if pass_moved == 0:
            break

    if not moved_any:
        return False

    shifts_l = shifts_w @ sinv.T
    base_co = np.empty((nsv, 3), dtype=np.float32)
    skin_obj.data.vertices.foreach_get("co", base_co.ravel())
    skin_obj.data.vertices.foreach_set("co", (base_co + shifts_l).ravel())
    if skin_obj.data.shape_keys:
        for kb in skin_obj.data.shape_keys.key_blocks:
            kco = np.empty((nsv, 3), dtype=np.float32)
            kb.data.foreach_get("co", kco.ravel())
            kb.data.foreach_set("co", (kco + shifts_l).ravel())
    skin_obj.data.update()
    return True


def parse_args() -> argparse.Namespace:
    argv = sys.argv
    if "--" in argv:
        argv = argv[argv.index("--") + 1 :]
    else:
        argv = []
    parser = argparse.ArgumentParser(description="Convert .blend/.vrm/.fbx/.glb to an OpenANI-1 avatar package.")
    parser.add_argument("input", type=Path, help="Input 3D model path (.blend, .vrm, .fbx, .glb, .gltf)")
    parser.add_argument("-o", "--output", type=Path, required=True, help="Output OpenANI-1 package directory")
    parser.add_argument("--name", type=str, default=None, help="Display name of the character")
    parser.add_argument(
        "--shader-preset",
        choices=("soft-rim", "crisp-cel"),
        default="soft-rim",
        help="Baked OpenANI-1 shader setup preset (default: soft-rim)",
    )
    parser.add_argument("--config", type=Path, default=None, help="Optional JSON/TOML override config")
    parser.add_argument(
        "--inspect",
        action="store_true",
        help="Write convert-report.json with mesh roles, masks, colliders, face bones, and validation details",
    )
    parser.add_argument(
        "--draft",
        action="store_true",
        help="Draft build for agent review: implies --inspect and writes package/report even if validation fails",
    )
    return parser.parse_args(argv)


def _count_source_normal_conflicts(mesh: bpy.types.Mesh) -> int:
    """Count original vertices with a corner normal opposed to any incident triangle."""
    mesh.calc_loop_triangles()
    corner_normals = mesh.corner_normals
    against = set()
    for tri in mesh.loop_triangles:
        face_normal = tri.normal
        for vertex, loop in zip(tri.vertices, tri.loops):
            if corner_normals[loop].vector.dot(face_normal) < 0.0:
                against.add(vertex)
    return len(against)


def _build_package(args: argparse.Namespace, staging_dir: Path) -> Tuple[Dict[str, int], Dict[str, int], dict]:
    input_path = args.input.resolve()

    # Always enable built-in glTF exporter under --factory-startup
    addon_utils.enable("io_scene_gltf2", default_set=False, persistent=False)

    cfg_path = resolve_config_path(input_path, args.config)
    cfg = load_config(cfg_path)

    vrm_map, orig_phys = _load_source(input_path)

    # IMPORTANT: Capture author's original visibility, MustardUI outfit collections,
    # and Body Mask modifiers BEFORE calling `_unhide_all_collections()`!
    author_state = capture_author_visibility()
    _unhide_all_collections()

    # Collect renderable meshes, split merged single-mesh VRM skirts/stockings, sync datablock names
    meshes = collect_renderable_meshes()
    if not meshes:
        raise RuntimeError(f"No renderable meshes found in {input_path}")
    # Keep the baseline attached to each object through splits and renames;
    # use the current names for validation after all stages have run.
    source_counts = {m: _count_source_normal_conflicts(m.data) for m in meshes}

    def inherit_split_counts(parts: List[bpy.types.Object]) -> None:
        # Both splitters return each input object immediately followed by its new parts.
        count = 0
        for part in parts:
            if part in source_counts:
                count = source_counts[part]
            else:
                source_counts[part] = count

    meshes = split_merged_vrm_mesh(meshes)
    inherit_split_counts(meshes)
    meshes = split_mixed_skirt_meshes(meshes, author_state)
    inherit_split_counts(meshes)
    sync_mesh_datablock_names(meshes)

    arm_obj = find_primary_armature(meshes)
    if arm_obj is None:
        raise RuntimeError(f"No armature found in {input_path}")

    if orig_phys is None:
        orig_phys = _extract_blend_wiggle_physics(arm_obj)

    # Classify roles & discover outfits strictly respecting author default visibility
    mesh_roles = classify_mesh_roles(meshes)
    apply_role_overrides(mesh_roles, cfg)
    outfits = discover_outfits(meshes, mesh_roles, cfg.get("outfits"), author_state)

    # Stage 1: Strip EEVEE inverted-hull outline SOLIDIFY modifiers (OpenANImates renders its own
    # outlines in `surface_gl.rs`), pre-create symmetric .L/.R vertex groups before applying MIRROR,
    # and normalize skinned mesh transforms to armature space before shape-key transfer!
    for m in meshes:
        for mod in list(m.modifiers):
            if mod.type == "SOLIDIFY":
                is_outline_mod = "outline" in mod.name.lower() or bool(getattr(mod, "use_flip_normals", False))
                if not is_outline_mod and getattr(mod, "material_offset", 0) != 0 and len(m.material_slots) > 0:
                    moff = max(0, min(len(m.material_slots) - 1, int(mod.material_offset)))
                    smat = m.material_slots[moff].material
                    if smat is not None and "outline" in smat.name.lower():
                        is_outline_mod = True
                if is_outline_mod:
                    m.modifiers.remove(mod)

    for m in meshes:
        if m.data.shape_keys is not None:
            continue
        gen_mods = []
        for mod in m.modifiers:
            if mod.type == "ARMATURE":
                break
            if mod.type in ("MIRROR", "SOLIDIFY") and mod.show_viewport:
                gen_mods.append(mod)
        if not gen_mods:
            continue
        if any(mod.type == "MIRROR" and getattr(mod, "use_mirror_vertex_groups", True) for mod in gen_mods):
            existing_vgs = {vg.name for vg in m.vertex_groups}
            for vg_name in list(existing_vgs):
                mirror_candidates = [
                    re.sub(r"\.L(\.\d+)?$", r".R\1", vg_name),
                    re.sub(r"\.R(\.\d+)?$", r".L\1", vg_name),
                    re.sub(r"_L(\.\d+)?$", r"_R\1", vg_name),
                    re.sub(r"_R(\.\d+)?$", r"_L\1", vg_name),
                ]
                for mc in mirror_candidates:
                    if mc != vg_name and mc not in existing_vgs and mc in arm_obj.data.bones:
                        m.vertex_groups.new(name=mc)
                        existing_vgs.add(mc)
        bpy.ops.object.select_all(action="DESELECT")
        m.hide_viewport = False
        m.hide_set(False)
        m.select_set(True)
        bpy.context.view_layer.objects.active = m
        for mod in gen_mods:
            try:
                bpy.ops.object.modifier_apply(modifier=mod.name)
            except Exception:
                pass

    normalize_skinned_mesh_transforms(arm_obj, meshes)

    face_mode, face_preserve_bones, face_expr_overrides = face_config(cfg)
    sw_cfg = shoulder_weights_config(cfg)

    expressions_by_mesh, body_sliders_meta = clean_shape_keys_and_map_expressions(meshes, mesh_roles, arm_obj)
    for mname, expr_map in face_expr_overrides.items():
        expressions_by_mesh.setdefault(mname, {}).update(expr_map)
    exported_mesh_names = {mname for o in outfits for mname in o.get("meshes", [])}
    humanoid_names, twists, leaf_tips, is_tpose, orphaned = normalize_skeleton(
        arm_obj,
        meshes,
        vrm_map,
        mesh_roles,
        ground_mesh_names=exported_mesh_names,
        preserve_bones=face_preserve_bones,
        face_mode=face_mode,
    )
    skin_meshes = [m for m in meshes if mesh_roles.get(m.name) == "skin"]
    # Only transfer body weights onto genuinely skin-tight layers (stockings/bodysuits/leggings).
    # NEVER overwrite authored weights on coats, jackets, shirts, or sleeves!
    tight_meshes = [
        m for m in meshes
        if mesh_roles.get(m.name) == "stockings"
        or (mesh_roles.get(m.name) == "garment" and any(w in m.name.lower() for w in ("bodysuit", "legging", "tights")))
    ]
    tight_for_transfer = [m for m in tight_meshes if m.name not in sw_cfg["skip_tight_transfer"]]
    transfer_tight_garment_weights(skin_meshes, tight_for_transfer, arm_obj)
    # Lock Shirt bust-front vertices to Body's DEF-breast.L/R weights so arm motion and breast
    # physics never pull Shirt off Body's breasts!
    weight_sync_meshes = [m for m in meshes if m.name not in sw_cfg["skip_meshes"]]
    if sw_cfg["bust_sync"]:
        sync_bust_garment_weights(skin_meshes, weight_sync_meshes, mesh_roles, arm_obj)
    if sw_cfg["layered_sync"]:
        sync_layered_garment_weights(weight_sync_meshes, mesh_roles, outfits, arm_obj)
    # Final cross-side limb weight validation AFTER all garment/bust transfers
    _fix_cross_side_limb_weights(meshes, arm_obj)
    # Only run rest-clearance push on skin-tight layers (stockings, bodysuits, leggings, tights)
    # whose skin_fit policy is `auto`, so it does not fight per-outfit masks or outer garments.
    tight_names = {m.name for m in tight_meshes if skin_fit_policy(cfg, m.name)[0] == "auto"}
    inner_obstacles = {
        m.name for m in meshes
        if any(w in m.name.lower() for w in ("mecha", "prosthetic", "cyber"))
    }
    tight_roles = {
        k: ("skin" if (v == "skin" or k in inner_obstacles) else (v if k in tight_names else "plain"))
        for k, v in mesh_roles.items()
    }
    repair_garment_rest_clearance(meshes, tight_roles, outfits)
    fix_garment_face_normals(meshes, mesh_roles)
    settle_shading_normals(meshes)

    # Stage 2: Materials, textures, UDIM flattening, pixel_budget <= 64 MiB, toon extras & surface profiles
    toon_by_mat, surface_profiles = compile_materials(meshes, mesh_roles, shader_preset=args.shader_preset)
    scene_lighting = lighting_for_preset(args.shader_preset)
    # Strip leftover mask/paint vertex color attributes AFTER albedo baking so glTF never multiplies
    # `baseColorTexture` by dark mask `COLOR_0` attributes (e.g. `NeckSeam` or `Areolae`).
    for m in meshes:
        if m.data is not None and hasattr(m.data, "color_attributes"):
            while len(m.data.color_attributes) > 0:
                m.data.color_attributes.remove(m.data.color_attributes[0])

    # Stage 3: Export outfits. Active masks are baked per-outfit via temp copies.
    for m in meshes:
        for mod in m.modifiers:
            if mod.type == "MASK":
                mod.show_viewport = False
                mod.show_render = False
    bpy.context.view_layer.update()

    mesh_by_name = {m.name: m for m in meshes}
    slug = re.sub(r"[^a-z0-9]+", "_", (args.name or input_path.stem).lower()).strip("_") or "avatar"
    exported_glbs = []
    avatar_outfits = []
    inspect_outfits = []

    for outfit in outfits:
        oid = outfit["id"]
        glb_name = f"{slug}-{oid}.glb" if len(outfits) > 1 else f"{slug}.glb"
        glb_path = staging_dir / glb_name
        raw_active_masks = outfit.get("active_masks") or {}
        has_stockings_in_outfit = any(
            mesh_roles.get(om) == "stockings" for om in outfit["meshes"]
        )
        # Strip stocking masks automatically before applying explicit config mask overrides
        # so an agent override in `cfg['masks']` always wins.
        pre_masks: Dict[str, List[MaskModInfo]] = {}
        for mname, mlist in raw_active_masks.items():
            if has_stockings_in_outfit and mesh_roles.get(mname) == "skin":
                stocking_mask_tokens = ("pantyhose", "stocking", "tights", "nylon", "hose", "sock")
                kept = [
                    mk for mk in mlist
                    if not any(
                        tok in (getattr(mk, "name", "") + " " + getattr(mk, "vertex_group", "")).lower()
                        for tok in stocking_mask_tokens
                    )
                ]
                if kept:
                    pre_masks[mname] = kept
            else:
                pre_masks[mname] = list(mlist)
        active_masks = apply_mask_overrides(oid, pre_masks, author_state.body_masks, cfg)

        temp_copies: List[Tuple[bpy.types.Object, bpy.types.Object, str, str]] = []
        selected_objs: List[bpy.types.Object] = []
        opaque_garments = [
            mesh_by_name[om]
            for om in outfit["meshes"]
            if om in mesh_by_name
            and skin_fit_policy(cfg, om)[0] == "auto"
            and (
                mesh_roles.get(om) == "garment"
                or any(tok in om.lower() for tok in ("mecha", "prosthetic", "cyber", "gauntlet"))
            )
        ]
        for mname in outfit["meshes"]:
            obj = mesh_by_name.get(mname)
            if obj is None:
                continue
            masks_for_obj = active_masks.get(mname)
            is_body_skin = mesh_roles.get(mname) == "skin"
            tmp = _make_masked_copy(obj, masks_for_obj) if masks_for_obj else None
            if is_body_skin and opaque_garments and skin_fit_policy(cfg, mname)[0] == "auto":
                if tmp is None:
                    tmp = obj.copy()
                    tmp.data = obj.data.copy()
                    bpy.context.scene.collection.objects.link(tmp)
                    for mod in list(tmp.modifiers):
                        if mod.type == "MASK":
                            tmp.modifiers.remove(mod)
                _shrink_poking_skin_under_garments(tmp, opaque_garments, body_sliders_meta)
            if tmp is not None:
                orig_obj_name = obj.name
                orig_data_name = obj.data.name
                obj.name = f"__orig_obj_{orig_obj_name}"
                obj.data.name = f"__orig_{orig_data_name}"
                tmp.name = orig_obj_name
                tmp.data.name = orig_data_name
                temp_copies.append((tmp, obj, orig_obj_name, orig_data_name))
                selected_objs.append(tmp)
                continue
            selected_objs.append(obj)

        bpy.ops.object.select_all(action="DESELECT")
        arm_obj.hide_viewport = False
        arm_obj.hide_render = False
        arm_obj.hide_set(False)
        arm_obj.select_set(True)
        for obj in selected_objs:
            obj.hide_viewport = False
            obj.hide_render = False
            obj.hide_set(False)
            obj.select_set(True)
        bpy.context.view_layer.objects.active = arm_obj
        # Mask deletion and skin tuck can invalidate the globally settled corner normals.
        if temp_copies:
            settle_shading_normals([tmp for tmp, _, _, _ in temp_copies])
        bpy.context.view_layer.update()

        bpy.ops.export_scene.gltf(
            filepath=str(glb_path),
            export_format="GLB",
            use_selection=True,
            export_def_bones=True,
            export_skins=True,
            export_morph=True,
            export_materials="EXPORT",
            export_texcoords=True,
            export_normals=True,
            export_apply=False,
            export_animations=False,
        )

        # Clean up temporary masked copies and restore original object & mesh datablock names
        for tmp, orig_obj, orig_obj_name, orig_data_name in temp_copies:
            tmp_data = tmp.data
            bpy.data.objects.remove(tmp, do_unlink=True)
            if tmp_data and tmp_data.users == 0:
                bpy.data.meshes.remove(tmp_data)
            orig_obj.name = orig_obj_name
            orig_obj.data.name = orig_data_name

        inject_openani_extras(
            glb_path,
            humanoid_names,
            mesh_roles,
            expressions_by_mesh,
            toon_by_mat,
            is_tpose,
            lighting=scene_lighting,
            body_sliders=body_sliders_meta,
        )
        repair_glb_winding(glb_path)
        exported_glbs.append(glb_path)

        entry = {
            "id": oid,
            "name": outfit["name"],
            "asset": glb_name,
        }
        for key in ("aliases", "commands", "hem", "stockings", "censor"):
            if key in outfit:
                entry[key] = outfit[key]
        avatar_outfits.append(entry)
        inspect_outfits.append({
            "id": oid,
            "name": outfit["name"],
            "asset": glb_name,
            "meshes": list(outfit["meshes"]),
            "active_masks": {
                mname: [{"name": mk.name, "vertex_group": mk.vertex_group, "invert": mk.invert} for mk in mlist]
                for mname, mlist in active_masks.items()
            },
            "hem": outfit.get("hem"),
            "stockings": bool(outfit.get("stockings", False)),
        })

    # Write avatar.json (strictly matching `src/avatar.rs` `Manifest` fields!)
    display_name = args.name or cfg.get("name") or f"{input_path.stem} (OpenANI)"
    base_alias = display_name.split("(")[0].strip()
    aliases = [a for a in dict.fromkeys([base_alias, display_name]) if a]
    avatar_json = {
        "format": "openanimates-avatar/1",
        "asset": avatar_outfits[0]["asset"],
        "wardrobe": {
            "name": display_name,
            "aliases": aliases,
            "default": avatar_outfits[0]["id"],
            "outfits": avatar_outfits,
        },
    }
    (staging_dir / "avatar.json").write_text(json.dumps(avatar_json, ensure_ascii=False, indent=2), "utf-8")
    (staging_dir / ".openani-converted").write_text("openanimates-converter/1\n", "utf-8")
    if surface_profiles:
        (staging_dir / "surface.json").write_text(json.dumps(surface_profiles, ensure_ascii=False, indent=2), "utf-8")

    # Stage 4: Synthesize rig-dynamics.json (including preserved `original` physics if present)
    bone_renames = dict(arm_obj.get("_openani_bone_renames", {})) if "_openani_bone_renames" in arm_obj else {}
    dynamics = build_rig_dynamics(
        exported_glbs,
        mesh_roles,
        twists,
        leaf_tips,
        original_physics=orig_phys,
        skirt_companions=author_state.skirt_companions,
        bone_renames=bone_renames,
        cfg=cfg,
    )
    (staging_dir / "rig-dynamics.json").write_text(json.dumps(dynamics, ensure_ascii=False, indent=2), "utf-8")

    head_bone = arm_obj.data.bones.get("head")
    head_children = sorted(
        b.name for b in arm_obj.data.bones
        if b.parent is not None and head_bone is not None and (
            b.parent == head_bone or (b.parent.parent == head_bone)
        )
    )
    inspect_meta = {
        "source": str(input_path),
        "config_used": str(cfg_path) if cfg_path is not None else None,
        "is_tpose": bool(is_tpose),
        "meshes": {
            m.name: {
                "role": mesh_roles.get(m.name, "plain"),
                "verts": len(m.data.vertices),
                "polys": len(m.data.polygons),
                "shape_keys": len(m.data.shape_keys.key_blocks) if m.data.shape_keys else 0,
                "mask_modifiers": [
                    {
                        "name": mk.name,
                        "vertex_group": mk.vertex_group,
                        "invert": mk.invert,
                        "default_active": mk.default_active,
                    }
                    for mk in author_state.body_masks.get(m.name, [])
                ],
            }
            for m in meshes
        },
        "outfits": inspect_outfits,
        "face": {
            "mode": face_mode,
            "expressions": expressions_by_mesh,
            "head_child_bones": head_children,
        },
        "colliders": dynamics.get("colliders", {}),
        "chains": [
            {
                "kind": ch.get("kind"),
                "roots": ch.get("roots", []),
                "sewn": bool(ch.get("sewn", False)),
            }
            for ch in dynamics.get("chains", [])
        ],
    }
    return orphaned, {m.name: source_counts[m] for m in meshes}, inspect_meta


def _publish_package(staging_dir: Path, out_dir: Path, report_json: str) -> None:
    def owned(path: Path) -> bool:
        return (
            path.name.endswith(".glb")
            or path.name in {
                "avatar.json",
                "surface.json",
                "rig-dynamics.json",
                "convert-report.json",
                ".openani-converted",
            }
        ) and (path.is_symlink() or path.is_file())

    staged = [path for path in staging_dir.iterdir() if owned(path)]
    backup = staging_dir / ".previous"
    backup.mkdir()
    saved = []
    installed = []
    created = False
    try:
        if not out_dir.is_dir():
            out_dir.mkdir()
            created = True
        # Keep the output directory and unrelated entries in place. Save old
        # package files (including stale ones) until publication succeeds.
        for path in out_dir.iterdir():
            if owned(path):
                path.rename(backup / path.name)
                saved.append(path)
        for path in staged:
            dest = out_dir / path.name
            if dest.exists() or dest.is_symlink():
                raise FileExistsError(f"Cannot replace non-package entry: {dest}")
            path.replace(dest)
            installed.append(dest)
        print("OPENANI_CONVERT_OK", report_json, flush=True)
        shutil.rmtree(staging_dir)
    except BaseException:
        for path in reversed(installed):
            path.unlink()
        for path in reversed(saved):
            (backup / path.name).rename(path)
        if created:
            out_dir.rmdir()
        raise


def main() -> None:
    staging_dir = None
    try:
        try:
            args = parse_args()
            out_dir = args.output.resolve()
            if out_dir == out_dir.parent:
                raise ValueError(f"Output directory has no sibling location for staging: {out_dir}")
            out_dir.parent.mkdir(parents=True, exist_ok=True)
            prefix = f".{out_dir.name}.staging-"
            for leftover in out_dir.parent.iterdir():
                if leftover.name.startswith(prefix) and not leftover.is_symlink() and leftover.is_dir():
                    shutil.rmtree(leftover)
            staging_dir = Path(tempfile.mkdtemp(prefix=prefix, dir=out_dir.parent))

            orphaned, source_normal_conflicts, inspect_meta = _build_package(args, staging_dir)
            draft = bool(args.draft)
            inspect = bool(args.inspect or draft)
            # Stage 5: Strict self-validation before publication (non-fatal in --draft mode).
            report = validate_package(
                staging_dir,
                orphaned,
                source_normal_conflicts=source_normal_conflicts,
                allow_failures=draft,
            )
            if inspect:
                inspect_meta["draft"] = draft
                inspect_meta["validation"] = report
                (staging_dir / "convert-report.json").write_text(
                    json.dumps(inspect_meta, ensure_ascii=False, indent=2),
                    "utf-8",
                )
            _publish_package(staging_dir, out_dir, json.dumps(report, ensure_ascii=False))
        finally:
            if staging_dir is not None and staging_dir.exists():
                shutil.rmtree(staging_dir)
    except (Exception, KeyboardInterrupt, SystemExit) as exc:
        if isinstance(exc, SystemExit) and exc.code == 0 and staging_dir is None:
            raise  # argparse --help
        traceback.print_exc()
        reason = " ".join(str(exc).splitlines()) or type(exc).__name__
        print("OPENANI_CONVERT_FAILED", reason, file=sys.stderr, flush=True)
        sys.exit(1)


if __name__ == "__main__":
    main()
