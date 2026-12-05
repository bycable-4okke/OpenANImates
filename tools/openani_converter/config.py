"""Agent-authored per-model override config (`--config` / `<model>.openani.json`).

Keeps the deterministic converter core clean while letting an external agent (or user)
override the six model-specific areas that break across new characters:
  1. `roles`            — explicit mesh role overrides & token-list exceptions
  2. `masks`            — per-outfit / per-mesh Body Mask enable/disable/vertex_groups
  3. `skin_fit`         — rest-clearance & skin-tuck policy (`auto` | `mask_only` | `off`)
  4. `face`             — bone-driven face protection (`mode`, `preserve_bones`, `expressions`)
  5. `shoulder_weights` — layered/bust/tight weight-sync toggles and mesh exclusions
  6. `colliders`        — thigh/pelvis/limb collider radius & endpoint overrides
"""
from __future__ import annotations

import json
from pathlib import Path
from types import SimpleNamespace
from typing import TYPE_CHECKING, Any, Dict, List, Optional, Set, Tuple

if TYPE_CHECKING:
    from openani_converter.wardrobe import MaskModInfo

VALID_ROLES = frozenset({"skin", "garment", "skirt", "stockings", "hair", "plain"})
VALID_SKIN_FIT_MODES = frozenset({"auto", "mask_only", "off"})


def resolve_config_path(input_path: Path, explicit: Optional[Path]) -> Optional[Path]:
    """Return the explicit `--config` path, or auto-discover a sibling config next to `input_path`."""
    if explicit is not None:
        resolved = explicit.resolve()
        if not resolved.is_file():
            raise FileNotFoundError(f"Config file not found: {resolved}")
        return resolved
    stem = input_path.stem
    parent = input_path.parent
    for candidate in (
        parent / f"{stem}.openani.json",
        parent / f"{stem}.openani.toml",
        parent / "openani.config.json",
        parent / "openani.config.toml",
    ):
        if candidate.is_file():
            return candidate
    return None


def load_config(path: Optional[Path]) -> Dict[str, Any]:
    """Load a JSON or TOML converter override config (returns `{}` if `path` is None)."""
    if path is None:
        return {}
    text = path.read_text("utf-8")
    if path.suffix.lower() == ".json":
        data = json.loads(text)
    else:
        import tomllib
        data = tomllib.loads(text)
    if not isinstance(data, dict):
        raise ValueError(f"Config root must be an object/table: {path}")
    return data


def apply_role_overrides(mesh_roles: Dict[str, str], cfg: Dict[str, Any]) -> None:
    """Apply explicit `cfg['roles']` overrides (`{mesh_name: role}`)."""
    raw = cfg.get("roles")
    if not isinstance(raw, dict):
        return
    for mname, role in raw.items():
        if not isinstance(mname, str) or not isinstance(role, str):
            continue
        norm = role.strip().lower()
        if norm not in VALID_ROLES:
            raise ValueError(f"Invalid role override {role!r} for mesh {mname!r} (valid: {sorted(VALID_ROLES)})")
        if mname in mesh_roles:
            mesh_roles[mname] = norm


def apply_mask_overrides(
    outfit_id: str,
    active_masks: Dict[str, List[MaskModInfo]],
    all_body_masks: Dict[str, List[MaskModInfo]],
    cfg: Dict[str, Any],
) -> Dict[str, List[MaskModInfo]]:
    """Apply `cfg['masks']` overrides for `outfit_id` (merging global `'*'` then `outfit_id`).

    Each per-mesh rule supports:
      - `disable`: list of modifier/vertex_group names to suppress, or `["*"]` to disable all
      - `enable`:  list of modifier/vertex_group names from the source mesh to force-enable
      - `vertex_groups`: list of vertex group names to hide directly (even without a MASK modifier)
    """
    raw = cfg.get("masks")
    if not isinstance(raw, dict):
        return active_masks

    out: Dict[str, List[MaskModInfo]] = {k: list(v) for k, v in active_masks.items()}
    for scope_key in ("*", outfit_id):
        scope = raw.get(scope_key)
        if not isinstance(scope, dict):
            continue
        for target_mesh, rule in scope.items():
            if not isinstance(rule, dict):
                continue
            cur = list(out.get(target_mesh, []))
            available = all_body_masks.get(target_mesh, [])

            disable = rule.get("disable")
            if isinstance(disable, list):
                disable_set = {str(x) for x in disable}
                if "*" in disable_set:
                    cur = []
                else:
                    cur = [
                        mk for mk in cur
                        if mk.name not in disable_set and mk.vertex_group not in disable_set
                    ]

            enable = rule.get("enable")
            if isinstance(enable, list):
                existing_keys = {(mk.name, mk.vertex_group) for mk in cur}
                for want in enable:
                    want_s = str(want)
                    for mk in available:
                        if (mk.name == want_s or mk.vertex_group == want_s) and (mk.name, mk.vertex_group) not in existing_keys:
                            cur.append(mk)
                            existing_keys.add((mk.name, mk.vertex_group))

            vgs = rule.get("vertex_groups")
            if isinstance(vgs, list):
                try:
                    from openani_converter.wardrobe import MaskModInfo as _MaskCtor
                except ImportError:
                    _MaskCtor = SimpleNamespace
                existing_vgs = {mk.vertex_group for mk in cur}
                for vg in vgs:
                    vg_s = str(vg)
                    if vg_s and vg_s not in existing_vgs:
                        cur.append(
                            _MaskCtor(
                                name=f"cfg:{vg_s}",
                                vertex_group=vg_s,
                                invert=False,
                                threshold=0.5,
                                default_active=True,
                            )
                        )
                        existing_vgs.add(vg_s)

            if cur:
                out[target_mesh] = cur
            else:
                out.pop(target_mesh, None)
    return out


def skin_fit_policy(cfg: Dict[str, Any], mesh_name: str) -> Tuple[str, Optional[float]]:
    """Return `(mode, clearance_mm)` for `mesh_name` from `cfg['skin_fit']`.

    `mode` is one of `'auto'` (default), `'mask_only'`, or `'off'`.
    """
    sf = cfg.get("skin_fit")
    if not isinstance(sf, dict):
        return "auto", None
    default_mode = str(sf.get("default_mode", "auto")).strip().lower()
    if default_mode not in VALID_SKIN_FIT_MODES:
        default_mode = "auto"
    default_clearance = sf.get("clearance_mm")
    default_clearance_f = float(default_clearance) if isinstance(default_clearance, (int, float)) else None

    meshes_cfg = sf.get("meshes")
    if isinstance(meshes_cfg, dict) and mesh_name in meshes_cfg:
        entry = meshes_cfg[mesh_name]
        if isinstance(entry, str):
            mode = entry.strip().lower()
            return (mode if mode in VALID_SKIN_FIT_MODES else default_mode), default_clearance_f
        if isinstance(entry, dict):
            mode = str(entry.get("mode", default_mode)).strip().lower()
            clr = entry.get("clearance_mm", default_clearance_f)
            clr_f = float(clr) if isinstance(clr, (int, float)) else default_clearance_f
            return (mode if mode in VALID_SKIN_FIT_MODES else default_mode), clr_f
    return default_mode, default_clearance_f


def face_config(cfg: Dict[str, Any]) -> Tuple[str, Set[str], Dict[str, Dict[str, str]]]:
    """Return `(mode, preserve_bones, expression_overrides)` from `cfg['face']`."""
    raw = cfg.get("face")
    if not isinstance(raw, dict):
        return "auto", set(), {}
    mode = str(raw.get("mode", "auto")).strip().lower()
    if mode not in ("auto", "morphs", "bones", "hybrid"):
        mode = "auto"
    preserve = {str(b) for b in raw.get("preserve_bones", []) if isinstance(b, str)}
    exprs: Dict[str, Dict[str, str]] = {}
    raw_exprs = raw.get("expressions")
    if isinstance(raw_exprs, dict):
        for mname, mapping in raw_exprs.items():
            if isinstance(mname, str) and isinstance(mapping, dict):
                exprs[mname] = {str(k): str(v) for k, v in mapping.items()}
    return mode, preserve, exprs


def shoulder_weights_config(cfg: Dict[str, Any]) -> Dict[str, Any]:
    """Return normalized shoulder/layered weight sync settings from `cfg['shoulder_weights']`."""
    raw = cfg.get("shoulder_weights")
    if not isinstance(raw, dict):
        return {
            "bust_sync": True,
            "layered_sync": True,
            "skip_meshes": set(),
            "skip_tight_transfer": set(),
        }
    return {
        "bust_sync": bool(raw.get("bust_sync", True)),
        "layered_sync": bool(raw.get("layered_sync", True)),
        "skip_meshes": {str(x) for x in raw.get("skip_meshes", []) if isinstance(x, str)},
        "skip_tight_transfer": {str(x) for x in raw.get("skip_tight_transfer", []) if isinstance(x, str)},
    }


def apply_collider_overrides(colliders: Dict[str, dict], cfg: Dict[str, Any]) -> None:
    """Apply `cfg['colliders']` overrides in-place onto `rig-dynamics.json` colliders.

    Supported fields per collider name (e.g. `left_upper_leg`, `right_upper_leg`, `pelvis`):
      - `radius`: float or `[r_a, r_b]`
      - `radius_scale`: float multiplier applied to existing `[r_a, r_b]`
      - `a`, `b`: explicit `[x, y, z]` endpoints in bone-local coordinates
      - `offset_a`, `offset_b`: additive `[dx, dy, dz]` offsets to endpoints
      - `bone`: bone name (required only when defining a brand-new collider)
    """
    raw = cfg.get("colliders")
    if not isinstance(raw, dict):
        return
    for cname, ov in raw.items():
        if not isinstance(cname, str) or not isinstance(ov, dict):
            continue
        if cname not in colliders:
            if all(k in ov for k in ("bone", "a", "b", "radius")):
                rad = ov["radius"]
                rad_pair = [float(rad), float(rad)] if isinstance(rad, (int, float)) else [float(rad[0]), float(rad[1])]
                colliders[cname] = {
                    "bone": str(ov["bone"]),
                    "a": [round(float(x), 4) for x in ov["a"][:3]],
                    "b": [round(float(x), 4) for x in ov["b"][:3]],
                    "radius": [round(r, 4) for r in rad_pair],
                }
            continue
        col = colliders[cname]
        if "bone" in ov and isinstance(ov["bone"], str):
            col["bone"] = ov["bone"]
        if "a" in ov and isinstance(ov["a"], (list, tuple)) and len(ov["a"]) >= 3:
            col["a"] = [round(float(x), 4) for x in ov["a"][:3]]
        if "b" in ov and isinstance(ov["b"], (list, tuple)) and len(ov["b"]) >= 3:
            col["b"] = [round(float(x), 4) for x in ov["b"][:3]]
        if "offset_a" in ov and isinstance(ov["offset_a"], (list, tuple)) and len(ov["offset_a"]) >= 3:
            col["a"] = [round(float(col["a"][i]) + float(ov["offset_a"][i]), 4) for i in range(3)]
        if "offset_b" in ov and isinstance(ov["offset_b"], (list, tuple)) and len(ov["offset_b"]) >= 3:
            col["b"] = [round(float(col["b"][i]) + float(ov["offset_b"][i]), 4) for i in range(3)]
        if "radius" in ov:
            rad = ov["radius"]
            if isinstance(rad, (int, float)):
                col["radius"] = [round(max(0.005, float(rad)), 4)] * 2
            elif isinstance(rad, (list, tuple)) and len(rad) >= 2:
                col["radius"] = [round(max(0.005, float(rad[0])), 4), round(max(0.005, float(rad[1])), 4)]
        if "radius_scale" in ov and isinstance(ov["radius_scale"], (int, float)):
            s = float(ov["radius_scale"])
            col["radius"] = [round(max(0.005, float(r) * s), 4) for r in col["radius"]]
