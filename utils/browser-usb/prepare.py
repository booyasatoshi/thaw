#!/usr/bin/env python3
"""Prepare the existing signed Gen 3 setup bundle for the browser trial.

Builds the same deterministic newc layout as unfr0zen-core::initramfs without
reading any thermostat or copying another unit's configuration. USB transport
and installation are separate; this helper performs no device operations.
"""

import argparse
import base64
import gzip
import hashlib
import io
import json
import os
import re
import stat
import struct
import tarfile
import urllib.request
from pathlib import Path

from nacl.signing import VerifyKey

ROOT = Path(__file__).resolve().parents[2]
SOURCE_REVISION = "c524be9aa19a1acb0ba2398126724782bb17ff58"
VERSION = "v1.13.0"
BUNDLE_SHA256 = "00dcd1277663d213a211860cff24e422b96e2c0a8d60e4ba9e9ceb61a8740a00"
PUBLIC_KEY = "Q3TqRhSnCC+6omNxnpjnJKSMJW+tAC/mzSJlAMDXmsA="
OFFICIAL_SHA256 = "abbde0ce71d8764067ddc982b8ac4f49d27ad3d2587b44d92c55c8a73a5fe826"
BUSYBOX_SHA256 = "8b35210e08d559ecc0ddb660dd96f6f9694f69eb27f1dc608f5eeda56d94509e"
BUSYBOX_URL = "https://snapshot.debian.org/file/188a1b20b6150354ee95a5a6405d826e3e6fdaa5"


def digest(data):
    return hashlib.sha256(data).hexdigest()


def require(condition, message):
    if not condition:
        raise ValueError(message)


def private_file(path, data):
    fd = os.open(path, os.O_WRONLY | os.O_CREAT | os.O_TRUNC, 0o600)
    with os.fdopen(fd, "wb") as output:
        output.write(data)
    os.chmod(path, 0o600)


def verify_bundle(path):
    data = path.read_bytes()
    require(digest(data) == BUNDLE_SHA256, "Select the original signed Thaw 1.13.0 bundle")
    with tarfile.open(fileobj=io.BytesIO(data), mode="r:gz") as archive:
        members = archive.getmembers()
        names = [member.name for member in members]
        require(len(names) == len(set(names)), "Duplicate archive member")
        require(all(member.isfile() for member in members), "Unexpected archive entry type")
        files = {member.name: archive.extractfile(member).read() for member in members}
        manifest_bytes = files["manifest.json"]
        signature = base64.b64decode(files["manifest.sig"].strip(), validate=True)
        VerifyKey(base64.b64decode(PUBLIC_KEY)).verify(manifest_bytes, signature)
        manifest = json.loads(manifest_bytes)
        require(
            manifest["format"] == 1 and manifest["device"] == "diamond3" and manifest["version"] == VERSION,
            "Bundle metadata does not match the trial",
        )
        require(set(files) == set(manifest["files"]) | {"manifest.json", "manifest.sig"}, "Bundle file set differs")
        for member in members:
            if member.name not in manifest["files"]:
                continue
            expected = manifest["files"][member.name]
            require(digest(files[member.name]) == expected["sha256"], f"Digest differs: {member.name}")
            require(member.mode == expected["mode"], f"Mode differs: {member.name}")
    return data, manifest


def ar_member(data, prefix):
    require(data.startswith(b"!<arch>\n"), "Not an ar package")
    offset = 8
    while offset + 60 <= len(data):
        header = data[offset : offset + 60]
        name = header[:16].decode("ascii").strip().rstrip("/")
        size = int(header[48:58].decode("ascii").strip())
        require(header[58:60] == b"`\n" and offset + 60 + size <= len(data), "Invalid ar member")
        body = data[offset + 60 : offset + 60 + size]
        if name.startswith(prefix):
            return body
        offset += 60 + size + size % 2
    raise ValueError(f"Package has no {prefix}")


def busybox(cache):
    package = cache / "busybox-static_1.37.0-6+b9_armhf.deb"
    if not package.exists():
        request = urllib.request.Request(BUSYBOX_URL, headers={"User-Agent": "Thaw-browser-trial"})
        with urllib.request.urlopen(request, timeout=60) as response:
            data = response.read(4 * 1024 * 1024)
        require(digest(data) == BUSYBOX_SHA256, "Busybox package digest differs")
        private_file(package, data)
    data = package.read_bytes()
    require(digest(data) == BUSYBOX_SHA256, "Busybox package digest differs")
    with tarfile.open(fileobj=io.BytesIO(ar_member(data, "data.tar")), mode="r:*") as archive:
        binary = archive.extractfile("./usr/bin/busybox").read()
    require(binary[:4] == b"\x7fELF" and struct.unpack_from("<H", binary, 18)[0] == 40, "Busybox is not ARM ELF")
    return binary


def cpio_entry(name, mode, data=b"", rdev=(0, 0)):
    return {"name": name, "mode": mode, "data": data, "rdev": rdev}


def cpio(entries):
    output = bytearray()
    trailer = cpio_entry("TRAILER!!!", 0)
    for inode, entry in enumerate([*entries, trailer], start=1):
        name = entry["name"].encode("utf-8")
        fields = [inode, entry["mode"], 0, 0, 1, 0, len(entry["data"]), 0, 0, *entry["rdev"], len(name) + 1, 0]
        output.extend(b"070701" + b"".join(f"{field:08x}".encode("ascii") for field in fields))
        output.extend(name + b"\0")
        output.extend(b"\0" * (-len(output) % 4))
        output.extend(entry["data"])
        output.extend(b"\0" * (-len(output) % 4))
    return bytes(output)


def initramfs(binary, files):
    entries = [cpio_entry(name, stat.S_IFDIR | 0o755) for name in ["bin", "dev", "lib", "mnt", "proc", "sys"]]
    entries.extend(
        [
            cpio_entry("dev/console", stat.S_IFCHR | 0o600, rdev=(5, 1)),
            cpio_entry("bin/busybox", stat.S_IFREG | 0o755, binary),
            cpio_entry("bin/sh", stat.S_IFLNK | 0o777, b"busybox"),
            cpio_entry("init", stat.S_IFREG | 0o755, (ROOT / "platform/common/imx6/initramfs-init").read_bytes()),
        ]
    )
    entries.extend(cpio_entry(name, stat.S_IFREG | 0o644, data) for name, data in sorted(files.items()))
    return gzip.compress(cpio(entries), compresslevel=6, mtime=0)


def settings():
    # Missing root_hash makes the signed apply engine reject these settings
    # before writing. The browser must add this same unit's existing shadow
    # hash in RAM before invoking apply. No credential is created.
    return {
        "version": VERSION,
        "ntp_server": None,
        "backplate_sim": False,
        "block_cloud": False,
        "mqtt": {
            "url": "tcp://127.0.0.1:1883",
            "user": None,
            "password": None,
            "tls": False,
            "ca": None,
            "entity_root": None,
        },
        "panel": True,
        "ble_beacons": False,
        "matter": None,
        "thread": False,
        "zigbee": False,
        "wwn_boiler": False,
        "doom": False,
        "external_temperature": False,
        "dark_theme": False,
        "ssh": False,
        "ssh_public_key": None,
        "ssh_key_only": False,
        "usb_shell": False,
        "unsigned_updates": False,
        "device_name": None,
        "pki": None,
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--bundle", type=Path, required=True)
    parser.add_argument("--serial", required=True)
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--recovery-dir", type=Path, default=ROOT / "build")
    args = parser.parse_args()
    require(re.fullmatch(r"[A-Za-z0-9_-]{8,64}", args.serial), "Expected thermostat serial is invalid")
    output = args.output.resolve()
    output.mkdir(parents=True, exist_ok=True, mode=0o700)
    os.chmod(output, 0o700)
    previous = output / "assets.json"
    if previous.exists():
        require(
            json.loads(previous.read_text())["expectedSerial"] == args.serial,
            "Output belongs to a different thermostat; use a separate trial directory",
        )
    require(
        (ROOT / "utils/bundle/release.pub").read_text().strip() == PUBLIC_KEY,
        "The checkout release key differs from this fixed trial",
    )
    bundle, release = verify_bundle(args.bundle)
    official = (args.recovery_dir / "u-boot-sdp-official.hab").read_bytes()
    require(digest(official) == OFFICIAL_SHA256, "Official loader is not the source-pinned signed image")
    recovery = (args.recovery_dir / "u-boot-recovery.bin").read_bytes()
    record_path = args.recovery_dir / "u-boot-recovery.json"
    recovery_record = json.loads(record_path.read_text())
    require(recovery_record["image_sha256"] == digest(recovery), "Recovery build record differs")
    require(b"usb_recovery_acm_fastboot" in recovery, "Recovery image lacks the expected USB composite setup")
    options = settings()
    options_bytes = (json.dumps(options, indent=2) + "\n").encode("utf-8")
    private_file(output / "options.json", options_bytes)
    ramdisk = initramfs(
        busybox(output),
        {
            "board-init.sh": (ROOT / "platform/diamond3/initramfs-board.sh").read_bytes(),
            "bundle.tgz": bundle,
            "options.json": options_bytes,
        },
    )
    files = {}
    for key, name, data in [
        ("official", "official.hab", official),
        ("recovery", "recovery.bin", recovery),
        ("initramfs", "initramfs.cpio.gz", ramdisk),
        ("bundle", "bundle.tgz", bundle),
    ]:
        private_file(output / name, data)
        files[key] = {"path": name, "sha256": digest(data), "size": len(data)}
    private_file(output / "recovery-build.json", record_path.read_bytes())
    manifest = {
        "format": 1,
        "device": "diamond3",
        "version": VERSION,
        "expectedSerial": args.serial,
        "sourceRevision": SOURCE_REVISION,
        "files": files,
        "releasePublicKey": PUBLIC_KEY,
        "verifiedReleaseFiles": len(release["files"]),
        "preserveRootHashBeforeApply": True,
        "trialConfiguration": {
            "mqtt": "isolated loopback endpoint on the thermostat; intentionally offline",
            "panel": True,
            "ssh": False,
            "usbShell": False,
            "rootPassword": "must preserve this unit's existing shadow hash in RAM before apply",
            "optionalRadios": False,
        },
    }
    private_file(output / "assets.json", (json.dumps(manifest, indent=2) + "\n").encode("utf-8"))
    print(
        json.dumps(
            {
                "output": str(output),
                "device": "diamond3",
                "version": VERSION,
                "expectedSerial": args.serial,
                "files": files,
                "verifiedReleaseFiles": len(release["files"]),
            },
            indent=2,
        )
    )


if __name__ == "__main__":
    main()
