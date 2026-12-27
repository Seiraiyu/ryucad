#!/bin/sh
# Fetches the pinned IPC-2581 revision C schema: every `fetch` line of
# crates/ryueda/tests/ipc2581/pinned.txt, checked against its SHA-256.
#
#   scripts/fetch-ipc2581.sh [dir]   (default: $RYUEDA_IPC2581_SCHEMA, else target/ipc2581)
#
# A file already there with the right hash is kept. Needs curl and
# sha256sum (or shasum). The schema is never committed; ryueda's
# `ipc2581` test validates exported files against it with xmllint.
set -eu

root=$(cd "$(dirname "$0")/.." && pwd)
dir=${1:-${RYUEDA_IPC2581_SCHEMA:-$root/target/ipc2581}}
list=$root/crates/ryueda/tests/ipc2581/pinned.txt
mkdir -p "$dir"

sha() {
    if command -v sha256sum >/dev/null 2>&1; then
        sha256sum "$1" | cut -d' ' -f1
    else
        shasum -a 256 "$1" | cut -d' ' -f1
    fi
}

grep '^fetch ' "$list" | while read -r _ name hash url; do
    target=$dir/$name
    if [ -f "$target" ] && [ "$(sha "$target")" = "$hash" ]; then
        continue
    fi
    echo "fetching $name"
    curl -fsSL --retry 3 --retry-all-errors -o "$target.part" "$url"
    got=$(sha "$target.part")
    if [ "$got" != "$hash" ]; then
        echo "$name: SHA-256 $got, pinned $hash" >&2
        rm -f "$target.part"
        exit 1
    fi
    mv "$target.part" "$target"
done
echo "IPC-2581 schema in $dir"
