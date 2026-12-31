#!/usr/bin/env bash
# Installs the package with apt in a fresh container, runs the programs, then removes them and checks
# that nothing is left. Usage: tools/check-deb.sh <folder with the .deb files> <image>
# (image: ubuntu:24.04, debian:13). DOCKER_CPUS limits the container's cores.
set -euo pipefail

dir=$(realpath "${1:?usage: check-deb.sh folder image}")
image=${2:?usage: check-deb.sh folder image}
cpus=()
[ -z "${DOCKER_CPUS:-}" ] || cpus=(--cpus "$DOCKER_CPUS")

docker run --rm "${cpus[@]}" -v "$dir":/dist:ro "$image" bash -euo pipefail -c '
export DEBIAN_FRONTEND=noninteractive
# The second is the empty package of the earlier name.
packages="cosmic-ext-pressman cosmic-ext-print-queue"
apt-get update -qq
apt-get install -y --no-install-recommends /dist/cosmic-ext-pressman_*.deb /dist/cosmic-ext-print-queue_*.deb

for p in $packages; do
    echo "installed: $p $(dpkg-query -W -f="\${Version}" "$p")"
done

echo "--- version and help"
for b in cosmic-ext-pressman cosmic-ext-pressman-applet; do
    $b --version
    $b --help | grep "^usage:"
done
bwrap --version
pdfinfo -v 2>&1 | head -1
command -v prlimit

echo "--- files"
dpkg -L $packages | grep . | sort > /tmp/files
dpkg-query -W -f="\${Conffiles}\n" $packages | awk "NF {print \$1}" > /tmp/conffiles
echo "conffiles: $(tr "\n" " " < /tmp/conffiles)"
id=dev.kuiperbelt.Pressman
old=io.github.prestonbrown.cosmic_ext_print_queue
for f in /usr/bin/cosmic-ext-pressman /usr/bin/cosmic-ext-pressman-applet \
    /usr/share/applications/$id.desktop \
    /usr/share/applications/$id.Applet.desktop \
    /usr/share/applications/$id.Envelope.desktop \
    /usr/share/applications/$old.desktop \
    /usr/share/applications/${old}_applet.desktop \
    /usr/share/applications/dev.kuiperbelt.PrintQueue.desktop \
    /usr/share/applications/dev.kuiperbelt.PrintQueue.Applet.desktop \
    /usr/share/applications/dev.kuiperbelt.PrintQueue.Envelope.desktop \
    /usr/bin/cosmic-ext-print-queue /usr/bin/cosmic-ext-print-queue-applet \
    /usr/share/icons/hicolor/scalable/apps/$id.svg \
    /usr/share/icons/hicolor/scalable/apps/$id.Envelope.svg \
    /usr/share/icons/hicolor/symbolic/apps/$id-symbolic.svg \
    /usr/share/metainfo/$id.metainfo.xml \
    /usr/share/doc/cosmic-ext-pressman/copyright; do
    test -e "$f" || { echo "missing $f"; exit 1; }
done
# Container images drop man pages and most docs from what dpkg unpacks, so these are
# checked in the packages themselves.
# grep reads the whole list: with -q it stops at the match and dpkg-deb fails on the closed pipe.
in_package() { dpkg-deb -c /dist/$1_*.deb | grep " $2\$" > /dev/null || { echo "not in $1: $2"; exit 1; }; }
in_package cosmic-ext-pressman ./usr/share/man/man1/cosmic-ext-pressman.1.gz
in_package cosmic-ext-pressman ./usr/share/man/man1/cosmic-ext-pressman-applet.1.gz
in_package cosmic-ext-pressman ./usr/share/doc/cosmic-ext-pressman/THIRD-PARTY-LICENSES.md.gz

echo "--- the old commands"
for b in cosmic-ext-print-queue cosmic-ext-print-queue-applet; do
    $b --version | grep "^cosmic-ext-pressman"
done

echo "--- dependencies"
dpkg -s $packages | grep -E "^(Package|Depends|Recommends|Suggests):"
for b in cosmic-ext-pressman cosmic-ext-pressman-applet; do
    missing=$(ldd /usr/bin/$b | grep "not found" || true)
    test -z "$missing" || { echo "unresolved libraries of $b:"; echo "$missing"; exit 1; }
done

# Leftovers are files from the packages that are still on disk. After remove only
# configuration files (conffiles) may stay; after purge nothing may.
leftovers() {
    while read -r f; do
        if [ -f "$f" ] || [ -L "$f" ]; then echo "$f"; fi
    done < /tmp/files
}

echo "--- remove"
apt-get remove -y $packages
leftovers | sort > /tmp/left
hash -r
for b in cosmic-ext-pressman cosmic-ext-pressman-applet; do
    if command -v $b > /dev/null; then echo "$b still on PATH"; exit 1; fi
done
unexpected=$(grep -vxFf /tmp/conffiles /tmp/left || true)
test -z "$unexpected" || { echo "left behind after remove: $unexpected"; exit 1; }
echo "kept after remove (conffiles): $(tr "\n" " " < /tmp/left)"

echo "--- purge"
for p in $packages; do
    # A package with no configuration files is gone from the dpkg database after remove.
    if dpkg -s $p > /dev/null 2>&1; then apt-get purge -y $p > /dev/null; fi
done
left=$(leftovers)
test -z "$left" || { echo "left behind after purge: $left"; exit 1; }
echo "OK $(cat /etc/os-release | sed -n "s/^PRETTY_NAME=//p")"
'
