// SPDX-License-Identifier: GPL-3.0-or-later
import assert from "node:assert/strict";
import test from "node:test";
import { FACTORY_RESET_GUIDE, factoryResetReadiness } from "./factory-reset.mjs";

const serial = "MOCK-NEST-0001";

test("factory reset is optional and cannot be inferred from another field", () => {
  assert.equal(factoryResetReadiness().complete, true);
  assert.equal(factoryResetReadiness({ requested: false }).stage, "not-requested");
  assert.equal(factoryResetReadiness({ requested: "true" }).requested, false);
  assert.equal(factoryResetReadiness({ requested: true }).complete, false);
  assert.equal(factoryResetReadiness({ requested: true }).stage, "reset");
  assert.ok(FACTORY_RESET_GUIDE.resetSteps.some((step) => step.includes("All Settings")));
});

test("a requested reset requires user confirmations and same-unit re-identification", () => {
  const reset = { requested: true, expectedSerial: serial, selectedSerial: serial };
  assert.equal(factoryResetReadiness(reset).stage, "reset");
  assert.equal(factoryResetReadiness({ ...reset, resetCompleted: true }).stage, "wifi");
  assert.equal(factoryResetReadiness({ ...reset, resetCompleted: true, wifiConnected: true }).stage, "identify");
  assert.equal(
    factoryResetReadiness({ ...reset, resetCompleted: true, wifiConnected: true, selectedSerial: "OTHER-NEST" }).stage,
    "identify",
  );
  assert.equal(
    factoryResetReadiness({ ...reset, resetCompleted: true, wifiConnected: true, expectedSerial: null }).complete,
    false,
  );
});

test("completion describes user confirmation without inventing proof of erasure", () => {
  const ready = factoryResetReadiness({
    requested: true,
    resetCompleted: true,
    wifiConnected: true,
    expectedSerial: serial,
    selectedSerial: serial,
    reselectedAfterReset: true,
  });
  assert.equal(ready.complete, true);
  assert.deepEqual(ready.evidence, {
    requested: true,
    method: "native-settings-reset-all",
    nativeResetUserConfirmed: true,
    networkUserConfirmed: true,
    sameSerialConfirmed: true,
    serial,
    identitySource: "application-descriptor",
    resetDataErasureVerified: false,
  });
  const recovery = factoryResetReadiness({
    requested: true,
    resetCompleted: true,
    wifiConnected: true,
    expectedSerial: serial,
    selectedSerial: serial,
    identityConfirmedAfterReset: true,
  });
  assert.equal(recovery.complete, true);
  assert.equal(recovery.evidence.identitySource, "recovery-environment");
});
