# Controller visual packs, renderer API 1

Thaw supplies the Nest's firmware, hardware controls and drawing runtime.
[Plumage](https://github.com/booyasatoshi/plumage) supplies controller
appearances and artwork from its
`custom_components/plumage/frontend/visual-packs` directory. The browser and
Nest consume the same versioned JSON definitions. Thaw has no compiled named
appearance presets or bundled illustration catalog. Missing content uses
neutral vector controls, fonts and icons.

A new appearance, palette, layout, illustration, font or vector glyph using
API 1 requires a Plumage content update and selection, without recompiling
Thaw. New renderer primitives or hardware behavior can require firmware work.
See [Plumage's authoring guide](https://github.com/booyasatoshi/plumage/blob/main/docs/VISUAL_PACKS.md)
for the schema, bindings and examples. API 1 provides bounded rectangles,
circles, lines, text, SVG paths, named icons, images and native-scene composition
on a canonical 480-unit canvas. Font roles, alignment, tracking, colors, sizes
and positions are pack data; packs can include custom TTFs, PNGs and glyph paths.

From Thaw 1.7.0, capability `native_background_image: true` adds a reserved
optional `images["native-background"]` resource using the existing API 1 PNG
format and limits. Native scenes composite it over `palette.background` across
the 480-unit canvas before native controls and alpha-faded room photos. The
image comes entirely from the external pack. Full-photo thermostat titles use
optional `palette.photo_text` (near-white fallback) over a generic dark top
contrast fade. Other labels keep the pack's text colors. No theme names,
background images or appearance palettes are compiled into Thaw.

## Runtime boundary

Packs draw an existing controller scene from its read-only display bindings.
They cannot issue commands, replace input handlers, change navigation, access
files/network, run scripts or change thermostat safety. Card ordering, IDs,
photos, weather, notifications, timers and schedules remain under the native
runtime. An absent scene uses neutral native controls. Declarative scenes can
use the same live artwork/photo bindings. Native fixed-position animation and
partial redraw optimizations are disabled when a supplied layout replaces
their scene. Battery feedback and display sleep remain under the native runtime.

## Own thermostat temperature readings

Thaw 1.13.5 adds card protocol **24** and the optional `thermostat_display`
schema-1 capability. Renderer API **1** is unchanged. Top-level `set/ui`
`temperature_display` chooses `current` (default) or `target` as the larger
reading; `show_time_to_temperature` defaults to `true`. Native climate scenes
label both readings, retain that choice while idle, and use the same layout
with an area photo or a pack's palette/backdrop. Off and Eco retain the current
reading and mode. Target adjustment and Home Assistant-controlled status
screens keep their existing behavior. Other climate cards are unchanged.

The compact Time to temp footer requires a reported future estimate and actual
heating or cooling. Existing schedule, hot-water boost and room labels take
priority when the footer is dense. No estimate or sensor source is inferred.
A fully declarative replacement scene continues to own its layout; the new
geometry applies to native climate scenes, including `{"op":"native"}`.

## Transport and persistence

Negotiate packs only when `ui/capabilities` explicitly reports
`visual_packs: true` and `renderer_api: 1`. Card protocol **23** and renderer
API **1** are unchanged in Thaw 1.6.1. `visual_pack_limits` advertises 1 MiB per
JSON pack, 16 KiB binary chunks, four installed packs and a 300-second transfer
session. Broker-authenticated clients send nonretained QoS 1 JSON commands to
`set/visual_pack`; retained commands are ignored. Subscribe to `ui/visual_pack`
before sending.

| Operation  | Fields besides `op`, `job`       | Result                                                                              |
| ---------- | -------------------------------- | ----------------------------------------------------------------------------------- |
| `status`   | none                             | Actual inventory/activation and any in-memory transfer offset                       |
| `begin`    | `sha256` lowercase hex, `bytes`  | Start a bounded transfer; repeating the same job/hash/size resumes                  |
| `chunk`    | `offset`, `data` standard base64 | Append at the acknowledged offset; identical duplicates are accepted                |
| `commit`   | `activate` boolean               | Verify complete size/hash/schema/resources and durably install; optionally activate |
| `activate` | `sha256`                         | Revalidate an installed blob and atomically select it                               |
| `reset`    | none                             | Deactivate the external pack and use neutral controls, retaining installed blobs    |

Use the same nonempty job for `begin`/`chunk`/`commit`. Each response echoes the
command job; do not treat MQTT PUBACK as activation. Reports include `api`,
`state`, `error`, `offset`, in-flight `sha256`/`bytes`, `installed` descriptors
and `active` descriptor or null. Each descriptor has `id`, `name`, `version`,
`sha256` and `bytes`. A pending/error selection never replaces acknowledged
active state in Plumage. A different `begin` supersedes a partial transfer;
reconnect recovery can start again after querying actual device status.

Validated bytes are stored by hash below `/media/data/thaw-visual-packs`, using
durable write/fsync/rename. The active pointer is replaced only after a complete
valid blob is durable. One active parsed pack and one transfer are held in
memory; four immutable blobs are retained on disk. A new commit evicts an
inactive blob at the bound. Startup validates stored content, loads the active
pack, discards partial transfer state and cleans orphan files. An invalid new
pack preserves the previous active pack. Missing/corrupt startup content uses
neutral controls and reports an error. An installed pack remains available
offline; thermostat control does not require Home Assistant to be connected.

Shared illustrations and photos also arrive through retained MQTT
`set/art/<key>` messages. Card artwork bindings, area photos, media album art
and camera images remain supported. Thaw does not substitute a bundled PNG when
supplied artwork is absent.

Capability `glance_line_artwork: true` also permits an optional `artwork` slug
on each `glance.lines[]` entry. Publish the matching PNG to
`set/art/@artwork/<slug>` before the card configuration. Native Main-style glance lines
render it at 44 by 44 units inside the existing 56-unit icon slot, preserving
RGB and alpha. Missing or cleared artwork uses the line's existing icon. This
is a card-protocol extension negotiated by capability; renderer API 1 scene
fields are unchanged and the firmware contains no weather image catalog.

SHA-256 detects transfer/storage corruption; it is not a publisher signature.
MQTT authentication and broker ACLs authorize these local data-only commands.
Firmware updates retain their separate signature verification.

## Upgrading to Thaw 1.6.1

The old Lua home-dial system and compiled named controller presets are removed.
The thermostat's Theme pickers, Home Assistant `_theme` and `_ui_theme`
selectors, `set/theme`, `set/ui_theme` and `theme_install` interfaces are retired.
The legacy Lua deployment clusters over Zigbee and Matter are no longer offered.
Select controller appearances in Plumage using renderer API 1.

Setup and updates delete the old Lua theme trees, renderer libraries, bindings,
saved theme preferences and artwork replacement directories. They preserve
`/media/data/thaw-visual-packs`, its active selection, MQTT-supplied artwork and
photos, and the clock preference. The neutral control renderer remains
available for recovery without restoring any removed appearance preset.

## Verification and rollout

Compilation and offline package/render checks are distinct from hardware
verification. Actual installed firmware and active-pack acknowledgement are
reported separately; publishing or choosing a pack alone does not establish
that a thermostat has installed or activated it.
