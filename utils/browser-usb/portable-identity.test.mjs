import test from "node:test";
import assert from "node:assert/strict";
import { BrowserIdentity } from "./portable-identity.mjs";
import { PlumageHost } from "./host.mjs";

test("browser continuity never invents a host USB port and rejects ambiguous ROM connections", async () => {
  const devices = { usb: [], hid: [], serial: [] };
  const browser = Object.fromEntries(
    Object.keys(devices).map((kind) => {
      const api = new EventTarget();
      api[kind === "serial" ? "getPorts" : "getDevices"] = async () => devices[kind];
      return [kind, api];
    }),
  );
  const identity = new BrowserIdentity(browser);
  assert.equal((await identity.evidence()).ready, false);
  devices.hid.push({ vendorId: 0x15a2, productId: 0x0071 });
  const selected = await identity.evidence();
  assert.equal(selected.ready, true);
  assert.equal(selected.expectedSerial, null, "The ROM does not establish a thermostat serial");
  assert.equal(Object.hasOwn(selected, "samePhysicalPort"), false);
  devices.hid.push({ vendorId: 0x15a2, productId: 0x0071 });
  assert.equal((await identity.evidence()).ready, false);
  identity.bindSerial("MOCK-NEST-0001");
  assert.throws(() => identity.bindSerial("MOCK-NEST-0002"), /does not match/);
});

test("host bridge uses string IDs and accepts only its same-origin parent", async () => {
  const page = new EventTarget();
  page.location = { origin: "https://ha.example" };
  let sent;
  page.parent = {
    postMessage(data, origin) {
      sent = { data, origin };
    },
  };
  const host = new PlumageHost({ window: page, timeoutMs: 1000 });
  const requested = host.request("bootstrap");
  assert.equal(typeof sent.data.id, "string");
  assert.equal(sent.origin, page.location.origin);
  const reply = (origin) => {
    const event = new Event("message");
    Object.assign(event, {
      origin,
      source: page.parent,
      data: { type: "thaw-installer:response", id: sent.data.id, result: { ok: true } },
    });
    page.dispatchEvent(event);
  };
  reply("https://elsewhere.example");
  assert.equal(host.pending.size, 1);
  reply(page.location.origin);
  assert.deepEqual(await requested, { ok: true });
});

test("authorized application disconnect and reconnect events remain visible between polling ticks", async () => {
  const browser = Object.fromEntries(
    ["usb", "hid", "serial"].map((kind) => {
      const api = new EventTarget();
      api[kind === "serial" ? "getPorts" : "getDevices"] = async () => [];
      return [kind, api];
    }),
  );
  const identity = new BrowserIdentity(browser);
  const device = { vendorId: 0x2464, productId: 0x0031, serialNumber: "MOCK-NEST-0001" };
  for (const type of ["disconnect", "connect"]) {
    const event = new Event(type);
    Object.assign(event, { device });
    browser.usb.dispatchEvent(event);
  }
  const result = await identity.evidence();
  assert.deepEqual(result.applicationConnectionEvents, [
    { sequence: 1, type: "disconnect", serial: "MOCK-NEST-0001" },
    { sequence: 2, type: "connect", serial: "MOCK-NEST-0001" },
  ]);
  assert.equal(result.ready, false, "Observed history does not invent a currently connected device");
});
