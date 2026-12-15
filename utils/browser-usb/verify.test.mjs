import test from "node:test";
import assert from "node:assert/strict";
import { gzipSync } from "node:zlib";
import { RELEASE, releaseTarget, sha256, verifyRelease } from "./verify.mjs";

const encode = (value) => new TextEncoder().encode(value);
function tar(members, { badChecksum = false, terminator = true } = {}) {
  const chunks = [];
  for (const [name, body, mode = 0o644] of members) {
    const header = new Uint8Array(512);
    const put = (offset, value) => header.set(encode(value), offset);
    const split = name.length > 100 ? name.lastIndexOf("/") : -1;
    put(0, split >= 0 ? name.slice(split + 1) : name);
    if (split >= 0) put(345, name.slice(0, split));
    put(100, `${mode.toString(8).padStart(7, "0")}\0`);
    put(124, `${body.length.toString(8).padStart(11, "0")}\0`);
    header.fill(32, 148, 156);
    header[156] = 48;
    put(257, "ustar\0");
    put(263, "00");
    const sum = header.reduce((total, value) => total + value, 0);
    put(148, `${sum.toString(8).padStart(6, "0")}\0 `);
    if (badChecksum) header[0] ^= 1;
    chunks.push(header, body, new Uint8Array((512 - (body.length % 512)) % 512));
  }
  if (terminator) chunks.push(new Uint8Array(1024));
  return new Uint8Array(Buffer.concat(chunks));
}
async function fixture({ mutateManifest, mutateMembers, tarOptions } = {}) {
  const files = [
    ["assets/nestlocal", encode("fixture daemon"), 0o755],
    [`overlays/${"long-directory-".repeat(8)}/test`, encode("fixture configuration"), 0o644],
  ];
  const manifest = {
    format: 1,
    device: RELEASE.device,
    version: "v9.8.7",
    files: Object.fromEntries(
      await Promise.all(files.map(async ([name, body, mode]) => [name, { sha256: await sha256(body), mode }])),
    ),
    directories: {},
  };
  mutateManifest?.(manifest);
  const members = [
    ["manifest.json", encode(JSON.stringify(manifest))],
    ["manifest.sig", encode(Buffer.alloc(64).toString("base64"))],
    ...files,
  ];
  mutateMembers?.(members);
  const bytes = new Uint8Array(gzipSync(tar(members, tarOptions)));
  const target = {
    ...RELEASE,
    version: "v9.8.7",
    size: bytes.length,
    sha256: await sha256(bytes),
    daemonSha256: await sha256(files[0][1]),
  };
  return { bytes, target, manifest };
}

test("variable signed inventories and ustar prefixes use the selected release", async (t) => {
  const f = await fixture();
  // The trusted production key stays fixed; this fixture isolates inventory
  // validation from signature validity, which is checked separately below.
  t.mock.method(crypto.subtle, "verify", async (algorithm) => {
    assert.equal(algorithm, "Ed25519");
    return true;
  });
  assert.deepEqual(await verifyRelease(f.bytes, f.target), f.manifest);
});

test("another public key, unsafe size and inconsistent archive metadata are rejected", async () => {
  const f = await fixture();
  for (const changes of [
    { publicKey: Buffer.alloc(32).toString("base64") },
    { size: 65 * 1024 * 1024 },
    { device: "j49" },
    { version: "not-a-version" },
  ])
    assert.throws(() => releaseTarget({ ...f.target, ...changes }), /metadata|untrusted/);
  await assert.rejects(verifyRelease(f.bytes, { ...f.target, sha256: "0".repeat(64) }), /digest or size/);
});

test("an invalid signature cannot authenticate a correctly hashed archive", async () => {
  const f = await fixture();
  await assert.rejects(verifyRelease(f.bytes, f.target), /signature/);
});

test("member hashes, modes, complete inventory and signed daemon identity remain mandatory", async (t) => {
  t.mock.method(crypto.subtle, "verify", async () => true);
  for (const options of [
    {
      mutateMembers: (members) => {
        members[2][1] = encode("modified daemon");
      },
    },
    {
      mutateMembers: (members) => {
        members[3][2] = 0o755;
      },
    },
    {
      mutateMembers: (members) => {
        members.push(["extra-file", encode("extra")]);
      },
    },
    {
      mutateManifest: (manifest) => {
        manifest.version = "v1.0.0";
      },
    },
  ]) {
    const f = await fixture(options);
    await assert.rejects(verifyRelease(f.bytes, f.target), /member verification|metadata/);
  }
  const f = await fixture();
  await assert.rejects(verifyRelease(f.bytes, { ...f.target, daemonSha256: "f".repeat(64) }), /signed daemon/);
});

test("unsafe paths, invalid tar checksums and incomplete terminators are rejected", async (t) => {
  t.mock.method(crypto.subtle, "verify", async () => true);
  for (const options of [
    {
      mutateMembers: (members) => {
        members[2][0] = "../outside";
      },
    },
    { tarOptions: { badChecksum: true } },
    { tarOptions: { terminator: false } },
  ]) {
    const f = await fixture(options);
    await assert.rejects(verifyRelease(f.bytes, f.target), /archive/);
  }
});

test("signed directory metadata rejects unsafe paths, modes and excessive inventories", async (t) => {
  t.mock.method(crypto.subtle, "verify", async () => true);
  for (const directories of [
    null,
    { "../outside": 0o755 },
    { "overlays/test": 0o4755 },
    [],
    Object.fromEntries(Array.from({ length: 65 }, (_, index) => [`overlays/path${index}`, 0o755])),
  ]) {
    const f = await fixture({
      mutateManifest: (manifest) => {
        manifest.directories = directories;
      },
    });
    await assert.rejects(verifyRelease(f.bytes, f.target), /directory metadata/);
  }
});
