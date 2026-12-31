#!/usr/bin/env bash
# Builds the package and leaves it in dist/. Run on Ubuntu 24.04 (tools/check-deb-local.sh does it in a
# container), so a package built on a developer machine (newer glibc) is never what ships.
# Needs root or sudo, and a Rust toolchain new enough for edition 2024 on PATH.
# `tools/build-deb.sh deps` installs only the packages the build and the tests need.
set -euo pipefail
cd "$(dirname "$0")/.."

SUDO=""
[ "$(id -u)" = 0 ] || SUDO="sudo"

# debian/control lists rust-all, which on Ubuntu 24.04 is too old for edition 2024.
# The rustup toolchain stands in for it, so the other Build-Depends are installed by name
# and dpkg-buildpackage runs with -d.
$SUDO apt-get update
$SUDO env DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends \
    build-essential ca-certificates debhelper dpkg-dev fakeroot git just \
    libssl-dev libwayland-dev libxkbcommon-dev pkg-config

if [ "${1:-}" = deps ]; then
    # The tests run a private print server, with its filters, read documents in a sandbox and draw letters.
    $SUDO env DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends \
        bubblewrap cups cups-client cups-filters dbus fonts-noto-core ghostscript openssl poppler-utils python3 util-linux
    exit 0
fi

cargo --version
rm -rf dist
mkdir dist
# The package build vendors the crates and points cargo at them, which must not outlive it.
trap 'rm -rf .cargo .cargo-vendor' EXIT
dpkg-buildpackage -us -uc -b -d
# The second is the empty package that takes installs of the earlier name over.
mv ../cosmic-ext-pressman_*.deb ../cosmic-ext-print-queue_*.deb dist/
ls -l dist
