import test from "node:test";
import assert from "node:assert/strict";
import { GOOGLE_RESET, identifyNestDirectory, stageGoogleReset } from "./google-reset.mjs";
import { sha256 } from "./verify.mjs";

// Exact public vendor artifact. It is exercised only against in-memory handles.
const asset = Uint8Array.from(
  Buffer.from(
    "PD94bWwgdmVyc2lvbj0iMS4wIiBlbmNvZGluZz0iVVRGLTgiPz4NCjwhRE9DVFlQRSBwbGlzdCBQVUJMSUMgIi0vL0FwcGxlLy9EVEQgUExJU1QgMS4wLy9FTiIgImh0dHA6Ly93d3cuYXBwbGUuY29tL0RURHMvUHJvcGVydHlMaXN0LTEuMC5kdGQiPg0KPHBsaXN0IHZlcnNpb249IjEuMCI+DQo8ZGljdD4NCiAgICA8a2V5PkNvbmZpZ3VyYXRpb248L2tleT4NCiAgICA8ZGljdD4NCiAgICAgICAgPGtleT5SZXNldFRvRGVmYXVsdHM8L2tleT4NCiAgICAgICAgPHN0cmluZz48L3N0cmluZz4NCiAgICA8L2RpY3Q+DQo8L2RpY3Q+DQo8L3BsaXN0Pg0K",
    "base64",
  ),
);
const expected = { serial: "09AB01AC00000001", model: "Display-3.4" };
const encoder = new TextEncoder();
// Sanitized shape from the public TechnicalInfo.PLIST sample in Google Nest
// community post99662 (2022-06-17); these identity values are synthetic.
const plist = (
  display = `<key>Model</key><string>${expected.model}</string><key>SerialNumber</key><string>${expected.serial}</string>`,
) =>
  `<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>Base</key><dict><key>Model</key><string>unknown</string></dict>
<key>Display</key><dict>${display}<key>Unlocked</key><true/></dict>
<key>Network</key><dict><key>MACAddress</key><string>NOT-RETURNED</string></dict>
</dict></plist>`;

function fakeDirectory(info = plist(), options = {}) {
  const events = [];
  const reads = [];
  const files = new Map();
  let identityReads = 0;
  const file = (name, bytes) => ({
    kind: "file",
    bytes: typeof bytes === "string" ? encoder.encode(bytes) : new Uint8Array(bytes),
    async getFile() {
      reads.push(name);
      let content = this.bytes;
      if (name.toLowerCase().includes("technical")) {
        identityReads++;
        if (options.changedIdentity && identityReads > 1) content = encoder.encode(options.changedIdentity);
      } else if (options.corruptReadback && name === GOOGLE_RESET.filename) content = new Uint8Array(content.length);
      return {
        size: options.oversizedInfo && name.toLowerCase().includes("technical") ? 128 * 1024 + 1 : content.length,
        async arrayBuffer() {
          return content.slice().buffer;
        },
      };
    },
    async createWritable() {
      events.push("open");
      if (options.failOpen) throw new Error("open failed");
      const target = this;
      let pending;
      return {
        async write(bytes) {
          events.push("write");
          if (options.failWrite) throw new Error("write failed");
          pending = new Uint8Array(bytes);
        },
        async close() {
          events.push("close");
          if (options.failClose) throw new Error("close failed");
          target.bytes = pending;
        },
        async abort() {
          events.push("abort");
        },
      };
    },
  });
  files.set(options.infoName || "TechnicalInfo.PLIST", file(options.infoName || "TechnicalInfo.PLIST", info));
  files.set("unrelated.txt", {
    kind: "file",
    getFile() {
      throw new Error("Unrelated files must not be read");
    },
  });
  return {
    kind: "directory",
    files,
    reads,
    events,
    add(name, bytes) {
      files.set(name, file(name, bytes));
    },
    async *entries() {
      yield* files;
    },
    async getFileHandle(name, { create } = {}) {
      assert.equal(name, GOOGLE_RESET.filename);
      assert.equal(create, true);
      events.push("create");
      if (options.failCreate) throw new Error("create failed");
      assert.equal(files.has(name), false);
      files.set(name, file(name, new Uint8Array()));
      return files.get(name);
    },
  };
}
const stage = (directory, overrides = {}) =>
  stageGoogleReset(directory, {
    ...expected,
    asset,
    beforeWrite: () => directory.events.push("guard"),
    ...overrides,
  });

test("identity uses only the evidenced Display fields and supported filenames", async () => {
  for (const infoName of ["TechnicalInfo.PLIST", "TECHNICAL INFO.plist"]) {
    const directory = fakeDirectory(plist(), { infoName });
    assert.deepEqual(await identifyNestDirectory(directory), expected);
    assert.deepEqual(directory.reads, [infoName]);
    assert.deepEqual(directory.events, []);
  }
  const directory = fakeDirectory(plist(), { infoName: "Technical-Info.plist" });
  await assert.rejects(identifyNestDirectory(directory), /does not contain/);
});

test("identity rejects ambiguous files, duplicate keys, malformed XML and unexpected generations", async () => {
  const duplicate = fakeDirectory();
  duplicate.add("Technical Info.plist", plist());
  await assert.rejects(identifyNestDirectory(duplicate), /ambiguous/);
  const cases = [
    plist().replace("</dict></plist>", "<key>Display</key><dict/></dict></plist>"),
    plist(
      `<key>Model</key><string>Display-3.4</string><key>Model</key><string>Display-3.4</string><key>SerialNumber</key><string>${expected.serial}</string>`,
    ),
    plist(`<key>Model</key><string>Display-2.4</string><key>SerialNumber</key><string>${expected.serial}</string>`),
    plist(`<key>Model</key><string>Display-3.4</string><key>SerialNumber</key><integer>1234567890123456</integer>`),
    plist(`<key>Model</key><string>Display-3.4</string><key>SerialNumber</key><string>bad serial</string>`),
    plist(`<key>Model</key><string>Display-3.4</string>`),
    plist().replace("<string>Display-3.4</string>", "<string>&unknown;</string>"),
    plist().replace("</plist>", ""),
    plist().replace("<plist", '<!ENTITY hidden SYSTEM "file:///not-read"><plist'),
  ];
  for (const info of cases)
    await assert.rejects(identifyNestDirectory(fakeDirectory(info)), /unsupported or ambiguous/);
  await assert.rejects(
    identifyNestDirectory(fakeDirectory(plist(), { oversizedInfo: true })),
    /unsupported or ambiguous/,
  );
});

test("vendor digest and size are pinned; staging writes exactly one file after the guard", async () => {
  assert.equal(asset.length, GOOGLE_RESET.size);
  assert.equal(await sha256(asset), GOOGLE_RESET.sha256);
  const directory = fakeDirectory();
  const result = await stage(directory);
  assert.equal(result.requestStaged, true);
  assert.equal(result.readbackVerified, true);
  assert.equal(result.dataErasureVerified, false);
  assert.equal(result.resetDataErasureVerified, false);
  assert.equal(result.safeEjectRequired, true);
  assert.equal(result.filename, GOOGLE_RESET.filename);
  assert.equal(result.sha256, GOOGLE_RESET.sha256);
  assert.deepEqual(directory.events, ["guard", "create", "open", "write", "close"]);
  assert.deepEqual(directory.files.get(GOOGLE_RESET.filename).bytes, asset);
  assert.deepEqual([...directory.files.keys()], ["TechnicalInfo.PLIST", "unrelated.txt", GOOGLE_RESET.filename]);
});

test("invalid bytes, target mismatch, changed identity and a rejected guard never create a file", async () => {
  const altered = asset.slice();
  altered[0] ^= 1;
  for (const overrides of [
    { asset: altered },
    { asset: asset.slice(1) },
    { serial: "09AB01AC00000002" },
    { model: "Display-3.5" },
  ]) {
    const directory = fakeDirectory();
    await assert.rejects(stage(directory, overrides));
    assert.deepEqual(directory.events, []);
  }
  const changed = fakeDirectory(plist(), { changedIdentity: plist().replace(expected.serial, "09AB01AC00000002") });
  await assert.rejects(stage(changed), /does not match/);
  assert.deepEqual(changed.events, []);
  const guarded = fakeDirectory();
  await assert.rejects(
    stage(guarded, {
      beforeWrite: () => {
        throw new Error("attempt is no longer active");
      },
    }),
    /no longer active/,
  );
  assert.deepEqual(guarded.events, []);
});

test("all preexisting reset requests require reconciliation and are never overwritten", async () => {
  for (const [name, bytes] of [
    [GOOGLE_RESET.filename, asset],
    [GOOGLE_RESET.filename, new Uint8Array([1])],
    ["resettodefaults.dropbox", asset],
  ]) {
    const directory = fakeDirectory();
    directory.add(name, bytes);
    await assert.rejects(stage(directory), /reset request already exists/);
    assert.deepEqual(directory.events, []);
    assert.equal(directory.reads.includes(name), false);
  }
});

test("identity and reset-file races during the awaited write guard stop before file creation", async () => {
  const changedIdentity = fakeDirectory();
  await assert.rejects(
    stage(changedIdentity, {
      beforeWrite: async () => {
        changedIdentity.events.push("guard");
        await Promise.resolve();
        changedIdentity.files.get("TechnicalInfo.PLIST").bytes = encoder.encode(
          plist().replace(expected.serial, "09AB01AC00000002"),
        );
      },
    }),
    /does not match/,
  );
  assert.deepEqual(changedIdentity.events, ["guard"]);
  assert.equal(changedIdentity.files.has(GOOGLE_RESET.filename), false);

  const newRequest = fakeDirectory();
  const otherRequest = new Uint8Array([7, 8, 9]);
  await assert.rejects(
    stage(newRequest, {
      beforeWrite: async () => {
        newRequest.events.push("guard");
        await Promise.resolve();
        newRequest.add(GOOGLE_RESET.filename, otherRequest);
      },
    }),
    /appeared while the operation was being confirmed/,
  );
  assert.deepEqual(newRequest.events, ["guard"]);
  assert.deepEqual(newRequest.files.get(GOOGLE_RESET.filename).bytes, otherRequest);
  assert.equal(newRequest.reads.includes(GOOGLE_RESET.filename), false);
});

test("create, stream, close and readback failures never report reset success or automatically retry", async () => {
  for (const [flag, message] of [
    ["failCreate", /create failed/],
    ["failOpen", /open failed/],
    ["failWrite", /write failed/],
    ["failClose", /close failed/],
    ["corruptReadback", /read back correctly/],
  ]) {
    const directory = fakeDirectory(plist(), { [flag]: true });
    await assert.rejects(stage(directory), message);
    assert.equal(directory.events.filter((event) => event === "guard").length, 1);
    assert.equal(directory.events.filter((event) => event === "create").length, 1);
    if (flag === "failWrite" || flag === "failClose") assert.equal(directory.events.at(-1), "abort");
  }
});
