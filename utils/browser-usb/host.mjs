import { BrowserIdentity } from "./portable-identity.mjs";

// The parent is Plumage's authenticated frontend. Session IDs are routing data,
// not authority: the parent/backend enforce the logged-in administrator owner.
export class PlumageHost {
  constructor({ window: page = window, timeoutMs = 30000 } = {}) {
    if (page.parent === page) throw new Error("Open this installer from Plumage.");
    this.page = page;
    this.timeoutMs = timeoutMs;
    this.pending = new Map();
    this.nextId = 0;
    page.addEventListener("message", (event) => {
      if (
        event.source !== page.parent ||
        event.origin !== page.location.origin ||
        event.data?.type !== "thaw-installer:response"
      )
        return;
      const item = this.pending.get(event.data.id);
      if (!item) return;
      this.pending.delete(event.data.id);
      clearTimeout(item.timer);
      if (event.data.error) item.reject(new Error(event.data.error));
      else item.resolve(event.data.result);
    });
  }
  request(method, args = {}) {
    const id = String(++this.nextId);
    return new Promise((resolve, reject) => {
      const timer = setTimeout(() => {
        this.pending.delete(id);
        reject(new Error("Plumage did not respond. Keep the Nest connected and reopen the installer from Plumage."));
      }, this.timeoutMs);
      this.pending.set(id, { resolve, reject, timer });
      this.page.parent.postMessage({ type: "thaw-installer:request", id, method, args }, this.page.location.origin);
    });
  }
}

export function hostedDependencies(render, { browser = navigator, host = new PlumageHost() } = {}) {
  const identity = new BrowserIdentity(browser);
  let manifest = null,
    previousReceipt = null;
  return {
    portable: true,
    resetDirectorySupported: typeof window.showDirectoryPicker === "function",
    browser: browser.userAgent,
    render,
    getManifest: async () => {
      const bootstrap = await host.request("bootstrap");
      manifest = {
        ...bootstrap.manifest,
        requiresApplicationStart: false,
        capabilities: bootstrap.capabilities || bootstrap.manifest.capabilities,
      };
      identity.expectedSerial = manifest.expectedSerial || null;
      previousReceipt = bootstrap.receipt || null;
      return manifest;
    },
    getPreviousReceipt: async () => previousReceipt,
    bindSerial: async (serial) => {
      identity.bindSerial(serial);
      const result = await host.request("bind_device", { serial });
      manifest = { ...result.manifest, requiresApplicationStart: false };
      if (manifest.expectedSerial !== serial) throw new Error("Plumage bound a different Nest to this installation.");
      return manifest;
    },
    getGuard: () => identity.evidence(),
    getAsset: async (name) => {
      const url = new URL(manifest.files[name].url, location.href);
      if (url.origin !== location.origin)
        throw new Error("Installer assets must be served by the same Home Assistant origin.");
      const response = await fetch(url, { cache: "no-store", credentials: "same-origin" });
      if (!response.ok) throw new Error("The verified installer asset could not be downloaded.");
      return response.arrayBuffer();
    },
    saveReceipt: (receipt) => host.request("save_receipt", { receipt }),
    newAttempt: async (previousAttemptId) => {
      const result = await host.request("new_attempt", { previousAttemptId });
      manifest = { ...(result.manifest || result), requiresApplicationStart: false };
      previousReceipt = null;
      return manifest;
    },
    getConfiguration: (selection) => host.request("configuration", selection),
    resetStarted: (evidence) => host.request("reset_started", evidence),
    requestResetDirectory: () => {
      if (!window.isSecureContext || typeof window.showDirectoryPicker !== "function")
        throw new Error(
          "USB reset needs directory access. Open Plumage over HTTPS in desktop Chrome or Edge with File System Access enabled.",
        );
      return window.showDirectoryPicker({ id: "thaw-nest-reset", mode: "readwrite" });
    },
    installed: (evidence) => host.request("installed", evidence),
    enrollment: () => host.request("enrollment"),
    granted: async (kind) => {
      const devices =
        kind === "hid"
          ? await browser.hid.getDevices()
          : kind === "usb"
            ? await browser.usb.getDevices()
            : await browser.serial.getPorts();
      return kind !== "serial"
        ? devices
        : devices.filter((port) => port.connected === true || identity.connectedSerial.has(port));
    },
    requestPermission: (kind, ids) => {
      if (!window.isSecureContext) throw new Error("Open Home Assistant over HTTPS to connect to USB devices.");
      const selected =
        kind === "hid"
          ? browser.hid.requestDevice({ filters: [ids] })
          : kind === "usb"
            ? browser.usb.requestDevice({ filters: [ids] })
            : browser.serial.requestPort({ filters: [{ usbVendorId: ids.vendorId, usbProductId: ids.productId }] });
      return selected.then((result) => {
        for (const handle of Array.isArray(result) ? result : [result]) identity.selected(kind, handle);
        return result;
      });
    },
  };
}
