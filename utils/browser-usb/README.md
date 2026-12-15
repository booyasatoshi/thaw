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

The opening **Prepare your Nest** screen shows the physical restart sequence:
unplug USB, hold the display centre until dark and release, press once and wait
for the normal Nest screen, then connect USB to the computer running the page.
The hold/release pictures are visible beside these steps. **Prepare** stays
current until the user starts setup; verifying release files does not complete
that step. The later USB setup instruction separately asks the user to hold the
display with USB connected when the installer needs download mode.

Each new Plumage setup checks the official Thaw releases and selects the highest
stable firmware version with a valid Gen 3 bundle. Both Home Assistant and the
browser authenticate its signature and exact file inventory. The selected version
is shown before setup and remains fixed across reconnects and retries in that
session. New sessions check again. Lookup, compatibility or authentication failure
stops setup without silently installing an older release.

The wizard automatically follows USB mode changes and reuses granted connections.
A contextual **Connect Nest** action opens a browser-owned chooser when a new
permission needs user interaction. Raw transport steps stay in diagnostics.

Thermostat-access instructions explain that the computer lists the connected
thermostat as `nest`, like removable USB storage. The browser-owned selection
grants access to that thermostat; it is not a separate installation mode.

Factory reset is optional and happens before Thaw installation. The wizard uses
[Google's supported Gen 3 USB reset file](https://support.google.com/googlehome/answer/9247319?hl=en).
After the user grants access to the mounted Nest drive, `google-reset.mjs` checks
its reported display model and serial, writes the exact pinned manufacturer file
and reads it back. No thermostat Reset menu is needed. The browser cannot safely
eject a USB volume: when prompted, the user must eject it through the computer's
operating system, wait for the Nest's initial setup screen and complete its native
Wi-Fi setup. The wizard records those confirmations separately from the verified
file transfer. It does not claim independent proof of data erasure or cloud-account
removal. No custom partition-erasure routine is used. While waiting for an
observable USB return, the page shows an animated status indicator. Automatic
continuation depends on observing the same thermostat return after the reset
request; a USB return alone is not represented as independent proof of erasure.

USB reset additionally needs the browser's File System Access directory picker.
The wizard checks for it before requesting drive access; support for USB, HID and
Serial alone does not establish support for this reset step. Desktop Chrome and
Edge are the supported targets for that additional browser capability.

Recovery reports the selected unit's actual serial before persistent installation.
A per-run token and that serial are passed into the RAM setup environment and
checked again before provisioning or apply. This replaces development-only Linux
physical-port supervision without pretending a browser exposes a USB socket path.
Existing root credentials and setup/security choices are retained except for the
explicitly provisioned MQTT, panel and installed release fields.

The installed release/version and daemon digest are read back before handover.
Plumage then waits for new, nonretained serial-scoped MQTT reports matching the
captured kernel boot identity and installed version. It automatically creates or
reuses the corresponding entry, retaining existing IDs and settings. Missing
network contact waits for enrollment rather than replaying the installation.

## Release package

`package.py` creates a deterministic public ZIP and catalog from the pinned
manufacturer loader, recorded recovery build, published signed firmware and
Google's USB reset file. Its original download and instructions are recorded in
`NOTICE.txt`; the reset file's size and SHA-256 are checked before packaging.
The generic initramfs contains no private `/options.json` or credentials. Sign
the exact catalog bytes separately with Thaw's release key; private keys never
belong in this source tree.

```sh
python3 utils/browser-usb/package.py \
  --bundle /path/to/unfr0zen-ota-diamond3-v1.13.0.tgz \
  --recovery-dir build --cache .work/browser-assets \
  --output dist/browser --web-version 1.3.0
```

The web package has its own `web-v1.3.0` release. Its authenticated RAM template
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

Focused checks cover SDP framing/readback, recovery/session identity, factory-reset
policy, wizard lifecycle and authenticated host messages. A complete browser
installation has been observed on a stock Gen 3 running 6.2-27. That establishes
one hardware path, not Windows/macOS certification or validation of every native
firmware version. No additional device test is implied by a host-only check.
