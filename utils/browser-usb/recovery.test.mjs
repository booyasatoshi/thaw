import test from "node:test";
import assert from "node:assert/strict";
import {
  crc32,
  parseEnvironment,
  newestEnvironment,
  verifiedFit,
  initramfsBootargs,
  checkDram,
  fastbootInterface,
  Fastboot,
  atPrompt,
  RecoverySession,
  InitramfsShell,
  WebSerialChannel,
  WebUsbBulk,
  UBootConsole,
} from "./recovery.mjs";

const encode = (value) => new TextEncoder().encode(value);
const decode = (value) => new TextDecoder().decode(value);
function environment(generation = 1) {
  const values = {
    bootcmd: "run nandboot0; run nandboot1",
    nlmodel: "Diamond-1.3",
    nandboot0: `ubifsmount ubi0:root0 && setenv bootargs root=ubi0:root0 \${console} && bootm 0x83000000`,
    nandboot1: `ubifsmount ubi0:root1 && setenv bootargs root=ubi0:root1 \${console} && bootm 0x83000000`,
    console: "console=ttymxc0,115200",
  };
  const image = new Uint8Array(65536);
  image[4] = generation;
  image.set(
    encode(
      `${Object.entries(values)
        .map(([name, value]) => `${name}=${value}`)
        .join("\0")}\0\0`,
    ),
    5,
  );
  new DataView(image.buffer).setUint32(0, crc32(image.subarray(5)), true);
  return { image, values };
}

test("installed boot order is accepted only with valid CRC and matching root scripts", () => {
  assert.equal(crc32(encode("123456789")), 0xcbf43926);
  const { image } = environment();
  assert.deepEqual(parseEnvironment(image).order, ["root0", "root1"]);
  image[200] ^= 1;
  assert.throws(() => parseEnvironment(image), /CRC/);
  assert.throws(() => parseEnvironment(image.subarray(1)), /size/);
  assert.equal(newestEnvironment([{ generation: 255 }, { generation: 0 }]).generation, 0);
  assert.equal(newestEnvironment([{ generation: 8 }, { generation: 7 }]).generation, 8);
});

test("FIT verification requires every listed image and never accepts a bad hash", () => {
  const valid =
    "FIT image found\n Image 0 (kernel)\n Image 1 (fdt)\n Hash(es) for Image 0 (kernel): sha256+\n Hash(es) for Image 1 (fdt): sha1+\n";
  assert.equal(verifiedFit(valid), true);
  assert.equal(verifiedFit(valid.replace("Image 1 (fdt): sha1+", "Image 2 (fdt): sha1+")), false);
  assert.equal(verifiedFit(`${valid}Bad hash`), false);
});

test("stock bootargs and DRAM are validated before the handoff", () => {
  const { values } = environment();
  assert.match(initramfsBootargs(values, "root0"), /root=ubi0:root0 console=ttymxc0,115200 rdinit=\/init/);
  assert.throws(() => initramfsBootargs({ ...values, console: "bad'" }, "root0"));
  assert.throws(() => initramfsBootargs({ ...values, console: "bad\n" }, "root0"));
  assert.throws(() => initramfsBootargs({ ...values, console: undefined }, "wrong"));
  checkDram("-> start = 0x80000000\n-> size = 0x20000000", 0x88000000, 0x88100000);
  assert.throws(() => checkDram("-> start = 0x80000000\n-> size = 0x08000000", 0x88000000, 0x88100000));
  assert.equal(atPrompt("crc32 ... ==> "), false);
  assert.equal(atPrompt("crc32 ... ==> 12345678\r\n=> "), true);
});

test("only a unique fastboot vendor interface is selected", () => {
  const alt = {
    interfaceClass: 255,
    interfaceSubclass: 0x42,
    interfaceProtocol: 3,
    alternateSetting: 0,
    endpoints: [
      { type: "bulk", direction: "in", endpointNumber: 1 },
      { type: "bulk", direction: "out", endpointNumber: 2 },
    ],
  };
  const configuration = { configurationValue: 1, interfaces: [{ interfaceNumber: 2, alternates: [alt] }] };
  assert.deepEqual(fastbootInterface([configuration]), {
    configuration: 1,
    interfaceNumber: 2,
    alternateSetting: 0,
    input: 1,
    output: 2,
  });
  assert.throws(() => fastbootInterface([configuration, configuration]), /exactly one/);
  assert.throws(
    () =>
      fastbootInterface([
        { ...configuration, interfaces: [{ interfaceNumber: 0, alternates: [{ ...alt, interfaceClass: 8 }] }] },
      ]),
    /exactly one/,
  );
});

function bulk(replies) {
  return {
    sent: [],
    async send(data) {
      this.sent.push(bytes(data));
    },
    async receive() {
      return encode(replies.shift() || "");
    },
  };
}
const bytes = (data) => new Uint8Array(data).slice();
test("fastboot does not transfer payload after a changed size or FAIL", async () => {
  const mismatch = bulk(["DATA00000010"]);
  await assert.rejects(new Fastboot(mismatch).download(encode("data")), /changed/);
  assert.deepEqual(mismatch.sent.map(decode), ["download:00000004"]);
  await assert.rejects(new Fastboot(bulk(["FAILdenied"])).download(encode("data")), /denied/);
  await assert.rejects(new Fastboot(bulk(["DATAnot-hex"])).upload(), /Invalid/);
  await assert.rejects(new Fastboot(bulk(["DATAffffffff"])).upload(), /outside/);
  await assert.rejects(new Fastboot(bulk(["DATA00000008", "short"])).upload(), /truncated/);
});

test("fastboot handles INFO and bounded download/upload byte transcripts", async () => {
  const download = bulk(["INFOworking", "DATA00000004", "OKAY"]);
  await new Fastboot(download).download(encode("data"));
  assert.deepEqual(download.sent.map(decode), ["download:00000004", "data"]);
  assert.equal(decode(await new Fastboot(bulk(["DATA00000004", "data", "OKAY"])).upload()), "data");
});

test("recovery will not boot with missing inspection or changed RAM contents", async () => {
  const commands = [];
  const console = {
    command: async (line) => {
      commands.push(line);
      return "-> start = 0x80000000\n-> size = 0x20000000";
    },
    sendLast: async (line) => commands.push(line),
  };
  const session = new RecoverySession(console, { download: async () => {} });
  await assert.rejects(session.stageAndBoot(encode("initramfs")), /Inspect/);
  session.environment = parseEnvironment(environment().image);
  session.fit = { slot: "root0", size: 100, crc: 42 };
  const initramfs = encode("initramfs");
  session.checkedCrc = async (address) => (address === 0x88000000 ? crc32(initramfs) : 24);
  await assert.rejects(session.stageAndBoot(initramfs), /changed/);
  assert.equal(
    commands.some((line) => line.includes("bootm")),
    false,
  );
  assert.equal(session.serialEvidence("MOCK-SERIAL").matched, null);
  session.environment.values["serial#"] = "OTHER-SERIAL";
  assert.throws(() => session.serialEvidence("MOCK-SERIAL"), /differs/);
});

test("initramfs shell ignores stale output and validates current command status", async () => {
  const channel = {
    clear() {},
    async write(line) {
      this.line = line;
    },
    async wait(match) {
      const marker = this.line.match(/^echo ([0-9a-f]+):begin/)[1];
      assert.equal(match("stale output\n0000000000000000:0\n"), undefined);
      return match(`junk\n${marker}:begin\r\nresult\n${marker}:0\r\n`);
    },
  };
  assert.equal(await new InitramfsShell(channel).run("true"), "result");
  channel.wait = async function (match) {
    const marker = this.line.match(/^echo ([0-9a-f]+):begin/)[1];
    return match(`${marker}:begin\nfailed\n${marker}:1\n`);
  };
  await assert.rejects(new InitramfsShell(channel).run("false"), /failed/);
});

test("sensitive shell failures redact echoed settings and clear the serial buffer", async () => {
  let cleared = 0;
  const channel = {
    clear() {
      cleared++;
    },
    async write(line) {
      this.line = line;
    },
    async wait(match) {
      const marker = this.line.match(/^echo ([0-9a-f]+):begin/)[1];
      return match(`${marker}:begin\nPRIVATE-MQTT-PASSWORD\n${marker}:1\n`);
    },
  };
  await assert.rejects(new InitramfsShell(channel).run("private command", 1000, { sensitive: true }), (error) => {
    assert.doesNotMatch(error.message, /PRIVATE-MQTT-PASSWORD|private command/);
    return true;
  });
  assert.equal(cleared, 2);
});

function serialPortFixture({ failOpen, failDtr } = {}) {
  const calls = [];
  let endRead;
  return {
    calls,
    getInfo: () => ({ usbVendorId: 0x18d1, usbProductId: 0x4ee0 }),
    async open(options) {
      calls.push(["open", options]);
      if (failOpen) throw failOpen;
    },
    async setSignals(signals) {
      calls.push(["signals", signals]);
      if (failDtr) throw failDtr;
    },
    async close() {
      calls.push(["close"]);
    },
    readable: {
      getReader() {
        calls.push(["reader"]);
        return {
          read() {
            calls.push(["read"]);
            return new Promise((resolve) => {
              endRead = resolve;
            });
          },
          async cancel() {
            endRead?.({ done: true });
          },
          releaseLock() {},
        };
      },
    },
    writable: {
      getWriter() {
        calls.push(["writer"]);
        return { async write() {}, releaseLock() {} };
      },
    },
  };
}

test("serial diagnostics retain native open/DTR order and preserve precise driver errors", async () => {
  const events = [],
    logs = [];
  const port = serialPortFixture();
  const channel = await WebSerialChannel.open(
    port,
    { usbVendorId: 0x18d1, usbProductId: 0x4ee0 },
    { progress: (event) => events.push(event), log: (line) => logs.push(line) },
  );
  assert.deepEqual(port.calls.slice(0, 5), [
    ["open", { baudRate: 115200, bufferSize: 1 << 20 }],
    ["signals", { dataTerminalReady: true }],
    ["reader"],
    ["writer"],
    ["read"],
  ]);
  assert.deepEqual(
    events.map((event) => [event.stage, event.state]),
    [
      ["serial-open", "begin"],
      ["serial-open", "complete"],
      ["serial-dtr", "begin"],
      ["serial-dtr", "complete"],
    ],
  );
  assert.ok(logs.includes("Recovery serial streams: created"));
  await channel.close();
  for (const failureKind of ["failOpen", "failDtr"]) {
    const original = new DOMException("The device has been lost.", "NetworkError");
    const failing = serialPortFixture({ [failureKind]: original });
    await assert.rejects(WebSerialChannel.open(failing, { usbVendorId: 0x18d1, usbProductId: 0x4ee0 }), (error) => {
      assert.equal(error.name, "NetworkError");
      assert.equal(error.cause, original);
      assert.match(error.stage, failureKind === "failOpen" ? /serial open$/ : /DTR signal$/);
      return true;
    });
    assert.equal(
      failing.calls.some(([name]) => name === "close"),
      failureKind === "failDtr",
    );
  }
});

test("console readiness and WebUSB claim failures identify the exact connection step", async () => {
  const events = [];
  const channel = {
    clear() {},
    async write() {},
    async wait(match) {
      return match("unfr0zen_ready\r\n=> ");
    },
  };
  await new UBootConsole(channel, { progress: (event) => events.push(event) }).connect();
  assert.deepEqual(
    events.map((event) => [event.stage, event.state]),
    [
      ["recovery-console", "begin"],
      ["recovery-console", "complete"],
    ],
  );
  const original = new DOMException("The device has been lost.", "NetworkError");
  channel.wait = async () => {
    throw original;
  };
  await assert.rejects(
    new UBootConsole(channel).connect(),
    (error) => error.cause === original && error.stage === "Recovery console marker",
  );
  const calls = [];
  const device = {
    vendorId: 0x18d1,
    productId: 0x4ee0,
    configuration: { configurationValue: 1 },
    configurations: [
      {
        configurationValue: 1,
        interfaces: [
          {
            interfaceNumber: 2,
            alternates: [
              {
                interfaceClass: 255,
                interfaceSubclass: 0x42,
                interfaceProtocol: 3,
                alternateSetting: 0,
                endpoints: [
                  { type: "bulk", direction: "in", endpointNumber: 1 },
                  { type: "bulk", direction: "out", endpointNumber: 2 },
                ],
              },
            ],
          },
        ],
      },
    ],
    async open() {
      calls.push("open");
    },
    async claimInterface() {
      calls.push("claim");
      throw original;
    },
    async close() {
      calls.push("close");
    },
  };
  await assert.rejects(
    WebUsbBulk.open(device),
    (error) => error.cause === original && error.stage === "Recovery USB interface claim",
  );
  assert.deepEqual(calls, ["open", "claim", "close"]);
});

test("download progress reports actual completed chunks and never claims completion before OKAY", async () => {
  const events = [];
  const data = new Uint8Array((1 << 20) + 3);
  const pipe = bulk([`DATA${data.length.toString(16).padStart(8, "0")}`, "OKAY"]);
  await new Fastboot(pipe, { progress: (event) => events.push(event) }).download(data);
  assert.deepEqual(
    events.map((event) => [event.state, event.transferred, event.total]),
    [
      ["transferring", 0, data.length],
      ["transferring", 1 << 20, data.length],
      ["transferring", data.length, data.length],
      ["complete", data.length, data.length],
    ],
  );
  assert.deepEqual(
    pipe.sent.map((item) => item.length),
    [17, 1 << 20, 3],
  );
  const failedEvents = [];
  await assert.rejects(
    new Fastboot(bulk(["DATA00000004", "FAILstopped"]), { progress: (event) => failedEvents.push(event) }).download(
      encode("data"),
    ),
    /stopped/,
  );
  assert.equal(
    failedEvents.some((event) => event.state === "complete"),
    false,
  );
});

test("RAM verification, boot and reconnect progress follow the existing handoff sequence", async () => {
  const events = [],
    commands = [];
  const session = new RecoverySession(
    {
      command: async (line) => {
        commands.push(line);
        return "-> start = 0x80000000\n-> size = 0x20000000";
      },
      sendLast: async (line) => commands.push(line),
    },
    { download: async () => commands.push("download") },
    { progress: (event) => events.push(event) },
  );
  session.environment = parseEnvironment(environment().image);
  session.fit = { slot: "root0", size: 100, crc: 42 };
  const image = encode("initramfs");
  session.checkedCrc = async (address) => (address === 0x88000000 ? crc32(image) : 42);
  await session.stageAndBoot(image);
  assert.deepEqual(
    events.map((event) => [event.stage, event.state]),
    [
      ["setup-verify-ram", "begin"],
      ["setup-verify-ram", "complete"],
      ["setup-boot", "begin"],
      ["setup-boot", "complete"],
      ["setup-reconnect", "waiting"],
    ],
  );
  assert.ok(commands.indexOf("download") < commands.findIndex((command) => command.includes("bootm")));
});

test("setup progress emits no private output and completes only after a valid result receipt", async () => {
  const events = [],
    logs = [],
    scripts = [];
  const shell = new InitramfsShell({}, { progress: (event) => events.push(event), log: (line) => logs.push(line) });
  shell.run = async (script) => {
    scripts.push(script);
    return script.startsWith("cat ") ? '{"changes":[]}' : "PRIVATE_ENGINE_OUTPUT";
  };
  const result = await shell.apply();
  assert.equal(result.output, "PRIVATE_ENGINE_OUTPUT");
  assert.deepEqual(
    events.map((event) => [event.stage, event.state]),
    [
      ["install-engine", "begin"],
      ["install-engine", "complete"],
      ["install-result", "begin"],
      ["install-result", "complete"],
    ],
  );
  assert.doesNotMatch(JSON.stringify({ events, logs }), /PRIVATE_ENGINE_OUTPUT|root_hash|shadow|options\.json/);
  assert.equal(scripts.length, 2);
});
