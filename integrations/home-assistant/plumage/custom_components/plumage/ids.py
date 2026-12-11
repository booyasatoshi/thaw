"""Canonical synthetic card IDs and the boundary for older saved options.

These IDs belong to Plumage, not Home Assistant's entity registry. Migration
only visits their defined reference positions; user labels, actual entity
IDs, action targets and extension fields retain their values.
"""

from __future__ import annotations

from copy import deepcopy
from typing import Any

FACE_DOMAIN = "plumage_face"
FOCUS_DOMAIN = "plumage_focus"
OWN_LIMITS = "climate.plumage_own_card"

# Compatibility input only. New cards and retained payloads use the names above.
LEGACY_FACE_PREFIX = "fledge_face."
LEGACY_FOCUS_ID = "fledge_focus.focus"
LEGACY_OWN_LIMITS = "climate.fledge_own_card"


def card_id(value: Any) -> Any:
    """Translate reserved synthetic identifiers, leaving real entities intact."""
    if not isinstance(value, str):
        return value
    if value.startswith(LEGACY_FACE_PREFIX):
        return f"{FACE_DOMAIN}.{value[len(LEGACY_FACE_PREFIX) :]}"
    if value == LEGACY_FOCUS_ID:
        return f"{FOCUS_DOMAIN}.focus"
    return value


def picture_id(value: Any) -> Any:
    """A face's generated battery picture key follows its synthetic card ID."""
    if isinstance(value, str) and value.startswith("battery:"):
        return f"battery:{card_id(value[len('battery:') :])}"
    return value


def _merge(older: Any, canonical: Any) -> Any:
    """Keep disjoint settings if both spellings exist; canonical conflicts win."""
    if isinstance(older, dict) and isinstance(canonical, dict):
        out = deepcopy(older)
        for key, value in canonical.items():
            out[key] = _merge(out[key], value) if key in out else deepcopy(value)
        return out
    return deepcopy(canonical)


def id_map(raw: Any, *, own: bool = False) -> Any:
    """Rename ID keys, with the own-card sentinel reserved only in its maps."""
    if not isinstance(raw, dict):
        return deepcopy(raw)
    out: dict[str, Any] = {}

    # Process canonical keys last regardless of the input mapping's order.
    def mapped_id(key: Any) -> Any:
        if own and key == LEGACY_OWN_LIMITS:
            return OWN_LIMITS
        return picture_id(card_id(key))

    for key in sorted(raw, key=lambda key: mapped_id(key) == key):
        mapped = mapped_id(key)
        out[mapped] = _merge(out[mapped], raw[key]) if mapped in out else deepcopy(raw[key])
    return out


def _glance(raw: Any) -> Any:
    if not isinstance(raw, dict):
        return deepcopy(raw)
    out = deepcopy(raw)
    if isinstance(out.get("battery"), dict) and "picture" in out["battery"]:
        out["battery"]["picture"] = picture_id(out["battery"]["picture"])
    if "night" in out:
        out["night"] = _glance(out["night"])
    return out


def options(raw: Any) -> dict[str, Any]:
    """An idempotent, nonmutating migration of saved options or panel input.

    Card positions and the thermostat insertion index stay unchanged. The
    payloads of names, limits, rooms and other maps are retained, including
    unknown extension fields. Actual action/sensor entity references are not
    interpreted as synthetic IDs. The old own-card sentinel is translated
    only in limits/rooms map keys; a real climate entity with that spelling
    stays unchanged everywhere else.
    """
    out = deepcopy(dict(raw or {}))
    if isinstance(out.get("entities"), list):
        out["entities"] = [card_id(value) for value in out["entities"]]
    if "wake_device" in out:
        out["wake_device"] = card_id(out["wake_device"])
    for key in ("names", "faces", "limits", "rooms", "alarms", "cameras"):
        if key in out:
            out[key] = id_map(out[key], own=key in ("limits", "rooms"))
    if isinstance(out.get("faces"), dict):
        out["faces"] = {key: _glance(value) for key, value in out["faces"].items()}
    for key in ("glance_settings", "glance"):
        if key in out:
            out[key] = _glance(out[key])
    return out
