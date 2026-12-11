# Passive BLE reception

Thaw can provide legacy Bluetooth LE advertisements to Plumage over local MQTT.
Home Assistant's existing Bluetooth libraries and integrations decode devices,
maintain identities and provide tracker/signal-strength entities. The receiver
does not implement a second identity resolver or location engine.

The initial receiver supports the third-generation Nest's DA14580 and the
validated stock CENTRAL image supplied by Nest software 6.3-5. It loads that
unchanged image into radio RAM. Other images report `unsupported_firmware`;
other hardware reports `unsupported_hardware`. No radio firmware image,
artwork or named theme is bundled with this feature.

## Enabling

The on-device service option `-ble-beacons` prepares radio ownership before the
native UI starts. It defaults to false. This is a nestlocal service option,
not a new recovery-app or USB-loader option. A unit without this boot option
reports `boot_opt_in_required`; sending MQTT commands does not silently change
the startup file or restart the thermostat.

The saved setup settings also carry `ble_beacons` (false when absent), so the
signed update engine preserves this choice when it regenerates service
arguments. The recovery app has no beacon switch in this initial release.

Once prepared, Plumage can request a discovery window of up to 120 seconds or
enable continuous observation. Only the continuous-enabled setting is saved
beside nestlocal's bucket store, in `<state-path>.beacons`, mode 0600. Discovery
windows and nearby advertisements are never persisted. Disabling continuous
observation does not cancel a separately requested discovery window; cancel
both by setting `enabled:false` and `discovery_seconds:0` in the same
token-bound command described below.

Continuous observation keeps the Linux processor awake through the existing
nlsleepd sleep-client mechanism while the radio is active. This increases power
use; it does not force the display backlight on. Disabled/paused receivers do
not hold the processor awake.

## Native functions and identity

The existing native BLE stand-in/relay owns the UART. Beacon observation yields
to Matter BLE commissioning. Physical paired Nest Temperature Sensors retain
their existing relay; this initial beacon receiver pauses with
`physical_sensors` while any physical sensor is paired. This feature does not borrow
the separate EM3581 used by Thread and Zigbee.

The native UI remains connected to its PTY during observation. Normal discovery
does not repeatedly stop/restart nlclient. Failed radio sessions close/reset
their UART and retry with bounded backoff; they do not report absence as if
coverage were working.

Plumage enrollment initially uses Home Assistant's existing iBeacon support.
iBeacon is used by many vendors; an Apple company identifier in an iBeacon
packet identifies its format and does not prove the hardware is made by Apple.
Other advertisements can appear in discovery without being assigned a stable
identity. Find My/AirTag candidate classification is not a durable identity:
rotating addresses/payloads must not be grouped merely by vendor or model.
No pairing, Google/Apple account access, private-key extraction or active
Bluetooth connection is needed for passive reception.

## MQTT schema 1

Topic suffixes below are relative to `<topic>/<serial>`.

| Topic                    | Retained                    | Purpose                                              |
| ------------------------ | --------------------------- | ---------------------------------------------------- |
| `beacons/state`          | Yes                         | Receiver support, configuration and current coverage |
| `beacons/advertisements` | No                          | Fresh bounded observations                           |
| `set/beacons`            | Commands must be unretained | Explicit enable/disable or discovery window          |

`ui/capabilities.ble_beacons` advertises schema 1, advertisement-only support,
Home Assistant identity ownership and the RSSI conversion source. Consumers
must also check the hardware/preparation fields in `beacons/state`.

Commands include the current `command_token` from fresh receiver health, for
example `{"command_token":"<current token>","enabled":true}`. Discovery uses
`discovery_seconds:120`; zero ends that window. Commands are limited to
256 bytes, reject unknown fields, and validate the entire request before
changing state. Retained commands are ignored. The token changes at every MQTT
connection so broker-queued requests from old connections are rejected. It is
a replay scope, not a replacement for broker authentication. Only `enabled` is persisted.

State fields are `schema`, `boot_id`, `published_at_ms`, `command_token`, `supported`, `prepared`, `enabled`,
`status`, `reason`, `discovery_remaining_s`, `rssi_source`,
`report_interval_ms` and `dropped_observations`. Status is `disabled`,
`starting`, `scanning`, `paused` or `unavailable`. Reasons are null or one of
`physical_sensors`, `matter_commissioning`, `boot_opt_in_required`,
`unsupported_hardware`, `ownership_failed`, `unsupported_firmware`,
`radio_error`. A changed status is published promptly; unchanged health is
republished at least every 15 seconds while the process is awake/connected.
A retained scanning state alone does not establish current coverage: consumers
also check availability and the publication age (at most 30 seconds).

An observation batch contains `schema:1`, a daemon-session `boot_id`, a
monotonically increasing `sequence`, `published_at_ms`, and an `observations` array. Each entry
contains:

- `address`: canonical, uppercase, colon-separated address.
- `address_type`: `public` or `random`; neither alone establishes durable identity.
- `data_hex`: the original legacy advertising data, at most 31 bytes.
- `rssi_raw`: untouched unsigned SDK5 radio byte.
- `rssi_dbm`: integer estimate using `round(raw * 0.474 - 112.4)`.
- `age_ms`: age on CLOCK_BOOTTIME at publication, including system suspend.
- `samples`: number of matching address/type/data observations in this batch.

The receiver publishes at most one batch per second with at most 128 distinct
address/type/data records. Repeated records retain the newest strength/time
and a sample count. Overflow evicts the oldest record and increments the
drop counter. Records older than five seconds are discarded. Disconnected
MQTT drains/discards observations. Beacon batches expire after two seconds in
the client queue, and stalled writes are bounded by that deadline.

The RSSI conversion is an SDK5 estimate, not per-unit calibration. It does not
establish precise distance or location. Consumers should preserve its source,
include both transport delay since `published_at_ms` and `age_ms` in observation
age, reject retained or more-than-five-second-old batches, reject implausible
future timestamps, discard reordered/replayed sequences and clear source
freshness after a daemon-session change or lost coverage. A device whose clock
is not synchronized cannot provide timestamp-validated presence; consumers wait
for the existing HA/NTP clock synchronization path.

This feature does not calculate room position, triangulate a location, or
actuate lights, gates, locks or HVAC.
