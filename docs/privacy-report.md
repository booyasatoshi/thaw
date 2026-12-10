# Privacy report, schema 1

Thaw 1.7.0 publishes read-only evidence on retained MQTT topic
`<base>/privacy`. Negotiate `ui/capabilities.privacy_report.schema: 1` first.
The capability includes `topic_suffix: "privacy"`, `interval_seconds: 60` and
`stale_after_seconds: 180`. Reports refresh while the daemon is running; this
monitor does not wake the thermostat or hold it awake. A reconnect republishes
the last sample with its original timestamps. Until this boot has a sample,
an empty retained payload clears evidence from an earlier boot.

This feature does not contact Google, test credentials, delete credentials,
change account associations or install network rules. It has no command topic.
It never publishes credential values, their hashes, account identifiers, local
socket identifiers, process command lines or URL paths, queries and userinfo.
It does publish configured destination hostnames and observed socket peer IPs
and ports to the configured MQTT broker.

## Freshness

The envelope contains `schema: 1`, `reported_at` (Unix seconds or null),
`uptime_seconds` (kernel uptime or null), `boot_id` (the random Linux boot UUID
or null), `stale_after_seconds`, `configuration` and `observation`.
`clock_status` is `plausible` or `unset`; plausible wall time is not an
attestation of synchronized time. The reset boot clock yields null timestamps.

Consumers must show unknown, unavailable and stale evidence explicitly. Use
MQTT device availability and the sample timestamp, not receipt time alone.
Reports older than 180 seconds are stale; a retained report received after a
broker restart is not a new observation. Null wall time cannot establish fresh
evidence without an independently known boot/uptime relationship.

## Configuration evidence

`configuration.credentials.native_device_auth` reports the native settings
file check and `assigned_cred_id` / `assigned_cred_secret` presence as
`present`, `absent` or `unknown`. A missing, unreadable, malformed or oversized
file does not establish absence. These are device authentication settings;
they do not establish a Google user login or account association.
`credentials.account_association` is always `not_checked`.

`native_routing` reports the registration destination read from native client
configuration separately from the daemon's configured origin and listener.
Destinations contain only scheme, host and port. A loopback configuration
describes the local service route; it does not prove every native process is
restricted to loopback or that a running process has reloaded edited files.

`blocking.requested` reports the recorded `block_cloud` setup choice separately
from `blocking.hosts`, which checks both address families and conflicting
mappings for the seven exact vendor names. Recognized Google and Cloudflare
connectivity URLs in native/connmand binaries are separate evidence. This
finite hosts policy depends on callers consulting that file. It does not
cover arbitrary names, cached or literal addresses, alternate resolvers or all
processes. Firewall and external router policy are not measured.

`destinations` reports the daemon's MQTT, SNTP and release-check endpoints and
readable stock time configuration. Package downloads use the explicitly
requested release/package URL and can redirect; the report is not an exhaustive
list of future download destinations or proprietary native behavior.

## Socket observations

`observation.status` is `observed_snapshot`, `partial` or `unavailable`, with
source `linux_proc_net`. `sample_started_at`, `sampled_at` and
`sample_uptime_seconds` describe collection, not the first/last packet time.
The four proc tables are read sequentially, so the sample is not atomic.

Each `connections` entry contains `protocol` (`tcp` or `udp`), `family`
(`ipv4` or `ipv6`), `destination_ip`, `destination_port`, fixed socket `state`
and `state_code`, `destination_scope`, and optional `process_labels`.
Labels are `native`, `thaw`, `connmand`, `ntpd` or `other`, joined through
socket inodes and a fixed process-name allowlist. Labels are best effort;
unattributed peers remain visible. No reverse DNS lookup is performed and IPs
are not classified as Google-owned. A remote peer may belong to an inbound
connection; it does not prove that the thermostat initiated it.

`coverage` reports per-table read status, scan/retention/malformed/omitted row
counts and truncation, plus process-attribution coverage and limits. Limits are
64 peer rows total, 256 KiB and 2,048 rows per table, 128 processes, 1,024 proc
directory entries, 2,048 descriptors total and 128 descriptors per process.
Unreadable or missing IPv6 tables remain unavailable. Counts describe rows
and scan work, never packets or traffic bytes.

Snapshots miss completed/transient connections and unconnected UDP traffic.
They provide no packet payloads, byte counts, historical traffic, firewall
allow/deny verdicts or proof of no Google contact. Empty rows must not become
"zero traffic" or "no Google traffic observed during an interval." Fixed
`limitations` codes make these constraints machine-readable.

## Confirmation sound

When `ui/capabilities.configuration_chime` advertises
`{"schema":1,"command":"configuration_applied"}`, a companion can send
nonretained `<base>/set/configuration_applied` with `{"id":"unique-action-id"}`
after an intentional save or complete pack activation succeeds. The ID is
1–64 ASCII letters, digits, hyphens, underscores, dots or colons. Thaw rejects
extra fields, payloads over 256 bytes and retained replay, remembers 64 recent
IDs per daemon run, and limits confirmation sounds to one per two seconds.
The existing two-note chime sounds independently of ring-click preferences,
without changing the current screen. Pending rapid confirmations coalesce.
The companion must group asset chunks and wait for the actual completion
acknowledgement; routine sensor/state refreshes should not request this sound.
The sound is a companion-requested confirmation, not a device acknowledgement
that every saved option was rendered or every external action succeeded.

Native firmware installation owns its separate completion boundary: it requests
one sound when a persisted pending restart matches the installed target version
and the completed milestone is saved durably. Cached completed history, normal
startup, failed/interrupted updates and version mismatches do not request it.
