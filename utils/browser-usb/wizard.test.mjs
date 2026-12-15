import test from "node:test";
import assert from "node:assert/strict";
import { WizardController, detectedMode, renderWizardView } from "./wizard.mjs";
import { readFile } from "node:fs/promises";
import { RELEASE } from "./verify.mjs";

const SERIAL = "MOCK-NEST-0001";
const DAEMON = "5390dac78ef73c59f0679eefbd9fae75f7c5a6e6639bec006c86b23ca5640e9e";
const ids = {
  application: ["2464", "0031"],
  download: ["15a2", "0071"],
  recovery: ["18d1", "4ee0"],
  setup: ["0525", "a4a7"],
};
function evidence(mode, overrides = {}) {
  return {
    expectedSerial: SERIAL,
    initialAppSerialVerified: true,
    samePhysicalPort: true,
    onlyOneThermostat: true,
    ready: true,
    current: {
      vendor: ids[mode]?.[0],
      product: ids[mode]?.[1],
      connectionId: `fixture-${mode}`,
      serial: mode === "application" ? SERIAL : null,
    },
    ...overrides,
  };
}
function fixture({
  mode = "application",
  grants = true,
  previous = null,
  applyFailure = false,
  requiresApplicationStart = false,
} = {}) {
  const f = {
    mode,
    previous,
    calls: [],
    receipts: [],
    permissionRequests: [],
    rejectedOnce: false,
    options: { ssh: false, usb_shell: false },
    guardOverride: {},
  };
  const hid = { vendorId: 0x15a2, productId: 0x0071 };
  const usb = { vendorId: 0x18d1, productId: 0x4ee0 };
  const recoveryPort = { getInfo: () => ({ usbVendorId: 0x18d1, usbProductId: 0x4ee0 }) };
  const setupPort = { getInfo: () => ({ usbVendorId: 0x0525, usbProductId: 0xa4a7 }) };
  f.grants = { hid: grants ? [hid] : [], usb: grants ? [usb] : [], serial: grants ? [recoveryPort, setupPort] : [] };
  const shell = {
    async run(script) {
      if (script === "cat /options.json") return JSON.stringify(f.options);
      if (script.startsWith("awk -F:")) return "$6$fixture\n";
      if (script.startsWith("printf '%s'")) {
        f.calls.push("preserve settings in RAM");
        f.options = JSON.parse(Buffer.from(script.match(/^printf '%s' '([^']+)'/)[1], "base64").toString());
        return "";
      }
      if (script.startsWith("mount -t ubifs -o ro")) {
        f.calls.push("read back flash");
        return `unfr0zen ${f.manifest.version}\n${f.manifest.daemonSha256 || DAEMON}  /mnt/media/scratch/.unfr0zen/bin/nestlocal\n`;
      }
      throw new Error(`Unexpected fixture shell command ${script}`);
    },
    async apply() {
      f.calls.push("apply once");
      assert.equal(f.receipts.at(-1).deviceWritesStarted, true, "Receipt precedes flash apply");
      if (applyFailure) throw new Error("fixture transfer interrupted");
      return { result: { changes: [{ action: "write", name: "nestlocal" }] } };
    },
    async handOver() {
      f.calls.push("start thermostat");
      f.mode = "application";
    },
  };
  f.shell = shell;
  f.manifest = {
    format: 1,
    device: RELEASE.device,
    version: RELEASE.version,
    expectedSerial: SERIAL,
    attemptId: "fixture-attempt-1",
    requiresApplicationStart,
    preserveRootHashBeforeApply: true,
    files: Object.fromEntries(
      ["official", "recovery", "initramfs", "bundle"].map((name) => [name, { size: 1, sha256: "fixture" }]),
    ),
  };
  f.deps = {
    getManifest: async () => f.manifest,
    getPreviousReceipt: async () => f.previous,
    newAttempt: async (previousAttemptId) => {
      f.calls.push(`new attempt after ${previousAttemptId}`);
      f.previous = null;
      f.manifest = { ...f.manifest, attemptId: "fixture-attempt-2", requiresApplicationStart: true };
      return f.manifest;
    },
    getGuard: async () => evidence(f.mode, f.guardOverride),
    getAsset: async (name) => {
      f.calls.push(`verify ${name}`);
      return new Uint8Array([1]);
    },
    sha256: async () => "fixture",
    verifyRelease: async () => ({
      version: RELEASE.version,
      device: RELEASE.device,
      files: Object.fromEntries([
        ["assets/nestlocal", { sha256: DAEMON }],
        ...Array.from({ length: 19 }, (_, i) => [`file${i}`, {}]),
      ]),
    }),
    saveReceipt: async (receipt) => {
      f.receipts.push(JSON.parse(JSON.stringify(receipt)));
    },
    granted: async (kind) => f.grants[kind],
    requestPermission: (kind, requestIds) => {
      f.permissionRequests.push({ kind, requestIds });
      if (f.rejectNextPermission) {
        f.rejectNextPermission = false;
        return Promise.reject(new DOMException("Dismissed", "NotFoundError"));
      }
      const handle =
        kind === "hid" ? hid : kind === "usb" ? usb : requestIds.productId === 0x4ee0 ? recoveryPort : setupPort;
      f.grants[kind].push(handle);
      return Promise.resolve(kind === "hid" ? [handle] : handle);
    },
    loadRecovery: async () => {
      f.calls.push("load official recovery");
      f.mode = "recovery";
      return { officialLoader: true };
    },
    resetThermostatForNewRun: async () => {
      f.calls.push("request normal restart");
      return { resetRequested: true, resetCompleted: false, nandWritten: false };
    },
    connectRecovery: async () => ({
      session: {
        inspect: async () => {
          f.calls.push("inspect native slot");
          return { slot: "root0", firmware: "fixture" };
        },
        serialEvidence: (expected) => ({ expectedSerial: expected, matched: null }),
        stageAndBoot: async () => {
          f.calls.push("boot prepared RAM image");
          f.mode = "setup";
          return { stockFitVerified: true };
        },
      },
      close: async () => {},
    }),
    connectSetup: async () => ({ shell, close: async () => {} }),
  };
  f.wizard = new WizardController(f.deps);
  return f;
}

test("files preload automatically, but no transfer or install occurs before initial consent", async () => {
  const f = fixture();
  await f.wizard.initialize();
  assert.deepEqual(f.calls, ["verify official", "verify recovery", "verify initramfs", "verify bundle"]);
  assert.equal(f.wizard.view().primaryText, "Install Thaw");
  assert.equal(f.wizard.view().primaryDisabled, false);
  assert.equal(f.receipts.length, 0);
  f.mode = "download";
  await f.wizard.tick();
  assert.equal(f.calls.includes("load official recovery"), false);
});

test("one Install Thaw action automatically advances every granted stage and finishes after fresh app return", async () => {
  const f = fixture();
  await f.wizard.initialize();
  await f.wizard.primary();
  assert.equal(f.wizard.view().showHoldGuide, true);
  f.mode = "download";
  for (let i = 0; i < 5; i++) await f.wizard.tick();
  assert.deepEqual(f.calls.slice(4), [
    "load official recovery",
    "inspect native slot",
    "boot prepared RAM image",
    "preserve settings in RAM",
    "apply once",
    "read back flash",
    "start thermostat",
  ]);
  assert.equal(f.wizard.complete, true);
  assert.equal(f.permissionRequests.length, 0);
  assert.equal(f.wizard.view().primaryText, "Installed");
  assert.equal(f.receipts.at(-1).applicationReturn.current.serial, SERIAL);
  assert.doesNotMatch(JSON.stringify(f.receipts), /\$6\$fixture/);
  await f.wizard.tick();
  await f.wizard.primary();
  assert.equal(f.calls.filter((call) => call === "apply once").length, 1);
});

test("the initial Install click can request the missing connection directly without a mode choice", async () => {
  const f = fixture({ mode: "download", grants: false });
  await f.wizard.initialize();
  assert.equal(f.wizard.view().primaryText, "Install Thaw");
  const starting = f.wizard.primary();
  assert.equal(f.permissionRequests.length, 1, "Permission request remains in the original click stack");
  await starting;
  assert.equal(f.calls.includes("load official recovery"), true);
  await f.wizard.tick();
  assert.equal(f.wizard.view().primaryText, "Allow connection");
  assert.equal(f.wizard.pendingPermission.kind, "usb");
  await f.wizard.primary();
  assert.equal(f.wizard.pendingPermission.kind, "serial");
  await f.wizard.primary();
  await f.wizard.tick();
  assert.equal(f.wizard.pendingPermission.kind, "serial");
  await f.wizard.primary();
  await f.wizard.tick();
  assert.equal(f.wizard.complete, true);
  assert.deepEqual(
    f.permissionRequests.map((item) => item.kind),
    ["hid", "usb", "serial", "serial"],
  );
});

test("dismissed permission is retryable while no transfer is automatically repeated", async () => {
  const f = fixture({ mode: "download", grants: false });
  await f.wizard.initialize();
  f.rejectNextPermission = true;
  await f.wizard.primary();
  assert.equal(f.wizard.stopped, false);
  assert.equal(f.wizard.view().primaryText, "Allow connection");
  assert.equal(f.calls.includes("load official recovery"), false);
  await f.wizard.tick();
  await f.wizard.tick();
  assert.equal(f.permissionRequests.length, 1);
  await f.wizard.primary();
  assert.equal(f.calls.filter((call) => call === "load official recovery").length, 1);
});

test("an uncertain apply failure stops permanently and never repeats after polling or clicks", async () => {
  const f = fixture({ applyFailure: true });
  await f.wizard.initialize();
  await f.wizard.primary();
  f.mode = "download";
  for (let i = 0; i < 6; i++) await f.wizard.tick();
  assert.equal(f.wizard.stopped, true);
  assert.equal(f.wizard.view().primaryDisabled, true);
  assert.equal(f.calls.filter((call) => call === "apply once").length, 1);
  assert.equal(f.calls.includes("start thermostat"), false);
  await f.wizard.primary();
  await f.wizard.tick();
  assert.equal(f.calls.filter((call) => call === "apply once").length, 1);
});

test("wrong or absent physical continuity blocks every automatic transfer", async () => {
  const f = fixture();
  await f.wizard.initialize();
  await f.wizard.primary();
  f.mode = "download";
  f.guardOverride = { samePhysicalPort: false };
  await f.wizard.tick();
  assert.equal(f.calls.includes("load official recovery"), false);
  assert.equal(detectedMode(evidence("download", { onlyOneThermostat: false }), SERIAL), "waiting");
  assert.equal(
    detectedMode(evidence("application", { current: { vendor: "2464", product: "0031", serial: "OTHER" } }), SERIAL),
    "waiting",
  );
  assert.equal(detectedMode(evidence("download"), SERIAL), "download");
});

test("page reload does not replay a previously started transfer or flash operation", async () => {
  for (const flag of ["deviceWritesStarted", "recoveryTransferStarted", "ramBootStarted"]) {
    const previous = {
      expectedSerial: SERIAL,
      attemptId: "fixture-attempt-1",
      [flag]: true,
      installationStatus: "uncertain",
    };
    const f = fixture({ previous });
    await f.wizard.initialize();
    assert.equal(f.wizard.stopped, true);
    assert.equal(f.calls.length, 0);
    assert.equal(f.receipts.length, 0, "Prior receipt remains untouched");
    await f.wizard.primary();
    await f.wizard.tick();
    assert.equal(f.calls.length, 0);
  }
});

test("a loader memory-check failure explains a fresh restart and records its evidence without retrying", async () => {
  const f = fixture();
  await f.wizard.initialize();
  await f.wizard.primary();
  let attempts = 0;
  f.deps.loadRecovery = async () => {
    attempts++;
    throw Object.assign(new Error("SDP readback mismatch at 0x877ff400."), {
      code: "THAW_DCD_RESTART_REQUIRED",
      stage: "loader-readback",
      nandWritten: false,
    });
  };
  f.mode = "download";
  await f.wizard.tick();
  assert.equal(f.wizard.view().instruction, "The thermostat needs a fresh restart");
  assert.match(f.wizard.view().statusDetail, /temporary startup loader failed its memory check/);
  assert.match(f.wizard.view().statusDetail, /Select Start over to request the thermostat’s normal restart/);
  assert.match(f.wizard.view().statusDetail, /Thaw firmware has not been written/);
  assert.equal(f.receipts.at(-1).error.code, "THAW_DCD_RESTART_REQUIRED");
  assert.equal(f.receipts.at(-1).error.stage, "loader-readback");
  assert.equal(f.receipts.at(-1).error.nandWritten, false);
  await f.wizard.tick();
  await f.wizard.primary();
  assert.equal(attempts, 1);
  assert.equal(f.wizard.view().primaryDisabled, true);
});

test("saved failures remain visible on reload without loading files, saving over the receipt or repeating operations", async () => {
  const cases = [
    {
      error: {
        reason:
          "SDP readback mismatch at 0x877ff400. Power-cycle the thermostat; the ROM applies only one DCD per power-on.",
      },
      heading: "The thermostat needs a fresh restart",
      detail: /Thaw firmware has not been written/,
    },
    {
      error: { reason: "Recovery serial connection was lost." },
      heading: "Installation stopped",
      detail: /Recovery serial connection was lost\./,
    },
  ];
  for (const item of cases) {
    const previous = {
      expectedSerial: SERIAL,
      attemptId: "fixture-attempt-1",
      recoveryTransferStarted: true,
      deviceWritesStarted: false,
      error: item.error,
    };
    const f = fixture({ previous });
    await f.wizard.initialize();
    assert.equal(f.wizard.view().instruction, item.heading);
    assert.match(f.wizard.view().statusDetail, item.detail);
    assert.equal(f.wizard.stopped, true);
    assert.deepEqual(f.wizard.receipt, previous);
    await f.wizard.tick();
    await f.wizard.primary();
    assert.equal(f.calls.length, 0);
    assert.equal(f.receipts.length, 0);
  }
});

test("polling refreshes elapsed time during a pending operation without starting another connection or transfer", async () => {
  const f = fixture();
  const views = [];
  f.deps.render = (view) => views.push(view);
  await f.wizard.initialize();
  await f.wizard.primary();
  let signalStarted,
    finishTransfer,
    guardReads = 0,
    attempts = 0;
  const started = new Promise((resolve) => {
    signalStarted = resolve;
  });
  const transfer = new Promise((resolve) => {
    finishTransfer = resolve;
  });
  f.deps.getGuard = async () => {
    guardReads++;
    return evidence(f.mode);
  };
  f.deps.loadRecovery = async () => {
    attempts++;
    signalStarted();
    await transfer;
    return { officialLoader: true };
  };
  f.mode = "download";
  const running = f.wizard.tick();
  await started;
  const readsBeforeRefresh = guardReads;
  f.wizard.operationStartedAt -= 2500;
  await f.wizard.tick();
  assert.equal(views.at(-1).busy, true);
  assert.ok(views.at(-1).elapsedSeconds >= 2);
  assert.equal(guardReads, readsBeforeRefresh);
  assert.equal(attempts, 1);
  finishTransfer();
  await running;
});

test("Start over resets a stopped preflash attempt completely and waits at the new welcome screen", async () => {
  const previous = {
    expectedSerial: SERIAL,
    attemptId: "fixture-attempt-1",
    recoveryTransferStarted: true,
    deviceWritesStarted: false,
    error: { reason: "Previous loader connection ended." },
  };
  const f = fixture({ mode: "recovery", previous });
  await f.wizard.initialize();
  f.wizard.handles.set("old handle", {});
  f.wizard.logs.push("old log");
  f.wizard.steps.loadStarted = true;
  f.wizard.steps.loadComplete = true;
  f.wizard.authorized = true;
  f.wizard.pendingPermission = { mode: "recovery" };
  assert.equal(f.wizard.view().canStartOver, true);
  await f.wizard.startOver();
  assert.deepEqual(f.calls, [
    "new attempt after fixture-attempt-1",
    "verify official",
    "verify recovery",
    "verify initramfs",
    "verify bundle",
  ]);
  assert.equal(f.wizard.receipt.attemptId, "fixture-attempt-2");
  assert.equal(f.wizard.receipt.deviceWritesStarted, false);
  assert.equal(f.wizard.receipt.error, undefined);
  assert.deepEqual(f.wizard.receipt.stages, []);
  assert.equal(f.wizard.handles.size, 0);
  assert.equal(
    f.wizard.logs.some((line) => line.includes("old log")),
    false,
  );
  assert.equal(Object.values(f.wizard.steps).some(Boolean), false);
  assert.equal(f.wizard.authorized, false);
  assert.equal(f.wizard.pendingPermission, null);
  assert.equal(f.wizard.stopped, false);
  assert.equal(f.wizard.view().instruction, "Welcome to Thaw");
  assert.equal(f.wizard.view().primaryDisabled, true);
  await f.wizard.primary();
  await f.wizard.tick();
  assert.equal(f.permissionRequests.length, 0);
  assert.equal(f.receipts.length, 0);
});

test("a reloaded fresh run requires the same serial in application mode before Install can authorize it", async () => {
  for (const mode of ["download", "recovery"]) {
    const f = fixture({ mode, requiresApplicationStart: true });
    await f.wizard.initialize();
    assert.equal(f.wizard.view().primaryDisabled, true);
    await f.wizard.primary();
    assert.equal(f.wizard.authorized, false);
    assert.equal(f.permissionRequests.length, 0);
    f.mode = "application";
    f.guardOverride = { current: { vendor: "2464", product: "0031", serial: "OTHER" } };
    await f.wizard.tick();
    await f.wizard.primary();
    assert.equal(f.wizard.authorized, false);
    f.guardOverride = {};
    await f.wizard.tick();
    assert.equal(f.wizard.view().primaryDisabled, false);
    assert.equal(f.wizard.view().primaryText, "Install Thaw");
    assert.equal(f.calls.includes("load official recovery"), false);
    await f.wizard.primary();
    assert.equal(f.wizard.authorized, true);
    assert.equal(f.wizard.view().showHoldGuide, true);
    assert.equal(f.calls.includes("load official recovery"), false);
  }
});

test("a flash failure or unknown write status never offers or invokes Start over", async () => {
  for (const deviceWritesStarted of [true, undefined]) {
    const previous = {
      expectedSerial: SERIAL,
      attemptId: "fixture-attempt-1",
      recoveryTransferStarted: true,
      deviceWritesStarted,
      error: { reason: "Installation result is uncertain." },
    };
    const f = fixture({ previous });
    await f.wizard.initialize();
    assert.equal(f.wizard.view().canStartOver, false);
    await f.wizard.startOver();
    assert.equal(f.wizard.stopped, true);
    assert.equal(f.calls.length, 0);
    assert.equal(f.receipts.length, 0);
    assert.deepEqual(f.wizard.receipt, previous);
  }
});

test("a failed fresh-attempt request preserves the stopped receipt and never resumes its transfer", async () => {
  const previous = {
    expectedSerial: SERIAL,
    attemptId: "fixture-attempt-1",
    recoveryTransferStarted: true,
    deviceWritesStarted: false,
    error: { reason: "Previous loader connection ended." },
  };
  const f = fixture({ mode: "download", previous });
  await f.wizard.initialize();
  f.deps.newAttempt = async () => {
    throw new Error("Saved attempt could not be archived.");
  };
  await f.wizard.startOver();
  await f.wizard.tick();
  await f.wizard.primary();
  assert.equal(f.wizard.stopped, true);
  assert.equal(f.wizard.view().canStartOver, true);
  assert.match(f.wizard.view().statusDetail, /Saved attempt could not be archived/);
  assert.deepEqual(f.wizard.receipt, previous);
  assert.equal(f.calls.length, 0);
  assert.equal(f.receipts.length, 0);
});

test("Start over requests a normal reset once and requires observed reconnection plus the same application serial before a new Install", async () => {
  const previous = {
    expectedSerial: SERIAL,
    attemptId: "fixture-attempt-1",
    recoveryTransferStarted: true,
    deviceWritesStarted: false,
    error: { reason: "Previous setup ended." },
  };
  const f = fixture({ mode: "download", previous });
  await f.wizard.initialize();
  await f.wizard.startOver();
  assert.equal(f.calls.filter((call) => call === "request normal restart").length, 1);
  assert.equal(f.wizard.authorized, false);
  assert.equal(f.wizard.view().instruction, "Restarting your thermostat");
  await f.wizard.tick();
  await f.wizard.primary();
  assert.equal(f.calls.filter((call) => call === "request normal restart").length, 1);
  f.guardOverride = { current: null, ready: false, samePhysicalPort: false };
  await f.wizard.tick();
  f.mode = "application";
  f.guardOverride = {};
  await f.wizard.tick();
  assert.equal(f.wizard.receipt.newRunReset.requestSucceeded, true);
  assert.equal(f.wizard.receipt.newRunReset.observedDisconnect, true);
  assert.equal(f.wizard.receipt.newRunReset.applicationReturnVerified, true);
  assert.equal(f.wizard.view().instruction, "Ready to set up your Nest");
  assert.equal(f.wizard.view().primaryText, "Install Thaw");
  assert.equal(f.wizard.authorized, false);
  assert.equal(f.calls.includes("load official recovery"), false);
  assert.equal(f.calls.includes("apply once"), false);
  let loadOptions;
  f.deps.loadRecovery = async (_device, _official, _recovery, options) => {
    loadOptions = options;
    return {};
  };
  await f.wizard.primary();
  f.mode = "download";
  await f.wizard.tick();
  assert.equal(loadOptions.requireFreshDcd, true);
});

test("a new-run reset requests only its missing HID permission and accepts a changed USB generation as reconnection evidence", async () => {
  const previous = {
    expectedSerial: SERIAL,
    attemptId: "fixture-attempt-1",
    recoveryTransferStarted: true,
    deviceWritesStarted: false,
    error: { reason: "Previous setup ended." },
  };
  const f = fixture({ mode: "download", previous, grants: false });
  await f.wizard.initialize();
  await f.wizard.startOver();
  assert.equal(f.wizard.view().primaryText, "Allow connection");
  assert.equal(f.wizard.view().primaryDisabled, false);
  assert.equal(f.calls.includes("request normal restart"), false);
  await f.wizard.primary();
  assert.deepEqual(
    f.permissionRequests.map((request) => request.kind),
    ["hid"],
  );
  assert.equal(f.wizard.authorized, false);
  f.mode = "application";
  await f.wizard.tick();
  assert.equal(f.wizard.receipt.newRunReset.observedConnectionChange, true);
  assert.equal(f.wizard.receipt.newRunReset.observedDisconnect, false);
  assert.equal(f.wizard.receipt.newRunReset.applicationReturnVerified, true);
  assert.equal(f.calls.includes("load official recovery"), false);
});

test("a failed normal reset is saved and never automatically repeated, including after reload", async () => {
  const previous = {
    expectedSerial: SERIAL,
    attemptId: "fixture-attempt-1",
    recoveryTransferStarted: true,
    deviceWritesStarted: false,
    error: { reason: "Previous setup ended." },
  };
  const f = fixture({ mode: "download", previous });
  let resets = 0;
  f.deps.resetThermostatForNewRun = async () => {
    resets++;
    throw new Error("The normal reset request was refused.");
  };
  await f.wizard.initialize();
  await f.wizard.startOver();
  assert.equal(f.wizard.stopped, true);
  assert.match(f.wizard.view().statusDetail, /normal reset request was refused/);
  assert.equal(f.receipts.at(-1).error.reason, "The normal reset request was refused.");
  assert.equal(f.receipts.at(-1).deviceWritesStarted, false);
  await f.wizard.tick();
  await f.wizard.primary();
  f.previous = f.receipts.at(-1);
  const reloaded = new WizardController(f.deps);
  await reloaded.initialize();
  await reloaded.tick();
  await reloaded.primary();
  assert.equal(reloaded.stopped, true);
  assert.equal(reloaded.view().canStartOver, true);
  assert.equal(resets, 1);
  assert.equal(f.calls.includes("load official recovery"), false);
  const fresh = fixture({
    previous: { ...f.previous, attemptId: "stale-other-attempt" },
    requiresApplicationStart: true,
  });
  await fresh.wizard.initialize();
  assert.equal(fresh.wizard.stopped, false, "A receipt from a different run does not replace the fresh run");
  assert.equal(fresh.wizard.authorized, false);
});

test("missing USB generation evidence blocks a new-run reset before any request and saves its visible reason", async () => {
  const previous = {
    expectedSerial: SERIAL,
    attemptId: "fixture-attempt-1",
    recoveryTransferStarted: true,
    deviceWritesStarted: false,
    error: { reason: "Previous setup ended." },
  };
  const f = fixture({ mode: "download", previous });
  f.guardOverride = { current: { vendor: "15a2", product: "0071" } };
  await f.wizard.initialize();
  await f.wizard.startOver();
  assert.equal(f.wizard.stopped, true);
  assert.match(f.wizard.view().statusDetail, /USB connection identity is missing/);
  assert.equal(f.calls.includes("request normal restart"), false);
  assert.equal(f.calls.includes("load official recovery"), false);
  assert.match(f.receipts.at(-1).error.reason, /USB connection identity is missing/);
});

function portableFixture({ wrongRamSession = false } = {}) {
  const f = fixture({ mode: "download" });
  f.manifest.expectedSerial = null;
  f.manifest.requiresApplicationStart = false;
  f.deps.portable = true;
  f.deps.getGuard = async () => ({
    ...evidence(f.mode),
    identityKind: "browser-protocol",
    unambiguous: true,
    expectedSerial: f.wizard.receipt.expectedSerial,
    initialAppSerialVerified: false,
  });
  f.deps.bindSerial = async (serial) => {
    f.calls.push("bind confirmed serial");
    assert.equal(serial, SERIAL);
    f.manifest.expectedSerial = serial;
    return f.manifest;
  };
  f.deps.connectRecovery = async () => ({
    session: {
      inspect: async () => ({ slot: "root0", firmware: "fixture" }),
      serialEvidence: (expected) => ({ serial: SERIAL, expectedSerial: expected, matched: expected ? true : null }),
      stageAndBoot: async (_image, binding) => {
        assert.equal(binding.expectedSerial, SERIAL);
        assert.equal(binding.installSession, f.wizard.installSession);
        f.calls.push("boot bound RAM image");
        f.mode = "setup";
        return { stockFitVerified: true };
      },
    },
    close: async () => {},
  });
  const originalRun = f.shell.run.bind(f.shell);
  f.shell.run = async (script, timeout, options) => {
    if (script === "cat /proc/cmdline")
      return `unfr0zen.expected_serial=${SERIAL} unfr0zen.install_session=${wrongRamSession ? "0".repeat(32) : f.wizard.installSession}`;
    if (script === "cat /proc/sys/kernel/random/boot_id") return "00112233-4455-6677-8899-aabbccddeeff";
    if (script.startsWith("if [ -f /mnt/etc/unfr0zen/options.json")) {
      assert.equal(options.sensitive, true);
      return "null";
    }
    if (script === "cat /options.json" || script.startsWith("awk -F:") || script.startsWith("printf '%s'"))
      assert.equal(options.sensitive, true);
    return originalRun(script, timeout, options);
  };
  f.deps.getConfiguration = async () => ({
    options: {
      ssh: false,
      usb_shell: false,
      version: f.manifest.version,
      mqtt: { url: "tcp://broker.example:1883", password: "PRIVATE-MQTT-PASSWORD" },
    },
  });
  f.deps.installed = async (report) => {
    assert.equal(report.bootId, "00112233-4455-6677-8899-aabbccddeeff");
    assert.equal(report.daemonSha256, f.manifest.daemonSha256 || DAEMON);
    assert.equal(f.calls.includes("start thermostat"), false, "Fresh-report listener is armed before handover");
    f.calls.push("arm fresh enrollment");
  };
  f.enrollmentStatus = { status: "waiting" };
  f.deps.enrollment = async () => f.enrollmentStatus;
  return f;
}

test("portable install automatically binds the recovery serial and waits for fresh Plumage enrollment", async () => {
  const f = portableFixture();
  await f.wizard.initialize();
  await f.wizard.primary();
  await f.wizard.tick();
  assert.equal(f.wizard.receipt.expectedSerial, SERIAL);
  assert.equal(f.calls.includes("bind confirmed serial"), true);
  assert.equal(f.calls.includes("boot bound RAM image"), true);
  assert.equal(f.wizard.view().primaryDisabled, true, "No intermediate identity question is shown");
  await f.wizard.tick();
  await f.wizard.tick();
  assert.equal(f.calls.filter((call) => call === "apply once").length, 1);
  assert.equal(f.wizard.complete, false, "USB application return alone is not enrollment");
  assert.equal(f.calls.includes("arm fresh enrollment"), true);
  assert.equal(f.permissionRequests.length, 0, "Existing browser grants require no extra access prompt");
  assert.equal(f.wizard.view().progress, "wifi");
  assert.equal(f.wizard.view().showWifiGuide, true);
  assert.equal(f.wizard.view().waitingForDevice, true);
  assert.equal(f.wizard.view().primaryDisabled, true, "No manual Wi-Fi confirmation is required");
  assert.match(f.wizard.view().statusDetail, /If your Nest needs Wi-Fi/);
  assert.doesNotMatch(f.wizard.view().statusDetail, /offline|disconnected|failed/i);
  f.enrollmentStatus = { status: "waiting", verification: { freshBoot: true, freshVersion: false, freshState: false } };
  await f.wizard.tick();
  assert.equal(f.wizard.view().showWifiGuide, false);
  assert.equal(f.wizard.view().reportedToHomeAssistant, true);
  assert.equal(f.wizard.view().instruction, "Finishing your Plumage connection");
  assert.equal(f.wizard.complete, false, "Partial reports cannot complete enrollment");
  f.enrollmentStatus = { status: "complete", entryId: "confirmed-entry", panelUrl: "/plumage?entry=confirmed-entry" };
  await f.wizard.tick();
  assert.equal(f.wizard.complete, true);
  assert.equal(f.wizard.receipt.enrollment.entryId, "confirmed-entry");
  assert.doesNotMatch(JSON.stringify([f.receipts, f.wizard.logs]), /PRIVATE-MQTT-PASSWORD|\$6\$fixture/);
});

test("automatic identity selection stops if Plumage binds a different Nest", async () => {
  const f = portableFixture();
  f.deps.bindSerial = async () => ({ ...f.manifest, expectedSerial: "DIFFERENT-SERIAL" });
  await f.wizard.initialize();
  await f.wizard.primary();
  await f.wizard.tick();
  assert.equal(f.wizard.stopped, true);
  assert.match(f.wizard.view().statusDetail, /did not bind the connected Nest/);
  assert.equal(f.calls.includes("boot bound RAM image"), false);
  assert.equal(f.calls.includes("apply once"), false);
});

test("automatic identity selection rechecks the same recovery serial before boot", async () => {
  const f = portableFixture();
  const connectRecovery = f.deps.connectRecovery;
  f.deps.connectRecovery = async () => {
    const recovery = await connectRecovery();
    recovery.session.serialEvidence = (expected) => ({
      serial: expected ? "DIFFERENT-SERIAL" : SERIAL,
      expectedSerial: expected,
      matched: expected ? false : null,
    });
    return recovery;
  };
  await f.wizard.initialize();
  await f.wizard.primary();
  await f.wizard.tick();
  assert.equal(f.wizard.stopped, true);
  assert.match(f.wizard.view().statusDetail, /no longer matches the connected Nest/);
  assert.equal(f.calls.includes("boot bound RAM image"), false);
  assert.equal(f.calls.includes("apply once"), false);
});

test("an already connected Nest skips Wi-Fi guidance and completes without another user action", async () => {
  const f = portableFixture();
  f.enrollmentStatus = {
    status: "complete",
    entryId: "connected-entry",
    verification: { freshBoot: true, freshVersion: true, freshState: true },
  };
  const views = [];
  f.deps.render = (view) => views.push(view);
  await f.wizard.initialize();
  await f.wizard.primary();
  await f.wizard.tick();
  await f.wizard.primary();
  await f.wizard.tick();
  await f.wizard.tick();
  assert.equal(f.wizard.complete, true);
  assert.equal(f.wizard.view().progress, "finish");
  assert.equal(f.wizard.receipt.enrollment.entryId, "connected-entry");
  assert.equal(
    views.some((view) => view.showWifiGuide),
    false,
  );
  assert.equal(f.calls.filter((call) => call === "apply once").length, 1);
});

test("an enrollment error shows its real reason without Wi-Fi guidance or reinstalling", async () => {
  const f = portableFixture();
  await f.wizard.initialize();
  await f.wizard.primary();
  await f.wizard.tick();
  await f.wizard.primary();
  await f.wizard.tick();
  f.enrollmentStatus = { status: "error", error: "The Nest reported an unexpected installed version." };
  await f.wizard.tick();
  assert.equal(f.wizard.stopped, true);
  assert.match(f.wizard.view().statusDetail, /unexpected installed version/);
  assert.equal(f.wizard.view().showWifiGuide, false);
  assert.equal(f.wizard.view().canStartOver, false);
  await f.wizard.tick();
  await f.wizard.primary();
  assert.equal(f.calls.filter((call) => call === "apply once").length, 1);
});

test("a different RAM setup session cannot read private configuration or apply", async () => {
  const f = portableFixture({ wrongRamSession: true });
  f.deps.getConfiguration = async () => {
    assert.fail("Private settings must not be fetched for the wrong RAM session");
  };
  await f.wizard.initialize();
  await f.wizard.primary();
  await f.wizard.tick();
  await f.wizard.primary();
  await f.wizard.tick();
  assert.equal(f.wizard.stopped, true);
  assert.equal(f.calls.includes("apply once"), false);
  assert.equal(f.wizard.receipt.deviceWritesStarted, false);
});

test("portable Start over waits at welcome without an app descriptor and requires fresh ROM setup on the new Install", async () => {
  const f = portableFixture();
  f.manifest.expectedSerial = SERIAL;
  f.previous = {
    expectedSerial: SERIAL,
    attemptId: f.manifest.attemptId,
    deviceWritesStarted: false,
    recoveryTransferStarted: true,
    error: { reason: "The previous RAM transfer stopped." },
  };
  f.deps.newAttempt = async () => {
    f.previous = null;
    f.manifest = { ...f.manifest, attemptId: "fresh-portable-run", requiresApplicationStart: false };
    return f.manifest;
  };
  const load = f.deps.loadRecovery;
  let freshRomRequired;
  f.deps.loadRecovery = async (...args) => {
    freshRomRequired = args[3].requireFreshDcd;
    return load(...args);
  };
  await f.wizard.initialize();
  await f.wizard.startOver();
  assert.equal(f.wizard.stopped, false);
  assert.equal(f.wizard.authorized, false);
  assert.equal(f.wizard.newRunReset, null);
  assert.equal(f.wizard.view().instruction, "Prepare your Nest");
  assert.equal(f.wizard.view().showPreparation, true);
  assert.equal(f.wizard.view().primaryDisabled, false);
  assert.equal(f.calls.includes("request normal restart"), false);
  assert.equal(f.calls.includes("load official recovery"), false);
  await f.wizard.primary();
  assert.equal(freshRomRequired, true);
  assert.equal(f.wizard.receipt.expectedSerial, SERIAL);
  assert.equal(f.wizard.receipt.deviceWritesStarted, false);
});

test("hosted welcome shows the USB-connected hold before its first chooser", async () => {
  const f = portableFixture();
  f.mode = "application";
  f.grants.hid = [];
  await f.wizard.initialize();
  const before = f.wizard.view();
  assert.equal(before.instruction, "Prepare your Nest");
  assert.equal(before.primaryText, "Start setup");
  assert.equal(before.modeStatus, "Ready to start");
  assert.equal(before.progress, "prepare");
  assert.equal(before.showPreparation, true);
  assert.equal(before.showHoldGuide, false);
  assert.equal(before.retryPreparation, false);
  assert.match(before.statusDetail, /Connect USB, hold and release/);
  assert.doesNotMatch(before.statusDetail, /unplug|restart|press once/i);
  assert.equal(before.receipt.deviceWritesStarted, false);
  assert.equal(f.permissionRequests.length, 0);
  await f.wizard.primary();
  assert.equal(f.wizard.view().progress, "connect");
  assert.equal(f.wizard.view().showPreparation, false);
  assert.equal(f.wizard.view().showHoldGuide, true);
  assert.match(f.wizard.view().statusDetail, /Do not press it again/);
  assert.match(f.wizard.view().statusDetail, /dark screen is expected/);
  f.rejectNextPermission = true;
  await f.wizard.primary();
  assert.match(f.wizard.view().statusDetail, /Do not press it again/);
  assert.match(f.wizard.view().statusDetail, /dark screen is expected/);
  assert.equal(f.calls.includes("load official recovery"), false);
});

function latestFixture() {
  const f = portableFixture();
  const target = { ...RELEASE, version: "v1.13.1", size: 1, sha256: "1".repeat(64), daemonSha256: "2".repeat(64) };
  f.manifest.version = target.version;
  f.manifest.daemonSha256 = target.daemonSha256;
  f.manifest.firmwareRelease = target;
  f.manifest.initramfsEmbeddedBundleSha256 = RELEASE.sha256;
  for (const item of Object.values(f.manifest.files)) item.sha256 = target.sha256;
  f.deps.sha256 = async () => target.sha256;
  f.deps.verifyRelease = async (_bytes, selected) => {
    assert.deepEqual(selected, target);
    return {
      version: target.version,
      device: target.device,
      files: { "assets/nestlocal": { sha256: target.daemonSha256 } },
    };
  };
  f.deps.prepareFirmwareInitramfs = async (template, bundle, options) => {
    assert.deepEqual(template, new Uint8Array([1]));
    assert.deepEqual(bundle, new Uint8Array([1]));
    assert.equal(options.embeddedBundleSha256, RELEASE.sha256);
    f.calls.push("prepare latest firmware startup image");
    return new Uint8Array([2]);
  };
  return f;
}

test("hosted setup verifies and installs its pinned latest target instead of the web template release", async () => {
  const f = latestFixture();
  const run = f.shell.run.bind(f.shell);
  f.shell.run = async (...args) => {
    const output = await run(...args);
    return args[0].startsWith("mount -t ubifs -o ro") ? output.replace(/\n/g, "\r\n") : output;
  };
  await f.wizard.initialize();
  assert.equal(f.wizard.stopped, false);
  assert.equal(f.wizard.view().version, "v1.13.1");
  assert.match(f.wizard.view().statusDetail, /Thaw v1\.13\.1/);
  assert.equal(f.calls.filter((call) => call === "prepare latest firmware startup image").length, 1);
  assert.deepEqual(f.wizard.files.initramfs, new Uint8Array([2]));
  assert.equal(f.wizard.receipt.preparedInitramfs.bundleSha256, f.manifest.firmwareRelease.sha256);
  await f.wizard.primary();
  await f.wizard.tick();
  await f.wizard.primary();
  for (let index = 0; index < 4; index++) await f.wizard.tick();
  assert.equal(f.wizard.stopped, false);
  assert.equal(f.calls.filter((call) => call === "apply once").length, 1);
  assert.equal(f.wizard.receipt.flashReadback.version, "v1.13.1");
  assert.equal(f.wizard.receipt.flashReadback.daemonSha256, f.manifest.daemonSha256);
  assert.equal(f.wizard.receipt.signedRelease.archiveSha256, f.manifest.firmwareRelease.sha256);
});

test("a changed target after preparation or a mismatched signed daemon cannot reach apply", async () => {
  const changed = latestFixture();
  await changed.wizard.initialize();
  assert.throws(
    () =>
      changed.wizard.acceptManifest({
        ...changed.manifest,
        version: "v1.13.2",
        firmwareRelease: { ...changed.manifest.firmwareRelease, version: "v1.13.2" },
      }),
    /release changed/,
  );
  const wrong = latestFixture();
  wrong.deps.verifyRelease = async () => ({
    version: wrong.manifest.version,
    device: RELEASE.device,
    files: { "assets/nestlocal": { sha256: "3".repeat(64) } },
  });
  await wrong.wizard.initialize();
  assert.equal(wrong.wizard.stopped, true);
  assert.equal(wrong.calls.includes("apply once"), false);
  assert.equal(wrong.calls.includes("prepare latest firmware startup image"), false);
});

test("a prior verified older release is not reused as completion of the current target", async () => {
  const f = latestFixture();
  f.previous = {
    expectedSerial: null,
    attemptId: f.manifest.attemptId,
    deviceWritesStarted: true,
    flashReadback: { version: RELEASE.version, daemonSha256: DAEMON },
  };
  f.deps.enrollment = async () => assert.fail("An older release receipt cannot complete current enrollment");
  await f.wizard.initialize();
  assert.equal(f.wizard.complete, false);
  assert.equal(f.wizard.stopped, true);
  assert.equal(f.calls.includes("apply once"), false);
});

test("legacy reset capabilities cannot request storage access or alter the install-only flow", async () => {
  const f = portableFixture();
  f.manifest.capabilities = { factoryReset: true, factoryResetMethod: "google-usb-file" };
  f.manifest.files.factoryReset = { size: 1, sha256: "obsolete" };
  f.deps.resetDirectorySupported = false;
  f.deps.requestResetDirectory = () => assert.fail("Installation must not request directory access");
  const getAsset = f.deps.getAsset;
  f.deps.getAsset = (name) => {
    assert.notEqual(name, "factoryReset", "Removed reset assets must not be downloaded");
    return getAsset(name);
  };
  const getConfiguration = f.deps.getConfiguration;
  f.deps.getConfiguration = (selection) => {
    assert.deepEqual(selection, {});
    return getConfiguration(selection);
  };
  await f.wizard.initialize();
  assert.equal(f.wizard.view().showPreparation, true);
  assert.equal(f.wizard.view().primaryText, "Start setup");
  assert.equal(f.wizard.view().primaryDisabled, false);
  assert.equal(Object.hasOwn(f.wizard.view(), "showFactoryReset"), false);
  await f.wizard.primary();
  await f.wizard.tick();
  await f.wizard.primary();
  await f.wizard.tick();
  await f.wizard.tick();
  assert.equal(f.wizard.stopped, false);
  assert.equal(f.calls.filter((call) => call === "apply once").length, 1);
  assert.equal(Object.hasOwn(f.wizard.receipt, "factoryReset"), false);
  assert.equal(f.wizard.complete, false, "Installation still waits for fresh Plumage enrollment");
});

test("hosted Start setup opens its armed browser chooser synchronously without an intermediate button", async () => {
  const f = portableFixture();
  f.grants.hid = [];
  await f.wizard.initialize();
  assert.equal(f.wizard.pendingPermission?.kind, "hid");
  assert.equal(f.wizard.view().primaryText, "Start setup");
  assert.equal(f.permissionRequests.length, 0);
  const starting = f.wizard.primary();
  assert.equal(f.permissionRequests.length, 1, "The first click requests permission before any await");
  await starting;
  assert.equal(f.calls.includes("load official recovery"), true);
  assert.equal(f.wizard.view().primaryText, "Installing…");
});

test("an activated connection auto-prompts once and a browser block falls back to one explicit action", async () => {
  const f = portableFixture();
  f.grants.usb = [];
  f.deps.hasTransientActivation = () => true;
  const request = f.deps.requestPermission;
  let automaticRequests = 0;
  f.deps.requestPermission = (kind, requestIds) => {
    if (kind === "usb" && ++automaticRequests === 1)
      throw new DOMException("A new gesture is required", "SecurityError");
    return request(kind, requestIds);
  };
  await f.wizard.initialize();
  assert.equal(automaticRequests, 0, "Page initialization cannot prompt before consent");
  await f.wizard.primary();
  await f.wizard.tick();
  assert.equal(automaticRequests, 1);
  assert.equal(f.wizard.stopped, false);
  assert.equal(f.wizard.view().primaryText, "Allow connection");
  assert.equal(f.wizard.view().showActivity, true);
  assert.match(f.wizard.view().activityText, /Waiting for browser permission/);
  await f.wizard.tick();
  await f.wizard.tick();
  assert.equal(automaticRequests, 1, "Polling must not repeatedly open a denied chooser");
  await f.wizard.primary();
  assert.equal(automaticRequests, 2);
  assert.equal(f.wizard.receipt.expectedSerial, SERIAL);
  assert.equal(f.calls.includes("boot bound RAM image"), true);
  assert.equal(f.calls.includes("apply once"), false, "Recovery identity is bound before setup can install");
});

test("a newly available browser grant is reused without another permission click", async () => {
  const f = portableFixture();
  const grantedUsb = f.grants.usb[0];
  f.grants.usb = [];
  f.deps.hasTransientActivation = () => false;
  await f.wizard.initialize();
  await f.wizard.primary();
  await f.wizard.tick();
  assert.equal(f.wizard.view().primaryText, "Allow connection");
  f.grants.usb.push(grantedUsb);
  await f.wizard.tick();
  assert.equal(f.wizard.pendingPermission, null);
  assert.equal(f.wizard.receipt.expectedSerial, SERIAL);
  assert.equal(f.calls.includes("boot bound RAM image"), true);
  assert.equal(f.permissionRequests.length, 0);
});

test("remaining browser permissions open automatically when activation is still available", async () => {
  const f = usbWifiFixture();
  f.grants = { hid: [], usb: [], serial: [] };
  f.deps.hasTransientActivation = () => true;
  await f.wizard.initialize();
  await f.wizard.primary();
  await f.wizard.tick();
  assert.equal(f.wizard.receipt.expectedSerial, SERIAL);
  assert.equal(f.calls.includes("boot bound RAM image"), true);
  await f.wizard.tick();
  assert.deepEqual(
    f.permissionRequests.map((item) => item.kind),
    ["hid", "usb", "serial", "serial"],
  );
  assert.equal(f.wizard.pendingPermission, null);
  assert.equal(f.wizard.view().showWifiForm, true);
  assert.equal(f.calls.includes("apply once"), false);
});

test("initial file checks, USB checks and setup connection all expose active waiting", async () => {
  const f = usbWifiFixture();
  let finishManifest;
  f.deps.getManifest = () =>
    new Promise((resolve) => {
      finishManifest = resolve;
    });
  const initializing = f.wizard.initialize();
  assert.equal(f.wizard.view().showActivity, true);
  assert.match(f.wizard.view().activityText, /signed installation files/);
  finishManifest(f.manifest);
  await initializing;
  const getGuard = f.deps.getGuard;
  let finishGuard;
  f.deps.getGuard = () =>
    new Promise((resolve) => {
      finishGuard = resolve;
    });
  const checking = f.wizard.tick();
  assert.equal(f.wizard.view().showActivity, true);
  assert.match(f.wizard.view().activityText, /USB connection/);
  finishGuard(await getGuard());
  await checking;
  f.deps.getGuard = getGuard;
  await f.wizard.primary();
  await f.wizard.tick();
  await f.wizard.primary();
  let finishSetup;
  f.deps.connectSetup = () =>
    new Promise((resolve) => {
      finishSetup = resolve;
    });
  const connecting = f.wizard.tick();
  await new Promise((resolve) => setImmediate(resolve));
  assert.equal(typeof finishSetup, "function");
  assert.equal(f.wizard.view().showActivity, true);
  assert.equal(f.wizard.view().busy, true);
  finishSetup({ shell: f.shell, close: async () => {} });
  await connecting;
  assert.equal(f.wizard.view().showWifiForm, true);
});

test("rendered preparation and permission guidance contains one action and distinguishes retry restarts", async () => {
  const html = await readFile(new URL("./index.html", import.meta.url), "utf8");
  assert.doesNotMatch(html, /<dialog|connection-prompt|connect-device|Connect Nest/);
  const makeElement = () => ({
    hidden: false,
    dataset: {},
    setAttribute() {},
    removeAttribute() {},
    querySelectorAll() {
      return [];
    },
  });
  const elements = new Map([...html.matchAll(/\bid="([^"]+)"/g)].map((match) => [match[1], makeElement()]));
  const page = { getElementById: (id) => elements.get(id) };
  const f = portableFixture();
  f.grants.hid = [];
  await f.wizard.initialize();
  renderWizardView(f.wizard.view(), page);
  assert.match(elements.get("guide-caption").textContent, /Do this now: keep USB connected/);
  assert.match(elements.get("guide-caption").textContent, /Do not press again/);
  assert.doesNotMatch(elements.get("guide-caption").textContent, /unplugged|Press once|do not do this yet/i);
  assert.equal(elements.get("prepare-instructions").hidden, false);
  assert.equal(elements.get("initial-restart").hidden, true);
  assert.equal(elements.get("primary").textContent, "Start setup");
  assert.equal(elements.get("primary").hidden, false);
  f.wizard.portableRetry = true;
  renderWizardView(f.wizard.view(), page);
  assert.equal(elements.get("prepare-instructions").hidden, true);
  assert.equal(elements.get("initial-restart").hidden, false);
  assert.match(elements.get("guide-caption").textContent, /stopped attempt/);
  f.wizard.portableRetry = false;
  f.rejectNextPermission = true;
  await f.wizard.primary();
  renderWizardView(f.wizard.view(), page);
  assert.equal(elements.get("primary").textContent, "Allow connection");
  assert.equal(elements.get("activity").hidden, false);
  assert.match(elements.get("activity-text").textContent, /Waiting for browser permission/);
  assert.match(elements.get("guide-caption").textContent, /Do not press it again/);
  f.wizard.enrollmentPending = true;
  f.wizard.enrollmentVerification = { freshBoot: true };
  f.wizard.pendingPermission = null;
  renderWizardView(f.wizard.view(), page);
  assert.match(elements.get("activity-text").textContent, /Finishing verification automatically/);
  f.wizard.enrollmentPending = false;
  f.wizard.pendingWifiSetup = {};
  f.wizard.acceptWifiInspection({ supported: false, reason: "USB Wi-Fi check is still preparing.", retryable: true });
  renderWizardView(f.wizard.view(), page);
  assert.equal(elements.get("wifi-form").hidden, true);
  assert.equal(elements.get("wifi-unavailable").hidden, false);
  assert.equal(elements.get("wifi-unavailable-reason").textContent, "USB Wi-Fi check is still preparing.");
  f.wizard.acceptWifiInspection({ supported: true });
  renderWizardView(f.wizard.view(), page);
  assert.equal(elements.get("wifi-form").hidden, false);
  assert.equal(elements.get("wifi-unavailable").hidden, true);
});

function usbWifiFixture({ wrongRamSession = false } = {}) {
  const f = portableFixture({ wrongRamSession });
  f.manifest.capabilities = { wifiProvisioning: true, wifiProvisioningMethod: "usb-connman" };
  f.setupCloses = 0;
  f.deps.connectSetup = async () => ({
    shell: f.shell,
    close: async () => {
      f.setupCloses++;
    },
  });
  f.deps.inspectWifi = async () => {
    f.calls.push("inspect Wi-Fi settings");
    return { supported: true, source: "native-factory-mac", savedSsid: "Existing network" };
  };
  f.deps.configureWifi = async (_shell, selection) => {
    assert.equal(selection.ssid, "PRIVATE-WIFI-NAME");
    assert.equal(selection.password, "PRIVATE-WIFI-PASSWORD");
    assert.equal(f.receipts.at(-1).deviceWritesStarted, true, "The persistent-write marker precedes Wi-Fi writes");
    f.calls.push("write Wi-Fi settings");
    return { written: true, readbackVerified: true, settingsChanged: true, method: "connman-saved-service" };
  };
  return f;
}

async function reachWifiForm(f) {
  await f.wizard.initialize();
  await f.wizard.primary();
  await f.wizard.tick();
  await f.wizard.tick();
}

test("Wi-Fi readiness retries are bounded and a later successful check enables the retained form", async () => {
  const f = usbWifiFixture();
  let inspections = 0;
  f.deps.inspectWifi = async () => {
    inspections++;
    return inspections < 4
      ? {
          supported: false,
          code: "native-lock",
          reason: "The Nest’s Wi-Fi configuration is still preparing.",
          retryable: true,
        }
      : { supported: true, source: "native-factory-mac" };
  };
  await reachWifiForm(f);
  assert.equal(f.wizard.view().showWifiForm, false);
  assert.equal(f.wizard.view().showWifiUnavailable, true);
  assert.equal(f.wizard.view().showActivity, true);
  assert.match(f.wizard.view().wifiReason, /still preparing/);
  for (let index = 0; index < 4; index++) {
    f.wizard.wifiNextProbeAt = 0;
    await f.wizard.tick();
  }
  assert.equal(inspections, 3, "Background readiness retries must stop after three checks");
  assert.equal(f.wizard.view().showActivity, false);
  assert.equal(f.wizard.view().primaryText, "Check Wi-Fi again");
  assert.equal(f.wizard.receipt.deviceWritesStarted, false);
  assert.equal(f.calls.includes("apply once"), false);
  await f.wizard.primary();
  assert.equal(inspections, 4);
  assert.equal(f.wizard.view().showWifiForm, true);
  assert.equal(f.wizard.view().showWifiUnavailable, false);
  assert.equal(f.wizard.view().wifiReason, "");
  assert.equal(f.calls.includes("apply once"), false, "Readiness does not consent to network or firmware writes");
});

test("USB Wi-Fi choice holds the bound setup shell before apply and keeps credentials out of receipts and HA", async () => {
  const f = usbWifiFixture();
  const configuration = f.deps.getConfiguration;
  f.deps.getConfiguration = (selection) => {
    assert.deepEqual(selection, {});
    return configuration(selection);
  };
  await reachWifiForm(f);
  assert.equal(f.wizard.view().showWifiForm, true);
  assert.equal(f.wizard.view().progress, "wifi");
  assert.equal(f.wizard.busy, false);
  assert.equal(f.setupCloses, 0);
  assert.equal(f.calls.includes("apply once"), false);
  assert.equal(f.calls.includes("start thermostat"), false);
  await f.wizard.tick();
  await f.wizard.tick();
  assert.equal(f.calls.filter((call) => call === "inspect Wi-Fi settings").length, 1);
  await f.wizard.primary({
    mode: "configure",
    ssid: "PRIVATE-WIFI-NAME",
    password: "PRIVATE-WIFI-PASSWORD",
    security: "psk",
    hidden: false,
  });
  assert.equal(f.wizard.stopped, false);
  assert.equal(f.calls.filter((call) => call === "apply once").length, 1);
  assert.ok(f.calls.indexOf("write Wi-Fi settings") < f.calls.indexOf("apply once"));
  assert.equal(f.setupCloses, 1);
  assert.equal(f.wizard.view().showWifiForm, false);
  assert.equal(f.wizard.view().progress, "finish");
  assert.equal(f.wizard.complete, false);
  assert.doesNotMatch(
    JSON.stringify([f.receipts, f.wizard.logs, f.wizard.view()]),
    /PRIVATE-WIFI-NAME|PRIVATE-WIFI-PASSWORD/,
  );
  f.enrollmentStatus = {
    status: "complete",
    entryId: "wifi-entry",
    verification: { freshBoot: true, freshVersion: true, freshState: true },
  };
  f.deps.getGuard = () => assert.fail("Enrollment must not require USB after handover");
  await f.wizard.tick();
  assert.equal(f.wizard.complete, true);
});

test("keeping saved Wi-Fi performs no network write and invalid input leaves the retained form available", async () => {
  const f = usbWifiFixture();
  f.deps.configureWifi = () => assert.fail("Keep saved settings must not write Wi-Fi");
  await reachWifiForm(f);
  await f.wizard.primary({ mode: "configure", ssid: "PRIVATE-WIFI-NAME", password: "bad", security: "psk" });
  assert.equal(f.wizard.view().showWifiForm, true);
  assert.equal(f.wizard.receipt.deviceWritesStarted, false);
  assert.equal(f.calls.includes("apply once"), false);
  assert.equal(f.setupCloses, 0);
  assert.ok(f.wizard.view().wifiError);
  f.wizard.setWifiChoice("keep");
  await f.wizard.primary({ mode: "keep" });
  assert.equal(f.wizard.stopped, false);
  assert.equal(f.calls.filter((call) => call === "apply once").length, 1);
  assert.equal(f.setupCloses, 1);
});

test("a wrong RAM identity cannot inspect or write Wi-Fi settings", async () => {
  const f = usbWifiFixture({ wrongRamSession: true });
  f.deps.inspectWifi = () => assert.fail("A different setup session cannot read Wi-Fi metadata");
  await reachWifiForm(f);
  assert.equal(f.wizard.stopped, true);
  assert.equal(f.wizard.view().showWifiForm, false);
  assert.equal(f.calls.includes("apply once"), false);
  assert.equal(f.setupCloses, 1);
});

test("reopening a verified installed checkpoint resumes HA enrollment without assets or USB replay", async () => {
  const f = usbWifiFixture();
  f.manifest.areas = [{ area_id: "dining", name: "Dining Room" }];
  f.manifest.areaId = "dining";
  f.manifest.expectedSerial = SERIAL;
  f.previous = {
    expectedSerial: SERIAL,
    attemptId: f.manifest.attemptId,
    deviceWritesStarted: true,
    bootId: "00112233-4455-6677-8899-aabbccddeeff",
    flashReadback: { version: RELEASE.version, daemonSha256: DAEMON },
    stages: [],
  };
  f.enrollmentStatus = {
    status: "waiting",
    verification: { installedFiles: true, freshBoot: false, freshVersion: false, freshState: false },
  };
  f.deps.getGuard = () => assert.fail("A verified installed checkpoint must not enumerate USB");
  f.deps.getAsset = () => assert.fail("A verified installed checkpoint must not reload firmware");
  await f.wizard.initialize();
  assert.equal(f.wizard.stopped, false);
  assert.equal(f.wizard.enrollmentPending, true);
  assert.equal(f.wizard.view().progress, "finish");
  assert.equal(f.calls.length, 0);
  await f.wizard.tick();
  f.enrollmentStatus = { status: "complete", entryId: "restored-entry" };
  await f.wizard.tick();
  assert.equal(f.wizard.complete, true);
  assert.equal(f.wizard.receipt.enrollment.entryId, "restored-entry");
  assert.equal(f.calls.length, 0);
});

test("room choice accompanies Wi-Fi without an extra action and is saved before credentials or firmware", async () => {
  const f = usbWifiFixture();
  f.manifest.areas = [{ area_id: "dining", name: "Dining Room" }];
  f.manifest.areaId = null;
  let configurationCalls = 0;
  const configuration = f.deps.getConfiguration;
  f.deps.getConfiguration = async (selection) => {
    configurationCalls++;
    assert.deepEqual(selection, { areaId: "dining" });
    assert.equal(f.calls.includes("write Wi-Fi settings"), false);
    assert.equal(f.calls.includes("apply once"), false);
    f.calls.push("save selected room");
    return configuration(selection);
  };
  await reachWifiForm(f);
  assert.equal(f.wizard.view().showAreaChoice, true);
  assert.equal(f.wizard.view().primaryText, "Install Thaw");
  const selection = {
    mode: "configure",
    ssid: "PRIVATE-WIFI-NAME",
    password: "PRIVATE-WIFI-PASSWORD",
    security: "psk",
  };
  await f.wizard.primary(selection);
  assert.match(f.wizard.view().areaError, /Choose the room/);
  assert.equal(configurationCalls, 0);
  assert.equal(f.wizard.receipt.deviceWritesStarted, false);
  assert.equal(f.setupCloses, 0);
  f.wizard.setArea("dining");
  await f.wizard.primary(selection);
  assert.equal(f.wizard.stopped, false);
  assert.equal(configurationCalls, 1);
  assert.ok(f.calls.indexOf("save selected room") < f.calls.indexOf("write Wi-Fi settings"));
  assert.equal(f.calls.filter((call) => call === "apply once").length, 1);
  assert.equal(Object.hasOwn(f.options, "areaId"), false);
  assert.equal(Object.hasOwn(f.options, "areas"), false);
  assert.doesNotMatch(JSON.stringify(f.receipts), /PRIVATE-WIFI-NAME|PRIVATE-WIFI-PASSWORD/);
});

test("a reinstall preselects its current room and keeping Wi-Fi sends only the selected area to Home Assistant", async () => {
  const f = usbWifiFixture();
  f.manifest.areas = [{ area_id: "hallway", name: "Hallway" }];
  f.manifest.areaId = "hallway";
  f.deps.configureWifi = () => assert.fail("Keep saved Wi-Fi must not write a new profile");
  const configuration = f.deps.getConfiguration;
  f.deps.getConfiguration = (selection) => {
    assert.deepEqual(selection, { areaId: "hallway" });
    return configuration(selection);
  };
  await reachWifiForm(f);
  assert.equal(f.wizard.view().areaId, "hallway");
  assert.equal(f.wizard.view().areaName, "Hallway");
  await f.wizard.primary({ mode: "keep" });
  assert.equal(f.wizard.stopped, false);
  assert.equal(f.calls.filter((call) => call === "apply once").length, 1);
});

test("room save failure is recoverable and its active wait cannot submit or write twice", async () => {
  const f = usbWifiFixture();
  f.manifest.areas = [
    { area_id: "dining", name: "Dining Room" },
    { area_id: "hallway", name: "Hallway" },
  ];
  await reachWifiForm(f);
  f.wizard.setArea("dining");
  let rejectRoom;
  let configurationCalls = 0;
  const configuration = f.deps.getConfiguration;
  f.deps.getConfiguration = () => {
    configurationCalls++;
    return new Promise((_resolve, reject) => {
      rejectRoom = reject;
    });
  };
  const pending = f.wizard.primary({ mode: "keep" });
  assert.equal(f.wizard.view().showActivity, true);
  assert.equal(f.wizard.view().busy, true);
  assert.match(f.wizard.view().activityText, /Saving.*room/);
  await f.wizard.primary({ mode: "keep" });
  assert.equal(configurationCalls, 1);
  rejectRoom(new Error("Area no longer exists"));
  await pending;
  assert.equal(f.wizard.stopped, false);
  assert.equal(f.wizard.view().showWifiForm, true);
  assert.equal(f.wizard.view().areaId, "dining");
  assert.match(f.wizard.view().areaError, /room still exists/);
  assert.equal(f.wizard.receipt.deviceWritesStarted, false);
  assert.equal(f.setupCloses, 0);
  f.deps.getConfiguration = configuration;
  f.wizard.setArea("hallway");
  await f.wizard.primary({ mode: "keep" });
  assert.equal(f.wizard.stopped, false);
  assert.equal(f.calls.filter((call) => call === "apply once").length, 1);
});

test("an empty area registry explains creating a Home Assistant room before installation", async () => {
  const f = usbWifiFixture();
  f.manifest.areas = [];
  f.deps.getConfiguration = () => assert.fail("No room selected");
  await reachWifiForm(f);
  await f.wizard.primary({ mode: "keep" });
  assert.match(f.wizard.view().areaError, /Add a room under Home Assistant Settings/);
  assert.equal(f.wizard.stopped, false);
  assert.equal(f.wizard.receipt.deviceWritesStarted, false);
  assert.equal(f.calls.includes("apply once"), false);
});

test("room dropdown renders Home Assistant names as text and keeps its options while other state updates", async () => {
  const html = await readFile(new URL("./index.html", import.meta.url), "utf8");
  const makeElement = () => ({
    hidden: false,
    dataset: {},
    children: [],
    replacements: 0,
    setAttribute() {},
    removeAttribute() {},
    querySelectorAll() {
      return [];
    },
    replaceChildren(...children) {
      this.children = children;
      this.replacements++;
    },
  });
  const elements = new Map([...html.matchAll(/\bid="([^"]+)"/g)].map((match) => [match[1], makeElement()]));
  const page = { getElementById: (id) => elements.get(id), createElement: () => makeElement() };
  const f = usbWifiFixture();
  f.manifest.areas = [{ area_id: "room", name: "Study & Music <room>" }];
  f.manifest.areaId = "room";
  await reachWifiForm(f);
  renderWizardView(f.wizard.view(), page);
  const dropdown = elements.get("room-area");
  assert.equal(elements.get("room-settings").hidden, false);
  assert.equal(dropdown.value, "room");
  assert.equal(dropdown.children[1].textContent, "Study & Music <room>");
  assert.equal(Object.hasOwn(dropdown.children[1], "innerHTML"), false);
  assert.match(elements.get("room-help").textContent, /Study & Music <room> Nest/);
  renderWizardView(f.wizard.view(), page);
  assert.equal(dropdown.replacements, 1);
  f.wizard.setArea("");
  renderWizardView(f.wizard.view(), page);
  assert.equal(dropdown.value, "");
  assert.equal(dropdown.replacements, 1);
});
