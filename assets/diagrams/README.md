# Thaw architecture diagrams

These diagrams adapt the original [unfr0zen](https://github.com/unfr0zen/unfr0zen)
README diagrams by will-tm and contributors. The native thermostat drawing,
route layout, architecture layout and light/dark palette derive from that work.
The repository's [GPL-3.0 license](../../LICENSE) and upstream notices apply.

The source reference is unfr0zen commit
[`80233e5984b612ff9b1121fb8623a0a17c2777e5`](https://github.com/unfr0zen/unfr0zen/commit/80233e5984b612ff9b1121fb8623a0a17c2777e5):

- [Original routes, light](https://github.com/unfr0zen/unfr0zen/blob/80233e5984b612ff9b1121fb8623a0a17c2777e5/assets/routes-light.svg)
  and [dark](https://github.com/unfr0zen/unfr0zen/blob/80233e5984b612ff9b1121fb8623a0a17c2777e5/assets/routes-dark.svg).
- [Original overview, light](https://github.com/unfr0zen/unfr0zen/blob/80233e5984b612ff9b1121fb8623a0a17c2777e5/assets/overview-light.svg)
  and [dark](https://github.com/unfr0zen/unfr0zen/blob/80233e5984b612ff9b1121fb8623a0a17c2777e5/assets/overview-dark.svg).

Modified for Thaw on **2026-12-10**:

- Identify the installed controller as Thaw and show optional Plumage controller
  cards, actions and visual packs through an MQTT broker and Home Assistant.
- Keep the native `nlclient` and backplate HVAC path. Place the Thaw controller
  runtime inside `nestlocal`, with display handoff to `nlclient`'s hooks. Own
  thermostat commands stay local; Plumage is not required for basic thermostat
  control.
- Mark Nest/Google host blocking as conditional on `--block-cloud`, and external
  thermometer input as optional. Show configured protocol choices, with Thread
  and Zigbee mutually exclusive because they share the radio.
- Add accessible titles/descriptions, embedded provenance and visible upstream
  credit to each SVG.

These are architecture illustrations, not validation of every device/protocol
combination or a claim that every shown route is enabled in an installation.
Current published Thaw firmware targets Gen3; inherited implementations and
hardware verification are described separately in the [README](../../README.md).

Implementation references: [startup](../../crates/nestlocal/src/main.rs),
[controller runtime](../../crates/nestlocal/src/ui/mod.rs),
[display and input ownership](../../crates/nestlocal/src/ui/device.rs),
[local/remote card actions](../../crates/nestlocal/src/panel.rs), and
[protocol configuration](../../docs/integrations/index.html).

The README embeds [`routes-light.svg`](../routes-light.svg) and
[`overview-light.svg`](../overview-light.svg), with the matching `-dark.svg`
variants selected for dark mode. Preview renders are generated from the SVGs
with CairoSVG; no raster screenshots or external fonts are embedded.
