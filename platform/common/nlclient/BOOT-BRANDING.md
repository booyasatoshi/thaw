# Boot artwork

The setup keeps Google's stock boot artwork unless the release bundle carries
an explicit `boot` artwork overlay. The optional overlay can replace only:

- `nestlabs/share/images/G_splash_88px.png`
- `nestlabs/share/images/G_animation_168frames_94px.png`

Both files must have mode `0644`. Directories, duplicate files, other paths and
other modes are rejected before setup writes to the device. The artwork passes
through the existing bundle manifest, signature checks, transactional setup and
flash readback verification. The overlay is separate from Lua themes and is
loaded from each release bundle when saved installation settings are replayed
for OTA updates. Bundles without it continue to work.

Approved custom artwork is installed after the stock-restoration step described
below, so restoration does not replace the selected design. No boot-artwork
overlay may alter the vendor-signed kernel FIT. The procedural dot/arc colors
in nlclient retain their stock behavior.

A selected 188×188 third-generation splash requests the matching enlarged
animation. The atlas retains its native 7×24 layout of 94×94 frames. Setup
discovers the native `supergframes` resource loader and its drawing caller,
verifies the complete supported instruction shape, then changes only the image
scale from 1× to 2× and its centered position from −47 to −94. The atlas crop,
frame order and all other native behavior stay unchanged. Unknown layouts stop
before writes. These edits are included in the existing reversible native
screen journal. Older artwork and bundles without the overlay keep stock sizing.

A unit can still carry ice-palette artwork with its originals saved here:

- `/etc/unfr0zen/boot/splash.original`
- `/etc/unfr0zen/boot/animation.original`
- `/etc/unfr0zen/boot/kernel_fdt.itb.original`

For each, when the live file exactly matches the ice-palette recoloring of its
saved original, the setup restores that original and keeps the backup. Any
other artwork, custom or unknown, is left untouched. Dry runs report the
restores without writing them. The vendor-signed kernel FIT is restored byte for
byte, so its configuration hashes and signatures stay valid.

nlclient is rebuilt from its stock original on every setup, so its procedural
dot and arc colors retain their stock behavior. An included boot overlay supplies
the selected splash and animation PNGs independently of that native code.

The developer harness produces the ice-palette form of a supported file, which
the setup recognizes:

```sh
cargo run -p unfr0zen-core --bin boot_branding -- \
  boot/kernel_fdt.itb kernel-from-unit.itb kernel-recolored.itb
```

Private fixture tests use `BOOT_BRANDING_FIXTURES`, a directory containing
`splash-stock.png`, `animation-stock.png` and `kernel-stock.itb`. They validate
unchanged PNG pixel/alpha chunks, kernel round trips, stock artwork left
untouched, and restores only from matching backups. Fixtures are not stored in
the repository.
