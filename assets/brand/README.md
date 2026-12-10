# Thaw branding

Thaw's approved logo is the word **Thaw** in chunky, colorful, ice-covered slab lettering, with melting drops on a black background. The T is blue, h red, a yellow and w green. It is the product identity, replacing the upstream snowflake and the historical “Don't be evil” boot wordmark.

![Thaw wordmark](thaw-wordmark.png)

## Master and provenance

- [thaw-master.png](thaw-master.png) is the selected original raster master. Keep its bytes intact when regenerating exports.
- [prompt.json](prompt.json) records the built-in image-generation edit prompt, reference hash and selected master hash. The reference supplied the earlier colorful frozen-lettering design; the approved result spells only Thaw.
- [exports.json](exports.json) records the master SHA-256, exporter/dependency versions and every generated output hash.
- [thaw-wordmark.png](thaw-wordmark.png) is the wide README/header export, cropped and fitted without redesigning the lettering.
- [thaw-mark.png](thaw-mark.png) is the square export of the same whole-word artwork. It is not a separate monogram or alternate logo.

The master SHA-256 is `9248b2170c3dcc305c06304de4e254821e945c2cc09549cce5004235bcc058ba`.

## Reproduce the exports

From the repository root, with Pillow and CairoSVG available:

```sh
python3 utils/prepare_thaw_branding.py
```

The exporter defaults to `assets/brand/thaw-master.png`. It can also take an explicit `--source` and an `--output-root` with the same directory layout, useful for a clean reproducibility comparison. It preserves the original master and only fits/crops empty margins, scales, converts formats and produces platform-specific masks.

| Destination                                                        | Use                                                       |
| ------------------------------------------------------------------ | --------------------------------------------------------- |
| `assets/brand/thaw-wordmark.png`                                   | Wide README logo                                          |
| `docs/assets/thaw-wordmark.png`                                    | Byte-identical website header logo                        |
| `assets/brand/thaw-mark.png`                                       | Square whole-word logo                                    |
| `assets/icon/unfr0zen.png`, `unfr0zen-macos.png`, `.ico`, `.icns`  | Desktop/window, Windows and macOS icon exports            |
| `docs/assets/logo.png`, `apple-touch-icon.png`, `docs/favicon.ico` | Website icons                                             |
| `platform/common/nlclient/assets/unfr0zen.png`                     | Native account/About image                                |
| Native `unfr0zen-glyph.png` files                                  | White alpha-mask menu glyphs at the native 80/52 px sizes |
| `assets/boot/thaw-master.png`                                      | Deterministic 512 px boot-pipeline input                  |
| `assets/boot/boot-splash.png`, `boot-animation.png`                | Approved native splash and 168-frame startup atlas        |
| `assets/boot/recovery-logo.png`, `boot-screen-preview.png`         | Centered 480 px boot/recovery previews                    |
| `platform/common/uboot/boot-logo.png`                              | Recovery U-Boot source artwork                            |
| `crates/unfr0zen-host/src/logo.txt`, `logo.rgb`                    | Matching terminal braille/color artwork                   |

The boot exporter retains the native image layout: an 88 px logo centered on black, and a 7 × 24 atlas of 94 px cells. `assets/boot/manifest.json` records its actual input and output hashes. The two approved device image paths remain listed in `assets/boot/artwork.rs`.

Existing `unfr0zen` icon filenames, executable names and installed image identifiers remain for compatibility. Their names do not mean their contents still use the upstream emblem.

## Delivery boundary

These are source assets for **future builds**. Exporting or committing them does not change an installed thermostat or retroactively replace the contents of an immutable release. The native splash/animation overlay is separate from controller visual packs and Lua dial themes. Vendor/procedural boot graphics outside the supported replacement paths are not automatically rewritten.

## Notices

The first-party Thaw artwork is distributed with this repository under its [license](../../LICENSE). Inherited font, icon, illustration and component notices remain beside their respective assets. This logo does not replace those credits or imply endorsement by Google, Nest or upstream unfr0zen. The superseded source artwork remains available in Git history.
