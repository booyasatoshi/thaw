"""Release boundary tests use synthetic data and a public test-only seed."""

import base64
import io
import json
import os
import shutil
import struct
import subprocess
import tarfile
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

import gen3


class BundleTests(unittest.TestCase):
    def setUp(self):
        self.files = {"assets/nestlocal": (0o755, b"test daemon"), "scripts/pre-setup.sh": (0o755, b"test script")}

    def test_pack_is_reproducible_and_preserves_modes(self):
        first = gen3.pack("v1.2.3", self.files, {"overlays/boot/nestlabs": 0o755})
        second = gen3.pack("v1.2.3", dict(reversed(list(self.files.items()))), {"overlays/boot/nestlabs": 0o755})
        self.assertEqual(first, second)
        manifest, files = gen3.unpack(first, "v1.2.3")
        self.assertEqual(files, {name: data for name, (_mode, data) in self.files.items()})
        self.assertEqual(manifest["files"]["assets/nestlocal"]["mode"], 0o755)

    def test_wrong_device_version_is_rejected(self):
        with self.assertRaisesRegex(ValueError, "identity differs"):
            gen3.unpack(gen3.pack("v1.2.3", self.files, {}), "v1.2.4")

    def mutate_tar(self, payload, callback):
        source = tarfile.open(fileobj=io.BytesIO(payload), mode="r:gz")
        output = io.BytesIO()
        with tarfile.open(fileobj=output, mode="w:gz") as target:
            for member in source:
                data = source.extractfile(member).read()
                callback(target, member, data)
        return output.getvalue()

    def test_changed_payload_is_rejected(self):
        payload = gen3.pack("v1.2.3", self.files, {})

        def change(target, member, data):
            if member.name == "assets/nestlocal":
                data = b"bad daemon!"
                member.size = len(data)
            target.addfile(member, io.BytesIO(data))

        with self.assertRaisesRegex(ValueError, "Payload differs"):
            gen3.unpack(self.mutate_tar(payload, change), "v1.2.3")

    def test_duplicate_member_is_rejected(self):
        payload = gen3.pack("v1.2.3", self.files, {})

        def duplicate(target, member, data):
            target.addfile(member, io.BytesIO(data))
            if member.name == "assets/nestlocal":
                target.addfile(member, io.BytesIO(data))

        with self.assertRaisesRegex(ValueError, "Duplicate"):
            gen3.unpack(self.mutate_tar(payload, duplicate), "v1.2.3")

    def test_traversal_and_links_are_rejected(self):
        for name, kind in [("../outside", tarfile.REGTYPE), ("assets/link", tarfile.SYMTYPE)]:
            with self.subTest(name=name):
                output = io.BytesIO()
                with tarfile.open(fileobj=output, mode="w:gz") as archive:
                    member = tarfile.TarInfo(name)
                    member.type = kind
                    archive.addfile(member, io.BytesIO())
                with self.assertRaisesRegex(ValueError, "noncanonical or nonregular"):
                    gen3.unpack(output.getvalue(), "v1.2.3")


class BoundaryTests(unittest.TestCase):
    def test_signature_checks_exact_bytes(self):
        # Deterministic, deliberately public fixture. Never a release key.
        seed = bytes(range(32))
        with tempfile.TemporaryDirectory() as folder:
            key = Path(folder) / "test-key.der"
            key.write_bytes(bytes.fromhex("302e020100300506032b657004220420") + seed)
            public = subprocess.check_output(
                ["openssl", "pkey", "-inform", "DER", "-in", str(key), "-pubout", "-outform", "DER"]
            )[-32:]
        with patch.dict(os.environ, {"UNFR0ZEN_BUNDLE_KEY": base64.b64encode(seed).decode()}):
            signature = gen3.sign_bytes(b"reviewed provenance")
        gen3.verify_signature(b"reviewed provenance", signature, base64.b64encode(public))
        with self.assertRaisesRegex(ValueError, "did not authenticate"):
            gen3.verify_signature(b"different provenance", signature, base64.b64encode(public))

    def test_cached_baseline_must_still_match_pin(self):
        with tempfile.TemporaryDirectory() as folder:
            path = Path(folder) / "cached.tgz"
            path.write_bytes(b"changed baseline")
            with self.assertRaisesRegex(ValueError, "cached input differs"):
                gen3.fetch("https://example.invalid/never-requested", gen3.digest(b"reviewed baseline"), path)

    def test_changed_optional_source_blocks_reuse(self):
        lock = {"baseline": {"revision": "a" * 40}, "retained_groups": {"radio": {"source_paths": ["radio"]}}}
        with patch.object(gen3, "git", return_value="radio/changed.c"):
            with self.assertRaisesRegex(ValueError, "sources changed"):
                gen3.source_equivalence(lock)

    def test_static_apply_rejects_dynamic_loader(self):
        # A minimal ARM ELF fixture with a PT_INTERP header.
        body = bytearray(84)
        body[:6] = b"\x7fELF\x01\x01"
        struct.pack_into("<HH", body, 16, 2, 40)
        struct.pack_into("<I", body, 28, 52)
        struct.pack_into("<HH", body, 42, 32, 1)
        struct.pack_into("<I", body, 52, 3)
        with tempfile.TemporaryDirectory() as folder:
            path = Path(folder) / "apply"
            path.write_bytes(body)
            with self.assertRaisesRegex(ValueError, "static ARM executable"):
                gen3.verify_elf(path, "static")

    def test_full_signing_and_updated_checksum_cannot_hide_provenance_tampering(self):
        seed = bytes(range(32))
        lock = gen3.load_lock()
        version = "v1.13.4"
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            (root / "utils/bundle").mkdir(parents=True)
            for script in ("sign.sh", "package.py"):
                shutil.copyfile(gen3.ROOT / "utils/bundle" / script, root / "utils/bundle" / script)
            key = root / "fixture.der"
            key.write_bytes(bytes.fromhex("302e020100300506032b657004220420") + seed)
            public = subprocess.check_output(
                ["openssl", "pkey", "-inform", "DER", "-in", str(key), "-pubout", "-outform", "DER"]
            )[-32:]
            (root / "utils/bundle/release.pub").write_bytes(base64.b64encode(public) + b"\n")
            files = {name: (mode, b"synthetic payload") for name, (_source, mode) in gen3.REPLACEMENTS.items()}
            files.update({name: (0o644, b"synthetic retained payload") for name in gen3.retained_groups(lock)})
            for source, _mode in gen3.REPLACEMENTS.values():
                if not source.startswith("build/"):
                    path = root / source
                    path.parent.mkdir(parents=True, exist_ok=True)
                    path.write_bytes(b"synthetic payload")
            unsigned = gen3.pack(version, files, {})
            manifest, bodies = gen3.unpack(unsigned, version)
            folder, output = root / "unsigned", root / "release"
            folder.mkdir()
            (folder / f"unfr0zen-ota-diamond3-{version}.tgz").write_bytes(unsigned)
            provenance = {
                "source_revision": "a" * 40,
                "source_tree": "b" * 40,
                "version": version,
                "device": "diamond3",
                "repository": lock["repository"],
                "baseline": lock["baseline"],
                "unsigned_bundle_sha256": gen3.digest(unsigned),
                "build": {"system": "github-actions"},
                "payloads": {
                    name: {"sha256": gen3.digest(body), "bytes": len(body), "mode": files[name][0]}
                    for name, body in bodies.items()
                },
            }
            (folder / f"thaw-{version}-build-provenance.json").write_bytes(gen3.json_bytes(provenance))

            def git(*arguments):
                if arguments[0] == "status":
                    return ""
                return "b" * 40 if arguments[-1] == "HEAD^{tree}" else "a" * 40

            with patch.object(gen3, "ROOT", root), patch.object(gen3, "git", git), patch.object(
                gen3, "baseline", return_value=(manifest, bodies)
            ), patch.dict(os.environ, {"UNFR0ZEN_BUNDLE_KEY": base64.b64encode(seed).decode() + "\n"}):
                gen3.sign_candidate(folder, output, version)
                for asset in output.iterdir():
                    self.assertNotIn(base64.b64encode(seed), asset.read_bytes())
                path = output / f"thaw-{version}-build-provenance.json"
                changed = json.loads(path.read_bytes())
                changed["build"]["run_url"] = "https://example.invalid/forged"
                path.write_bytes(gen3.json_bytes(changed))
                sums = output / "SHA256SUMS"
                sums.write_text(
                    "".join(
                        f"{gen3.digest(asset.read_bytes())}  {asset.name}\n"
                        for asset in sorted(output.iterdir())
                        if asset.name != "SHA256SUMS"
                    )
                )
                with self.assertRaisesRegex(ValueError, "did not authenticate"):
                    gen3.verify_release(output, version)


if __name__ == "__main__":
    unittest.main()
