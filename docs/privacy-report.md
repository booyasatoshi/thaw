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
kernel socket inodes, process IDs, command lines or URL paths, queries and userinfo.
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
`account_association_reason` is
`device_credentials_do_not_identify_account`: a device ID and secret do not
identify a signed-in person. No authenticated vendor request is made to find an
email address. Unknown association is not evidence that a device is unlinked.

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
processes. These are seven hostnames, not seven separate vendors:
`frontdoor.nest.com`, `home.nest.com`, `www.nest.com`, `time.nest.com`,
`tvd.nest.com`, `clients3.google.com` and
`embeddedassistant.googleapis.com`. Each is checked for sinks `0.0.0.0` and
`::`; those sinks are not lists of Internet destination addresses.

`blocking.firewall.status` stays `not_measured`: effective rules and external
router policy are not enumerated. Thaw 1.8.0 adds a bounded, read-only check of
the running kernel's `/proc/config.gz`, cached once per monitor. `kernel`
contains `source: linux_kernel_config`, file `status`, `netfilter` and `ipv6`
(`enabled`, `module`, `disabled` or `unknown`), and
`sampling: once_per_monitor`. Explicitly disabled Netfilter yields
`device_rules: unsupported` and
`device_rules_reason: kernel_netfilter_disabled`. Otherwise rules remain
`not_checked`, with reason `rules_not_inspected` or `kernel_support_unknown`.
Missing/unreadable/malformed/oversized kernel configuration remains explicit.
`router_policy_reason: not_visible_from_device` explains its unmeasured status.
Installed firewall executables do not establish kernel enforcement support.

`destinations` reports the daemon's MQTT, SNTP and release-check endpoints and
readable stock time configuration. Package downloads use the explicitly
requested release/package URL and can redirect; the report is not an exhaustive
list of future download destinations or proprietary native behavior.

### Boot artwork evidence

`configuration.boot_artwork` is an optional schema 1 snapshot, collected once
per daemon monitor and dated by its own `sampled_at`. It reads only the two
approved splash/animation PNG paths, four allowlisted native configuration
files and `/proc/cmdline`. It does not restart the native screen, change boot
settings or read arbitrary files requested through MQTT.

Each `artwork` item gives the fixed path, read `status`, `exists`, actual
`sha256`, PNG-header `width`/`height`, release `expected_sha256` and dimensions,
and `matches_release_artwork`. Missing, unreadable, oversized and malformed
files remain distinct; unknown measurements are null. Images are limited to
2 MiB each. Dimensions inspect the IHDR header only; matching files do not prove
the screen displayed them.

`kernel_logo.logo_nologo` reports only whether the exact `logo.nologo` token
appears in the running kernel's command line. Other arguments are never
published. Its read is limited to 16 KiB. The earlier kernel logo is separate
from the later native splash and animation.

`native_animation.files` checks `nestlabs.config`, `client.config`,
`product.config` and `demo.config` under `/etc/nestlabs`, at most 64 KiB each.
`skipbootanimation_configured` is true only for a single top-level native
configuration setting whose value is exactly `1`; other values are false and
absent or unmeasurable values are null. No other keys or raw values leave the
reader. These file observations do not establish which configurations the
running native process loaded or their override order, so `effective` remains
`not_measured` with reason `running_native_config_not_observed`.
`displayed_artwork` also remains `not_measured`.

When present, `renderer` reads the bounded 4 KiB runtime receipt from the
startup renderer. It retains only known outcome/reason enums, a validated image
SHA-256 and bounded dimensions/duration. `scope: framebuffer_submission`
describes a framebuffer write and unblank attempt; even a renderer outcome
called `displayed` does not prove that someone physically saw the artwork.

Consumers that predate this optional field may ignore it. Diagnose it from the
retained `<base>/privacy` payload when the companion does not yet expose it.

## What the connections mean

The default HTTPS listener `127.0.0.1:443` belongs to Thaw's `nestlocal`
service. The native Nest client connects to it for service discovery, state
transport and weather. Thaw answers discovery with local service URLs and
accepts/discards native diagnostic uploads. A peer row whose remote port is
443 does not mean that process is listening on 443. Loopback routing replaces
these service paths; it does not firewall every native program.

The recorded `block_cloud` choice requests setup changes; the hosts and binary
checks report their current file evidence independently. Enabled does not mean
all Internet traffic is blocked. Recognized native and ConnMan connectivity
checks are changed from `http://clients3.google.com/generate_204` to
`http://cp.cloudflare.com/generate_204`. This is an online/captive-network check,
not a Thaw update server. Finding its URL in a binary proves configured code
content, not that a request occurred during the socket snapshot.

Thaw's default release endpoint is
`https://api.github.com/repos/booyasatoshi/thaw/releases/latest`, checked a
minute after startup and then every six hours. Home Assistant requests an
install; the thermostat downloads the supplied package URL itself and checks
its signature. Published GitHub artifacts and successful signed LAN installs
do not establish a successful physical-device GitHub download. No additional
install is performed just to claim that coverage.

Time sources are separate because separate programs may use them: Thaw's SNTP
client, stock ntpd (`/etc/ntp.conf`) and ConnMan
(`/etc/connman/main.conf`). A missing ntpd file is reported `missing`, not
`not_checked`; it does not invalidate a readable ConnMan time-server setting.
Configured servers are not proof of successful time synchronization.

## Internet isolation and preowned thermostats

Thaw redirects native service discovery and applies the optional finite name
block. Neither is a whole-device Internet deny policy. On a running kernel
with Netfilter disabled, an iptables/nftables toggle cannot provide one. A
router or isolated network must enforce both IPv4 and IPv6 egress restrictions,
or a compatible kernel with filtering support must be installed first.

A local-only allowlist must include the actual MQTT broker, which can be a
different machine from Home Assistant, plus explicitly selected local DNS,
DHCP and time services. Internet update downloads and connectivity checks must
then be blocked or replaced deliberately, with a documented maintenance path.
The report does not change these policies or delete native credentials.

Stock devices can communicate before Thaw is installed. Google's
[privacy guidance](https://support.google.com/googlehome/answer/9415830?hl=en)
states that account deletion does not by itself remove Wi-Fi settings or stop
all thermostat communication. For a preowned unit, enforce isolation before
joining it to the network; inspect/reset previous-owner configuration offline
before configuring it for the new home. Removing local device credentials is
not a verified Google account unlink and must not erase unrelated heating,
network, calibration or sensor settings.

## BLE presence feasibility

Gen 3 has a DA14580 BLE radio and Thaw already uses its custom UART protocol
for paired temperature sensors and temporary Matter commissioning. A selected
beacon scanner is feasible, but is not implemented by this release and is not
a standard BlueZ dongle. It must share the existing radio owner, pause cleanly
for commissioning, and verify that the installed radio firmware can deliver
arbitrary advertisements rather than only supported temperature-sensor data.
Thread/Zigbee use a different chip.

An initial scanner should report opted-in beacon identity, RSSI, last-seen age
and scanner availability; a paused scanner must not mark a pet absent.
[DA14580 documentation](https://www.renesas.com/en/document/dst/da14580-datasheet)
describes the BLE hardware. Phone addresses may rotate;
[Home Assistant's private BLE support](https://www.home-assistant.io/integrations/private_ble_device/)
uses an owner-supplied identity-resolving key for compatible devices. Collar
tag support depends on the actual advertising protocol. No radio scanning or
tracking was enabled during this investigation.

## Socket observations

`observation.status` is `observed_snapshot`, `partial` or `unavailable`, with
source `linux_proc_net`. `sample_started_at`, `sampled_at` and
`sample_uptime_seconds` describe collection, not the first/last packet time.
The four proc tables are read sequentially, so the sample is not atomic.

Each `connections` entry contains `protocol` (`tcp` or `udp`), `family`
(`ipv4` or `ipv6`), `local_address`, `local_port`, `destination_ip`,
`destination_port`, fixed socket `state` and `state_code`,
`destination_scope`, and optional `process_labels`. The destination is the
socket's remote peer, not necessarily an outbound destination.

The separate `listeners` array contains TCP listening sockets, including
loopback and wildcard binds. Each entry has `protocol` (`tcp`), `family`,
`local_address`, `local_port`, `state` (`listen`), `state_code` (`0A`), and
optional `process_labels`. A listener is not a remote connection or proof
that another device can reach the port. A native-labelled connection whose
remote peer is `127.0.0.1:443` is a client of that local service; the matching
listener identifies which process label owns the service.

Labels are `native`, `thaw`, `connmand`, `ntpd` or `other`, joined through
socket inodes and a fixed process-name allowlist. Labels are best effort;
unattributed peers and listeners remain visible. No reverse DNS lookup is performed and IPs
are not classified as Google-owned. A remote peer may belong to an inbound
connection; it does not prove that the thermostat initiated it.

`coverage` reports per-table read status, scan/retention/malformed/omitted row
counts and truncation, plus process-attribution coverage and limits.
Per-table `rows_retained` remains the peer count, while `excluded_non_peer_rows`
includes listening sockets. `listener_rows_scanned`, `listener_rows_retained`,
`omitted_listener_rows` and `listeners_truncated` describe listener collection
separately. Process attribution is shared across both arrays, and its
`rows_attributed` counts labelled rows across both. Limits are 64 peer rows and
32 listening rows total, 256 KiB and 2,048 rows per table, 128 processes, 1,024 proc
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
