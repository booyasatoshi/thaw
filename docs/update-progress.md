# Firmware update progress

Thaw 1.4.1 supplies measured firmware-download progress and installation
milestones. The runtime shows these on the Nest independently of a controller
visual pack; Plumage 1.3.2 shows the same reports on its Thermostat tab. This is
runtime behavior and needs one firmware update. Ordinary visual-pack content
continues to update without rebuilding Thaw.

## What the display means

- **Downloading:** bytes successfully received and accepted by the package
  decoder, divided by the HTTP response's Content-Length. The total includes
  the OTA container when one is downloaded. Without a declared size the display
  shows received bytes and an indeterminate marker, with no percentage.
- **Verifying:** package structure, digest, release signature, device and version
  checks. Reaching 100% downloaded does not finish these checks.
- **Installing:** actual engine milestones such as building the native display
  runtime, writing files, and reading them back from flash. These have no
  overall percentage because their cost varies by device and vendor base.
- **Restarting:** the engine succeeded and restart was requested. Completion is
  confirmed after startup only if a persisted restarting record names the
  version now installed. A restart during an earlier stage is interrupted,
  even when the requested version happens to match the version file.
- **Error/interrupted:** the update did not reach confirmed completion. The
  most recent report remains available; inspect actual version and connection
  before retrying. Loss of a network report cannot diagnose a bricked device.

Native alerts, protected input flows and other display owners retain priority.
The update display consumes its own gestures and restores the previous screen
after a terminal message. Essential native thermostat regulation remains in
the existing control runtime.

## MQTT

The existing retained `nestlocal/<serial>/update` payload remains compatible
with Home Assistant's strict MQTT update schema:

```json
{
  "installed_version": "v1.4.1",
  "latest_version": "v1.4.2",
  "release_url": null,
  "in_progress": true,
  "update_percentage": 42.5
}
```

`update_percentage` is null outside the measured download phase. The existing
update entity keeps its unique ID and gains the display name/title Thaw.
Its JSON attributes refer to the separate retained
`nestlocal/<serial>/update/progress` topic:

```json
{
  "phase": "downloading",
  "bytes_received": 4250000,
  "total_bytes": 10000000,
  "download_percent": 42.5,
  "started_at": 1796850000,
  "updated_at": 1796850012,
  "reported_at": 1796850015,
  "target_version": "v1.4.2",
  "detail": "Connecting to the package server"
}
```

Phases are `idle`, `downloading`, `verifying`, `installing`, `restarting`,
`complete`, `error` and `interrupted`. Timestamps are Unix seconds. `updated_at`
advances for real bytes or milestones. `reported_at` advances on publication,
including liveness heartbeats during a download/install; a heartbeat does not
invent progress. Byte publications are limited to about once per second,
with immediate boundary/stage reports and a heartbeat every 15 seconds during
HTTP updates. Progress remains observable while the installer runs rather than
buffering its output until exit. Retained reports are history until a live
receipt confirms current contact.

The HTTP transfer remains bounded to 64 MiB and ten minutes, follows at most
five redirects, and rejects an oversized declared or received length. It streams
to scratch and retains the existing package hashes and release-signature checks.
The engine's bounded, structured milestone records share its stderr pipe; its
ordinary diagnostic output is logged separately. An engine that emits no such
records remains at verification until its final result rather than estimating
installation progress.

Only stage transitions are durably replaced next to the existing update cache
(`nestlocal-update.progress.json` by default). Per-packet counts and heartbeats
do not repeatedly write flash. Invalid/oversized stored records are ignored.

Older firmware continues to expose its original update entity and boolean busy
state. Plumage labels detailed progress unavailable for that firmware. This
feature cannot retrofit a byte counter into the old runtime while installing
the first version containing it. Direct external SSH/scp uploads also bypass
the firmware's HTTP downloader and have no device-measured HTTP percentage.
