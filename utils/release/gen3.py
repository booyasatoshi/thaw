#!/usr/bin/env python3
"""Build and authenticate the Gen3 release inventory without executing payloads.

The build job has no signing key. Only ``sign`` reads UNFR0ZEN_BUNDLE_KEY;
that command runs the reviewed signing/package scripts, never a compiler or
thermostat executable. All downloaded baseline bytes have committed digest pins.
"""

from __future__ import annotations

import argparse
import base64
import gzip
import hashlib
import io
import json
import os
import re
import shutil
import struct
import subprocess
import tarfile
import tempfile
import urllib.request
from pathlib import Path, PurePosixPath

ROOT = Path(__file__).resolve().parents[2]
LOCK = ROOT / "utils/release/gen3-lock.json"
VERSION = re.compile(r"v(\d+)\.(\d+)\.(\d+)")
MAX_ARCHIVE = 64 * 1024 * 1024
MAX_EXPANDED = 128 * 1024 * 1024
REPLACEMENTS = {
    "assets/nestlocal": ("build/nestlocal-armv7", 0o755),
    "bin/unfr0zen-apply": ("build/unfr0zen-apply-armv7", 0o755),
    "assets/custom-screen.o": ("build/custom-screen.o", 0o644),
    "assets/custom-screen-legacy.o": ("build/custom-screen-legacy.o", 0o644),
    "assets/libwakefilter.so": ("build/wakefilter/libwakefilter.so", 0o755),
    "assets/liblocalcloud.so": ("build/localcloud/liblocalcloud.so", 0o755),
    "scripts/pre-setup.sh": ("platform/diamond3/bundle/pre-setup.sh", 0o755),
    "scripts/post-setup.sh": ("platform/diamond3/bundle/post-setup.sh", 0o755),
    "overlays/thread/etc/init.d/nestlocal-thread": ("crates/nestlocal/rootfs/thread.init", 0o755),
    "overlays/thread/nestlabs/sbin/thread-rcp": ("build/thread/thread-rcp", 0o755),
    "overlays/doom/nestlabs/sbin/unfr0zen-doom": ("crates/nestlocal/rootfs/doom.sh", 0o755),
    "overlays/boot/nestlabs/share/images/G_splash_88px.png": ("assets/boot/boot-splash.png", 0o644),
    "overlays/boot/nestlabs/share/images/G_animation_168frames_94px.png": ("assets/boot/boot-animation.png", 0o644),
}


def require(value, reason):
    if not value:
        raise ValueError(reason)


def digest(data):
    return hashlib.sha256(data).hexdigest()


def run(*args, **kwargs):
    return subprocess.check_output(args, cwd=ROOT, **kwargs)


def git(*args):
    return run("git", *args).decode().strip()


def json_bytes(value):
    return (json.dumps(value, indent=2, sort_keys=True) + "\n").encode()


def canonical(name):
    path = PurePosixPath(name)
    return (
        bool(name)
        and str(path) == name
        and not path.is_absolute()
        and ".." not in path.parts
        and "\\" not in name
        and "\x00" not in name
    )


def verify_signature(data, signature, public_key):
    key = base64.b64decode(public_key.strip(), validate=True)
    require(len(key) == 32, "Invalid Ed25519 public key")
    signature = base64.b64decode(signature.strip(), validate=True)
    require(len(signature) == 64, "Invalid Ed25519 signature")
    with tempfile.TemporaryDirectory() as folder:
        folder = Path(folder)
        (folder / "key.der").write_bytes(bytes.fromhex("302a300506032b6570032100") + key)
        (folder / "data").write_bytes(data)
        (folder / "sig").write_bytes(signature)
        result = subprocess.run(
            [
                "openssl",
                "pkeyutl",
                "-verify",
                "-rawin",
                "-pubin",
                "-keyform",
                "DER",
                "-inkey",
                str(folder / "key.der"),
                "-in",
                str(folder / "data"),
                "-sigfile",
                str(folder / "sig"),
            ],
            capture_output=True,
            check=False,
        )
        require(result.returncode == 0, "Ed25519 signature did not authenticate")


def no_duplicate_keys(items):
    result = {}
    for name, value in items:
        require(name not in result, f"Duplicate JSON key: {name}")
        result[name] = value
    return result


def unpack(data, version, public_key=None):
    require(len(data) <= MAX_ARCHIVE, "Bundle exceeds compressed size limit")
    files, modes = {}, {}
    total = 0
    with tarfile.open(fileobj=io.BytesIO(data), mode="r:gz") as archive:
        for member in archive:
            require(len(files) < 64, "Bundle exceeds member limit")
            require(member.isfile() and canonical(member.name), "Bundle contains a noncanonical or nonregular member")
            require(
                member.name not in files and 0 <= member.size <= MAX_ARCHIVE, "Duplicate or oversized bundle member"
            )
            total += member.size
            require(total <= MAX_EXPANDED, "Bundle exceeds expanded size limit")
            require(member.mode in (0o644, 0o755), "Unexpected payload permissions")
            files[member.name] = archive.extractfile(member).read()
            modes[member.name] = member.mode
    manifest_bytes = files.pop("manifest.json")
    signature = files.pop("manifest.sig", None)
    if public_key is not None:
        require(signature is not None, "Bundle is unsigned")
        verify_signature(manifest_bytes, signature, public_key)
    else:
        require(signature is None, "Build candidate is already signed")
    manifest = json.loads(manifest_bytes, object_pairs_hook=no_duplicate_keys)
    require(set(manifest) == {"format", "device", "version", "files", "directories"}, "Unexpected manifest fields")
    require(
        manifest["format"] == 1 and manifest["device"] == "diamond3" and manifest["version"] == version,
        "Bundle identity differs",
    )
    require(set(files) == set(manifest["files"]), "Bundle inventory differs from manifest")
    for name, body in files.items():
        require(manifest["files"][name] == {"sha256": digest(body), "mode": modes[name]}, f"Payload differs: {name}")
    for name, mode in manifest["directories"].items():
        require(
            canonical(name) and name.startswith("overlays/") and type(mode) is int and mode == 0o755,
            "Unexpected overlay directory",
        )
    return manifest, files


def pack(version, files, directories):
    manifest = {
        "format": 1,
        "device": "diamond3",
        "version": version,
        "files": {name: {"sha256": digest(body), "mode": mode} for name, (mode, body) in sorted(files.items())},
        "directories": directories,
    }
    entries = {"manifest.json": (0o644, json_bytes(manifest)), **dict(sorted(files.items()))}
    stream = io.BytesIO()
    with tarfile.open(fileobj=stream, mode="w", format=tarfile.USTAR_FORMAT) as archive:
        for name, (mode, data) in entries.items():
            member = tarfile.TarInfo(name)
            member.mode, member.size, member.mtime = mode, len(data), 0
            archive.addfile(member, io.BytesIO(data))
    target = io.BytesIO()
    with gzip.GzipFile(fileobj=target, filename="", mode="wb", compresslevel=9, mtime=0) as zipped:
        zipped.write(stream.getvalue())
    return target.getvalue()


def load_lock():
    return json.loads(LOCK.read_bytes())


def retained_groups(lock):
    return {name: group for group in lock["retained_groups"].values() for name in group["payloads"]}


def source_equivalence(lock):
    revision = lock["baseline"]["revision"]
    for name, group in lock["retained_groups"].items():
        paths = group["source_paths"]
        require(
            not git("diff", "--name-only", revision, "HEAD", "--", *paths),
            f"Retained {name} sources changed since the pinned baseline; rebuild them and review the release lock",
        )
        require(not git("diff", "HEAD", "--name-only", "--", *paths), f"Retained {name} has uncommitted source changes")


def fetch(url, expected, path):
    if path.exists():
        body = path.read_bytes()
    else:
        with urllib.request.urlopen(url, timeout=120) as response:
            body = response.read(MAX_ARCHIVE + 1)
        require(len(body) <= MAX_ARCHIVE, "Downloaded input exceeds size limit")
        require(digest(body) == expected, f"Pinned download differs: {path.name}")
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_bytes(body)
    require(digest(body) == expected, f"Pinned cached input differs: {path.name}")
    return body


def baseline(work, lock):
    old = lock["baseline"]
    url = f"https://github.com/{lock['repository']}/releases/download/{old['version']}/"
    name = f"unfr0zen-ota-diamond3-{old['version']}.tgz"
    bundle = fetch(url + name, old["bundle_sha256"], work / "inputs" / name)
    name = f"thaw-{old['version']}-build-provenance.json"
    provenance = json.loads(fetch(url + name, old["provenance_sha256"], work / "inputs" / name))
    public_key = (ROOT / "utils/bundle/release.pub").read_bytes()
    manifest, files = unpack(bundle, old["version"], public_key)
    require(set(files) == set(REPLACEMENTS) | set(retained_groups(lock)), "Pinned baseline has an unexpected inventory")
    require(
        provenance["version"] == old["version"]
        and provenance["device"] == "diamond3"
        and set(provenance["payloads"]) == set(files),
        "Baseline provenance identity differs",
    )
    for name, body in files.items():
        item = provenance["payloads"][name]
        require(
            item["sha256"] == digest(body)
            and item["bytes"] == len(body)
            and (int(item["mode"], 8) if isinstance(item["mode"], str) else item["mode"])
            == manifest["files"][name]["mode"],
            "Baseline provenance differs from signed bytes",
        )
    source_equivalence(lock)
    return manifest, files


def prepare(work):
    lock = load_lock()
    _, files = baseline(work, lock)
    radio = work / "radio.bin"
    radio.parent.mkdir(parents=True, exist_ok=True)
    radio.write_bytes(files["overlays/thread/usr/share/nestlocal/thread-rcp.bin"])
    print(f"Authenticated {lock['baseline']['version']} baseline and unchanged optional sources")


def verify_elf(path, kind):
    data = path.read_bytes()
    require(
        data[:6] == b"\x7fELF\x01\x01" and len(data) >= 52 and int.from_bytes(data[18:20], "little") == 40,
        f"Not a little-endian ARM32 ELF: {path}",
    )
    elf_type = int.from_bytes(data[16:18], "little")
    require(elf_type == (1 if kind == "object" else 3 if kind == "library" else 2), f"Unexpected ARM ELF type: {path}")
    phoff = int.from_bytes(data[28:32], "little")
    phsize = int.from_bytes(data[42:44], "little")
    phnum = int.from_bytes(data[44:46], "little")
    require(phoff + phsize * phnum <= len(data), f"Truncated ELF program headers: {path}")
    dynamic = any(
        int.from_bytes(data[phoff + i * phsize : phoff + i * phsize + 4], "little") == 3 for i in range(phnum)
    )
    require(kind != "static" or not dynamic, f"Expected a static ARM executable: {path}")
    versions = run("readelf", "--version-info", str(path)).decode()
    for version in re.findall(r"GLIBC_(\d+(?:\.\d+)+)", versions):
        require(tuple(map(int, version.split("."))) <= (2, 19), f"Unsupported glibc requirement {version}: {path}")


def build_candidate(work, version):
    lock = load_lock()
    old, files = baseline(work, lock)
    require(
        (work / "radio.bin").read_bytes() == files["overlays/thread/usr/share/nestlocal/thread-rcp.bin"],
        "Embedded radio input differs from the authenticated baseline",
    )
    require(not git("status", "--porcelain", "--untracked-files=normal"), "Production source checkout must be clean")
    for name, (source, mode) in REPLACEMENTS.items():
        path = ROOT / source
        require(path.is_file() and not path.is_symlink(), f"Missing source-built payload: {source}")
        if source.endswith(".o"):
            verify_elf(path, "object")
        elif source.endswith(".so"):
            verify_elf(path, "library")
        elif source.startswith("build/"):
            verify_elf(path, "static" if name == "bin/unfr0zen-apply" else "executable")
        require(mode == old["files"][name]["mode"], f"Payload mode changes require a reviewed migration: {name}")
        files[name] = path.read_bytes()
    art = json.loads((ROOT / "assets/boot/manifest.json").read_bytes())
    require(digest((ROOT / "assets/boot" / art["source"]).read_bytes()) == art["source_sha256"], "Boot master differs")
    for name in ("boot-splash.png", "boot-animation.png"):
        require(
            digest((ROOT / "assets/boot" / name).read_bytes()) == art["images"][name]["sha256"], "Boot artwork differs"
        )
    packed = pack(
        version, {name: (old["files"][name]["mode"], body) for name, body in sorted(files.items())}, old["directories"]
    )
    manifest, checked = unpack(packed, version)
    require(checked == files, "Unsigned bundle round trip differs")
    revision = git("rev-parse", "HEAD")
    provenance = {
        "schema_version": 1,
        "repository": lock["repository"],
        "device": "diamond3",
        "version": version,
        "source_revision": revision,
        "source_tree": git("rev-parse", "HEAD^{tree}"),
        "source_has_tracked_changes": False,
        "baseline": lock["baseline"],
        "retained_source_guards": lock["retained_groups"],
        "boot_asset_manifest": art,
        "build": {
            "system": "github-actions" if os.environ.get("GITHUB_ACTIONS") == "true" else "local",
            "run_url": f"https://github.com/{lock['repository']}/actions/runs/{os.environ['GITHUB_RUN_ID']}"
            if os.environ.get("GITHUB_RUN_ID", "").isdigit()
            else None,
            "tool_versions": {
                tool: run(*command).decode().splitlines()[0]
                for tool, command in {
                    "rust": ["rustc", "--version"],
                    "cargo_zigbuild": [
                        "python3",
                        "-c",
                        "from importlib.metadata import version; print(version('cargo-zigbuild'))",
                    ],
                    "zig": ["python3", "-m", "ziglang", "version"],
                    "clang": ["clang", "--version"],
                    "openssl": ["openssl", "version"],
                    "python": ["python3", "--version"],
                }.items()
            },
        },
        "targets": {"daemon": "armv7-unknown-linux-gnueabihf.2.19", "apply": "armv7-unknown-linux-musleabihf"},
        "optional_assets": {
            "embedded_gen3_radio_sha256": digest((work / "radio.bin").read_bytes()),
            "gen2_radio_embedded": False,
            "zigbee_wake_modules_embedded": False,
        },
        "payloads": {
            name: {
                "sha256": digest(body),
                "bytes": len(body),
                "mode": manifest["files"][name]["mode"],
                **(
                    {"source": REPLACEMENTS[name][0], "source_revision": revision}
                    if name in REPLACEMENTS
                    else {
                        "retained_from": lock["baseline"]["version"],
                        "baseline_bundle_sha256": lock["baseline"]["bundle_sha256"],
                    }
                ),
            }
            for name, body in sorted(files.items())
        },
        "unsigned_bundle_sha256": digest(packed),
    }
    target = work / "unsigned"
    target.mkdir(parents=True, exist_ok=False)
    (target / f"unfr0zen-ota-diamond3-{version}.tgz").write_bytes(packed)
    (target / f"thaw-{version}-build-provenance.json").write_bytes(json_bytes(provenance))
    print(
        f"Built {version}: {len(REPLACEMENTS)} current-source payloads, {len(retained_groups(lock))} authenticated retained payloads"
    )


def check_candidate(folder, version, signed=False):
    lock = load_lock()
    require(not git("status", "--porcelain", "--untracked-files=normal"), "Release verifier checkout must be clean")
    old, old_files = baseline(ROOT / ".work/release-verification", lock)
    name = f"unfr0zen-ota-diamond3-{version}.tgz"
    data = (folder / name).read_bytes()
    key = (ROOT / "utils/bundle/release.pub").read_bytes() if signed else None
    manifest, files = unpack(data, version, key)
    require(set(files) == set(REPLACEMENTS) | set(retained_groups(lock)), "Candidate payload inventory differs")
    require(manifest["directories"] == old["directories"], "Candidate overlay directory inventory differs")
    for name in retained_groups(lock):
        require(
            files[name] == old_files[name] and manifest["files"][name] == old["files"][name],
            f"Retained payload differs from the authenticated baseline: {name}",
        )
    provenance = json.loads((folder / f"thaw-{version}-build-provenance.json").read_bytes())
    require(
        provenance["source_revision"] == git("rev-parse", "HEAD")
        and provenance["source_tree"] == git("rev-parse", "HEAD^{tree}"),
        "Candidate source revision differs",
    )
    require(
        provenance["version"] == version
        and provenance["repository"] == lock["repository"]
        and provenance["device"] == "diamond3"
        and provenance["baseline"] == lock["baseline"],
        "Candidate provenance differs",
    )
    require(set(provenance["payloads"]) == set(files), "Candidate provenance inventory differs")
    for name, body in files.items():
        item = provenance["payloads"][name]
        require(
            item["sha256"] == digest(body)
            and item["bytes"] == len(body)
            and item["mode"] == manifest["files"][name]["mode"],
            "Candidate provenance payload differs",
        )
        if name in REPLACEMENTS and not REPLACEMENTS[name][0].startswith("build/"):
            require(body == (ROOT / REPLACEMENTS[name][0]).read_bytes(), f"Candidate source asset differs: {name}")
    expected_digest = provenance["signed_bundle_sha256"] if signed else provenance["unsigned_bundle_sha256"]
    require(digest(data) == expected_digest, "Candidate bundle digest differs")
    return provenance


def sign_bytes(data):
    seed = base64.b64decode(os.environ["UNFR0ZEN_BUNDLE_KEY"].strip(), validate=True)
    require(len(seed) == 32, "Signing seed has an invalid length")
    with tempfile.TemporaryDirectory() as folder:
        folder = Path(folder)
        folder.chmod(0o700)
        (folder / "key.der").write_bytes(bytes.fromhex("302e020100300506032b657004220420") + seed)
        (folder / "key.der").chmod(0o600)
        (folder / "data").write_bytes(data)
        signature = run(
            "openssl",
            "pkeyutl",
            "-sign",
            "-rawin",
            "-keyform",
            "DER",
            "-inkey",
            str(folder / "key.der"),
            "-in",
            str(folder / "data"),
        )
    return base64.b64encode(signature) + b"\n"


def sign_candidate(folder, output, version):
    provenance = check_candidate(folder, version)
    require(
        provenance["build"]["system"] == "github-actions", "Only a GitHub Actions build may be signed for production"
    )
    require(not output.exists(), "Signed output directory already exists")
    bundle = f"unfr0zen-ota-diamond3-{version}.tgz"
    subprocess.run(
        ["sh", "utils/bundle/sign.sh", "utils/bundle/release.pub", str(output), str(folder / bundle)],
        cwd=ROOT,
        check=True,
    )
    provenance["signed_bundle_sha256"] = digest((output / bundle).read_bytes())
    path = output / f"thaw-{version}-build-provenance.json"
    path.write_bytes(json_bytes(provenance))
    path.with_suffix(".sig").write_bytes(sign_bytes(path.read_bytes()))
    verify_signature(
        path.read_bytes(), path.with_suffix(".sig").read_bytes(), (ROOT / "utils/bundle/release.pub").read_bytes()
    )
    subprocess.run(["python3", "utils/bundle/package.py", str(output / bundle)], cwd=ROOT, check=True)
    shutil.copyfile(ROOT / "utils/bundle/release.pub", output / "thaw-release.pub")
    assets = sorted(output.iterdir())
    (output / "SHA256SUMS").write_text("".join(f"{digest(path.read_bytes())}  {path.name}\n" for path in assets))
    verify_release(output, version)


def verify_release(folder, version):
    expected = {
        "SHA256SUMS",
        "thaw-release.pub",
        "unfr0zen-zigbee-ota.json",
        f"unfr0zen-ota-diamond3-{version}.tgz",
        f"unfr0zen-diamond3-{version}.ota",
        f"thaw-{version}-build-provenance.json",
        f"thaw-{version}-build-provenance.sig",
    }
    require(
        {p.name for p in folder.iterdir()} == expected
        and all(p.is_file() and not p.is_symlink() for p in folder.iterdir()),
        "Release asset inventory differs",
    )
    entries = [line.split("  ", 1) for line in (folder / "SHA256SUMS").read_text().splitlines()]
    require(
        len(entries) == len(expected) - 1 and {name for _, name in entries} == expected - {"SHA256SUMS"},
        "Checksum inventory differs",
    )
    for pinned, name in entries:
        require(digest((folder / name).read_bytes()) == pinned, f"Release checksum differs: {name}")
    require(
        (folder / "thaw-release.pub").read_bytes() == (ROOT / "utils/bundle/release.pub").read_bytes(),
        "Release public key differs",
    )
    check_candidate(folder, version, signed=True)
    path = folder / f"thaw-{version}-build-provenance.json"
    verify_signature(
        path.read_bytes(), path.with_suffix(".sig").read_bytes(), (folder / "thaw-release.pub").read_bytes()
    )
    ota = (folder / f"unfr0zen-diamond3-{version}.ota").read_bytes()
    magic, total, header = struct.unpack_from("<IQI", ota)
    require(magic == 0x1BEEF11E and total == len(ota) and 0 < header < 1024, "Invalid Matter OTA header")
    payload = ota[16 + header :]
    require(hashlib.sha256(payload).digest() in ota[16 : 16 + header], "Matter OTA digest differs")
    fields = struct.unpack_from("<IHHHHHIH32sI", payload)
    require(
        fields[:3] == (0x0BEEF11E, 0x100, 56) and fields[4:6] == (0x10D6, 0x8001) and fields[-1] == len(payload),
        "Invalid Zigbee OTA header",
    )
    elements, off = {}, 56
    while off < len(payload):
        require(off + 6 <= len(payload), "Truncated OTA element")
        kind, size = struct.unpack_from("<HI", payload, off)
        off += 6
        require(kind not in elements and off + size <= len(payload), "Invalid OTA elements")
        elements[kind] = payload[off : off + size]
        off += size
    bundle = (folder / f"unfr0zen-ota-diamond3-{version}.tgz").read_bytes()
    require(set(elements) == {0, 0xF001} and elements[0] == bundle, "OTA bundle differs")
    expected_url = (
        f"https://github.com/{load_lock()['repository']}/releases/download/{version}/unfr0zen-diamond3-{version}.ota"
    )
    require(elements[0xF001].decode() == expected_url, "OTA immutable URL differs")
    index = json.loads((folder / "unfr0zen-zigbee-ota.json").read_bytes())
    require(
        len(index) == 1
        and index[0]["sha512"] == hashlib.sha512(ota).hexdigest()
        and index[0]["fileSize"] == len(ota)
        and index[0]["url"] == expected_url,
        "OTA index differs",
    )
    print(f"Verified {version}: signature, provenance, payloads, update wrappers and all checksums")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("action", choices=["prepare", "pack", "sign", "verify"])
    parser.add_argument("--work", type=Path, default=ROOT / ".work/release-gen3")
    parser.add_argument("--input", type=Path)
    parser.add_argument("--output", type=Path, default=ROOT / "dist/release")
    parser.add_argument("--version")
    args = parser.parse_args()
    if args.action == "prepare":
        prepare(args.work.resolve())
        return
    require(args.version is not None and VERSION.fullmatch(args.version), "Pass a stable vMAJOR.MINOR.PATCH --version")
    if args.action == "pack":
        build_candidate(args.work.resolve(), args.version)
    elif args.action == "sign":
        require(args.input is not None, "Pass the unsigned artifact folder with --input")
        sign_candidate(args.input.resolve(), args.output.resolve(), args.version)
    else:
        verify_release(args.output.resolve(), args.version)


if __name__ == "__main__":
    main()
