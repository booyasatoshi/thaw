#!/usr/bin/env python3
"""Package the shared browser installer and its public, pinned Gen 3 assets.

The resulting catalog is signed separately with the existing Thaw release key.
No thermostat, Home Assistant connection or private deployment settings are read.
"""

import argparse
import importlib.util
import json
import zipfile
from pathlib import Path

HERE = Path(__file__).resolve().parent
spec = importlib.util.spec_from_file_location("thaw_browser_prepare", HERE / "prepare.py")
prepare = importlib.util.module_from_spec(spec)
spec.loader.exec_module(prepare)
WEB_FILES = (
    "index.html",
    "wizard.mjs",
    "wifi.mjs",
    "host.mjs",
    "portable-identity.mjs",
    "sdp.mjs",
    "recovery.mjs",
    "verify.mjs",
    "initramfs.mjs",
)


def package(output, bundle_path, recovery_dir, cache, web_version):
    bundle, _release = prepare.verify_bundle(bundle_path)
    official = (recovery_dir / "u-boot-sdp-official.hab").read_bytes()
    prepare.require(
        prepare.digest(official) == prepare.OFFICIAL_SHA256, "Official loader differs from the pinned signed asset"
    )
    recovery = (recovery_dir / "u-boot-recovery.bin").read_bytes()
    record = json.loads((recovery_dir / "u-boot-recovery.json").read_text())
    prepare.require(record["image_sha256"] == prepare.digest(recovery), "Recovery build record differs")
    prepare.require(b"usb_recovery_acm_fastboot" in recovery, "Recovery has no matching USB transport")
    cache.mkdir(parents=True, exist_ok=True)
    # Private options are supplied by authenticated Plumage only after the
    # exact unit and RAM session have been checked. This archive has none.
    ramdisk = prepare.initramfs(
        prepare.busybox(cache),
        {
            "board-init.sh": (prepare.ROOT / "platform/diamond3/initramfs-board.sh").read_bytes(),
            "bundle.tgz": bundle,
        },
    )
    files = {f"web/{name}": (HERE / name).read_bytes() for name in WEB_FILES}
    files["web/guide.png"] = (HERE / "assets/hold-guide.png").read_bytes()
    files["LICENSE"] = (prepare.ROOT / "LICENSE").read_bytes()
    files["NOTICE.txt"] = (
        f"Thaw USB web installer {web_version}\n"
        "Thaw browser source is distributed under the GNU General Public License; see LICENSE.\n"
        "Manufacturer assets retain their original ownership and licensing.\n"
        f"Web source: https://github.com/booyasatoshi/thaw/tree/web-v{web_version}/utils/browser-usb\n"
        f"Firmware source: https://github.com/booyasatoshi/thaw/tree/{prepare.VERSION}\n"
    ).encode()
    payloads = {
        "official": ("official.hab", official),
        "recovery": ("recovery.bin", recovery),
        "initramfs": ("initramfs.cpio.gz", ramdisk),
        "bundle": ("bundle.tgz", bundle),
    }
    assets = {}
    for key, (name, data) in payloads.items():
        path = f"assets/{name}"
        files[path] = data
        assets[key] = {"path": path, "size": len(data), "sha256": prepare.digest(data)}
    output.mkdir(parents=True, exist_ok=True)
    archive_name = f"thaw-usb-web-v{web_version}.zip"
    archive = output / archive_name
    with zipfile.ZipFile(archive, "w", compression=zipfile.ZIP_DEFLATED, compresslevel=9) as package_file:
        for path, data in sorted(files.items()):
            entry = zipfile.ZipInfo(path, (1980, 1, 1, 0, 0, 0))
            entry.create_system = 3
            entry.compress_type = zipfile.ZIP_DEFLATED
            entry.external_attr = 0o100644 << 16
            package_file.writestr(entry, data)
    archive_bytes = archive.read_bytes()
    capabilities = {"wifiProvisioning": "usb-connman", "wifiProvisioningMethod": "usb-connman", "areaSelection": True}
    manifest = {
        "format": 1,
        "device": "diamond3",
        "version": prepare.VERSION,
        "sourceRevision": prepare.SOURCE_REVISION,
        "hosted": True,
        "requiresApplicationStart": False,
        "daemonSha256": "5390dac78ef73c59f0679eefbd9fae75f7c5a6e6639bec006c86b23ca5640e9e",
        "preserveRootHashBeforeApply": True,
        "releasePublicKey": prepare.PUBLIC_KEY,
        "files": assets,
        "capabilities": capabilities,
    }
    catalog = {
        "format": 1,
        "kind": "thaw-browser-installer",
        "device": "diamond3",
        "web_version": web_version,
        "firmware_version": prepare.VERSION,
        "archive": {"name": archive_name, "size": len(archive_bytes), "sha256": prepare.digest(archive_bytes)},
        "files": {
            path: {"sha256": prepare.digest(data), "size": len(data), "mode": 0o644}
            for path, data in sorted(files.items())
        },
        "capabilities": capabilities,
        "preparedManifest": manifest,
    }
    catalog_path = output / f"thaw-usb-web-v{web_version}.json"
    catalog_path.write_text(json.dumps(catalog, indent=2, sort_keys=True) + "\n")
    return {
        "archive": str(archive),
        "catalog": str(catalog_path),
        "sha256": catalog["archive"]["sha256"],
        "size": len(archive_bytes),
        "files": len(files),
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--bundle", required=True, type=Path)
    parser.add_argument("--recovery-dir", required=True, type=Path)
    parser.add_argument("--cache", required=True, type=Path)
    parser.add_argument("--output", required=True, type=Path)
    parser.add_argument("--web-version", default="1.6.0")
    args = parser.parse_args()
    prepare.require(
        __import__("re").fullmatch(r"[0-9]+\.[0-9]+\.[0-9]+", args.web_version), "Invalid web release version"
    )
    print(json.dumps(package(args.output, args.bundle, args.recovery_dir, args.cache, args.web_version), indent=2))


if __name__ == "__main__":
    main()
