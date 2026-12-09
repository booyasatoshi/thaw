# Plumage for Home Assistant

This optional companion puts Home Assistant controls on a Nest running Thaw's
panel extension. It includes Porcelain, Aurora, Cobalt, Juniper and Ember previews, shared device artwork,
media power controls, door lock actions, light colour controls, and sensor,
weather and status cards.

Plumage uses its own Home Assistant integration domain, services, sidebar and
frontend modules. It keeps the Nest's existing MQTT card protocol and actual
Home Assistant entity IDs. Saved synthetic card IDs migrate inside Plumage,
so the thermostat does not need reflashing for this rename.

## Install

Use Home Assistant 2026.3 or later with MQTT configured and a Thaw build that
has panel support enabled. Connect both to the same MQTT broker.

1. Copy this directory's `custom_components/plumage` folder to
   `custom_components/plumage` in your Home Assistant configuration directory.
2. Restart Home Assistant.
3. Open **Settings → Devices & services → Add integration → Plumage** and select
   the Nest, or accept its MQTT discovery entry.
4. Open **Plumage** in the sidebar to select and arrange cards.

This directory is the companion vendored with Thaw. Copy it manually to install
this exact revision. The separately released companion is available through
the `booyasatoshi/plumage` Integration custom repository in HACS.

A theme button controls the physical Nest only when its MQTT **Display theme**
selector is available. Otherwise, it changes the preview and says so. The
confirmed device state determines which theme is active.

## Artwork and room photos

All Plumage themes share a dimensional artwork catalogue. The integration
chooses an image from the entity's domain, device class, icon, name and device
metadata. Doors, gates, garage doors and curtains use open or closed images
that follow their state. Solar measurements, appliances, networking devices,
weather warnings and notifications have specific artwork where recognized.
Unrecognized entities keep a generic image or their Home Assistant icon.

The thermostat's own card uses its Home Assistant area's photo when available.
Entity area assignments take priority over device assignments. An unassigned
Nest, or an assigned area without a usable image, keeps the Nest artwork.
The photo is cropped square and feathered into a
transparent circular edge, so it blends into every theme. Removing or replacing
the area photo updates the card automatically. Room photos remain on the local
HA/MQTT connection and are never included in this repository.

Read-only cards also support vacuums, people and trackers, water heaters,
remotes, calendars, shopping lists, valves, humidifiers, sirens and other
status entities. Displaying these cards does not add device control actions.
Thaw protocol 22 adds the new device themes and artwork/photo references;
older firmware continues using its existing screens and embedded images.

## Replace an existing Fledge installation

Stop Home Assistant before modifying its stored configuration. The migration
keeps configuration-entry IDs, selected cards and their settings, actual entity
IDs, device IDs and restored helper state. It renames the integration domain,
registry platform, services and dashboard card references, and canonicalizes
Plumage's synthetic card references within saved options.

```sh
python3 migrate_config.py --config /path/to/home-assistant
python3 migrate_config.py --config /path/to/home-assistant --apply
```

The first command reports the planned changes. The second saves the original
files under `.storage/plumage-migration-backup-<timestamp>` and writes them
atomically. Replace `custom_components/fledge` with `custom_components/plumage`
from this directory, then start Home Assistant. Open **Plumage** in the sidebar.
Any HACS record for the old Fledge integration should be removed so it does not
reinstall the old component on a later update.

## Firmware compatibility

The panel's help buttons open the companion's bundled guide at
`/plumage_static/help.html`. The guide is maintained with this vendored copy.
Saved synthetic IDs migrate to `plumage_face.<key>`, `plumage_focus.focus` and
`climate.plumage_own_card` when the integration loads. Actual Home Assistant
entity IDs, card positions, labels, unknown option fields and nested sensor or
action targets remain intact. Battery picture references follow their face.
If both spellings of a map key exist, disjoint settings are merged and the
canonical value wins a conflict. Existing card positions are not deduplicated.

Thaw advertises a retained JSON feature roster on
`nestlocal/<serial>/ui/capabilities`. The panel uses it to hide or disable
features not implemented by that build, including Fledge's alternate heating
control and thermostat-role switches. Earlier Fledge firmware builds without a roster
continue using their protocol version and MQTT-discovered entities.

The `paired_sensors` capability distinguishes physical Nest sensor support
from the virtual external thermometer. A physical sensor's Temperature source
entity does not, on its own, mean the Nest can accept readings from Home
Assistant. An enabled virtual external thermometer has an External temperature
entity. Thaw's current sensor implementation allows existing paired Nest
sensors alongside that thermometer.

Thermostat sensors, settings, schedules and software updates continue through
Thaw's native integrations. This companion does not replace the update engine
or change its signing key.

## MQTT card interface

The prefix is `nestlocal` and `<serial>` identifies a single thermostat.

| Topic                     | Direction | Payload                                    |
| ------------------------- | --------- | ------------------------------------------ |
| `<base>/set/ui`           | HA → Nest | Retained JSON card configuration and state |
| `<base>/ui/command`       | Nest → HA | JSON action for one configured entity      |
| `<base>/ui/protocol`      | Nest → HA | Retained integer protocol version          |
| `<base>/ui/capabilities`  | Nest → HA | Retained JSON feature roster               |
| `<base>/set/art/<entity>` | HA → Nest | Image bytes; retained for card artwork     |
| `<base>/ui/theme`         | Nest → HA | Retained confirmed display theme           |
| `<base>/set/ui_theme`     | HA → Nest | Requested display theme                    |
| `<base>/set/focus`        | HA → Nest | Focus timer command                        |
| `<base>/focus`            | Nest → HA | Retained Focus timer state                 |
| `<base>/focus/event`      | Nest → HA | Focus timer event                          |
| `<base>/set/alert`        | HA → Nest | Notification JSON                          |
| `<base>/set/alarm_result` | HA → Nest | Alarm action result                        |
| `<base>/set/glance_try`   | HA → Nest | Temporary glance preview                   |

Protocol 21 adds explicit media power and lock actions. Commands are limited
to the entities selected for the Nest and the services supported by their cards.

## Development

From the repository root:

```sh
python3.14 -m venv .venv
.venv/bin/pip install -r requirements_test.txt
.venv/bin/pytest -q
node --check custom_components/plumage/frontend/plumage-panel.js
node --check custom_components/plumage/frontend/plumage-schedule-card.js
node tests/frontend_artwork_test.cjs
```

The JavaScript modules have no build step. The tests exercise the integration
against Home Assistant with a mocked MQTT transport.

## Source and licences

Based on [Fledge Home Assistant](https://github.com/sysmoon14/fledge-homeassistant)
at commit `2fc3bbda351d78e743b9a9156d4b2adb55b9ef7d`, with the project's panel,
controls and theme changes. Fledge was created by sysmoon14. The original
GPL-3.0 [licence](LICENSE) is retained. Font and Meteocons notices remain beside
the corresponding assets in `custom_components/plumage/frontend`.
