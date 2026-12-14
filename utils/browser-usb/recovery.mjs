// Browser adapters for the existing diamond3 recovery workflow. No discovery or
// permission request happens here: the UI passes explicitly selected handles.
// Source contract: crates/unfr0zen-{core,host}/src/common/recovery.rs at c524be9.
export const RECOVERY_USB = Object.freeze({ vendorId: 0x18d1, productId: 0x4ee0 });
export const INITRAMFS_USB = Object.freeze({ usbVendorId: 0x0525, usbProductId: 0xa4a7 });
export const APP_USB = Object.freeze({ usbVendorId: 0x2464, usbProductId: 0x0030 });
const RAM = 0x88000000;
const FIT = 0x83000000;
const RAM_LIMIT = 0x10000000;
const CHUNK = 1 << 20;
const encoder = new TextEncoder();
const decoder = new TextDecoder();
const hex = (number) => `0x${number.toString(16)}`;
const bytes = (value) => (value instanceof Uint8Array ? value : new Uint8Array(value));
const assert = (condition, message) => {
  if (!condition) throw new Error(message);
};
const abort = (signal) => {
  if (signal?.aborted) throw signal.reason || new Error("Cancelled");
};

function report(progress, event) {
  // A display observer must not interrupt an in-progress device transaction.
  try {
    progress?.(event);
  } catch {}
}
export function contextualError(stage, error) {
  const wrapped = new Error(`${stage}: ${error?.message || String(error)}`, { cause: error });
  wrapped.name = error?.name || "Error";
  wrapped.stage = stage;
  wrapped.originalName = error?.originalName || error?.name || "Error";
  return wrapped;
}
async function diagnosticStage(stage, label, body, { log = () => {}, progress } = {}) {
  log(`${label}: starting`);
  report(progress, { stage, state: "begin" });
  try {
    const value = await body();
    log(`${label}: completed`);
    report(progress, { stage, state: "complete" });
    return value;
  } catch (error) {
    throw contextualError(label, error);
  }
}

function deadline(promise, milliseconds, label, signal) {
  abort(signal);
  let timer;
  let onAbort;
  const limit = new Promise((_, reject) => {
    timer = setTimeout(() => reject(new Error(`${label} timed out`)), milliseconds);
    onAbort = () => reject(signal.reason || new Error("Cancelled"));
    signal?.addEventListener("abort", onAbort, { once: true });
  });
  return Promise.race([promise, limit]).finally(() => {
    clearTimeout(timer);
    signal?.removeEventListener("abort", onAbort);
  });
}

export function crc32(data) {
  let value = 0xffffffff;
  for (const byte of bytes(data)) {
    value ^= byte;
    for (let bit = 0; bit < 8; bit++) value = (value >>> 1) ^ (value & 1 ? 0xedb88320 : 0);
  }
  return (value ^ 0xffffffff) >>> 0;
}

export function parseEnvironment(image) {
  image = bytes(image);
  assert(image.length === 65536, "Installed environment has the wrong size");
  const expected = new DataView(image.buffer, image.byteOffset, image.byteLength).getUint32(0, true);
  assert(crc32(image.subarray(5)) === expected, "Installed environment CRC32 mismatch");
  const values = Object.create(null);
  let start = 5;
  for (let stop = start; stop < image.length; stop++) {
    if (image[stop] !== 0) continue;
    if (stop === start || image[start] === 255) break;
    const entry = decoder.decode(image.subarray(start, stop));
    const equal = entry.indexOf("=");
    if (equal >= 0) values[entry.slice(0, equal)] = entry.slice(equal + 1);
    start = stop + 1;
  }
  const order = [...(values.bootcmd || "").matchAll(/\brun nandboot([01])\b/g)]
    .slice(0, 2)
    .map((match) => `root${match[1]}`);
  assert(order.length === 2 && order[0] !== order[1], "Installed boot command does not select both root slots");
  for (const slot of order) {
    const script = values[`nandboot${slot.at(-1)}`] || "";
    assert(
      script.includes(`ubifsmount ubi0:${slot}`) && script.includes(`root=ubi0:${slot}`),
      `Installed script does not select ${slot}`,
    );
  }
  return { generation: image[4], order, values };
}

export function newestEnvironment(candidates) {
  assert(candidates.length, "Could not validate either installed NAND environment");
  return candidates.reduce((latest, candidate) => {
    const ahead = (candidate.generation - latest.generation + 256) % 256;
    return ahead > 0 && ahead < 128 ? candidate : latest;
  });
}

export function verifiedFit(output) {
  const listed = new Set([...output.matchAll(/^\s*Image (\d+) \(/gm)].map((match) => match[1]));
  const verified = new Set(
    [...output.matchAll(/^\s*Hash\(es\) for Image (\d+) \([^)]*\): sha(?:1|256)\+\s*$/gm)].map((match) => match[1]),
  );
  return (
    output.includes("FIT image found") &&
    !output.includes("Bad hash") &&
    listed.size >= 2 &&
    listed.size === verified.size &&
    [...listed].every((number) => verified.has(number))
  );
}

export function initramfsBootargs(values, slot) {
  assert(/^root[01]$/.test(slot), "Invalid selected slot");
  const script = values[`nandboot${slot.at(-1)}`] || "";
  const match = script.match(/setenv bootargs (.+?) && (?:bootm |run final_bootm_command(?:\s|$))/);
  assert(match, `Installed script sets no bootargs for ${slot}`);
  const args = match[1].replace(/\$\{(\w+)\}/g, (_, name) => {
    assert(Object.hasOwn(values, name), `Installed environment has no ${name}`);
    return values[name];
  });
  assert(args.split(/\s+/).includes(`root=ubi0:${slot}`) && !args.includes("'"), "Unexpected installed bootargs");
  // Prevent shell metacharacters from corrupting the quoted handoff command.
  assert(!/[\r\n\0]/.test(args), "Invalid installed bootargs characters");
  return `${args} rdinit=/init unfr0zen.slot=${slot} loglevel=4 unfr0zen.device=diamond3`;
}

export function checkDram(output, start, end) {
  const banks = [...output.matchAll(/-> start\s*=\s*0x([0-9a-f]+)\s*-> size\s*=\s*0x([0-9a-f]+)/gi)].map((match) => [
    parseInt(match[1], 16),
    parseInt(match[2], 16),
  ]);
  assert(
    banks.some(([base, size]) => base <= start && end <= base + size),
    "Initramfs lies outside reported DRAM",
  );
}

export function fastbootInterface(configurations) {
  const matches = [];
  for (const config of configurations || [])
    for (const iface of config.interfaces || []) {
      for (const alt of iface.alternates || []) {
        if (alt.interfaceClass !== 0xff || alt.interfaceSubclass !== 0x42 || alt.interfaceProtocol !== 3) continue;
        const input = alt.endpoints.filter((endpoint) => endpoint.type === "bulk" && endpoint.direction === "in");
        const output = alt.endpoints.filter((endpoint) => endpoint.type === "bulk" && endpoint.direction === "out");
        if (input.length === 1 && output.length === 1)
          matches.push({
            configuration: config.configurationValue,
            interfaceNumber: iface.interfaceNumber,
            alternateSetting: alt.alternateSetting,
            input: input[0].endpointNumber,
            output: output[0].endpointNumber,
          });
      }
    }
  assert(matches.length === 1, "Require exactly one recovery fastboot interface");
  return matches[0];
}

export class WebUsbBulk {
  static async open(device, { signal, expectedSerial, log = () => {}, progress } = {}) {
    assert(
      device.vendorId === RECOVERY_USB.vendorId && device.productId === RECOVERY_USB.productId,
      "Selected USB handle is not Gen 3 recovery",
    );
    if (expectedSerial && device.serialNumber)
      assert(device.serialNumber === expectedSerial, "Recovery USB serial mismatch");
    const endpoints = fastbootInterface(device.configurations);
    abort(signal);
    const observers = { log, progress };
    await diagnosticStage(
      "recovery-usb-open",
      "Recovery USB open",
      () => deadline(device.open(), 10000, "Opening recovery USB", signal),
      observers,
    );
    try {
      if (device.configuration?.configurationValue !== endpoints.configuration)
        await diagnosticStage(
          "recovery-usb-configure",
          "Recovery USB configuration",
          () => device.selectConfiguration(endpoints.configuration),
          observers,
        );
      await diagnosticStage(
        "recovery-usb-claim",
        "Recovery USB interface claim",
        () => device.claimInterface(endpoints.interfaceNumber),
        observers,
      );
      if (endpoints.alternateSetting !== 0)
        await diagnosticStage(
          "recovery-usb-alternate",
          "Recovery USB alternate setting",
          () => device.selectAlternateInterface(endpoints.interfaceNumber, endpoints.alternateSetting),
          observers,
        );
    } catch (error) {
      await device.close().catch(() => {});
      throw error;
    }
    log("Recovery fastboot bulk interface opened");
    return new WebUsbBulk(device, endpoints, { signal });
  }
  constructor(device, endpoints, { signal } = {}) {
    Object.assign(this, { device, endpoints, signal, failed: false });
  }
  async send(data, timeoutMs = 10000) {
    assert(!this.failed, "Recovery USB transfer previously failed; explicitly reconnect before continuing");
    data = bytes(data);
    try {
      const result = await deadline(
        this.device.transferOut(this.endpoints.output, data),
        timeoutMs,
        "Fastboot write",
        this.signal,
      );
      assert(result.status === "ok" && result.bytesWritten === data.length, "Fastboot write incomplete");
    } catch (error) {
      this.failed = true;
      throw contextualError("Recovery fastboot write", error);
    }
  }
  async receive(max, timeoutMs = 10000) {
    assert(!this.failed, "Recovery USB transfer previously failed; explicitly reconnect before continuing");
    try {
      const result = await deadline(
        this.device.transferIn(this.endpoints.input, max),
        timeoutMs,
        "Fastboot read",
        this.signal,
      );
      assert(result.status === "ok" && result.data, "Fastboot read incomplete");
      return new Uint8Array(result.data.buffer, result.data.byteOffset, result.data.byteLength).slice();
    } catch (error) {
      this.failed = true;
      throw contextualError("Recovery fastboot read", error);
    }
  }
  async close() {
    this.failed = true;
    await this.device.releaseInterface(this.endpoints.interfaceNumber).catch(() => {});
    await this.device.close().catch(() => {});
  }
}

export class Fastboot {
  constructor(bulk, { log = () => {}, progress } = {}) {
    Object.assign(this, { bulk, log, progress });
  }
  async response(command) {
    for (let count = 0; count < 1024; count++) {
      const reply = await this.bulk.receive(64, 10000);
      const kind = decoder.decode(reply.subarray(0, 4));
      const rest = decoder.decode(reply.subarray(4));
      if (kind === "INFO") {
        this.log(`Fastboot: ${rest}`);
        continue;
      }
      if (kind === "FAIL") throw new Error(`Fastboot ${command} failed: ${rest}`);
      assert(kind === "OKAY" || kind === "DATA", `Unexpected fastboot reply to ${command}`);
      return { kind, rest };
    }
    throw new Error("Too many fastboot INFO responses");
  }
  async size(command) {
    await this.bulk.send(encoder.encode(command));
    const reply = await this.response(command);
    assert(reply.kind === "DATA" && /^[0-9a-fA-F]{8}$/.test(reply.rest), "Invalid fastboot DATA size");
    const size = parseInt(reply.rest, 16);
    assert(size > 0 && size <= RAM_LIMIT, "Fastboot size outside recovery RAM buffer");
    return size;
  }
  async okay(command) {
    assert((await this.response(command)).kind === "OKAY", `Fastboot ${command} did not finish OKAY`);
  }
  async download(data) {
    data = bytes(data);
    assert(data.length > 0 && data.length <= RAM_LIMIT, "Initramfs exceeds recovery RAM buffer");
    const size = await this.size(`download:${data.length.toString(16).padStart(8, "0")}`);
    assert(size === data.length, "Device changed the fastboot download size; no data sent");
    report(this.progress, { stage: "setup-transfer", state: "transferring", transferred: 0, total: size });
    for (let offset = 0; offset < size; offset += CHUNK) {
      const chunk = data.subarray(offset, offset + CHUNK);
      await this.bulk.send(chunk, 30000);
      report(this.progress, {
        stage: "setup-transfer",
        state: "transferring",
        transferred: offset + chunk.length,
        total: size,
      });
    }
    await this.okay("download");
    report(this.progress, { stage: "setup-transfer", state: "complete", transferred: size, total: size });
  }
  async upload() {
    const size = await this.size("upload");
    const output = new Uint8Array(size);
    for (let offset = 0; offset < size;) {
      const chunk = await this.bulk.receive(Math.min(size - offset, CHUNK), 30000);
      assert(chunk.length > 0 && offset + chunk.length <= size, "Fastboot upload was truncated or oversized");
      output.set(chunk, offset);
      offset += chunk.length;
    }
    await this.okay("upload");
    return output;
  }
}

// One background reader owns the Web Serial stream; command timeouts never
// leave a second read competing with the first. Failures invalidate the session.
export class WebSerialChannel {
  static async open(port, identity, { signal, log = () => {}, progress } = {}) {
    const info = port.getInfo();
    assert(
      info.usbVendorId === identity.usbVendorId && info.usbProductId === identity.usbProductId,
      "Selected serial handle is outside the requested USB stage",
    );
    abort(signal);
    const label =
      identity.usbVendorId === INITRAMFS_USB.usbVendorId && identity.usbProductId === INITRAMFS_USB.usbProductId
        ? "Setup serial"
        : "Recovery serial";
    const observers = { log, progress };
    await diagnosticStage(
      "serial-open",
      `${label} open`,
      () => deadline(port.open({ baudRate: 115200, bufferSize: 1 << 20 }), 10000, "Opening serial port", signal),
      observers,
    );
    try {
      await diagnosticStage(
        "serial-dtr",
        `${label} DTR signal`,
        () => port.setSignals({ dataTerminalReady: true }),
        observers,
      );
    } catch (error) {
      await port.close().catch(() => {});
      throw error;
    }
    log(`${label} streams: starting`);
    try {
      const channel = new WebSerialChannel(port, { signal, label, log });
      log(`${label} streams: created`);
      return channel;
    } catch (error) {
      throw contextualError(`${label} stream creation`, error);
    }
  }
  constructor(port, { signal, label = "Serial", log = () => {} } = {}) {
    Object.assign(this, { port, signal, label, log, text: "", failure: null, closed: false, waiting: new Set() });
    this.reader = port.readable.getReader();
    this.writer = port.writable.getWriter();
    this.pump = this.readLoop();
  }
  notify() {
    for (const callback of this.waiting) callback();
    this.waiting.clear();
  }
  async readLoop() {
    const textDecoder = new TextDecoder();
    try {
      while (!this.closed) {
        const { value, done } = await this.reader.read();
        if (done) {
          if (!this.closed) this.failure = new Error("Serial port disconnected");
          break;
        }
        this.text += textDecoder.decode(value, { stream: true });
        if (this.text.length > 8 * CHUNK) throw new Error("Serial reply exceeded its bounded buffer");
        this.notify();
      }
    } catch (error) {
      this.failure = contextualError(`${this.label} read`, error);
    } finally {
      this.notify();
    }
  }
  clear() {
    this.text = "";
  }
  async write(text) {
    abort(this.signal);
    if (this.failure) throw this.failure;
    assert(!this.closed, "Serial session is unavailable");
    try {
      await deadline(this.writer.write(encoder.encode(text)), 10000, "Serial write", this.signal);
    } catch (error) {
      this.failure = contextualError(`${this.label} write`, error);
      throw this.failure;
    }
  }
  async wait(match, timeoutMs, { onQuiet, quietMs = 1000, invalidateOnTimeout = true } = {}) {
    const until = Date.now() + timeoutMs;
    let heard = this.text.length;
    let lastChange = Date.now();
    while (Date.now() < until) {
      abort(this.signal);
      const result = match(this.text);
      if (result !== undefined) return result;
      if (this.failure) throw this.failure;
      assert(!this.closed, "Serial session closed");
      if (this.text.length !== heard) {
        heard = this.text.length;
        lastChange = Date.now();
      }
      if (onQuiet && Date.now() - lastChange >= quietMs) {
        await onQuiet();
        lastChange = Date.now();
      }
      await new Promise((resolve) => {
        const wake = () => {
          clearTimeout(timer);
          this.waiting.delete(wake);
          resolve();
        };
        const timer = setTimeout(wake, Math.min(100, Math.max(1, until - Date.now())));
        this.waiting.add(wake);
      });
    }
    const failure = new Error(
      `Serial reply timed out (${this.text.length} bytes received); explicitly reconnect before continuing`,
    );
    if (invalidateOnTimeout) this.failure = failure;
    throw failure;
  }
  async close() {
    this.closed = true;
    this.notify();
    await this.reader.cancel().catch(() => {});
    await this.pump;
    this.reader.releaseLock();
    this.writer.releaseLock();
    await this.port.close().catch(() => {});
  }
}

export const atPrompt = (text) => text === "=> " || /\n=> $/.test(text);
const REJECTED = [
  "unknown command",
  "## error",
  "ubifs error",
  "error reading",
  "command failed",
  "fdt_err",
  "no fdt memory address",
  "libfdt",
];
export class UBootConsole {
  constructor(channel, { log = () => {}, progress } = {}) {
    Object.assign(this, { channel, log, progress });
  }
  async connect(timeoutMs = 20000) {
    await diagnosticStage(
      "recovery-console",
      "Recovery console marker",
      async () => {
        this.channel.clear();
        const probe = () => this.channel.write('\x15echo unfr0zen_""ready\r');
        await probe();
        await this.channel.wait(
          (text) => (atPrompt(text) && /^unfr0zen_ready\r?$/m.test(text) ? true : undefined),
          timeoutMs,
          { onQuiet: probe, quietMs: 750 },
        );
      },
      { log: this.log, progress: this.progress },
    );
    return this;
  }
  async command(line, timeoutMs = 60000, { allowFailure = false } = {}) {
    assert(!/[\r\n\0]/.test(line), "A U-Boot command must be one line");
    this.channel.clear();
    await this.channel.write(`${line}\r`);
    const output = await this.channel.wait((text) => (atPrompt(text) ? text : undefined), timeoutMs);
    if (!allowFailure)
      assert(!REJECTED.some((word) => output.toLowerCase().includes(word)), `U-Boot rejected ${line.split(" ")[0]}`);
    this.log(`Recovery: ${line.split(" ")[0]} completed`);
    return output;
  }
  async sendLast(line) {
    assert(!/[\r\n\0]/.test(line), "Invalid handoff line");
    await this.channel.write(`${line}\r`);
  }
}

export class RecoverySession {
  constructor(console, fastboot, { log = () => {}, progress } = {}) {
    Object.assign(this, { console, fastboot, log, progress, fit: null });
  }
  async checkedCrc(address, length) {
    const output = await this.console.command(`crc32 ${hex(address)} ${hex(length)}`, 90000);
    const match = output.match(/==> ([0-9a-fA-F]{8})/);
    assert(match, "U-Boot did not report a RAM CRC");
    return parseInt(match[1], 16);
  }
  async uploadRam(length) {
    assert(length > 0 && length <= RAM_LIMIT, "RAM upload length is invalid");
    const expected = await this.checkedCrc(RAM, length);
    await this.console.command(`setenv fastboot_upload_size ${hex(length)}`);
    const data = await this.fastboot.upload();
    assert(data.length === length && crc32(data) === expected, "RAM upload length or CRC mismatch");
    return data;
  }
  async inspect() {
    await this.console.command("setenv mtdparts 'mtdparts=gpmi-nand:4m(boot),500m(ubipart),8m(oopsdata)'");
    const attached = await this.console.command("ubi part ubipart", 90000);
    assert(attached.includes("attached mtd"), "UBI did not attach the installed partition");
    const candidates = [];
    for (const volume of ["env0", "env1"]) {
      try {
        const response = await this.console.command(`ubi read ${hex(RAM)} ${volume} 0x10000`);
        assert(response.includes(`Read 65536 bytes from volume ${volume}`), "Incomplete environment read");
        candidates.push({ ...parseEnvironment(await this.uploadRam(65536)), volume });
      } catch (error) {
        this.log(`${volume}: unavailable (${error.message})`);
      }
    }
    this.environment = newestEnvironment(candidates);
    for (const slot of this.environment.order) {
      const mount = await this.console.command(`ubifsmount ubi0:${slot}`, 60000, { allowFailure: true });
      if (/error|fail|not found/i.test(mount)) continue;
      const modules = await this.console.command("ubifsls /lib/modules", 30000, { allowFailure: true });
      const firmware = modules.match(/\b\d+\.\d+\.\d+-(\d+(?:\.\d+)*-\d+)\b/)?.[1] || null;
      const loaded = await this.console.command(`ubifsload ${hex(FIT)} /boot/kernel_fdt.itb`, 60000, {
        allowFailure: true,
      });
      await this.console.command("ubifsumount", 30000, { allowFailure: true });
      if (
        !loaded.includes("Loading file '/boot/kernel_fdt.itb'") ||
        !loaded.includes("Done") ||
        /error|fail/i.test(loaded)
      )
        continue;
      const report = await this.console.command(`iminfo ${hex(FIT)}`, 30000, { allowFailure: true });
      if (!verifiedFit(report)) continue;
      const size = (await this.console.command("printenv filesize", 10000)).match(/filesize=([0-9a-fA-F]+)/)?.[1];
      assert(size && parseInt(size, 16) > 0, "U-Boot did not report a FIT size");
      this.fit = { slot, size: parseInt(size, 16), crc: await this.checkedCrc(FIT, parseInt(size, 16)), firmware };
      this.log(`Selected ${slot}, native firmware ${firmware || "unknown"}`);
      return { slot, firmware, environment: this.environment };
    }
    throw new Error("Neither installed root slot has a verified bootable FIT");
  }
  serialEvidence(expectedSerial = null) {
    assert(this.environment, "Read the installed environment first");
    const values = this.environment.values;
    const reported = ["serial#", "serialno", "serial"]
      .filter((name) => values[name])
      .map((name) => ({ source: `installed environment ${name}`, serial: values[name] }));
    if (reported.length)
      assert(
        reported.every((item) => /^[A-Za-z0-9_-]{8,64}$/.test(item.serial) && item.serial === reported[0].serial),
        "Installed environment contains conflicting or invalid serial evidence",
      );
    if (expectedSerial && reported.length)
      assert(
        reported.every((item) => item.serial === expectedSerial),
        "Installed environment serial differs from the intended unit",
      );
    return {
      expectedSerial,
      serial: reported[0]?.serial || null,
      matched: expectedSerial && reported.length ? true : null,
      reported,
      limitation: reported.length
        ? "Environment identity evidence, not cryptographic identity"
        : "Installed environment contains no recognized serial; explicit selection and physical-port continuity remain necessary",
    };
  }
  async stageAndBoot(initramfs, { expectedSerial, installSession } = {}) {
    initramfs = bytes(initramfs);
    assert(this.fit && this.environment, "Inspect installed environment and verified FIT first");
    assert(initramfs.length > 0 && initramfs.length <= RAM_LIMIT, "Prepared initramfs exceeds recovery RAM buffer");
    const { slot, size, crc } = this.fit;
    const model = this.environment.values.nlmodel || "";
    assert(/^[\w.-]+$/.test(model), "Installed environment has no usable nlmodel");
    let bootargs = initramfsBootargs(this.environment.values, slot);
    if (expectedSerial !== undefined || installSession !== undefined) {
      assert(
        /^[A-Za-z0-9_-]{8,64}$/.test(expectedSerial || "") && /^[a-f0-9]{32}$/.test(installSession || ""),
        "Invalid installation identity marker",
      );
      assert(
        this.serialEvidence(expectedSerial).matched === true,
        "The installed environment did not identify the intended Nest",
      );
      bootargs += ` unfr0zen.expected_serial=${expectedSerial} unfr0zen.install_session=${installSession}`;
    }
    checkDram(await this.console.command("bdinfo", 30000), RAM, RAM + initramfs.length);
    await this.fastboot.download(initramfs);
    report(this.progress, { stage: "setup-verify-ram", state: "begin" });
    assert((await this.checkedCrc(RAM, initramfs.length)) === crc32(initramfs), "Initramfs RAM CRC mismatch");
    assert((await this.checkedCrc(FIT, size)) === crc, "Verified stock FIT changed in RAM");
    report(this.progress, { stage: "setup-verify-ram", state: "complete" });
    report(this.progress, { stage: "setup-boot", state: "begin" });
    await this.console.command("setenv initrd_high 0xffffffff");
    await this.console.command(`setenv bootargs '${bootargs}'`);
    await this.console.sendLast(
      `setenv stdout serial; setenv stderr serial; mw.l 0x20c9004 0x00100000; bootm ${hex(FIT)}#${model} ${hex(RAM)}:${hex(initramfs.length)}`,
    );
    report(this.progress, { stage: "setup-boot", state: "complete" });
    report(this.progress, { stage: "setup-reconnect", state: "waiting" });
    return { slot, initramfsBytes: initramfs.length, stockFitVerified: true };
  }
}

export async function connectRecovery(device, port, options = {}) {
  // Both arguments must have been explicitly selected by the UI. In
  // particular, Web Serial IDs alone cannot prove a physical unit's serial.
  const channel = await WebSerialChannel.open(
    port,
    { usbVendorId: RECOVERY_USB.vendorId, usbProductId: RECOVERY_USB.productId },
    options,
  );
  let bulk;
  try {
    const console = await new UBootConsole(channel, options).connect();
    bulk = await WebUsbBulk.open(device, options);
    const session = new RecoverySession(console, new Fastboot(bulk, options), options);
    return {
      session,
      console,
      channel,
      bulk,
      close: async () => {
        await bulk.close();
        await channel.close();
      },
    };
  } catch (error) {
    if (bulk) await bulk.close().catch(() => {});
    await channel.close().catch(() => {});
    throw error;
  }
}

export async function connectInitramfs(port, options = {}) {
  const channel = await WebSerialChannel.open(port, INITRAMFS_USB, options);
  try {
    const shell = await new InitramfsShell(channel, options).connect();
    return { shell, channel, close: () => channel.close() };
  } catch (error) {
    await channel.close().catch(() => {});
    throw error;
  }
}

export class InitramfsShell {
  constructor(channel, { log = () => {}, progress } = {}) {
    Object.assign(this, { channel, log, progress });
  }
  async connect(timeoutMs = 30000) {
    const until = Date.now() + timeoutMs;
    await new Promise((resolve) => setTimeout(resolve, 500));
    for (;;) {
      try {
        await this.run("true", 3000, { invalidateOnTimeout: false });
        return this;
      } catch (error) {
        if (this.channel.failure || Date.now() >= until) throw error;
      }
    }
  }
  async run(script, timeoutMs = 60000, { invalidateOnTimeout = true, sensitive = false } = {}) {
    try {
      const marker = Array.from(crypto.getRandomValues(new Uint8Array(8)), (value) =>
        value.toString(16).padStart(2, "0"),
      ).join("");
      this.channel.clear();
      await this.channel.write(`echo ${marker}:begin\n${script}\nunfr0zen_rc=$?; echo; echo ${marker}:$unfr0zen_rc\n`);
      const start = new RegExp(`${marker}:begin\\r?\\n`);
      const end = new RegExp(`\\n${marker}:(\\d+)\\r?\\n`);
      const result = await this.channel.wait(
        (text) => {
          const stop = end.exec(text);
          if (!stop) return undefined;
          const begin = start.exec(text.slice(0, stop.index));
          return { code: Number(stop[1]), output: text.slice(begin ? begin.index + begin[0].length : 0, stop.index) };
        },
        timeoutMs,
        { onQuiet: () => this.channel.write("echo\n"), invalidateOnTimeout },
      );
      assert(
        result.code === 0,
        sensitive
          ? "Private installation settings could not be verified."
          : `Initramfs command failed (${result.code}): ${result.output.slice(-500)}`,
      );
      return result.output;
    } catch (error) {
      if (sensitive)
        throw new Error(
          "Private installation settings could not be read or verified. The installer stopped without exposing their contents.",
        );
      throw error;
    } finally {
      if (sensitive) this.channel.clear();
    }
  }
  async apply() {
    this.log("Running the existing setup engine on the mounted slot");
    const observers = { log: this.log, progress: this.progress };
    const output = await diagnosticStage(
      "install-engine",
      "Existing setup engine",
      () =>
        this.run(
          "tar -xzf /bundle.tgz -C / bin/unfr0zen-apply && /bin/unfr0zen-apply /bundle.tgz /options.json /mnt /unfr0zen --remove-bundle < /dev/null 2>&1",
          900000,
          { sensitive: true },
        ),
      observers,
    );
    const result = await diagnosticStage(
      "install-result",
      "Setup result receipt",
      async () => {
        const receipt = JSON.parse(await this.run("cat /unfr0zen/result.json"));
        assert(Array.isArray(receipt.changes), "Setup engine left no valid changes receipt");
        return receipt;
      },
      observers,
    );
    return { output, result };
  }
  async handOver() {
    await this.run(
      'sync; unmounted=0; for dir in $(awk \'$2 ~ "^/mnt/" { print $2 }\' /proc/mounts | sort -r); do umount "$dir" || unmounted=1; done; [ $unmounted = 0 ] && mount -o remount,rw /mnt',
    );
    await this.channel.write("sync; touch /hand-over; kill $(pidof cat)\n");
  }
}
