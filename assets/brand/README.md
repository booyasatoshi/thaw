# Thaw branding

Thaw uses the approved shared Nest-and-Plumage-feather artwork: a dimensional
Nest thermostat with a large blue, teal and coral feather on a transparent
background. The same design identifies the firmware, website, applications and
supported native screens. It supersedes the earlier ice-lettering design.

<img src="thaw-wordmark-transparent.png" alt="Nest thermostat with the Plumage feather" width="260">

## Approved master

The canonical [master](../boot/thaw-master.png) is retained byte for byte, with
SHA-256 `c44e60a2f295b297d03f61914aaa31f01b205f24513a9cf2869429e2a1bf7735`.
[thaw-master.png](thaw-master.png) is an exact copy for the brand directory.
Exports crop transparent margins, resize or convert formats; they do not create
a different design. The master and transparent exports have no background box.

[prompt.json](prompt.json) and [transparent-prompt.json](transparent-prompt.json)
retain their existing metadata filenames for compatibility. They now describe
the approved source and deterministic conversion, with no local paths or
private device/network information. [exports.json](exports.json) records the
source digest, exporter version and exact exported-file hashes.

## Reproduce the exports

From the repository root, with Pillow installed:

```sh
python3 utils/prepare_thaw_branding.py
```

The exporter defaults to `assets/boot/thaw-master.png` and verifies it against
the approved boot manifest before writing. `--output-root` writes the same
exports into a separate repository-shaped directory for reproducibility
checks. It never writes any file under `assets/boot/`.

| Destination                                                        | Use                                                      |
| ------------------------------------------------------------------ | -------------------------------------------------------- |
| `assets/brand/thaw-wordmark*.png`                                  | Transparent README and website exports; legacy filenames |
| `assets/brand/thaw-mark.png`                                       | Square transparent mark                                  |
| `assets/icon/unfr0zen.png`, `unfr0zen-macos.png`, `.ico`, `.icns`  | Desktop/window, Windows and macOS icons                  |
| `docs/assets/logo.png`, `apple-touch-icon.png`, `docs/favicon.ico` | Website icons                                            |
| `platform/common/nlclient/assets/unfr0zen.png`                     | Native account/About image                               |
| Native `unfr0zen-glyph.png` files                                  | White alpha-mask menu glyphs at native 80/52 px sizes    |
| `platform/common/uboot/boot-logo.png`                              | Exact copy of the approved recovery image                |
| `crates/unfr0zen-host/src/logo.txt`, `logo.rgb`                    | Matching terminal braille/color artwork                  |

Compatibility filenames do not identify the artwork's product branding. They
remain stable so existing build and installed paths continue to work.

## Boot assets

The separate [boot manifest](../boot/manifest.json) authenticates the same master
and its existing 188×188 splash, 7×24 atlas of 94-pixel cells, and centered
480-pixel recovery/preview images. The branding exporter verifies those files
and reuses the recovery image without regenerating the splash or animation.
See the [native boot-artwork contract](../../platform/common/nlclient/BOOT-BRANDING.md).

Source exports reach a thermostat only through a subsequently built and
installed firmware package. They do not modify immutable releases or installed
units by themselves. Controller appearance packs remain a separate Plumage
feature. Vendor-signed and procedural boot components retain their own roles.

## Credits and notices

Thaw is an independent fork of [unfr0zen](https://github.com/unfr0zen/unfr0zen),
with controller work substantially derived from
[Fledge](https://github.com/sysmoon14/fledge). Their work retains its original
credit; see the repository's [credits and lineage](../../README.md#credits-and-lineage).
The shared artwork is distributed under the repository's [license](../../LICENSE).
Inherited font, icon, illustration and component notices remain beside their
assets. Product branding does not imply endorsement by Google, Nest or upstream
contributors. Superseded artwork remains available in Git history.
