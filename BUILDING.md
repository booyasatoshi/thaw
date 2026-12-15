# Building Thaw

Thaw retains the `unfr0zen` executable, crate and package-path names for
compatibility. The product display name and artwork are Thaw. Current Thaw
releases publish Gen 3 OTA packages, not prebuilt desktop applications; these
instructions describe building the inherited recovery/setup tools from source.
Thaw 1.6.1 builds the controller renderer for Plumage-supplied appearances and
artwork. Historical Lua theme sources remain in the repository but are not
compiled or packaged by the normal firmware build.

The first firmware build needs internet access: it downloads busybox, Nest's
kernel and x-loader sources, the Silicon Labs SDK and OpenThread at pinned
versions.

| Device             | How it is set up                                                                                                                                              |
| ------------------ | ------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `diamond3` (gen 3) | Recovery U-Boot over the ROM's serial download, then the slot's own kernel with an initramfs sets up its UBIFS root.                                          |
| `j49` (gen 2)      | Nest's own x-loader over the ROM's USB boot loads a NAND flasher; the host appends the changes to the slot's JFFS2 root in its erased blocks.                 |
| `diamond` (gen 1)  | The j49's x-loader (Nest's USB loaders for the two differ only in the muxing of pins the loader does not use), the same OMAP USB/NAND flasher and JFFS2 path. |

## Dependencies

### macOS

```sh
xcode-select --install
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh
```

Plus Docker, any of:

- [Docker Desktop](https://docs.docker.com/desktop/setup/install/mac-install/)
- Colima: `brew install colima docker && colima start --memory 8`
- Podman: `brew install podman && podman machine init --memory 8192 && podman machine start`, then put a `docker` → `podman` symlink on your `PATH`

Give the Docker VM at least 8 GiB of memory. With 2 GiB the nestlocal build is killed.

### Linux

```sh
# Debian / Ubuntu
sudo apt install build-essential pkg-config git curl bc bison flex libssl-dev \
    gcc-arm-none-eabi binutils-arm-none-eabi libnewlib-arm-none-eabi \
    gcc-arm-linux-gnueabihf libc6-dev-armhf-cross \
    libstdc++-arm-none-eabi-dev cmake ninja-build python3-pil libudev-dev clang
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh
# zig 0.16.0: unpack https://ziglang.org/download/ and put zig on your PATH

# Arch
sudo pacman -S --needed base-devel pkgconf git curl bc bison flex openssl \
    arm-none-eabi-gcc arm-none-eabi-binutils arm-none-eabi-newlib cmake ninja \
    python-pillow rustup zig clang
rustup default stable

# All distributions
cargo install --locked cargo-zigbuild@0.23.4
```

On Arch, install `arm-linux-gnueabihf-gcc` from the AUR for the GNU ARM tools
checked by the firmware build script. The normal build does not require
LuaJIT or its 32-bit host-tool dependencies.

Plus [Docker](https://docs.docker.com/engine/install/) for the 1st and 2nd
generations' x-loader and the 2nd generation's USB-serial kernel. Without
the x-loader the app cannot reach those boards.

### Windows

- [Visual Studio Build Tools](https://visualstudio.microsoft.com/visual-cpp-build-tools/), workload **Desktop development with C++**
- [Rust](https://rustup.rs) (`rustup-init.exe`, default MSVC toolchain)
- [Git for Windows](https://git-scm.com/download/win)

The firmware can't be built on Windows: build it on macOS or Linux and copy
`build/` into the repository.

## Build

The app, which embeds `build/` (macOS / Linux). If `build/` lacks any of the
firmware, nestlocal or Doom, cargo runs `utils/build-firmware.sh` first, which
takes minutes with no output of its own; its step logs go to `.work/`:

```sh
git submodule update --init
cargo build --release -p unfr0zen-gui
```

To rebuild the firmware after changing its sources, run it yourself:

```sh
utils/build-firmware.sh
```

On Windows, and where `CI` is set, cargo does not run it: `build/` must already
be there.

To rebuild only the Thermostat E recovery image, run
`platform/onyx/uboot/build_uboot.sh`.

The executable is `target/release/unfr0zen` (`unfr0zen.exe` on Windows). On
Linux and macOS, run with arguments, it is the command-line tool.

The version comes from `git describe --tag --always --dirty`.

### Packaging

- macOS universal app bundle: `sh utils/make_macos_app.sh` → `dist/unfr0zen.app`
- Linux desktop entry and icon: `sh utils/install_linux.sh`
- The setup bundles: the gen 3's (`diamond3`), which the app sends the unit to
  set itself up, and the gen 1's and gen 2's (`j49`), from which it sets
  up the slot on the host; `diamond` packs the same for the gen 1 under its
  own name, the bundle of the gen 1's update package:

  ```sh
  cargo run -p unfr0zen-host --bin unfr0zen-bundle -- pack diamond3 VERSION unfr0zen-ota-diamond3-VERSION.tgz
  ```

  Its manifest lists every file's SHA-256, which unpacking checks. With
  `UNFR0ZEN_BUNDLE_KEY` set (a base64 Ed25519 seed) it is signed too; a release
  always is. The Thaw production workflow isolates the key in its signing
  job, as described below; its public half is `utils/bundle/release.pub`. Units
  install only updates signed by it, unless the developer option "allow
  unsigned updates" was on when they were set up. `unfr0zen-bundle keygen KEY` makes a key (and prints
  its public half), `unfr0zen-bundle verify BUNDLE PUBLIC-KEY` checks a
  signed bundle.

- The update packages, one per device, which units install over MQTT, Matter
  and Zigbee: `python3 utils/bundle/package.py [--base URL] BUNDLE...` wraps
  each `unfr0zen-ota-<device>-<tag>.tgz` in `unfr0zen-<device>-<tag>.ota`
  and writes Zigbee2MQTT's index of them, `unfr0zen-zigbee-ota.json`; the
  packages carry their own URL, the release's asset, or under `--base`.

## Production Gen 3 firmware releases

[Thaw Gen3 firmware](.github/workflows/firmware.yml) builds the supported
`diamond3` update on GitHub Actions. Pull requests and mainline pushes run the
same build without signing credentials. A workflow dispatch with `publish`
disabled also provides downloadable unsigned build artifacts for a selected
branch. Users install published firmware; they do not need to compile it.

The build starts from the exact clean Git checkout and records its commit,
Git tree, GitHub run URL, targets and tool versions in the public provenance.
Rust is pinned by `rust-toolchain.toml`; Cargo uses `Cargo.lock` with
`--locked`; Zig and cargo-zigbuild versions are pinned in the workflow. The
runner OS is Ubuntu 24.04. Its packaged system tools can receive updates, so
this is a repeatable source build rather than a claim that every future run
will produce identical executable bytes.

`utils/release/build-gen3.sh` builds the ARM daemon, static setup engine,
Thread wrapper, both native screen objects and native preload libraries from
that checkout. Setup scripts and boot artwork are taken from the same Git
tree. The setup engine also embeds current startup and boot-screen code.
No locally cached executable is uploaded as a substitute for these builds.
The build neither compiles nor rewrites a stock kernel, signed boot image or
bootloader, and it does not connect to a thermostat.

Seven unchanged optional radio/OpenThread/Doom payloads come from the
immutable signed baseline specified in
[gen3-lock.json](utils/release/gen3-lock.json). Both the baseline bundle and
its published provenance have committed SHA-256 pins. The build authenticates
the Ed25519 manifest and every payload, verifies the provenance inventory,
and refuses reuse if the relevant source directories differ from the pinned
baseline revision. The same authenticated Gen 3 radio image is embedded in
the new daemon. The public provenance explicitly identifies each retained
payload. Gen 2 radio images and Zigbee wake modules remain outside this Gen 3
release's build scope. Changes to retained optional components require
rebuilding those components and reviewing the release lock; there is no
silent fallback to stale binaries.

For publication, create an exact `vMAJOR.MINOR.PATCH` tag on the reviewed
mainline commit and push it. Alternatively, dispatch the workflow from that
tag with its version and `publish` enabled. The workflow checks that the tag
names its exact source commit and that the commit is on `main`. It builds
again, passes only the authenticated candidate to a separate signing job,
verifies the resulting release, then creates the public release. Existing
release assets are not overwritten.

The signing job uses the GitHub environment `firmware-release` and the secret
`THAW_BUNDLE_SIGNING_KEY`, a base64 Ed25519 seed matching the existing
`utils/bundle/release.pub`. Configure that secret through GitHub's protected
settings; never put it in a repository file or a workflow input. The secret
is available only to the signing step, which executes the reviewed packaging
scripts and OpenSSL, without compiling or executing downloaded payloads.
Build and publication jobs do not receive it. Environment protection rules
should restrict signing to reviewed release tags.

Published assets include the signed setup bundle, protocol `.ota` wrapper,
Zigbee update index, public key, checksums, build provenance and a separate
Ed25519 signature of that provenance. The GitHub release is the distribution
source for existing Thaw devices' network updater and new Plumage USB
sessions. Already installed Thaw devices use the existing Home Assistant
firmware update entity; updating them does not require USB. New USB sessions
select the latest stable signed Gen 3 release and preserve that selection
through an attempt. Installer `web-v*` releases must remain separate and must
not replace the firmware release as GitHub's latest release.

Plumage is independently packaged by its own repository's GitHub Actions
release workflow as `plumage.zip` for HACS. A Plumage update does not replace
thermostat firmware; a Thaw firmware release does not replace the Home
Assistant integration.
