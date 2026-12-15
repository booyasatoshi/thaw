import { requireCheck, sha256 as digest } from "./verify.mjs";

const MAX_BYTES = 128 * 1024 * 1024;
const MAX_COMPRESSED = 64 * 1024 * 1024;
const encoder = new TextEncoder();
const decoder = new TextDecoder("utf-8", { fatal: true });
const aligned = (value) => Math.ceil(value / 4) * 4;

async function bounded(stream, maximum) {
  const reader = stream.getReader();
  const chunks = [];
  let length = 0;
  try {
    for (;;) {
      const { value, done } = await reader.read();
      if (done) break;
      length += value.byteLength;
      requireCheck(length <= maximum, "Prepared RAM image exceeds its size limit.");
      chunks.push(value);
    }
  } catch (error) {
    await reader.cancel().catch(() => {});
    throw error;
  } finally {
    reader.releaseLock();
  }
  const output = new Uint8Array(length);
  let offset = 0;
  for (const chunk of chunks) {
    output.set(chunk, offset);
    offset += chunk.byteLength;
  }
  return output;
}

/** Keep the authenticated RAM template; replace only its signed firmware bundle. */
export async function prepareFirmwareInitramfs(template, bundle, { embeddedBundleSha256, sha256 = digest }) {
  const compressed = new Uint8Array(template);
  const firmware = new Uint8Array(bundle);
  requireCheck(compressed.byteLength > 0 && compressed.byteLength <= MAX_COMPRESSED, "Invalid RAM template size.");
  requireCheck(firmware.byteLength > 0 && firmware.byteLength <= MAX_COMPRESSED, "Invalid firmware bundle size.");
  requireCheck(/^[0-9a-f]{64}$/.test(embeddedBundleSha256 || ""), "Missing authenticated RAM template metadata.");
  const input = await bounded(new Blob([compressed]).stream().pipeThrough(new DecompressionStream("gzip")), MAX_BYTES);
  const chunks = [];
  const names = new Set();
  let offset = 0;
  let outputSize = 0;
  let replaced = false;
  let trailer = false;
  const append = (bytes) => {
    outputSize += bytes.byteLength;
    requireCheck(outputSize <= MAX_BYTES, "Prepared RAM image exceeds its size limit.");
    chunks.push(bytes);
  };
  while (offset + 110 <= input.byteLength && names.size < 128) {
    const header = input.slice(offset, offset + 110);
    const text = decoder.decode(header);
    requireCheck(/^070701(?:[0-9a-fA-F]{8}){13}$/.test(text), "Unsupported RAM template archive.");
    const size = parseInt(text.slice(54, 62), 16);
    const nameSize = parseInt(text.slice(94, 102), 16);
    const nameEnd = offset + 110 + nameSize;
    const bodyStart = aligned(nameEnd);
    const end = aligned(bodyStart + size);
    requireCheck(
      nameSize > 1 && nameSize <= 4096 && end <= input.byteLength && input[nameEnd - 1] === 0,
      "Invalid RAM template entry.",
    );
    const name = decoder.decode(input.subarray(offset + 110, nameEnd - 1));
    requireCheck(
      !name.includes("\0") &&
        !name.includes("\\") &&
        !name.startsWith("/") &&
        name.split("/").every((part) => part && part !== "." && part !== "..") &&
        !names.has(name),
      "Invalid or duplicate RAM template path.",
    );
    names.add(name);
    requireCheck(
      input.subarray(nameEnd, bodyStart).every((byte) => byte === 0) &&
        input.subarray(bodyStart + size, end).every((byte) => byte === 0),
      "Invalid RAM template alignment.",
    );
    if (name === "bundle.tgz") {
      requireCheck(
        (parseInt(text.slice(14, 22), 16) & 0o170000) === 0o100000 &&
          (await sha256(input.subarray(bodyStart, bodyStart + size))) === embeddedBundleSha256,
        "RAM template firmware does not match its authenticated package.",
      );
      header.set(encoder.encode(firmware.byteLength.toString(16).padStart(8, "0")), 54);
      append(header);
      append(input.subarray(offset + 110, bodyStart));
      append(firmware);
      append(new Uint8Array(aligned(firmware.byteLength) - firmware.byteLength));
      replaced = true;
    } else append(input.subarray(offset, end));
    offset = end;
    if (name === "TRAILER!!!") {
      requireCheck(size === 0 && input.subarray(end).every((byte) => byte === 0), "Invalid RAM template trailer.");
      trailer = true;
      break;
    }
  }
  requireCheck(
    replaced && trailer && names.has("init") && names.has("bin/busybox") && names.has("board-init.sh"),
    "Incomplete authenticated RAM template.",
  );
  return bounded(new Blob(chunks).stream().pipeThrough(new CompressionStream("gzip")), MAX_COMPRESSED);
}
