#!/usr/bin/env bash
# Refreshes the address book reader under vendor/ (eds-contacts, contacts-core) from a checkout of
# cosmic-ext-eds. The copy is never edited by hand: change the source, commit there, run this.
#
#   tools/sync-contacts.sh           copy the source's commit into vendor/ and name it in each SOURCE
#   tools/sync-contacts.sh --check   fail when the copy differs from the commit its SOURCE names
#
# EDS_REPO names the checkout; by default the folder beside this one. EDS_REF names the branch or
# commit to copy; by default the checkout's HEAD. Only committed files are copied.
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/.."
EDS_REPO=${EDS_REPO:-../cosmic-ext-eds}
EDS_REF=${EDS_REF:-HEAD}
CRATES="eds-contacts contacts-core"

die() { echo "sync-contacts: $*" >&2; exit 1; }

mode=${1:-sync}
[ "$mode" = sync ] || [ "$mode" = --check ] || die "usage: tools/sync-contacts.sh [--check]"
git -C "$EDS_REPO" rev-parse --git-dir > /dev/null 2>&1 || die "no checkout at $EDS_REPO"

stage=$(mktemp -d)
trap 'rm -rf "${stage:?}"' EXIT
# stage_at CRATE COMMIT: the crate as it is in COMMIT, with its license and SOURCE.
stage_at() {
    git -C "$EDS_REPO" archive "$2" -- "$1" LICENSE | tar -x -C "$stage"
    mv "$stage/LICENSE" "$stage/$1/LICENSE"
    echo "$1 $2" > "$stage/$1/SOURCE"
}

if [ "$mode" = --check ]; then
    for crate in $CRATES; do
        read -r _ from < "vendor/$crate/SOURCE" || die "no copy of $crate"
        stage_at "$crate" "$from"
        diff -rq "$stage/$crate" "vendor/$crate" || die "vendor/$crate differs from commit $from"
    done
    echo "vendor/ matches the source"
    exit 0
fi

commit=$(git -C "$EDS_REPO" rev-parse --verify -q "$EDS_REF^{commit}") || die "no commit $EDS_REF in $EDS_REPO"
for crate in $CRATES; do
    stage_at "$crate" "$commit"
    rm -rf "vendor/${crate:?}"
    cp -a "$stage/$crate" vendor/
    # The files carry the commit's time, and Cargo would keep what it built from a newer copy.
    find "vendor/$crate" -type f -exec touch {} +
done
echo "copied commit $commit"
