import test from "node:test";
import assert from "node:assert/strict";
import { gzipSync, gunzipSync } from "node:zlib";
import { prepareFirmwareInitramfs } from "./initramfs.mjs";
import { sha256 } from "./verify.mjs";

const oldBundle = new TextEncoder().encode("signed original bundle");
const nextBundle = new TextEncoder().encode("signed new firmware bundle with different size");
function entry(name, body = new Uint8Array(), mode = 0o100644) {
  const text = new TextEncoder().encode(`${name}\0`);
  const fields = [1, mode, 0, 0, 1, 0, body.length, 0, 0, 0, 0, text.length, 0];
  const header = new TextEncoder().encode(`070701${fields.map((n) => n.toString(16).padStart(8, "0")).join("")}`);
  const pad = (n) => new Uint8Array((4 - (n % 4)) % 4);
  return Buffer.concat([header, text, pad(header.length + text.length), body, pad(body.length)]);
}
function fixture(extra = []) {
  return gzipSync(
    Buffer.concat([
      entry("bin/busybox", new Uint8Array([1, 2, 3]), 0o100755),
      entry("init", new Uint8Array([4, 5]), 0o100755),
      entry("board-init.sh", new Uint8Array([6, 7])),
      entry("bundle.tgz", oldBundle),
      ...extra,
      entry("TRAILER!!!"),
    ]),
  );
}
function records(compressed) {
  const data = gunzipSync(compressed);
  const result = new Map();
  for (let offset = 0; offset < data.length;) {
    const size = parseInt(data.toString("ascii", offset + 54, offset + 62), 16);
    const nameSize = parseInt(data.toString("ascii", offset + 94, offset + 102), 16);
    const name = data.toString("utf8", offset + 110, offset + 110 + nameSize - 1);
    const start = (offset + 110 + nameSize + 3) & ~3;
    const end = (start + size + 3) & ~3;
    result.set(name, { raw: data.subarray(offset, end), body: data.subarray(start, start + size) });
    offset = end;
    if (name === "TRAILER!!!") break;
  }
  return result;
}

test("RAM assembly changes only the authenticated bundle member", async () => {
  const source = fixture();
  const result = await prepareFirmwareInitramfs(source, nextBundle, { embeddedBundleSha256: await sha256(oldBundle) });
  const before = records(source),
    after = records(result);
  assert.deepEqual([...before.keys()], [...after.keys()]);
  assert.deepEqual(after.get("bundle.tgz").body, Buffer.from(nextBundle));
  for (const [name, record] of before) if (name !== "bundle.tgz") assert.deepEqual(after.get(name).raw, record.raw);
});

test("RAM assembly rejects a changed embedded bundle, duplicate path or traversal", async () => {
  const options = { embeddedBundleSha256: await sha256(oldBundle) };
  await assert.rejects(
    prepareFirmwareInitramfs(fixture(), nextBundle, { embeddedBundleSha256: "0".repeat(64) }),
    /does not match/,
  );
  for (const extra of [entry("bundle.tgz", oldBundle), entry("../init"), entry("/init")]) {
    await assert.rejects(prepareFirmwareInitramfs(fixture([extra]), nextBundle, options), /path/);
  }
});

test("RAM assembly rejects incomplete and malformed templates", async () => {
  const options = { embeddedBundleSha256: await sha256(oldBundle) };
  await assert.rejects(
    prepareFirmwareInitramfs(gzipSync(entry("bundle.tgz", oldBundle)), nextBundle, options),
    /Incomplete/,
  );
  await assert.rejects(prepareFirmwareInitramfs(gzipSync(new Uint8Array(111)), nextBundle, options), /Unsupported/);
  await assert.rejects(prepareFirmwareInitramfs(fixture(), nextBundle, {}), /metadata/);
});
