"""Rename an installed Fledge integration to Plumage while HA is stopped."""

from __future__ import annotations

import argparse
import copy
import json
import os
import shutil
import tempfile
from datetime import UTC, datetime
from pathlib import Path
from runpy import run_path
from typing import Any

# Load the dependency-free migration boundary without importing Home Assistant
# or the integration package: this utility runs while HA is stopped.
_canonical_options = run_path(
    str(Path(__file__).parent / "custom_components" / "plumage" / "ids.py")
)["options"]


def migrate_registries(documents: dict[str, Any]) -> tuple[dict[str, Any], list[str]]:
    """Keep config entry, entity and device IDs, and all user options."""
    result = copy.deepcopy(documents)
    entries = result["core.config_entries"]["data"]["entries"]
    legacy = [entry for entry in entries if entry.get("domain") == "fledge"]
    current = [entry for entry in entries if entry.get("domain") == "plumage"]
    for entry in legacy:
        serial = entry.get("data", {}).get("serial")
        if any(serial and candidate.get("data", {}).get("serial") == serial for candidate in current):
            raise ValueError(f"Plumage already has a configuration entry for {serial}")
        entry["domain"] = "plumage"
    for entry in entries:
        if entry.get("domain") == "plumage" and "options" in entry:
            entry["options"] = _canonical_options(entry["options"])
    ids = [entry["entry_id"] for entry in legacy]
    if not ids:
        return result, []
    for entity in result.get("core.entity_registry", {}).get("data", {}).get("entities", []):
        if entity.get("platform") == "fledge" and entity.get("config_entry_id") in ids:
            entity["platform"] = "plumage"
    for device in result.get("core.device_registry", {}).get("data", {}).get("devices", []):
        device["identifiers"] = [
            ["plumage", *identifier[1:]] if identifier and identifier[0] == "fledge" else identifier
            for identifier in device.get("identifiers", [])
        ]
        if device.get("manufacturer") == "Fledge":
            device["manufacturer"] = "Plumage"
    return result, ids


def rewrite_references(text: str) -> str:
    """Update service, event and dashboard component references in place."""
    for old, new in (
        ("fledge.", "plumage."),
        ("fledge_notification", "plumage_notification"),
        ("custom:fledge-", "custom:plumage-"),
        ("/fledge_static/", "/plumage_static/"),
        ("fledge-schedule-card.js", "plumage-schedule-card.js"),
        ("fledge-panel.js", "plumage-panel.js"),
        ("--fledge-", "--plumage-"),
    ):
        text = text.replace(old, new)
    return text


def plan(config: Path) -> tuple[dict[Path, bytes], list[Path], list[str]]:
    storage = config / ".storage"
    names = ("core.config_entries", "core.entity_registry", "core.device_registry")
    documents = {name: json.loads((storage / name).read_text()) for name in names if (storage / name).is_file()}
    if "core.config_entries" not in documents:
        raise ValueError("The configuration directory has no .storage/core.config_entries")
    migrated, entries = migrate_registries(documents)
    writes: dict[Path, bytes] = {}
    for name, document in migrated.items():
        if document != documents[name]:
            writes[storage / name] = (json.dumps(document, ensure_ascii=False, indent=2) + "\n").encode()
    removals: list[Path] = []
    versions = storage / "fledge.versions"
    if entries and versions.is_file():
        target = storage / "plumage.versions"
        data = json.loads(versions.read_text())
        if target.is_file():
            data["data"].update(json.loads(target.read_text()).get("data", {}))
        data["key"] = "plumage.versions"
        writes[target] = (json.dumps(data, ensure_ascii=False, indent=2) + "\n").encode()
        removals.append(versions)
    if entries:
        # Registries above retain entity IDs and options exactly. References in
        # automations and dashboards need the renamed service/component domain.
        candidates = [*config.glob("*.yaml"), *(config / "packages").rglob("*.yaml")]
        candidates += [path for path in storage.glob("lovelace*") if path.is_file()]
        for path in candidates:
            original = path.read_text()
            changed = rewrite_references(original)
            if changed != original:
                writes[path] = changed.encode()
    return writes, removals, entries


def apply(config: Path, writes: dict[Path, bytes], removals: list[Path]) -> Path | None:
    if not writes and not removals:
        return None
    stamp = datetime.now(UTC).strftime("%Y%m%dT%H%M%S%fZ")
    backup = config / ".storage" / f"plumage-migration-backup-{stamp}"
    backup.mkdir(mode=0o700)
    for path in dict.fromkeys([*writes, *removals]):
        if path.exists():
            saved = backup / path.relative_to(config)
            saved.parent.mkdir(parents=True, exist_ok=True)
            shutil.copy2(path, saved)
    for path, content in writes.items():
        mode = path.stat().st_mode & 0o777 if path.exists() else 0o600
        descriptor, temporary = tempfile.mkstemp(prefix=f".{path.name}.", dir=path.parent)
        try:
            with os.fdopen(descriptor, "wb") as stream:
                stream.write(content)
                stream.flush()
                os.fsync(stream.fileno())
            os.chmod(temporary, mode)
            os.replace(temporary, path)
        finally:
            Path(temporary).unlink(missing_ok=True)
    for path in removals:
        path.unlink()
    return backup


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--config", required=True, type=Path, help="Home Assistant configuration directory")
    parser.add_argument("--apply", action="store_true", help="Write the migration; Home Assistant must be stopped")
    args = parser.parse_args()
    config = args.config.resolve()
    try:
        writes, removals, entries = plan(config)
        backup = apply(config, writes, removals) if args.apply else None
    except (OSError, ValueError, KeyError, TypeError) as error:
        parser.exit(1, f"Migration failed: {error}\n")
    print(
        json.dumps(
            {
                "applied": args.apply,
                "entries": len(entries),
                "write": [str(path.relative_to(config)) for path in writes],
                "remove": [str(path.relative_to(config)) for path in removals],
                "backup": str(backup.relative_to(config)) if backup else None,
            },
            indent=2,
        )
    )


if __name__ == "__main__":
    main()
