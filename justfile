name := 'cosmic-ext-pressman'
export APPID := 'dev.kuiperbelt.Pressman'
# The IDs of earlier versions, kept for dock pins and panels, and the command name of 0.1, kept for
# keyboard shortcuts and a panel that is running. All stay for two releases, 0.2.0 the first.
old-id := 'io.github.prestonbrown.cosmic_ext_print_queue'
old-id-2 := 'dev.kuiperbelt.PrintQueue'
old-name := 'cosmic-ext-print-queue'
apps-dst := base-dir / 'share' / 'applications'

rootdir := ''
prefix := '/usr'

base-dir := absolute_path(clean(rootdir / prefix))

cargo-target-dir := env('CARGO_TARGET_DIR', 'target')
bin-src := cargo-target-dir / 'release' / name
bin-dst := base-dir / 'bin' / name

applet-name := 'cosmic-ext-pressman-applet'
applet-id := APPID + '.Applet'
applet-src := cargo-target-dir / 'release' / applet-name
applet-dst := base-dir / 'bin' / applet-name
applet-desktop-src := 'res' / (applet-id + '.desktop')
applet-desktop-dst := base-dir / 'share' / 'applications' / (applet-id + '.desktop')

desktop-src := 'res' / (APPID + '.desktop')
# The envelope window's own entry, so that the dock shows its icon.
envelope-desktop-src := 'res' / (APPID + '.Envelope.desktop')
envelope-desktop-dst := base-dir / 'share' / 'applications' / (APPID + '.Envelope.desktop')
desktop-dst := base-dir / 'share' / 'applications' / (APPID + '.desktop')

metainfo-src := 'res' / (APPID + '.metainfo.xml')
metainfo-dst := base-dir / 'share' / 'metainfo' / (APPID + '.metainfo.xml')

man-src := 'res' / name + '.1'
man-dst := base-dir / 'share' / 'man' / 'man1' / (name + '.1')
applet-man-src := 'res' / applet-name + '.1'
applet-man-dst := base-dir / 'share' / 'man' / 'man1' / (applet-name + '.1')

icon-src := 'res' / (APPID + '.svg')
icon-dst := base-dir / 'share' / 'icons' / 'hicolor' / 'scalable' / 'apps' / (APPID + '.svg')
envelope-icon-src := 'res' / (APPID + '.Envelope.svg')
envelope-icon-dst := base-dir / 'share' / 'icons' / 'hicolor' / 'scalable' / 'apps' / (APPID + '.Envelope.svg')
icon-symbolic-src := 'res' / (APPID + '-symbolic.svg')
icon-symbolic-dst := base-dir / 'share' / 'icons' / 'hicolor' / 'symbolic' / 'apps' / (APPID + '-symbolic.svg')

old-entries := old-id + ' ' + old-id + '_applet ' + old-id-2 + ' ' + old-id-2 + '.Applet ' + old-id-2 + '.Envelope'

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
    cargo build -p pressman-core --example state
    env -u WAYLAND_DISPLAY -u DISPLAY -u DBUS_SESSION_BUS_ADDRESS -u CUPS_SERVER tools/ui-check.sh {{args}}

# Rewrites THIRD-PARTY-LICENSES.md and fails if a crate's license does not fit GPL-3.0-or-later.
third-party:
    scripts/gen-third-party.py > THIRD-PARTY-LICENSES.md

install:
    install -Dm0755 {{bin-src}} {{bin-dst}}
    install -Dm0755 {{applet-src}} {{applet-dst}}
    install -Dm0644 {{applet-desktop-src}} {{applet-desktop-dst}}
    install -Dm0644 {{desktop-src}} {{desktop-dst}}
    install -Dm0644 {{envelope-desktop-src}} {{envelope-desktop-dst}}
    for e in {{old-entries}}; do install -Dm0644 res/before/$e.desktop {{apps-dst}}/$e.desktop; done
    ln -sfn {{name}} {{base-dir / 'bin' / old-name}}
    ln -sfn {{applet-name}} {{base-dir / 'bin' / (old-name + '-applet')}}
    install -Dm0644 {{metainfo-src}} {{metainfo-dst}}
    install -Dm0644 {{man-src}} {{man-dst}}
    install -Dm0644 {{applet-man-src}} {{applet-man-dst}}
    ln -sfn {{name}}.1 {{base-dir / 'share' / 'man' / 'man1' / (old-name + '.1')}}
    ln -sfn {{applet-name}}.1 {{base-dir / 'share' / 'man' / 'man1' / (old-name + '-applet.1')}}
    install -Dm0644 {{icon-src}} {{icon-dst}}
    install -Dm0644 {{icon-symbolic-src}} {{icon-symbolic-dst}}
    install -Dm0644 {{envelope-icon-src}} {{envelope-icon-dst}}

uninstall:
    rm -f {{bin-dst}} {{applet-dst}} {{applet-desktop-dst}} {{desktop-dst}} {{envelope-desktop-dst}} {{base-dir / 'bin' / old-name}} {{base-dir / 'bin' / (old-name + '-applet')}} {{metainfo-dst}} {{man-dst}} {{applet-man-dst}} {{icon-dst}} {{icon-symbolic-dst}} {{envelope-icon-dst}} {{base-dir / 'share' / 'man' / 'man1' / (old-name + '.1')}} {{base-dir / 'share' / 'man' / 'man1' / (old-name + '-applet.1')}}
    for e in {{old-entries}}; do rm -f {{apps-dst}}/$e.desktop; done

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
