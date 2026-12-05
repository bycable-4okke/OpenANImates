"""Stage 3: Author visibility snapshot, mesh name sync, single-mesh splitting, role classification, and outfit discovery."""
from __future__ import annotations

import re
from dataclasses import dataclass, field
from typing import Dict, List, Optional, Set, Tuple

import bmesh
import bpy
import numpy as np

WIDGET_PREFIXES = ("WGT-", "WGT.", "CS_", "cs_", "PROPERTIES", "Collider", "COLLIDER", "Cage", "CAGE")

SKIRT_TOKENS = ("skirt", "dress", "hakama", "pleat", "kilt", "юбк", "плать", "スカート", "裙")
STOCKING_TOKENS = ("pantyhose", "stocking", "tights", "nylon", "thighhigh", "socks", "legging", "чул", "колгот", "タイツ", "ストッキング", "袜")
HAIR_TOKENS = ("hair", "bang", "ponytail", "twintail", "braid", "ahoge", "fringe", "волос", "髪", "髮", "毛")
SKIN_TOKENS = ("body", "skin", "face", "head", "legs", "arms", "torso", "nails", "fingernail", "toenail", "eye", "cornea", "iris", "sclera", "eyeball", "ear", "lash", "brow", "mouth", "teeth", "tongue", "тело", "кож", "肌", "顔", "颜")
GARMENT_TOKENS = ("coat", "shirt", "jacket", "vest", "hoodie", "sweater", "top", "blouse", "glove", "shoe", "boot", "heel", "sleeve", "collar", "tie", "ribbon", "bow", "belt", "strap", "suspend", "harness", "corset", "waistband", "cuff", "tab", "flap", "wing", "pin", "headgear", "cape", "cloak", "pant", "short", "bra", "underwear", "lingerie", "bikini", "swim", "mecha", "plate", "spike", "armor", "cloth", "outfit", "suit", "apron", "scarf", "hat", "cap")
STRICT_GARMENT_TOKENS = ("strap", "suspend", "harness", "belt", "corset", "waistband", "pant", "short", "shirt", "blouse", "top", "glove", "shoe", "boot", "heel", "scarf", "wing", "pin", "headgear")
PROP_COLLECTION_TOKENS = ("weapon", "weapons", "prop", "props", "sword", "gun", "katana", "scissor")
NSFW_AUX_TOKENS = ("penis", "cock", "dick", "futa", "balls", "dildo", "cum", "semen", "liquid", "tears", "sweat", "droplet", "censor", "pubic")


@dataclass
class MaskModInfo:
    name: str
    vertex_group: str
    invert: bool
    threshold: float
    default_active: bool


@dataclass
class AuthorSceneState:
    """Snapshot of author's original viewport/render visibility, MustardUI outfit collections,
    and active Mask modifiers taken BEFORE `_unhide_all_collections()`."""
    mesh_visible: Dict[str, bool] = field(default_factory=dict)
    excluded_collections: Set[str] = field(default_factory=set)
    outfit_collections: Dict[str, List[str]] = field(default_factory=dict)
    default_outfit_collection: Optional[str] = None
    body_masks: Dict[str, List[MaskModInfo]] = field(default_factory=dict)
    # Companion belt/corset meshes separated from mixed-material skirt meshes (`parent_skirt -> [companion_meshes]`)
    skirt_companions: Dict[str, List[str]] = field(default_factory=dict)


def capture_author_visibility() -> AuthorSceneState:
    """Capture original visibility, collection hierarchy (including MustardUI Outfits),
    and Mask modifiers BEFORE any collection/object unhide happens."""
    state = AuthorSceneState()

    # 1. Walk view_layer.layer_collection to compute effective visibility of every collection
    col_visible: Dict[str, bool] = {}

    def walk_lc(lc, parent_vis: bool) -> None:
        c = lc.collection
        is_vis = parent_vis and (not lc.exclude) and (not lc.hide_viewport) and (not c.hide_viewport) and (not c.hide_render)
        col_visible[c.name] = is_vis
        if not is_vis:
            state.excluded_collections.add(c.name)
        for ch in lc.children:
            walk_lc(ch, is_vis)

    walk_lc(bpy.context.view_layer.layer_collection, True)

    # 2. Record effective visibility per mesh object
    for obj in bpy.data.objects:
        if obj.type != "MESH":
            continue
        in_vis_col = any(col_visible.get(c.name, True) for c in obj.users_collection) if obj.users_collection else True
        try:
            eye_hidden = obj.hide_get()
        except Exception:
            eye_hidden = False
        state.mesh_visible[obj.name] = in_vis_col and (not obj.hide_viewport) and (not obj.hide_render) and (not eye_hidden)

        # Record Mask modifiers on body/skin meshes, plus MustardUI `MASK_*` vertex groups
        # that are driven dynamically without static Blender MASK modifiers.
        masks: List[MaskModInfo] = []
        seen_mask_vgs: Set[str] = set()
        for mod in obj.modifiers:
            if mod.type == "MASK" and getattr(mod, "vertex_group", ""):
                seen_mask_vgs.add(mod.vertex_group)
                masks.append(MaskModInfo(
                    name=mod.name,
                    vertex_group=mod.vertex_group,
                    invert=bool(getattr(mod, "invert_vertex_group", False)),
                    threshold=float(getattr(mod, "threshold", 0.5)),
                    default_active=bool(mod.show_viewport or mod.show_render),
                ))
        if not masks and _role_from_name(obj.name) == "skin":
            for vg in obj.vertex_groups:
                vlow = vg.name.lower()
                if vg.name not in seen_mask_vgs and (vlow.startswith("mask_") or vlow.endswith("mask")):
                    seen_mask_vgs.add(vg.name)
                    masks.append(MaskModInfo(
                        name=vg.name,
                        vertex_group=vg.name,
                        invert=True,
                        threshold=0.5,
                        default_active=False,
                    ))
        if masks:
            state.body_masks[obj.name] = masks

    # 3. Detect MustardUI / nested Outfits collections (mutually exclusive wardrobe sub-collections).
    # Exclude slot-variant containers (e.g. "Pantyhose Variants [DISABLE COLLECTION TO REMOVE]", "Skirt Variants")
    # so their alternatives swap cleanly per slot rather than piling two stockings/skirts into one outfit.
    def is_variant_container(cname: str) -> bool:
        clow = cname.lower()
        return "variant" in clow or "disable collection" in clow

    outfit_parent_names = ("outfits", "outfit", "wardrobe", "clothes", "clothing", "costumes", "sets", "presets", "skins", "наряды", "одежда", "костюмы")
    for col in bpy.data.collections:
        low = col.name.lower()
        # Direct sub-collections of an "Outfits" container collection (including e.g. "Outfits [MustardUI]" or "Character - Outfits")
        if any(tok in low for tok in outfit_parent_names) and not is_variant_container(col.name):
            for sub in col.children:
                if is_variant_container(sub.name):
                    continue
                sub_meshes = [o.name for o in sub.all_objects if o.type == "MESH" and not o.name.startswith(WIDGET_PREFIXES)]
                if sub_meshes:
                    state.outfit_collections[sub.name] = sub_meshes
                    if any(state.mesh_visible.get(n, False) for n in sub_meshes) and state.default_outfit_collection is None:
                        state.default_outfit_collection = sub.name

    # If no explicit "Outfits" parent collection exists, detect sibling outfit collections
    # either at scene root or inside a character wrapper collection (e.g. "Ryko Matoi"),
    # ONLY when there are >= 2 distinct garment collections.
    if len(state.outfit_collections) < 2:
        state.outfit_collections.clear()
        state.default_outfit_collection = None
        skip_top = ("body", "base", "character", "rig", "armature", "hair", "face", "head", "mesh", "meshes", "light", "camera", "scene", "collection", "collider", "widget", "prop", "weapon")

        def _collect_sibling_outfits(parent_col: bpy.types.Collection) -> Dict[str, List[str]]:
            cands: Dict[str, List[str]] = {}
            for sub in parent_col.children:
                slow = sub.name.lower()
                if is_variant_container(sub.name) or any(tok in slow for tok in skip_top):
                    continue
                all_sub = [
                    o.name for o in sub.all_objects
                    if o.type == "MESH" and not o.name.startswith(WIDGET_PREFIXES)
                ]
                # Keep all members of object-hidden inactive MustardUI outfit collections, while
                # respecting author-hidden optional toggles (e.g. hidden scarf) in the active default.
                vis_sub = [n for n in all_sub if state.mesh_visible.get(n, False)]
                sub_meshes = vis_sub if vis_sub else all_sub
                if sub_meshes and any(_role_from_name(n) in ("garment", "skirt", "stockings") for n in sub_meshes):
                    cands[sub.name] = sub_meshes
            return cands

        top_candidates = _collect_sibling_outfits(bpy.context.scene.collection)
        if len(top_candidates) < 2:
            for pcol in bpy.data.collections:
                if is_variant_container(pcol.name):
                    continue
                nested = _collect_sibling_outfits(pcol)
                if len(nested) >= 2:
                    top_candidates = nested
                    break
        if len(top_candidates) >= 2:
            for cname, sub_meshes in top_candidates.items():
                state.outfit_collections[cname] = sub_meshes
                if any(state.mesh_visible.get(n, False) for n in sub_meshes) and state.default_outfit_collection is None:
                    state.default_outfit_collection = cname

    # Also inspect MustardUI_RigSettings custom properties on armatures/scenes if present
    for obj in bpy.data.objects:
        if obj.type != "ARMATURE":
            continue
        rig_settings = obj.get("MustardUI_RigSettings") or (obj.data.get("MustardUI_RigSettings") if obj.data else None)
        if not isinstance(rig_settings, (dict,)) and not hasattr(rig_settings, "keys"):
            continue
        outfits_prop = rig_settings.get("outfits_collections") if hasattr(rig_settings, "get") else None
        if outfits_prop:
            for item in outfits_prop:
                col_ref = item.get("collection") if hasattr(item, "get") else None
                if isinstance(col_ref, bpy.types.Collection) and not is_variant_container(col_ref.name):
                    sub_meshes = [o.name for o in col_ref.all_objects if o.type == "MESH" and not o.name.startswith(WIDGET_PREFIXES)]
                    if sub_meshes and col_ref.name not in state.outfit_collections:
                        state.outfit_collections[col_ref.name] = sub_meshes
                        if any(state.mesh_visible.get(n, False) for n in sub_meshes) and state.default_outfit_collection is None:
                            state.default_outfit_collection = col_ref.name

    return state


def collect_renderable_meshes() -> List[bpy.types.Object]:
    """Return all real character/garment mesh objects, excluding widgets, cages, bone shapes,
    stowed unrigged weapon props, and driver-collapsed zero-scale meshes."""
    bone_shapes: Set[str] = set()
    has_armature = False
    for arm in bpy.data.objects:
        if arm.type == "ARMATURE":
            has_armature = True
            if arm.pose:
                for pb in arm.pose.bones:
                    if pb.custom_shape is not None:
                        bone_shapes.add(pb.custom_shape.name)
    out: List[bpy.types.Object] = []
    for o in bpy.data.objects:
        if o.type != "MESH" or o.data is None or len(o.data.vertices) == 0:
            continue
        if o.name.startswith(WIDGET_PREFIXES) or o.name in ("Circle",) or o.name in bone_shapes:
            continue
        # Skip meshes collapsed to zero volume on any axis by rig/MustardUI visibility drivers
        if min(abs(float(o.scale.x)), abs(float(o.scale.y)), abs(float(o.scale.z))) < 1e-3:
            continue
        col_names = {c.name.lower() for c in o.users_collection}
        if "shapes" in col_names or "widgets" in col_names or "wgt" in col_names or "gltf_not_exported" in col_names:
            continue
        if any(any(tok in cn for tok in PROP_COLLECTION_TOKENS) for cn in col_names):
            has_arm_mod = any(mod.type == "ARMATURE" and mod.object is not None for mod in o.modifiers)
            if not has_arm_mod and (o.parent is None or o.parent.type != "ARMATURE"):
                continue
        if has_armature and o.parent is None and not any(mod.type == "ARMATURE" and mod.object is not None for mod in o.modifiers):
            # Unparented, unrigged static scene props/text banners are not part of the avatar rig
            if len(o.vertex_groups) == 0 or any(tok in o.name.lower() for tok in ("blade", "katana", "sword", "weapon", "click", "prop")):
                continue
        out.append(o)
    return out


def sync_mesh_datablock_names(meshes: List[bpy.types.Object]) -> None:
    """Ensure every exported GLB `meshes[i].name` matches its logical Blender object name."""
    used_names: Set[str] = set()
    for o in meshes:
        if o.data.users > 1:
            o.data = o.data.copy()
        target = o.name
        if target in used_names:
            idx = 1
            while f"{target}_{idx}" in used_names:
                idx += 1
            target = f"{target}_{idx}"
        o.data.name = target
        used_names.add(target)


def _role_from_name(name: str) -> Optional[str]:
    low = name.lower()
    if any(t in low for t in HAIR_TOKENS):
        return "hair"
    if any(t in low for t in STOCKING_TOKENS):
        return "stockings"
    if any(t in low for t in STRICT_GARMENT_TOKENS) and not any(t in low for t in ("skirt", "dress", "hakama", "pleat", "kilt")):
        return "garment"
    # Rigid accessories can inherit the skirt's name without belonging to its cloth mesh.
    if any(t in low for t in ("strap", "suspend", "holster", "pouch", "harness", "belt", "corset", "waistband")):
        return "garment"
    if any(t in low for t in SKIRT_TOKENS):
        return "skirt"
    if any(t in low for t in SKIN_TOKENS):
        return "skin"
    if any(t in low for t in GARMENT_TOKENS):
        return "garment"
    return None


def _is_nsfw_aux(name: str) -> bool:
    low = name.lower()
    return any(t in low for t in NSFW_AUX_TOKENS)


def _polygon_material_indices(mesh: bpy.types.Mesh) -> np.ndarray:
    indices = np.empty(len(mesh.polygons), dtype=np.int32)
    if indices.size:
        mesh.polygons.foreach_get("material_index", indices)
    return indices


def _split_material_buckets(
    obj: bpy.types.Object,
    material_indices: np.ndarray,
    slots_by_suffix: Dict[str, Set[int]],
) -> List[bpy.types.Object]:
    """Separate only explicitly bucketed faces, leaving the remainder on the source object."""
    buckets = {}
    for suffix, slots in slots_by_suffix.items():
        face_indices = np.flatnonzero(np.isin(material_indices, tuple(slots)))
        if face_indices.size:
            buckets[suffix] = face_indices
    if not buckets:
        return []

    bpy.ops.object.select_all(action="DESELECT")
    obj.hide_viewport = False
    obj.hide_set(False)
    obj.select_set(True)
    if obj.data.shape_keys:
        obj.active_shape_key_index = 0
    bpy.context.view_layer.objects.active = obj

    created: List[bpy.types.Object] = []
    bpy.ops.object.mode_set(mode="EDIT")
    try:
        bm = bmesh.from_edit_mesh(obj.data)
        bm.faces.ensure_lookup_table()
        # Resolve indices before the first separation. Subsequent separations remove
        # faces from this BMesh but don't invalidate handles to the remaining faces.
        faces_by_suffix = {
            suffix: [bm.faces[int(i)] for i in indices]
            for suffix, indices in buckets.items()
        }
        for suffix in buckets:
            bpy.ops.mesh.select_all(action="DESELECT")
            for face in faces_by_suffix.pop(suffix):
                face.select_set(True)
            # Select by face, not vertex: nearby body (including head/neck) faces
            # stay on the source even when they share vertices with a split bucket.
            before = set(bpy.data.objects)
            bpy.ops.mesh.separate(type="SELECTED")
            for part in bpy.data.objects:
                if part not in before and part.type == "MESH":
                    part.name = f"{obj.name}_{suffix}"
                    part.data.name = part.name
                    created.append(part)
    finally:
        bpy.ops.object.mode_set(mode="OBJECT")
    return created


def split_merged_vrm_mesh(meshes: List[bpy.types.Object]) -> List[bpy.types.Object]:
    """Split skirt, stockings, and hair materials from merged VRM/FBX meshes."""
    if len(meshes) > 2:
        return meshes
    result: List[bpy.types.Object] = []
    for m in meshes:
        result.append(m)
        if len(m.material_slots) < 2:
            continue
        slots_by_role: Dict[str, Set[int]] = {}
        for idx, slot in enumerate(m.material_slots):
            if slot.material is not None:
                role = _role_from_name(slot.material.name)
                if role in ("skirt", "stockings", "hair"):
                    slots_by_role.setdefault(role, set()).add(idx)
        if slots_by_role:
            result.extend(_split_material_buckets(
                m, _polygon_material_indices(m.data),
                {role.capitalize(): slots_by_role[role] for role in sorted(slots_by_role)},
            ))
    return result


def _world_zs(elements, attribute: str, z_row) -> np.ndarray:
    coords = np.empty((len(elements), 3), dtype=np.float32)
    if len(coords):
        elements.foreach_get(attribute, coords.ravel())
    x, y, z, offset = np.asarray(z_row, dtype=np.float32)
    return x * coords[:, 0] + y * coords[:, 1] + z * coords[:, 2] + offset


def split_mixed_skirt_meshes(
    meshes: List[bpy.types.Object],
    author_state: Optional[AuthorSceneState] = None,
) -> List[bpy.types.Object]:
    """When a skirt object merges a rigid upper corset/belt material (e.g. `体2`) with the actual
    pleated skirt material (`裙` / `skirt`), split the non-skirt polygons into `{name}_Belt`
    (`role = garment`) so the corset stays rigid on the torso and the skirt becomes a clean
    single-primitive cloth mesh with exact vertex paint in `rig-dynamics.json`."""
    result: List[bpy.types.Object] = []
    for m in meshes:
        result.append(m)
        if _role_from_name(m.name) != "skirt" or len(m.material_slots) < 2:
            continue
        material_indices = _polygon_material_indices(m.data)
        used_slots = np.unique(material_indices).tolist()
        if len(used_slots) < 2:
            continue
        skirt_slots: Set[int] = set()
        other_slots: Set[int] = set()
        for sidx in used_slots:
            if sidx < len(m.material_slots) and m.material_slots[sidx].material is not None:
                mat_name = m.material_slots[sidx].material.name
                if "outline" in mat_name.lower():
                    continue
                if _role_from_name(mat_name) == "skirt":
                    skirt_slots.add(sidx)
                else:
                    other_slots.add(sidx)
        if not skirt_slots or not other_slots:
            continue

        # Only split non-skirt slots into `_Belt` if their polygons sit in the upper waist band
        # (top 45% of the skirt Z range); bottom hem lace/trim/frill MUST stay part of the skirt!
        z_row = m.matrix_world[2]
        all_zs = _world_zs(m.data.vertices, "co", z_row)
        if all_zs.size:
            z_min, z_max = float(all_zs.min()), float(all_zs.max())
            z_cut = z_min + (z_max - z_min) * 0.55
            center_zs = _world_zs(m.data.polygons, "center", z_row)
            belt_slots: Set[int] = set()
            for sidx in other_slots:
                poly_zs = center_zs[material_indices == sidx].tolist()
                if poly_zs and (sum(poly_zs) / len(poly_zs)) >= z_cut:
                    belt_slots.add(sidx)
            other_slots = belt_slots
        if not other_slots:
            continue

        companions = _split_material_buckets(m, material_indices, {"Belt": other_slots})
        if author_state is not None and companions:
            author_state.skirt_companions[m.name] = [part.name for part in companions]
            if m.name in author_state.mesh_visible:
                for part in companions:
                    author_state.mesh_visible[part.name] = author_state.mesh_visible[m.name]
        result.extend(companions)
    return result


def classify_mesh_roles(meshes: List[bpy.types.Object]) -> Dict[str, str]:
    """Assign OpenANI-1 `role` (`skirt`, `stockings`, `skin`, `hair`, `garment`, or `plain`) per mesh."""
    roles: Dict[str, str] = {}
    for m in meshes:
        if m.name.endswith("_Belt"):
            roles[m.name] = "garment"
            continue
        role = _role_from_name(m.name)
        if role is None:
            for slot in m.material_slots:
                if slot.material is not None:
                    role = _role_from_name(slot.material.name)
                    if role is not None:
                        break
        roles[m.name] = role or "plain"
    return roles


SLOT_SYNONYM_GROUPS = (
    frozenset({"shoe", "shoes", "boot", "boots", "heel", "heels", "foot", "feet", "sandal", "sandals", "sneaker", "sneakers", "footwear"}),
    frozenset({"mecha", "prosthetic", "cyber"}),
    frozenset({"glove", "gloves", "gauntlet", "mitt"}),
    frozenset({"coat", "jacket", "cape", "cloak", "haori"}),
    frozenset({"shirt", "top", "blouse", "vest", "bra"}),
    frozenset({"skirt", "skirts", "dress", "hakama"}),
    frozenset({"pantyhose", "stocking", "stockings", "tights", "nylon"}),
)


def _active_masks_for_preset(
    preset_meshes: List[str],
    author_state: Optional[AuthorSceneState],
    is_bare: bool,
) -> Dict[str, List[MaskModInfo]]:
    """Choose which Body / Stockings Mask modifiers stay active for a given outfit preset."""
    if author_state is None or not author_state.body_masks:
        return {}
    preset_set = set(preset_meshes)
    out: Dict[str, List[MaskModInfo]] = {}
    for target_mesh, masks in author_state.body_masks.items():
        if target_mesh not in preset_set:
            continue
        other_low = [n.lower() for n in preset_meshes if n != target_mesh]
        other_words = {w for n in other_low for w in re.split(r"[^a-z0-9]+", n) if w}
        active: List[MaskModInfo] = []
        for mk in masks:
            raw_str = f"{mk.name} {mk.vertex_group}".lower()
            # Split camelCase (`HeelsMask` -> `heels mask`, `MechaArmMask` -> `mecha arm mask`)
            camel_split = re.sub(r"([a-z])([A-Z])", r"\1 \2", f"{mk.name} {mk.vertex_group}").lower()
            tokens = [
                t
                for t in re.split(r"[^a-z0-9]+", f"{raw_str} {camel_split}")
                if len(t) >= 3 and t not in ("mask", "body", "hide", "mesh", "outfit", "group", "fingernails", "hair")
            ]
            # If a MustardUI mask is scoped to a specific outfit style (e.g. `MASK_BikiniTop`,
            # `MASK_Pajama_Top`), only activate it when a mesh of that style is in the preset.
            style_qualifiers = ("default", "school", "kisaragi", "bikini", "pajama", "pyjama", "swim", "bunny", "maid", "yukata", "kimono", "senketsu", "tracksuit")
            req_styles = [st for st in style_qualifiers if st in tokens]
            if req_styles and not any(any(st in m for m in other_low) for st in req_styles):
                continue
            matched_slot = False
            slot_present = False
            for grp in SLOT_SYNONYM_GROUPS:
                if any(tok in grp for tok in tokens):
                    matched_slot = True
                    if any(w in grp for w in other_words) or any(any(g in m for g in grp) for m in other_low):
                        slot_present = True
                        break
            if matched_slot:
                if slot_present:
                    active.append(mk)
            elif tokens:
                if any(any(tok in m for m in other_low) for tok in tokens):
                    active.append(mk)
            elif mk.default_active and not is_bare:
                active.append(mk)
        if active:
            out[target_mesh] = active
    return out


def discover_outfits(
    meshes: List[bpy.types.Object],
    mesh_roles: Dict[str, str],
    config_outfits: Optional[List[dict]] = None,
    author_state: Optional[AuthorSceneState] = None,
) -> List[dict]:
    """Build clean, non-overlapping outfit presets respecting the author's default visibility,
    mutually exclusive outfit collections (MustardUI / Outfits), and garment slot variants."""
    by_name = {m.name: m for m in meshes}

    # Explicit user config override
    if config_outfits:
        out = []
        for entry in config_outfits:
            mnames = [n for n in entry.get("meshes", []) if n in by_name]
            if not mnames:
                continue
            item = dict(entry)
            item["meshes"] = mnames
            item["active_masks"] = _active_masks_for_preset(mnames, author_state, bool(item.get("censor")))
            out.append(item)
        if out:
            return out

    def is_author_visible(m: bpy.types.Object) -> bool:
        if author_state is not None and m.name in author_state.mesh_visible:
            return author_state.mesh_visible[m.name]
        return not m.hide_viewport and not m.hide_render

    # Filter out hidden NSFW auxiliary meshes from automatic wardrobe presets
    usable_meshes = [m for m in meshes if is_author_visible(m) or not _is_nsfw_aux(m.name)]
    visible_meshes = [m for m in usable_meshes if is_author_visible(m)]
    hidden_meshes = [m for m in usable_meshes if not is_author_visible(m)]

    # Fallback if everything was hidden in source file
    if not visible_meshes:
        visible_meshes = list(usable_meshes)
        hidden_meshes = []

    # Base body & hair meshes (always part of the character regardless of outfit)
    outfit_col_mesh_set: Set[str] = set()
    if author_state is not None:
        for mlist in author_state.outfit_collections.values():
            outfit_col_mesh_set.update(mlist)

    def is_base_mesh(m: bpy.types.Object) -> bool:
        if m.name in outfit_col_mesh_set:
            return False
        role = mesh_roles.get(m.name, "plain")
        if role in ("skin", "hair"):
            return True
        # Prosthetic/cyber limbs placed directly in the character's base `Meshes` collection
        # (and NOT in an `Outfit`/`Variants` collection) belong to the character's body across all presets.
        cols = {c.name.lower() for c in m.users_collection}
        in_base_col = any(c in ("meshes", "body", "character", "base") for c in cols)
        in_outfit_col = any(
            any(k in c for k in ("outfit", "wardrobe", "cloth", "variant", "skirt", "pantyhose"))
            for c in cols
        )
        return in_base_col and not in_outfit_col

    base_visible = [m for m in visible_meshes if is_base_mesh(m)]
    base_all = list(base_visible)
    for m in hidden_meshes:
        if "toenail" in m.name.lower() and m not in base_all:
            base_all.append(m)

    def base_for(has_shoes: bool) -> List[str]:
        res = []
        for m in base_all:
            if has_shoes and "toenail" in m.name.lower():
                continue
            res.append(m.name)
        return res

    # Separate visible garments from base
    default_meshes = [m.name for m in visible_meshes]
    default_garments = [m for m in visible_meshes if not is_base_mesh(m)]

    # Single-outfit model (no hidden variants, no multiple outfit collections, and no separate garments)
    has_multi_collections = author_state is not None and len(author_state.outfit_collections) >= 2
    if not default_garments and not hidden_meshes and not has_multi_collections:
        has_skirt = any(mesh_roles.get(n) == "skirt" for n in default_meshes)
        has_stockings = any(mesh_roles.get(n) == "stockings" for n in default_meshes)
        entry: dict = {
            "id": "default",
            "name": "Стандартный",
            "aliases": ["default", "стандарт"],
            "meshes": default_meshes,
            "active_masks": _active_masks_for_preset(default_meshes, author_state, False),
        }
        if has_skirt:
            entry["hem"] = ["left", "center", "right"]
        if has_stockings:
            entry["stockings"] = True
        return [entry]

    presets: List[dict] = []
    used_ids: Set[str] = set()
    used_aliases: Set[str] = set()

    def add_preset(pid: str, title: str, mnames: List[str], aliases=None, commands=None, censor=False, is_bare=False):
        seen: Set[str] = set()
        clean = [n for n in mnames if n in by_name and not (n in seen or seen.add(n))]
        if not clean:
            return
        # Skip duplicate presets with identical mesh set
        clean_set = frozenset(clean)
        for existing in presets:
            if frozenset(existing["meshes"]) == clean_set:
                return
        uid = pid
        idx = 2
        while uid in used_ids:
            uid = f"{pid}_{idx}"
            idx += 1
        used_ids.add(uid)
        used_aliases.add(uid.lower())
        used_aliases.add(title.strip().lower())
        entry = {
            "id": uid,
            "name": title,
            "meshes": clean,
            "active_masks": _active_masks_for_preset(clean, author_state, is_bare),
        }
        if aliases:
            deduped = []
            for a in aliases:
                al = a.strip()
                key = al.lower()
                if al and key not in used_aliases:
                    used_aliases.add(key)
                    deduped.append(al)
            if deduped:
                entry["aliases"] = deduped
        if commands:
            entry["commands"] = commands
        if any(mesh_roles.get(n) == "skirt" for n in clean):
            entry["hem"] = ["left", "center", "right"]
        if any(mesh_roles.get(n) == "stockings" for n in clean):
            entry["stockings"] = True
        if censor:
            entry["censor"] = True
        presets.append(entry)

    # 1. Default preset: STRICTLY the meshes visible by author default (zero hidden layers stacked on top!)
    add_preset("default", "Стандартный", default_meshes, aliases=["default", "стандарт"])

    # 2. Mutually exclusive outfit collections (e.g. MustardUI Outfits sub-collections)
    hidden_hairs = [m for m in hidden_meshes if mesh_roles.get(m.name) == "hair"]
    default_hair_names = {m.name for m in base_all if mesh_roles.get(m.name) == "hair"}
    if has_multi_collections and author_state is not None:
        for col_name, col_meshes in author_state.outfit_collections.items():
            if col_name == author_state.default_outfit_collection:
                continue
            valid_col_meshes = [n for n in col_meshes if n in by_name and not _is_nsfw_aux(n)]
            if not valid_col_meshes:
                continue
            has_shoes = any("shoe" in n.lower() or "boot" in n.lower() or "heel" in n.lower() for n in valid_col_meshes)
            slug = re.sub(r"[^a-z0-9]+", "_", col_name.lower()).strip("_") or "outfit"
            col_words = [w for w in re.split(r"[^a-z0-9]+", col_name.lower()) if w and w not in ("hair", "outfit", "wardrobe")]
            matched_hair = None
            best_score = (0, 0)
            for hm in hidden_hairs:
                hm_words = [w for w in re.split(r"[^a-z0-9]+", hm.name.lower()) if w and w not in ("hair", "outfit", "wardrobe")]
                if hm_words and all(w in col_words for w in hm_words):
                    score = (1 if hm_words == col_words else 0, len(set(hm_words)))
                    if score > best_score:
                        best_score = score
                        matched_hair = hm.name
            preset_base = base_for(has_shoes)
            if matched_hair:
                preset_base = [n for n in preset_base if n not in default_hair_names] + [matched_hair]
            add_preset(slug, col_name, preset_base + valid_col_meshes, aliases=[slug, col_name.lower()])

    # 3. Alternate slot variants from hidden meshes (swap out the default mesh of the same role, never stack!)
    companions_map = author_state.skirt_companions if author_state is not None else {}
    default_skirts = [m.name for m in visible_meshes if mesh_roles.get(m.name) == "skirt"]
    default_skirt_all = list(default_skirts)
    for sk in default_skirts:
        default_skirt_all.extend(companions_map.get(sk, []))
    default_stockings = [m.name for m in visible_meshes if mesh_roles.get(m.name) == "stockings"]
    all_companion_set = {c for clist in companions_map.values() for c in clist}

    for m in hidden_meshes:
        if m.name in outfit_col_mesh_set or m.name in all_companion_set or "toenail" in m.name.lower():
            continue
        role = mesh_roles.get(m.name, "plain")
        if role == "skirt":
            slug = re.sub(r"[^a-z0-9]+", "_", m.name.lower()).strip("_") or "alt_skirt"
            alt_list = [n for n in default_meshes if n not in default_skirt_all] + [m.name] + companions_map.get(m.name, [])
            title = "Короткая юбка" if "short" in m.name.lower() else m.name
            add_preset(slug, title, alt_list, aliases=[slug, title.lower()])
        elif role == "stockings":
            slug = re.sub(r"[^a-z0-9]+", "_", m.name.lower()).strip("_") or "alt_stockings"
            alt_list = [n for n in default_meshes if n not in default_stockings] + [m.name]
            title = "Рваные колготки" if "torn" in m.name.lower() else m.name
            add_preset(slug, title, alt_list, aliases=[slug, title.lower()])

    # 4. Coat-off variant if a Coat/Jacket is worn in default
    coats = [m.name for m in default_garments if any(k in m.name.lower() for k in ("coat", "jacket", "cape", "cloak"))]
    if coats:
        coat_set = set(coats)
        add_preset("no_coat", "Без плаща", [n for n in default_meshes if n not in coat_set], aliases=["без плаща", "рубашка"])

    # 5. Stockings-only variant (if default has stockings and separate base body exists)
    if default_stockings and base_visible:
        add_preset(
            "pantyhose_only",
            "Только колготки",
            base_for(False) + default_stockings,
            aliases=["только колготки"],
            censor=True,
        )

    # 6. Base bare body preset (all garments & body masks removed)
    if default_garments and base_visible:
        add_preset(
            "bare",
            "Без одежды",
            base_for(False),
            aliases=["без одежды", "базовый"],
            commands=["разденься полностью", "сними всю одежду"],
            censor=True,
            is_bare=True,
        )

    return presets
