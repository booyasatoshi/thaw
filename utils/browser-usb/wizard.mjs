import { loadOfficialRecovery, resetThermostatForNewRun } from "./sdp.mjs";
import { connectRecovery, connectInitramfs, RECOVERY_USB, INITRAMFS_USB } from "./recovery.mjs";
import { RELEASE, releaseTarget, sha256, verifyRelease, requireCheck } from "./verify.mjs";
import { hostedDependencies } from "./host.mjs";
import { FACTORY_RESET_GUIDE, factoryResetReadiness } from "./factory-reset.mjs";
import { identifyNestDirectory, stageGoogleReset } from "./google-reset.mjs";
import { prepareFirmwareInitramfs } from "./initramfs.mjs";

const IDS = Object.freeze({
  download: { vendorId: 0x15a2, productId: 0x0071 },
  recovery: RECOVERY_USB,
  setup: { vendorId: INITRAMFS_USB.usbVendorId, productId: INITRAMFS_USB.usbProductId },
});
const serialIds = (ids) => ({ usbVendorId: ids.vendorId, usbProductId: ids.productId });
function privateJson(text) {
  try {
    return JSON.parse(text);
  } catch {
    throw new Error("Private installation settings could not be decoded. Their contents were not recorded.");
  }
}
const matching = (kind, handle, ids) => {
  const info = kind === "serial" ? handle.getInfo() : handle;
  return (
    (kind === "serial" ? info.usbVendorId : info.vendorId) === ids.vendorId &&
    (kind === "serial" ? info.usbProductId : info.productId) === ids.productId
  );
};

export function detectedMode(evidence, expectedSerial) {
  const continuity =
    evidence?.identityKind === "browser-protocol"
      ? evidence.unambiguous === true
      : evidence?.samePhysicalPort && evidence.onlyOneThermostat;
  if (
    !evidence?.ready ||
    (evidence.identityKind !== "browser-protocol" && !evidence.initialAppSerialVerified) ||
    !continuity ||
    evidence.expectedSerial !== expectedSerial ||
    !evidence.current
  )
    return "waiting";
  const { vendor, product, serial } = evidence.current;
  if (vendor === "2464" && ["0030", "0031"].includes(product))
    return serial === expectedSerial ? "application" : "waiting";
  if (vendor === "15a2" && product === "0071") return "download";
  if (vendor === "18d1" && product === "4ee0") return "recovery";
  if (vendor === "0525" && product === "a4a7") return "setup";
  return "waiting";
}

export class WizardController {
  constructor(deps) {
    this.deps = deps;
    this.reset();
  }
  reset() {
    this.manifest = null;
    this.targetRelease = null;
    this.daemonSha256 = null;
    this.files = {};
    this.evidence = null;
    this.authorized = false;
    this.prepared = false;
    this.busy = false;
    this.polling = false;
    this.stopped = false;
    this.complete = false;
    this.applicationStartVerified = false;
    this.targetSelected = false;
    this.targetConfirmationPending = null;
    this.pendingRecovery = null;
    this.resetDirectory = null;
    this.resetTarget = null;
    this.resetWatch = null;
    this.factoryReset = {
      method: "native-settings-reset-all",
      requested: false,
      resetCompleted: false,
      wifiConnected: false,
      identityConfirmedAfterReset: false,
    };
    this.installSession = Array.from(crypto.getRandomValues(new Uint8Array(16)), (byte) =>
      byte.toString(16).padStart(2, "0"),
    ).join("");
    this.enrollmentPending = false;
    this.newRunReset = null;
    this.portableRetry = false;
    this.pendingPermission = null;
    this.transferProgress = null;
    this.operationStartedAt = null;
    this.handles = new Map();
    this.steps = {
      loadStarted: false,
      loadComplete: false,
      bootStarted: false,
      bootComplete: false,
      applyStarted: false,
      applyComplete: false,
      handoverStarted: false,
      handoverComplete: false,
    };
    this.phase = "Getting ready";
    this.instruction = "Getting ready";
    this.detail = "Checking the connected thermostat and installation files.";
    this.logs = [];
    this.receipt = {
      format: 1,
      startedAt: this.now(),
      expectedSerial: null,
      installationStatus: "not started",
      browser: this.deps.browser || "test fixture",
      stages: [],
      deviceWritesStarted: false,
    };
  }
  now() {
    return this.deps.now ? this.deps.now() : new Date().toISOString();
  }
  log(message) {
    this.logs.push(`${this.now()} ${message}`);
    this.deps.log?.(message);
    this.emit();
  }
  mode() {
    return detectedMode(this.evidence, this.receipt.expectedSerial);
  }
  emit() {
    this.deps.render?.(this.view());
  }
  resetReadiness() {
    return factoryResetReadiness({
      ...this.factoryReset,
      directorySelected: Boolean(this.resetTarget),
      expectedSerial: this.receipt.expectedSerial,
      selectedSerial: this.resetTarget?.serial || this.receipt.expectedSerial,
    });
  }
  needsResetPreparation() {
    return (
      this.factoryReset.requested &&
      (!this.factoryReset.resetCompleted || (!this.factoryReset.autoContinue && !this.factoryReset.wifiConnected))
    );
  }
  view() {
    const mode = this.mode();
    const resetPreparation = this.resetReadiness();
    const preparingReset = this.deps.portable && !this.authorized && this.needsResetPreparation();
    const waitingForRestart = preparingReset && resetPreparation.stage === "restart";
    const waitingForDevice =
      !this.busy &&
      !this.stopped &&
      !this.complete &&
      (waitingForRestart ||
        this.enrollmentPending ||
        (this.authorized && !this.pendingPermission && ["waiting", "application"].includes(mode)));
    const awaitingApplication =
      this.manifest?.requiresApplicationStart === true &&
      !this.authorized &&
      (!this.applicationStartVerified || mode !== "application");
    const resetPermission = Boolean(this.newRunReset && this.pendingPermission);
    const showPreparation =
      this.deps.portable && !this.authorized && !this.newRunReset && !this.stopped && !this.complete && !preparingReset;
    let modeStatus = showPreparation ? "Ready to start" : "Waiting for the thermostat";
    if (mode === "application") modeStatus = this.complete ? "Thermostat started" : "Thermostat connected";
    if (mode === "download") modeStatus = "Thermostat ready";
    if (mode === "recovery") modeStatus = "Preparing thermostat";
    if (mode === "setup") modeStatus = "Ready to install";
    if (showPreparation) modeStatus = "Ready to start";
    if (this.newRunReset) modeStatus = "Restarting thermostat";
    if (waitingForRestart) modeStatus = "Waiting for Nest to restart";
    if (this.stopped) modeStatus = "Installation stopped";
    return {
      phase: this.phase,
      instruction: this.instruction,
      mode,
      modeStatus,
      busy: this.busy,
      waitingForRestart,
      waitingForDevice,
      transferProgress: this.transferProgress,
      elapsedSeconds: this.operationStartedAt
        ? Math.max(0, Math.floor((Date.now() - this.operationStartedAt) / 1000))
        : 0,
      statusDetail: this.detail,
      expectedSerial: this.receipt.expectedSerial,
      version: this.manifest?.version,
      primaryText: this.targetConfirmationPending
        ? "Use this Nest"
        : preparingReset
          ? {
              "select-drive": "Allow access to thermostat",
              "confirm-reset": this.factoryReset.autoContinue ? "Reset and install Thaw" : "Reset this Nest",
              restart: "Waiting for restart",
              eject: "Nest has restarted",
              reset: "I reset this Nest",
              wifi: "Wi-Fi is connected",
            }[resetPreparation.stage] || "Reconnect Nest"
          : this.pendingPermission && (this.authorized || this.newRunReset)
            ? this.deps.portable
              ? "Connect Nest"
              : "Allow connection"
            : this.complete
              ? "Installed"
              : this.authorized && mode === "application" && !this.steps.loadStarted
                ? "Waiting for thermostat"
                : this.authorized
                  ? "Installing…"
                  : this.deps.portable
                    ? "Start setup"
                    : "Install Thaw",
      primaryDisabled:
        this.busy ||
        waitingForRestart ||
        this.stopped ||
        this.complete ||
        !this.prepared ||
        (!preparingReset && awaitingApplication && !resetPermission) ||
        (this.newRunReset && !resetPermission) ||
        (this.authorized && !this.pendingPermission && !this.targetConfirmationPending),
      canStartOver: this.stopped && !this.busy && this.receipt.deviceWritesStarted === false,
      factoryReset: this.factoryReset,
      resetPreparation,
      resetDirectorySupported: this.deps.resetDirectorySupported !== false,
      showFactoryReset:
        this.deps.portable &&
        this.manifest?.capabilities?.factoryReset === true &&
        !this.authorized &&
        !this.complete &&
        !this.stopped,
      showPermissionPrompt: this.deps.portable && Boolean(this.pendingPermission) && !this.stopped,
      showPreparation,
      targetSerial: this.targetConfirmationPending || this.resetTarget?.serial || this.receipt.expectedSerial,
      showInitialRestartGuide:
        !showPreparation &&
        (this.manifest?.requiresApplicationStart === true || this.portableRetry) &&
        !this.authorized &&
        !this.newRunReset &&
        mode !== "application" &&
        !this.stopped,
      showHoldGuide:
        this.authorized &&
        this.prepared &&
        (mode === "application" || (this.deps.portable && !this.steps.loadStarted)) &&
        !this.steps.handoverComplete &&
        !this.stopped,
      progress: this.complete
        ? "finish"
        : this.steps.applyStarted
          ? "install"
          : this.authorized || this.newRunReset || preparingReset
            ? "connect"
            : "prepare",
      stopped: this.stopped,
      complete: this.complete,
      receipt: this.receipt,
      logs: this.logs.slice(-300),
    };
  }
  get release() {
    return this.targetRelease || RELEASE;
  }
  acceptManifest(manifest) {
    const target = releaseTarget(manifest.firmwareRelease || RELEASE);
    requireCheck(
      manifest.version === target.version && manifest.device === target.device,
      "The installation and selected firmware release disagree.",
    );
    if (manifest.firmwareRelease)
      requireCheck(
        manifest.daemonSha256 === target.daemonSha256 &&
          manifest.files?.bundle?.sha256 === target.sha256 &&
          manifest.files?.bundle?.size === target.size,
        "The selected firmware bundle metadata disagrees with its installation manifest.",
      );
    requireCheck(
      !this.targetRelease || JSON.stringify(target) === JSON.stringify(this.targetRelease),
      "The selected firmware release changed during this installation. Start a fresh setup instead.",
    );
    this.targetRelease = target;
    this.manifest = manifest;
  }
  async initialize(manifest = null) {
    try {
      this.acceptManifest(manifest || (await this.deps.getManifest()));
      requireCheck(
        this.manifest.format === 1 &&
          this.manifest.device === this.release.device &&
          this.manifest.version === this.release.version &&
          (/^[A-Za-z0-9_-]{8,64}$/.test(this.manifest.expectedSerial) ||
            (this.deps.portable && !this.manifest.expectedSerial)),
        "The prepared installation does not identify a supported thermostat and release.",
      );
      this.receipt.expectedSerial = this.manifest.expectedSerial || null;
      this.receipt.version = this.manifest.version;
      this.receipt.sourceRevision = this.manifest.sourceRevision;
      this.receipt.attemptId = this.manifest.attemptId || null;
      const previous = await this.deps.getPreviousReceipt?.();
      const sameAttempt =
        previous &&
        previous.expectedSerial === this.receipt.expectedSerial &&
        (previous.attemptId || null) === this.receipt.attemptId;
      const verifiedFiles =
        sameAttempt &&
        previous.flashReadback?.version === this.release.version &&
        previous.flashReadback?.daemonSha256 === this.release.daemonSha256;
      if (verifiedFiles && this.deps.portable) {
        const enrollment = await this.deps.enrollment();
        if (enrollment.status === "complete" && typeof enrollment.entryId === "string") {
          this.receipt = previous;
          this.prepared = true;
          this.showEnrolled(enrollment);
          this.emit();
          return;
        }
      } else if (
        verifiedFiles &&
        previous.applicationReturn?.current?.serial === this.receipt.expectedSerial &&
        previous.installationStatus === "installed; release readback verified; same unit returned in application mode"
      ) {
        this.receipt = previous;
        this.prepared = true;
        this.complete = true;
        this.phase = "Thaw installed";
        this.instruction = "Thaw is installed";
        this.detail =
          "The installed release files were verified and this Nest restarted. Existing Nest settings were retained. This local trial did not configure a Home Assistant connection or Plumage cards.";
        this.emit();
        return;
      }
      if (
        sameAttempt &&
        (previous.error ||
          previous.deviceWritesStarted ||
          previous.recoveryTransferStarted ||
          previous.ramBootStarted ||
          (previous.newRunReset?.requestStarted && !previous.newRunReset.applicationReturnVerified))
      ) {
        this.receipt = previous;
        this.stopped = true;
        this.phase = "An installation attempt is already recorded";
        this.instruction = "A previous attempt was found";
        this.detail =
          "Keep the thermostat connected. Open Advanced diagnostics to review the saved result. This page will not repeat a previous transfer or installation.";
        if (previous.error) this.showFailure(previous.error);
        this.emit();
        return;
      }
      if (sameAttempt && previous.newRunReset?.applicationReturnVerified) this.receipt = previous;
      await this.prepareFiles();
      this.phase = "Ready to install";
      this.instruction = "Ready to set up your Nest";
      this.detail = "Select Install Thaw to begin. Keep the USB cable connected.";
      await this.tick();
    } catch (error) {
      await this.stop(error, "Prepare installer");
    }
    this.emit();
  }
  // Called directly by the one primary button. Do not add an await before a
  // browser request: Chromium requires the original user activation.
  primary() {
    if (this.busy || this.stopped || this.complete || !this.prepared) return Promise.resolve();
    if (this.targetConfirmationPending) return this.confirmTarget();
    if (this.deps.portable && !this.authorized) {
      const preparation = this.resetReadiness();
      if (preparation.stage === "restart") return Promise.resolve();
      if (preparation.stage === "select-drive") return this.chooseResetDirectory();
      if (preparation.stage === "confirm-reset") return this.confirmUsbReset();
      if (preparation.stage === "eject") {
        this.factoryReset.safeEjectUserConfirmed = true;
        this.factoryReset.initialSetupUserConfirmed = true;
        this.factoryReset.resetCompleted = true;
        this.factoryReset.identityConfirmedAfterReset = false;
        this.applicationStartVerified = false;
        this.targetSelected = false;
        this.showResetPreparation();
        this.emit();
        return Promise.resolve();
      }
      if (preparation.stage === "reset" || preparation.stage === "wifi") {
        if (preparation.stage === "reset") {
          this.factoryReset.resetCompleted = true;
          this.factoryReset.identityConfirmedAfterReset = false;
          this.applicationStartVerified = false;
          this.targetSelected = false;
        } else if (preparation.stage === "wifi") this.factoryReset.wifiConnected = true;
        this.showResetPreparation();
        this.emit();
        return Promise.resolve();
      }
    }
    if (this.newRunReset) return this.pendingPermission ? this.requestPendingPermission() : Promise.resolve();
    const starting = !this.authorized;
    if (starting && this.manifest.requiresApplicationStart === true) {
      if (!this.applicationStartVerified || this.mode() !== "application") return Promise.resolve();
      return this.startFromApplication();
    }
    if (starting) {
      this.authorized = true;
      this.receipt.installationStatus = "starting";
    }
    if (this.pendingPermission) return this.requestPendingPermission();
    return starting ? this.start() : Promise.resolve();
  }
  setFactoryReset(requested) {
    if (this.authorized || this.busy || this.steps.loadStarted || this.receipt.deviceWritesStarted) return;
    if (requested && this.manifest?.capabilities?.factoryReset !== true) return;
    if (requested && this.deps.resetDirectorySupported === false) return;
    this.factoryReset = {
      method: this.manifest.capabilities.factoryResetMethod || "native-settings-reset-all",
      requested: requested === true,
      autoContinue: this.manifest.capabilities.factoryResetMethod === "google-usb-file",
      resetCompleted: false,
      wifiConnected: false,
      identityConfirmedAfterReset: false,
    };
    this.resetDirectory = null;
    this.resetTarget = null;
    this.showResetPreparation();
    this.emit();
  }
  showResetPreparation() {
    const preparation = this.resetReadiness();
    if (preparation.requested && !preparation.complete) {
      this.phase = "Prepare your Nest";
      this.instruction = preparation.title;
      this.detail = preparation.detail;
    }
  }
  chooseResetDirectory() {
    // The picker must run directly in the user's button gesture.
    let selected;
    try {
      selected = this.deps.requestResetDirectory();
    } catch (error) {
      this.detail = error.message;
      this.emit();
      return Promise.resolve();
    }
    return this.acceptResetDirectory(selected);
  }
  async acceptResetDirectory(selected) {
    this.busy = true;
    this.phase = "Identify the Nest drive";
    this.instruction = "Checking your Nest";
    this.detail = "Reading only the drive’s thermostat model and serial. No reset file has been written.";
    this.emit();
    try {
      const directory = await selected;
      const identity = await (this.deps.identifyResetDirectory || identifyNestDirectory)(directory);
      requireCheck(
        !this.receipt.expectedSerial || this.receipt.expectedSerial === identity.serial,
        "The chosen drive belongs to a different Nest. Choose this installation’s Nest drive.",
      );
      this.resetDirectory = directory;
      this.resetTarget = identity;
      this.showResetPreparation();
    } catch (error) {
      this.resetDirectory = null;
      this.resetTarget = null;
      this.showResetPreparation();
      this.detail = `${error.name === "AbortError" ? "No thermostat was selected." : error.message} Select Allow access to thermostat to try again. Nothing was written.`;
    } finally {
      this.busy = false;
      this.emit();
    }
  }
  async confirmUsbReset() {
    if (!this.resetDirectory || !this.resetTarget || this.factoryReset.requestFileVerified) return;
    const { serial, model } = this.resetTarget;
    await this.operation("Send Google’s USB reset request", async () => {
      requireCheck(
        this.manifest.capabilities.factoryResetMethod === "google-usb-file" && this.files.factoryReset,
        "This signed installer does not provide Google’s verified USB reset file.",
      );
      const manifest = await this.deps.bindSerial(serial);
      requireCheck(manifest.expectedSerial === serial, "Plumage did not bind the selected Nest.");
      this.acceptManifest(manifest);
      this.receipt.expectedSerial = serial;
      this.receipt.attemptId = manifest.attemptId;
      this.instruction = "Sending the reset request";
      this.detail = "Keep USB connected while Google’s reset file is copied and read back.";
      this.emit();
      const result = await (this.deps.stageReset || stageGoogleReset)(this.resetDirectory, {
        serial,
        model,
        asset: this.files.factoryReset,
        sha256: this.deps.sha256,
        beforeWrite: async () => {
          this.receipt.deviceWritesStarted = true;
          this.receipt.factoryReset = {
            method: "google-usb-file",
            serial,
            requestStarted: true,
            resetDataErasureVerified: false,
          };
          const acknowledged = await this.deps.resetStarted({
            serial,
            method: "google-usb-file",
            attemptId: this.receipt.attemptId,
          });
          requireCheck(
            acknowledged?.resetStarted === true &&
              acknowledged.serial === serial &&
              acknowledged.attemptId === this.receipt.attemptId &&
              acknowledged.method === "google-usb-file",
            "Plumage did not acknowledge this Nest’s reset attempt. Nothing will be copied.",
          );
          await this.save();
        },
      });
      requireCheck(
        result.requestStaged === true && result.readbackVerified === true,
        "The USB reset file did not verify.",
      );
      this.factoryReset.requestFileVerified = true;
      const current = await this.deps.getGuard();
      this.resetWatch = {
        startedAt: Date.now(),
        usbGone: false,
        storageGone: false,
        afterSequence: Math.max(0, ...(current.applicationConnectionEvents || []).map((event) => event.sequence)),
      };
      this.receipt.factoryReset = { ...this.receipt.factoryReset, ...result, requestFileVerified: true };
      this.receipt.factoryReset.installAfterRestartRequested = this.factoryReset.autoContinue === true;
      this.log(
        "Google’s USB reset file was transferred and read back. Safe-eject and native reset completion are still required.",
      );
      this.showResetPreparation();
    });
  }
  async observeResetRestart() {
    if (
      !this.resetWatch ||
      !this.factoryReset.autoContinue ||
      !this.factoryReset.requestFileVerified ||
      this.factoryReset.restartObserved
    )
      return;
    const watch = this.resetWatch;
    let source = null;
    for (const event of this.evidence?.applicationConnectionEvents || []) {
      if (event.sequence <= watch.afterSequence || event.serial !== this.receipt.expectedSerial) continue;
      watch.afterSequence = event.sequence;
      if (event.type === "disconnect") watch.usbGone = true;
      if (event.type === "connect" && watch.usbGone) source = "usb-descriptor";
    }
    if (!source) {
      try {
        const identity = await (this.deps.identifyResetDirectory || identifyNestDirectory)(this.resetDirectory);
        requireCheck(
          identity.serial === this.receipt.expectedSerial && identity.model === this.resetTarget.model,
          "A different thermostat appeared. Reconnect the Nest selected for this installation.",
        );
        if (watch.storageGone) source = "usb-storage";
      } catch (error) {
        if (error.name === "NotFoundError") watch.storageGone = true;
        else if (!["NotAllowedError", "NotReadableError", "SecurityError"].includes(error.name)) throw error;
      }
    }
    if (!source) return;
    this.factoryReset.restartObserved = true;
    this.factoryReset.restartIdentitySource = source;
    this.factoryReset.resetCompleted = true;
    this.receipt.factoryReset = {
      ...this.receipt.factoryReset,
      restartObserved: true,
      restartIdentitySource: source,
      restartObservedAt: this.now(),
      networkSetupDeferred: true,
      resetDataErasureVerified: false,
    };
    this.receipt.installationStatus = "continuing installation after observed Nest restart";
    this.log("The same Nest disconnected and returned. Continuing the requested Thaw installation automatically.");
    try {
      await this.save();
      this.authorized = true;
    } catch (error) {
      await this.stop(error, "Record observed reset return");
    }
  }
  requestPendingPermission() {
    const permission = this.pendingPermission;
    this.instruction = "Allow your browser to connect";
    this.detail = `Select ${this.deps.portable ? "Connect Nest" : "Allow connection"}. In the browser window, select the connected device and choose Connect.`;
    this.emit();
    let selected;
    try {
      selected = this.deps.requestPermission(permission.kind, permission.ids);
    } catch (error) {
      return this.permissionFailure(error);
    }
    return this.acceptPermission(permission, selected);
  }
  async startFromApplication() {
    this.busy = true;
    this.emit();
    try {
      await this.checkedGuard("application");
      this.authorized = true;
      this.receipt.installationStatus = "starting";
      await this.save();
    } catch (error) {
      await this.stop(error, "Confirm thermostat before installation");
    } finally {
      this.busy = false;
      this.emit();
    }
    if (!this.stopped) await this.tick();
  }
  async startOver() {
    if (!this.view().canStartOver) return;
    const previousAttemptId = this.receipt.attemptId || this.manifest?.attemptId;
    const expectedSerial = this.receipt.expectedSerial;
    this.busy = true;
    this.emit();
    try {
      const manifest = await this.deps.newAttempt(previousAttemptId);
      requireCheck(
        manifest.expectedSerial === expectedSerial &&
          (this.deps.portable
            ? manifest.requiresApplicationStart !== true
            : manifest.requiresApplicationStart === true) &&
          typeof manifest.attemptId === "string" &&
          manifest.attemptId !== previousAttemptId,
        "The new installation attempt did not identify the same thermostat and a fresh run.",
      );
      this.reset();
      await this.initialize(manifest);
      if (!this.stopped && this.deps.portable) {
        this.portableRetry = true;
        this.phase = "Step 1 · Prepare";
        this.instruction = "Prepare your Nest";
        this.detail =
          "To start from the beginning, follow the restart steps below, then select Start setup. The wizard will require a fresh USB download state and verify the same Nest’s serial before installing.";
      } else if (!this.stopped && this.mode() === "download") {
        this.newRunReset = { requestStarted: false };
        await this.advanceNewRunReset();
      }
    } catch (error) {
      this.detail = `A new installation attempt could not be started: ${error.message || String(error)} The saved attempt has not been resumed.`;
      this.emit();
    } finally {
      this.busy = false;
      this.emit();
    }
  }
  async advanceNewRunReset() {
    const reset = this.newRunReset;
    if (!reset || this.stopped) return;
    this.phase = "Restarting your thermostat";
    this.instruction = "Restarting your thermostat";
    if (!reset.requestStarted) {
      if (this.mode() !== "download") {
        await this.stop(
          new Error(
            "The thermostat connection changed before its restart could be requested. No installation was started.",
          ),
          "Restart thermostat for new run",
        );
        return;
      }
      const device = await this.handle("new-run-reset", "hid", IDS.download, "download");
      if (!device) {
        this.instruction = "Allow a connection to restart your thermostat";
        this.detail =
          "Select Allow connection and choose the connected thermostat. We’ll request its normal restart, then return to the beginning. Thaw will not be installed until you select Install Thaw.";
        this.emit();
        return;
      }
      await this.operation("Restart thermostat for new run", async () => {
        const evidence = await this.checkedGuard("download");
        requireCheck(
          typeof evidence.current.connectionId === "string" && evidence.current.connectionId.length > 0,
          "The thermostat’s USB connection identity is missing. Its restart was not requested and no installation was started.",
        );
        reset.requestStarted = true;
        reset.sourceConnectionId = evidence.current.connectionId;
        reset.startedAtMs = Date.now();
        this.receipt.newRunReset = {
          requestStarted: true,
          at: this.now(),
          sourceConnectionId: reset.sourceConnectionId,
        };
        await this.save();
        const result = await this.deps.resetThermostatForNewRun(device, { log: (message) => this.log(message) });
        requireCheck(
          result?.resetRequested === true && result.nandWritten === false,
          "The thermostat’s normal restart request was not confirmed. No installation was started.",
        );
        reset.requestSucceeded = true;
        if (result.disconnectObserved === true) reset.observedDisconnect = true;
        this.receipt.newRunReset.requestSucceeded = true;
        this.receipt.newRunReset.result = result;
        this.detail =
          "The restart was requested. Waiting for the same thermostat to reconnect in its normal Nest software. Installation has not started.";
        await this.save();
      });
      return;
    }
    if (!reset.requestSucceeded) return;
    const current = this.evidence?.current;
    if (this.evidence && !current) reset.observedDisconnect = true;
    if (current?.connectionId && current.connectionId !== reset.sourceConnectionId)
      reset.observedConnectionChange = true;
    if ((reset.observedDisconnect || reset.observedConnectionChange) && this.mode() === "application") {
      const evidence = await this.checkedGuard("application");
      this.receipt.newRunReset.observedDisconnect = Boolean(reset.observedDisconnect);
      this.receipt.newRunReset.observedConnectionChange = Boolean(reset.observedConnectionChange);
      this.receipt.newRunReset.applicationReturnVerified = true;
      this.receipt.newRunReset.applicationReturn = { at: this.now(), current: evidence.current };
      this.newRunReset = null;
      this.pendingPermission = null;
      this.applicationStartVerified = true;
      this.phase = "Set up your Nest";
      this.instruction = "Ready to set up your Nest";
      this.detail =
        "The same thermostat has returned to its normal Nest software. Select Install Thaw to begin a new installation from the start.";
      await this.save();
    } else if (Date.now() - reset.startedAtMs > 120000) {
      await this.stop(
        new Error(
          "The thermostat did not reconnect in its normal Nest software after the restart request. The installer remains stopped; no installation was started.",
        ),
        "Wait for thermostat restart",
      );
    } else {
      this.detail =
        "Waiting for the same thermostat to reconnect in its normal Nest software. Installation has not started.";
      this.emit();
    }
  }
  async prepareFiles() {
    this.phase = "Preparing installation";
    this.instruction = "Getting ready";
    this.detail = "Checking Thaw’s signed release and the installation files for your thermostat.";
    this.emit();
    requireCheck(
      this.manifest.preserveRootHashBeforeApply === true,
      "The prepared trial does not preserve existing root credentials.",
    );
    const names = ["official", "recovery", "initramfs", "bundle"];
    if (this.manifest.capabilities?.factoryResetMethod === "google-usb-file") names.push("factoryReset");
    for (const name of names) {
      const entry = this.manifest.files[name];
      requireCheck(
        entry && Number.isInteger(entry.size) && entry.size > 0,
        "Prepared installation file metadata is incomplete.",
      );
      const data = new Uint8Array(await this.deps.getAsset(name));
      requireCheck(
        data.length === entry.size && (await this.deps.sha256(data)) === entry.sha256,
        `${name} installation file did not verify.`,
      );
      this.files[name] = data;
    }
    const signed = await this.deps.verifyRelease(this.files.bundle, this.release);
    const daemonSha256 = signed.files?.["assets/nestlocal"]?.sha256;
    requireCheck(
      signed.version === this.release.version &&
        signed.device === this.release.device &&
        /^[a-f0-9]{64}$/.test(daemonSha256 || "") &&
        daemonSha256 === this.release.daemonSha256,
      "The signed firmware does not match the selected release and daemon.",
    );
    this.daemonSha256 = daemonSha256;
    if (this.manifest.firmwareRelease) {
      requireCheck(
        /^[a-f0-9]{64}$/.test(this.manifest.initramfsEmbeddedBundleSha256 || ""),
        "The signed startup template does not identify its embedded firmware bundle.",
      );
      this.files.initramfs = await (this.deps.prepareFirmwareInitramfs || prepareFirmwareInitramfs)(
        this.files.initramfs,
        this.files.bundle,
        { embeddedBundleSha256: this.manifest.initramfsEmbeddedBundleSha256, sha256: this.deps.sha256 },
      );
      this.receipt.preparedInitramfs = {
        size: this.files.initramfs.byteLength,
        sha256: await this.deps.sha256(this.files.initramfs),
        bundleSha256: this.release.sha256,
      };
    }
    this.receipt.signedRelease = {
      version: signed.version,
      device: signed.device,
      verifiedFiles: Object.keys(signed.files).length,
      archiveSha256: this.release.sha256,
    };
    this.receipt.trialConfiguration = this.manifest.trialConfiguration;
    this.prepared = true;
    this.log("Installation files and signed release verified.");
  }
  async start() {
    try {
      await this.save();
    } catch (error) {
      await this.stop(error, "Record installation start");
      return;
    }
    if (!this.stopped) await this.tick();
  }
  async checkedGuard(mode) {
    const evidence = await this.deps.getGuard();
    requireCheck(
      detectedMode(evidence, this.receipt.expectedSerial) === mode,
      "The intended thermostat is no longer connected in the required installation state. No operation will be replayed.",
    );
    requireCheck(
      !(evidence.externalSerialUsers || []).length,
      "Another application is using the thermostat’s serial connection. Close that application before continuing.",
    );
    this.evidence = evidence;
    return evidence;
  }
  async save() {
    await this.deps.saveReceipt(this.receipt);
    this.emit();
  }
  showFailure(error) {
    const reason = error.reason || error.message || String(error);
    const legacyDcdRestart =
      /^SDP readback mismatch at 0x[0-9a-f]+\. Power-cycle the thermostat; the ROM applies only one DCD per power-on\.$/i.test(
        reason,
      );
    const needsFreshRestart =
      !this.receipt.deviceWritesStarted &&
      ((["THAW_DCD_RESTART_REQUIRED", "RESTART_REQUIRED"].includes(error.code) && error.nandWritten === false) ||
        legacyDcdRestart);
    this.phase = "Installation stopped";
    this.instruction = needsFreshRestart ? "The thermostat needs a fresh restart" : "Installation stopped";
    this.detail = needsFreshRestart
      ? "The temporary startup loader failed its memory check. Earlier setup state is still present. Thaw firmware has not been written. Select Start over to request the thermostat’s normal restart and return to the welcome screen. The next installation will check that the temporary setup state is fresh before sending files."
      : `${reason} Keep the thermostat connected. The installer will not repeat an uncertain transfer or installation.`;
  }
  async stop(error, stage) {
    this.stopped = true;
    this.pendingPermission = null;
    this.showFailure(error);
    this.receipt.error = { at: this.now(), stage: error.stage || stage, reason: error.message || String(error) };
    if (error.code !== undefined) this.receipt.error.code = error.code;
    if (error.nandWritten !== undefined) this.receipt.error.nandWritten = error.nandWritten;
    this.log(`Stopped: ${this.receipt.error.reason}`);
    try {
      if ((this.authorized || this.newRunReset) && (this.receipt.expectedSerial || this.deps.portable))
        await this.save();
    } catch {}
  }
  async operation(name, body) {
    if (this.busy || this.stopped) return;
    this.busy = true;
    this.operationStartedAt = Date.now();
    this.transferProgress = null;
    this.emit();
    try {
      await body();
      this.receipt.stages.push({ at: this.now(), name, completed: true });
      await this.save();
    } catch (error) {
      await this.stop(error, name);
    } finally {
      this.busy = false;
      this.operationStartedAt = null;
      this.transferProgress = null;
      this.emit();
    }
  }
  progress(event) {
    const labels = {
      "serial-open": "Opening the thermostat connection",
      "serial-dtr": "Establishing the thermostat connection",
      "recovery-console": "Waiting for the thermostat to respond",
      "recovery-usb-open": "Opening the file-transfer connection",
      "recovery-usb-claim": "Preparing to send installation files",
      "setup-transfer": "Sending installation files to the thermostat",
      "setup-verify-ram": "Checking the files received by the thermostat",
      "setup-boot": "Starting the setup environment",
      "setup-reconnect": "Waiting for the thermostat to reconnect",
      "install-engine": "Installing and checking Thaw",
      "install-result": "Checking the installation result",
    };
    const label = labels[event.stage] || event.label || "Preparing your thermostat";
    const measurable =
      Number.isFinite(event.transferred) &&
      Number.isFinite(event.total) &&
      event.total > 0 &&
      event.transferred >= 0 &&
      event.transferred <= event.total;
    this.transferProgress = {
      label,
      transferred: measurable ? event.transferred : null,
      total: measurable ? event.total : null,
    };
    if (measurable) {
      const percent = Math.round((100 * event.transferred) / event.total);
      this.detail = `${label}: ${percent}% (${(event.transferred / 1048576).toFixed(1)} of ${(event.total / 1048576).toFixed(1)} MB). Keep the USB cable connected.`;
    } else this.detail = `${label}. Keep the USB cable connected.`;
    this.emit();
  }
  async permissionFailure(error) {
    this.instruction = "Allow your browser to connect";
    this.detail = `No connection was selected. Select ${this.deps.portable ? "Connect Nest" : "Allow connection"} to try again, then select the connected device and choose Connect.`;
    this.log(`Browser connection was not selected: ${error.message || error}`);
    this.emit();
  }
  async acceptPermission(permission, selected) {
    this.busy = true;
    this.emit();
    try {
      const result = await selected;
      const handles = Array.isArray(result) ? result : [result];
      requireCheck(
        handles.length === 1 && matching(permission.kind, handles[0], permission.ids),
        "Choose exactly one matching thermostat connection.",
      );
      // Permission never establishes physical identity. Check the current
      // pinned-port evidence again before accepting the handle for use.
      await this.checkedGuard(permission.mode);
      this.handles.set(permission.key, handles[0]);
      this.pendingPermission = null;
      this.log("Browser connection permission received.");
      await this.save();
    } catch (error) {
      // No transfer has started here. Dismissed/denied selection alone is
      // retryable; actual transport and installation failures are not.
      if (!this.pendingPermission) await this.stop(error, "Record connection permission");
      else await this.permissionFailure(error);
    } finally {
      this.busy = false;
      this.emit();
    }
    if (!this.pendingPermission && !this.stopped) await this.tick();
  }
  async handle(key, kind, ids, mode) {
    if (this.handles.has(key)) return this.handles.get(key);
    let handles = [];
    try {
      handles = (await this.deps.granted(kind)).filter((item) => matching(kind, item, ids));
    } catch (error) {
      this.log(`Existing browser permission unavailable: ${error.message}`);
    }
    if (handles.length === 1) {
      this.handles.set(key, handles[0]);
      return handles[0];
    }
    this.pendingPermission = { key, kind, ids, mode };
    if (this.authorized) {
      this.instruction = "Allow your browser to connect";
      const purpose =
        {
          download: "start setup",
          "recovery-usb": "transfer installation files",
          "recovery-serial": "control setup",
          "setup-serial": "run the installation",
        }[key] || "continue setup";
      this.detail = `Your browser needs a connection to ${purpose}. Select ${this.deps.portable ? "Connect Nest" : "Allow connection"}, select the connected device, then choose Connect.`;
      if (this.deps.portable && key === "download")
        this.detail =
          "Keep USB connected. Press the display centre inward for about 10 seconds and release when it goes dark. Then select Connect Nest and choose the USB download device in your browser.";
    }
    this.emit();
    return null;
  }
  async tick() {
    if (this.complete || this.stopped || !this.manifest) return;
    if (this.polling) {
      this.emit();
      return;
    }
    this.polling = true;
    try {
      this.evidence = await this.deps.getGuard();
      if (!this.authorized && !this.newRunReset && this.mode() === "application") this.applicationStartVerified = true;
      this.emit();
      if (!this.busy && this.prepared) {
        await this.observeResetRestart();
        if (this.stopped) return;
        if (this.newRunReset) await this.advanceNewRunReset();
        else if (this.enrollmentPending) await this.checkEnrollment();
        else if (this.authorized) {
          if (this.deps.portable && this.mode() === "waiting") await this.portablePermission();
          else await this.advance();
        } else if (this.deps.portable && this.needsResetPreparation()) this.showResetPreparation();
        else if (this.deps.portable) {
          this.phase = "Step 1 · Prepare";
          this.instruction = "Prepare your Nest";
          this.detail = `Setup will install Thaw ${this.release.version}. Follow these steps and keep this page open throughout setup.`;
        } else if (this.manifest.requiresApplicationStart === true) {
          this.phase = "Set up your Nest";
          if (this.applicationStartVerified && this.mode() === "application") {
            this.instruction = "Ready to set up your Nest";
            this.detail =
              "The same thermostat is connected in its normal Nest software. Select Install Thaw to begin a new installation from the start.";
          } else {
            this.instruction = "Welcome to Thaw";
            this.detail =
              "Start with your thermostat’s normal Nest screen. Follow the steps below; Install Thaw will become available when the thermostat reconnects and its identity is confirmed.";
          }
        } else await this.preflightPermission();
      }
    } catch (error) {
      // A read-only polling failure never triggers USB writes or retries.
      this.evidence = null;
      if (!this.busy) {
        this.instruction = "Waiting for the connection";
        this.detail =
          "Keep the thermostat and USB cable connected. We’ll continue when the installer connection returns.";
      }
      this.log(`Connection check unavailable: ${error.message}`);
    } finally {
      this.polling = false;
      this.emit();
    }
  }
  async portablePermission() {
    if (this.pendingPermission) return;
    // A browser cannot enumerate ungranted interfaces. Request the next
    // expected connection without claiming it has already been detected.
    if (!this.steps.loadStarted) await this.handle("download", "hid", IDS.download, "download");
    else if (this.steps.loadComplete && !this.steps.bootStarted) {
      if (await this.handle("recovery-usb", "usb", IDS.recovery, "recovery"))
        await this.handle("recovery-serial", "serial", IDS.recovery, "recovery");
    } else if (this.steps.bootComplete && !this.steps.applyStarted)
      await this.handle("setup-serial", "serial", IDS.setup, "setup");
  }
  async checkEnrollment() {
    const status = await this.deps.enrollment();
    if (status.status === "complete") {
      requireCheck(
        typeof status.entryId === "string" && status.entryId.length > 0,
        "Plumage did not confirm the installed Nest’s integration entry.",
      );
      this.receipt.enrollment = { status: "complete", entryId: status.entryId, at: this.now() };
      this.receipt.installationStatus = "installed and enrolled in Plumage after fresh device reports";
      this.showEnrolled(status);
      await this.save();
    } else {
      this.phase = "Connecting to Home Assistant";
      this.instruction = "Waiting for your Nest to connect";
      this.detail = this.factoryReset.requested
        ? "Thaw is installed and its files were verified. Finish the setup on the Nest and connect it to your Wi-Fi. This page will add it to Plumage automatically when its fresh report arrives. Keep this page open."
        : "Thaw’s installed files were verified. Waiting for a fresh report from this Nest before adding it to Plumage. Make sure it is connected to your Wi-Fi; installation will not be repeated.";
      this.emit();
    }
  }
  showEnrolled(status) {
    this.complete = true;
    this.enrollmentPending = false;
    this.phase = "Ready in Plumage";
    this.instruction = "Your Nest is ready";
    this.detail =
      "Thaw is installed and this Nest has reported back to Home Assistant. It has been added to Plumage. You can disconnect the USB cable and choose its cards in Plumage.";
    this.panelUrl = status.panelUrl || null;
  }
  async preflightPermission() {
    const mode = this.mode();
    if (this.pendingPermission && this.pendingPermission.mode !== mode) this.pendingPermission = null;
    if (mode === "download") await this.handle("download", "hid", IDS.download, mode);
    if (mode === "recovery") {
      if (await this.handle("recovery-usb", "usb", IDS.recovery, mode))
        await this.handle("recovery-serial", "serial", IDS.recovery, mode);
    }
    // An initramfs found before this page's own boot is not resumed.
  }
  async advance() {
    const mode = this.mode();
    if (mode === "waiting") return;
    if (this.pendingPermission && this.pendingPermission.mode !== mode) this.pendingPermission = null;
    if (mode === "application") {
      if (this.steps.handoverComplete) {
        await this.operation("Verify thermostat returned", async () => {
          const evidence = await this.checkedGuard("application");
          this.receipt.applicationReturn = { at: this.now(), ...evidence };
          this.receipt.installationStatus =
            "installed; release readback verified; same unit returned in application mode";
          this.receipt.runtimeLimitation =
            "No post-boot daemon PID or MQTT report asserted. Trial MQTT is intentionally offline; persistent USB shell is disabled.";
          this.complete = true;
          this.phase = "Thaw installed";
          this.instruction = "Thaw is installed";
          this.detail =
            "The installation was checked and your thermostat has started again. You can disconnect its USB cable.";
        });
      } else if (this.steps.loadStarted || this.steps.bootStarted || this.steps.applyStarted) {
        await this.stop(
          new Error("The thermostat returned to its normal software before installation completed."),
          "Unexpected restart",
        );
      } else {
        this.phase = "Connect the thermostat for installation";
        this.instruction = "Press and hold the display";
        this.detail =
          "With the USB cable connected, press the centre inward for about 10 seconds. Release when the screen goes dark. This page will confirm when it is ready.";
      }
      return;
    }
    if (mode === "download" && !this.steps.loadStarted) {
      const device = await this.handle("download", "hid", IDS.download, "download");
      if (!device) return;
      await this.operation("Connect the thermostat", async () => {
        this.steps.loadStarted = true;
        this.phase = "Connecting thermostat";
        this.instruction = "Preparing your thermostat";
        this.detail = "Keep the USB cable connected. The installer will continue automatically.";
        this.emit();
        this.receipt.downloadModeGuard = await this.checkedGuard("download");
        this.receipt.recoveryTransferStarted = true;
        await this.save();
        this.receipt.recoveryLoad = await this.deps.loadRecovery(device, this.files.official, this.files.recovery, {
          log: (message) => this.log(message),
          onProgress: (event) => this.progress(event),
          requireFreshDcd: this.deps.portable || this.manifest.requiresApplicationStart === true,
          expectedRecoverySha256: this.manifest.files.recovery.sha256,
        });
        this.steps.loadComplete = true;
        this.instruction = "Preparing your thermostat";
        this.detail = "Your thermostat is reconnecting. Keep the USB cable connected; we’ll continue automatically.";
      });
      return;
    }
    if (mode === "recovery" && !this.steps.bootStarted) {
      const device = await this.handle("recovery-usb", "usb", IDS.recovery, "recovery");
      if (!device) return;
      const port = await this.handle("recovery-serial", "serial", IDS.recovery, "recovery");
      if (!port) return;
      await this.operation("Prepare the thermostat", async () => {
        this.steps.bootStarted = true;
        this.phase = "Preparing thermostat";
        this.instruction = "Preparing your thermostat";
        this.detail = "Keep the USB cable connected while we prepare the installation.";
        this.emit();
        await this.checkedGuard("recovery");
        this.receipt.recoveryConnectionStarted = true;
        await this.save();
        const recovery = await this.deps.connectRecovery(device, port, {
          log: (message) => this.log(message),
          progress: (event) => this.progress(event),
        });
        let retainedForConfirmation = false;
        try {
          const info = await recovery.session.inspect();
          this.receipt.stockSlot = { slot: info.slot, firmware: info.firmware };
          this.receipt.environmentSerial = recovery.session.serialEvidence(this.receipt.expectedSerial);
          if (this.deps.portable && !this.receipt.expectedSerial) {
            requireCheck(
              /^[A-Za-z0-9_-]{8,64}$/.test(this.receipt.environmentSerial.serial || ""),
              "The recovery environment did not report a usable Nest serial. No installation was started.",
            );
            this.pendingRecovery = recovery;
            this.targetConfirmationPending = this.receipt.environmentSerial.serial;
            retainedForConfirmation = true;
            this.phase = "Confirm your Nest";
            this.instruction = "Use this Nest?";
            this.detail = `The connected thermostat reports serial ${this.targetConfirmationPending}. Select Use this Nest to install Thaw on this device and add it to Plumage.`;
            return;
          }
          if (this.deps.portable) {
            requireCheck(
              this.receipt.environmentSerial.matched === true,
              "The recovery environment did not report this Nest’s serial number. Installation has stopped.",
            );
            this.acceptManifest(await this.deps.bindSerial(this.receipt.expectedSerial));
            this.targetSelected = true;
            this.factoryReset.identityConfirmedAfterReset = this.factoryReset.requested;
          }
          await this.checkedGuard("recovery");
          this.receipt.ramBootStarted = true;
          await this.save();
          this.receipt.ramBoot = await recovery.session.stageAndBoot(
            this.files.initramfs,
            this.deps.portable
              ? { expectedSerial: this.receipt.expectedSerial, installSession: this.installSession }
              : {},
          );
          this.steps.bootComplete = true;
        } finally {
          if (!retainedForConfirmation) await recovery.close().catch(() => {});
        }
        this.instruction = "Preparing your thermostat";
        this.detail = "Your thermostat is reconnecting. Keep the USB cable connected; we’ll continue automatically.";
      });
      return;
    }
    if (mode === "setup" && !this.steps.applyStarted) {
      if (!this.steps.bootComplete) {
        await this.stop(
          new Error(
            "An unfinished setup session was found. Its prior write state is unknown; installation will not be replayed.",
          ),
          "Unfinished setup",
        );
        return;
      }
      const port = await this.handle("setup-serial", "serial", IDS.setup, "setup");
      if (!port) return;
      await this.operation("Install Thaw", async () => {
        this.phase = "Installing Thaw";
        this.instruction = "Installing Thaw";
        this.detail = "Keep the USB cable connected while we install and check Thaw.";
        this.emit();
        await this.checkedGuard("setup");
        const setup = await this.deps.connectSetup(port, {
          log: (message) => this.log(message),
          progress: (event) => this.progress(event),
        });
        try {
          await this.install(setup.shell);
          if (this.deps.portable) {
            await this.deps.installed({
              serial: this.receipt.expectedSerial,
              version: this.release.version,
              daemonSha256: this.daemonSha256,
              bootId: this.receipt.bootId,
            });
          }
          this.steps.handoverStarted = true;
          await this.checkedGuard("setup");
          this.phase = "Starting thermostat";
          this.instruction = "Starting your thermostat";
          this.detail =
            "Installation was checked. Keep the USB cable connected while your thermostat starts; this can take a few minutes.";
          this.emit();
          await setup.shell.handOver();
          this.steps.handoverComplete = true;
          if (this.deps.portable) {
            this.enrollmentPending = true;
            this.instruction = "Waiting for your Nest to connect";
            this.detail =
              "Thaw’s installed files were verified. Waiting for this Nest to report back to Home Assistant before adding it to Plumage.";
          }
        } finally {
          await setup.close().catch(() => {});
        }
      });
    }
  }
  async confirmTarget() {
    if (!this.targetConfirmationPending || !this.pendingRecovery || this.busy || this.stopped) return;
    const serial = this.targetConfirmationPending;
    const recovery = this.pendingRecovery;
    await this.operation("Prepare the confirmed Nest", async () => {
      try {
        const manifest = await this.deps.bindSerial(serial);
        requireCheck(manifest.expectedSerial === serial, "Plumage did not bind the confirmed Nest.");
        this.acceptManifest(manifest);
        this.receipt.expectedSerial = serial;
        this.receipt.attemptId = manifest.attemptId;
        this.receipt.environmentSerial = recovery.session.serialEvidence(serial);
        requireCheck(
          this.receipt.environmentSerial.matched === true,
          "The recovery serial no longer matches the confirmed Nest.",
        );
        this.targetSelected = true;
        this.factoryReset.identityConfirmedAfterReset = this.factoryReset.requested;
        this.targetConfirmationPending = null;
        await this.checkedGuard("recovery");
        this.receipt.ramBootStarted = true;
        await this.save();
        this.receipt.ramBoot = await recovery.session.stageAndBoot(this.files.initramfs, {
          expectedSerial: serial,
          installSession: this.installSession,
        });
        this.steps.bootComplete = true;
        this.instruction = "Preparing your thermostat";
        this.detail = "Your thermostat is reconnecting. Keep USB connected; the wizard will continue automatically.";
      } finally {
        this.pendingRecovery = null;
        await recovery.close().catch(() => {});
      }
    });
  }
  async install(shell) {
    this.receipt.preApplyGuard = await this.checkedGuard("setup");
    let options;
    if (this.deps.portable) {
      const cmdline = await shell.run("cat /proc/cmdline");
      const field = (key) =>
        cmdline
          .trim()
          .split(/\s+/)
          .find((value) => value.startsWith(`${key}=`))
          ?.slice(key.length + 1);
      requireCheck(
        field("unfr0zen.expected_serial") === this.receipt.expectedSerial &&
          field("unfr0zen.install_session") === this.installSession,
        "The setup connection does not belong to this Nest and installation session. No installation was started.",
      );
      this.receipt.setupIdentity = { serial: this.receipt.expectedSerial, ramSessionMatched: true };
      const bootId = (await shell.run("cat /proc/sys/kernel/random/boot_id")).trim();
      requireCheck(
        /^[a-f0-9]{8}-[a-f0-9]{4}-[a-f0-9]{4}-[a-f0-9]{4}-[a-f0-9]{12}$/i.test(bootId),
        "The setup kernel did not report a valid boot identity.",
      );
      this.receipt.bootId = bootId;
      const preparation = this.resetReadiness();
      requireCheck(preparation.complete, "Waiting for the selected reset and same-Nest return before installing.");
      this.receipt.factoryReset = { ...this.receipt.factoryReset, ...preparation.evidence };
      const configuration = await this.deps.getConfiguration({
        factoryReset: this.factoryReset.requested,
        factoryResetConfirmed:
          preparation.evidence.nativeResetUserConfirmed === true ||
          preparation.evidence.initialSetupUserConfirmed === true,
        resetEvidence: preparation.evidence,
      });
      requireCheck(
        configuration.options &&
          configuration.options.version === this.release.version &&
          !Object.hasOwn(configuration.options, "root_hash"),
        "Plumage did not supply valid installation settings.",
      );
      options = { ...configuration.options };
      if (!this.factoryReset.requested) {
        const existing = privateJson(
          await shell.run(
            "if [ -f /mnt/etc/unfr0zen/options.json ]; then cat /mnt/etc/unfr0zen/options.json; else printf 'null'; fi",
            60000,
            { sensitive: true },
          ),
        );
        if (existing && typeof existing === "object")
          options = {
            ...existing,
            version: configuration.options.version,
            mqtt: {
              ...configuration.options.mqtt,
              entity_root: configuration.options.mqtt?.entity_root ?? existing.mqtt?.entity_root ?? null,
            },
            panel: true,
          };
      }
      delete options.root_hash;
    } else options = privateJson(await shell.run("cat /options.json", 60000, { sensitive: true }));
    requireCheck(
      !Object.hasOwn(options, "root_hash"),
      "Prepared settings unexpectedly contain replacement root credentials.",
    );
    const rootHash = (
      await shell.run(
        "awk -F: '$1 == \"root\" { print $2; found=1 } END { if (!found) exit 1 }' /mnt/etc/shadow",
        60000,
        { sensitive: true },
      )
    ).trim();
    requireCheck(
      rootHash.length <= 2048 && !/[:\r\n\0]/.test(rootHash),
      "Could not safely preserve the existing root credentials.",
    );
    options.root_hash = rootHash;
    const data = new TextEncoder().encode(JSON.stringify(options));
    const encoded = btoa(Array.from(data, (byte) => String.fromCharCode(byte)).join(""));
    await shell.run(`printf '%s' '${encoded}' | base64 -d > /options.json`, 60000, { sensitive: true });
    const echoed = privateJson(await shell.run("cat /options.json", 60000, { sensitive: true }));
    requireCheck(
      echoed.root_hash === rootHash && echoed.usb_shell === options.usb_shell && echoed.ssh === options.ssh,
      "RAM settings verification failed.",
    );
    this.receipt.rootCredentialsPreserved = true;
    this.receipt.preApplyGuard = await this.checkedGuard("setup");
    this.steps.applyStarted = true;
    this.receipt.deviceWritesStarted = true;
    this.receipt.installationStatus = "applying";
    await this.save();
    const applied = await shell.apply();
    this.receipt.applyResult = this.deps.portable
      ? { verified: true, changeCount: applied.result.changes.length }
      : applied.result;
    const readback = await shell.run(
      "mount -t ubifs -o ro ubi0:scratch /mnt/media/scratch && cat /mnt/etc/unfr0zen/version && sha256sum /mnt/media/scratch/.unfr0zen/bin/nestlocal; readback_rc=$?; umount /mnt/media/scratch && [ $readback_rc = 0 ]",
    );
    requireCheck(
      readback.replace(/\r\n/g, "\n").trim() ===
        `unfr0zen ${this.release.version}\n${this.daemonSha256}  /mnt/media/scratch/.unfr0zen/bin/nestlocal`,
      "Installed release readback does not match the verified release.",
    );
    const preserved = (
      await shell.run("awk -F: '$1 == \"root\" { print $2 }' /mnt/etc/shadow", 60000, { sensitive: true })
    ).trim();
    requireCheck(preserved === rootHash, "Existing root credentials were not preserved.");
    this.steps.applyComplete = true;
    this.receipt.flashReadback = {
      version: this.release.version,
      daemonSha256: this.daemonSha256,
      rootCredentialsPreserved: true,
    };
    this.receipt.installationStatus = "installed; flash readback verified; application boot pending";
    await this.save();
  }
}

function browserDependencies(render) {
  const read = async (path) => {
    const response = await fetch(path, { cache: "no-store" });
    requireCheck(response.ok, `Local installer request failed (${response.status}).`);
    return response;
  };
  return {
    browser: navigator.userAgent,
    render,
    sha256,
    verifyRelease,
    getManifest: async () => (await read("/manifest.json")).json(),
    getPreviousReceipt: async () => {
      const response = await fetch("/receipt", { cache: "no-store" });
      if (response.status === 404) return null;
      requireCheck(response.ok, "The previous installation receipt could not be read.");
      return response.json();
    },
    getGuard: async () => (await read("/guard")).json(),
    getAsset: async (name) => (await read(`/assets/${name}`)).arrayBuffer(),
    saveReceipt: async (receipt) => {
      const response = await fetch("/receipt", {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify(receipt),
      });
      requireCheck(response.ok, "The local installation receipt could not be saved.");
    },
    newAttempt: async (previousAttemptId) => {
      const response = await fetch("/new-attempt", {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({ previousAttemptId }),
      });
      requireCheck(response.ok, "The local installer could not create a fresh installation attempt.");
      return response.json();
    },
    granted: (kind) =>
      kind === "hid"
        ? navigator.hid.getDevices()
        : kind === "usb"
          ? navigator.usb.getDevices()
          : navigator.serial.getPorts(),
    requestPermission: (kind, ids) => {
      requireCheck(window.isSecureContext, "Open the local installer in a secure browser context.");
      if (kind === "hid") return navigator.hid.requestDevice({ filters: [ids] });
      if (kind === "usb") return navigator.usb.requestDevice({ filters: [ids] });
      return navigator.serial.requestPort({ filters: [serialIds(ids)] });
    },
    loadRecovery: loadOfficialRecovery,
    resetThermostatForNewRun,
    connectRecovery,
    connectSetup: connectInitramfs,
  };
}

if (typeof document !== "undefined") {
  const el = (id) => document.getElementById(id);
  const render = (view) => {
    el("primary").textContent = view.primaryText;
    el("primary").disabled = view.primaryDisabled;
    el("primary").hidden =
      view.primaryDisabled ||
      ![
        "Install Thaw",
        "Start setup",
        "Allow connection",
        "Connect Nest",
        "Reconnect Nest",
        "I reset this Nest",
        "Wi-Fi is connected",
        "Use this Nest",
        "Choose Nest drive",
        "Allow access to thermostat",
        "Reset and install Thaw",
        "Reset this Nest",
        "Nest has restarted",
      ].includes(view.primaryText);
    el("start-over").hidden = !view.canStartOver;
    el("start-over").disabled = !view.canStartOver;
    const permissionHelp = el("permission-help");
    if (permissionHelp) permissionHelp.hidden = !["Allow connection", "Connect Nest"].includes(view.primaryText);
    el("reset-choice").hidden = !view.showFactoryReset;
    el("factory-reset").checked = view.factoryReset.requested;
    el("factory-reset").disabled = view.busy || view.receipt.deviceWritesStarted || !view.resetDirectorySupported;
    el("reset-choice-note").textContent = view.resetDirectorySupported
      ? "Optional for a used thermostat. Your computer lists the thermostat connected by USB as ‘nest’. Allow access to that item when asked. The wizard sends the reset request after your confirmation and continues automatically when the same Nest returns."
      : "This browser currently does not provide the access needed to send a USB reset request to the thermostat. Installation without reset is available.";
    const resetGuide = el("factory-guide");
    resetGuide.hidden = !(view.showFactoryReset && view.resetPreparation.requested && !view.resetPreparation.complete);
    el("factory-steps").replaceChildren(
      ...(view.resetPreparation.steps || []).map((text) => {
        const item = document.createElement("li");
        item.textContent = text;
        return item;
      }),
    );
    el("reset-note").textContent =
      view.factoryReset.method === "google-usb-file"
        ? "Google’s supported USB reset requires safely ejecting the Nest drive. A local reset does not verify removal from a Google or Nest account."
        : `${FACTORY_RESET_GUIDE.lockNote} ${FACTORY_RESET_GUIDE.accountNote}`;
    const prompt = el("connection-prompt");
    el("connection-message").textContent = view.statusDetail;
    el("connection-image").hidden = !view.showHoldGuide;
    el("connect-device").disabled = view.busy;
    el("cancel-connect").disabled = view.busy;
    if (view.showPermissionPrompt && !prompt.open) prompt.showModal();
    else if (!view.showPermissionPrompt && prompt.open) prompt.close();
    el("stage").textContent = view.phase;
    el("instruction").textContent = view.instruction;
    el("mode-status").textContent = view.modeStatus;
    el("status-detail").textContent = view.statusDetail;
    const activity = el("activity");
    if (activity) {
      activity.hidden = !(view.busy || view.waitingForDevice);
      el("activity-text").textContent = view.waitingForRestart
        ? "Waiting for Nest to restart… Installation will continue automatically."
        : `${view.transferProgress?.label || view.phase} · ${view.elapsedSeconds}s elapsed`;
      const bar = el("transfer-progress");
      if (view.transferProgress?.total) {
        bar.max = view.transferProgress.total;
        bar.value = view.transferProgress.transferred;
      } else bar.removeAttribute("value");
    }
    el("device").textContent = view.targetSerial
      ? `Nest Learning Thermostat · ${view.targetSerial} · Thaw ${view.version}`
      : `Thaw ${view.version || "firmware"} · Your Nest’s serial will be confirmed during USB setup`;
    el("log").textContent = view.logs.join("\n");
    el("receipt").textContent = JSON.stringify(view.receipt, null, 2);
    const guide = el("hold-guide");
    if (guide) guide.hidden = !(view.showHoldGuide || view.showPreparation);
    const guideContainer = el("physical-guide");
    if (guideContainer) guideContainer.hidden = !(view.showHoldGuide || view.showPreparation);
    el("preparation-layout").hidden = !(view.showPreparation || view.showHoldGuide);
    el("preparation-layout").dataset.preparing = String(view.showPreparation);
    el("prepare-instructions").hidden = !view.showPreparation;
    el("guide-caption").textContent = view.showPreparation
      ? "With USB unplugged: hold the display centre for about 10 seconds, then release when it goes dark. Press once to start it, then connect USB after the normal Nest screen appears."
      : "Do this now: keep USB connected, hold the display centre for about 10 seconds, then release when it goes dark.";
    const restartGuide = el("initial-restart");
    if (restartGuide) restartGuide.hidden = !view.showInitialRestartGuide;
    const order = ["prepare", "connect", "install", "finish"];
    for (const item of el("progress").querySelectorAll("li[data-stage]")) {
      const index = order.indexOf(item.dataset.stage);
      item.dataset.state =
        view.complete || index < order.indexOf(view.progress)
          ? "complete"
          : item.dataset.stage === view.progress
            ? "current"
            : "waiting";
      if (item.dataset.state === "current") item.setAttribute("aria-current", "step");
      else item.removeAttribute("aria-current");
    }
  };
  const dependencies =
    window.parent !== window
      ? {
          ...hostedDependencies(render),
          sha256,
          verifyRelease,
          loadRecovery: loadOfficialRecovery,
          resetThermostatForNewRun,
          connectRecovery,
          connectSetup: connectInitramfs,
        }
      : browserDependencies(render);
  const wizard = new WizardController(dependencies);
  el("primary").onclick = () => wizard.primary();
  el("start-over").onclick = () => wizard.startOver();
  el("factory-reset").onchange = (event) => wizard.setFactoryReset(event.target.checked);
  el("connect-device").onclick = () => wizard.primary();
  el("cancel-connect").onclick = () =>
    wizard.stop(
      new Error("Connection selection was cancelled. No uncertain transfer will be repeated."),
      "Connection permission",
    );
  window.addEventListener("beforeunload", (event) => {
    if (wizard.receipt.deviceWritesStarted && !wizard.complete) {
      event.preventDefault();
      event.returnValue = "";
    }
  });
  await wizard.initialize();
  setInterval(() => wizard.tick(), 1000);
}
