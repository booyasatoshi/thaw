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

The third-generation signed installer also installs an early startup hook when
the bundle selects the 188-pixel artwork and installs the Thaw runtime. The hook
runs `nestlocal -boot-splash` synchronously just after the native `mountfs` step,
before native display services start. It does not depend on nlclient's optional
boot animation or its `skipbootanimation` setting. Missing runtime or unsupported
display hardware must leave normal thermostat startup available; the splash
command does not run over an already-running native client.

After the root files have passed ordinary flash readback, the same installer
uses the native environment tools to add `logo.nologo` to `nandboot0` and
`nandboot1`. This suppresses the kernel's earlier Google G without rewriting the
vendor-signed kernel FIT or bootloader. The screen can remain dark before the
early userspace hook runs. The existing native PNG overlay continues to provide
later artwork whenever the native animation runs.

Environment migration requires the reviewed redundant 64 KiB MTD layout, two
CRC-valid records, a matching native effective environment, a Gen3 model and
identity, both normal root-slot scripts, supported argument syntax, and enough
space. Both complete script lines must fit the native 2012.10 tool's 1024-byte
line buffer before the one batch write is issued. The installer compares every
variable and the kernel digest again before and after the change. Unknown
layouts or concurrent changes stop migration. A failed or unconfirmed batch is
never retried automatically. Dry runs do not issue an environment write.

An older ice-palette installation can still need the existing, recognized
recoloring restored to its saved vendor-signed original FIT. Migration accepts
that exception only as one kernel-path write verified by the setup transaction,
with its old digest matching preflight and its explicit new digest matching the
restored file. The original environment comparison remains intact, and that new
kernel digest is checked again after the environment change. Duplicate,
unreported or mismatched kernel changes stop before the environment write.

An initramfs uses only validated native device/process mounts and a bounded
temporary RAM lock directory; the native root remains read-only during those
queries. Mounts owned by this operation are released on success and failure;
borrowed wizard mounts remain owned by the wizard. Other generations and bundles
without the selected artwork do not migrate their boot environment. Suppression
applies to both fallback scripts, but an older fallback root without the new
hook can remain dark until its own native display starts.

Published interfaces supporting this sequence are Linux's
[`logo.nologo` parameter](https://www.kernel.org/doc/html/v6.9/admin-guide/kernel-parameters.html),
the [Linux framebuffer API](https://www.kernel.org/doc/Documentation/fb/api.txt),
and the native-era U-Boot
[`fw_setenv -s -` interface](https://github.com/u-boot/u-boot/blob/v2012.10/tools/env/fw_env_main.c).
Its [script parser](https://github.com/u-boot/u-boot/blob/v2012.10/tools/env/fw_env.c)
can save changes even after an input error, which is why validation precedes the
batch operation. Host tests establish parser, ordering and readback behavior;
they do not establish a physical screen observation on every native build.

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
