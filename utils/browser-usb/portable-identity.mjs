// Browser-visible identity for the shared installer. No host USB socket is
// inferred: the recovery environment and RAM-session marker provide continuity.
export const APPLICATION_FILTERS = Object.freeze([
  { vendorId: 0x2464, productId: 0x0030 },
  { vendorId: 0x2464, productId: 0x0031 },
]);
const serialPattern = /^[A-Za-z0-9_-]{8,64}$/;
const modeOf = (vendor, product) =>
  vendor === 0x2464 && [0x0030, 0x0031].includes(product)
    ? "application"
    : vendor === 0x15a2 && product === 0x0071
      ? "download"
      : vendor === 0x18d1 && product === 0x4ee0
        ? "recovery"
        : vendor === 0x0525 && product === 0xa4a7
          ? "setup"
          : null;

export function applicationSerial(device) {
  if (modeOf(device?.vendorId, device?.productId) !== "application" || !serialPattern.test(device.serialNumber || ""))
    throw new Error("Select a Nest in its normal application screen with a reported serial number.");
  return device.serialNumber;
}

export class BrowserIdentity {
  constructor(browser = navigator) {
    this.browser = browser;
    this.expectedSerial = null;
    this.connectedSerial = new WeakSet();
    this.disconnected = new WeakSet();
    this.ids = new WeakMap();
    this.nextId = 0;
    this.applicationEvents = [];
    this.eventSequence = 0;
    for (const kind of ["usb", "hid", "serial"]) {
      browser[kind]?.addEventListener("connect", (event) => {
        const handle = event.device || event.port || event.target;
        this.disconnected.delete(handle);
        if (kind === "serial") this.connectedSerial.add(handle);
        this.applicationEvent(kind, "connect", handle);
      });
      browser[kind]?.addEventListener("disconnect", (event) => {
        const handle = event.device || event.port || event.target;
        this.disconnected.add(handle);
        this.connectedSerial.delete(handle);
        this.applicationEvent(kind, "disconnect", handle);
      });
    }
  }
  applicationEvent(kind, type, handle) {
    if (kind !== "usb" || modeOf(handle?.vendorId, handle?.productId) !== "application") return;
    if (!serialPattern.test(handle.serialNumber || "")) return;
    this.applicationEvents.push({ sequence: ++this.eventSequence, type, serial: handle.serialNumber });
    this.applicationEvents = this.applicationEvents.slice(-32);
  }
  bindApplication(device, expectedSerial = null) {
    const serial = applicationSerial(device);
    if ((expectedSerial || this.expectedSerial) && serial !== (expectedSerial || this.expectedSerial))
      throw new Error("The selected Nest serial does not match this installation.");
    this.expectedSerial = serial;
    this.selected("usb", device);
    return serial;
  }
  bindSerial(serial) {
    if (!serialPattern.test(serial || "") || (this.expectedSerial && this.expectedSerial !== serial))
      throw new Error("The recovery environment serial does not match this installation.");
    this.expectedSerial = serial;
    return serial;
  }
  selected(kind, handle) {
    this.disconnected.delete(handle);
    if (kind === "serial") this.connectedSerial.add(handle);
    if (!this.ids.has(handle)) this.ids.set(handle, `browser-${++this.nextId}`);
    return handle;
  }
  async evidence() {
    const lists = await Promise.all([
      this.browser.usb.getDevices(),
      this.browser.hid.getDevices(),
      this.browser.serial.getPorts(),
    ]);
    const candidates = new Map();
    for (let kind = 0; kind < lists.length; kind++)
      for (const handle of lists[kind]) {
        if (this.disconnected.has(handle)) continue;
        if (kind === 2 && handle.connected !== true && !this.connectedSerial.has(handle)) continue;
        const info = kind === 2 ? handle.getInfo() : handle;
        const vendor = kind === 2 ? info.usbVendorId : info.vendorId;
        const product = kind === 2 ? info.usbProductId : info.productId;
        const mode = modeOf(vendor, product);
        if (!mode) continue;
        if (mode === "application" && handle.serialNumber !== this.expectedSerial) continue;
        this.selected(kind === 2 ? "serial" : kind === 1 ? "hid" : "usb", handle);
        // Recovery's bulk and serial interfaces are two views of one stage.
        const key = `${mode}:${kind === 2 ? "serial" : "device"}`;
        if (candidates.has(key) && candidates.get(key).handle !== handle)
          return this.waiting("More than one matching Nest connection is authorized. Disconnect other Nests.");
        candidates.set(key, { mode, handle, vendor, product });
      }
    const modes = new Set([...candidates.values()].map((item) => item.mode));
    if (modes.size !== 1)
      return this.waiting(
        modes.size ? "Waiting for the previous USB connection to close." : "Waiting for a Nest connection.",
      );
    const candidate = [...candidates.values()][0];
    return {
      identityKind: "browser-protocol",
      applicationConnectionEvents: this.applicationEvents.slice(),
      expectedSerial: this.expectedSerial,
      initialAppSerialVerified: Boolean(this.expectedSerial),
      ready: true,
      unambiguous: true,
      current: {
        vendor: candidate.vendor.toString(16).padStart(4, "0"),
        product: candidate.product.toString(16).padStart(4, "0"),
        serial: candidate.mode === "application" ? candidate.handle.serialNumber : null,
        connectionId: this.ids.get(candidate.handle),
      },
      limitation:
        "Browser descriptors identify selected connections; exact recovery serial and RAM-session checks are required before installation.",
    };
  }
  waiting(reason) {
    return {
      identityKind: "browser-protocol",
      applicationConnectionEvents: this.applicationEvents.slice(),
      expectedSerial: this.expectedSerial,
      initialAppSerialVerified: Boolean(this.expectedSerial),
      ready: false,
      unambiguous: false,
      current: null,
      reason,
    };
  }
}
