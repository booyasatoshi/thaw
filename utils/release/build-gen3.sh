#!/bin/sh
# Gen3 update payloads only: no USB loader, stock kernel or bootloader build.
set -eu
cd "$(CDPATH= cd -- "$(dirname -- "$0")/../.." && pwd)"
[ "$#" -eq 1 ] || {
    echo "usage: $0 vMAJOR.MINOR.PATCH" >&2
    exit 2
}
python3 utils/release/gen3.py prepare
mkdir -p build/thread
export NESTLOCAL_RADIO="$PWD/.work/release-gen3/radio.bin"
# Match the published Gen3 scope; never inherit optional assets from the host.
unset NESTLOCAL_RADIO_EM357 NESTLOCAL_ZBWAKE
export CARGO_TARGET_ARMV7_UNKNOWN_LINUX_GNUEABIHF_RUSTFLAGS='-C link-arg=-Wl,-z,lazy -C relocation-model=static -C link-arg=-no-pie -C target-cpu=cortex-a8'
export NESTLOCAL_TARGET_DIR="$PWD/.work/release-target"
cargo zigbuild --locked -p nestlocal --bin nestlocal --bin thread-rcp --profile thermostat \
    --target armv7-unknown-linux-gnueabihf.2.19 --target-dir "$NESTLOCAL_TARGET_DIR"
cp "$NESTLOCAL_TARGET_DIR/armv7-unknown-linux-gnueabihf/thermostat/nestlocal" build/nestlocal-armv7
cp "$NESTLOCAL_TARGET_DIR/armv7-unknown-linux-gnueabihf/thermostat/thread-rcp" build/thread/thread-rcp
sh crates/unfr0zen-apply/build.sh
sh platform/common/nlclient/build.sh build
sh platform/common/wakefilter/build.sh build/wakefilter
sh platform/common/localcloud/build.sh build/localcloud
python3 utils/release/gen3.py pack --version "$1"
