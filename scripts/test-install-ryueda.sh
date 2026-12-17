#!/bin/sh
# Tests install-ryueda.sh against a fake release on disk.
#
#   scripts/test-install-ryueda.sh [path/to/ryueda]   (default: target/release/ryueda)
#
# The fake release holds the given binary for every Unix target under
# ryueda-v0.0.9, ryueda-v0.1.0 and a pre-release, ryueda-v0.2.0-pre.1, and
# lists them as GitHub's API does, newest first, after a newer ryucad
# release (v0.9.0, which is GitHub's "latest"); the installer reaches it
# through RYUEDA_DOWNLOAD_BASE.
# The checks are strings evaluated later, so their $ must not expand early,
# and $status is read only inside them.
# shellcheck disable=SC2016,SC2034
set -eu

root=$(cd "$(dirname "$0")/.." && pwd)
binary=$(cd "$(dirname "${1:-target/release/ryueda}")" && pwd)/$(basename "${1:-target/release/ryueda}")
[ -x "$binary" ] || {
    echo "no binary at $binary; run cargo build --release -p ryueda first" >&2
    exit 1
}

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
failures=0
status=0

# entry TAG PRERELEASE: one release as the API lists it, one key a line.
entry() {
    cat <<EOF
  {
    "url": "https://api.github.com/repos/Seiraiyu/ryucad/releases/1",
    "author": {
      "login": "someone"
    },
    "tag_name": "$1",
    "name": "$1",
    "draft": false,
    "prerelease": $2,
    "assets": [
      {
        "name": "SHA256SUMS"
      }
    ]
  },
EOF
}

# release DIR: the fake release.
release() {
    for v in 0.0.9 0.1.0 0.2.0-pre.1; do
        d="$1/download/ryueda-v$v"
        mkdir -p "$d"
        for t in x86_64-unknown-linux-musl aarch64-unknown-linux-musl aarch64-apple-darwin; do
            s="$work/stage/ryueda-$v-$t"
            mkdir -p "$s/share"
            cp "$binary" "$s/ryueda"
            printf '#!/bin/sh\necho "{\\"ryueda\\":\\"%s\\"}"\n' "$v" >"$s/ryueda-app"
            chmod 755 "$s/ryueda-app"
            cp "$root/packaging/linux/ryueda.desktop" "$root/packaging/linux/ryueda.xml" \
                "$root/packaging/macos/ryueda.applescript" "$s/share/"
            tar -czf "$d/ryueda-$v-$t.tar.gz" -C "$work/stage" "ryueda-$v-$t"
        done
        if command -v sha256sum >/dev/null 2>&1; then
            (cd "$d" && sha256sum -- *.tar.gz >SHA256SUMS)
        else
            (cd "$d" && shasum -a 256 -- *.tar.gz >SHA256SUMS)
        fi
    done
    {
        echo "["
        entry v0.9.0 false
        entry ryueda-v0.2.0-pre.1 true
        entry ryueda-v0.1.0 false
        entry ryueda-v0.0.9 false
        echo "  {}"
        echo "]"
    } >"$1/releases"
}

good="$work/good"
release "$good"
bad="$work/bad"
release "$bad"
# A tampered download: the archives no longer match their checksums.
for f in "$bad"/download/ryueda-v0.1.0/*.tar.gz; do printf x >>"$f"; done
# A repository with no ryueda release but pre-releases.
early="$work/early"
release "$early"
{
    echo "["
    entry v0.9.0 false
    entry ryueda-v0.2.0-pre.1 true
    echo "  {}"
    echo "]"
} >"$early/releases"

# run NAME BASE [VAR=VALUE...]: run the installer in a fresh HOME (kept
# across runs of the same NAME), capturing output and status.
run() {
    name=$1
    base=$2
    shift 2
    home="$work/home-$name"
    mkdir -p "$home"
    set +e
    env -i HOME="$home" PATH="${TEST_PATH:-/usr/bin:/bin}" RYUEDA_DOWNLOAD_BASE="file://$base" "$@" \
        sh "$root/install-ryueda.sh" >"$work/out" 2>&1
    status=$?
    set -e
}

check() {
    if eval "$2"; then
        echo "ok   $1"
    else
        echo "FAIL $1"
        sed 's/^/     | /' "$work/out"
        failures=$((failures + 1))
    fi
}

markers() { grep -c "added by the ryueda installer" "$1" 2>/dev/null || true; }

# A fresh install, then a reinstall over it.
mkdir -p "$work/home-fresh" && : >"$work/home-fresh/.bashrc"
run fresh "$good"
check "fresh install succeeds" '[ "$status" -eq 0 ]'
check "binary installed" '[ -x "$work/home-fresh/.ryueda/bin/ryueda" ]'
check "the newest ryueda release, not ryucad's latest or a pre-release" 'grep -q "installing ryueda 0.1.0" "$work/out"'
check "reports the installed version" 'grep -q "\"ryueda\":" "$work/out"'
check "a fresh install says it added the PATH line" 'grep -q "added .*/.ryueda/bin to PATH in your shell profile" "$work/out"'
check ".profile gets the PATH line" '[ "$(markers "$work/home-fresh/.profile")" = 1 ]'
check ".bashrc gets the PATH line" '[ "$(markers "$work/home-fresh/.bashrc")" = 1 ]'
check ".bash_profile is not created" '[ ! -e "$work/home-fresh/.bash_profile" ]'
if command -v git >/dev/null 2>&1; then
    check "registers ryueda's textconv with Git" 'git config -f "$work/home-fresh/.gitconfig" diff.ryueda.textconv | grep -q "/.ryueda/bin/ryueda'"'"' git textconv$"'
    check "registers ryueda's merge driver with Git" 'git config -f "$work/home-fresh/.gitconfig" merge.ryueda.driver | grep -q "/.ryueda/bin/ryueda'"'"' git merge-driver %O %A %B %P$"'
    check "says it registered ryueda with Git" 'grep -q "registered .*/.ryueda/bin/ryueda with Git" "$work/out"'
fi
if command -v zsh >/dev/null 2>&1; then
    check ".zshenv gets the PATH line" '[ "$(markers "$work/home-fresh/.zshenv")" = 1 ]'
else
    check ".zshenv is not created without zsh" '[ ! -e "$work/home-fresh/.zshenv" ]'
fi
check "nothing of ryucad's is touched" '[ ! -e "$work/home-fresh/.ryucad" ] && ! grep -q "ryucad installer" "$work/home-fresh/.profile"'
check "app installed" '[ -x "$work/home-fresh/.ryueda/bin/ryueda-app" ]'
skills="$work/home-fresh/.claude/skills"
check "agent skills installed by default" '[ -f "$skills/ryueda-start/SKILL.md" ] && [ -f "$skills/ryueda-start/.ryueda-skill" ]'
check "says where the skills went" 'grep -q "installed the ryueda skills in .*/.claude/skills" "$work/out"'
desktop="$work/home-fresh/.local/share/applications/ryueda.desktop"
case "$(uname -s)" in
    Linux)
        check "desktop entry runs the installed app" 'grep -qx "Exec=$work/home-fresh/.ryueda/bin/ryueda-app %f" "$desktop"'
        if command -v desktop-file-validate >/dev/null 2>&1; then
            check "desktop entry is valid" 'desktop-file-validate "$desktop"'
        fi
        check "project MIME type registered" '[ -f "$work/home-fresh/.local/share/mime/packages/ryueda.xml" ]'
        check "desktop entry opens projects, not every folder" 'grep -qx "MimeType=application/x-ryueda-project;" "$desktop"'
        check "ryucad's desktop entry is left alone" '[ ! -e "$work/home-fresh/.local/share/applications/ryucad.desktop" ]'
        ;;
    Darwin)
        if command -v osacompile >/dev/null 2>&1; then
            plist="$work/home-fresh/Applications/ryueda.app/Contents/Info.plist"
            check "launcher in ~/Applications" '[ -f "$plist" ]'
            types=$(plutil -extract CFBundleDocumentTypes json -o - "$plist" 2>/dev/null || true)
            check "launcher opens folders" 'echo "$types" | grep -q public.folder'
            check "launcher opens JSON" 'echo "$types" | grep -q public.json'
            check "launcher is still signed" 'codesign --verify "$work/home-fresh/Applications/ryueda.app"'
            check "says nothing of signing" '! grep -q "signature" "$work/out"'
        fi
        ;;
esac
if [ "$(uname -s)" = Linux ]; then
    run "with space" "$good"
    spaced="$work/home-with space/.local/share/applications/ryueda.desktop"
    check "a path with a space is quoted" 'grep -qx "Exec=\"$work/home-with space/.ryueda/bin/ryueda-app\" %f" "$spaced"'
fi
run noapp "$good" RYUEDA_NO_APP=1
check "RYUEDA_NO_APP installs the command only" '[ "$status" -eq 0 ] && [ -x "$work/home-noapp/.ryueda/bin/ryueda" ] && [ ! -e "$work/home-noapp/.ryueda/bin/ryueda-app" ]'
check "RYUEDA_NO_APP registers nothing" '[ ! -e "$work/home-noapp/.local/share/applications" ] && [ ! -e "$work/home-noapp/Applications" ]'
run fresh "$good"
check "reinstall succeeds" '[ "$status" -eq 0 ]'
check "reinstall adds no second PATH line" '[ "$(markers "$work/home-fresh/.profile")" = 1 ]'
check "a reinstall keeps one copy of each skill" '[ "$(find "$work/home-fresh/.claude/skills" -name SKILL.md | grep -c ryueda-start)" -eq 1 ] && [ -z "$(find "$work/home-fresh/.claude/skills" -maxdepth 1 -name ".ryueda-*")" ]'
check "a reinstall says the profile has the line already" 'grep -q "/.ryueda/bin is in your shell profile but not this shell'"'"'s PATH" "$work/out" && ! grep -q "added .* to PATH" "$work/out"'

# Pinned versions, in each form a person might type.
for v in 0.0.9 v0.0.9 ryueda-v0.0.9; do
    run "pinned-$v" "$good" RYUEDA_VERSION="$v"
    check "RYUEDA_VERSION=$v installs 0.0.9" '[ "$status" -eq 0 ] && grep -q "installing ryueda 0.0.9" "$work/out"'
done
run prerelease "$good" RYUEDA_VERSION=ryueda-v0.2.0-pre.1
check "a pre-release installs when named" '[ "$status" -eq 0 ] && grep -q "installing ryueda 0.2.0-pre.1" "$work/out"'
run missing "$good" RYUEDA_VERSION=9.9.9
check "a missing version fails" '[ "$status" -ne 0 ] && grep -q "no ryueda-9.9.9" "$work/out"'
run early "$early"
check "no release yet says to name a pre-release" '[ "$status" -ne 0 ] && grep -q "no ryueda release yet" "$work/out"'

# A checksum mismatch installs nothing.
run corrupt "$bad"
check "checksum mismatch fails" '[ "$status" -ne 0 ] && grep -q "checksum mismatch" "$work/out"'
check "checksum mismatch installs nothing" '[ ! -e "$work/home-corrupt/.ryueda/bin/ryueda" ]'

# Options.
run custom "$good" RYUEDA_HOME="$work/elsewhere" RYUEDA_NO_MODIFY_PATH=1
check "RYUEDA_HOME is honoured" '[ -x "$work/elsewhere/bin/ryueda" ]'
check "RYUEDA_NO_MODIFY_PATH leaves profiles alone" '[ ! -e "$work/home-custom/.profile" ]'
check "RYUEDA_NO_MODIFY_PATH leaves Git's global config alone" '[ ! -e "$work/home-custom/.gitconfig" ] && grep -q "Git.s global config left alone" "$work/out"'
# #1332 (as ryuplm's #1326): nor the desktop's registration, which would
# point at this home.
check "RYUEDA_NO_MODIFY_PATH leaves the desktop registration alone" '[ ! -e "$work/home-custom/.local/share/applications" ] && [ ! -e "$work/home-custom/Applications" ]'
check "RYUEDA_NO_MODIFY_PATH says the registration was left" 'grep -q "RYUEDA_NO_MODIFY_PATH=1: the desktop registration is left as it was" "$work/out"'
check "RYUEDA_NO_MODIFY_PATH still installs the app" '[ -x "$work/elsewhere/bin/ryueda-app" ]'
run nogit "$good" RYUEDA_NO_GIT_CONFIG=1
check "RYUEDA_NO_GIT_CONFIG leaves Git's config alone, profiles still edited" '[ "$status" -eq 0 ] && [ ! -e "$work/home-nogit/.gitconfig" ] && [ "$(markers "$work/home-nogit/.profile")" = 1 ]'
run noskills "$good" RYUEDA_NO_SKILLS=1
check "RYUEDA_NO_SKILLS leaves the skills out" '[ "$status" -eq 0 ] && [ ! -e "$work/home-noskills/.claude" ] && grep -q "RYUEDA_NO_SKILLS=1" "$work/out"'
check "RYUEDA_NO_MODIFY_PATH leaves the skills out" '[ ! -e "$work/home-custom/.claude" ]'
mkdir -p "$work/home-foreign/.claude/skills/ryueda-start"
echo mine >"$work/home-foreign/.claude/skills/ryueda-start/SKILL.md"
run foreign "$good"
check "a skill folder that isn't ryueda's is left alone" '[ "$status" -eq 0 ] && [ "$(cat "$work/home-foreign/.claude/skills/ryueda-start/SKILL.md")" = mine ] && grep -q "some skills were not installed" "$work/out"'
run claudecfg "$good" CLAUDE_CONFIG_DIR="$work/claude-cfg"
check "CLAUDE_CONFIG_DIR moves the skills" '[ -f "$work/claude-cfg/skills/ryueda-start/SKILL.md" ] && [ ! -e "$work/home-claudecfg/.claude" ]'
run onpath "$good" PATH="$work/home-onpath/.ryueda/bin:/usr/bin:/bin"
check "no PATH edit when already on PATH" '[ "$status" -eq 0 ] && [ ! -e "$work/home-onpath/.profile" ]'

# An unsupported platform, through a fake uname.
mkdir -p "$work/fakebin"
printf '#!/bin/sh\ncase "$1" in -s) echo Plan9 ;; *) echo mips ;; esac\n' >"$work/fakebin/uname"
chmod +x "$work/fakebin/uname"
TEST_PATH="$work/fakebin:/usr/bin:/bin" run plan9 "$good"
check "unsupported platform fails" '[ "$status" -ne 0 ] && grep -q "no ryueda build for Plan9 mips" "$work/out"'

if [ "$failures" -ne 0 ]; then
    echo "$failures installer test(s) failed"
    exit 1
fi
echo "all ryueda installer tests passed"
