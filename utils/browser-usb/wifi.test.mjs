import test from "node:test";
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import {
  configureWifi,
  enabledWifiSettings,
  inspectWifi,
  managedWifiReference,
  parseWifiInspection,
  updateNativeWifi,
  savedWifiProfile,
  validateWifi,
} from "./wifi.mjs";

const MAC = "18b430123456";
const inspect = (profiles = []) =>
  `MAC=${MAC}\nPATH=/media/user-config/connman\n${profiles.map((id) => `PROFILE=${id}\n`).join("")}`;
const fixedDate = () => new Date("2026-12-15T12:00:00.000Z");
const frame = (global = "", profile = "") =>
  `GLOBAL=${Buffer.from(global).toString("base64")}\nPROFILE=${Buffer.from(profile).toString("base64")}\n`;

test("SSID bytes and password constraints preserve significant spaces and reject unsafe input", () => {
  assert.deepEqual(validateWifi({ ssid: " Home ", password: " password " }), {
    ssid: " Home ",
    security: "psk",
    hidden: false,
  });
  assert.deepEqual(validateWifi({ ssid: "Cafe☕", security: "none" }), {
    ssid: "Cafe☕",
    security: "none",
    hidden: false,
  });
  for (const changed of [
    { ssid: "" },
    { ssid: "x".repeat(33) },
    { ssid: "☕".repeat(11) },
    { ssid: "x\n[section]" },
    { ssid: "x\u0000y" },
    { ssid: "x\ud800" },
    { password: "short" },
    { password: `${"a".repeat(64)}b` },
    { password: "a\nbbbbbbb" },
    { password: "é".repeat(8) },
    { security: "wep" },
    { hidden: "yes" },
  ])
    assert.throws(() => validateWifi({ ssid: "Home", password: "password", ...changed }), /Wi-Fi|WPA/);
  assert.throws(() => validateWifi({ ssid: "Home", security: "none", password: "password" }), /does not use/);
});

test("WPA derives the published IEEE/password test vector into a mutable saved profile", async () => {
  const profile = await savedWifiProfile({ ssid: "IEEE", password: "password" }, MAC, { now: fixedDate });
  assert.equal(profile.id, `wifi_${MAC}_49454545_managed_psk`);
  assert.match(profile.text, /Passphrase=f42c6fc52df0ebef9ebb4b90b38a5f902e83fe1b135a70e23aed762e9710a12e\n/);
  assert.match(
    profile.text,
    /Favorite=true\nAutoConnect=true\nModified=2026-12-15T12:00:00.000Z\nIPv4.method=dhcp\nIPv6.method=auto\n/,
  );
  assert.doesNotMatch(profile.text, /password|Config\.|Immutable|\[service_/);
});

test("hex keys avoid derivation and keyfile escaping preserves SSID spaces and slashes", async () => {
  const key = "AB".repeat(32);
  const profile = await savedWifiProfile({ ssid: " Home\\WiFi ", password: key }, MAC, {
    now: fixedDate,
    subtle: {
      importKey: () => {
        throw new Error("must not derive an existing key");
      },
    },
  });
  assert.match(profile.text, /Name=\\sHome\\\\WiFi\\s\n/);
  assert.match(profile.text, new RegExp(`Passphrase=${key.toLowerCase()}\\n`));
});

test("open and hidden profiles use normal native keys without a passphrase", async () => {
  const profile = await savedWifiProfile({ ssid: "Guest", security: "none", hidden: true }, MAC, { now: fixedDate });
  assert.equal(profile.id, `wifi_${MAC}_4775657374_managed_none`);
  assert.match(profile.text, /Hidden=true\n/);
  assert.doesNotMatch(profile.text, /Passphrase|Config\.|Immutable/);
  for (const invalid of ["000000000000", "ffffffffffff", "19b430123456", "18:b4:30:12:34:56", "x;id"])
    await assert.rejects(savedWifiProfile({ ssid: "Guest", security: "none" }, invalid), /hardware/);
});

test("inspection uses verified factory MAC and only exposes one unambiguous saved SSID", () => {
  const home = `wifi_${MAC}_486f6d65_managed_psk`;
  const guest = `wifi_${MAC}_4775657374_managed_none`;
  assert.deepEqual(parseWifiInspection(inspect([home])), {
    supported: true,
    source: "native-factory-mac",
    mac: MAC,
    savedSsid: "Home",
  });
  assert.equal(parseWifiInspection(inspect([home, guest])).savedSsid, undefined);
  assert.equal(parseWifiInspection(inspect(["wifi_18b430123457_486f6d65_managed_psk"])).savedSsid, undefined);
  for (const value of [
    "MAC=000000000000\nPATH=/media/user-config/connman\n",
    `${inspect()}MAC=${MAC}\n`,
    inspect().replace("/media/user-config", "/media/data"),
  ])
    assert.throws(() => parseWifiInspection(value), /could not be checked/);
});

test("all device calls remain private and write only the verified mutable profile", async () => {
  const calls = [];
  const shell = {
    run: async (command, timeout, options) => {
      calls.push({ command, timeout, options });
      return calls.length === 1
        ? inspect()
        : calls.length === 2
          ? frame("[WiFi]\nEnable=false\n[global]\nOfflineMode=true\n")
          : "WIFI_PROFILE_WRITTEN\r\n";
    },
  };
  const result = await configureWifi(shell, { ssid: "Home", password: "password" });
  assert.deepEqual(result, {
    written: true,
    readbackVerified: true,
    settingsChanged: true,
    method: "connman-saved-service",
  });
  assert.equal(calls.length, 3);
  for (const { command, timeout, options } of calls) {
    assert.equal(options.sensitive, true);
    assert.equal(timeout, 60000);
    assert.equal(spawnSync("/bin/sh", ["-n"], { input: command }).status, 0);
    assert.doesNotMatch(command, /fw_setenv|\.config['" ]|password/);
  }
  const write = calls[2].command;
  assert.match(write, /fw_printenv -n ethaddr/);
  assert.match(write, /mount -t tmpfs -o mode=1777,size=64k thaw-wifi-lock \/mnt\/var\/lock/);
  assert.match(write, /found=\(\$1 == "thaw-wifi-lock" && \$3 == "tmpfs"\)/);
  assert.match(write, /ubi0:user-config/);
  assert.match(write, new RegExp(`dir=/mnt/media/user-config/connman/wifi_${MAC}_486f6d65_managed_psk`));
  assert.match(write, /chmod 600/);
  assert.match(write, /mktemp/);
  assert.match(write, /mv -f/);
  assert.match(write, /base64 < "\$dir\/settings"/);
  assert.doesNotMatch(JSON.stringify(result), /password|486f6d65|18b430/);
});

test("unavailable native evidence keeps existing settings usable and blocks new writes", async () => {
  let calls = 0;
  const shell = {
    run: async () => {
      calls++;
      throw new Error("private transcript or secret");
    },
  };
  const inspected = await inspectWifi(shell);
  assert.equal(inspected.supported, false);
  assert.equal(inspected.code, "connection");
  assert.equal(inspected.retryable, true);
  assert.doesNotMatch(inspected.reason, /private|secret/);
  await assert.rejects(configureWifi(shell, { ssid: "Home", password: "password" }), /USB Wi-Fi check did not finish/);
  assert.equal(calls, 2);
  await assert.rejects(configureWifi(shell, { ssid: "Home", password: "short" }), /8 to 63/);
  assert.equal(calls, 2, "Invalid credentials must fail before a device call");
});

test("native inspection prepares a temporary lock directory before reading the hardware address", async () => {
  let command;
  await inspectWifi({
    run: async (script) => {
      command = script;
      return inspect();
    },
  });
  // Exercise the generated shell with ordinary commands stubbed at its boundary.
  // The native read refuses to work until the RAM lock mount has been prepared.
  const boundary = `
wifi_lock_ready=false
wifi_test() {
  case "$2" in -ne|-le) command [ "$@";; *) return 0;; esac
}
alias [=wifi_test
grep() { return 0; }
awk() {
  case "$1" in
    *'/mnt/var/lock'*) "$wifi_lock_ready";;
    *) return 0;;
  esac
}
mount() {
  if command [ "$*" = '-t tmpfs -o mode=1777,size=64k thaw-wifi-lock /mnt/var/lock' ]; then wifi_lock_ready=true; else return 1; fi
}
chroot() {
  case "$*" in
    '/mnt /usr/bin/readlink -f /var/lib/connman') printf '/media/user-config/connman\\n';;
    '/mnt /sbin/fw_printenv -n ethaddr')
      "$wifi_lock_ready" || return 1
      if command [ "\${WIFI_FAIL_MAC:-false}" = true ]; then printf 'private native transcript' >&2; return 1; fi
      printf '18:B4:30:12:34:56\\n';;
    *) return 1;;
  esac
}
`;
  const run = (failMac = false) => {
    const result = spawnSync("/bin/sh", ["-c", `${boundary}\n${command}`], {
      encoding: "utf8",
      env: { ...process.env, WIFI_FAIL_MAC: String(failMac) },
    });
    assert.equal(result.status, 0, result.stderr);
    assert.equal(result.stderr, "");
    return result.stdout;
  };
  assert.equal(parseWifiInspection(run()).mac, MAC);
  const failure = await inspectWifi({ run: async () => run(true) });
  assert.equal(failure.supported, false);
  assert.equal(failure.code, "native-mac");
  assert.equal(failure.retryable, true);
  assert.doesNotMatch(JSON.stringify(failure), /private|transcript|18b430/);
  const later = await inspectWifi({ run: async () => run() });
  assert.equal(later.supported, true, "A prior failure must not cache unsupported readiness");
});

test("inspection failure codes are fixed and never expose remote output", async () => {
  for (const code of ["native-layout", "native-storage", "native-path", "native-lock", "native-profiles"])
    assert.equal((await inspectWifi({ run: async () => `WIFI_CHECK_FAILED=${code}\n` })).code, code);
  for (const output of [
    "WIFI_CHECK_FAILED=private password\n",
    "WIFI_CHECK_FAILED=native-mac\nWIFI_CHECK_FAILED=native-lock\n",
    "private shell transcript",
  ]) {
    const result = await inspectWifi({ run: async () => output });
    assert.equal(result.code, "connection");
    assert.doesNotMatch(JSON.stringify(result), /password|private|transcript/);
  }
});

test("write failures and malformed acknowledgements never expose private transcripts", async () => {
  for (const fail of [true, false]) {
    let calls = 0;
    const shell = {
      run: async () => {
        if (++calls === 1) return inspect();
        if (calls === 2) return frame();
        if (fail) throw new Error("secret password and shell transcript");
        return "unexpected password transcript";
      },
    };
    await assert.rejects(configureWifi(shell, { ssid: "Home", password: "password" }), (error) => {
      assert.match(error.message, /could not be written and verified/);
      assert.doesNotMatch(error.message, /password|transcript/);
      return true;
    });
  }
});

test("global enablement changes only the selected Wi-Fi and offline switches", () => {
  const original =
    "[global]\nOfflineMode=true\nOther=preserved\n[WiFi]\nEnable=false\nTethering=false\n[LowPAN]\nEnable=true\nOpaque=value\n";
  const enabled = enabledWifiSettings(original);
  assert.match(enabled, /\[global\]\nOfflineMode=false\nOther=preserved/);
  assert.match(enabled, /\[WiFi\]\nEnable=true\nTethering=false/);
  assert.match(enabled, /\[LowPAN\]\nEnable=true\nOpaque=value/);
  assert.equal(enabledWifiSettings(enabled), enabled);
  assert.match(enabledWifiSettings(""), /\[WiFi\]\nEnable=true\n\[global\]\nOfflineMode=false/);
  for (const invalid of ["[WiFi]\nEnable=true\n[WiFi]\nEnable=false", "[WiFi]\nEnable=true\nEnable=false", "a\0b"])
    assert.throws(() => enabledWifiSettings(invalid), /could not be written and verified/);
});

test("same-network native provisioning changes only its Wi-Fi password and preserves Thread and saved preferences", async () => {
  const id = `wifi_${MAC}_486f6d65_managed_psk`;
  const saved = `[${id}]\nName=Home\nSSID=486f6d65\nFavorite=false\nAutoConnect=false\nIPv4.method=manual\nIPv4.local_address=192.0.2.7\nIPv6.method=off\nOrder=4\nConfig.file=native\nConfig.ident=service_wifi\nPassphrase=old-fixture-passphrase\n`;
  const thread =
    "[service_thread]\nType=lowpan\nThreadPANID=1234\nPassphrase=private-thread-fixture\nOther=unchanged\n";
  const native = `[global]\nName=Native configuration\n[service_wifi]\nType=wifi\nSSID=486f6d65\nSecurity=psk\nPassphrase=old-fixture-passphrase\nIPv4=192.0.2.7/255.255.255.0/192.0.2.1\n${thread}`;
  const profile = await savedWifiProfile({ ssid: "Home", password: "password" }, MAC, { now: fixedDate });
  const updated = updateNativeWifi(saved, native, profile, { ssid: "Home", security: "psk" });
  const psk = /^Passphrase=(.*)$/m.exec(profile.text)[1];
  assert.equal(updated.configText, native.replace("Passphrase=old-fixture-passphrase", `Passphrase=${psk}`));
  assert.match(updated.profileText, /IPv4.method=manual\nIPv4.local_address=192.0.2.7\nIPv6.method=off\nOrder=4/);
  assert.match(updated.profileText, /Favorite=true\nAutoConnect=true/);
  assert.match(updated.profileText, /Config.file=native\nConfig.ident=service_wifi/);
  assert.ok(updated.configText.endsWith(thread));
  const calls = [];
  const shell = {
    run: async (command, timeout, options) => {
      calls.push({ command, timeout, options });
      return [inspect(), frame("[WiFi]\nEnable=true\n", saved), native, "WIFI_PROFILE_WRITTEN\n"][calls.length - 1];
    },
  };
  const result = await configureWifi(shell, { ssid: "Home", password: "password" });
  assert.equal(result.readbackVerified, true);
  assert.equal(calls.length, 4);
  assert.match(calls[2].command, /config=\/mnt\/media\/user-config\/connman\/native.config/);
  assert.match(calls[3].command, /mv -f "\$temporary" "\$config"/);
  assert.doesNotMatch(JSON.stringify(result), /password|Home|thread|native.config/);
  for (const call of calls) {
    assert.equal(call.options.sensitive, true);
    assert.equal(spawnSync("/bin/sh", ["-n"], { input: call.command }).status, 0);
    assert.doesNotMatch(call.command, /private-thread-fixture|old-fixture-passphrase/);
  }
});

test("same-network mutable settings retain static addressing without inventing a native config", async () => {
  const profile = await savedWifiProfile({ ssid: "Home", password: "password" }, MAC, { now: fixedDate });
  const saved = `[${profile.id}]\nFavorite=false\nIPv4.method=manual\nIPv4.local_address=192.0.2.7\nIPv6.method=off\n`;
  const result = updateNativeWifi(saved, null, profile, { ssid: "Home", security: "psk" });
  assert.equal(result.configText, null);
  assert.match(result.profileText, /IPv4.method=manual\nIPv4.local_address=192.0.2.7\nIPv6.method=off/);
  assert.match(result.profileText, /Favorite=true/);
  assert.match(result.profileText, /AutoConnect=true/);
  assert.match(result.profileText, /Passphrase=[0-9a-f]{64}/);
  assert.throws(
    () => updateNativeWifi(`${saved}SSID=4775657374\n`, null, profile, { ssid: "Home", security: "psk" }),
    /could not be matched safely/,
  );
});

test("unsafe native config references and mismatched Wi-Fi sections fail before any write", async () => {
  const id = `wifi_${MAC}_486f6d65_managed_psk`;
  const base = `[${id}]\nConfig.file=native\nConfig.ident=service_wifi\n`;
  for (const saved of [
    base.replace("native", "../native"),
    base.replace("native", "/var/lib/connman/native"),
    base.replace("native", "native.config"),
    base.replace("Config.ident=service_wifi\n", ""),
    `${base}Config.file=other\n`,
  ]) {
    assert.throws(() => managedWifiReference(saved, id), /could not be matched safely/);
    let calls = 0;
    const shell = { run: async () => (++calls === 1 ? inspect() : frame("", saved)) };
    await assert.rejects(configureWifi(shell, { ssid: "Home", password: "password" }), /could not be matched safely/);
    assert.equal(calls, 2);
  }
  for (const native of [
    "[service_wifi]\nType=lowpan\nSSID=486f6d65\nSecurity=psk\n",
    "[service_wifi]\nType=wifi\nSSID=4775657374\nSecurity=psk\n",
    "[service_wifi]\nType=wifi\nSSID=486f6d65\nSecurity=none\n",
  ]) {
    let calls = 0;
    const shell = { run: async () => [inspect(), frame("", base), native][calls++] };
    await assert.rejects(configureWifi(shell, { ssid: "Home", password: "password" }), /could not be matched safely/);
    assert.equal(calls, 3);
  }
});
