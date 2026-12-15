// Ordinary mutable ConnMan saved-service settings, not provisioning .config.
// Nest's ConnMan 1.29 source defines these keys and service identifiers:
// https://nest-open-source.googlesource.com/nest-learning-thermostat/6.3/connman/+/refs/heads/master/src/service.c
// The native WLAN init script obtains its hardware MAC from fw_printenv ethaddr.
const encoder = new TextEncoder();
const STORAGE = "/mnt/media/user-config/connman";
const PROFILE = /^wifi_([0-9a-f]{12})_([0-9a-f]{2,64})_managed_(psk|none)$/;
const INSPECTION_ERROR = "The Nest’s Wi-Fi configuration could not be checked. Keep the USB cable connected.";
const INSPECTION_FAILURES = {
  "native-layout": { reason: "The Nest’s saved Wi-Fi layout could not be verified.", retryable: false },
  "native-storage": {
    reason: "The Nest’s saved Wi-Fi storage is not ready. Keep USB connected and retry.",
    retryable: true,
  },
  "native-path": { reason: "The Nest’s saved Wi-Fi location could not be verified.", retryable: false },
  "native-lock": {
    reason: "The temporary Wi-Fi identity check is not ready. Keep USB connected and retry.",
    retryable: true,
  },
  "native-mac": {
    reason: "The Nest’s hardware Wi-Fi address could not be read. Keep USB connected and retry.",
    retryable: true,
  },
  "native-profiles": {
    reason: "The Nest’s saved networks could not be checked. Keep USB connected and retry.",
    retryable: true,
  },
  connection: { reason: "The USB Wi-Fi check did not finish. Keep USB connected and retry.", retryable: true },
};
const WRITE_ERROR = "Wi-Fi settings could not be written and verified. Keep the USB cable connected.";
const MANAGED_ERROR =
  "The saved network’s native configuration could not be matched safely. Keep the saved settings or choose another network.";

function requireWifi(condition, message) {
  if (!condition) throw new Error(message);
}

function hex(bytes) {
  return Array.from(bytes, (value) => value.toString(16).padStart(2, "0")).join("");
}

function validMac(value) {
  return /^[0-9a-f]{12}$/.test(value) && !/^0{12}$/.test(value) && (parseInt(value.slice(0, 2), 16) & 1) === 0;
}

function hasControlCharacters(value) {
  return Array.from(value, (character) => character.codePointAt(0)).some((code) => code < 32 || code === 127);
}

export function validateWifi({ ssid, password = "", security = "psk", hidden = false } = {}) {
  requireWifi(
    typeof ssid === "string" &&
      !hasControlCharacters(ssid) &&
      !/[\ud800-\udfff]/u.test(ssid) &&
      encoder.encode(ssid).length >= 1 &&
      encoder.encode(ssid).length <= 32,
    "Enter a Wi-Fi name containing 1 to 32 bytes without control characters.",
  );
  requireWifi(security === "psk" || security === "none", "Choose WPA/WPA2 Personal or an open Wi-Fi network.");
  requireWifi(typeof hidden === "boolean", "Choose whether the Wi-Fi network is hidden.");
  requireWifi(typeof password === "string", "Enter the Wi-Fi password.");
  if (security === "psk")
    requireWifi(
      /^[\x20-\x7e]{8,63}$/.test(password) || /^[a-fA-F0-9]{64}$/.test(password),
      "Enter a Wi-Fi password of 8 to 63 printable characters, or a 64-digit hexadecimal key.",
    );
  else requireWifi(password === "", "An open Wi-Fi network does not use a password.");
  return { ssid, security, hidden };
}

// Keep credentials out of return values used as progress evidence. This builder
// returns private file contents only to configureWifi and isolated local tests.
export async function savedWifiProfile(input, mac, { now = () => new Date(), subtle = crypto.subtle } = {}) {
  const { ssid, security, hidden } = validateWifi(input);
  requireWifi(validMac(mac), "The Nest did not report a valid hardware Wi-Fi address.");
  const ssidBytes = encoder.encode(ssid);
  const ssidHex = hex(ssidBytes);
  const id = `wifi_${mac}_${ssidHex}_managed_${security}`;
  const name = ssid.replace(/\\/g, "\\\\").replace(/ /g, "\\s");
  const lines = [
    `[${id}]`,
    `Name=${name}`,
    `SSID=${ssidHex}`,
    "Favorite=true",
    "AutoConnect=true",
    `Modified=${now().toISOString()}`,
    "IPv4.method=dhcp",
    "IPv6.method=auto",
  ];
  if (hidden) lines.push("Hidden=true");
  if (security === "psk") {
    let key = input.password.toLowerCase();
    if (!/^[a-fA-F0-9]{64}$/.test(input.password)) {
      const material = await subtle.importKey("raw", encoder.encode(input.password), "PBKDF2", false, ["deriveBits"]);
      key = hex(
        new Uint8Array(
          await subtle.deriveBits({ name: "PBKDF2", hash: "SHA-1", salt: ssidBytes, iterations: 4096 }, material, 256),
        ),
      );
    }
    lines.push(`Passphrase=${key}`);
  }
  return { id, text: `${lines.join("\n")}\n` };
}

// Config.file is the identifier without .config; Config.ident is the full
// service_* section. Nest's config.c passes both to __connman_service_set_config.
function keyFile(text) {
  requireWifi(typeof text === "string" && encoder.encode(text).length <= 65536 && !text.includes("\0"), MANAGED_ERROR);
  const lines = text.replace(/\r\n/g, "\n").split("\n");
  const groups = [];
  let group = null;
  for (let index = 0; index < lines.length; index++) {
    const line = lines[index];
    const heading = /^\s*\[([^\]]+)\]\s*$/.exec(line);
    if (heading) {
      if (group) group.end = index;
      group = { name: heading[1], start: index, end: lines.length, keys: new Map() };
      groups.push(group);
    } else if (!/^\s*(?:[#;]|$)/.test(line)) {
      const pair = /^\s*([^=[\]]+?)\s*=(.*)$/.exec(line);
      requireWifi(group && pair, MANAGED_ERROR);
      const key = pair[1].trim();
      const values = group.keys.get(key) || [];
      values.push({ index, value: pair[2].trim() });
      group.keys.set(key, values);
    }
  }
  return { lines, groups };
}

function oneGroup(file, name) {
  const matches = file.groups.filter((group) => group.name === name);
  requireWifi(matches.length === 1, MANAGED_ERROR);
  return matches[0];
}

function keyValue(group, key) {
  const values = group.keys.get(key) || [];
  requireWifi(values.length <= 1, MANAGED_ERROR);
  return values[0]?.value;
}

function replaceKey(text, groupName, key, value) {
  const file = keyFile(text);
  const group = oneGroup(file, groupName);
  keyValue(group, key);
  const entry = group.keys.get(key)?.[0];
  if (entry) file.lines[entry.index] = `${key}=${value}`;
  else file.lines.splice(group.end, 0, `${key}=${value}`);
  return file.lines.join("\n");
}

export function managedWifiReference(profileText, profileId) {
  if (!profileText) return null;
  const file = keyFile(profileText);
  const group = oneGroup(file, profileId);
  const configFile = keyValue(group, "Config.file");
  const configSection = keyValue(group, "Config.ident");
  if (configFile === undefined && configSection === undefined) return null;
  requireWifi(
    /^[A-Za-z0-9][A-Za-z0-9_-]{0,63}$/.test(configFile || "") &&
      /^service_[A-Za-z0-9][A-Za-z0-9_.-]{0,127}$/.test(configSection || ""),
    MANAGED_ERROR,
  );
  requireWifi(
    [...group.keys.keys()]
      .filter((key) => key.startsWith("Config."))
      .every((key) => ["Config.file", "Config.ident"].includes(key)),
    MANAGED_ERROR,
  );
  return { file: configFile, section: configSection };
}

export function updateNativeWifi(profileText, configText, profile, input) {
  const chosenSecurity = input.security || "psk";
  const reference = managedWifiReference(profileText, profile.id);
  const replacement = oneGroup(keyFile(profile.text), profile.id);
  const secret = keyValue(replacement, "Passphrase");
  let saved = profileText || profile.text;
  if (profileText) {
    const previous = oneGroup(keyFile(profileText), profile.id);
    const storedSsid = keyValue(previous, "SSID");
    requireWifi(
      storedSsid === undefined || storedSsid.toLowerCase() === hex(encoder.encode(input.ssid)),
      MANAGED_ERROR,
    );
    if (chosenSecurity === "psk") saved = replaceKey(saved, profile.id, "Passphrase", secret);
    saved = replaceKey(saved, profile.id, "Favorite", "true");
    saved = replaceKey(saved, profile.id, "AutoConnect", "true");
  }
  if (!reference) return { profileText: saved, configText: null, reference: null };
  const native = keyFile(configText);
  const group = oneGroup(native, reference.section);
  const ssid = keyValue(group, "SSID");
  const expectedSsid = hex(encoder.encode(input.ssid));
  const security = keyValue(group, "Security") || (keyValue(group, "Passphrase") ? "psk" : "none");
  requireWifi(
    keyValue(group, "Type") === "wifi" &&
      typeof ssid === "string" &&
      /^[a-fA-F0-9]+$/.test(ssid) &&
      ssid.toLowerCase() === expectedSsid &&
      security === chosenSecurity,
    MANAGED_ERROR,
  );
  const configuredMac = keyValue(group, "MAC");
  if (configuredMac)
    requireWifi(configuredMac.toLowerCase().replace(/:/g, "") === PROFILE.exec(profile.id)?.[1], MANAGED_ERROR);
  if (chosenSecurity === "psk") configText = replaceKey(configText, reference.section, "Passphrase", secret);
  return { profileText: saved, configText, reference };
}

function base64Text(text) {
  return btoa(String.fromCharCode(...encoder.encode(text)));
}

function privateFileFrame(output) {
  requireWifi(typeof output === "string" && output.length <= 200000, WRITE_ERROR);
  const lines = output.replace(/\r\n/g, "\n").trim().split("\n");
  requireWifi(lines.length === 2 && lines[0].startsWith("GLOBAL=") && lines[1].startsWith("PROFILE="), WRITE_ERROR);
  const decode = (value) => {
    requireWifi(/^(?:[A-Za-z0-9+/]{4})*(?:[A-Za-z0-9+/]{2}==|[A-Za-z0-9+/]{3}=)?$/.test(value), WRITE_ERROR);
    return new TextDecoder("utf-8", { fatal: true }).decode(Uint8Array.from(atob(value), (char) => char.charCodeAt(0)));
  };
  return { global: decode(lines[0].slice(7)), profile: decode(lines[1].slice(8)) };
}

// ConnMan's own technology.c stores these two switches in its global settings.
// Other technology groups, tethering settings and private values stay intact.
export function enabledWifiSettings(text) {
  requireWifi(typeof text === "string" && encoder.encode(text).length <= 65536 && !text.includes("\0"), WRITE_ERROR);
  const targets = Object.assign(Object.create(null), {
    WiFi: { key: "Enable", value: "true" },
    global: { key: "OfflineMode", value: "false" },
  });
  const seen = new Set();
  const result = [];
  let section = null;
  let replaced = false;
  const finish = () => {
    if (targets[section] && !replaced) result.push(`${targets[section].key}=${targets[section].value}`);
  };
  for (const line of text.replace(/\r\n/g, "\n").split("\n")) {
    const group = /^\s*\[([^\]]+)\]\s*$/.exec(line);
    if (group) {
      finish();
      section = group[1];
      replaced = false;
      if (targets[section]) {
        requireWifi(!seen.has(section), WRITE_ERROR);
        seen.add(section);
      }
    }
    const key = /^\s*([^#=]+?)\s*=/.exec(line)?.[1];
    if (targets[section] && key === targets[section].key) {
      requireWifi(!replaced, WRITE_ERROR);
      result.push(`${key}=${targets[section].value}`);
      replaced = true;
    } else result.push(line);
  }
  finish();
  for (const [name, target] of Object.entries(targets))
    if (!seen.has(name)) result.push(`[${name}]`, `${target.key}=${target.value}`);
  return `${result.join("\n").replace(/\n*$/, "")}\n`;
}

// /mnt is the identity-checked native root. The native 6.2 WLAN script reads
// ethaddr; no environment write, radio startup or native settings flag is used.
// Children remain mounted until the existing handover unmounts them.
const PREPARE = `
wifi_step=native-layout
[ -d /mnt/etc ] && [ -d /mnt/sbin ] && [ -f /mnt/etc/init.d/wlan ] && [ -f /mnt/etc/init.d/connman ]
grep -q 'HW_MACADDR=.*BOOTGETENV.*ethaddr' /mnt/etc/init.d/wlan
grep -q 'nest_etheraddr=.*HW_MACADDR' /mnt/etc/init.d/wlan
grep -q 'CONNMANCONFDIR=.*media/user-config/connman' /mnt/etc/init.d/connman
[ -x /mnt/sbin/fw_printenv ]
for point in dev proc media media/user-config; do [ -d "/mnt/$point" ] && [ ! -L "/mnt/$point" ] || exit 1; done
wifi_step=native-storage
if ! awk '$2 == "/mnt/dev" { found=1 } END { exit !found }' /proc/mounts; then mount --bind /dev /mnt/dev; fi
if ! awk '$2 == "/mnt/proc" { found=1 } END { exit !found }' /proc/mounts; then mount -t proc proc /mnt/proc; fi
if ! awk '$2 == "/mnt/media/user-config" { found=1 } END { exit !found }' /proc/mounts; then mount -t ubifs -o ro ubi0:user-config /mnt/media/user-config; fi
awk '$2 == "/mnt/media/user-config" { found=($1 == "ubi0:user-config" && $3 == "ubifs") } END { exit !found }' /proc/mounts
wifi_step=native-path
native_path=$(chroot /mnt /usr/bin/readlink -f /var/lib/connman)
[ "$native_path" = /media/user-config/connman ]
wifi_step=native-lock
[ -d /mnt/var ] && [ ! -L /mnt/var ] && [ -d /mnt/var/lock ] && [ ! -L /mnt/var/lock ]
if ! awk '$2 == "/mnt/var/lock" { found=1 } END { exit !found }' /proc/mounts; then mount -t tmpfs -o mode=1777,size=64k thaw-wifi-lock /mnt/var/lock; fi
awk '$2 == "/mnt/var/lock" { found=($1 == "thaw-wifi-lock" && $3 == "tmpfs") } END { exit !found }' /proc/mounts
wifi_step=native-mac
raw_mac=$(chroot /mnt /sbin/fw_printenv -n ethaddr)
mac=$(printf '%s' "$raw_mac" | tr 'A-F' 'a-f' | tr -d ':')
`;

const INSPECT = `(set +e
wifi_result=$( (set -eu
wifi_step=native-layout
trap 'wifi_status=$?; if [ "$wifi_status" -ne 0 ]; then printf "WIFI_CHECK_FAILED=%s\\n" "$wifi_step"; fi' EXIT
${PREPARE}
printf 'MAC=%s\nPATH=%s\n' "$mac" "$native_path"
wifi_step=native-profiles
if [ -e ${STORAGE} ]; then
  [ -d ${STORAGE} ] && [ ! -L ${STORAGE} ]
  count=0
  for profile in ${STORAGE}/wifi_*; do
    [ -e "$profile" ] || continue
    count=$((count + 1)); [ "$count" -le 64 ]
    [ -d "$profile" ] && [ ! -L "$profile" ] && [ -f "$profile/settings" ] && [ ! -L "$profile/settings" ] || continue
    printf 'PROFILE=%s\n' "\${profile##*/}"
  done
fi
) 2>/dev/null)
printf '%s\\n' "$wifi_result"
)`;

export function parseWifiInspection(output) {
  requireWifi(typeof output === "string" && output.length <= 32768, INSPECTION_ERROR);
  const lines = output.replace(/\r\n/g, "\n").trim().split("\n");
  const macLines = lines.filter((line) => line.startsWith("MAC="));
  requireWifi(
    macLines.length === 1 && lines.filter((line) => line === "PATH=/media/user-config/connman").length === 1,
    INSPECTION_ERROR,
  );
  const mac = macLines[0].slice(4);
  requireWifi(validMac(mac), INSPECTION_ERROR);
  const ssids = [];
  for (const line of lines.filter((line) => line.startsWith("PROFILE="))) {
    const match = PROFILE.exec(line.slice(8));
    if (!match || match[1] !== mac || match[2].length % 2) continue;
    try {
      const bytes = new Uint8Array(match[2].match(/../g).map((pair) => parseInt(pair, 16)));
      const ssid = new TextDecoder("utf-8", { fatal: true }).decode(bytes);
      if (ssid && !hasControlCharacters(ssid)) ssids.push(ssid);
    } catch {
      /* A binary SSID is not represented as a text form value. */
    }
  }
  const unique = [...new Set(ssids)];
  return {
    supported: true,
    source: "native-factory-mac",
    mac,
    ...(unique.length === 1 ? { savedSsid: unique[0] } : {}),
  };
}

export async function inspectWifi(shell) {
  try {
    const output = await shell.run(INSPECT, 60000, { sensitive: true });
    const failures = output
      .replace(/\r\n/g, "\n")
      .split("\n")
      .filter((line) => line.startsWith("WIFI_CHECK_FAILED="));
    if (failures.length) {
      const code = failures.length === 1 ? failures[0].slice("WIFI_CHECK_FAILED=".length) : "connection";
      const failure = Object.hasOwn(INSPECTION_FAILURES, code) ? code : "connection";
      return { supported: false, code: failure, ...INSPECTION_FAILURES[failure] };
    }
    return parseWifiInspection(output);
  } catch {
    return { supported: false, code: "connection", ...INSPECTION_FAILURES.connection };
  }
}

export async function configureWifi(shell, input) {
  validateWifi(input);
  const inspected = await inspectWifi(shell);
  requireWifi(inspected.supported, inspected.reason || INSPECTION_ERROR);
  const profile = await savedWifiProfile(input, inspected.mac);
  let current;
  try {
    current = privateFileFrame(
      await shell.run(
        `(set -eu
${PREPARE}
target=${STORAGE}/${profile.id}/settings
[ ! -L '${STORAGE}/${profile.id}' ] && [ ! -L "$target" ]
if [ -e "$target" ]; then [ -f "$target" ] && [ ! -L "$target" ]; [ "$(wc -c < "$target")" -le 65536 ]; fi
printf 'GLOBAL='
if [ -e ${STORAGE}/settings ]; then
  [ -f ${STORAGE}/settings ] && [ ! -L ${STORAGE}/settings ]
  [ "$(wc -c < ${STORAGE}/settings)" -le 65536 ]
  base64 < ${STORAGE}/settings | tr -d '\r\n'
fi
printf '\nPROFILE='
if [ -f "$target" ]; then base64 < "$target" | tr -d '\r\n'; fi
printf '\n'
)`,
        60000,
        { sensitive: true },
      ),
    );
  } catch {
    throw new Error(WRITE_ERROR);
  }
  const reference = managedWifiReference(current.profile, profile.id);
  let nativeText = null;
  if (reference) {
    try {
      nativeText = await shell.run(
        `(set -eu
${PREPARE}
config=${STORAGE}/${reference.file}.config
[ -f "$config" ] && [ ! -L "$config" ]
[ "$(wc -c < "$config")" -le 65536 ]
cat "$config"
)`,
        60000,
        { sensitive: true },
      );
    } catch {
      throw new Error(MANAGED_ERROR);
    }
  }
  const changed = updateNativeWifi(current.profile, nativeText, profile, input);
  const encoded = base64Text(changed.profileText);
  const globalEncoded = base64Text(enabledWifiSettings(current.global));
  const previousProfile = base64Text(current.profile);
  const nativeEncoded = changed.configText === null ? null : base64Text(changed.configText);
  const originalNative = nativeText === null ? null : base64Text(nativeText);
  const command = `(set -eu
${PREPARE}
[ "$mac" = '${inspected.mac}' ]
mount -o remount,rw /mnt/media/user-config
umask 077
[ ! -L ${STORAGE} ]
mkdir -p ${STORAGE}
dir=${STORAGE}/${profile.id}
[ ! -L "$dir" ]
mkdir -p "$dir"
[ ! -e "$dir/settings" ] || { [ -f "$dir/settings" ] && [ ! -L "$dir/settings" ]; }
if [ -f "$dir/settings" ]; then [ "$(base64 < "$dir/settings" | tr -d '\r\n')" = '${previousProfile}' ]; else [ -z '${previousProfile}' ]; fi
${
  reference
    ? `config=${STORAGE}/${reference.file}.config
[ -f "$config" ] && [ ! -L "$config" ]
[ "$(base64 < "$config" | tr -d '\r\n')" = '${originalNative}' ]
temporary=$(mktemp '${STORAGE}/.config.XXXXXX')
trap 'rm -f "$temporary"' EXIT HUP INT TERM
printf '%s' '${nativeEncoded}' | base64 -d > "$temporary"
chmod 600 "$temporary"
[ "$(base64 < "$temporary" | tr -d '\r\n')" = '${nativeEncoded}' ]
mv -f "$temporary" "$config"
sync
[ "$(base64 < "$config" | tr -d '\r\n')" = '${nativeEncoded}' ]`
    : ""
}
temporary=$(mktemp "$dir/.settings.XXXXXX")
trap 'rm -f "$temporary"' EXIT HUP INT TERM
printf '%s' '${encoded}' | base64 -d > "$temporary"
chmod 600 "$temporary"
[ "$(base64 < "$temporary" | tr -d '\r\n')" = '${encoded}' ]
mv -f "$temporary" "$dir/settings"
sync
[ "$(base64 < "$dir/settings" | tr -d '\r\n')" = '${encoded}' ]
[ ! -L '${STORAGE}/settings' ]
temporary=$(mktemp '${STORAGE}/.settings.XXXXXX')
printf '%s' '${globalEncoded}' | base64 -d > "$temporary"
chmod 600 "$temporary"
[ "$(base64 < "$temporary" | tr -d '\r\n')" = '${globalEncoded}' ]
mv -f "$temporary" '${STORAGE}/settings'
sync
[ "$(base64 < '${STORAGE}/settings' | tr -d '\r\n')" = '${globalEncoded}' ]
printf 'WIFI_PROFILE_WRITTEN\n'
)`;
  try {
    const result = await shell.run(command, 60000, { sensitive: true });
    requireWifi(result.replace(/\r\n/g, "\n").trim() === "WIFI_PROFILE_WRITTEN", WRITE_ERROR);
    return { written: true, readbackVerified: true, settingsChanged: true, method: "connman-saved-service" };
  } catch {
    throw new Error(WRITE_ERROR);
  }
}
