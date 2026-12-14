// SPDX-License-Identifier: GPL-3.0-or-later
import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import fs from "node:fs";
import test from "node:test";
import {
  BrowserHidTransport,
  crc32,
  encodeSdpCommand,
  legacyRecoveryImage,
  loadOfficialRecovery,
  resetThermostatForNewRun,
  verifyOfficialLoaderForNewRun,
  OFFICIAL_LOADER_SHA256,
} from "./sdp.mjs";

const hex = (data) => Buffer.from(data).toString("hex");
const digest = (data) => createHash("sha256").update(data).digest("hex");

class HidDevice extends EventTarget {
  constructor() {
    super();
    this.vendorId = 0x15a2;
    this.productId = 0x0071;
    this.opened = false;
    this.writes = [];
    this.opens = 0;
    this.closes = 0;
  }
  async open() {
    this.opened = true;
    this.opens++;
  }
  async close() {
    this.opened = false;
    this.closes++;
  }
  async sendReport(id, body) {
    this.writes.push(Uint8Array.of(id, ...body));
  }
  receive(id, body) {
    const event = new Event("inputreport");
    event.reportId = id;
    event.data = new DataView(Uint8Array.from(body).buffer);
    this.dispatchEvent(event);
  }
}

class ResetRom extends HidDevice {
  constructor({ srcScr = 0x521, mismatch = false, refuseAddress, manager, disconnectAt } = {}) {
    super();
    Object.assign(this, { srcScr, mismatch, refuseAddress, manager, disconnectAt });
    this.srcWrites = 0;
  }
  disconnect() {
    this.opened = false;
    const event = new Event("disconnect");
    event.device = this;
    this.manager?.dispatchEvent(event);
  }
  async sendReport(id, body) {
    await super.sendReport(id, body);
    assert.equal(id, 1);
    const view = new DataView(body.buffer, body.byteOffset, body.byteLength);
    const kind = view.getUint16(0),
      address = view.getUint32(2);
    const width = body[6],
      count = view.getUint32(7),
      value = view.getUint32(11);
    if (kind === 0x0101) {
      assert.equal(width, 0x20);
      assert.equal(count, 4);
      assert.ok([0x020d8000, 0x020d8008].includes(address));
      const word = address === 0x020d8008 ? 0x10 : this.srcScr;
      const returned = new Uint8Array(4);
      new DataView(returned.buffer).setUint32(0, word, true);
      this.receive(3, [0x12, 0x34, 0x34, 0x12]);
      this.receive(4, returned);
      return;
    }
    assert.equal(kind, 0x0202);
    assert.ok([0x020d8000, 0x020bc000].includes(address));
    assert.equal(width, address === 0x020bc000 ? 0x10 : 0x20);
    assert.equal(count, address === 0x020bc000 ? 2 : 4);
    if (address === this.refuseAddress) {
      this.receive(4, [0x33, 0x22, 0xc0, 0]);
      return;
    }
    if (address === 0x020d8000) {
      this.srcWrites++;
      if (!this.mismatch) this.srcScr = value;
      if (this.disconnectAt === "src") {
        this.disconnect();
        throw new DOMException("Disconnected before reset request.", "NetworkError");
      }
    } else {
      assert.equal(value, 0x24);
      if (this.disconnectAt === "watchdog") {
        this.disconnect();
        return;
      }
    }
    this.receive(3, [0x12, 0x34, 0x34, 0x12]);
    this.receive(4, [0x12, 0x8a, 0x8a, 0x12]);
  }
}

test("normal reset uses only masked SRC and exact manufacturer 16-bit watchdog fixtures", async () => {
  const device = new ResetRom();
  const result = await resetThermostatForNewRun(device);
  assert.deepEqual(device.writes.map(hex), [
    "010101020d800020000000040000000000", // Read SRC_SCR.
    "010101020d800820000000040000000000", // Read SRC_SRSR; never clear status.
    "010202020d800020000000040000052000", // Preserve 0x521 except warm bit0.
    "010101020d800020000000040000000000", // Read back reset policy.
    "010202020bc00010000000020000002400", // WDOG1: 16-bit, two bytes, WDE|WDA.
    "010202020bc00010000000020000002400",
    "010202020bc00010000000020000002400",
  ]);
  assert.equal(result.resetRequested, true);
  assert.equal(result.resetCompleted, false);
  assert.equal(result.nandWritten, false);
  assert.deepEqual(result.before, { srcScr: 0x521, srcSrsr: 0x10 });
  assert.equal(result.srcScrAfter, 0x520);
  assert.equal(result.acknowledgedWrites, 3);
  const highBits = new ResetRom({ srcScr: 0xf0550021 });
  assert.equal((await resetThermostatForNewRun(highBits)).srcScrAfter, 0xf0550020);
});

test("normal reset fails closed on readback/refusal and accepts disconnect only after watchdog command", async () => {
  const mismatch = new ResetRom({ mismatch: true });
  await assert.rejects(resetThermostatForNewRun(mismatch), (error) => error.code === "RESET_CONTROL_READBACK_FAILED");
  assert.equal(mismatch.writes.length, 4);
  for (const address of [0x020d8000, 0x020bc000]) {
    const refused = new ResetRom({ refuseAddress: address });
    await assert.rejects(resetThermostatForNewRun(refused), (error) => error.code === "RESET_REGISTER_REFUSED");
    assert.equal(refused.writes.length, address === 0x020d8000 ? 3 : 5);
  }
  const manager = new EventTarget();
  const navigatorDescriptor = Object.getOwnPropertyDescriptor(globalThis, "navigator");
  Object.defineProperty(globalThis, "navigator", { configurable: true, value: { hid: manager } });
  try {
    const early = new ResetRom({ manager, disconnectAt: "src" });
    await assert.rejects(resetThermostatForNewRun(early), { name: "NetworkError" });
    assert.equal(early.writes.length, 3);
    const expected = new ResetRom({ manager, disconnectAt: "watchdog" });
    const result = await resetThermostatForNewRun(expected);
    assert.equal(expected.writes.length, 5);
    assert.equal(result.disconnectObserved, true);
    assert.equal(result.resetWriteAttempts, 1);
    assert.equal(result.acknowledgedWrites, 0);
    assert.equal(result.resetRequested, true);
    assert.equal(result.resetCompleted, false);
  } finally {
    if (navigatorDescriptor) Object.defineProperty(globalThis, "navigator", navigatorDescriptor);
    else delete globalThis.navigator;
  }
});

test("SDP command fixtures match native hidapi wire framing", () => {
  assert.equal(hex(encodeSdpCommand(0x0404, 0x877ff400, 0x60c00)), "010404877ff4002000060c000000000000");
  assert.equal(hex(encodeSdpCommand(0x0101, 0x80, 4)), "0101010000008020000000040000000000");
  assert.throws(() => encodeSdpCommand(0x0202, 0, 0), /Unsupported/);
  assert.throws(() => encodeSdpCommand(0x0404, -1, 4), /Invalid/);
});

test("legacy header has independent valid CRCs, fixed recovery entry and bounded size", () => {
  assert.equal(crc32(new TextEncoder().encode("123456789")), 0xcbf43926);
  const payload = Uint8Array.of(1, 2, 3, 4, 5);
  const image = legacyRecoveryImage(payload);
  const view = new DataView(image.buffer);
  assert.equal(view.getUint32(0), 0x27051956);
  assert.equal(view.getUint32(12), 5);
  assert.equal(view.getUint32(16), 0x87800000);
  assert.equal(view.getUint32(20), 0x87800000);
  assert.equal(view.getUint32(24), 0x470b99f4);
  const saved = view.getUint32(4);
  const header = image.slice(0, 64);
  header.fill(0, 4, 8);
  assert.equal(saved, crc32(header));
  assert.deepEqual(image.slice(64), payload);
  assert.throws(() => legacyRecoveryImage(new Uint8Array(3)), /size/);
  assert.throws(() => legacyRecoveryImage(new Uint8Array(4 * 1024 * 1024 + 1)), /size/);
});

test("WebHID maps report IDs separately, queues early reports and cleans up", async () => {
  const device = new HidDevice();
  const transport = new BrowserHidTransport(device);
  await transport.open();
  await transport.write(Uint8Array.of(2, 1, 2, 3));
  assert.deepEqual(device.writes, [Uint8Array.of(2, 1, 2, 3)]);
  device.receive(3, [0x12, 0x34, 0x34, 0x12]);
  assert.deepEqual(await transport.read(), Uint8Array.of(3, 0x12, 0x34, 0x34, 0x12));
  const pending = transport.read();
  device.receive(4, [0x88, 0x88, 0x88, 0x88]);
  assert.deepEqual(await pending, Uint8Array.of(4, 0x88, 0x88, 0x88, 0x88));
  assert.equal((await transport.read(1)).length, 0);
  await transport.close();
  assert.equal(device.opens, 1);
  assert.equal(device.closes, 1);
  device.receive(4, [1]);
  assert.equal(transport.queue.length, 0);
});

test("abort rejects a pending read and prevents later sends", async () => {
  const device = new HidDevice();
  const controller = new AbortController();
  const transport = new BrowserHidTransport(device, { signal: controller.signal });
  await transport.open();
  const pending = transport.read(10000);
  controller.abort();
  await assert.rejects(pending, { name: "AbortError" });
  await assert.rejects(transport.write(Uint8Array.of(1)), { name: "AbortError" });
  assert.equal(device.writes.length, 0);
  await transport.close();
});

test("wrong HID identity or unverified artifacts cannot open a device", async () => {
  const wrong = new HidDevice();
  wrong.productId = 0x007d;
  await assert.rejects(new BrowserHidTransport(wrong).open(), /Gen 3/);
  assert.equal(wrong.opens, 0);
  const device = new HidDevice();
  const data = new Uint8Array(0x60c00);
  await assert.rejects(loadOfficialRecovery(device, data, Uint8Array.of(1, 2, 3, 4)), /recovery SHA/);
  await assert.rejects(
    loadOfficialRecovery(device, data, Uint8Array.of(1, 2, 3, 4), {
      expectedRecoverySha256: "0".repeat(64),
    }),
    /Official loader SHA/,
  );
  await assert.rejects(verifyOfficialLoaderForNewRun(device, data), /Official loader SHA/);
  assert.equal(device.opens, 0);
  assert.equal(device.writes.length, 0);
});

// Uses only the pinned public manufacturer loader, supplied outside Git.
// The simulated ROM does not open a USB device or use a recovery executable.
const officialPath = process.env.THAW_OFFICIAL_LOADER_TEST;
test(
  "official loader sequence readbacks, verification-only prefix and one-DCD-per-power-on behavior",
  { skip: !officialPath },
  async () => {
    const official = new Uint8Array(fs.readFileSync(officialPath));
    assert.equal(digest(official), OFFICIAL_LOADER_SHA256);
    const recovery = Uint8Array.of(1, 2, 3, 4, 5);
    const options = { expectedRecoverySha256: digest(recovery) };
    class Rom extends HidDevice {
      constructor(record = [0, 0], corrupt = false, refuse = false) {
        super();
        this.memory = new Map();
        this.transfer = null;
        this.commands = [];
        this.corrupt = corrupt;
        this.refuse = refuse;
        this.storeWord(0x80, 0x11);
        this.storeWord(0x00900a04, record[0]);
        this.storeWord(0x00900a08, record[1]);
      }
      store(address, bytes) {
        for (let i = 0; i < bytes.length; i++) this.memory.set(address + i, bytes[i]);
      }
      storeWord(address, word) {
        const bytes = new Uint8Array(4);
        new DataView(bytes.buffer).setUint32(0, word, true);
        this.store(address, bytes);
      }
      ack(word) {
        this.receive(3, [0x12, 0x34, 0x34, 0x12]);
        this.receive(4, word);
      }
      async sendReport(id, body) {
        if (id === 2) {
          assert.ok(this.transfer);
          const take = Math.min(this.transfer.count, body.length);
          this.store(this.transfer.address, body.subarray(0, take));
          this.transfer.address += take;
          this.transfer.count -= take;
          if (!this.transfer.count) {
            if (this.corrupt && this.transfer.kind === 0x0404) this.memory.set(this.transfer.address - 1, 0xff);
            this.ack(this.transfer.kind === 0x0a0a ? [0x12, 0x8a, 0x8a, 0x12] : [0x88, 0x88, 0x88, 0x88]);
            this.transfer = null;
          }
          return;
        }
        const view = new DataView(body.buffer, body.byteOffset, body.byteLength);
        const kind = view.getUint16(0),
          address = view.getUint32(2),
          count = view.getUint32(7);
        this.commands.push(kind);
        if (kind === 0x0101) {
          this.receive(3, [0x12, 0x34, 0x34, 0x12]);
          const data = Uint8Array.from({ length: count }, (_, i) => this.memory.get(address + i) || 0);
          for (let i = 0; i < data.length; i += 64) this.receive(4, data.subarray(i, i + 64));
        } else if (kind === 0x0404 || kind === 0x0a0a) {
          if (kind === 0x0a0a) {
            this.storeWord(0x00900a04, address);
            this.storeWord(0x00900a08, count);
          }
          this.transfer = { kind, address, count };
        } else if (kind === 0x0b0b) {
          this.receive(3, [0x12, 0x34, 0x34, 0x12]);
          if (this.refuse) this.receive(4, [0x33, 0x21, 0xc0, 0]);
        } else assert.fail(`Unexpected kind ${kind}`);
      }
    }
    const verifyOnly = new Rom();
    const verified = await verifyOfficialLoaderForNewRun(verifyOnly, official);
    assert.equal(verified.stage, "official-loader-verified");
    assert.equal(verified.officialLoaderSha256, OFFICIAL_LOADER_SHA256);
    assert.equal(verified.uploadedBytes, 0x60c00);
    assert.equal(verified.readbackBytes, 0x60c00);
    assert.equal(verified.dcdProbe.known, true);
    assert.equal(verified.dcdProbe.recordAddress, 0);
    assert.equal(verified.nandWritten, false);
    assert.equal(verified.executed, false);
    assert.equal(verified.recoveryUploaded, false);
    assert.equal(
      verifyOnly.commands.filter((kind) => kind === 0x0404).length,
      1,
      "Only the official loader is uploaded",
    );
    assert.equal(verifyOnly.commands.filter((kind) => kind === 0x0a0a).length, 1);
    assert.ok(!verifyOnly.commands.includes(0x0b0b), "The verification prefix never executes the loader");
    assert.equal(verifyOnly.memory.has(0x83000000), false, "No recovery payload is staged");
    assert.deepEqual(
      Uint8Array.from({ length: 4 }, (_, i) => verifyOnly.memory.get(0x877ff400 + 12 + i)),
      official.slice(12, 16),
      "The IVT is not adjusted during verification",
    );
    const priorForVerification = new Rom([0x00910000, 608]);
    await assert.rejects(
      verifyOfficialLoaderForNewRun(priorForVerification, official, { requireFreshDcd: false }),
      (error) => error.code === "RESTART_REQUIRED" && error.nandWritten === false,
    );
    assert.deepEqual(priorForVerification.commands, [0x0101, 0x0101, 0x0101]);
    const corruptVerification = new Rom([0, 0], true);
    await assert.rejects(
      verifyOfficialLoaderForNewRun(corruptVerification, official),
      (error) => error.code === "THAW_SDP_READBACK_MISMATCH" && error.nandWritten === false,
    );
    assert.ok(!corruptVerification.commands.includes(0x0b0b));
    const first = new Rom();
    const progress = [];
    assert.equal(
      (
        await loadOfficialRecovery(first, official, recovery, {
          ...options,
          onProgress: (event) => progress.push({ ...event }),
          requireFreshDcd: true,
        })
      ).dcdReused,
      false,
    );
    assert.ok(first.commands.includes(0x0a0a));
    assert.equal(first.commands.at(-1), 0x0b0b);
    const ivt = Uint8Array.from({ length: 4 }, (_, i) => first.memory.get(0x877ff400 + 12 + i));
    assert.deepEqual(ivt, new Uint8Array(4));
    const groups = [];
    for (const event of progress) {
      if (groups.at(-1)?.[0].label !== event.label) groups.push([]);
      groups.at(-1).push(event);
    }
    assert.deepEqual(
      groups.map((events) => [events[0].stage, events[0].label, events[0].total]),
      [
        ["transfer", "Preparing thermostat", 0x60c00],
        ["verify", "Checking connection", 0x60c00],
        ["transfer", "Preparing installation", 1024],
        ["verify", "Checking installation", 1024],
        ["reconnect", "Reconnecting thermostat", 0],
      ],
    );
    for (const events of groups) {
      const total = events[0].total;
      assert.equal(events[0].transferred, 0);
      assert.equal(events.at(-1).transferred, total);
      assert.ok(events.length <= Math.ceil(total / 65536) + 1);
      for (let i = 1; i < events.length; i++) {
        assert.ok(events[i].transferred > events[i - 1].transferred);
        assert.ok(events[i].transferred === total || events[i].transferred - events[i - 1].transferred >= 65536);
      }
    }
    const reused = new Rom([0x00910000, 608]);
    assert.equal(
      (
        await loadOfficialRecovery(reused, official, recovery, {
          ...options,
          onProgress: () => {
            throw new Error("Synthetic renderer error");
          },
        })
      ).dcdReused,
      true,
    );
    assert.ok(!reused.commands.includes(0x0a0a));
    const conflict = new Rom([0x00907000, 256]);
    await assert.rejects(loadOfficialRecovery(conflict, official, recovery, options), /Power-cycle/);
    assert.ok(!conflict.commands.includes(0x0404));
    const previous = new Rom([0x00910000, 608]);
    await assert.rejects(
      loadOfficialRecovery(previous, official, recovery, { ...options, requireFreshDcd: true }),
      (error) =>
        error.code === "RESTART_REQUIRED" &&
        error.restartRequired &&
        error.nandWritten === false &&
        error.dcdProbe.recordAddress === 0x00910000,
    );
    assert.deepEqual(previous.commands, [0x0101, 0x0101, 0x0101]);
    const unknown = new Rom();
    unknown.storeWord(0x80, 0x12);
    await assert.rejects(
      loadOfficialRecovery(unknown, official, recovery, { ...options, requireFreshDcd: true }),
      (error) =>
        error.code === "FRESH_DCD_CHECK_UNAVAILABLE" && error.freshCheckUnavailable && error.nandWritten === false,
    );
    assert.deepEqual(unknown.commands, [0x0101]);
    const corruptProgress = [];
    await assert.rejects(
      loadOfficialRecovery(new Rom([0, 0], true), official, recovery, {
        ...options,
        onProgress: (event) => corruptProgress.push(event),
      }),
      /readback mismatch/,
    );
    const verification = corruptProgress.filter((event) => event.stage === "verify");
    assert.ok(verification.length > 0 && verification.at(-1).transferred < verification.at(-1).total);
    const stale = new Rom([0x00910000, 608], true);
    await assert.rejects(loadOfficialRecovery(stale, official, recovery, options), (error) => {
      assert.equal(error.code, "THAW_DCD_RESTART_REQUIRED");
      assert.equal(error.nandWritten, false);
      assert.equal(error.stage, "loader-readback");
      assert.match(error.message, /received 0xff, expected 0x[0-9a-f]{2}/);
      return true;
    });
    assert.ok(!stale.commands.includes(0x0a0a), "A recorded DCD is never forced to run twice");
    assert.ok(!stale.commands.includes(0x0b0b), "A mismatching loader is never executed");
    const disconnected = new Rom([0x00910000, 608]);
    const send = disconnected.sendReport.bind(disconnected);
    disconnected.sendReport = async (id, body) => {
      if (id === 2) throw new DOMException("The device has been lost.", "NetworkError");
      return send(id, body);
    };
    await assert.rejects(loadOfficialRecovery(disconnected, official, recovery, options), (error) => {
      assert.equal(error.name, "NetworkError");
      assert.doesNotMatch(error.message, /Power-cycle/);
      return true;
    });
    await assert.rejects(
      loadOfficialRecovery(new Rom([0, 0], false, true), official, recovery, options),
      /refused.*No fallback/,
    );
  },
);
