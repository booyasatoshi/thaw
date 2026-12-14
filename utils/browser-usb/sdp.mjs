// SPDX-License-Identifier: GPL-3.0-or-later
// Browser transport for Thaw's existing Gen 3 official-loader recovery path.
// Protocol and sequence: unfr0zen-core/src/diamond3/sdp.rs and
// unfr0zen-host/src/diamond3/usb.rs. No alternative entry point is attempted.

export const OFFICIAL_LOADER_SHA256 = "abbde0ce71d8764067ddc982b8ac4f49d27ad3d2587b44d92c55c8a73a5fe826";
const HID_DATA_SIZE = 1024;
const OFFICIAL_IVT_ADDR = 0x877ff400;
const OFFICIAL_UPLOAD_LEN = 0x60c00;
const OFFICIAL_DCD_OFFSET = 44;
const OFFICIAL_DCD_END = 652;
const OFFICIAL_DCD_STAGING = 0x00910000;
const LEGACY_IMAGE_STAGING = 0x83000000;
const RECOVERY_BASE = 0x87800000;
const ROM_DCD_RECORD = 0x00900a04;
const ROM_VERSION = 0x11;
const READ_REGISTER = 0x0101;
const WRITE_FILE = 0x0404;
const DCD_WRITE = 0x0a0a;
const JUMP_ADDRESS = 0x0b0b;
const WRITE_COMPLETE = [0x88, 0x88, 0x88, 0x88];
const REGISTER_COMPLETE = [0x12, 0x8a, 0x8a, 0x12];
const KNOWN_JUMP_ACKS = [WRITE_COMPLETE, REGISTER_COMPLETE, [0x09, 0xd0, 0x0d, 0x90]];
const SRC_SCR = 0x020d8000;
const SRC_SRSR = 0x020d8008;
const WDOG1_WCR = 0x020bc000;
const NORMAL_INTERNAL_RESET = 0x24; // WCR_WDE | WCR_WDA, pinned NXP reset_cpu.

const abortError = () => new DOMException("USB recovery cancelled.", "AbortError");
function checkAbort(signal) {
  if (signal?.aborted) throw signal.reason || abortError();
}
function bytes(value, name) {
  if (value instanceof Uint8Array) return value;
  if (value instanceof ArrayBuffer) return new Uint8Array(value);
  throw new TypeError(`${name} must be a Uint8Array or ArrayBuffer.`);
}
function same(a, b) {
  return a.length === b.length && a.every((value, index) => value === b[index]);
}
function wordHex(data) {
  return Array.from(data, (byte) => byte.toString(16).padStart(2, "0")).join("");
}
async function sha256(data) {
  return wordHex(new Uint8Array(await crypto.subtle.digest("SHA-256", data)));
}
function progressReporter(callback, stage, label, total) {
  let last = -1;
  return (transferred) => {
    if (
      typeof callback !== "function" ||
      transferred === last ||
      (transferred !== 0 && transferred !== total && transferred - last < 64 * 1024)
    )
      return;
    last = transferred;
    // Progress is observational: a rendering failure must not interrupt a
    // USB operation whose acknowledgement or readback is still pending.
    try {
      callback({ stage, label, transferred, total });
    } catch {}
  };
}
function uint32(value) {
  if (!Number.isInteger(value) || value < 0 || value > 0xffffffff) throw new RangeError("Invalid SDP word.");
  return value;
}
function operationError(message, fields) {
  return Object.assign(new Error(message), fields);
}

// Deliberately private and restricted to the two normal reset-control writes.
// This is not a general register-write or ROM-state modification API.
function resetRegisterCommand(address, value) {
  const width = address === SRC_SCR ? 0x20 : address === WDOG1_WCR ? 0x10 : null;
  if (!width || (address === WDOG1_WCR && value !== NORMAL_INTERNAL_RESET))
    throw new Error("Unsupported reset register write.");
  const report = new Uint8Array(17);
  const view = new DataView(report.buffer);
  report[0] = 1;
  view.setUint16(1, 0x0202, false);
  view.setUint32(3, uint32(address), false);
  report[7] = width;
  view.setUint32(8, width / 8, false);
  view.setUint32(12, uint32(value), false);
  return report;
}

/** The native hidapi report, including the report ID at byte zero. */
export function encodeSdpCommand(kind, address, count) {
  if (![READ_REGISTER, WRITE_FILE, DCD_WRITE, JUMP_ADDRESS].includes(kind))
    throw new RangeError("Unsupported SDP command.");
  const report = new Uint8Array(17);
  const view = new DataView(report.buffer);
  report[0] = 1;
  view.setUint16(1, kind, false);
  view.setUint32(3, uint32(address), false);
  report[7] = 0x20;
  view.setUint32(8, uint32(count), false);
  return report;
}

export function crc32(data) {
  let crc = 0xffffffff;
  for (const byte of data) {
    crc ^= byte;
    for (let bit = 0; bit < 8; bit++) crc = (crc >>> 1) ^ (crc & 1 ? 0xedb88320 : 0);
  }
  return (crc ^ 0xffffffff) >>> 0;
}

/** Fixed recovery wrapper matching the existing host's legacy_image. */
export function legacyRecoveryImage(payload) {
  payload = bytes(payload, "Recovery image");
  if (payload.length < 4 || payload.length > 4 * 1024 * 1024) throw new RangeError("Unexpected recovery image size.");
  const result = new Uint8Array(64 + payload.length);
  const view = new DataView(result.buffer);
  view.setUint32(0, 0x27051956, false);
  view.setUint32(12, payload.length, false);
  view.setUint32(16, RECOVERY_BASE, false);
  view.setUint32(20, RECOVERY_BASE, false);
  view.setUint32(24, crc32(payload), false);
  result.set([5, 2, 2, 0], 28);
  result.set(new TextEncoder().encode("unfr0zen"), 32);
  view.setUint32(4, crc32(result.subarray(0, 64)), false);
  result.set(payload, 64);
  return result;
}

/** WebHID separates the report ID from its data, unlike hidapi. */
export class BrowserHidTransport {
  constructor(device, { signal, writeTimeoutMs = 10000 } = {}) {
    this.device = device;
    this.signal = signal;
    this.writeTimeoutMs = writeTimeoutMs;
    this.queue = [];
    this.pending = null;
    this.overflow = false;
    this.openedHere = false;
    this.onInput = (event) => {
      const body = new Uint8Array(event.data.buffer, event.data.byteOffset, event.data.byteLength);
      const report = new Uint8Array(1 + body.length);
      report[0] = event.reportId;
      report.set(body, 1);
      if (this.pending) this.pending.finish(report);
      else if (this.queue.length < 1024) this.queue.push(report);
      else this.overflow = true;
    };
  }

  async open() {
    checkAbort(this.signal);
    if (this.device.vendorId !== 0x15a2 || this.device.productId !== 0x0071) {
      throw new Error("Select the Gen 3 i.MX download-mode HID device.");
    }
    this.device.addEventListener("inputreport", this.onInput);
    try {
      if (!this.device.opened) {
        this.openedHere = true;
        const opening = this.device.open();
        try {
          await this.waitOperation(opening, "Opening the HID device");
        } catch (error) {
          // WebHID cannot cancel an in-flight open. If it completes
          // after cancellation/timeout, release that late handle.
          opening.then(() => this.device.close()).catch(() => {});
          throw error;
        }
      }
    } catch (error) {
      this.device.removeEventListener("inputreport", this.onInput);
      throw error;
    }
  }

  waitOperation(operation, description) {
    checkAbort(this.signal);
    return new Promise((resolve, reject) => {
      let completed = false;
      const cleanup = () => {
        clearTimeout(timer);
        this.signal?.removeEventListener("abort", onAbort);
      };
      const finish = (callback, value) => {
        if (!completed) {
          completed = true;
          cleanup();
          callback(value);
        }
      };
      const onAbort = () => finish(reject, this.signal.reason || abortError());
      const timer = setTimeout(() => finish(reject, new Error(`${description} timed out.`)), this.writeTimeoutMs);
      this.signal?.addEventListener("abort", onAbort, { once: true });
      Promise.resolve(operation).then(
        (value) => finish(resolve, value),
        (error) => finish(reject, error),
      );
    });
  }

  async write(report) {
    checkAbort(this.signal);
    if (this.overflow) throw new Error("HID input queue overflow; recovery stopped.");
    await this.waitOperation(this.device.sendReport(report[0], report.subarray(1)), "Sending HID report");
  }

  read(timeoutMs = 1000) {
    checkAbort(this.signal);
    if (this.overflow) throw new Error("HID input queue overflow; recovery stopped.");
    if (this.pending) throw new Error("Concurrent HID reads are not supported.");
    if (this.queue.length) return Promise.resolve(this.queue.shift());
    return new Promise((resolve, reject) => {
      const finish = (value, error) => {
        clearTimeout(timer);
        this.signal?.removeEventListener("abort", onAbort);
        this.pending = null;
        if (error) reject(error);
        else resolve(value);
      };
      const onAbort = () => finish(null, this.signal.reason || abortError());
      const timer = setTimeout(() => finish(new Uint8Array()), timeoutMs);
      this.pending = { finish };
      this.signal?.addEventListener("abort", onAbort, { once: true });
    });
  }

  async close() {
    this.device.removeEventListener("inputreport", this.onInput);
    if (this.pending) this.pending.finish(null, abortError());
    if (this.openedHere && this.device.opened) {
      try {
        await this.device.close();
      } catch {
        /* The expected jump can disconnect USB. */
      }
    }
  }
}

async function command(transport, kind, address, count) {
  await transport.write(encodeSdpCommand(kind, address, count));
}

async function readWord(transport, address) {
  await command(transport, READ_REGISTER, address, 4);
  for (let attempt = 0; attempt < 4; attempt++) {
    const reply = await transport.read();
    if (reply.length >= 5 && reply[0] === 4)
      return new DataView(reply.buffer, reply.byteOffset + 1, 4).getUint32(0, true);
  }
  throw new Error(`No SDP word reply at 0x${address.toString(16)}.`);
}

async function writeResetRegister(transport, address, value, disconnected) {
  await transport.write(resetRegisterCommand(address, value));
  if (disconnected?.()) throw new DOMException("The thermostat disconnected after its reset command.", "NetworkError");
  for (let attempt = 0; attempt < 5; attempt++) {
    const reply = await transport.read();
    if (reply.length >= 5 && reply[0] === 4) {
      if (!same(reply.subarray(1, 5), REGISTER_COMPLETE)) {
        throw operationError(
          `The ROM refused the normal reset register write at 0x${address.toString(16)}. No fallback attempted.`,
          { code: "RESET_REGISTER_REFUSED", nandWritten: false },
        );
      }
      return;
    }
  }
  throw new Error(`No acknowledgement for the normal reset register write at 0x${address.toString(16)}.`);
}

/**
 * Requests the normal i.MX6SX internal cold SoC reset used by pinned NXP U-Boot:
 * init_src clears warm_reset_enable; reset_cpu uses 16-bit WDOG1 WCR writes.
 * It neither touches the ROM DCD record nor changes authentication/fuse state.
 * A caller must observe a fresh USB generation and re-identify the thermostat;
 * command submission or disconnect alone is never reset/installation success.
 */
export async function resetThermostatForNewRun(hidDevice, { signal, log = () => {} } = {}) {
  const transport = new BrowserHidTransport(hidDevice, { signal });
  const manager = globalThis.navigator?.hid;
  let before = null,
    srcScrAfter = null;
  let resetWriteAttempts = 0,
    acknowledgedWrites = 0;
  let disconnectObserved = false,
    disconnectAfterResetCommand = false;
  const onDisconnect = (event) => {
    if (event.device !== hidDevice) return;
    disconnectObserved = true;
    disconnectAfterResetCommand = resetWriteAttempts > 0;
    transport.pending?.finish(null, new DOMException("The thermostat disconnected.", "NetworkError"));
  };
  const requested = () => ({
    status: "reset-requested",
    resetRequested: true,
    resetCompleted: false,
    nandWritten: false,
    before,
    srcScrAfter,
    resetWriteAttempts,
    acknowledgedWrites,
    disconnectObserved,
  });
  manager?.addEventListener("disconnect", onDisconnect);
  try {
    await transport.open();
    before = { srcScr: await readWord(transport, SRC_SCR), srcSrsr: await readWord(transport, SRC_SRSR) };
    const coldResetControl = (before.srcScr & ~1) >>> 0;
    await writeResetRegister(transport, SRC_SCR, coldResetControl);
    srcScrAfter = await readWord(transport, SRC_SCR);
    if (srcScrAfter !== coldResetControl) {
      throw operationError("The normal cold-reset setting did not read back exactly. No reset command was sent.", {
        code: "RESET_CONTROL_READBACK_FAILED",
        nandWritten: false,
      });
    }
    log("Normal cold-reset control verified. Requesting a thermostat restart.");
    for (let attempt = 0; attempt < 3; attempt++) {
      // The NXP driver writes three times for its documented reset
      // erratum. A successful first write may disconnect before an ACK.
      resetWriteAttempts++;
      await writeResetRegister(transport, WDOG1_WCR, NORMAL_INTERNAL_RESET, () => disconnectAfterResetCommand);
      acknowledgedWrites++;
      if (disconnectObserved) break;
    }
    log("Restart requested. Waiting for the thermostat to reconnect and identify itself.");
    return requested();
  } catch (error) {
    checkAbort(signal);
    if (disconnectAfterResetCommand && error.code !== "RESET_REGISTER_REFUSED") {
      log("The reset connection closed after the restart request. Reconnection must still be verified.");
      return requested();
    }
    throw error;
  } finally {
    manager?.removeEventListener("disconnect", onDisconnect);
    await transport.close();
  }
}

async function readMemory(transport, address, length, onChunk) {
  const result = new Uint8Array(length);
  for (let start = 0; start < length; start += HID_DATA_SIZE) {
    const count = Math.min(HID_DATA_SIZE, length - start);
    await command(transport, READ_REGISTER, address + start, count);
    let received = 0,
      quiet = 0,
      reports = 0;
    while (received < count) {
      if (++reports > 128) throw new Error("Too many SDP replies without completing a read.");
      const reply = await transport.read();
      if (reply[0] === 4 && reply.length > 1) {
        const take = Math.min(count - received, reply.length - 1);
        result.set(reply.subarray(1, 1 + take), start + received);
        received += take;
        quiet = 0;
      } else if (reply[0] !== 3 && ++quiet >= 4) {
        throw new Error(`SDP read stopped at 0x${(address + start).toString(16)} after ${received}/${count} bytes.`);
      }
    }
    onChunk?.(result, start + count);
  }
  return result;
}

async function upload(transport, kind, address, data, acknowledgement, timeoutMs, onProgress) {
  onProgress?.(0);
  await command(transport, kind, address, data.length);
  for (let offset = 0; offset < data.length; offset += HID_DATA_SIZE) {
    const report = new Uint8Array(1 + HID_DATA_SIZE);
    report[0] = 2;
    report.set(data.subarray(offset, offset + HID_DATA_SIZE), 1);
    await transport.write(report);
    onProgress?.(Math.min(offset + HID_DATA_SIZE, data.length));
  }
  for (let attempt = 0; attempt < 5; attempt++) {
    const reply = await transport.read(timeoutMs);
    if (reply.length >= 5 && reply[0] === 4) {
      if (!same(reply.subarray(1, 5), acknowledgement)) {
        throw new Error(`SDP upload rejected at 0x${address.toString(16)}: ${wordHex(reply.subarray(1, 5))}.`);
      }
      return;
    }
  }
  throw new Error(`No SDP upload acknowledgement at 0x${address.toString(16)}.`);
}

async function writeChecked(transport, address, data, progress) {
  const transfer = progressReporter(progress?.callback, "transfer", progress?.transferLabel, data.length);
  await upload(transport, WRITE_FILE, address, data, WRITE_COMPLETE, 1000, transfer);
  const verify = progressReporter(progress?.callback, "verify", progress?.verifyLabel, data.length);
  verify(0);
  let checked = 0;
  let matching = true;
  const returned = await readMemory(transport, address, data.length, (partial, received) => {
    // Report only matching bytes. A mismatch still follows the existing
    // complete-readback-then-error path, without changing USB sequencing.
    while (matching && checked < received) {
      if (partial[checked] !== data[checked]) matching = false;
      else checked++;
    }
    if (matching && checked < data.length) verify(checked);
  });
  for (let index = 0; index < data.length; index++) {
    if (returned[index] !== data[index]) {
      const error = new Error(
        `SDP readback mismatch at 0x${(address + index).toString(16)}: received 0x${wordHex(returned.subarray(index, index + 1))}, expected 0x${wordHex(data.subarray(index, index + 1))}.`,
      );
      error.code = "THAW_SDP_READBACK_MISMATCH";
      error.stage = "loader-readback";
      error.nandWritten = false;
      throw error;
    }
  }
  verify(data.length);
}

async function jump(transport, address) {
  await command(transport, JUMP_ADDRESS, address, 0);
  const replies = [];
  let habSeen = false;
  for (let attempt = 0; attempt < 8; attempt++) {
    let reply;
    try {
      reply = await transport.read();
    } catch (error) {
      if (error?.name === "AbortError" || transport.signal?.aborted || !habSeen) throw error;
      return replies;
    }
    if (!reply.length) {
      if (habSeen) return replies;
      continue;
    }
    const afterHab = habSeen;
    replies.push(reply);
    if (reply[0] === 3 && reply.length >= 5) habSeen = true;
    if (afterHab) return replies;
  }
  throw new Error("SDP jump did not return a HAB report.");
}

async function verifyOfficialLoaderAsset(official) {
  if (official.length < OFFICIAL_UPLOAD_LEN || (await sha256(official)) !== OFFICIAL_LOADER_SHA256) {
    throw new Error("Official loader SHA-256 does not match the pinned Thaw asset.");
  }
}

async function prepareOfficialLoader(transport, official, { log, signal, onProgress, requireFreshDcd }) {
  const dcd = official.subarray(OFFICIAL_DCD_OFFSET, OFFICIAL_DCD_END);
  let record = null,
    romVersion = null,
    probeError = null;
  try {
    romVersion = await readWord(transport, 0x80);
    if (romVersion === ROM_VERSION) {
      record = [await readWord(transport, ROM_DCD_RECORD), await readWord(transport, ROM_DCD_RECORD + 4)];
    }
  } catch (error) {
    checkAbort(signal);
    probeError = error.message;
    log(`DCD state not read: ${error.message}.${requireFreshDcd ? "" : " Applying the official DCD."}`);
  }
  const dcdProbe = {
    romVersion,
    recordAddress: record?.[0] ?? null,
    recordLength: record?.[1] ?? null,
    known: romVersion === ROM_VERSION && record !== null,
    error: probeError,
  };
  if (requireFreshDcd) {
    if (!dcdProbe.known) {
      throw operationError("A fresh ROM download state could not be verified. No upload was started.", {
        code: "FRESH_DCD_CHECK_UNAVAILABLE",
        freshCheckUnavailable: true,
        nandWritten: false,
        dcdProbe,
      });
    }
    if (record[0] !== 0) {
      throw operationError(
        "The thermostat still reports an earlier download session. Restart it before starting a new installation. No upload was started.",
        { code: "RESTART_REQUIRED", restartRequired: true, nandWritten: false, dcdProbe },
      );
    }
  }
  const reused = record && record[0] === OFFICIAL_DCD_STAGING && record[1] === dcd.length;
  if (record && record[0] !== 0 && !reused) {
    throw new Error(
      "A different DCD was already applied in this power-on. Power-cycle the thermostat before retrying.",
    );
  }
  if (reused) log("The official DCD was already applied in this power-on.");
  else {
    await upload(transport, DCD_WRITE, OFFICIAL_DCD_STAGING, dcd, REGISTER_COMPLETE, 2000);
    log("Official DCD applied.");
  }
  const loader = official.subarray(0, OFFICIAL_UPLOAD_LEN);
  try {
    await writeChecked(transport, OFFICIAL_IVT_ADDR, loader, {
      callback: onProgress,
      transferLabel: "Preparing thermostat",
      verifyLabel: "Checking connection",
    });
  } catch (error) {
    if (reused && error.code === "THAW_SDP_READBACK_MISMATCH" && !signal?.aborted) {
      const restart = new Error(
        `${error.message} Power-cycle the thermostat; the ROM applies only one DCD per power-on.`,
        { cause: error },
      );
      restart.code = "THAW_DCD_RESTART_REQUIRED";
      restart.stage = "loader-readback";
      restart.nandWritten = false;
      throw restart;
    }
    throw error;
  }
  log(`Official loader uploaded and read back (${loader.length} bytes).`);
  return { loader, reused, dcdProbe };
}

/**
 * Verifies the exact official-loader prefix used by a fresh installation.
 * Only the official DCD is applied and the loader RAM extent is uploaded and
 * completely read back. No downloaded code is executed, no recovery image is
 * uploaded, and no reset or persistent installation is requested here.
 */
export async function verifyOfficialLoaderForNewRun(
  hidDevice,
  officialBytes,
  { log = () => {}, signal, onProgress } = {},
) {
  checkAbort(signal);
  const official = bytes(officialBytes, "Official loader").slice();
  await verifyOfficialLoaderAsset(official);
  const transport = new BrowserHidTransport(hidDevice, { signal });
  try {
    await transport.open();
    const { loader, dcdProbe } = await prepareOfficialLoader(transport, official, {
      log,
      signal,
      onProgress,
      requireFreshDcd: true,
    });
    log("Official loader RAM upload and readback verified. No downloaded code was executed.");
    return {
      stage: "official-loader-verified",
      officialLoaderSha256: OFFICIAL_LOADER_SHA256,
      uploadedBytes: loader.length,
      readbackBytes: loader.length,
      dcdProbe,
      nandWritten: false,
      executed: false,
      recoveryUploaded: false,
    };
  } finally {
    await transport.close();
  }
}

/**
 * Loads the existing recovery image into RAM using only the official-loader path.
 * It does not flash NAND, change fuses, or install Thaw. Later recovery/setup
 * stages must establish the target identity again before persistent changes.
 */
export async function loadOfficialRecovery(
  hidDevice,
  officialBytes,
  recoveryBytes,
  { log = () => {}, signal, expectedRecoverySha256, onProgress, requireFreshDcd = false } = {},
) {
  checkAbort(signal);
  const official = bytes(officialBytes, "Official loader").slice();
  const recovery = bytes(recoveryBytes, "Recovery image").slice();
  if (!/^[a-f0-9]{64}$/i.test(expectedRecoverySha256 || ""))
    throw new Error("A verified recovery SHA-256 is required.");
  await verifyOfficialLoaderAsset(official);
  if ((await sha256(recovery)) !== expectedRecoverySha256.toLowerCase()) throw new Error("Recovery SHA-256 mismatch.");
  const payload = legacyRecoveryImage(recovery);
  const transport = new BrowserHidTransport(hidDevice, { signal });
  try {
    await transport.open();
    const { loader, reused, dcdProbe } = await prepareOfficialLoader(transport, official, {
      log,
      signal,
      onProgress,
      requireFreshDcd,
    });
    const padded = new Uint8Array(Math.ceil(payload.length / HID_DATA_SIZE) * HID_DATA_SIZE);
    padded.set(payload);
    await writeChecked(transport, LEGACY_IMAGE_STAGING, padded, {
      callback: onProgress,
      transferLabel: "Preparing installation",
      verifyLabel: "Checking installation",
    });
    log(`Recovery image uploaded and read back (${padded.length} bytes).`);
    // The same IVT field adjustment used by the existing native installer:
    // DDR has already been initialized, so the loader must not reapply DCD.
    const firstBlock = loader.slice(0, HID_DATA_SIZE);
    firstBlock.fill(0, 12, 16);
    await writeChecked(transport, OFFICIAL_IVT_ADDR, firstBlock);
    const replies = await jump(transport, OFFICIAL_IVT_ADDR);
    const refusal = replies.find(
      (reply) => reply.length >= 5 && reply[0] === 4 && !KNOWN_JUMP_ACKS.some((ack) => same(reply.subarray(1, 5), ack)),
    );
    if (refusal)
      throw new Error(
        `The ROM refused the official loader: ${wordHex(refusal.subarray(1, 5))}. No fallback attempted.`,
      );
    const hab = replies.find((reply) => reply[0] === 3 && reply.length >= 5);
    progressReporter(onProgress, "reconnect", "Reconnecting thermostat", 0)(0);
    log("Official loader jump acknowledged. Select the reconnecting recovery interfaces to continue.");
    return {
      stage: "awaiting-recovery-usb",
      officialLoaderSha256: OFFICIAL_LOADER_SHA256,
      recoverySha256: expectedRecoverySha256.toLowerCase(),
      dcdReused: Boolean(reused),
      dcdProbe,
      habReport: hab ? wordHex(hab.subarray(1, 5)) : null,
      nandWritten: false,
    };
  } finally {
    await transport.close();
  }
}
