# Thaw browser USB wizard

This is the shared third-generation Nest installation wizard launched by
[Plumage](https://github.com/booyasatoshi/plumage). It reuses Thaw's existing
official signed-loader, RAM recovery and signed setup-engine path. USB transport
runs in the browser using WebHID, WebUSB and Web Serial; no platform-specific
desktop executable is required.

## Plumage hosting

Plumage authenticates the signed web-release catalog, archive and member hashes,
then serves this unchanged wizard from the Home Assistant origin. `host.mjs`
provides a source- and origin-checked message bridge to its authenticated parent.
MQTT setup is supplied by an administrator-owned HA session when needed, never
in a public archive or download URL. Open HA over trusted HTTPS; the localhost
exception used during development does not apply to a plain HTTP LAN address.

The opening **Prepare your Nest** screen asks the user to connect a USB data
cable, keep it connected, and hold the display centre inward for about 10 seconds
until it goes dark. Release without pressing again, then select **Start setup**.
The dark screen is expected while waiting for the actual USB download connection;
it does not itself establish readiness. This sequence applies to first
installation and reinstallation. The hold/release pictures remain visible.
A separate normal restart guide appears only when recovering a stopped attempt
whose existing guard requires application mode.

Each new Plumage setup checks the official Thaw releases and selects the highest
stable firmware version with a valid Gen 3 bundle. Both Home Assistant and the
browser authenticate its signature and exact file inventory. The selected version
is shown before setup and remains fixed across reconnects and retries in that
session. New sessions check again. Lookup, compatibility or authentication failure
stops setup without silently installing an older release.

The wizard automatically follows USB mode changes and reuses granted connections.
**Start setup** opens the first browser-owned device chooser directly if access
is needed. Granted connections are reused automatically. A later new permission
uses one inline **Allow USB access** or **Allow serial access** action; the wizard
does not add a separate connection dialog. Browser-owned selection remains under
the user's control. Raw transport steps stay in diagnostics.

All background preparation and reconnect stages show waiting activity. A new
chooser opens automatically only while actual browser activation is available;
Chrome/Brave consume activation when displaying a chooser, so a later permission
can require another page click. Existing grants remain automatic. See the
[Web Serial activation requirement](https://developer.mozilla.org/en-US/docs/Web/API/Serial/requestPort#description).

Recovery reports the selected unit's actual serial before persistent installation.
A per-run token and that serial are passed into the RAM setup environment and
checked again before provisioning or apply. This replaces development-only Linux
physical-port supervision without pretending a browser exposes a USB socket path.
Existing root credentials and setup/security choices are retained except for the
explicitly provisioned MQTT, panel and installed release fields.

The **Wi-Fi** step accepts a network name and password while the temporary USB
setup connection is still open.
The same form lists Home Assistant Areas as rooms. The selected area ID goes
to Plumage before any Wi-Fi or installation write; Plumage names the device
“Area name Nest” and assigns its MQTT and cards devices to the room. Location
metadata is kept out of native setup options and survives enrollment resume.

The wizard writes a native ConnMan saved-service profile
on the verified persistent user-config volume before installation and handover.
The Wi-Fi MAC is read using the native startup script's `fw_printenv -n ethaddr`
identity source; no boot environment values are changed. Native Network settings
remain available. **Keep saved Wi-Fi settings** skips network changes without
claiming that the saved network is connected. WPA/WPA2 Personal and open networks
are supported; enterprise authentication is outside this setup flow.

Wi-Fi credentials travel only from the browser to the temporary USB connection.
They are excluded from Home Assistant messages, saved receipts and logs. The
installed release/version and daemon digest are read back before handover.
The connected Nest's serial is identified and bound automatically, then checked
again before installation. No separate “Use this Nest” confirmation is needed.
The wizard advances when Home Assistant
receives the required new, nonretained serial-scoped MQTT reports matching the
captured kernel boot identity and installed version. It then creates or reuses
the corresponding Plumage entry, retaining IDs and settings. A missing report
keeps connection progress visible without replaying installation; it does
not prove that Wi-Fi itself is disconnected.

## Release package

`package.py` creates a deterministic public ZIP and catalog from the pinned
manufacturer loader, recorded recovery build and published signed firmware.
The generic initramfs contains no private `/options.json` or credentials. Sign
the exact catalog bytes separately with Thaw's release key; private keys never
belong in this source tree.

```sh
python3 utils/browser-usb/package.py \
  --bundle /path/to/unfr0zen-ota-diamond3-v1.13.0.tgz \
  --recovery-dir build --cache .work/browser-assets \
  --output dist/browser --web-version 1.6.0
```

The web package has its own `web-v1.6.0` release. Its authenticated RAM template
and local development fallback retain Thaw 1.13.0. Hosted installation selects
the latest stable signed Gen 3 firmware from GitHub for each new session. The
browser verifies that bundle and replaces only the template archive’s embedded
`bundle.tgz`; no firmware is compiled. Publishing the wizard does not update the
running fleet’s firmware. The manufacturer loader, each RAM upload and the
firmware signature/file inventory remain checked.

## Local development

`prepare.py` and `serve.py` retain the local-loopback development harness. They
serve assets and receipts and provide read-only Linux USB continuity checks; the
server never performs the installer's USB writes. Keep prepared files and logs
outside Git. The local harness is not a second product installer.

Focused checks cover SDP framing/readback, recovery/session identity, wizard
lifecycle and authenticated host messages. A complete browser
installation has been observed on a stock Gen 3 running 6.2-27. That establishes
one hardware path, not Windows/macOS certification or validation of every native
firmware version. No additional device test is implied by a host-only check.

The saved-profile format follows the manufacturer's
[ConnMan service implementation](https://nest-open-source.googlesource.com/nest-learning-thermostat/6.3/connman/+/refs/heads/master/src/service.c).
The runtime storage mapping and Wi-Fi identity must verify before any network
write. A saved profile or successful write alone is not connectivity evidence;
the fresh Home Assistant report checks remain required.

The temporary setup root stays read-only during Wi-Fi inspection. Native
`fw_printenv` needs a writable `/var/lock/fw_printenv.lock`; the wizard mounts a
small private RAM filesystem at that existing directory, preserving locking and
avoiding persistent writes. Handover unmounts it with the other setup mounts.
Readiness errors expose fixed stage codes and retry before requesting credentials.
