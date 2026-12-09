# Controller visual packs, renderer API 1

Thaw supplies the Nest's firmware, hardware/control layer and reusable drawing
runtime. [Plumage](https://github.com/booyasatoshi/plumage) owns the canonical
controller appearances in its `custom_components/plumage/frontend/visual-packs`
directory. The browser and Nest consume the same versioned JSON definitions.
No per-pack enum or firmware whitelist is used. The existing native themes,
glyphs and artwork remain offline/recovery fallbacks.

An ordinary new theme, palette, layout, illustration, font or vector glyph using
API 1 requires a content/Plumage update and selection, without recompiling Thaw.
New renderer primitives or hardware behavior can still require firmware work.
See [Plumage's authoring guide](https://github.com/booyasatoshi/plumage/blob/main/docs/VISUAL_PACKS.md)
for the schema, bindings and examples. API 1 provides bounded rectangles,
circles, lines, text, SVG paths, named icons, images and native-scene composition
on a canonical 480-unit canvas. Font roles, alignment, tracking, colors, sizes
and positions are pack data; packs can include custom TTFs, PNGs and glyph paths.

## Runtime boundary

Packs draw an existing controller scene from its read-only display bindings.
They cannot issue commands, replace input handlers, change navigation, access
files/network, run scripts or change thermostat safety. Existing card ordering,
IDs, photos, weather, notifications, timers and schedule behavior remain native.
An absent scene uses the native renderer. The supplied familiar packs retain
native climate/photo/status composition and complex interaction screens while
replacing ordinary card/control layouts. Fully declarative scenes can use the
same live artwork/photo bindings. Native fixed-position animation and partial
redraw optimizations are disabled when a supplied layout replaces their scene.
Battery/charging feedback and display sleep remain under the native runtime.

Lua themes are a separate, existing mechanism: downloadable programs drawn by
`nestlocal-theme` in `nlclient`'s native home-dial context. Their home scene
contains local thermostat, clock and weather information, not the full
controller card graph or its interaction state. The Lua execution/drawing
engine belongs on the Nest to access that context and work offline. Extending
it over controller interactions would require another programmable scene and
preview surface. Declarative packs instead keep content portable between the
browser and native renderer, with bounded work and native actions. The native
Lua installer and existing dial packages are preserved.

## Transport and persistence

Only negotiate packs when `ui/capabilities` explicitly reports
`visual_packs: true` and `renderer_api: 1`. Card protocol 23 adds these reports;
older firmware continues using `set/ui_theme` and existing artwork messages.
`visual_pack_limits` advertises 1 MiB per JSON pack, 16 KiB binary chunks, four
installed packs and a 300-second transfer session. Broker-authenticated clients
send nonretained QoS 1 JSON commands to `set/visual_pack`; retained commands are
ignored. Subscribe to `ui/visual_pack` before sending.

| Operation | Fields besides `op`, `job` | Result |
| --- | --- | --- |
| `status` | none | Actual inventory/activation and any in-memory transfer offset |
| `begin` | `sha256` lowercase hex, `bytes` | Start a bounded transfer; repeating the same job/hash/size resumes |
| `chunk` | `offset`, `data` standard base64 | Append at the acknowledged offset; identical duplicates are accepted |
| `commit` | `activate` boolean | Verify complete size/hash/schema/resources and durably install; optionally activate |
| `activate` | `sha256` | Revalidate an installed blob and atomically select it |
| `reset` | none | Durably return to the existing built-in theme, retaining installed blobs |

Use the same nonempty job for `begin`/`chunk`/`commit`. Each response echoes the
command job; do not treat MQTT PUBACK as activation. Reports include `api`,
`state`, `error`, `offset`, in-flight `sha256`/`bytes`, `installed` descriptors
and `active` descriptor or null. Each descriptor has `id`, `name`, `version`,
`sha256` and `bytes`. A pending/error selection never replaces acknowledged
active state in Plumage. A different `begin` supersedes a partial transfer;
reconnect recovery can start again after querying actual device status.

Validated bytes are stored by hash below `/media/data/thaw-visual-packs`, using
the existing durable write/fsync/rename helper. The active pointer is replaced
only after a complete valid blob is durable. One active parsed pack and one
transfer are held in memory; four immutable blobs are retained on disk. A new
commit evicts an inactive blob at the bound. Startup validates stored content,
loads the active pack, discards partial transfer state and cleans orphan files.
An invalid new pack preserves the previous active pack. Missing/corrupt startup
content uses the built-in renderer and reports an error. No connection to
Home Assistant is needed to keep an installed pack or control the thermostat.

SHA-256 detects transfer/storage corruption; it is not a publisher signature.
MQTT authentication and broker ACLs authorize these local data-only commands.
The existing separately signed Lua/firmware installers remain separate.

## Verification and rollout

Thaw 1.4.0 supplies this renderer alongside Plumage 1.3.0. Firmware updates
must include the matching daemon and update engine so existing sensor and
native ambient-light hooks remain intact. Install the paired product releases
before selecting a controller pack; an older thermostat keeps its existing
native theme and artwork path until it advertises renderer API 1.

Compilation and offline package/render checks are distinct from hardware
verification. Actual installed firmware and active-pack acknowledgement are
reported separately; publishing or choosing a pack alone does not establish
that a thermostat has installed or activated it.
