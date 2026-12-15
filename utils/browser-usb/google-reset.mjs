// SPDX-License-Identifier: GPL-3.0-or-later
import { requireCheck, sha256 as digest } from "./verify.mjs";

// Google's supported reset file and safe-eject procedure:
// https://support.google.com/googlehome/answer/9247319?hl=en
export const GOOGLE_RESET = Object.freeze({
  filename: "ResetToDefaults.dropbox",
  url: "https://storage.googleapis.com/support-kms-prod/77Zyjs0AWrsUcUW8IH7jOLtsUOZh36VOjNJN",
  size: 312,
  sha256: "12c0634b0c08e6f4a6ee4d7d19d8144f2c5f968ab1e076e322025e6dc6e6136e",
});
const INFO_NAMES = new Set(["technicalinfo.plist", "technical info.plist"]);
const MAX_INFO_BYTES = 128 * 1024;
const SERIAL = /^[A-Z0-9]{16}$/;
const MODEL = /^Display-3\.[0-9]+$/;
const ERROR = "The selected drive has unsupported or ambiguous Nest technical information.";

function xmlCharacter(point) {
  return (
    Number.isSafeInteger(point) &&
    (point === 9 || point === 10 || point === 13 || point >= 32) &&
    point <= 0x10ffff &&
    !(point >= 0xd800 && point <= 0xdfff) &&
    point !== 0xfffe &&
    point !== 0xffff
  );
}

function xmlText(text) {
  for (const character of text) requireCheck(xmlCharacter(character.codePointAt(0)), ERROR);
  return text.replace(/&([^;]*);|&/g, (_match, entity) => {
    const named = { amp: "&", lt: "<", gt: ">", quot: '"', apos: "'" };
    if (Object.hasOwn(named, entity)) return named[entity];
    requireCheck(/^#(?:[0-9]+|x[0-9a-fA-F]+)$/.test(entity || ""), ERROR);
    const point = entity[1] === "x" ? parseInt(entity.slice(2), 16) : Number(entity.slice(1));
    requireCheck(xmlCharacter(point), ERROR);
    return String.fromCodePoint(point);
  });
}

// Accept the standard XML-plist scalar/container vocabulary, without resolving
// external entities. Display.Model and Display.SerialNumber are source-evidenced
// in a public Gen3 TechnicalInfo sample (Google Nest community post99662,
// 2022-06-17) and a read-only local Gen3 volume observation. Other keys are never
// returned. Unknown formats fail closed rather than guessing identity fields.
function parseIdentity(source) {
  let xml = source.replace(/^\uFEFF/u, "").trim();
  xml = xml.replace(/^<\?xml\s+version=["']1\.0["']\s+encoding=["']UTF-8["']\s*\?>\s*/i, "");
  xml = xml.replace(
    /^<!DOCTYPE\s+plist\s+PUBLIC\s+["']-\/\/Apple\/\/DTD PLIST 1\.0\/\/EN["']\s+["']https?:\/\/www\.apple\.com\/DTDs\/PropertyList-1\.0\.dtd["']\s*>\s*/,
    "",
  );
  requireCheck(!xml.includes("<!") && !xml.includes("<?"), ERROR);
  let offset = 0;
  let nodes = 0;
  const skip = () => {
    while (/\s/u.test(xml[offset] || "") && offset < xml.length) offset++;
  };
  const eat = (literal) => {
    skip();
    if (!xml.startsWith(literal, offset)) return false;
    offset += literal.length;
    return true;
  };
  const text = (tag) => {
    if (eat(`<${tag}/>`)) return "";
    requireCheck(eat(`<${tag}>`), ERROR);
    const end = xml.indexOf(`</${tag}>`, offset);
    requireCheck(end >= offset, ERROR);
    const body = xml.slice(offset, end);
    requireCheck(!body.includes("<"), ERROR);
    offset = end + tag.length + 3;
    return xmlText(body);
  };
  const value = (depth = 0) => {
    requireCheck(depth <= 16 && ++nodes <= 4096, ERROR);
    skip();
    if (eat("<dict/>")) return new Map();
    if (eat("<dict>")) {
      const result = new Map();
      while (!eat("</dict>")) {
        const key = text("key");
        requireCheck(key.length > 0 && !result.has(key), ERROR);
        result.set(key, value(depth + 1));
      }
      return result;
    }
    if (eat("<array/>")) return [];
    if (eat("<array>")) {
      const result = [];
      while (!eat("</array>")) result.push(value(depth + 1));
      return result;
    }
    if (eat("<true/>")) return true;
    if (eat("<false/>")) return false;
    for (const tag of ["string", "integer", "real", "date", "data"]) {
      if (xml.startsWith(`<${tag}>`, offset) || xml.startsWith(`<${tag}/>`, offset)) {
        const result = text(tag);
        return tag === "string" ? result : { type: tag };
      }
    }
    throw new Error(ERROR);
  };
  requireCheck(eat('<plist version="1.0">') || eat("<plist version='1.0'>"), ERROR);
  const root = value();
  requireCheck(eat("</plist>"), ERROR);
  skip();
  requireCheck(offset === xml.length && root instanceof Map, ERROR);
  const display = root.get("Display");
  requireCheck(display instanceof Map, ERROR);
  const serial = display.get("SerialNumber");
  const model = display.get("Model");
  requireCheck(
    typeof serial === "string" && SERIAL.test(serial) && typeof model === "string" && MODEL.test(model),
    ERROR,
  );
  return { serial, model };
}

async function matchingFiles(directory, matches) {
  requireCheck(
    directory?.kind === "directory" && typeof directory.entries === "function",
    "Select the mounted NEST drive.",
  );
  const found = [];
  let count = 0;
  for await (const [name, handle] of directory.entries()) {
    requireCheck(++count <= 256, "The selected directory has too many entries to identify a Nest safely.");
    if (matches(name.toLowerCase())) {
      requireCheck(handle.kind === "file", ERROR);
      found.push({ name, handle });
    }
  }
  requireCheck(found.length <= 1, ERROR);
  return found[0] || null;
}

async function readBounded(handle, maximum, exact = null) {
  const file = await handle.getFile();
  requireCheck(Number.isSafeInteger(file.size) && file.size > 0 && file.size <= maximum, ERROR);
  requireCheck(exact === null || file.size === exact, "The reset file size does not match Google's file.");
  const bytes = new Uint8Array(await file.arrayBuffer());
  requireCheck(bytes.byteLength === file.size && bytes.byteLength <= maximum, ERROR);
  return bytes;
}

export async function identifyNestDirectory(directory) {
  const info = await matchingFiles(directory, (name) => INFO_NAMES.has(name));
  requireCheck(info, "The selected drive does not contain Nest technical information.");
  const bytes = await readBounded(info.handle, MAX_INFO_BYTES);
  return parseIdentity(new TextDecoder("utf-8", { fatal: true }).decode(bytes));
}

/** Stages Google's request only; OS safe-eject and native reset are separate. */
export async function stageGoogleReset(directory, { serial, model, asset, sha256 = digest, beforeWrite }) {
  requireCheck(
    typeof serial === "string" && SERIAL.test(serial) && typeof model === "string" && MODEL.test(model),
    "Confirm the Gen3 Nest before staging its reset.",
  );
  requireCheck(
    typeof sha256 === "function" && typeof beforeWrite === "function",
    "Reset staging requires a write guard.",
  );
  requireCheck(
    asset instanceof Uint8Array || asset instanceof ArrayBuffer,
    "The verified Google reset file is missing.",
  );
  const bytes = new Uint8Array(asset instanceof Uint8Array ? asset : new Uint8Array(asset));
  requireCheck(
    bytes.byteLength === GOOGLE_RESET.size && (await sha256(bytes)) === GOOGLE_RESET.sha256,
    "The reset file does not match Google's published file.",
  );
  const confirmIdentity = async () => {
    const current = await identifyNestDirectory(directory);
    requireCheck(
      current.serial === serial && current.model === model,
      "The selected NEST drive does not match this installation.",
    );
  };
  await confirmIdentity();
  const existing = await matchingFiles(directory, (name) => name === GOOGLE_RESET.filename.toLowerCase());
  requireCheck(
    !existing,
    "A reset request already exists on this drive. Its outcome must be checked before starting again.",
  );
  await confirmIdentity();
  // Creating the file itself is a persistent write, even before its stream is
  // opened. Persist the caller's attempt guard immediately before that point.
  await beforeWrite({ serial, model, filename: GOOGLE_RESET.filename });
  await confirmIdentity();
  requireCheck(
    !(await matchingFiles(directory, (name) => name === GOOGLE_RESET.filename.toLowerCase())),
    "A reset request appeared while the operation was being confirmed. Nothing will be overwritten.",
  );
  const handle = await directory.getFileHandle(GOOGLE_RESET.filename, { create: true });
  const stream = await handle.createWritable({ keepExistingData: false });
  try {
    await stream.write(bytes);
    await stream.close();
  } catch (error) {
    try {
      await stream.abort();
    } catch {}
    throw error;
  }
  const written = await readBounded(handle, GOOGLE_RESET.size, GOOGLE_RESET.size);
  requireCheck((await sha256(written)) === GOOGLE_RESET.sha256, "The reset request could not be read back correctly.");
  return {
    serial,
    model,
    filename: GOOGLE_RESET.filename,
    sha256: GOOGLE_RESET.sha256,
    requestStaged: true,
    readbackVerified: true,
    dataErasureVerified: false,
    resetDataErasureVerified: false,
    safeEjectRequired: true,
  };
}
