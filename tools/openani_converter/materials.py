"""Stage 2: Recursive texture extraction, UDIM flattening, pixel_budget enforcement, and OpenANI-1 toon/lighting compiler."""
from __future__ import annotations

import tempfile
from pathlib import Path
from typing import Dict, List, Optional, Set, Tuple

import numpy as np

try:
    import bpy
except ImportError:  # Allow standalone Python tools (e.g. validate_package) to import constants without Blender
    bpy = None  # type: ignore[assignment]

# Strict RGBA byte budget per GLB (matches `validate_package` 64 MiB cap; `src/desktop/rig.rs` allows 64M pixels = 256 MiB).
MAX_PIXEL_BUDGET_BYTES = 64 * 1024 * 1024

JUNK_IMAGE_TOKENS = (
    "raindrop", "displacement", "disp", "defaultnormal", "wet", "sweat",
    "droplet", "celulitis", "pores", "cum", "dick", "toon0", "s2.png",
    "noise", "micro", "rough", "metal", "spec", "mask", "ao", "lightmap",
    "shadow", "sss", "detail", "height",
)

NORMAL_TOKENS = ("normal", "_nrm", "_n.", "norm")

SOFT_RIM_LIGHTING = {
    "direction": [0.413, 0.549, 0.727],
    "color": [1.0, 0.988, 0.973],
    "intensity": 1.0,
    "additionalIntensity": 0.0,
    "ambient": [0.180, 0.226, 0.307],
    "space": "world",
    "style": {
        "baseGain": 1.04,
        "additionalGain": 0.0,
        "additionalTint": [1.0, 1.0, 1.0],
        "shadowStrength": 1.35,
        "shadowTint": [0.857, 0.825, 1.0],
        "rimGain": 1.85,
        "rimTint": [0.880, 0.816, 1.0],
        "rimMask": 0.434,
        "outlineWidth": 1.40,
        "bloom": {
            "threshold": 0.88,
            "intensity": 0.75,
            "tint": [1.0, 0.86, 0.74],
            "iterations": 5,
            "saturationBoost": 1.0,
        },
    },
    "selfShadow": {
        "viewDirection": [0.212, 0.574, 0.791],
        "radius": 4.0,
    },
}

DEFAULT_OPENANI_LIGHTING = SOFT_RIM_LIGHTING

CRISP_CEL_LIGHTING = {
    "direction": [0.413, 0.549, 0.727],
    "color": [1.0, 0.992, 0.985],
    "intensity": 0.98,
    "additionalIntensity": 0.0,
    "ambient": [0.20, 0.22, 0.28],
    "space": "world",
    "style": {
        "baseGain": 1.02,
        "additionalGain": 0.0,
        "additionalTint": [1.0, 1.0, 1.0],
        "shadowStrength": 1.25,
        "shadowTint": [0.88, 0.89, 0.98],
        "rimGain": 1.15,
        "rimTint": [0.94, 0.95, 1.0],
        "rimMask": 0.40,
        "outlineWidth": 1.10,
        "bloom": {
            "threshold": 0.93,
            "intensity": 0.28,
            "tint": [1.0, 0.95, 0.90],
            "iterations": 4,
            "saturationBoost": 1.0,
        },
    },
    "selfShadow": {
        "viewDirection": [0.212, 0.574, 0.791],
        "radius": 2.8,
    },
}


def lighting_for_preset(preset: str = "soft-rim") -> dict:
    """Return scene lighting dictionary for `soft-rim` (default) or `crisp-cel`."""
    if (preset or "soft-rim").lower() in ("crisp-cel", "crisp_cel"):
        return CRISP_CEL_LIGHTING
    return SOFT_RIM_LIGHTING


def _walk_socket_for_images(
    socket,
    visited: Set[int],
    found_images: List[bpy.types.Image],
    found_color: List[Tuple[float, float, float, float]],
    depth: int = 0,
) -> None:
    """Recursively trace upstream shader nodes from an input socket to find base color textures & colors."""
    if socket is None or depth > 14:
        return
    if not socket.is_linked:
        if socket.type == "RGBA":
            c = tuple(float(v) for v in socket.default_value[:4])
            node = getattr(socket, "node", None)
            ntype = getattr(node, "type", "")
            sname = socket.name.lower()
            # Keep intentional dark/black colors on BSDF Base Color / RGB sockets; ignore black only on Emission/misc defaults
            if ntype in ("BSDF_PRINCIPLED", "BSDF_DIFFUSE", "BSDF_TOON") and sname in ("base color", "color"):
                found_color.append(c)
            elif sum(c[:3]) > 0.02:
                found_color.append(c)
        return
    for link in socket.links:
        node = link.from_node
        if node is None:
            continue
        nid = node.as_pointer()
        if nid in visited:
            continue
        visited.add(nid)
        if node.type == "TEX_IMAGE" and node.image is not None:
            found_images.append(node.image)
            continue
        if node.type == "GROUP" and node.node_tree is not None:
            # Trace inside the node group from the matching group output socket
            out_name = link.from_socket.name
            group_outs = [n for n in node.node_tree.nodes if n.type == "GROUP_OUTPUT"]
            for go in group_outs:
                inp = go.inputs.get(out_name) or (go.inputs[0] if go.inputs else None)
                if inp is not None:
                    _walk_socket_for_images(inp, visited, found_images, found_color, depth + 1)
            # Also trace group's own Color/Base Color/Diffuse inputs on the outer group node
            for inp in node.inputs:
                ilow = inp.name.lower()
                if any(k in ilow for k in ("color", "base", "diffuse", "albedo", "tex", "col")) and not any(
                    k in ilow for k in ("normal", "rough", "metal", "spec", "shadow", "rim", "wet", "cum", "sweat")
                ):
                    _walk_socket_for_images(inp, visited, found_images, found_color, depth + 1)
            continue
        if node.type == "GROUP_INPUT":
            continue
        # For Mix/Shader/BSDF/HueSat/Gamma/BrightContrast nodes, walk color-carrying inputs
        for inp in node.inputs:
            ilow = inp.name.lower()
            if node.type in ("BSDF_PRINCIPLED", "BSDF_DIFFUSE", "EMISSION", "BSDF_TOON"):
                if ilow not in ("base color", "color", "surface"):
                    continue
            elif node.type == "MIX_SHADER":
                if inp.type != "SHADER":
                    continue
            elif any(k in ilow for k in ("fac", "factor", "normal", "rough", "metal", "spec", "alpha", "wet", "cum", "sweat")):
                continue
            _walk_socket_for_images(inp, visited, found_images, found_color, depth + 1)


def _flatten_udim_image(img, cache, atlas_layout):
    """Keep the original UDIM grid in one texture. The diffuse sampler applies its UV transform."""
    if img.name in cache:
        return cache[img.name]
    if img.source != "TILED":
        return img

    tiles = list(img.tiles)
    cells = [((t.number - 1001) % 10, (t.number - 1001) // 10) for t in tiles]
    left, bottom = map(min, zip(*cells))
    cols = max(x for x, _ in cells) - left + 1
    rows = max(y for _, y in cells) - bottom + 1
    width = max(t.size[0] for t in tiles)
    height = max(t.size[1] for t in tiles)
    if not width or not height:
        raise ValueError(f"{img.name}: missing UDIM image data")
    ratio = min(1., 4096 / max(cols * width, rows * height))
    width, height = max(1, int(width * ratio)), max(1, int(height * ratio))
    pixels = np.zeros((rows * height, cols * width, 4), dtype=np.float32)
    packed = {p.tile_number: p for p in img.packed_files}
    with tempfile.TemporaryDirectory() as tmp:
        for tile, (x, y) in zip(tiles, cells):
            part = packed.get(tile.number)
            if part:
                path = Path(tmp) / f"{tile.number}{Path(part.filepath).suffix}"
                path.write_bytes(part.packed_file.data)
            else:
                filename = bpy.path.abspath(img.filepath, library=img.library)
                path = Path(filename.replace("<UDIM>", str(tile.number)).replace("<UVTILE>", f"u{x+1}_v{y+1}"))
            source = bpy.data.images.load(str(path), check_existing=False)
            try:
                source.colorspace_settings.name = img.colorspace_settings.name
                source.scale(width, height)
                rgba = np.empty(width * height * 4, dtype=np.float32)
                source.pixels.foreach_get(rgba)
                u, v = (x - left) * width, (y - bottom) * height
                pixels[v:v+height, u:u+width] = rgba.reshape(height, width, 4)
            finally:
                bpy.data.images.remove(source)
    atlas = bpy.data.images.new(f"{img.name}_atlas", width=cols * width, height=rows * height, alpha=True)
    atlas.colorspace_settings.name = img.colorspace_settings.name
    atlas.pixels.foreach_set(pixels.ravel())
    atlas.update()
    atlas.pack()
    atlas_layout[atlas.name] = (left, bottom, cols, rows)
    cache[img.name] = atlas
    return atlas


def _is_valid_diffuse(img: bpy.types.Image) -> bool:
    if img is None:
        return False
    if img.source != "TILED" and (img.size[0] == 0 or img.size[1] == 0):
        return False
    low = img.name.lower()
    if any(tok in low for tok in JUNK_IMAGE_TOKENS):
        return False
    if any(tok in low for tok in NORMAL_TOKENS):
        return False
    return True


def _material_uses_image_alpha(tree, seen: Optional[Set[int]] = None) -> bool:
    """Return True only if the authored Blender shader graph actually wires an Image Texture's
    `Alpha` output or uses a `BSDF_TRANSPARENT` node (prevents DirectX DDS specular-in-alpha
    textures from turning opaque hair/face-features/clothes into swiss-cheese cutouts)."""
    if tree is None:
        return False
    if seen is None:
        seen = set()
    ptr = tree.as_pointer()
    if ptr in seen:
        return False
    seen.add(ptr)
    for node in tree.nodes:
        if node.type == "BSDF_TRANSPARENT":
            return True
        if node.type == "TEX_IMAGE":
            alpha_out = node.outputs.get("Alpha")
            if alpha_out is not None and alpha_out.is_linked:
                return True
        elif node.type == "GROUP" and node.node_tree is not None:
            if _material_uses_image_alpha(node.node_tree, seen):
                return True
    return False


def _has_bakeable_skin_shader(mat: bpy.types.Material) -> bool:
    """Return True if `mat`'s active Surface output resolves (directly or through ShaderNodeGroups)
    to a Principled/Diffuse BSDF with a linked Base Color/Color input."""
    if mat is None or not mat.use_nodes or mat.node_tree is None:
        return False

    def _check_socket(sock, seen: Set[int]) -> bool:
        if sock is None or not sock.is_linked:
            return False
        node = sock.links[0].from_node
        if node is None:
            return False
        nid = node.as_pointer()
        if nid in seen:
            return False
        seen.add(nid)
        if node.type in ("BSDF_PRINCIPLED", "BSDF_DIFFUSE", "BSDF_TOON"):
            col_in = node.inputs.get("Base Color") or node.inputs.get("Color")
            return bool(col_in is not None and col_in.is_linked)
        if node.type == "GROUP" and node.node_tree is not None:
            out_name = sock.links[0].from_socket.name
            for go in node.node_tree.nodes:
                if go.type == "GROUP_OUTPUT":
                    gin = go.inputs.get(out_name) or (go.inputs[0] if go.inputs else None)
                    if _check_socket(gin, seen):
                        return True
        return False

    outputs = [n for n in mat.node_tree.nodes if n.type == "OUTPUT_MATERIAL"]
    surface = next((n for n in outputs if n.is_active_output), outputs[0] if outputs else None)
    return _check_socket(surface.inputs.get("Surface") if surface else None, set())


def _skin_has_color_modifiers(tree, seen: Optional[Set[int]] = None) -> bool:
    """Return True if a skin material transforms texture albedo via Mix/HueSat/Curves/Gamma/Groups."""
    if tree is None:
        return False
    if seen is None:
        seen = set()
    ptr = tree.as_pointer()
    if ptr in seen:
        return False
    seen.add(ptr)
    for node in tree.nodes:
        if node.type in ("MIX", "MIX_RGB", "HUE_SAT", "CURVE_RGB", "GAMMA", "BRIGHTCONTRAST"):
            return True
        if node.type == "GROUP" and node.node_tree is not None:
            if _skin_has_color_modifiers(node.node_tree, seen):
                return True
    return False


def _rewire_surface_to_albedo_emission(tree, surface_sock, temp_trees: list) -> bool:
    """Rewire `surface_sock` (top-level or inside cloned ShaderNodeGroups) so Cycles `EMIT` bake
    outputs the exact evaluated Base Color of the inner Principled/Diffuse BSDF while keeping
    all outer Group Input parameter connections intact."""
    if surface_sock is None or not surface_sock.is_linked:
        return False
    link = surface_sock.links[0]
    shader = link.from_node
    out_sock_name = link.from_socket.name
    if shader is None:
        return False

    def _strip_mmd_toon(nt):
        for mix in list(nt.nodes):
            if mix.type != "MIX" or mix.blend_type != "MULTIPLY":
                continue
            ab = [i for i in mix.inputs if i.enabled and i.name in ("A", "B") and i.is_linked]
            if len(ab) == 2 and ab[1].links[0].from_node.name == "mmd_toon_tex":
                for lk in list(next(o for o in mix.outputs if o.enabled).links):
                    nt.links.new(ab[0].links[0].from_socket, lk.to_socket)

    if shader.type in ("BSDF_PRINCIPLED", "BSDF_DIFFUSE", "BSDF_TOON"):
        col_in = shader.inputs.get("Base Color") or shader.inputs.get("Color")
        if col_in is None or not col_in.is_linked:
            return False
        albedo = col_in.links[0].from_socket
        _strip_mmd_toon(tree)
        emission = tree.nodes.new("ShaderNodeEmission")
        tree.links.new(albedo, emission.inputs["Color"])
        tree.links.new(emission.outputs[0], surface_sock)
        return True

    if shader.type == "GROUP" and shader.node_tree is not None:
        cloned = shader.node_tree.copy()
        temp_trees.append(cloned)
        shader.node_tree = cloned
        group_outs = [n for n in cloned.nodes if n.type == "GROUP_OUTPUT"]
        go = next((n for n in group_outs if getattr(n, "is_active_output", True)), group_outs[0] if group_outs else None)
        if go is None:
            return False
        gin = go.inputs.get(out_sock_name) or (go.inputs[0] if go.inputs else None)
        return _rewire_surface_to_albedo_emission(cloned, gin, temp_trees)

    return False


def _paint_layers(tree):
    """Named vertex colours used by the authored skin shader, including nested groups."""
    layers = set()
    for node in tree.nodes:
        if node.type == "VERTEX_COLOR" and node.layer_name:
            layers.add(node.layer_name)
        elif node.type == "GROUP" and node.node_tree:
            layers.update(_paint_layers(node.node_tree))
    return layers


def _point_in_uv_poly(px: float, py: float, poly) -> bool:
    inside = False
    n = len(poly)
    j = n - 1
    for i in range(n):
        xi, yi = poly[i]
        xj, yj = poly[j]
        if ((yi > py) != (yj > py)) and (px < (xj - xi) * (py - yi) / ((yj - yi) or 1e-12) + xi):
            inside = not inside
        j = i
    return inside


def _uv_polys_overlap(a, b) -> bool:
    """Two UV polygons share area. Meeting along an edge or at a corner does not count."""
    def inset(poly):
        cx = sum(p[0] for p in poly) / len(poly)
        cy = sum(p[1] for p in poly) / len(poly)
        return [(x + (cx - x) * 0.02, y + (cy - y) * 0.02) for x, y in poly]

    if any(_point_in_uv_poly(x, y, b) for x, y in inset(a)) or any(_point_in_uv_poly(x, y, a) for x, y in inset(b)):
        return True

    def side(p, q, r):
        return (q[0] - p[0]) * (r[1] - p[1]) - (q[1] - p[1]) * (r[0] - p[0])

    for i in range(len(a)):
        p, q = a[i], a[i - 1]
        for j in range(len(b)):
            r, s = b[j], b[j - 1]
            if side(p, q, r) * side(p, q, s) < 0 and side(r, s, p) * side(r, s, q) < 0:
                return True
    return False


def _uv_overwriters(bm, uv_name: Optional[str] = None) -> list:
    """Faces whose UVs lie stretched over properly unwrapped skin they are not part of.

    Skin added to join two models (a neck bridge, a cap on a limb end) is often left without
    an unwrap of its own and coloured by vertex paint alone: one edge keeps the UVs of the
    opening, the other lands inside an unrelated island. Such a face covers far more texture
    per metre than the surface it lies over and is not its neighbour on the mesh. Stacked or
    mirrored islands have the same density and are not reported."""
    uv_layer = (bm.loops.layers.uv.get(uv_name) if uv_name else None) or bm.loops.layers.uv.active
    faces = list(bm.faces)
    if uv_layer is None or len(faces) < 16:
        return []
    polys = []
    scale = np.zeros(len(faces), dtype=np.float64)
    for idx, f in enumerate(faces):
        loops = list(f.loops)
        poly = [(l[uv_layer].uv.x, l[uv_layer].uv.y) for l in loops]
        polys.append(poly)
        for i, loop in enumerate(loops):
            length = (loop.vert.co - loops[i - 1].vert.co).length
            if length > 1e-6:
                du, dv = poly[i][0] - poly[i - 1][0], poly[i][1] - poly[i - 1][1]
                scale[idx] = max(scale[idx], (du * du + dv * dv) ** 0.5 / length)
    used = scale[scale > 0]
    if len(used) < 16:
        return []
    stretch = scale / float(np.median(used))
    suspects = [i for i in np.flatnonzero(stretch > 1.45)]
    if not suspects:
        return []

    lo = np.array([[min(p[0] for p in poly), min(p[1] for p in poly)] for poly in polys])
    hi = np.array([[max(p[0] for p in poly), max(p[1] for p in poly)] for poly in polys])
    origin = lo.min(axis=0)
    cell = max(float((hi.max(axis=0) - origin).max()) / 96.0, 1e-6)
    grid = {}
    for idx in range(len(faces)):
        x0, y0 = ((lo[idx] - origin) / cell).astype(int)
        x1, y1 = ((hi[idx] - origin) / cell).astype(int)
        for x in range(x0, x1 + 1):
            for y in range(y0, y1 + 1):
                grid.setdefault((x, y), []).append(idx)
    verts = [frozenset(v.index for v in f.verts) for f in faces]
    centers = np.array([tuple(f.calc_center_median()) for f in faces], dtype=np.float64)
    min_abs_x = np.array([min(abs(v.co.x) for v in f.verts) for f in faces], dtype=np.float64)

    drop = []
    for i in suspects:
        x0, y0 = ((lo[i] - origin) / cell).astype(int)
        x1, y1 = ((hi[i] - origin) / cell).astype(int)
        seen = set()
        for x in range(x0, x1 + 1):
            for y in range(y0, y1 + 1):
                seen.update(grid.get((x, y), ()))
        is_centerline = abs(centers[i, 0]) < 0.006 or min_abs_x[i] < 0.0015
        for j in seen:
            if j == i or stretch[j] <= 0 or verts[i] & verts[j]:
                continue
            dist_3d = float(np.linalg.norm(centers[i] - centers[j]))
            # Protect narrow nose/lip centerline faces only against nearby 3D partners;
            # still catch 3D-distant neck-bridge rings landing over chest skin (15 cm away).
            if is_centerline and dist_3d < 0.03:
                continue
            # Ignore true X=0 symmetry-mirror pairs (opposite X, matching Y and Z).
            if (
                abs(centers[i, 0] + centers[j, 0]) < 0.025
                and abs(centers[i, 1] - centers[j, 1]) < 0.025
                and abs(centers[i, 2] - centers[j, 2]) < 0.025
            ):
                continue
            # High-confidence ratio (2.0x) for nearby faces, or 1.35x for 3D-distant overlaps (>3cm).
            min_ratio = 1.35 if dist_3d > 0.03 else 2.0
            if stretch[i] < stretch[j] * min_ratio:
                continue
            if _uv_polys_overlap(polys[i], polys[j]):
                drop.append(faces[i])
                break
    return drop


def _free_uv_cells(coords, starts, counts, moved, layout, density):
    """Unused texture space for the `moved` polygons, which need texels of their own.

    Returns the lower-left corner of one square cell per moved polygon and the cell side,
    in UV units, or None when the texture has no room. The block is taken as close to the
    rest of the surface as possible so a cropped bake stays small."""
    step, pitch, inner, clear = 8, 32, 24, 16
    left, bottom, cols, rows = layout
    size = np.maximum((np.array((cols, rows)) * density).astype(int), 1)
    pixels = (coords - (left, bottom)) * density
    grid = np.zeros((size[1] // step + 1, size[0] // step + 1), dtype=bool)
    kept = np.zeros(len(coords), dtype=bool)
    for poly in np.flatnonzero(~moved):
        loops = slice(starts[poly], starts[poly] + counts[poly])
        kept[loops] = True
        x0, y0 = np.floor((pixels[loops].min(axis=0) - clear) / step).astype(int)
        x1, y1 = np.floor((pixels[loops].max(axis=0) + clear) / step).astype(int)
        if x1 >= 0 and y1 >= 0:
            grid[max(y0, 0):y1 + 1, max(x0, 0):x1 + 1] = True
    count = int(moved.sum())
    side = int(np.ceil(np.sqrt(count)))
    need = (side * pitch + 2 * clear) // step + 1
    ny, nx = size[1] // step - need + 1, size[0] // step - need + 1
    if ny <= 0 or nx <= 0 or not kept.any():
        return None
    total = np.zeros((grid.shape[0] + 1, grid.shape[1] + 1), dtype=np.int64)
    total[1:, 1:] = grid.cumsum(axis=0).cumsum(axis=1)
    busy = (total[need:need + ny, need:need + nx] - total[:ny, need:need + nx]
            - total[need:need + ny, :nx] + total[:ny, :nx])
    free = np.argwhere(busy == 0)[:, ::-1]
    if not len(free):
        return None
    centre = np.median(pixels[kept], axis=0)
    best = free[np.argmin((((free + need * 0.5) * step - centre) ** 2).sum(axis=1))]
    slots = np.array([(k % side, k // side) for k in range(count)])
    corners = best * step + clear + slots * pitch + (pitch - inner) * 0.5
    return corners / density + (left, bottom), inner / density


def _bake_skin_color(obj, mat, color_image, layout):
    """Bake the authored albedo, including the paint interpolated across material seams.

    Faces whose UVs lie over other skin are given texture space of their own, on `obj` too.
    Returns the image, the UV rectangle it covers (the UDIM grid, or the part of the source
    texture this material's faces occupy when that is well under half of it) and the polygons
    of `obj` left out of the bake because the texture had no room for them."""
    import bmesh

    scene = bpy.data.scenes.new("OpenANI albedo bake")
    scene.render.engine = "CYCLES"
    scene.cycles.samples = 1
    scene.cycles.device = "CPU"
    scene.render.threads_mode = "AUTO"
    mesh = obj.data.copy()
    piece = bpy.data.objects.new("OpenANI albedo surface", mesh)
    scene.collection.objects.link(piece)
    source = mat.copy()
    temp_trees = []
    render_uv_name = next((layer.name for layer in mesh.uv_layers if layer.active_render), None)
    try:
        bm = bmesh.new()
        try:
            bm.from_mesh(mesh)
            polygon = bm.faces.layers.int.new("OpenANI polygon")
            overlaid = bm.faces.layers.int.new("OpenANI overlaid")
            for f in bm.faces:
                f[polygon] = f.index
            slots = {i for i, slot in enumerate(obj.material_slots) if slot.material == mat}
            bmesh.ops.delete(bm, geom=[f for f in bm.faces if f.material_index not in slots], context="FACES")
            for f in _uv_overwriters(bm, render_uv_name):
                f[overlaid] = 1
            for f in bm.faces:
                f.material_index = 0
            bm.to_mesh(mesh)
        finally:
            bm.free()
        mesh.materials.clear()
        mesh.materials.append(source)
        original_uv = next(layer for layer in mesh.uv_layers if layer.active_render)
        uv_name = original_uv.name
        coords = np.empty((len(mesh.loops), 2), dtype=np.float32)
        original_uv.uv.foreach_get("vector", coords.ravel())
        w, h = color_image.size
        ratio = min(1., (4096 if layout else 2048) / max(w, h))
        skipped = set()
        moved = np.empty(len(mesh.polygons), dtype=np.int32)
        mesh.attributes["OpenANI overlaid"].data.foreach_get("value", moved)
        moved = moved.astype(bool)
        if moved.any():
            starts = np.empty(len(mesh.polygons), dtype=np.int32)
            counts = np.empty(len(mesh.polygons), dtype=np.int32)
            origin = np.empty(len(mesh.polygons), dtype=np.int32)
            mesh.polygons.foreach_get("loop_start", starts)
            mesh.polygons.foreach_get("loop_total", counts)
            mesh.attributes["OpenANI polygon"].data.foreach_get("value", origin)
            whole = layout or (0, 0, 1, 1)
            cells = _free_uv_cells(coords, starts, counts, moved, whole,
                                   np.array((w, h)) * ratio / whole[2:])
            shown = next(layer for layer in obj.data.uv_layers if layer.active_render)
            for slot, poly in enumerate(np.flatnonzero(moved)):
                loops = range(starts[poly], starts[poly] + counts[poly])
                if cells is None:
                    # No texels to give: a zero-area target keeps it from painting over its neighbours.
                    coords[loops.start:loops.stop] = coords[loops.start]
                    skipped.add(int(origin[poly]))
                    continue
                n = len(loops)
                if n <= 4:
                    unit = np.array(((0., 0.), (1., 0.), (1., 1.), (0., 1.))[:n])
                else:
                    turn = np.arange(n) * (2. * np.pi / n)
                    unit = 0.5 + 0.5 * np.stack((np.cos(turn), np.sin(turn)), axis=1)
                coords[loops.start:loops.stop] = cells[0][slot] + unit * cells[1]
                for loop, target in zip(obj.data.polygons[origin[poly]].loop_indices, coords[loops.start:loops.stop]):
                    shown.uv[loop].vector = target
        if not layout and len(coords) and coords.min() >= 0. and coords.max() <= 1.:
            # A few faces on a shared texture need only their own corner of it, with room
            # for the bake margin and the filter footprint.
            pad = 16. / (np.array((w, h)) * ratio)
            low = np.maximum(coords.min(axis=0) - pad, 0.)
            high = np.minimum(coords.max(axis=0) + pad, 1.)
            if np.prod(high - low) < 0.5:
                layout = (float(low[0]), float(low[1]), float(high[0] - low[0]), float(high[1] - low[1]))
                w, h = w * layout[2], h * layout[3]
        left, bottom, cols, rows = layout or (0, 0, 1, 1)
        coords -= (left, bottom)
        coords /= (cols, rows)
        # Deduplicate mirrored/stacked UV faces (e.g. symmetric anime faces) on the temporary bake
        # UV layer so Cycles EMIT rasterizes each texel exactly once without symmetry-seam races.
        if len(mesh.polygons) >= 16:
            p_starts = np.empty(len(mesh.polygons), dtype=np.int32)
            p_counts = np.empty(len(mesh.polygons), dtype=np.int32)
            p_centers = np.empty((len(mesh.polygons), 3), dtype=np.float32)
            mesh.polygons.foreach_get("loop_start", p_starts)
            mesh.polygons.foreach_get("loop_total", p_counts)
            mesh.polygons.foreach_get("center", p_centers.ravel())
            pos_idx = np.flatnonzero(p_centers[:, 0] >= -1e-4)
            neg_idx = np.flatnonzero(p_centers[:, 0] < -1e-4)
            if len(pos_idx) and len(neg_idx):
                grid_res = 128
                pos_cells = {}
                for pi in pos_idx:
                    s, c = int(p_starts[pi]), int(p_counts[pi])
                    uvp = coords[s:s + c]
                    u0, v0 = np.floor(uvp.min(axis=0) * grid_res).astype(int)
                    u1, v1 = np.floor(uvp.max(axis=0) * grid_res).astype(int)
                    for gx in range(u0, u1 + 1):
                        for gy in range(v0, v1 + 1):
                            pos_cells.setdefault((gx, gy), []).append(pi)
                pos_uv_centers = {}
                for pi in pos_idx:
                    s, c = int(p_starts[pi]), int(p_counts[pi])
                    pos_uv_centers[int(pi)] = coords[s:s + c].mean(axis=0)
                for ni in neg_idx:
                    s, c = int(p_starts[ni]), int(p_counts[ni])
                    uvn = coords[s:s + c]
                    uv_mid = uvn.mean(axis=0)
                    gx, gy = int(np.floor(uv_mid[0] * grid_res)), int(np.floor(uv_mid[1] * grid_res))
                    cands = pos_cells.get((gx, gy))
                    if not cands:
                        continue
                    nc = p_centers[ni]
                    for pi in cands:
                        pc = p_centers[pi]
                        if (
                            abs(pc[0] + nc[0]) < 0.02
                            and abs(pc[1] - nc[1]) < 0.02
                            and abs(pc[2] - nc[2]) < 0.02
                            and float(np.linalg.norm(pos_uv_centers[int(pi)] - uv_mid)) < 0.025
                        ):
                            coords[s:s + c, 0] += 2.0
                            break
        dest_uv = mesh.uv_layers.new(name="OpenANI bake")
        dest_uv.uv.foreach_set("vector", coords.ravel())
        mesh.uv_layers[uv_name].active_render = True
        tree = source.node_tree
        outputs = [n for n in tree.nodes if n.type == "OUTPUT_MATERIAL"]
        output = next((n for n in outputs if n.is_active_output), outputs[0] if outputs else None)
        if output is None or not _rewire_surface_to_albedo_emission(tree, output.inputs.get("Surface"), temp_trees):
            raise RuntimeError(f"Could not locate bakeable Base Color shader in {mat.name}")
        baked = bpy.data.images.new(mat.name + " albedo", max(1, int(w*ratio)), max(1, int(h*ratio)), alpha=True)
        # Clear to transparent so baked texels get alpha=1.0 and unbaked background stays alpha=0.0
        baked.pixels.foreach_set(np.zeros(baked.size[0] * baked.size[1] * 4, dtype=np.float32))
        image_node = tree.nodes.new("ShaderNodeTexImage")
        image_node.image = baked
        tree.nodes.active = image_node
        with bpy.context.temp_override(scene=scene, view_layer=scene.view_layers[0], active_object=piece,
                                       object=piece, selected_objects=[piece], selected_editable_objects=[piece]):
            scene.view_layers[0].objects.active = piece
            piece.select_set(True, view_layer=scene.view_layers[0])
            if "FINISHED" not in bpy.ops.object.bake(type="EMIT", uv_layer=dest_uv.name, margin=0, use_clear=False):
                raise RuntimeError(f"Could not bake the skin colour of {mat.name}")
        # Fill 100% of unbaked & partial-coverage fringe pixels with nearest fully-opaque baked texel
        # (Jump Flood / Voronoi) so premultiplied border pixels (alpha < 0.99) never form a 1px dark seam.
        bw, bh = baked.size[0], baked.size[1]
        if bw > 1 and bh > 1:
            px = np.empty(bw * bh * 4, dtype=np.float32)
            baked.pixels.foreach_get(px)
            px = px.reshape(bh, bw, 4)
            valid = px[:, :, 3] >= 0.99
            if not valid.any():
                valid = px[:, :, 3] > 0.5
            if valid.any() and not valid.all():
                ys, xs = np.indices((bh, bw), dtype=np.int32)
                ny = np.where(valid, ys, -1)
                nx = np.where(valid, xs, -1)
                step = 1
                while step < max(bh, bw):
                    step <<= 1
                step >>= 1
                while step >= 1:
                    best_d2 = np.where(
                        ny >= 0,
                        (ny - ys).astype(np.int64) ** 2 + (nx - xs).astype(np.int64) ** 2,
                        (1 << 60),
                    )
                    for dy in (-step, 0, step):
                        y_src0 = max(0, -dy)
                        y_src1 = bh - max(0, dy)
                        if y_src0 >= y_src1:
                            continue
                        y_dst0 = max(0, dy)
                        y_dst1 = bh - max(0, -dy)
                        for dx in (-step, 0, step):
                            if dy == 0 and dx == 0:
                                continue
                            x_src0 = max(0, -dx)
                            x_src1 = bw - max(0, dx)
                            if x_src0 >= x_src1:
                                continue
                            x_dst0 = max(0, dx)
                            x_dst1 = bw - max(0, -dx)
                            cy = ny[y_src0:y_src1, x_src0:x_src1]
                            cx = nx[y_src0:y_src1, x_src0:x_src1]
                            has = cy >= 0
                            if not has.any():
                                continue
                            d2 = np.where(
                                has,
                                (cy - ys[y_dst0:y_dst1, x_dst0:x_dst1]).astype(np.int64) ** 2
                                + (cx - xs[y_dst0:y_dst1, x_dst0:x_dst1]).astype(np.int64) ** 2,
                                (1 << 60),
                            )
                            better = d2 < best_d2[y_dst0:y_dst1, x_dst0:x_dst1]
                            if better.any():
                                best_d2[y_dst0:y_dst1, x_dst0:x_dst1] = np.where(better, d2, best_d2[y_dst0:y_dst1, x_dst0:x_dst1])
                                ny[y_dst0:y_dst1, x_dst0:x_dst1] = np.where(better, cy, ny[y_dst0:y_dst1, x_dst0:x_dst1])
                                nx[y_dst0:y_dst1, x_dst0:x_dst1] = np.where(better, cx, nx[y_dst0:y_dst1, x_dst0:x_dst1])
                    step >>= 1
                fill = (~valid) & (ny >= 0)
                if fill.any():
                    px[fill, :3] = px[ny[fill], nx[fill], :3]
            px[:, :, 3] = 1.0
            baked.pixels.foreach_set(px.ravel())
        baked.pack()
        return baked, layout, skipped
    finally:
        bpy.data.objects.remove(piece, do_unlink=True)
        bpy.data.meshes.remove(mesh)
        bpy.data.materials.remove(source)
        for gt in reversed(temp_trees):
            try:
                bpy.data.node_groups.remove(gt)
            except Exception:
                pass
        bpy.data.scenes.remove(scene)


def _match_skin_borders(obj, baked, layouts, skipped=()):
    """Pad shared skin edges from the higher-resolution bake across both bilinear footprints.

    `skipped` polygons were left out of the bake and own no texels to match."""
    mesh = obj.data
    uv = next(layer for layer in mesh.uv_layers if layer.active_render)
    borders = {}
    corners = {}
    for poly in mesh.polygons:
        material = obj.material_slots[poly.material_index].material
        if not material or material.name not in baked or poly.index in skipped:
            continue
        name = material.name
        loops = list(poly.loop_indices)
        for a, b in zip(loops, loops[1:] + loops[:1]):
            va, vb = (tuple(round(c, 6) for c in mesh.vertices[mesh.loops[i].vertex_index].co) for i in (a, b))
            if vb < va:
                va, vb, a, b = vb, va, b, a
            side = (name, tuple(uv.uv[a].vector), tuple(uv.uv[b].vector))
            borders.setdefault((va, vb), {})[side] = poly.normal.copy()
            for position, texcoord, loop in ((va, side[1], a), (vb, side[2], b)):
                corners.setdefault(position, {})[(name, texcoord)] = mesh.corner_normals[loop].vector.copy()
    arrays = {}
    changed = set()
    for sides in borders.values():
        if len(sides) != 2:
            continue
        first, second = sides.values()
        if first.dot(second) < 0.35:
            continue
        entries = []
        for name, *ends in sides:
            img = baked[name]
            if name not in arrays:
                data = np.empty(len(img.pixels), dtype=np.float32)
                img.pixels.foreach_get(data)
                arrays[name] = data.reshape(img.size[1], img.size[0], 4)
            x, y, cols, rows = layouts.get(img.name, (0, 0, 1, 1))
            pix = (np.array(ends) - (x, y)) * np.array(img.size) / (cols, rows) - 0.5
            entries.append((np.linalg.norm(pix[1] - pix[0]), name, pix))
        entries.sort(key=lambda e: (e[0], e[1]))
        (length, dst, dp), (_, src, sp) = entries
        dest, source = arrays[dst], arrays[src]
        if length < 1e-5:
            continue
        ts = np.linspace(0., 1., max(2, int(length * 2) + 1))[:, None]
        centers = np.rint(dp[0] + ts * (dp[1] - dp[0])).astype(int)
        offsets = np.mgrid[-2:3, -2:3].reshape(2, -1).T
        pixels = np.unique((centers[:, None] + offsets).reshape(-1, 2), axis=0)
        t = np.clip((pixels-dp[0]) @ (dp[1]-dp[0]) / (length*length), 0., 1.)[:, None]
        distance = np.linalg.norm(pixels - (dp[0] + t*(dp[1]-dp[0])), axis=1)
        alpha = np.clip(2.5-distance, 0., 1.)[:, None]
        sx, sy = np.rint(sp[0] + t*(sp[1]-sp[0])).astype(int).T
        dx, dy = pixels.T
        colors = source[sy % source.shape[0], sx % source.shape[1], :3]
        ix = (dy % dest.shape[0], dx % dest.shape[1], slice(0, 3))
        dst_colors = dest[ix]
        # Never bleed dark contour/lineart islands (luma < 0.12) onto bright skin islands or vice versa.
        src_luma = colors @ np.array([0.2126, 0.7152, 0.0722], dtype=np.float32)
        dst_luma = dst_colors @ np.array([0.2126, 0.7152, 0.0722], dtype=np.float32)
        mask = ~((np.abs(src_luma - dst_luma) > 0.35) & (np.minimum(src_luma, dst_luma) < 0.12))
        if mask.any():
            a = alpha * mask[:, None]
            dest[ix] += a * (colors - dst_colors)
            changed.add(dst)
    # Several UV islands can meet at a single corner without sharing a full mesh edge.
    grid = np.mgrid[-2:3, -2:3].reshape(2, -1).T
    for sides in corners.values():
        if len(sides) < 2:
            continue
        normal = next(iter(sides.values()))
        if any(normal.dot(n) < 0.85 for n in sides.values()):
            continue
        samples = []
        for name, uv_corner in sides:
            if name not in arrays:
                continue
            img = baked[name]
            x, y, cols, rows = layouts.get(img.name, (0, 0, 1, 1))
            density = np.array(img.size) / (cols, rows)
            center = (np.array(uv_corner) - (x, y)) * density - 0.5
            px, py = np.rint(center).astype(int)
            data = arrays[name]
            samples.append((min(density), name, center, data[py % data.shape[0], px % data.shape[1], :3].copy()))
        if len(samples) < 2:
            continue
        lumas = [float(item[3][0] * 0.2126 + item[3][1] * 0.7152 + item[3][2] * 0.0722) for item in samples]
        if (max(lumas) - min(lumas) > 0.35) and (min(lumas) < 0.12):
            continue
        best = max(item[0] for item in samples)
        color = np.median([item[3] for item in samples if item[0] == best], axis=0)
        for _, name, center, _ in samples:
            data = arrays[name]
            pixels = np.rint(center).astype(int) + grid
            dx, dy = pixels.T
            ix = (dy % data.shape[0], dx % data.shape[1], slice(0, 3))
            alpha = np.clip(2.5 - np.linalg.norm(pixels - center, axis=1), 0., 1.)[:, None]
            data[ix] += alpha * (color - data[ix])
            changed.add(name)
    for name in changed:
        baked[name].pixels.foreach_set(arrays[name].ravel())
        baked[name].update()
        baked[name].pack()


def _is_valid_normal(img: bpy.types.Image) -> bool:
    if img is None or img.source == "TILED":
        return False
    if img.size[0] == 0 or img.size[1] == 0:
        return False
    low = img.name.lower()
    if any(tok in low for tok in ("defaultnormal", "raindrop", "displacement", "wet", "sweat", "celulitis", "pores")):
        return False
    return any(tok in low for tok in NORMAL_TOKENS)


def classify_material_archetype(mat_name: str, mesh_role: str) -> str:
    """Classify material into OpenANI-1 shading archetype."""
    low = mat_name.lower()
    if any(k in low for k in ("highlight", "hi_light", "catchlight", "glint", "shine")) or any(k in mat_name for k in ("目光", "目影")):
        return "eye_highlight"
    if any(k in low for k in ("lash", "brow", "eyelash", "eyebrow", "feat", "line", "crease")) or any(k in mat_name for k in ("眉", "睫")):
        return "eyelash_brow"
    if any(k in low for k in ("eye", "iris", "sclera", "cornea", "mouth", "tongue", "teeth", "tooth", "teetrh", "lip", "blush")) or any(
        k in mat_name for k in ("瞳", "白目", "目", "口", "舌", "齿", "歯", "颜2", "顔2")
    ):
        return "eye_iris"
    if any(k in low for k in ("metal", "gold", "silver", "armor", "buckle", "mecha", "plate", "spike", "zip", "button", "accessory", "jewelry")) or any(
        k in mat_name for k in ("发饰", "飾")
    ):
        return "metal_accessory"
    if any(k in low for k in ("face", "head", "cheek")) or any(k in mat_name for k in ("顔", "颜")):
        return "face_skin"
    if mesh_role == "stockings" or any(k in low for k in ("pantyhose", "stocking", "tights", "nylon", "torn", "lace", "sheer")) or any(
        k in mat_name for k in ("タイツ", "ストッキング", "袜")
    ):
        return "sheer_nylon"
    if mesh_role in ("garment", "skirt") or mat_name == "体2" or any(k in low for k in ("cloth", "coat", "shirt", "skirt", "dress", "shoe", "boot", "glove", "jacket", "pants")) or any(
        k in mat_name for k in ("裙", "衣", "服", "靴")
    ):
        return "cloth"
    if mesh_role == "hair" or any(k in low for k in ("hair", "bang", "ponytail", "ear")) or any(k in mat_name for k in ("髪", "髮", "耳")):
        return "hair"
    if mesh_role == "skin" or mat_name == "体" or any(k in low for k in ("skin", "body", "nipple", "nail", "areola", "torso", "neckskin")) or any(
        k in mat_name for k in ("肌", "皮", "素体", "身体")
    ):
        return "body_skin"
    return "cloth"


def build_toon_extras(archetype: str, preset: str = "soft-rim") -> dict:
    """Generate `materials[i].extras.openanimates.toon` matching `src/desktop/surface_gl.rs`."""
    crisp = (preset or "soft-rim").lower() in ("crisp-cel", "crisp_cel")
    if archetype == "eye_highlight":
        return {
            "shadowColor": [1.0, 1.0, 1.0],
            "threshold": 0.0,
            "softness": 0.2,
            "selfShadowStrength": 0.0,
            "shadowValue": 1.0,
            "outline": {"width": 0.0, "color": [0.0, 0.0, 0.0]},
        }
    if archetype in ("eye_iris", "eyelash_brow"):
        return {
            "shadowColor": [0.96, 0.94, 0.96] if crisp else [1.0, 0.90, 0.90],
            "threshold": 0.0,
            "softness": 0.04 if crisp else 0.05,
            "selfShadowStrength": 0.0,
            "shadowValue": 0.92 if crisp else 0.88,
            "specularBaseMix": 1.0,
            "outline": {"width": 0.0, "color": [0.0, 0.0, 0.0]},
        }
    if archetype == "face_skin":
        return {
            "shadowColor": [1.0, 0.88, 0.84] if crisp else [1.0, 0.86, 0.81],
            "threshold": 0.04 if crisp else 0.0,
            "softness": 0.26 if crisp else 0.56,
            "selfShadowStrength": 0.0,
            "shadowValue": 0.88 if crisp else 0.84,
            "specularBaseMix": 1.0,
            "skinLighting": "face",
            "outline": {"width": 0.24 if crisp else 0.30, "color": [0.24, 0.18, 0.20] if crisp else [0.40, 0.20, 0.20]},
            "skin": {
                "scatterColor": [1.0, 0.84, 0.76] if crisp else [1.0, 0.82, 0.72],
                "diffusion": 0.16 if crisp else 0.22,
                "rimColor": [1.0, 0.96, 0.94] if crisp else [1.0, 1.0, 1.0],
                "rimIntensity": 0.16 if crisp else 0.25,
                "rimThreshold": 0.76 if crisp else 0.70,
                "rimSoftness": 0.03 if crisp else 0.02,
                "rimBaseMix": 0.35 if crisp else 0.50,
                "outlineColor": [0.24, 0.18, 0.20] if crisp else [0.40, 0.20, 0.20],
            },
        }
    if archetype == "body_skin":
        return {
            "shadowColor": [0.98, 0.86, 0.82] if crisp else [1.0, 0.86, 0.81],
            "threshold": 0.16 if crisp else 0.18,
            "softness": 0.12 if crisp else 0.40,
            "selfShadowStrength": 0.62 if crisp else 0.65,
            "shadowValue": 0.85 if crisp else 0.84,
            "specularBaseMix": 1.0,
            "outline": {"width": 0.30 if crisp else 0.38, "color": [0.24, 0.18, 0.20] if crisp else [0.40, 0.20, 0.20]},
            "skin": {
                "scatterColor": [1.0, 0.84, 0.76] if crisp else [1.0, 0.82, 0.72],
                "diffusion": 0.16 if crisp else 0.30,
                "rimColor": [1.0, 0.95, 0.92] if crisp else [1.0, 1.0, 1.0],
                "rimIntensity": 0.18 if crisp else 0.25,
                "rimThreshold": 0.76 if crisp else 0.70,
                "rimSoftness": 0.03 if crisp else 0.02,
                "rimBaseMix": 0.35 if crisp else 0.50,
                "outlineColor": [0.24, 0.18, 0.20] if crisp else [0.40, 0.20, 0.20],
            },
        }
    if archetype == "hair":
        return {
            "shadowColor": [0.90, 0.90, 0.96] if crisp else [0.94, 0.94, 0.94],
            "threshold": 0.12 if crisp else 0.05,
            "softness": 0.08 if crisp else 0.24,
            "selfShadowStrength": 0.72,
            "shadowValue": 0.80 if crisp else 0.78,
            "specularBaseMix": 0.75 if crisp else 0.856,
            "outline": {"width": 0.32 if crisp else 0.375, "color": [0.18, 0.18, 0.24] if crisp else [0.38, 0.40, 0.46]},
            "skin": {
                "scatterColor": [1.0, 1.0, 1.0],
                "diffusion": 0.0,
                "rimColor": [0.95, 0.96, 1.0] if crisp else [1.0, 1.0, 1.0],
                "rimIntensity": 0.18 if crisp else 0.25,
                "rimThreshold": 0.76 if crisp else 0.70,
                "rimSoftness": 0.03 if crisp else 0.02,
                "rimBaseMix": 0.45 if crisp else 0.50,
            },
        }
    is_sheer = archetype == "sheer_nylon"
    is_metal = archetype == "metal_accessory"
    return {
        "shadowColor": [0.90, 0.91, 0.97] if crisp else [0.96, 0.96, 0.99],
        "threshold": (0.18 if is_metal else 0.14) if crisp else (0.06 if is_metal else 0.02),
        "softness": 0.07 if crisp else (0.16 if is_metal else 0.24),
        "selfShadowStrength": 0.78 if crisp else 0.8125,
        "shadowValue": 0.78,
        "specularBaseMix": 0.80 if is_metal else 0.50,
        "outline": {
            "width": (0.30 if is_sheer else 0.36) if crisp else (0.36 if is_sheer else 0.46),
            "color": [0.18, 0.18, 0.24] if crisp else [0.36, 0.38, 0.45],
        },
        "skin": {
            "scatterColor": [1.0, 1.0, 1.0],
            "diffusion": 0.0,
            "rimColor": [0.88, 0.90, 1.0] if crisp else [0.82, 0.84, 1.0],
            "rimIntensity": 0.18 if crisp else 0.30,
            "rimThreshold": 0.76 if crisp else 0.70,
            "rimSoftness": 0.03 if crisp else 0.02,
            "rimBaseMix": 0.35 if crisp else 0.34,
        },
    }


def build_surface_profile(archetype: str, preset: str = "soft-rim") -> Optional[dict]:
    """Return optional `surface.json` depth-rim profile for `soft-rim` setups."""
    if (preset or "soft-rim").lower() in ("crisp-cel", "crisp_cel") or archetype == "eye_highlight":
        return None
    if archetype in ("eye_iris", "eyelash_brow"):
        return {
            "shadowStrength": 1.0,
            "saturation": 0.20,
            "rimWidth": 0.15,
            "rimBias": 0.061,
            "rimSpread": 0.10,
            "rimIntensity": 0.0,
            "rimColor": [1.0, 1.0, 1.0],
            "rimBaseMix": 0.50,
            "rimMasked": False,
        }
    if archetype == "face_skin":
        return {
            "shadowStrength": 1.0,
            "saturation": 0.20,
            "rimWidth": 0.50,
            "rimBias": 0.061,
            "rimSpread": 0.10,
            "rimIntensity": 0.25,
            "rimColor": [1.0, 1.0, 1.0],
            "rimBaseMix": 0.50,
            "rimMasked": False,
        }
    if archetype == "body_skin":
        return {
            "shadowStrength": 1.0,
            "saturation": 0.20,
            "rimWidth": 0.15,
            "rimBias": 0.0,
            "rimSpread": 0.10,
            "rimIntensity": 0.25,
            "rimColor": [1.0, 1.0, 1.0],
            "rimBaseMix": 0.50,
            "rimMasked": False,
        }
    if archetype == "hair":
        return {
            "shadowStrength": 0.672,
            "saturation": 0.20,
            "rimWidth": 0.50,
            "rimBias": 0.0,
            "rimSpread": 0.10,
            "rimIntensity": 0.25,
            "rimColor": [1.0, 1.0, 1.0],
            "rimBaseMix": 0.50,
            "rimMasked": False,
        }
    return {
        "shadowStrength": 1.0,
        "saturation": 0.20,
        "rimWidth": 0.195,
        "rimBias": -0.20,
        "rimSpread": 0.155,
        "rimIntensity": 0.30,
        "rimColor": [0.82, 0.84, 1.0],
        "rimBaseMix": 0.34,
        "rimMasked": False,
    }


def _image_has_transparency(img: Optional[bpy.types.Image], cache: Optional[Dict[str, bool]] = None) -> bool:
    """Return True only if the image actually contains non-opaque alpha pixels (< 0.98)."""
    if img is None:
        return False
    if cache is not None and img.name in cache:
        return cache[img.name]
    w, h = img.size[0], img.size[1]
    if w <= 0 or h <= 0 or img.channels < 4:
        if cache is not None:
            cache[img.name] = False
        return False
    try:
        buf = np.empty(w * h * 4, dtype=np.float32)
        img.pixels.foreach_get(buf)
        res = bool(np.any(buf[3::4] < 0.98))
    except Exception:
        res = False
    if cache is not None:
        cache[img.name] = res
    return res


def _downscale_image_if_needed(img: bpy.types.Image, max_dim: int) -> None:
    """In-place downscale a Blender image so max(w, h) <= max_dim."""
    w, h = img.size[0], img.size[1]
    if w <= 0 or h <= 0 or (w <= max_dim and h <= max_dim):
        return
    if w >= h:
        new_w = max_dim
        new_h = max(1, int(round(h * max_dim / w)))
    else:
        new_h = max_dim
        new_w = max(1, int(round(w * max_dim / h)))
    img.scale(new_w, new_h)
    try:
        img.pack()
    except Exception:
        pass


def compile_materials(
    meshes: List[bpy.types.Object],
    mesh_roles: Dict[str, str],
    shader_preset: str = "soft-rim",
) -> Tuple[Dict[str, dict], Dict[str, dict]]:
    """Rebuild all mesh materials into clean glTF Principled BSDF with resolved diffuse/normal
    textures (flattening UDIMs, dropping junk overlays, enforcing pixel_budget <= 48 MiB)
    and return `({material_name: openanimates_toon_dict}, {material_name: surface_profile_dict})`."""
    udim_cache: Dict[str, bpy.types.Image] = {}
    atlas_layout = {}
    toon_by_mat: Dict[str, dict] = {}
    surface_profiles: Dict[str, dict] = {}
    mat_images: Dict[str, Tuple[bpy.types.Material, str, Optional[bpy.types.Image], Optional[bpy.types.Image], Tuple[float, float, float, float], Optional[float], Optional[float]]] = {}

    # 1. Compute polygon-weighted dominant role per actually used material using bulk NumPy histograms
    # (prevents unused copied material slots on `Body` from misclassifying garment materials like `体` as `body_skin`!).
    mat_role_faces: Dict[str, Dict[str, int]] = {}
    used_mats: Dict[str, bpy.types.Material] = {}
    used_slots_by_obj: Dict[str, List[int]] = {}
    for m in meshes:
        role = mesh_roles.get(m.name, "plain")
        slots = m.material_slots
        if not slots:
            continue
        n_polys = len(m.data.polygons)
        if n_polys > 0:
            mat_idx = np.empty(n_polys, dtype=np.int32)
            m.data.polygons.foreach_get("material_index", mat_idx)
            counts = np.bincount(np.clip(mat_idx, 0, len(slots) - 1), minlength=len(slots))
            active_slots = [sidx for sidx in range(len(slots)) if counts[sidx] > 0]
            used_slots_by_obj[m.name] = active_slots
            for sidx in active_slots:
                mat = slots[sidx].material
                if mat is not None:
                    used_mats[mat.name] = mat
                    rc = mat_role_faces.setdefault(mat.name, {})
                    rc[role] = rc.get(role, 0) + int(counts[sidx])
        else:
            for slot in slots:
                if slot.material is not None:
                    mat = slot.material
                    used_mats.setdefault(mat.name, mat)
                    rc = mat_role_faces.setdefault(mat.name, {})
                    rc[role] = rc.get(role, 0) + 1

    # Inspect every actually used material once, tracing from active Material Output
    painted_skin = {}
    for obj in meshes:
        if mesh_roles.get(obj.name) != "skin":
            continue
        for index in used_slots_by_obj.get(obj.name, ()):
            mat = obj.material_slots[index].material if index < len(obj.material_slots) else None
            if mat is None or not mat.use_nodes:
                continue
            if classify_material_archetype(mat.name, "skin") not in ("face_skin", "body_skin"):
                continue
            has_paint = bool(_paint_layers(mat.node_tree).intersection(obj.data.color_attributes.keys()))
            has_tint = _skin_has_color_modifiers(mat.node_tree)
            if has_paint or has_tint:
                # Overlapping UVs on different meshes cannot encode two sets of vertex colours.
                painted_skin[mat.name] = None if mat.name in painted_skin else obj

    baked_by_object = {}
    unbaked_by_object = {}
    authored_alpha_by_mat: Dict[str, bool] = {}
    for mat_name, mat in used_mats.items():
        rc = mat_role_faces.get(mat_name, {})
        role = max(rc.items(), key=lambda kv: kv[1])[0] if rc else "plain"
        archetype = classify_material_archetype(mat.name, role)
        authored_alpha_by_mat[mat_name] = _material_uses_image_alpha(mat.node_tree) if (mat.use_nodes and mat.node_tree) else False

        found_imgs: List[bpy.types.Image] = []
        found_cols: List[Tuple[float, float, float, float]] = []
        authored_roughness: Optional[float] = None
        authored_metallic: Optional[float] = None
        if mat.use_nodes and mat.node_tree is not None:
            for n in mat.node_tree.nodes:
                if n.type == "BSDF_PRINCIPLED":
                    if "Roughness" in n.inputs and not n.inputs["Roughness"].is_linked:
                        authored_roughness = float(n.inputs["Roughness"].default_value)
                    if "Metallic" in n.inputs and not n.inputs["Metallic"].is_linked:
                        authored_metallic = float(n.inputs["Metallic"].default_value)
                    break
            outputs = [n for n in mat.node_tree.nodes if n.type == "OUTPUT_MATERIAL"]
            active_out = next((n for n in outputs if n.is_active_output), outputs[0] if outputs else None)
            if active_out is not None:
                _walk_socket_for_images(active_out.inputs.get("Surface"), set(), found_imgs, found_cols)
            # Fallback: scan node tree & groups directly if graph trace found no image
            if not found_imgs:
                def _scan(nt, seen):
                    if nt is None or nt in seen:
                        return
                    seen.add(nt)
                    for n in nt.nodes:
                        if n.type == "TEX_IMAGE" and n.image is not None:
                            found_imgs.append(n.image)
                        elif n.type == "GROUP" and n.node_tree is not None:
                            _scan(n.node_tree, seen)
                _scan(mat.node_tree, set())

        color_img: Optional[bpy.types.Image] = None
        normal_img: Optional[bpy.types.Image] = None
        for img in found_imgs:
            if color_img is None and _is_valid_diffuse(img):
                flat = _flatten_udim_image(img, udim_cache, atlas_layout)
                if flat is not None and flat.size[0] > 0 and flat.size[1] > 0:
                    color_img = flat
            elif normal_img is None and _is_valid_normal(img):
                normal_img = img

        has_explicit_col = bool(found_cols) and any(abs(found_cols[0][i] - 0.8) > 0.02 for i in range(3))
        base_col = found_cols[0] if found_cols else tuple(float(v) for v in mat.diffuse_color[:4])
        if color_img is None:
            # Dark/painted nail polish (e.g. glossy black claw nails) should not receive warm skin subsurface scatter
            if "nail" in mat.name.lower() and has_explicit_col and max(base_col[:3]) < 0.45:
                archetype = "metal_accessory"
            elif not has_explicit_col:
                if archetype in ("face_skin", "body_skin"):
                    base_col = (0.96, 0.85, 0.80, 1.0)
                elif archetype == "sheer_nylon":
                    base_col = (0.10, 0.10, 0.12, 1.0)

        if painted_skin.get(mat_name) is not None and color_img is not None:
            if _has_bakeable_skin_shader(mat):
                layout = atlas_layout.get(color_img.name)
                color_img, layout, skipped = _bake_skin_color(painted_skin[mat_name], mat, color_img, layout)
                unbaked_by_object.setdefault(painted_skin[mat_name], set()).update(skipped)
                if layout:
                    atlas_layout[color_img.name] = layout
                baked_by_object.setdefault(painted_skin[mat_name], {})[mat_name] = color_img
        toon_by_mat[mat.name] = build_toon_extras(archetype, shader_preset)
        prof = build_surface_profile(archetype, shader_preset)
        if prof is not None:
            surface_profiles[mat.name] = prof
        mat_images[mat.name] = (mat, archetype, color_img, normal_img, base_col, authored_roughness, authored_metallic)

    for obj, images in baked_by_object.items():
        _match_skin_borders(obj, images, atlas_layout, unbaked_by_object.get(obj, ()))

    # 2. Enforce strict pixel_budget <= 64 MiB across all unique images, prioritizing face & UDIM atlases
    def _archetype_priority(arch: str, is_udim: bool) -> int:
        if arch in ("face_skin", "eye_iris", "eyelash_brow", "eye_highlight"):
            return 5
        if is_udim:
            return 4
        if arch == "body_skin":
            return 3
        if arch == "cloth":
            return 2
        return 1

    unique_imgs: Dict[str, Tuple[bpy.types.Image, int]] = {}
    img_priority: Dict[str, int] = {}
    for _, archetype, cimg, nimg, _, _, _ in mat_images.values():
        if cimg is not None:
            is_udim = cimg.name in atlas_layout
            cap = 2048 if archetype in ("face_skin", "body_skin", "cloth", "hair") else 1024
            if is_udim:
                cap = 4096
            prev = unique_imgs.get(cimg.name)
            unique_imgs[cimg.name] = (cimg, max(cap, prev[1]) if prev else cap)
            prio = _archetype_priority(archetype, is_udim)
            img_priority[cimg.name] = max(prio, img_priority.get(cimg.name, 0))
        if nimg is not None:
            prev = unique_imgs.get(nimg.name)
            unique_imgs[nimg.name] = (nimg, min(1024, prev[1]) if prev else 1024)
            img_priority.setdefault(nimg.name, 0)

    for img, cap in unique_imgs.values():
        _downscale_image_if_needed(img, cap)

    # If still over budget, iteratively halve lowest-priority largest images first (protecting face & UDIM atlases)
    def total_rgba_bytes() -> int:
        return sum(max(0, im.size[0]) * max(0, im.size[1]) * 4 for im, _ in unique_imgs.values())

    while total_rgba_bytes() > MAX_PIXEL_BUDGET_BYTES:
        candidates = [
            im for im, _ in unique_imgs.values()
            if max(im.size[0], im.size[1]) > 256
        ]
        if not candidates:
            break
        victim = min(
            candidates,
            key=lambda im: (img_priority.get(im.name, 1), -(im.size[0] * im.size[1])),
        )
        _downscale_image_if_needed(victim, max(256, max(victim.size[0], victim.size[1]) // 2))

    # 3. Rebuild clean Principled BSDF node trees for glTF export
    alpha_cache: Dict[str, bool] = {}
    for mat_name, (mat, archetype, cimg, nimg, base_col, auth_rough, auth_metal) in mat_images.items():
        mat.use_nodes = True
        nt = mat.node_tree
        nt.nodes.clear()
        out_n = nt.nodes.new("ShaderNodeOutputMaterial")
        bsdf = nt.nodes.new("ShaderNodeBsdfPrincipled")
        bsdf.inputs["Base Color"].default_value = (
            max(0.0, min(1.0, base_col[0])),
            max(0.0, min(1.0, base_col[1])),
            max(0.0, min(1.0, base_col[2])),
            1.0,
        )
        default_rough = 0.28 if archetype == "metal_accessory" else 0.68
        if cimg is None and auth_rough is not None:
            default_rough = max(0.08, min(1.0, auth_rough))
        bsdf.inputs["Roughness"].default_value = default_rough
        if "Metallic" in bsdf.inputs:
            default_metal = 0.65 if (archetype == "metal_accessory" and "nail" not in mat_name.lower()) else 0.0
            if cimg is None and auth_metal is not None:
                default_metal = max(0.0, min(1.0, auth_metal))
            bsdf.inputs["Metallic"].default_value = default_metal
        if "Specular IOR Level" in bsdf.inputs:
            bsdf.inputs["Specular IOR Level"].default_value = 0.20
        nt.links.new(bsdf.outputs["BSDF"], out_n.inputs["Surface"])

        # Cache alpha transparency check per image name, gated on whether the authored shader actually wired Alpha
        has_alpha = authored_alpha_by_mat.get(mat_name, False) and _image_has_transparency(cimg, alpha_cache)
        if hasattr(mat, "blend_method"):
            mat.blend_method = "OPAQUE"

        if cimg is not None:
            tex = nt.nodes.new("ShaderNodeTexImage")
            tex.image = cimg
            if cimg.name in atlas_layout:
                left, bottom, cols, rows = atlas_layout[cimg.name]
                mapping = nt.nodes.new("ShaderNodeMapping")
                mapping.inputs["Scale"].default_value = (1 / cols, 1 / rows, 1)
                mapping.inputs["Location"].default_value = (-left / cols, -bottom / rows, 0)
                coords = nt.nodes.new("ShaderNodeTexCoord")
                nt.links.new(coords.outputs["UV"], mapping.inputs["Vector"])
                nt.links.new(mapping.outputs["Vector"], tex.inputs["Vector"])
            nt.links.new(tex.outputs["Color"], bsdf.inputs["Base Color"])
            if archetype == "hair":
                # Hair MUST write depth (`OPAQUE` or `MASK` clip, NEVER `BLEND`), otherwise screen-space
                # `depthRim` floods non-bangs hair over empty background with flat white rim glow.
                if has_alpha:
                    nt.links.new(tex.outputs["Alpha"], bsdf.inputs["Alpha"])
                    if hasattr(mat, "blend_method"):
                        mat.blend_method = "CLIP"
                    if hasattr(mat, "alpha_threshold"):
                        mat.alpha_threshold = 0.5
            elif archetype == "sheer_nylon":
                if hasattr(mat, "blend_method"):
                    mat.blend_method = "BLEND"
                if has_alpha:
                    nt.links.new(tex.outputs["Alpha"], bsdf.inputs["Alpha"])
                else:
                    bsdf.inputs["Alpha"].default_value = 0.86
            elif archetype == "eye_highlight":
                if hasattr(mat, "blend_method"):
                    mat.blend_method = "BLEND"
                if has_alpha:
                    nt.links.new(tex.outputs["Alpha"], bsdf.inputs["Alpha"])
            elif archetype == "eyelash_brow" and has_alpha:
                if hasattr(mat, "blend_method"):
                    mat.blend_method = "BLEND"
                nt.links.new(tex.outputs["Alpha"], bsdf.inputs["Alpha"])
        elif archetype == "sheer_nylon":
            if hasattr(mat, "blend_method"):
                mat.blend_method = "BLEND"
            bsdf.inputs["Alpha"].default_value = 0.86

        if nimg is not None:
            ntex = nt.nodes.new("ShaderNodeTexImage")
            ntex.image = nimg
            nmap = nt.nodes.new("ShaderNodeNormalMap")
            nt.links.new(ntex.outputs["Color"], nmap.inputs["Color"])
            nt.links.new(nmap.outputs["Normal"], bsdf.inputs["Normal"])

        # Double-sided for cloth, hair, skirts, lashes
        if hasattr(mat, "use_backface_culling"):
            mat.use_backface_culling = archetype in ("face_skin", "body_skin", "eye_iris")

    return toon_by_mat, surface_profiles
