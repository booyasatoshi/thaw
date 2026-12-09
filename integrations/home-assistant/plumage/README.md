# Plumage for Home Assistant

This optional companion puts Home Assistant controls on a Nest running Thaw's
panel extension. It includes Porcelain and Aurora previews, device artwork,
media power controls, door lock actions, light colour controls, and sensor,
weather and status cards.

Plumage uses its own Home Assistant integration domain, services, sidebar and
frontend modules. It keeps the Nest's existing MQTT card protocol and saved
card identifiers, so the thermostat does not need reflashing for this rename.

## Install

Use Home Assistant 2026.3 or later with MQTT configured and a Thaw build that
has panel support enabled. Connect both to the same MQTT broker.

1. Copy this directory's `custom_components/plumage` folder to
   `custom_components/plumage` in your Home Assistant configuration directory.
2. Restart Home Assistant.
3. Open **Settings → Devices & services → Add integration → Plumage** and select
   the Nest, or accept its MQTT discovery entry.
4. Open **Plumage** in the sidebar to select and arrange cards.

This bundled directory is installed manually. Adding the Thaw repository to HACS does not install a
component nested inside this directory.

A theme button controls the physical Nest only when its MQTT **Display theme**
selector is available. Otherwise, it changes the preview and says so. The
confirmed device state determines which theme is active.

## Replace an existing Fledge installation

Stop Home Assistant before modifying its stored configuration. The migration
keeps configuration-entry IDs, selected cards, options, entity IDs, device IDs
and restored helper state. It renames the integration domain, registry platform,
services and dashboard card references.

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

From this directory:

```sh
python3.14 -m venv .venv
.venv/bin/pip install -r requirements_test.txt
.venv/bin/pytest -q
node --check custom_components/plumage/frontend/plumage-panel.js
node --check custom_components/plumage/frontend/plumage-schedule-card.js
```

The JavaScript modules have no build step. The tests exercise the integration
against Home Assistant with a mocked MQTT transport.

## Source and licences

Based on [Fledge Home Assistant](https://github.com/sysmoon14/fledge-homeassistant)
at commit `2fc3bbda351d78e743b9a9156d4b2adb55b9ef7d`, with the project's panel,
controls and theme changes. Fledge was created by sysmoon14. The original
GPL-3.0 [licence](LICENSE) is retained. Font and Meteocons notices remain beside
the corresponding assets in `custom_components/plumage/frontend`.
