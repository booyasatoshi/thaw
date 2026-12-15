// SPDX-License-Identifier: GPL-3.0-or-later
// Gen 3 reset preparation uses Nest's supported, on-device confirmation flow.
// It never deletes device files, erases partitions, or bypasses a lock/PIN.

export const FACTORY_RESET_GUIDE = Object.freeze({
  method: "native-settings-reset-all",
  title: "Reset this Nest before installing",
  detail:
    "On the thermostat, use its built-in All Settings reset. This erases saved Wi-Fi, schedules, equipment setup and personal preferences. Confirm the reset on the Nest itself.",
  resetSteps: Object.freeze([
    "Press the thermostat ring to open its menu, then choose Settings.",
    "Choose Reset, then All Settings. Review and confirm the reset on the thermostat.",
    "Wait for the thermostat to restart and show its initial setup screen.",
  ]),
  wifiTitle: "Connect the Nest to your Wi-Fi",
  wifiDetail:
    "Complete the thermostat’s initial setup and join the Wi-Fi network that can reach Home Assistant’s MQTT broker. The installer uses that connection after it restarts.",
  wifiSteps: Object.freeze([
    "Follow the setup steps on the thermostat and join your Wi-Fi when prompted.",
    "If the normal thermostat screen is already visible, open Settings, then Network, and choose your Wi-Fi network.",
    "Enter the network password on the thermostat and wait for it to connect.",
  ]),
  lockNote: "If the thermostat requests a PIN, unlock it normally before continuing.",
  accountNote:
    "A local reset does not confirm removal from a Google or Nest account. Follow Google’s account-removal guidance if the thermostat is still linked.",
  resetSource: "https://support.google.com/googlehome/answer/9247296?hl=en",
  wifiSource: "https://support.google.com/googlehome/answer/9223192?hl=en",
  accountSource: "https://support.google.com/googlehome/answer/9293132?hl=en",
});

/**
 * Gates a new installation on the user's optional native-reset preparation.
 * User acknowledgements are not represented as independent proof of erasure.
 * The expected serial must be confirmed again after reset, from the temporary
 * recovery environment or a newly selected application descriptor.
 */
export function factoryResetReadiness({
  method = "native-settings-reset-all",
  requested = false,
  resetCompleted = false,
  wifiConnected = false,
  expectedSerial = null,
  selectedSerial = null,
  reselectedAfterReset = false,
  identityConfirmedAfterReset = false,
  directorySelected = false,
  requestFileVerified = false,
  safeEjectUserConfirmed = false,
  initialSetupUserConfirmed = false,
  autoContinue = false,
  restartObserved = false,
  restartIdentitySource = null,
} = {}) {
  if (method === "google-usb-file" && requested === true) {
    const common = { requested: true, complete: false };
    if (!directorySelected)
      return {
        ...common,
        stage: "select-drive",
        title: "Allow access to your connected thermostat",
        detail:
          "Your computer lists the thermostat connected by USB as ‘nest’. Select Allow access to thermostat, then choose ‘nest’ in the window that opens. The wizard will check its model and serial automatically.",
        steps: [
          "Keep the Nest in its normal software with USB connected.",
          "Choose ‘nest’ in the window that opens, then allow access when your browser asks.",
        ],
      };
    if (!requestFileVerified)
      return {
        ...common,
        stage: "confirm-reset",
        title: autoContinue ? "Reset and install Thaw?" : "Reset this Nest?",
        detail: `Your connected thermostat reports serial ${expectedSerial || selectedSerial}. Resetting erases its saved Wi-Fi, equipment configuration, schedules and preferences. ${autoContinue ? "Select Reset and install Thaw. The wizard will send the reset request, wait for this Nest to restart, then continue installation automatically. You can connect its Wi-Fi after installation." : "Select Reset this Nest to send Google’s official reset file."}`,
        steps: [],
      };
    if (autoContinue) {
      if (!restartObserved)
        return {
          ...common,
          stage: "restart",
          title: "Waiting for Nest to restart",
          detail:
            "The reset request was sent and checked. Use your computer’s Eject command for ‘nest’. Keep this page open. When the thermostat starts again, reconnect USB if needed. The wizard will detect this same Nest returning and continue automatically.",
          steps: [
            "On your computer, eject the item named ‘nest’.",
            "Wait for the thermostat to restart; reconnect its USB cable if needed.",
          ],
        };
      const sameSerial = selectedSerial === expectedSerial && identityConfirmedAfterReset === true;
      return {
        ...common,
        complete: sameSerial,
        stage: sameSerial ? "ready" : "identify",
        title: "Continuing Thaw installation",
        detail:
          "The same Nest disconnected and returned. Installation continues automatically; finish its Wi-Fi setup after installation if needed.",
        steps: [],
        evidence: {
          requested: true,
          method,
          serial: expectedSerial,
          requestFileVerified: true,
          restartObserved: true,
          sameSerialConfirmed: sameSerial,
          restartIdentitySource,
          networkSetupDeferred: true,
          resetDataErasureVerified: false,
        },
      };
    }
    if (!safeEjectUserConfirmed || !initialSetupUserConfirmed)
      return {
        ...common,
        stage: "eject",
        title: "Safely eject the Nest drive",
        detail:
          "The reset file was transferred and verified. Use your computer’s Eject or Safely Remove command for the Nest drive, then wait for the Nest’s initial setup screen. Browsers cannot eject drives themselves.",
        steps: [
          "Safely eject the Nest drive using your computer’s file manager.",
          "Wait for the thermostat’s initial setup screen. Reconnect USB if you unplugged it.",
          "Select Nest has restarted only after you safely ejected it and its initial setup screen appeared.",
        ],
      };
    if (!wifiConnected)
      return {
        ...common,
        stage: "wifi",
        title: FACTORY_RESET_GUIDE.wifiTitle,
        detail: FACTORY_RESET_GUIDE.wifiDetail,
        steps: FACTORY_RESET_GUIDE.wifiSteps,
      };
    const sameSerial =
      typeof expectedSerial === "string" &&
      /^[A-Za-z0-9_-]{8,64}$/.test(expectedSerial) &&
      selectedSerial === expectedSerial &&
      identityConfirmedAfterReset === true;
    return {
      ...common,
      complete: sameSerial,
      stage: sameSerial ? "ready" : "identify",
      title: sameSerial ? "Ready to install Thaw" : "Ready for USB installation",
      detail: "The installer will confirm this Nest’s serial again before installing Thaw.",
      steps: [],
      evidence: {
        requested: true,
        method,
        serial: expectedSerial,
        requestFileVerified: true,
        safeEjectUserConfirmed: true,
        initialSetupUserConfirmed: true,
        networkUserConfirmed: true,
        sameSerialConfirmed: sameSerial,
        identitySource: "recovery-environment",
        resetDataErasureVerified: false,
      },
    };
  }
  if (requested !== true)
    return {
      requested: false,
      stage: "not-requested",
      complete: true,
      evidence: { requested: false, resetDataErasureVerified: false },
    };
  if (resetCompleted !== true)
    return {
      requested: true,
      stage: "reset",
      complete: false,
      title: FACTORY_RESET_GUIDE.title,
      detail: FACTORY_RESET_GUIDE.detail,
      steps: FACTORY_RESET_GUIDE.resetSteps,
    };
  if (wifiConnected !== true)
    return {
      requested: true,
      stage: "wifi",
      complete: false,
      title: FACTORY_RESET_GUIDE.wifiTitle,
      detail: FACTORY_RESET_GUIDE.wifiDetail,
      steps: FACTORY_RESET_GUIDE.wifiSteps,
    };
  if (
    (reselectedAfterReset !== true && identityConfirmedAfterReset !== true) ||
    typeof expectedSerial !== "string" ||
    !/^[A-Za-z0-9_-]{8,64}$/.test(expectedSerial) ||
    selectedSerial !== expectedSerial
  )
    return {
      requested: true,
      stage: "identify",
      complete: false,
      title: "Confirm the connected Nest",
      detail:
        "Follow the USB connection prompts, then confirm the serial number read from this thermostat’s temporary setup environment. It must match the Nest selected for installation.",
      steps: [],
    };
  return {
    requested: true,
    stage: "ready",
    complete: true,
    title: "Ready to install Thaw",
    detail: "You confirmed the native reset and Wi-Fi setup, then confirmed the connected Nest’s serial number.",
    steps: [],
    evidence: {
      requested: true,
      method: FACTORY_RESET_GUIDE.method,
      nativeResetUserConfirmed: true,
      networkUserConfirmed: true,
      sameSerialConfirmed: true,
      serial: expectedSerial,
      identitySource: identityConfirmedAfterReset === true ? "recovery-environment" : "application-descriptor",
      resetDataErasureVerified: false,
    },
  };
}
