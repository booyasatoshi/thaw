import { loadOfficialRecovery, resetThermostatForNewRun } from "./sdp.mjs";
import { connectRecovery, connectInitramfs, RECOVERY_USB, INITRAMFS_USB } from "./recovery.mjs";
import { RELEASE, releaseTarget, sha256, verifyRelease, requireCheck } from "./verify.mjs";
import { hostedDependencies } from "./host.mjs";
import { prepareFirmwareInitramfs } from "./initramfs.mjs";
import { inspectWifi, configureWifi, validateWifi } from "./wifi.mjs";

const IDS = Object.freeze({
  download: { vendorId: 0x15a2, productId: 0x0071 },
  recovery: RECOVERY_USB,
  setup: { vendorId: INITRAMFS_USB.usbVendorId, productId: INITRAMFS_USB.usbProductId },
});
const serialIds = (ids) => ({ usbVendorId: ids.vendorId, usbProductId: ids.productId });
const PERMISSION_LABEL = "Allow connection";
const DOWNLOAD_GUIDANCE =
  "Keep USB connected. Hold the display centre inward for about 10 seconds and release when it goes dark. Do not press it again. A dark screen is expected while waiting for USB setup.";
const RETRY_PREPARATION_GUIDANCE =
  "This stopped attempt needs a normal restart first: unplug USB, hold the display until it goes dark, release, then press once to start it. Wait for the normal Nest screen and reconnect USB. Select Start setup. When the wizard asks for USB setup, hold and release again without a second press.";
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
    this.initializing = true;
    this.guardChecking = false;
    this.permissionRequestActive = false;
    this.wifiInspecting = false;
    this.wifiProbeCount = 0;
    this.wifiNextProbeAt = null;
    this.polling = false;
    this.stopped = false;
    this.complete = false;
    this.applicationStartVerified = false;
    this.targetSelected = false;
    this.pendingWifiSetup = null;
    this.wifiChoice = "configure";
    this.wifiInfo = null;
    this.wifiError = "";
    this.areaId = "";
    this.areaChoiceTouched = false;
    this.areaSaving = false;
    this.areaError = "";
    this.installSession = Array.from(crypto.getRandomValues(new Uint8Array(16)), (byte) =>
      byte.toString(16).padStart(2, "0"),
    ).join("");
    this.enrollmentPending = false;
    this.enrollmentVerification = null;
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
  usbWifi() {
    const capabilities = this.manifest?.capabilities || {};
    const method = capabilities.wifiProvisioningMethod || capabilities.wifiProvisioning;
    return this.deps.portable === true && method === "usb-connman";
  }
  areas() {
    return Array.isArray(this.manifest?.areas)
      ? this.manifest.areas.filter(
          (area) => typeof area?.area_id === "string" && area.area_id && typeof area.name === "string" && area.name,
        )
      : [];
  }
  view() {
    const mode = this.mode();
    const reportedToHomeAssistant = ["freshBoot", "freshVersion", "freshState"].some(
      (field) => this.enrollmentVerification?.[field] === true,
    );
    const waitingForDevice =
      !this.busy &&
      !this.stopped &&
      !this.complete &&
      (this.enrollmentPending ||
        (this.authorized && !this.pendingPermission && ["waiting", "application"].includes(mode)));
    const waitingForPermission = Boolean(
      this.authorized && this.pendingPermission && !this.permissionRequestActive && !this.busy,
    );
    const wifiRetryPending = Boolean(
      this.pendingWifiSetup && !this.wifiInfo?.supported && this.wifiInfo?.retryable && this.wifiProbeCount < 3,
    );
    const showActivity =
      !this.stopped &&
      !this.complete &&
      (this.initializing ||
        this.guardChecking ||
        this.busy ||
        this.permissionRequestActive ||
        waitingForDevice ||
        waitingForPermission ||
        this.areaSaving ||
        this.wifiInspecting ||
        wifiRetryPending);
    const activityText = this.initializing
      ? "Checking the signed installation files…"
      : this.areaSaving
        ? "Saving your Nest’s room in Home Assistant…"
        : this.permissionRequestActive
          ? "Choose your thermostat in the browser’s connection window…"
          : waitingForPermission
            ? `Waiting for browser permission. Select ${PERMISSION_LABEL} to continue.`
            : this.wifiInspecting || wifiRetryPending
              ? "Checking the Nest’s Wi-Fi configuration. Keep USB connected…"
              : this.guardChecking && !this.busy
                ? "Checking the thermostat’s USB connection…"
                : null;
    const awaitingApplication =
      this.manifest?.requiresApplicationStart === true &&
      !this.authorized &&
      (!this.applicationStartVerified || mode !== "application");
    const resetPermission = Boolean(this.newRunReset && this.pendingPermission);
    const showPreparation =
      this.deps.portable && !this.authorized && !this.newRunReset && !this.stopped && !this.complete;
    let modeStatus = showPreparation ? "Ready to start" : "Waiting for the thermostat";
    if (mode === "application") modeStatus = this.complete ? "Thermostat started" : "Thermostat connected";
    if (mode === "download") modeStatus = "Thermostat ready";
    if (mode === "recovery") modeStatus = "Preparing thermostat";
    if (mode === "setup") modeStatus = "Ready to install";
    if (showPreparation) modeStatus = "Ready to start";
    if (this.newRunReset) modeStatus = "Restarting thermostat";
    if (this.enrollmentPending)
      modeStatus = reportedToHomeAssistant ? "Connected to Home Assistant" : "Waiting for Home Assistant";
    if (this.stopped) modeStatus = "Installation stopped";
    return {
      phase: this.phase,
      instruction: this.instruction,
      mode,
      modeStatus,
      busy: this.busy || this.permissionRequestActive || this.wifiInspecting || this.areaSaving,
      showActivity,
      activityText,
      waitingForPermission,
      waitingForDevice,
      enrollmentPending: this.enrollmentPending,
      reportedToHomeAssistant,
      showWifiStep: this.deps.portable === true,
      wifiBeforeInstall: this.usbWifi(),
      showWifiForm: Boolean(this.pendingWifiSetup && this.wifiInfo?.supported) && !this.stopped,
      showWifiUnavailable: Boolean(this.pendingWifiSetup && !this.wifiInfo?.supported) && !this.stopped,
      showWifiSkip:
        Boolean(this.pendingWifiSetup && !this.wifiInfo?.supported) &&
        !this.stopped &&
        !this.busy &&
        !this.wifiInspecting,
      wifiReason: this.wifiInfo?.reason || "",
      wifiChoice: this.wifiChoice,
      wifiSavedSsid: this.wifiInfo?.savedSsid || null,
      wifiError: this.wifiError,
      showAreaChoice: Boolean(this.pendingWifiSetup && Array.isArray(this.manifest?.areas)) && !this.stopped,
      areas: this.areas(),
      areaId: this.areaId,
      areaError: this.areaError,
      areaName: this.areas().find((area) => area.area_id === this.areaId)?.name || "",
      showWifiGuide:
        !this.usbWifi() &&
        this.enrollmentPending &&
        this.enrollmentVerification !== null &&
        !reportedToHomeAssistant &&
        !this.stopped,
      transferProgress: this.transferProgress,
      elapsedSeconds: this.operationStartedAt
        ? Math.max(0, Math.floor((Date.now() - this.operationStartedAt) / 1000))
        : 0,
      statusDetail: this.detail,
      expectedSerial: this.receipt.expectedSerial,
      version: this.manifest?.version,
      primaryText: this.pendingWifiSetup
        ? this.wifiInfo?.supported
          ? "Install Thaw"
          : "Check Wi-Fi again"
        : this.pendingPermission && (this.authorized || this.newRunReset)
          ? PERMISSION_LABEL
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
        this.permissionRequestActive ||
        this.areaSaving ||
        this.wifiInspecting ||
        this.stopped ||
        this.complete ||
        !this.prepared ||
        (awaitingApplication && !resetPermission) ||
        (this.newRunReset && !resetPermission) ||
        (this.authorized && !this.pendingPermission && !this.pendingWifiSetup),
      canStartOver: this.stopped && !this.busy && this.receipt.deviceWritesStarted === false,
      showPreparation,
      retryPreparation: showPreparation && this.portableRetry,
      targetSerial: this.receipt.expectedSerial,
      showInitialRestartGuide:
        (this.portableRetry || (!showPreparation && this.manifest?.requiresApplicationStart === true)) &&
        !this.authorized &&
        !this.newRunReset &&
        (this.portableRetry || mode !== "application") &&
        !this.stopped,
      showHoldGuide:
        this.authorized &&
        this.prepared &&
        (mode === "application" || (this.deps.portable && !this.steps.loadStarted)) &&
        !this.steps.handoverComplete &&
        !this.stopped,
      progress: this.complete
        ? "finish"
        : this.pendingWifiSetup
          ? "wifi"
          : this.enrollmentPending
            ? this.usbWifi()
              ? "finish"
              : "wifi"
            : this.steps.applyStarted
              ? "install"
              : this.authorized || this.newRunReset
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
    if (!this.areaChoiceTouched) this.areaId = manifest.areaId || "";
  }
  async initialize(manifest = null) {
    this.initializing = true;
    this.emit();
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
        if (
          enrollment.verification?.installedFiles === true &&
          /^[a-f0-9]{8}-[a-f0-9]{4}-[a-f0-9]{4}-[a-f0-9]{4}-[a-f0-9]{12}$/i.test(previous.bootId || "")
        ) {
          this.receipt = previous;
          this.prepared = true;
          this.authorized = true;
          this.enrollmentPending = true;
          this.steps.applyStarted = true;
          this.steps.applyComplete = true;
          await this.checkEnrollment(enrollment);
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
      if (this.deps.portable) await this.handle("download", "hid", IDS.download, "download");
      this.phase = "Ready to install";
      this.instruction = "Ready to set up your Nest";
      this.detail = "Select Install Thaw to begin. Keep the USB cable connected.";
      await this.tick();
    } catch (error) {
      await this.stop(error, "Prepare installer");
    } finally {
      this.initializing = false;
      this.emit();
    }
  }
  // Called directly by the one primary button. Do not add an await before a
  // browser request: Chromium requires the original user activation.
  primary(wifiSelection = null) {
    if (
      this.busy ||
      this.permissionRequestActive ||
      this.wifiInspecting ||
      this.stopped ||
      this.complete ||
      !this.prepared
    )
      return Promise.resolve();
    if (this.pendingWifiSetup) {
      if (!this.wifiInfo?.supported && wifiSelection?.mode !== "keep") return this.reprobeWifi();
      return this.submitWifi(wifiSelection || { mode: this.wifiChoice });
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
      if (this.deps.portable) {
        this.instruction = "Press and hold the display";
        this.detail = DOWNLOAD_GUIDANCE;
      }
    }
    if (this.pendingPermission) return this.requestPendingPermission();
    return starting ? this.start() : Promise.resolve();
  }
  requestPendingPermission({ automatic = false } = {}) {
    const permission = this.pendingPermission;
    if (!permission || this.permissionRequestActive) return Promise.resolve();
    this.permissionRequestActive = true;
    this.instruction = "Allow your browser to connect";
    this.detail =
      this.deps.portable && permission.key === "download"
        ? `${DOWNLOAD_GUIDANCE} Select the connected thermostat when it appears in the browser window and choose Connect.`
        : `In the browser window, select the connected thermostat and choose Connect.`;
    this.emit();
    let selected;
    try {
      selected = this.deps.requestPermission(permission.kind, permission.ids);
    } catch (error) {
      this.permissionRequestActive = false;
      return this.permissionFailure(error, automatic);
    }
    return this.acceptPermission(permission, selected, automatic);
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
        this.detail = RETRY_PREPARATION_GUIDANCE;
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
  async readGuard() {
    this.guardChecking = true;
    this.emit();
    try {
      return await this.deps.getGuard();
    } finally {
      this.guardChecking = false;
      this.emit();
    }
  }
  transientActivation() {
    try {
      return this.deps.hasTransientActivation
        ? this.deps.hasTransientActivation() === true
        : typeof navigator !== "undefined" && navigator.userActivation?.isActive === true;
    } catch {
      return false;
    }
  }
  async checkedGuard(mode) {
    const evidence = await this.readGuard();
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
    if (this.pendingWifiSetup) {
      const setup = this.pendingWifiSetup;
      this.pendingWifiSetup = null;
      await setup.close().catch(() => {});
    }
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
  async permissionFailure(error, automatic = false) {
    this.instruction = "Allow your browser to connect";
    this.detail = ["SecurityError", "NotAllowedError"].includes(error.name)
      ? `Your browser needs permission for this connection. Select ${PERMISSION_LABEL} to open its connection window.${automatic ? " A click is required by this browser." : " If it remains blocked, check this site’s connection permission."}`
      : this.deps.portable && this.pendingPermission?.key === "download"
        ? `No thermostat connection was selected. ${DOWNLOAD_GUIDANCE} Select ${PERMISSION_LABEL} to try again, then choose the connected thermostat when it appears.`
        : `No connection was selected. Select ${PERMISSION_LABEL} to try again, then select the connected thermostat and choose Connect.`;
    this.log(`Browser connection was not selected: ${error.message || error}`);
    this.emit();
  }
  async acceptPermission(permission, selected, automatic = false) {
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
      else await this.permissionFailure(error, automatic);
    } finally {
      this.permissionRequestActive = false;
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
      if (this.pendingPermission?.key === key) this.pendingPermission = null;
      return handles[0];
    }
    const samePending = this.pendingPermission?.key === key && this.pendingPermission.mode === mode;
    if (!samePending) this.pendingPermission = { key, kind, ids, mode, autoAttempted: false };
    if (this.authorized) {
      this.instruction = "Allow your browser to connect";
      const purpose =
        {
          download: "start setup",
          "recovery-usb": "transfer installation files",
          "recovery-serial": "control setup",
          "setup-serial": "run the installation",
        }[key] || "continue setup";
      this.detail = `Your browser needs permission to ${purpose}. Select ${PERMISSION_LABEL}, select the connected thermostat, then choose Connect.`;
      if (this.deps.portable && key === "download")
        this.detail = `${DOWNLOAD_GUIDANCE} Then select ${PERMISSION_LABEL} and choose the connected thermostat in your browser.`;
    }
    this.emit();
    if (
      this.authorized &&
      !this.busy &&
      !this.permissionRequestActive &&
      !this.pendingPermission.autoAttempted &&
      this.transientActivation()
    ) {
      this.pendingPermission.autoAttempted = true;
      await this.requestPendingPermission({ automatic: true });
      return this.handles.get(key) || null;
    }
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
      if (this.enrollmentPending) {
        if (!this.busy) await this.checkEnrollment();
        return;
      }
      if (this.pendingWifiSetup) {
        if (
          !this.busy &&
          !this.wifiInspecting &&
          !this.wifiInfo?.supported &&
          this.wifiInfo?.retryable &&
          this.wifiProbeCount < 3 &&
          Date.now() >= this.wifiNextProbeAt
        )
          await this.reprobeWifi();
        this.emit();
        return;
      }
      this.evidence = await this.readGuard();
      if (!this.authorized && !this.newRunReset && this.mode() === "application") this.applicationStartVerified = true;
      this.emit();
      if (!this.busy && this.prepared) {
        if (this.newRunReset) await this.advanceNewRunReset();
        else if (this.pendingWifiSetup) this.emit();
        else if (this.authorized) {
          if (this.deps.portable && this.mode() === "waiting") await this.portablePermission();
          else await this.advance();
        } else if (this.deps.portable) {
          this.phase = "Step 1 · Prepare";
          this.instruction = "Prepare your Nest";
          this.detail = this.portableRetry
            ? RETRY_PREPARATION_GUIDANCE
            : `Setup will install Thaw ${this.release.version}. Connect USB, hold and release the display as shown, then select Start setup. Do not press the display again.`;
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
        this.instruction = this.enrollmentPending ? "Waiting for Home Assistant" : "Waiting for the connection";
        this.detail = this.enrollmentPending
          ? "The installed release was verified. Keep this page open; we’ll finish when Home Assistant reconnects. Installation will not be repeated."
          : "Keep the thermostat and USB cable connected. We’ll continue when the installer connection returns.";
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
  async checkEnrollment(knownStatus = null) {
    const status = knownStatus || (await this.deps.enrollment());
    this.enrollmentVerification = status.verification || {};
    if (status.status === "error") {
      await this.stop(new Error(status.error || "Plumage could not finish adding this Nest."), "Connect to Plumage");
      return;
    }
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
      const reported = ["freshBoot", "freshVersion", "freshState"].some(
        (field) => this.enrollmentVerification[field] === true,
      );
      this.phase = this.usbWifi() ? "Step 5 · Finish" : "Step 4 · Wi-Fi";
      this.instruction = reported ? "Finishing your Plumage connection" : "Connect your Nest to Plumage";
      this.detail = reported
        ? "Your Nest has reported back to Home Assistant. We’re finishing verification before adding it to Plumage. Keep this page open; installation will not be repeated."
        : this.usbWifi()
          ? "Thaw is installed and its files were verified. Your Nest is starting with the selected Wi-Fi settings. We’re waiting for its fresh Home Assistant reports and will add it to Plumage automatically."
          : "Thaw is installed and its files were verified. If your Nest needs Wi-Fi, follow the steps below on the thermostat. If it is already connected, leave it connected. We’re waiting for its fresh Home Assistant reports and will add it to Plumage automatically.";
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
        this.detail = `${DOWNLOAD_GUIDANCE} This page will detect the USB setup connection.`;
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
        try {
          const info = await recovery.session.inspect();
          this.receipt.stockSlot = { slot: info.slot, firmware: info.firmware };
          this.receipt.environmentSerial = recovery.session.serialEvidence(this.receipt.expectedSerial);
          if (this.deps.portable) {
            const serial = this.receipt.expectedSerial || this.receipt.environmentSerial.serial;
            requireCheck(
              /^[A-Za-z0-9_-]{8,64}$/.test(serial || ""),
              "The recovery environment did not report a usable Nest serial. No installation was started.",
            );
            if (this.receipt.expectedSerial)
              requireCheck(
                this.receipt.environmentSerial.matched === true,
                "The recovery environment did not report this Nest’s serial number. Installation has stopped.",
              );
            const manifest = await this.deps.bindSerial(serial);
            requireCheck(manifest.expectedSerial === serial, "Plumage did not bind the connected Nest.");
            this.acceptManifest(manifest);
            this.receipt.expectedSerial = serial;
            this.receipt.attemptId = manifest.attemptId;
            this.receipt.environmentSerial = recovery.session.serialEvidence(serial);
            requireCheck(
              this.receipt.environmentSerial.matched === true,
              "The recovery serial no longer matches the connected Nest.",
            );
            this.targetSelected = true;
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
          await recovery.close().catch(() => {});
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
      await this.operation(this.usbWifi() ? "Prepare Wi-Fi setup" : "Install Thaw", async () => {
        await this.checkedGuard("setup");
        const setup = await this.deps.connectSetup(port, {
          log: (message) => this.log(message),
          progress: (event) => this.progress(event),
        });
        let retained = false;
        try {
          if (this.usbWifi()) {
            await this.verifySetupIdentity(setup.shell);
            this.pendingWifiSetup = setup;
            retained = true;
            this.phase = "Step 3 · Wi-Fi";
            this.instruction = "Checking Wi-Fi on your Nest";
            this.detail = "Keep USB connected while the Nest’s Wi-Fi configuration is checked.";
            this.wifiInspecting = true;
            this.emit();
            try {
              this.acceptWifiInspection(await (this.deps.inspectWifi || inspectWifi)(setup.shell));
            } finally {
              this.wifiInspecting = false;
            }
            this.emit();
          } else await this.installAndStart(setup);
        } finally {
          if (!retained) await setup.close().catch(() => {});
        }
      });
    }
  }
  acceptWifiInspection(metadata) {
    this.wifiProbeCount++;
    this.wifiInfo = {
      supported: metadata.supported === true,
      savedSsid: typeof metadata.savedSsid === "string" ? metadata.savedSsid : null,
      reason:
        metadata.supported === true
          ? null
          : typeof metadata.reason === "string"
            ? metadata.reason
            : "The Nest’s Wi-Fi configuration could not be checked. Keep USB connected.",
      retryable: metadata.supported !== true && metadata.retryable !== false,
    };
    this.wifiNextProbeAt = Date.now() + 2000;
    this.phase = "Step 3 · Wi-Fi";
    this.instruction = this.wifiInfo.supported ? "Choose your Nest’s Wi-Fi" : "Checking Wi-Fi on your Nest";
    this.detail = this.wifiInfo.supported
      ? "Enter the Wi-Fi network for this Nest, or keep its saved settings. The password is sent directly over USB to the thermostat. Keep USB connected."
      : `${this.wifiInfo.reason} ${this.wifiInfo.retryable && this.wifiProbeCount < 3 ? "The wizard will check again automatically." : "Select Check Wi-Fi again to retry, or explicitly keep the saved settings."}`;
  }
  async reprobeWifi() {
    if (!this.pendingWifiSetup || this.busy || this.wifiInspecting || this.stopped) return;
    this.wifiInspecting = true;
    this.emit();
    try {
      await this.checkedGuard("setup");
      await this.verifySetupIdentity(this.pendingWifiSetup.shell);
      this.acceptWifiInspection(await (this.deps.inspectWifi || inspectWifi)(this.pendingWifiSetup.shell));
    } catch (error) {
      await this.stop(error, "Check Wi-Fi configuration");
    } finally {
      this.wifiInspecting = false;
      this.emit();
    }
  }
  setWifiChoice(mode) {
    if (!this.pendingWifiSetup || this.busy || this.stopped || !["keep", "configure"].includes(mode)) return;
    this.wifiChoice = mode;
    this.wifiError = "";
    this.emit();
  }
  setArea(areaId) {
    if (!this.pendingWifiSetup || this.busy || this.areaSaving || this.stopped) return;
    this.areaId = areaId;
    this.areaChoiceTouched = true;
    this.areaError = "";
    this.emit();
  }
  async submitWifi(selection) {
    if (!this.pendingWifiSetup || this.busy || this.areaSaving || this.stopped) return;
    const setup = this.pendingWifiSetup;
    if (!["keep", "configure"].includes(selection.mode)) return;
    if (Array.isArray(this.manifest?.areas) && !this.areas().some((area) => area.area_id === this.areaId)) {
      this.areaError = this.areas().length
        ? "Choose the room where this Nest will be used."
        : "Add a room under Home Assistant Settings → Areas, labels & zones, then reopen setup.";
      this.emit();
      return;
    }
    if (selection.mode === "configure") {
      try {
        (this.deps.validateWifi || validateWifi)(selection);
      } catch {
        this.wifiError =
          "Enter a Wi-Fi network name and a valid password. The password must contain 8–63 characters for WPA/WPA2.";
        this.emit();
        return;
      }
      if (!this.wifiInfo?.supported) {
        this.wifiError = this.wifiInfo?.reason || "Wi-Fi configuration is unavailable for this Nest.";
        this.emit();
        return;
      }
    }
    let configuration;
    if (this.deps.portable) {
      this.areaSaving = true;
      this.areaError = "";
      this.emit();
      try {
        configuration = await this.deps.getConfiguration(
          Array.isArray(this.manifest?.areas) ? { areaId: this.areaId } : {},
        );
        requireCheck(
          configuration.options &&
            configuration.options.version === this.release.version &&
            !Object.hasOwn(configuration.options, "root_hash"),
          "Plumage did not supply valid installation settings.",
        );
      } catch {
        if (Array.isArray(this.manifest?.areas))
          this.areaError = "Home Assistant could not save this room. Check that the room still exists, then try again.";
        else this.wifiError = "Home Assistant could not prepare installation. Check its MQTT settings, then try again.";
        return;
      } finally {
        this.areaSaving = false;
        this.emit();
      }
    }
    this.wifiError = "";
    await this.operation("Configure Wi-Fi and install Thaw", async () => {
      try {
        await this.checkedGuard("setup");
        await this.verifySetupIdentity(setup.shell);
        if (selection.mode === "configure") {
          this.phase = "Saving Wi-Fi settings";
          this.instruction = "Saving Wi-Fi on your Nest";
          this.detail =
            "Keep USB connected while the network settings are sent and verified. Connection will be checked after the Nest starts.";
          this.receipt.deviceWritesStarted = true;
          this.receipt.installationStatus = "saving Wi-Fi settings";
          await this.save();
          const result = await (this.deps.configureWifi || configureWifi)(setup.shell, selection);
          requireCheck(result.written === true && result.readbackVerified === true, "Wi-Fi settings did not verify.");
        }
        this.pendingWifiSetup = null;
        await this.installAndStart(setup, configuration);
      } finally {
        this.pendingWifiSetup = null;
        await setup.close().catch(() => {});
      }
    });
  }
  async installAndStart(setup, configuration = null) {
    this.phase = "Installing Thaw";
    this.instruction = "Installing Thaw";
    this.detail = "Keep the USB cable connected while we install and check Thaw.";
    this.emit();
    await this.install(setup.shell, configuration);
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
      this.instruction = "Connecting your Nest to Plumage";
      this.detail =
        "Thaw’s installed files were verified. Waiting for this Nest to report back to Home Assistant before adding it to Plumage.";
    }
  }

  async verifySetupIdentity(shell) {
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
  }
  async install(shell, preparedConfiguration = null) {
    this.receipt.preApplyGuard = await this.checkedGuard("setup");
    let options;
    if (this.deps.portable) {
      await this.verifySetupIdentity(shell);
      const configuration = preparedConfiguration || (await this.deps.getConfiguration({}));
      requireCheck(
        configuration.options &&
          configuration.options.version === this.release.version &&
          !Object.hasOwn(configuration.options, "root_hash"),
        "Plumage did not supply valid installation settings.",
      );
      options = { ...configuration.options };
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

export function renderWizardView(view, page = document) {
  const el = (id) => page.getElementById(id);
  el("primary").textContent = view.primaryText;
  el("primary").disabled = view.primaryDisabled;
  el("primary").hidden =
    view.primaryDisabled ||
    !["Install Thaw", "Start setup", PERMISSION_LABEL, "Check Wi-Fi again"].includes(view.primaryText);
  el("start-over").hidden = !view.canStartOver;
  el("start-over").disabled = !view.canStartOver;
  const permissionHelp = el("permission-help");
  if (permissionHelp) permissionHelp.hidden = view.primaryText !== PERMISSION_LABEL;
  el("stage").textContent = view.phase;
  el("instruction").textContent = view.instruction;
  el("mode-status").textContent = view.modeStatus;
  el("status-detail").textContent = view.statusDetail;
  const activity = el("activity");
  if (activity) {
    activity.hidden = !view.showActivity;
    el("activity-text").textContent =
      view.activityText ||
      (view.enrollmentPending
        ? view.reportedToHomeAssistant
          ? "Your Nest has connected. Finishing verification automatically…"
          : "Waiting for your Nest’s reports. The wizard will continue automatically…"
        : `${view.transferProgress?.label || view.phase} · ${view.elapsedSeconds}s elapsed`);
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
  el("preparation-layout").dataset.preparing = String(view.showPreparation && !view.retryPreparation);
  el("prepare-instructions").hidden = !view.showPreparation || view.retryPreparation;
  el("guide-caption").textContent = view.showPreparation
    ? view.retryPreparation
      ? "For this stopped attempt, complete the normal restart below first. Later, when prompted for USB setup, keep USB connected, hold until dark, release and do not press again."
      : "Do this now: keep USB connected, hold the display centre for about 10 seconds, then release when it goes dark. Do not press again. Then select Start setup."
    : DOWNLOAD_GUIDANCE;
  const restartGuide = el("initial-restart");
  if (restartGuide) restartGuide.hidden = !view.showInitialRestartGuide;
  el("wifi-guide").hidden = !view.showWifiGuide;
  const room = el("room-settings");
  if (room) {
    room.hidden = !view.showAreaChoice;
    const area = el("room-area");
    if (view.showAreaChoice) {
      const signature = JSON.stringify(view.areas);
      if (area.dataset.areas !== signature) {
        const option = (value, name) => {
          const item = page.createElement("option");
          item.value = value;
          item.textContent = name;
          return item;
        };
        area.replaceChildren(option("", "Choose a room"), ...view.areas.map((item) => option(item.area_id, item.name)));
        area.dataset.areas = signature;
      }
      area.value = view.areaId;
      area.disabled = view.busy || view.areas.length === 0;
      el("room-help").textContent = view.areas.length
        ? view.areaName
          ? `This thermostat will be named “${view.areaName} Nest” and assigned to ${view.areaName} in Home Assistant.`
          : "Choose a Home Assistant room. We’ll name the thermostat for that room and assign it there automatically."
        : "There are no Home Assistant rooms yet. Add one under Settings → Areas, labels & zones, then reopen setup.";
    }
    el("room-error").textContent = view.areaError;
    el("room-error").hidden = !view.areaError;
  }
  el("wifi-form").hidden = !view.showWifiForm;
  el("wifi-unavailable").hidden = !view.showWifiUnavailable;
  el("wifi-unavailable-reason").textContent = view.wifiReason;
  el("wifi-keep-unavailable").hidden = !view.showWifiSkip;
  el("wifi-keep-unavailable").disabled = view.busy;
  el("wifi-keep").checked = view.wifiChoice === "keep";
  el("wifi-configure").checked = view.wifiChoice === "configure";
  el("wifi-keep").disabled = view.busy;
  el("wifi-configure").disabled = view.busy;
  el("wifi-fields").hidden = view.wifiChoice === "keep";
  el("wifi-fields").disabled = view.busy || view.wifiChoice === "keep";
  el("wifi-password").disabled = view.busy || view.wifiChoice === "keep" || el("wifi-security").value === "none";
  el("wifi-error").textContent = view.wifiError;
  el("wifi-error").hidden = !view.wifiError;
  el("wifi-saved").textContent = view.wifiSavedSsid
    ? `Saved network: ${view.wifiSavedSsid}. Its connection will be checked after the Nest starts.`
    : "Keep saved settings only if this Nest already has the Wi-Fi network you want. Its connection will be checked after it starts.";
  el("progress").dataset.wifi = String(view.showWifiStep);
  const order = view.wifiBeforeInstall
    ? ["prepare", "connect", "wifi", "install", "finish"]
    : ["prepare", "connect", "install", ...(view.showWifiStep ? ["wifi"] : []), "finish"];
  const progressItems = [...el("progress").querySelectorAll("li[data-stage]")];
  const sortedItems = [...progressItems].sort(
    (left, right) => order.indexOf(left.dataset.stage) - order.indexOf(right.dataset.stage),
  );
  if (progressItems.some((item, index) => item !== sortedItems[index])) el("progress").replaceChildren(...sortedItems);
  for (const item of progressItems) {
    const index = order.indexOf(item.dataset.stage);
    item.hidden = index < 0;
    item.dataset.state =
      view.complete || index < order.indexOf(view.progress)
        ? "complete"
        : item.dataset.stage === view.progress
          ? "current"
          : "waiting";
    if (item.dataset.state === "current") item.setAttribute("aria-current", "step");
    else item.removeAttribute("aria-current");
  }
}

if (typeof document !== "undefined") {
  const el = (id) => document.getElementById(id);
  const render = (view) => renderWizardView(view);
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
  const primary = () => {
    if (!wizard.pendingWifiSetup || !wizard.wifiInfo?.supported) return wizard.primary();
    const selection = { mode: wizard.wifiChoice };
    if (selection.mode === "configure") {
      selection.ssid = el("wifi-ssid").value;
      selection.password = el("wifi-password").value;
      selection.security = el("wifi-security").value;
      selection.hidden = el("wifi-hidden").checked;
    }
    return Promise.resolve(wizard.primary(selection)).finally(() => {
      if (!wizard.pendingWifiSetup || wizard.receipt.deviceWritesStarted) el("wifi-password").value = "";
    });
  };
  el("primary").onclick = (event) => {
    event.preventDefault();
    primary();
  };
  el("wifi-form").onsubmit = (event) => {
    event.preventDefault();
    primary();
  };
  el("wifi-keep").onchange = () => wizard.setWifiChoice("keep");
  el("wifi-configure").onchange = () => wizard.setWifiChoice("configure");
  el("wifi-security").onchange = () => {
    if (el("wifi-security").value === "none") el("wifi-password").value = "";
    wizard.emit();
  };
  el("room-area").onchange = () => wizard.setArea(el("room-area").value);
  el("start-over").onclick = () => wizard.startOver();
  el("wifi-keep-unavailable").onclick = () => wizard.primary({ mode: "keep" });
  window.addEventListener("beforeunload", (event) => {
    if (wizard.receipt.deviceWritesStarted && !wizard.complete) {
      event.preventDefault();
      event.returnValue = "";
    }
  });
  await wizard.initialize();
  setInterval(() => wizard.tick(), 1000);
}
