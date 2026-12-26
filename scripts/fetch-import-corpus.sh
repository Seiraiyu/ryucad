#!/bin/sh
# Fetches ryueda's pinned KiCad projects (crates/ryueda/tests/import/pinned.txt)
# into <dir> (default $RYUEDA_IMPORT_CORPUS, else target/import-corpus),
# each project's KiCad files checked against its SHA-256, and with the pinned
# kicad-cli exports what tests/import_corpus.rs compares with:
# <dir>/<name>/netlist.d356 (IPC-D-356), drc.json (KiCad's DRC at the
# project's own rules, zones as filled), gerber/ (every copper layer) and
# ipc2581.xml (the board as IPC-2581).
# Every project gets <dir>/<name>/SOURCE and PROJECT (the .kicad_pro's
# absolute path). With --no-kicad only the sources are fetched. Its pinned
# Altium libraries (ryueda 11.C) go to <dir>/altium/<set>/, each file checked
# against its SHA-256. Its Cadence boards and designs (ryueda 11.E) go to
# <dir>/cadence/<set>/, the IPC-2581 Consortium's zips to <dir>/cadence/zips/.
#
#   scripts/fetch-import-corpus.sh [--no-kicad] [dir]
#
# Needs curl, tar and sha256sum (or shasum); kicad-cli at the pinned version
# for the exports (the devcontainer has it). The projects are third
# parties', under their own licences, and never committed.
set -eu

root=$(cd "$(dirname "$0")/.." && pwd)
kicad=1
if [ "${1:-}" = --no-kicad ]; then
    kicad=0
    shift
fi
dir=${1:-${RYUEDA_IMPORT_CORPUS:-$root/target/import-corpus}}
list=$root/crates/ryueda/tests/import/pinned.txt
mkdir -p "$dir/.src"
dir=$(cd "$dir" && pwd)

sha() {
    if command -v sha256sum >/dev/null 2>&1; then
        sha256sum "$@"
    else
        shasum -a 256 "$@"
    fi
}

# The SHA-256 of a project folder's KiCad files, as pinned.txt pins it.
set_hash() {
    (
        cd "$1" && find . -maxdepth 1 ! -name '.*' \( -type f -o -type l \) \
            \( -name '*.kicad_pro' -o -name '*.kicad_sch' -o -name '*.kicad_pcb' -o -name '*.kicad_dru' \) |
            sed 's|^\./||' | LC_ALL=C sort |
            while read -r f; do sha "$f"; done
    ) | sha | cut -d' ' -f1
}

# kicad-cli writes its settings under $HOME; keep them out of a read-only home.
HOME=$dir/.src/home
export HOME
mkdir -p "$HOME"

want=$(sed -n 's/^cli //p' "$list")
have=none
if [ "$kicad" = 1 ]; then
    command -v kicad-cli >/dev/null 2>&1 || {
        echo "kicad-cli not found: the corpus is exported with KiCad $want (or pass --no-kicad)" >&2
        exit 1
    }
    have=$(kicad-cli version)
    if [ "$have" != "$want" ]; then
        echo "kicad-cli is $have, the corpus is pinned to $want" >&2
        exit 1
    fi
fi

grep -E '^kicad ' "$list" | while read -r _ name repo commit project licence hash; do
    src=$dir/.src/$name
    pdir=$src/$(dirname "$project")
    if [ ! -f "$src/$project" ] || [ "$(set_hash "$pdir")" != "$hash" ]; then
        echo "fetching $name ($repo at $commit)"
        rm -rf "$src"
        mkdir -p "$src"
        curl -fsSL --retry 3 --retry-all-errors -o "$src.tar.gz.part" "https://github.com/$repo/archive/$commit.tar.gz"
        tar -xzf "$src.tar.gz.part" -C "$src" --strip-components=1
        rm -f "$src.tar.gz.part"
        if [ ! -f "$src/$project" ]; then
            echo "$name: no $project in $repo at $commit" >&2
            exit 1
        fi
        got=$(set_hash "$pdir")
        if [ "$got" != "$hash" ]; then
            echo "$name: its KiCad files hash $got, pinned $hash" >&2
            exit 1
        fi
    fi
    out=$dir/$name
    mkdir -p "$out"
    stamp="$name $repo $commit $project $licence $hash"
    printf '%s\n%s\nlicence %s\n' "$stamp" "https://github.com/$repo/tree/$commit" "$licence" >"$out/SOURCE"
    echo "$src/$project" >"$out/PROJECT"
    [ "$kicad" = 1 ] || continue
    pcb=$src/${project%.kicad_pro}.kicad_pcb
    if [ ! -f "$out/EXPORTED" ] || [ "$(cat "$out/EXPORTED")" != "$stamp kicad $have ipc2581" ]; then
        echo "exporting $name"
        rm -rf "$out/gerber"
        mkdir -p "$out/gerber"
        kicad-cli pcb export ipcd356 -o "$out/netlist.d356" "$pcb"
        # kicad-cli exits non-zero when DRC finds violations: keep the report.
        kicad-cli pcb drc --format json --severity-all --units mm -o "$out/drc.json" "$pcb" || true
        layers=$(sed -n 's/^[[:space:]]*([0-9]* "\([^"]*\.Cu\)".*/\1/p' "$pcb" | paste -sd, -)
        kicad-cli pcb export gerbers --no-protel-ext -l "$layers" -o "$out/gerber/" "$pcb"
        # The board as IPC-2581, read back by ryueda against its direct
        # import (ryueda 11.E).
        kicad-cli pcb export ipc2581 --units mm -o "$out/ipc2581.xml" "$pcb"
        echo "$stamp kicad $have ipc2581" >"$out/EXPORTED"
    fi
done

# Altium libraries (ryueda 11.C): each file fetched at its commit and
# checked by its SHA-256, into <dir>/altium/<set>/; no tool needed.
grep -E '^altium ' "$list" | while read -r _ set repo commit path licence hash; do
    out=$dir/altium/$set
    file=$out/$(basename "$path" | sed 's/%20/ /g')
    mkdir -p "$out"
    if [ ! -f "$file" ] || [ "$(sha "$file" | cut -d' ' -f1)" != "$hash" ]; then
        echo "fetching $set: $path"
        curl -fsSL --retry 3 --retry-all-errors -o "$file.part" "https://raw.githubusercontent.com/$repo/$commit/$path"
        got=$(sha "$file.part" | cut -d' ' -f1)
        if [ "$got" != "$hash" ]; then
            echo "$set: $path hashes $got, pinned $hash" >&2
            rm -f "$file.part"
            exit 1
        fi
        mv "$file.part" "$file"
    fi
done

# Altium projects (ryueda 11.D): each file fetched at its commit into
# <dir>/altium-projects/<set>/<path>, keeping its folders (a .PrjPcb names
# its documents by path), checked by its SHA-256; reference outputs
# (altium-ref) likewise, a zip unzipped beside itself.
grep -E '^altium-(project|ref) ' "$list" | while read -r kind set repo commit path licence hash rest; do
    rel=$(printf '%s' "$path" | sed 's/%20/ /g')
    file=$dir/altium-projects/$set/$rel
    mkdir -p "$(dirname "$file")"
    if [ ! -f "$file" ] || [ "$(sha "$file" | cut -d' ' -f1)" != "$hash" ]; then
        echo "fetching $set: $rel"
        curl -fsSL --retry 3 --retry-all-errors -o "$file.part" "https://raw.githubusercontent.com/$repo/$commit/$path"
        got=$(sha "$file.part" | cut -d' ' -f1)
        if [ "$got" != "$hash" ]; then
            echo "$set: $rel hashes $got, pinned $hash" >&2
            rm -f "$file.part"
            exit 1
        fi
        mv "$file.part" "$file"
    fi
    if [ "$kind" = altium-ref ] && [ "$rest" = gerber-zip ] && [ -z "$(find "$file.d" -mindepth 1 -print 2>/dev/null | head -n 1)" ]; then
        # unzip, else Python's zipfile (which keeps members inside the
        # folder: it drops `..` and leading slashes).
        if command -v unzip >/dev/null 2>&1; then
            mkdir -p "$file.d"
            unzip -oq "$file" -d "$file.d"
        elif command -v python3 >/dev/null 2>&1; then
            mkdir -p "$file.d"
            python3 -I -m zipfile -e "$file" "$file.d"
        else
            echo "$set: no unzip or python3 here; $rel stays zipped (the devcontainer has unzip)" >&2
        fi
    fi
done

# Cadence boards and designs (ryueda 11.E) into <dir>/cadence/<set>/: files
# from GitHub at their commits (ipc2581, edif, kicad-pair), and members of
# the IPC-2581 Consortium's zips (ipc2581-zip), each zip fetched once into
# <dir>/cadence/zips/; every file and zip checked by its SHA-256.
fetch_checked() { # url file hash what
    if [ -f "$2" ] && [ "$(sha "$2" | cut -d' ' -f1)" = "$3" ]; then
        return 0
    fi
    echo "fetching $4"
    mkdir -p "$(dirname "$2")"
    curl -fsSL --retry 3 --retry-all-errors -o "$2.part" "$1"
    got=$(sha "$2.part" | cut -d' ' -f1)
    if [ "$got" != "$3" ]; then
        echo "$4 hashes $got, pinned $3" >&2
        rm -f "$2.part"
        exit 1
    fi
    mv "$2.part" "$2"
}
grep -E '^(ipc2581|edif|kicad-pair) ' "$list" | while read -r kind set repo commit path licence hash; do
    file=$dir/cadence/$set/$(basename "$path" | sed 's/%20/ /g')
    fetch_checked "https://raw.githubusercontent.com/$repo/$commit/$path" "$file" "$hash" "$kind $set: $path"
done
grep -E '^ipc2581-zip ' "$list" | while read -r _ set url zhash member mhash terms; do
    zip=$dir/cadence/zips/$(basename "$url")
    fetch_checked "$url" "$zip" "$zhash" "$set: $(basename "$url") ($terms)"
    file=$dir/cadence/$set/$(basename "$member")
    if [ -f "$file" ] && [ "$(sha "$file" | cut -d' ' -f1)" = "$mhash" ]; then
        continue
    fi
    mkdir -p "$dir/cadence/$set"
    if command -v unzip >/dev/null 2>&1; then
        unzip -p "$zip" "$member" >"$file.part"
    elif command -v python3 >/dev/null 2>&1; then
        python3 -I -c 'import sys, zipfile; sys.stdout.buffer.write(zipfile.ZipFile(sys.argv[1]).read(sys.argv[2]))' "$zip" "$member" >"$file.part"
    else
        echo "$set: no unzip or python3 to take $member from $zip" >&2
        exit 1
    fi
    got=$(sha "$file.part" | cut -d' ' -f1)
    if [ "$got" != "$mhash" ]; then
        echo "$set: $member hashes $got, pinned $mhash" >&2
        rm -f "$file.part"
        exit 1
    fi
    mv "$file.part" "$file"
done
