<div align="center">

<img src="assets/brand/thaw-wordmark-transparent.png" alt="Thaw — Nest thermostat with the Plumage feather" width="260">

# Thaw

**Local thermostat firmware and a physical Home Assistant controller, built from the Nest hardware you already own.**

[![Thaw release](https://img.shields.io/github/v/release/booyasatoshi/thaw?color=4285f4)](https://github.com/booyasatoshi/thaw/releases)
[![License: GPL v3](https://img.shields.io/badge/license-GPL--3.0-34a853)](LICENSE)
[![Companion: Plumage](https://img.shields.io/badge/Home_Assistant-Plumage-fbbc05)](https://github.com/booyasatoshi/plumage)

[Releases](https://github.com/booyasatoshi/thaw/releases) · [Plumage](https://github.com/booyasatoshi/plumage) · [Controller guide](docs/ha-panel/index.html) · [Building](BUILDING.md) · [Changes from upstream](#what-thaw-changes)

</div>

Thaw is an independently maintained **fork of [unfr0zen](https://github.com/unfr0zen/unfr0zen)**, with a controller substantially derived from [Fledge](https://github.com/sysmoon14/fledge). Its local thermostat, recovery and protocol foundation comes from unfr0zen; [Plumage](https://github.com/booyasatoshi/plumage) is the separate Home Assistant companion. The original projects retain credit for their work; see [credits and lineage](#credits-and-lineage).

This repository contains Thaw's firmware source, branding, signed releases and changes to display, interaction, sensors, power and updates. Thaw's releases are maintained separately; upstream does not maintain or endorse them. The Git history, source notices and licenses preserve the fork's ancestry.

> [!CAUTION]
> Initial installation rewrites the flash of the thermostat that controls heating and cooling. Keep a verified NAND backup and an alternative way to control the equipment while testing. Thaw is experimental software provided without warranty. Read [installation and recovery](#installation-and-recovery) and [disclaimers](#disclaimers) before modifying a device.

## Start here

- **Already running Thaw:** use a signed [Thaw release](https://github.com/booyasatoshi/thaw/releases). See [updates](#signed-updates-and-real-progress).
- **Want Home Assistant controls on the ring:** install [Plumage](https://github.com/booyasatoshi/plumage) and use its **Set up a Nest over USB** wizard. It configures Thaw and MQTT for the controller. See [controller setup](#home-assistant-controller).
- **Starting with a third-generation Nest:** open **Set up a Nest over USB** in Plumage and follow the [browser installation guide](docs/install/index.html). The wizard supplies the signed firmware; no local build is required.
- **Working on the project:** read [BUILDING.md](BUILDING.md), [the repository map](#source-layout) and [the derivative history](#release-history).

Published Thaw releases provide **signed third-generation (`diamond3`) OTA firmware**, update containers, checksums and provenance. Plumage supplies the authenticated browser wizard for first-time Gen 3 setup. Prebuilt Thaw desktop applications and official Thaw Gen 1, Gen 2 or Thermostat E release packages are not currently published. Additional platform implementations remain in the source; their release and hardware-validation scope is separate.

## Thaw and Plumage

| Component               | Responsibility                                                                                                                                                          | Distribution                                                                                                                                |
| ----------------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------- |
| **Thaw**                | Thermostat firmware, physical input/navigation, local HVAC bridge, sensor and power integration, persistence, drawing runtime, native hooks and signed firmware updates | This repository and [Thaw releases](https://github.com/booyasatoshi/thaw/releases)                                                          |
| **Plumage**             | Home Assistant integration, entity/card selection, previews, schedules, artwork and photo preparation, action dispatch, and canonical controller visual packs           | [Separate repository](https://github.com/booyasatoshi/plumage) and [independent releases](https://github.com/booyasatoshi/plumage/releases) |
| **Nest vendor runtime** | The existing native thermostat application and backplate control path                                                                                                   | Retained and integrated on the thermostat; Thaw is not a clean-room replacement for every Nest component                                    |

Thaw and Plumage have **separate version numbers**. Firmware version, companion version, card protocol and renderer API identify different things. Current controller source uses **card protocol 24** and **renderer API 1**, with capability reports for optional features.

A historical companion copy remains under `integrations/home-assistant/plumage`. Use the standalone Plumage release for installation and current companion documentation; the vendored copy is not a promise that both repositories are at the same release.

## How it works

Thaw keeps the local thermostat and protocol foundation from unfr0zen. The existing Nest application still handles the backplate and HVAC; `nestlocal` runs on the thermostat, provides the local service and exposes the configured network protocols. Thaw adds its physical controller runtime, with Plumage supplying Home Assistant cards and visual content over MQTT.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="assets/routes-dark.svg">
  <img src="assets/routes-light.svg" width="820" alt="Thaw replaces the thermostat's cloud service locally. Standard thermostat control uses MQTT, Matter or Zigbee; optional Plumage controller cards use MQTT. External temperature input is optional.">
</picture>

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="assets/overview-dark.svg">
  <img src="assets/overview-light.svg" width="820" alt="Inside the thermostat, nlclient controls the backplate and talks to local nestlocal. Thaw renders the physical controller with native display hooks. MQTT links it to Home Assistant and optional Plumage; Matter and the shared Thread or Zigbee radio provide other thermostat transports.">
</picture>

Diagrams adapted from **[unfr0zen's original connection and architecture illustrations](https://github.com/unfr0zen/unfr0zen/tree/main/assets)** by [will-tm](https://github.com/will-tm) and contributors. [Pinned originals, credits and Thaw changes](assets/diagrams/README.md) document their provenance. The adaptations show the controller and Plumage path alongside the inherited thermostat architecture. Radio/protocol availability depends on the model and configuration; Thread and Zigbee share the radio and are alternatives.

### Home Assistant integrations and USB

| Purpose                                                                | What is needed                                                                                                                                                                                |
| ---------------------------------------------------------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Control the thermostat and read its sensors in Home Assistant          | The configured standard **MQTT, Matter, ZHA or Zigbee2MQTT** path; MQTT discovers the thermostat automatically                                                                                |
| Use the Nest as a physical controller for other Home Assistant devices | **Plumage**, Thaw's separately installed companion, plus MQTT and an enabled Thaw panel                                                                                                       |
| Use upstream's extra schedule/calendar cards and management UI         | The optional **[unfr0zen Home Assistant integration](https://github.com/unfr0zen/homeassistant-unfr0zen)**, built on the existing transports; compatibility with Thaw is currently unverified |

The upstream custom integration and Plumage serve different purposes. Basic thermostat entities work through the standard Home Assistant integrations without either custom companion. Upstream's extension requires firmware already installed; it does not install firmware on a stock Nest.

**Initial installation on a stock thermostat still requires connecting the display to a computer over USB.** Home Assistant integrations communicate with the firmware after installation. Normal operation and supported signed OTA updates then use the network; an ongoing USB connection to a host is unnecessary. USB recovery remains available when needed. See [installation and recovery](#installation-and-recovery).

## What Thaw changes

The fork's unfr0zen baseline is commit [`80233e5`](https://github.com/unfr0zen/unfr0zen/commit/80233e5984b612ff9b1121fb8623a0a17c2777e5). The first public Thaw mainline controller integration is [`92af83a`](https://github.com/booyasatoshi/thaw/commit/92af83a89326bc8f5d2d4edd8867bf4714a3ebf3). The following comparison distinguishes retained foundations from derivative work.

| Area                      | Retained foundation                                                                                                                     | Thaw additions and changes                                                                                                                    |
| ------------------------- | --------------------------------------------------------------------------------------------------------------------------------------- | --------------------------------------------------------------------------------------------------------------------------------------------- |
| Recovery and installation | USB identification, recovery loaders, NAND backup/verify/restore, setup engine, desktop/CLI sources and rollback journals from unfr0zen | Panel setup/persistence, Thaw release/key selection, approved boot-artwork overlays and controller-native hook integration                    |
| Thermostat operation      | Native HVAC/backplate control, schedules, thermostat bridge and existing safety behavior                                                | Direct controller mode/target menus, explicit edit authorization, heat/cool bound guards and improved display/state reporting                 |
| Connectivity              | MQTT, Matter over Wi-Fi/Thread, Zigbee and their underlying radio implementations                                                       | MQTT-based controller protocol and Plumage integration; selected shared diagnostic and battery-reporting improvements                         |
| Physical interface        | Native Nest screen and protected equipment controls                                                                                     | Fledge-derived card controller, single-press secondary navigation, supplied artwork/photos, Focus, display handoff and local settings         |
| Appearance delivery       | Native display and drawing primitives                                                                                                   | Plumage supplies appearance packs and artwork; Thaw renders them with bounded transfer, validation, persistence and neutral recovery controls |
| Portable use              | Native power detection, battery-voltage reporting and sleep machinery                                                                   | USB wake policy, plug/unplug feedback, persistent clock format, shared and persisted battery estimates, and explicit unknown states           |
| Sensors                   | Existing physical sensors, paired-sensor selection and external-temperature support                                                     | Real detached-head reception/wake fixes, cold-start acknowledgement, ambient-light hooks and stock 6.5 discovery compatibility                |
| Updates                   | Signed manifest/bundle engine, file verification and protocol update containers                                                         | Independent Thaw signing/distribution and measured download, verification, installation and restart reporting                                 |
| Naming and migration      | Stable technical identifiers and native device identity                                                                                 | Thaw/Plumage product identity, no-overwrite legacy-state migration, version labels and stale MQTT discovery cleanup                           |

The controller and original Home Assistant companion are **substantially derived from [Fledge](https://github.com/sysmoon14/fledge) and [Fledge Home Assistant](https://github.com/sysmoon14/fledge-homeassistant)**. Integrating and extending that work is part of Thaw; it should not be mistaken for an entirely new controller written without those sources. Full [credits](#credits-and-lineage) appear below.

### Home Assistant controller

The optional controller turns the Nest's ring and front-button press into a local interface for selected Home Assistant entities. It runs alongside the native thermostat application, with explicit display/input ownership and handoff for protected native screens.

Supported controller content includes:

- Lights and groups: on/off, brightness, supported color/temperature controls and group members.
- Climate entities: temperature, supported operating modes, presets and equipment-specific controls.
- Media players: volume, playback, sources and available artwork.
- Covers and fans: supported position, speed, direction, oscillation and preset controls.
- Scenes, scripts and buttons; option/select entities; lock actions and alarm-system flows.
- Camera **stills**, notifications, clock/weather glance screens, read-only sensor/status faces and a local Focus timer.

Available actions follow actual entity and equipment capabilities. A camera card is not a live-video player, and a status face is not an implementation of every Home Assistant control domain.

Plumage selects and orders the cards, publishes supported state/artwork and dispatches entity actions requested by the thermostat. **Controller cards require MQTT and Plumage.** Having Matter or Zigbee thermostat control does not also provide these cards over those protocols.

The local Focus/Pomodoro timer has saved state, audible completion and Home Assistant commands/events. Its local timing can continue without Home Assistant; actions against external Home Assistant devices still require the connection and companion.

Local settings include automatic/manual brightness, the current Wi-Fi IPv4 address and persistent 12/24-hour clock selection. Controller settings and supported thermostat controls are available without making the native Nest settings interface the normal control surface.

Thaw 1.13.2 makes the third-generation Nest's own temperature dial more precise: each deliberate step changes the target by **1°F or 0.5°C** after entering EDIT. Queued turns are bounded, stopping does not replay leftover motion, and a pause or reversal clears it. Temperature edits with appearance packs also avoid repeated redraws of cards that are off screen, reducing adjustment delays.

The last validated screen configuration is saved locally, including screen order, wake behavior and Settings visibility/PIN policy, so an offline restart can restore it. Saved external card readings are last reported values; controlling Home Assistant devices still requires connectivity. When only this thermostat is available, it stays full size instead of scrolling through repeated copies. Waiting for Wi-Fi does not hold the processor awake indefinitely.

To change Wi-Fi on the thermostat, choose **Settings → More Nest settings → Network**. If the Settings card is unavailable, open the thermostat's own control menu, choose **Nest's dial**, then press for the original **Settings → Network** menu. Wi-Fi IP only displays the current address. Changing the network does not require a factory reset.

For setup and behavior, see the [controller guide](docs/ha-panel/index.html) and [Plumage documentation](https://github.com/booyasatoshi/plumage#readme).

### Navigation and explicit editing

From 1.6.1, secondary menus and lists use a single press:

| Gesture/context                                     | Behavior                                                                         |
| --------------------------------------------------- | -------------------------------------------------------------------------------- |
| Turn while browsing or viewing a primary value card | Browse the main card deck without changing the device's value                    |
| Short press on a card                               | Open its view or list                                                            |
| Turn inside Settings or a secondary list/menu       | Highlight an entry                                                               |
| Short press inside a list/menu                      | Select the entry, toggle it or open its value editor; Back/Done remain available |
| Turn in a value editor opened from a list           | Adjust that selected value                                                       |
| Press in a list-selected value editor               | Finish editing and return to the menu                                            |
| Hold on a primary value/control view                | Enter **EDIT** without immediately toggling a device or running an action        |
| Hold again, sleep, timeout or an interrupt          | End editing and discard values not already sent                                  |

On a thermostat with one known target, **holding enters temperature editing directly**. A short press on its selected view opens its control menu, including Mode. Heat–Cool uses explicit **Heating target** and **Cooling target** selection and preserves the existing minimum target separation. Emergency Heat is offered only when the native equipment reports that capability; auxiliary heat alone is not proof of Emergency Heat support.

Edit permission is cleared across changed card targets/PIN metadata, alerts, update screens and relevant handoffs. Physical button recognition preserves kernel event timing, merges ring/button events in order and emits a hold once. Releasing a hold cannot produce a second short press. Native safety alerts, security/PIN entry and explicitly opened native settings keep their protected handling.

This is intended to prevent an incidental ring turn from changing a thermostat, light or other device. It is not a replacement for equipment protections or sensible Home Assistant permissions.

### Themes, artwork and room photos

**Plumage supplies controller appearances and artwork.** Thaw 1.6.1 removes the old Lua home-dial system, compiled named presets, bundled illustration catalog and firmware Theme pickers. The retired Home Assistant `_theme` and `_ui_theme` selectors are removed too. Missing content uses neutral vector controls and icons.

Plumage supplies full-color device/weather artwork, transparency and state-specific images. Home Assistant area photos can become softly feathered thermostat/climate backgrounds, with current heating/cooling status composed over them. Removing a room photo restores supplied artwork when available, otherwise neutral controls. Media album images and camera stills keep their separate roles.

Thaw 1.3.1 corrected the MQTT transfer limit that had prevented some full 480 × 480 display images from arriving. Photo and artwork preparation belongs to Plumage; bounded decoding, caching and rendering belong to Thaw.

### Controller visual packs

Since **Thaw 1.4.0 / Plumage 1.3.0**, the companion owns the canonical controller scene definitions. A pack can carry layouts, palettes, fonts, PNGs and vector glyphs using renderer API 1's supported drawing primitives.

- Ordinary content changes using existing primitives do **not** require a firmware rebuild.
- The same versioned definitions drive companion previews and the native drawing runtime.
- Thaw negotiates capabilities, accepts bounded chunks and validates size, hash, schema and resources before durable activation.
- Failed content keeps the previously active pack; missing scenes or invalid startup content fall back to neutral controls.
- An installed valid pack remains available when Home Assistant is disconnected.
- Packs are **data only**: they cannot run scripts, issue device commands, replace navigation or access arbitrary files/network services.

Current advertised limits are 1 MiB per pack, 16 KiB binary chunks, four installed packs and a 300-second transfer session. SHA-256 verifies content integrity; broker authentication and ACLs authorize local delivery. This is distinct from firmware release signing.

Setup and updates remove the old Lua theme trees, renderer libraries, bindings, appearance preferences and artwork replacement directories. Installed Plumage packs, their active selection, supplied MQTT artwork/photos and the clock preference are retained. Current card protocol is **24**; renderer API **1** remains unchanged. New renderer primitives or hardware/input behavior can still require firmware work.

See [controller visual packs](docs/controller-visual-packs.md) and [Plumage's authoring guide](https://github.com/booyasatoshi/plumage/blob/main/docs/VISUAL_PACKS.md).

### Portable power and display behavior

Thaw adds a portable-controller power policy and feedback around the existing power/sleep infrastructure:

- Enable USB wake sources by default where the kernel exposes them.
- Debounce real power edges and show plug-in acknowledgement/chimes and a short charging confirmation.
- Consume the gesture that dismisses a charging/update screen, including its later button release.
- Show battery status and save a local 12/24-hour clock preference across restarts.
- Share battery readings across the controller, MQTT, Matter and Zigbee rather than deriving inconsistent values in each view.

Battery capacity/status is taken from hardware when available. Otherwise, a percentage is an **approximate voltage-derived estimate**, made only after battery-only settling and fresh stable samples. Settling includes time spent suspended. A settled estimate survives restart and can be retained while USB is connected; charging voltage is not treated as a new capacity measurement.

Before a trustworthy first estimate exists, unknown is shown explicitly. Only an explicit hardware Full status establishes a full-charge indication. Thaw does not add a calibrated fuel gauge or promise a particular battery runtime.

### Real sensor reception and diagnostics

For supported third-generation native layouts, Thaw's detached-head work retains real sensor reception and presence-wake behavior without pretending that the head is attached to a base or changing relay outputs.

The changes include disabling obsolete simulation flags, acknowledging actual cold-start pin reports, retaining native sleep/wake configuration, restoring real motion/near telemetry and reading native ambient-light samples. Stock 6.5 discovery support extends the structural validation used before applying those hooks. Physical base detection and attached HVAC operation stay distinct from controller-only display use.

Short motion/near event holds are distinct from the thermostat's longer-lived occupancy estimate; these indicators should not be treated as interchangeable presence readings.

Home Assistant diagnostics were also clarified:

| Entity/report        | Meaning or correction                                                                                                                  |
| -------------------- | -------------------------------------------------------------------------------------------------------------------------------------- |
| **Thermostat**       | Named climate control; its reported current native mode is included when detached capability metadata would otherwise leave it Unknown |
| **Thaw version**     | Update entity name includes the actual installed Thaw version                                                                          |
| **Battery**          | Honest measured/estimated/unknown state, separate from voltage and external-power detection                                            |
| **System resumes**   | Existing `wakes` identity, accurately named for CPU resumes                                                                            |
| **Screen wakes**     | Measured physical backlight off-to-on transitions, excluding startup-already-lit and repeated wake requests                            |
| **Sunblock enabled** | Saved compensation policy                                                                                                              |
| **Sunblock active**  | Compensation currently taking place; enabled and active are different states                                                           |
| Retired entries      | Known stale duplicate/Fledgeling updater, unused prerelease/role controls and a separate unmeasured infrared sensor                    |

Supported entity IDs and user preferences are preserved. Fledgeling is a historical updater label, not another application that must be separately installed or maintained. Retiring the unsupported infrared entry does not remove the measured ambient-light channel.

Existing official Nest Temperature Sensor associations and the optional external-temperature input are retained from upstream. **New official-sensor onboarding is not implemented by this derivative.** On Gen 3, physical sensors pause while a Matter Bluetooth commissioning window borrows the shared chip; the sensor relay resumes afterwards. External-temperature input can coexist with the paired sensors.

### Persistence and compatibility

Thaw uses `thaw-*` persistent controller state for supported preferences, Focus and restart history. Startup migrates those older controller files without overwriting newer Thaw state; conflicting older data is archived and failures keep the old data available. The removed theme preferences and artwork replacement directories are deleted during setup/update instead. Plumage separately migrates eligible integration/card references while preserving real Home Assistant entity and configuration identities.

Technical compatibility names are intentional. The executable and many crates remain `unfr0zen`; the device service remains `nestlocal`; existing MQTT base topics, installed paths and update-entity IDs retain their established forms. These identifiers are not a claim that Thaw is an upstream release. Do not rename them in working configuration examples just to match the product logo.

Thaw deliberately does not enable the alternate Fledge Home Assistant heating-demand/hot-water-demand engine or its “Act as a thermostat” role override. The current capability reports mark those controls unavailable, and Plumage hides them. Local thermostat regulation remains with the retained thermostat runtime.

## Supported hardware and validation scope

| Hardware                                    | Inherited thermostat/recovery source | Thaw controller setup | Thaw release/validation scope                                                |
| ------------------------------------------- | ------------------------------------ | --------------------- | ---------------------------------------------------------------------------- |
| Nest Learning Thermostat Gen 3 (`diamond3`) | Yes                                  | Yes                   | Published signed OTA packages; primary hardware validation                   |
| Nest Learning Thermostat Gen 2 (`j49`)      | Yes                                  | Source path present   | No current Thaw release package or equivalent Thaw hardware-validation claim |
| Nest Learning Thermostat Gen 1 (`diamond`)  | Yes, with upstream limitations       | No                    | Inherited source only                                                        |
| Nest Thermostat E (`onyx`)                  | Yes                                  | No                    | Inherited source only                                                        |
| Gen 4 and other models                      | No supported implementation          | No                    | Unsupported                                                                  |

Thaw development has exercised third-generation native bases **6.2-27, 6.3-5 and 6.5-14**. This is not a claim that every vendor image, controller gesture, battery scenario or protocol combination is fully validated. Structural discovery and host regression tests are separate from physical-device testing. Upstream's broader tested-firmware matrix remains an **upstream** record, not Thaw controller certification.

The underlying source retains MQTT, Matter over Wi-Fi/Thread, Zigbee, external-temperature input and optional Doom where supported by the device. Controller cards are narrower in scope. Thread and Zigbee require exclusive ownership of the onboard radio; on applicable European models either can replace the wireless Heat Link connection. Gen 1 has no Zigbee, Matter-over-Thread or USB shell. Consult the [integration reference](docs/integrations/index.html) before choosing a configuration.

## Installation and recovery

### Distribution status

The [Thaw releases page](https://github.com/booyasatoshi/thaw/releases) is the firmware distribution source. Current Gen 3 releases contain:

| Asset                               | Purpose                                                      |
| ----------------------------------- | ------------------------------------------------------------ |
| `unfr0zen-ota-diamond3-vX.Y.Z.tgz`  | Signed setup/update bundle                                   |
| `unfr0zen-diamond3-vX.Y.Z.ota`      | Protocol update container                                    |
| `unfr0zen-zigbee-ota.json`          | Zigbee2MQTT update index                                     |
| `thaw-release.pub`                  | Public release-verification key                              |
| `thaw-vX.Y.Z-build-provenance.json` | Source, retained/rebuilt payload and verification provenance |
| `SHA256SUMS`                        | Release-asset checksums                                      |

These are not Windows/macOS/Linux application archives. The desktop/CLI source is retained, but **prebuilt Thaw desktop installers are not published**. Its self-update code cannot find desktop assets that are not in the release. Upstream desktop downloads belong to upstream and do not establish a Thaw installation or enroll Thaw's update key.

### First-time USB setup

For a third-generation Nest, Plumage can launch the existing Thaw browser wizard
from **Set up a Nest over USB**. Open Home Assistant over HTTPS in a desktop
browser with WebHID, WebUSB and Web Serial support, and connect the USB data cable
to that computer. Plumage serves the authenticated browser installer package
and checks for the latest stable signed Gen 3 firmware at the start of each new
setup session. No platform-specific desktop executable is required for this path.

The wizard installs or reflashes Thaw, preserving saved Nest settings. Follow
the illustrated USB setup instructions, choose the Wi-Fi network and room when
asked, and allow new browser connections when prompted. Keeping saved Wi-Fi is
an explicit choice. The wizard checks device identity through the USB stages;
Plumage supplies its MQTT connection and automatically enrolls only after
verified installed files and fresh matching boot/version reports. Reinstalling
Thaw reuses an existing serial-based Plumage entry and retains its settings.
The completion screen opens that Nest's Plumage editor.

The source-built tools remain available for other supported models and recovery:

1. Read [BUILDING.md](BUILDING.md) and build the Thaw checkout, including its firmware assets.
2. Use a USB **data** cable: Gen 1 uses mini-USB; Gen 2/3 use micro-USB. Recovery access varies by generation; Gen 1 requires opening the device.
3. Make and verify a NAND backup before setup, then keep it somewhere independent of the device.
4. Install the chosen MQTT/protocol configuration with the Thaw-built tools. Initial Thaw setup enrolls the Thaw release key.
5. For controller cards, enable `--panel` with MQTT, install standalone Plumage in Home Assistant and select the supported entities.

The recovery GUI is part of the inherited tool source. **Panel enablement is currently exposed in the CLI, not as a GUI setup checkbox.** The setup engine persists the enabled panel option through later device updates.

Example for a supported Gen 3 unit, after building and preparing USB access:

```sh
./target/release/unfr0zen --device diamond3 --mqtt tcp://mqtt.example:1883 --panel
```

Add the broker's authentication/TLS options from `--help` as appropriate. The example is not a complete production broker configuration.

The source-built binary is still named `unfr0zen` (`unfr0zen.exe` on Windows). On macOS the packaged executable is inside `dist/unfr0zen.app/Contents/MacOS/unfr0zen`; its product display name and icons are Thaw. CLI mode is available on Linux/macOS; Windows retains the GUI source path.

For cabling, platform drivers, recovery entry and first-generation disassembly, use the [inherited installation reference, maintained here as Thaw documentation](docs/install/index.html). It does not imply that current Thaw desktop archives exist.

<details>
<summary>Linux USB access</summary>

Run the recovery tools as a normal user after configuring USB access. The `70-` prefix lets the rule run before systemd's seat rules. A headless/SSH session may need a suitable USB-access group rather than the local-seat ACL.

```sh
sudo tee /etc/udev/rules.d/70-unfr0zen.rules > /dev/null <<'RULES'
# i.MX ROM, recovery U-Boot and supported application/initramfs interfaces
ATTRS{idVendor}=="15a2", ATTRS{idProduct}=="0071", TAG+="uaccess", ENV{ID_MM_DEVICE_IGNORE}="1"
ATTRS{idVendor}=="15a2", ATTRS{idProduct}=="007d", TAG+="uaccess", ENV{ID_MM_DEVICE_IGNORE}="1"
ATTRS{idVendor}=="18d1", ATTRS{idProduct}=="4ee0", TAG+="uaccess", ENV{ID_MM_DEVICE_IGNORE}="1"
ATTRS{idVendor}=="18d1", ATTRS{idProduct}=="4ee2", TAG+="uaccess", ENV{ID_MM_DEVICE_IGNORE}="1"
ATTRS{idVendor}=="0525", ATTRS{idProduct}=="a4a7", TAG+="uaccess", ENV{ID_MM_DEVICE_IGNORE}="1"
ATTRS{idVendor}=="0525", ATTRS{idProduct}=="a4a8", TAG+="uaccess", ENV{ID_MM_DEVICE_IGNORE}="1"
ATTRS{idVendor}=="0525", ATTRS{idProduct}=="b4a4", TAG+="uaccess", ENV{ID_MM_DEVICE_IGNORE}="1"
ATTRS{idVendor}=="2464", ATTRS{idProduct}=="0030", TAG+="uaccess", ENV{ID_MM_DEVICE_IGNORE}="1"
ATTRS{idVendor}=="2464", ATTRS{idProduct}=="0031", TAG+="uaccess", ENV{ID_MM_DEVICE_IGNORE}="1"
ATTRS{idVendor}=="2464", ATTRS{idProduct}=="0054", TAG+="uaccess", ENV{ID_MM_DEVICE_IGNORE}="1"
# OMAP boot ROM and Gen 1/2 application interfaces
ATTRS{idVendor}=="0451", ATTRS{idProduct}=="d00e", TAG+="uaccess", ENV{ID_MM_DEVICE_IGNORE}="1"
ATTRS{idVendor}=="2464", ATTRS{idProduct}=="0001", TAG+="uaccess", ENV{ID_MM_DEVICE_IGNORE}="1"
ATTRS{idVendor}=="2464", ATTRS{idProduct}=="0002", TAG+="uaccess", ENV{ID_MM_DEVICE_IGNORE}="1"
RULES
sudo udevadm control --reload-rules
sudo udevadm trigger
```

Reconnect the device afterwards. If its USB identity is visible but access is denied, see the installation reference for group-based permissions. On Windows, the source-built application may request installation of the boot-ROM WinUSB driver; recovery ACM interfaces must use the correct USB composite driver rather than an unrelated Android driver.

</details>

### Backup and recovery

The GUI Backups page and CLI `backup`, `verify` and `restore` commands come from the recovery foundation. The setup flow can back up the whole NAND before installation; a verified original backup is the route back to that device's stock state. Use each command's `--help` for the exact arguments.

Keep logs and device images private. An OTA package is not a personal NAND backup. Installation and recovery require the correct hardware/firmware path; a successful host build does not prove that a flash operation is safe on an untested model.

## Signed updates and real progress

An enrolled Thaw installation uses the **Thaw release key**, not the upstream release key. The inherited bundle engine verifies the manifest, signature, payload digests, device and applicable version policy. Published Thaw bundles remain signed; older builds may have an explicit developer option for unsigned updates, which is not the normal distribution path.

Existing MQTT, Matter and Zigbee update-container mechanisms are retained where supported. For the MQTT controller path, Home Assistant exposes a Thaw update entity; Plumage provides the companion update interface. A package URL on the local network can be used when the thermostat cannot download from the release host. File names and protocol identifiers retain their compatibility names.

Since **Thaw 1.4.1 / Plumage 1.3.2**, progress separates:

1. **Downloading:** accepted bytes against the HTTP response's declared size; unknown length stays indeterminate.
2. **Verifying:** package structure, release signature, device and compatibility checks.
3. **Installing:** real engine milestones such as native runtime construction, file writes and readback verification.
4. **Restarting:** installation succeeded and a restart was requested.
5. **Complete, interrupted or error:** completion requires a matching installed version after a persisted restart-stage record.

**100% downloaded does not mean installation is complete.** Installation phases do not receive an invented overall percentage. Real progress and publication/contact timestamps are separate, so a heartbeat is not mistaken for new bytes or an installation milestone. Loss of contact alone does not establish either success or a bricked device.

The native progress overlay is independent of the selected visual pack and wakes/keeps the display awake when it can take display ownership. Native safety prompts and other protected owners retain priority. HTTP transfer is needed for the download byte counter; an SCP/SSH copy bypasses it. Older firmware cannot retroactively show detailed progress during the update that first installs this feature.

Read the [update-progress reference](docs/update-progress.md) for MQTT fields and restart handling. Rebuilding repository logos does not rewrite existing signed releases or update a thermostat by itself.

## Thaw branding

Thaw uses the approved shared **Nest-and-Plumage-feather** artwork: a dimensional Nest thermostat with the large blue, teal and coral feather. The master has a transparent background. It replaces the previous ice-lettering design in the README, application/site icons, native account/menu graphics, terminal artwork and supported recovery assets.

The selected master, exports and provenance are documented in [assets/brand/README.md](assets/brand/README.md). Application/site icons, native menu/account graphics, terminal artwork and supported splash/recovery assets are derived from that shared design. Legacy asset filenames and installed native image paths can remain for compatibility.

Thaw 1.13.4 adds an early startup draw of the approved Nest-and-feather image before the native application starts, with kernel Google G suppression on supported Gen 3 boot configurations. The vendor-signed kernel stays intact. A brief blank interval can precede the startup image while the userspace renderer becomes available. Boot artwork remains separate from Plumage controller appearances. Host checks verify image decoding, placement, framebuffer bounds and boot configuration; physical appearance is verified separately after installation. Existing units receive these changes through a signed firmware update, and immutable older releases retain their original contents.

## Thermostat temperature display

Thaw 1.13.5 adds a configurable thermostat card with **Current** as the large reading by default and **Set to** beneath it. Plumage can select the set temperature as the larger reading instead; the choice stays in place while idle. Off and Eco keep the available current temperature visible with the mode below. Turning the ring still opens the target-focused adjustment screen, with the existing limits and control rules.

A **Time to temp** line appears by default only while heating or cooling with a reported future estimate. It is omitted when no valid estimate exists, when disabled, or when schedule, hot-water boost and room labels fill the footer. Installed native visual packs and area photos use the same readings and labels. Home Assistant-controlled status screens and other climate cards retain their existing behavior.

Card protocol **24** advertises the optional `thermostat_display` schema-1 capability. Its `temperature_display` values are `current` and `target`; `show_time_to_temperature` reports support for the estimate toggle. The top-level `set/ui` fields have defaults `"temperature_display":"current"` and `"show_time_to_temperature":true`. Older firmware needs an update before these controls can affect its screen. Renderer API **1** is unchanged.

## Release history

Thaw and Plumage releases are independent. This table records **Thaw** milestones rather than treating companion-only changes as firmware releases.

| Thaw                                                              | Main derivative changes                                                                                                        |
| ----------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------ |
| [1.0.0](https://github.com/booyasatoshi/thaw/releases/tag/v1.0.0) | Fledge-derived controller/companion integration, Thaw release signing/source selection and initial boot artwork                |
| [1.0.1](https://github.com/booyasatoshi/thaw/releases/tag/v1.0.1) | Native brightness and Wi-Fi address settings                                                                                   |
| [1.2.0](https://github.com/booyasatoshi/thaw/releases/tag/v1.2.0) | Portable charging feedback, USB wake policy and persistent clock format                                                        |
| [1.2.1](https://github.com/booyasatoshi/thaw/releases/tag/v1.2.1) | Real sensor/default approach-wake behavior and simulation-flag cleanup                                                         |
| [1.2.2](https://github.com/booyasatoshi/thaw/releases/tag/v1.2.2) | Detached sensor reception and sleep/wake corrections                                                                           |
| [1.2.3](https://github.com/booyasatoshi/thaw/releases/tag/v1.2.3) | Cold-start sensor acknowledgement and portable battery/unplug feedback corrections                                             |
| [1.3.0](https://github.com/booyasatoshi/thaw/releases/tag/v1.3.0) | Room-photo composition and HVAC-status presentation                                                                            |
| [1.3.1](https://github.com/booyasatoshi/thaw/releases/tag/v1.3.1) | Full-display MQTT image transfer correction                                                                                    |
| [1.3.2](https://github.com/booyasatoshi/thaw/releases/tag/v1.3.2) | Real motion/near/ambient telemetry; subsequent source work adds stock 6.5 discovery compatibility                              |
| [1.4.0](https://github.com/booyasatoshi/thaw/releases/tag/v1.4.0) | Controller visual packs, renderer API 1 and card protocol 23                                                                   |
| [1.4.1](https://github.com/booyasatoshi/thaw/releases/tag/v1.4.1) | Native Thaw identity and measured firmware update progress                                                                     |
| [1.5.0](https://github.com/booyasatoshi/thaw/releases/tag/v1.5.0) | Explicit editing, thermostat mode/range controls, battery/wake reporting and MQTT diagnostic cleanup                           |
| [1.5.1](https://github.com/booyasatoshi/thaw/releases/tag/v1.5.1) | Local secondary navigation, direct thermostat hold-to-edit and timestamped, once-only physical button handling                 |
| [1.6.1](https://github.com/booyasatoshi/thaw/releases/tag/v1.6.1) | Single-press lists and equipment controls; remove legacy themes, presets, artwork and selectors; retain external Plumage packs |

The earlier compiled-preset and shared-art expansion is part of the repository's history; its bundled appearances and illustration assets were removed in 1.6.1. The [full Git history](https://github.com/booyasatoshi/thaw/commits/main/) and individual release provenance record the exact source and retained/rebuilt payloads. Documentation and branding on `main` can be newer than the latest numbered firmware release.

## Source layout

| Path                                         | Role                                                                                             |
| -------------------------------------------- | ------------------------------------------------------------------------------------------------ |
| `crates/nestlocal`                           | On-device service: thermostat/cloud bridge, protocols, controller, sensors, power and updates    |
| `crates/nestlocal-theme`                     | Historical Lua/native home-dial engine source; not built, packaged or installed by Thaw firmware |
| `crates/thaw-pixels`                         | Controller pixel/rendering support                                                               |
| `crates/unfr0zen-core`                       | Firmware structure, native patch discovery, setup, bundle verification and recovery primitives   |
| `crates/unfr0zen-apply`                      | On-device setup/update engine                                                                    |
| `crates/unfr0zen-host`                       | USB workflows, embedded assets, bundle assembly and host orchestration                           |
| `crates/unfr0zen-cli`, `crates/unfr0zen-gui` | Source-built recovery/setup interfaces                                                           |
| `platform/`                                  | Native screen hooks, boot/recovery components, radio, wake and device-specific build sources     |
| `assets/`                                    | Thaw branding, boot images, fonts and diagrams                                                   |
| `docs/`                                      | Installation, integration and protocol reference sources                                         |
| `integrations/`                              | Existing Matter/Zigbee/HA integration material and the historical companion snapshot             |
| `utils/`                                     | Firmware/build/packaging helpers, artwork export and bundle signing                              |

### Building and checking changes

Start with [BUILDING.md](BUILDING.md) for platform dependencies and firmware prerequisites. The executable/crate compatibility names remain unchanged:

```sh
git submodule update --init
utils/build-firmware.sh
cargo build --release -p unfr0zen-gui
cargo run -p unfr0zen-gui -- --help
```

Relevant existing checks include:

```sh
cargo test --workspace --locked
cargo clippy --workspace --locked --all-targets -- -D warnings
pre-commit run --all-files
clang -std=c11 -Wall -Wextra -Werror platform/common/nlclient/tests/custom_flow_test.c -o /tmp/custom-flow-test
/tmp/custom-flow-test
python3 -m pytest platform/common/radio/tests
```

Run the checks appropriate to the changed subsystem. Native binary-patch verification can require private stock samples; see [the native test guide](platform/common/nlclient/tests/README.md). Report compilation, host regression results and real-device verification separately. Do not publish stock dumps, signing keys, pairing records, network credentials, user photos or private logs as test fixtures.

### Documentation map

- [Controller setup and behavior](docs/ha-panel/index.html)
- [Integration options and configuration](docs/integrations/index.html)
- [MQTT, Matter and Zigbee reference](docs/protocols/index.html)
- [Controller visual packs](docs/controller-visual-packs.md)
- [Measured firmware progress](docs/update-progress.md)
- [Branding sources and exports](assets/brand/README.md)
- [Website sources/local preview](docs/README.md)
- [Standalone Plumage documentation](https://github.com/booyasatoshi/plumage#readme)

The HTML references above are repository sources; this README does not claim that a separately hosted Thaw documentation domain is available.

## Troubleshooting and contributions

**USB discovery:** check the data cable, the actual device USB port, the platform driver and Linux permissions before changing recovery code. A European stand/Heat Link power port is not the display's recovery data port.

**No controller cards:** confirm that this is a panel-capable Thaw build, the panel was enabled with MQTT, and standalone Plumage is installed and publishing compatible card state. A base MQTT thermostat entity alone is not the physical card interface.

**Unknown or offline data:** distinguish an unsupported measurement, a temporarily missing report and an actual disconnect. Check the reported version, capability, power and contact timestamps. Voltage is not a hardware capacity gauge; enabled Sunblock is not proof of active compensation; a system resume is not a screen wake.

**Updates:** use the correct Thaw-signed package for the device. Inspect the actual installed version and update phase when contact returns before starting another update. The last cached packet cannot establish the current state of an unreachable device.

This repository currently has no enabled issue tracker. Do not treat upstream's issue tracker, Discord or funding links as Thaw support channels. Contributions can use [Thaw pull requests](https://github.com/booyasatoshi/thaw/pulls); retain focused changes and clear validation evidence. The inherited [contribution guide](CONTRIBUTING.md) contains additional development conventions, while this repository's instructions and product scope take precedence.

## Credits and lineage

Thaw's independent direction rests on substantial work by others:

- **unfr0zen** — [the upstream project](https://github.com/unfr0zen/unfr0zen) and [will-tm](https://github.com/will-tm), for the recovery/setup tools, local thermostat service, native integration, protocols and their continuing development.
- **Fledge** — [sysmoon14/fledge](https://github.com/sysmoon14/fledge) and [sysmoon14/fledge-homeassistant](https://github.com/sysmoon14/fledge-homeassistant), for the controller and original Home Assistant companion foundations integrated into Thaw/Plumage.
- **Plumage** — [the independently maintained companion](https://github.com/booyasatoshi/plumage), where current companion UI, entity preparation and visual-pack content live.
- **U-Boot (i.MX)** — [NXP](https://github.com/nxp-imx/uboot-imx).
- **BusyBox** — [the BusyBox project](https://busybox.net).
- **rs-matter** — [Project CHIP](https://github.com/project-chip/rs-matter).
- **OpenThread** — [the OpenThread project](https://github.com/openthread/openthread).
- **Gecko SDK / EmberZNet** — [Silicon Labs](https://github.com/SiliconLabs/gecko_sdk).
- **doomgeneric** — [ozkl](https://github.com/ozkl/doomgeneric); **DOOM** — [id Software](https://github.com/id-Software/DOOM).
- **Official loader** — [evan-hoddinott](https://github.com/evan-hoddinott).
- **Cuckoo loader** — [ajb142](https://github.com/ajb142) and [guyman70718](https://github.com/guyman70718).
- Retained fonts, vector icons and installation photographs keep their individual author/license notices beside the relevant assets. See [brand assets](assets/brand/README.md) and the integration's artwork/license files. The removed bundled illustrations' [historical credits](https://github.com/booyasatoshi/thaw/blob/4d36159f468d04fa04d36bdb4a87e39b80e8e0f2/crates/nestlocal/src/ui/illustrations/README.md) remain in Git history.

Thaw is based on these projects; it does not claim their work as newly authored here. Upstream notices and third-party licenses remain in the source.

## License

Thaw's derivative code is distributed under the [GNU General Public License v3.0](LICENSE), with the inherited license and copyright notices retained. Third-party components keep their own terms, including U-Boot and patches (GPL-2.0+), BusyBox (GPL-2.0), doomgeneric (GPL-2.0), the `zbwake` module (GPL-2.0), bundled fonts and artwork licenses. `DOOM1.WAD` is id Software's shareware episode and retains its shareware terms.

## Disclaimers

Thaw is provided **as is, without warranty**. Modifying or restoring a thermostat can cause loss of data, an unbootable device or incorrect heating/cooling operation. You are responsible for the equipment and the installation you choose to run.

- Modification may void the device warranty and affect vendor services.
- The inherited Matter implementation uses a test vendor ID/attestation; it is not a certified commercial Matter product.
- Thaw is not affiliated with, endorsed by or sponsored by Google LLC, Nest Labs, or the upstream projects it derives from. Nest and Nest Learning Thermostat are Google trademarks.
