// Release metadata is authenticated by Plumage; every firmware file is then
// independently checked against the manifest signed by this fixed release key.
export const RELEASE = Object.freeze({
  version: "v1.13.0",
  device: "diamond3",
  sha256: "00dcd1277663d213a211860cff24e422b96e2c0a8d60e4ba9e9ceb61a8740a00",
  size: 10184913,
  publicKey: "Q3TqRhSnCC+6omNxnpjnJKSMJW+tAC/mzSJlAMDXmsA=",
  daemonSha256: "5390dac78ef73c59f0679eefbd9fae75f7c5a6e6639bec006c86b23ca5640e9e",
});
const MAX_ARCHIVE = 64 * 1024 * 1024;
const MAX_UNPACKED = 128 * 1024 * 1024;
const MAX_FILES = 64;
const DIGEST = /^[a-f0-9]{64}$/;
const VERSION = /^v[0-9]+\.[0-9]+\.[0-9]+(?:-[A-Za-z0-9.-]+)?$/;
export async function sha256(bytes) {
  return Array.from(new Uint8Array(await crypto.subtle.digest("SHA-256", bytes)), (x) =>
    x.toString(16).padStart(2, "0"),
  ).join("");
}
const decode = (value) => Uint8Array.from(atob(value), (c) => c.charCodeAt(0));
const utf8 = (bytes) => new TextDecoder("utf-8", { fatal: true }).decode(bytes);
export function requireCheck(condition, reason) {
  if (!condition) throw new Error(reason);
}
export function releaseTarget(target = RELEASE) {
  requireCheck(
    target &&
      target.device === RELEASE.device &&
      VERSION.test(target.version || "") &&
      DIGEST.test(target.sha256 || "") &&
      Number.isSafeInteger(target.size) &&
      target.size > 0 &&
      target.size <= MAX_ARCHIVE &&
      target.publicKey === RELEASE.publicKey &&
      DIGEST.test(target.daemonSha256 || ""),
    "The selected firmware release metadata is invalid or uses an untrusted key.",
  );
  return Object.freeze({
    version: target.version,
    device: target.device,
    sha256: target.sha256,
    size: target.size,
    publicKey: RELEASE.publicKey,
    daemonSha256: target.daemonSha256,
  });
}
function relativePath(name) {
  return (
    typeof name === "string" &&
    name.length > 0 &&
    name.length <= 256 &&
    !name.includes("\\") &&
    Array.from(name).every((character) => character.codePointAt(0) >= 32 && character.codePointAt(0) !== 127) &&
    name.split("/").every((part) => part && part !== "." && part !== "..")
  );
}
async function decompress(bytes) {
  const reader = new Blob([bytes]).stream().pipeThrough(new DecompressionStream("gzip")).getReader();
  const chunks = [];
  let size = 0;
  try {
    while (true) {
      const { done, value } = await reader.read();
      if (done) break;
      size += value.byteLength;
      requireCheck(size <= MAX_UNPACKED, "The firmware archive exceeds its unpacked size limit.");
      chunks.push(value);
    }
  } catch (error) {
    await reader.cancel().catch(() => {});
    throw error;
  } finally {
    reader.releaseLock();
  }
  const data = new Uint8Array(size);
  let offset = 0;
  for (const chunk of chunks) {
    data.set(chunk, offset);
    offset += chunk.byteLength;
  }
  return data;
}
function tarEntries(data) {
  const entries = new Map();
  const field = (offset, size) => utf8(data.subarray(offset, offset + size)).split("\0")[0];
  const octal = (offset, size) => {
    const value = field(offset, size).trim();
    requireCheck(/^[0-7]+$/.test(value), "Invalid numeric firmware archive field.");
    const number = parseInt(value, 8);
    requireCheck(Number.isSafeInteger(number), "Firmware archive field exceeds its size limit.");
    return number;
  };
  let offset = 0;
  while (offset + 512 <= data.length) {
    const header = data.subarray(offset, offset + 512);
    if (header.every((byte) => byte === 0)) {
      requireCheck(
        offset + 1024 <= data.length && data.subarray(offset).every((byte) => byte === 0),
        "Incomplete firmware archive terminator.",
      );
      return entries;
    }
    const expectedChecksum = octal(offset + 148, 8);
    const checksum = header.reduce((sum, value, index) => sum + (index >= 148 && index < 156 ? 32 : value), 0);
    const prefix = field(offset + 345, 155);
    const name = `${prefix ? `${prefix}/` : ""}${field(offset, 100)}`;
    const size = octal(offset + 124, 12);
    const mode = octal(offset + 100, 8);
    requireCheck(
      checksum === expectedChecksum &&
        relativePath(name) &&
        !entries.has(name) &&
        entries.size < MAX_FILES + 2 &&
        [0, 48].includes(header[156]) &&
        mode <= 0o777 &&
        size <= MAX_UNPACKED &&
        offset + 512 + Math.ceil(size / 512) * 512 <= data.length,
      "Unexpected release archive entry.",
    );
    entries.set(name, { body: data.subarray(offset + 512, offset + 512 + size), mode });
    offset += 512 + Math.ceil(size / 512) * 512;
  }
  throw new Error("Incomplete firmware archive.");
}
export async function verifyRelease(bytes, selected = RELEASE) {
  const target = releaseTarget(selected);
  requireCheck(
    bytes.byteLength === target.size && (await sha256(bytes)) === target.sha256,
    "Published release archive digest or size does not match.",
  );
  const entries = tarEntries(await decompress(bytes));
  requireCheck(
    entries.has("manifest.json") &&
      entries.has("manifest.sig") &&
      entries.get("manifest.json").body.byteLength <= 1024 * 1024 &&
      entries.get("manifest.sig").body.byteLength <= 1024,
    "Incomplete signed release.",
  );
  const signed = entries.get("manifest.json").body;
  const key = await crypto.subtle.importKey("raw", decode(RELEASE.publicKey), "Ed25519", false, ["verify"]);
  requireCheck(
    await crypto.subtle.verify("Ed25519", key, decode(utf8(entries.get("manifest.sig").body).trim()), signed),
    "Release signature verification failed.",
  );
  const manifest = JSON.parse(utf8(signed));
  requireCheck(
    manifest.device === target.device &&
      manifest.version === target.version &&
      manifest.format === 1 &&
      manifest.files &&
      typeof manifest.files === "object" &&
      !Array.isArray(manifest.files) &&
      Object.keys(manifest.files).length >= 1 &&
      Object.keys(manifest.files).length <= MAX_FILES &&
      entries.size === Object.keys(manifest.files).length + 2,
    "Unexpected release metadata.",
  );
  for (const [name, expected] of Object.entries(manifest.files)) {
    const entry = entries.get(name);
    requireCheck(
      relativePath(name) &&
        !["manifest.json", "manifest.sig"].includes(name) &&
        expected &&
        Number.isSafeInteger(expected.mode) &&
        expected.mode >= 0 &&
        expected.mode <= 0o777 &&
        DIGEST.test(expected.sha256 || "") &&
        entry &&
        entry.mode === expected.mode &&
        (await sha256(entry.body)) === expected.sha256,
      `Release member verification failed: ${name}`,
    );
  }
  const directories = manifest.directories === undefined ? {} : manifest.directories;
  requireCheck(
    directories &&
      typeof directories === "object" &&
      !Array.isArray(directories) &&
      Object.keys(directories).length <= MAX_FILES &&
      Object.entries(directories).every(
        ([name, mode]) => relativePath(name) && Number.isSafeInteger(mode) && mode >= 0 && mode <= 0o777,
      ),
    "Invalid signed firmware directory metadata.",
  );
  requireCheck(
    manifest.files["assets/nestlocal"]?.sha256 === target.daemonSha256,
    "The signed daemon digest does not match the selected firmware release.",
  );
  return manifest;
}
