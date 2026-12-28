name := 'cosmic-ext-print-queue'
export APPID := 'dev.kuiperbelt.PrintQueue'
# The ID up to version 0.1.1, kept for dock pins and panels. Goes away with version 0.1.4.
old-id := 'io.github.prestonbrown.cosmic_ext_print_queue'

rootdir := ''
prefix := '/usr'

base-dir := absolute_path(clean(rootdir / prefix))

cargo-target-dir := env('CARGO_TARGET_DIR', 'target')
bin-src := cargo-target-dir / 'release' / name
bin-dst := base-dir / 'bin' / name

applet-name := 'cosmic-ext-print-queue-applet'
applet-id := APPID + '.Applet'
applet-src := cargo-target-dir / 'release' / applet-name
applet-dst := base-dir / 'bin' / applet-name
applet-desktop-src := 'res' / (applet-id + '.desktop')
applet-desktop-dst := base-dir / 'share' / 'applications' / (applet-id + '.desktop')

desktop-src := 'res' / (APPID + '.desktop')
desktop-dst := base-dir / 'share' / 'applications' / (APPID + '.desktop')

metainfo-src := 'res' / (APPID + '.metainfo.xml')
metainfo-dst := base-dir / 'share' / 'metainfo' / (APPID + '.metainfo.xml')

man-src := 'res' / name + '.1'
man-dst := base-dir / 'share' / 'man' / 'man1' / (name + '.1')
applet-man-src := 'res' / applet-name + '.1'
applet-man-dst := base-dir / 'share' / 'man' / 'man1' / (applet-name + '.1')

icon-src := 'res' / (APPID + '.svg')
icon-dst := base-dir / 'share' / 'icons' / 'hicolor' / 'scalable' / 'apps' / (APPID + '.svg')
icon-symbolic-src := 'res' / (APPID + '-symbolic.svg')
icon-symbolic-dst := base-dir / 'share' / 'icons' / 'hicolor' / 'symbolic' / 'apps' / (APPID + '-symbolic.svg')

old-desktop-src := 'res' / 'before' / (old-id + '.desktop')
old-desktop-dst := base-dir / 'share' / 'applications' / (old-id + '.desktop')
old-applet-desktop-src := 'res' / 'before' / (old-id + '_applet.desktop')
old-applet-desktop-dst := base-dir / 'share' / 'applications' / (old-id + '_applet.desktop')

default: build-release

clean:
    cargo clean

clean-vendor:
    rm -rf .cargo .cargo-vendor

build-debug *args:
    cargo build {{args}}

build-release *args: (build-debug '--release' args)

build-vendored *args: vendor (build-release '--frozen --offline' args)

# The tests in tests/cups.rs start a private CUPS server of their own, never the system's.
test *args:
    env -u WAYLAND_DISPLAY -u DISPLAY -u DBUS_SESSION_BUS_ADDRESS -u CUPS_SERVER cargo test --workspace {{args}}

check:
    cargo fmt --check
    cargo clippy --workspace --all-targets

# Works the main paths of the window and the applet in a virtual desktop against a private CUPS server.
ui-check *args:
    cargo build
    cargo build -p print-queue-core --example state
    env -u WAYLAND_DISPLAY -u DISPLAY -u DBUS_SESSION_BUS_ADDRESS -u CUPS_SERVER tools/ui-check.sh {{args}}

# Rewrites THIRD-PARTY-LICENSES.md and fails if a crate's license does not fit GPL-3.0-or-later.
third-party:
    scripts/gen-third-party.py > THIRD-PARTY-LICENSES.md

install:
    install -Dm0755 {{bin-src}} {{bin-dst}}
    install -Dm0755 {{applet-src}} {{applet-dst}}
    install -Dm0644 {{applet-desktop-src}} {{applet-desktop-dst}}
    install -Dm0644 {{desktop-src}} {{desktop-dst}}
    install -Dm0644 {{old-desktop-src}} {{old-desktop-dst}}
    install -Dm0644 {{old-applet-desktop-src}} {{old-applet-desktop-dst}}
    install -Dm0644 {{metainfo-src}} {{metainfo-dst}}
    install -Dm0644 {{man-src}} {{man-dst}}
    install -Dm0644 {{applet-man-src}} {{applet-man-dst}}
    install -Dm0644 {{icon-src}} {{icon-dst}}
    install -Dm0644 {{icon-symbolic-src}} {{icon-symbolic-dst}}

uninstall:
    rm -f {{bin-dst}} {{applet-dst}} {{applet-desktop-dst}} {{desktop-dst}} {{old-desktop-dst}} {{old-applet-desktop-dst}} {{metainfo-dst}} {{man-dst}} {{applet-man-dst}} {{icon-dst}} {{icon-symbolic-dst}}

vendor:
    #!/usr/bin/env bash
    set -euxo pipefail
    rm -rf .cargo .cargo-vendor
    mkdir -p .cargo
    cargo vendor --locked .cargo-vendor > .cargo/config.toml

# Builds the .deb via dpkg-buildpackage (runs `just install` through debian/rules)
package:
    #!/usr/bin/env bash
    set -euxo pipefail
    version="$(dpkg-parsechangelog -S Version)"
    arch="$(dpkg-architecture -q DEB_HOST_ARCH)"
    deb="../{{name}}_${version}_${arch}.deb"
    rm -f "${deb}"
    # A .cargo folder left here would point every later build, also in worktrees below, at the vendored copy.
    trap 'rm -rf .cargo .cargo-vendor' EXIT
    dpkg-buildpackage -us -uc -b
    ls -lh "${deb}"
    echo "built ${deb}"
