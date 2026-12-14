// Fixed published release verification, deliberately not a general tar parser.
export const RELEASE = Object.freeze({
  version: "v1.13.0",
  device: "diamond3",
  sha256: "00dcd1277663d213a211860cff24e422b96e2c0a8d60e4ba9e9ceb61a8740a00",
  size: 10184913,
  publicKey: "Q3TqRhSnCC+6omNxnpjnJKSMJW+tAC/mzSJlAMDXmsA=",
});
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
export async function verifyRelease(bytes) {
  requireCheck(
    bytes.byteLength === RELEASE.size && (await sha256(bytes)) === RELEASE.sha256,
    "Published release archive digest or size does not match.",
  );
  const stream = new Blob([bytes]).stream().pipeThrough(new DecompressionStream("gzip"));
  const data = new Uint8Array(await new Response(stream).arrayBuffer());
  const entries = new Map();
  const field = (offset, size) =>
    utf8(data.subarray(offset, offset + size))
      .split("\0")[0]
      .trim();
  for (let offset = 0; offset + 512 <= data.length && data[offset];) {
    const name = field(offset, 100),
      size = parseInt(field(offset + 124, 12), 8),
      mode = parseInt(field(offset + 100, 8), 8);
    requireCheck(
      !entries.has(name) && data[offset + 156] === 48 && size >= 0 && offset + 512 + size <= data.length,
      "Unexpected release archive entry.",
    );
    entries.set(name, { body: data.subarray(offset + 512, offset + 512 + size), mode });
    offset += 512 + Math.ceil(size / 512) * 512;
  }
  requireCheck(
    entries.size === 22 && entries.has("manifest.json") && entries.has("manifest.sig"),
    "Incomplete signed release.",
  );
  const signed = entries.get("manifest.json").body;
  const manifest = JSON.parse(utf8(signed));
  const key = await crypto.subtle.importKey("raw", decode(RELEASE.publicKey), "Ed25519", false, ["verify"]);
  requireCheck(
    await crypto.subtle.verify("Ed25519", key, decode(utf8(entries.get("manifest.sig").body).trim()), signed),
    "Release signature verification failed.",
  );
  requireCheck(
    manifest.device === RELEASE.device &&
      manifest.version === RELEASE.version &&
      manifest.format === 1 &&
      Object.keys(manifest.files).length === 20,
    "Unexpected release metadata.",
  );
  for (const [name, expected] of Object.entries(manifest.files)) {
    const entry = entries.get(name);
    requireCheck(
      entry && entry.mode === expected.mode && (await sha256(entry.body)) === expected.sha256,
      `Release member verification failed: ${name}`,
    );
  }
  return manifest;
}
