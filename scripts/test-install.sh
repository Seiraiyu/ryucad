#!/bin/sh
# Tests install.sh against a fake release on disk.
#
#   scripts/test-install.sh [path/to/ryucad]   (default: target/release/ryucad)
#
# The fake release holds the given binary for every Unix target under two
# versions, with a stand-in for the desktop app and the files that register
# it, and the installer reaches it through RYUCAD_DOWNLOAD_BASE.
# The checks are strings evaluated later, so their $ must not expand early,
# and $status is read only inside them.
# shellcheck disable=SC2016,SC2034
set -eu

root=$(cd "$(dirname "$0")/.." && pwd)
binary=$(cd "$(dirname "${1:-target/release/ryucad}")" && pwd)/$(basename "${1:-target/release/ryucad}")
[ -x "$binary" ] || {
    echo "no binary at $binary; run cargo build --release -p ryucad first" >&2
    exit 1
}

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
failures=0
status=0

# release DIR [BINARY]: a fake release with v0.0.9 and v0.1.0 (latest),
# its ryucad BINARY (default: the one given).
release() {
    rbin=${2:-$binary}
    for v in 0.0.9 0.1.0; do
        d="$1/download/v$v"
        mkdir -p "$d"
        for t in x86_64-unknown-linux-musl aarch64-unknown-linux-musl aarch64-apple-darwin; do
            s="$work/stage/ryucad-$v-$t"
            mkdir -p "$s/share"
            cp "$rbin" "$s/ryucad"
            printf '#!/bin/sh\necho "{\\"ryucad\\":\\"%s\\"}"\n' "$v" >"$s/ryucad-app"
            chmod 755 "$s/ryucad-app"
            cp "$root/packaging/linux/ryucad.desktop" "$root/packaging/linux/ryucad.xml" \
                "$root/packaging/macos/Info.plist" "$s/share/"
            tar -czf "$d/ryucad-$v-$t.tar.gz" -C "$work/stage" "ryucad-$v-$t"
        done
        if command -v sha256sum >/dev/null 2>&1; then
            (cd "$d" && sha256sum -- *.tar.gz >SHA256SUMS)
        else
            (cd "$d" && shasum -a 256 -- *.tar.gz >SHA256SUMS)
        fi
    done
    echo v0.1.0 >"$1/latest"
}

good="$work/good"
release "$good"
bad="$work/bad"
release "$bad"
# A tampered download: the archives no longer match their checksums.
for f in "$bad"/download/v0.1.0/*.tar.gz; do printf x >>"$f"; done
# A daemon that outlives `daemon stop --all` (#1023): a ryucad that says
# so, as the real one does, and is the real one otherwise.
cat >"$work/stuck-ryucad" <<STUCK
#!/bin/sh
if [ "\$*" = "daemon stop --all" ]; then
    echo '{"ok":true,"result":{"stopped":1,"still_running":[{"address":"a","log":"l"}]},"warnings":[]}'
    exit 0
fi
exec "$binary" "\$@"
STUCK
chmod 755 "$work/stuck-ryucad"
stuck="$work/stuck"
release "$stuck" "$work/stuck-ryucad"
# One that took the connection and never answered (#1042).
cat >"$work/mute-ryucad" <<MUTE
#!/bin/sh
if [ "\$*" = "daemon stop --all" ]; then
    echo '{"ok":true,"result":{"stopped":1,"still_running":[{"address":"a","log":"l","answered":false}]},"warnings":[]}'
    exit 0
fi
exec "$binary" "\$@"
MUTE
chmod 755 "$work/mute-ryucad"
mute="$work/mute"
release "$mute" "$work/mute-ryucad"
# A ryucad from before 49 (RYUCAD_VERSION=0.11.1, say): no `skills`
# command, answered as such a ryucad answers it (exit 2, a usage error),
# and the real one otherwise.
cat >"$work/older-ryucad" <<OLDER
#!/bin/sh
if [ "\$1" = skills ]; then
    printf '%s\n' '{"error":{"code":"usage","message":"error: unrecognized subcommand '\''skills'\''"},"ok":false,"warnings":[]}'
    exit 2
fi
exec "$binary" "\$@"
OLDER
chmod 755 "$work/older-ryucad"
older="$work/older"
release "$older" "$work/older-ryucad"
# A ryucad whose `skills` goes wrong in a way no ryucad means to: noise on
# stderr and an answer that isn't JSON, with a zero exit.
cat >"$work/broken-ryucad" <<BROKEN
#!/bin/sh
if [ "\$1" = skills ]; then
    echo "ryucad: something went wrong" >&2
    echo "not json"
    exit 0
fi
exec "$binary" "\$@"
BROKEN
chmod 755 "$work/broken-ryucad"
broken="$work/broken"
release "$broken" "$work/broken-ryucad"

# run NAME BASE [VAR=VALUE...]: run the installer in a fresh HOME (kept
# across runs of the same NAME), capturing output and status.
run() {
    name=$1
    base=$2
    shift 2
    home="$work/home-$name"
    mkdir -p "$home"
    set +e
    env -i HOME="$home" PATH="${TEST_PATH:-/usr/bin:/bin}" RYUCAD_DOWNLOAD_BASE="file://$base" "$@" \
        sh "$root/install.sh" >"$work/out" 2>&1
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

markers() { grep -c "added by the ryucad installer" "$1" 2>/dev/null || true; }

# A fresh install, then a reinstall over it.
mkdir -p "$work/home-fresh" && : >"$work/home-fresh/.bashrc"
run fresh "$good"
check "fresh install succeeds" '[ "$status" -eq 0 ]'
check "binary installed" '[ -x "$work/home-fresh/.ryucad/bin/ryucad" ]'
check "reports the installed version" 'grep -q "\"ryucad\":" "$work/out"'
check "a fresh install says it added the PATH line" 'grep -q "added .*/.ryucad/bin to PATH in your shell profile" "$work/out"'
check ".profile gets the PATH line" '[ "$(markers "$work/home-fresh/.profile")" = 1 ]'
check ".bashrc gets the PATH line" '[ "$(markers "$work/home-fresh/.bashrc")" = 1 ]'
check ".bash_profile is not created" '[ ! -e "$work/home-fresh/.bash_profile" ]'
if command -v zsh >/dev/null 2>&1; then
    check ".zshenv gets the PATH line" '[ "$(markers "$work/home-fresh/.zshenv")" = 1 ]'
else
    check ".zshenv is not created without zsh" '[ ! -e "$work/home-fresh/.zshenv" ]'
fi
if command -v git >/dev/null 2>&1; then
    check "registers ryucad's diff driver with Git" 'git config -f "$work/home-fresh/.gitconfig" diff.ryucad.textconv | grep -q "/.ryucad/bin/ryucad'"'"' git textconv$"'
    check "registers ryucad's merge driver with Git" 'git config -f "$work/home-fresh/.gitconfig" merge.ryucad.driver | grep -q "/.ryucad/bin/ryucad'"'"' git merge-driver %O %A %B %P$"'
    check "says it registered ryucad with Git" 'grep -q "registered .*/.ryucad/bin/ryucad with Git" "$work/out"'
fi
# Agent skills (ryucad 49): installed by default, stamped and marked.
skills="$work/home-fresh/.claude/skills"
check "agent skills installed by default" '[ -f "$skills/ryucad-start/SKILL.md" ] && [ -f "$skills/ryucad-start/.ryucad-skill" ]'
check "the installed SKILL.md is stamped with ryucad's version" 'grep -q "^  ryucad-version: \"" "$skills/ryucad-start/SKILL.md"'
check "says where the skills went, and which" 'grep -q "installed the ryucad skills in .*/.claude/skills (.*ryucad-start.*); ryucad docs prints them too" "$work/out"'
# Before the reinstall: a user's own skill, and a stray file in ours.
printf 'mine\n' >"$work/mine.md"
mkdir -p "$skills/mine" "$skills/ryucad-start"
cp "$work/mine.md" "$skills/mine/SKILL.md"
echo stray >"$skills/ryucad-start/stray.md"
run fresh "$good"
check "reinstall succeeds" '[ "$status" -eq 0 ]'
check "a clean stop says nothing of daemons" '! grep -q "daemon didn" "$work/out"'
check "reinstall adds no second PATH line" '[ "$(markers "$work/home-fresh/.profile")" = 1 ]'
check "a reinstall says the profile has the line already" 'grep -q "/.ryucad/bin is in your shell profile but not this shell'"'"'s PATH" "$work/out" && ! grep -q "added .* to PATH" "$work/out"'
check "a reinstall replaces ryucad's skills whole" '[ -f "$skills/ryucad-start/SKILL.md" ] && [ ! -e "$skills/ryucad-start/stray.md" ]'
check "a reinstall leaves the user's own skill byte for byte" 'cmp -s "$work/mine.md" "$skills/mine/SKILL.md"'
check "a reinstall leaves no half-written folder" '[ -z "$(find "$skills" -maxdepth 1 -name ".ryucad-*")" ]'

# The desktop app and what lets the desktop open projects in it.
check "app installed" '[ -x "$work/home-fresh/.ryucad/bin/ryucad-app" ]'
desktop="$work/home-fresh/.local/share/applications/ryucad.desktop"
case "$(uname -s)" in
    Linux)
        # Unquoted when the path needs no quoting: xdg-open's generic mode
        # can't run a quoted program.
        check "desktop entry runs the installed app" 'grep -qx "Exec=$work/home-fresh/.ryucad/bin/ryucad-app %f" "$desktop"'
        if command -v desktop-file-validate >/dev/null 2>&1; then
            check "desktop entry is valid" 'desktop-file-validate "$desktop"'
        fi
        check "project MIME type registered" '[ -f "$work/home-fresh/.local/share/mime/packages/ryucad.xml" ]'
        # Folders open in the app through Open With, never by default: a
        # desktop with no default for folders (Xfce) takes the first entry
        # that lists them.
        check "desktop entry opens projects, not every folder" 'grep -qx "MimeType=application/x-ryucad-project;" "$desktop"'
        ;;
    Darwin)
        app="$work/home-fresh/Applications/ryucad.app"
        plist="$app/Contents/Info.plist"
        check "the app in ~/Applications" '[ -f "$plist" ]'
        # The window is the bundle's own executable, ryucad beside it
        # (#1022).
        check "the app is the bundle's executable" '[ -x "$app/Contents/MacOS/ryucad-app" ]'
        check "ryucad sits beside it" '[ -x "$app/Contents/MacOS/ryucad" ]'
        check "the bundle runs ryucad-app" '[ "$(plutil -extract CFBundleExecutable raw "$plist")" = ryucad-app ]'
        check "the bundle is com.seiraiyu.ryucad" '[ "$(plutil -extract CFBundleIdentifier raw "$plist")" = com.seiraiyu.ryucad ]'
        check "the bundle is an application" '[ "$(plutil -extract CFBundlePackageType raw "$plist")" = APPL ]'
        check "the bundle's version is the release's" '[ "$(plutil -extract CFBundleShortVersionString raw "$plist")" = 0.1.0 ]'
        check "the plist is well formed" 'plutil -lint "$plist"'
        check "no AppleScript applet is left" '[ ! -e "$app/Contents/Resources/Scripts/main.scpt" ]'
        check "the app on PATH is the bundle's" '[ -L "$work/home-fresh/.ryucad/bin/ryucad-app" ] && "$work/home-fresh/.ryucad/bin/ryucad-app" --version | grep -q 0.1.0'
        # Finder offers it for folders and for ryucad.json.
        types=$(plutil -extract CFBundleDocumentTypes json -o - "$plist" 2>/dev/null || true)
        check "the app opens folders" 'printf %s "$types" | grep -q "public.folder"'
        check "the app opens JSON" 'printf %s "$types" | grep -q "public.json"'
        check "the app is signed" 'codesign --verify "$app"'
        # The reinstall above replaced the app: no word of signing.
        check "says nothing of signing" '! grep -q "signature" "$work/out"'
        ;;
esac
if [ "$(uname -s)" = Linux ]; then
    run "with space" "$good"
    spaced="$work/home-with space/.local/share/applications/ryucad.desktop"
    check "a path with a space is quoted" 'grep -qx "Exec=\"$work/home-with space/.ryucad/bin/ryucad-app\" %f" "$spaced"'
    if command -v desktop-file-validate >/dev/null 2>&1; then
        check "the quoted entry is valid" 'desktop-file-validate "$spaced"'
    fi
fi
run noapp "$good" RYUCAD_NO_APP=1
check "RYUCAD_NO_APP installs the command only" '[ "$status" -eq 0 ] && [ -x "$work/home-noapp/.ryucad/bin/ryucad" ] && [ ! -e "$work/home-noapp/.ryucad/bin/ryucad-app" ]'
check "RYUCAD_NO_APP registers nothing" '[ ! -e "$work/home-noapp/.local/share/applications" ] && [ ! -e "$work/home-noapp/Applications" ]'

# A daemon still running after the stop is said, and the install goes on.
run stuck "$stuck"
check "a daemon that didn't stop is said" '[ "$status" -eq 0 ] && grep -q "warning: a ryucad daemon didn.t stop" "$work/out"'
run mute "$mute"
check "a daemon that never answered is said" '[ "$status" -eq 0 ] && grep -q "warning: a ryucad daemon didn.t stop (not answering)" "$work/out"'

# Pinned versions.
run pinned "$good" RYUCAD_VERSION=0.0.9
check "a pinned version installs" '[ "$status" -eq 0 ] && grep -q "installing ryucad 0.0.9" "$work/out"'
run missing "$good" RYUCAD_VERSION=v9.9.9
check "a missing version fails" '[ "$status" -ne 0 ] && grep -q "no ryucad-9.9.9" "$work/out"'

# A checksum mismatch installs nothing.
run corrupt "$bad"
check "checksum mismatch fails" '[ "$status" -ne 0 ] && grep -q "checksum mismatch" "$work/out"'
check "checksum mismatch installs nothing" '[ ! -e "$work/home-corrupt/.ryucad/bin/ryucad" ]'

# Options.
run custom "$good" RYUCAD_HOME="$work/elsewhere" RYUCAD_NO_MODIFY_PATH=1
check "RYUCAD_HOME is honoured" '[ -x "$work/elsewhere/bin/ryucad" ]'
check "RYUCAD_NO_MODIFY_PATH leaves profiles alone" '[ ! -e "$work/home-custom/.profile" ]'
# Git's global config is a user-wide file too (#1137, as ryueda's #1096).
check "RYUCAD_NO_MODIFY_PATH leaves Git's global config alone" '[ ! -e "$work/home-custom/.gitconfig" ] && grep -q "Git.s global config left alone" "$work/out"'
# #1331 (as ryuplm's #1326): nor the desktop's registration, which would
# point at this home.
check "RYUCAD_NO_MODIFY_PATH leaves the desktop registration alone" '[ ! -e "$work/home-custom/.local/share/applications" ] && [ ! -e "$work/home-custom/Applications" ]'
check "RYUCAD_NO_MODIFY_PATH says the registration was left" 'grep -q "RYUCAD_NO_MODIFY_PATH=1: the desktop registration is left as it was" "$work/out"'
check "RYUCAD_NO_MODIFY_PATH still installs the app" '[ -x "$work/elsewhere/bin/ryucad-app" ]'
check "RYUCAD_NO_MODIFY_PATH leaves the skills out" '[ ! -e "$work/home-custom/.claude" ] && grep -q "agent skills left out" "$work/out"'
run nogit "$good" RYUCAD_NO_GIT_CONFIG=1
check "RYUCAD_NO_GIT_CONFIG leaves Git's config alone, profiles still edited" '[ "$status" -eq 0 ] && [ ! -e "$work/home-nogit/.gitconfig" ] && [ "$(markers "$work/home-nogit/.profile")" = 1 ]'
run noskills "$good" RYUCAD_NO_SKILLS=1
check "RYUCAD_NO_SKILLS leaves the skills out" '[ "$status" -eq 0 ] && [ ! -e "$work/home-noskills/.claude" ]'
check "RYUCAD_NO_SKILLS says how to install them later" 'grep -q "agent skills left out (RYUCAD_NO_SKILLS=1 or RYUCAD_NO_MODIFY_PATH=1); install them later with: .*/.ryucad/bin/ryucad skills install" "$work/out"'
mkdir -p "$work/home-foreign/.claude/skills/ryucad-start"
printf 'theirs\n' >"$work/theirs.md"
cp "$work/theirs.md" "$work/home-foreign/.claude/skills/ryucad-start/SKILL.md"
run foreign "$good"
check "a skill folder that isn't ryucad's is left alone" '[ "$status" -eq 0 ] && cmp -s "$work/theirs.md" "$work/home-foreign/.claude/skills/ryucad-start/SKILL.md" && [ ! -e "$work/home-foreign/.claude/skills/ryucad-start/.ryucad-skill" ]'
check "the install says a skill was left out" 'grep -q "warning: some ryucad skills were not installed" "$work/out"'
check "the other skills still go in beside it" '[ -f "$work/home-foreign/.claude/skills/ryucad-parts/.ryucad-skill" ]'
run claudecfg "$good" CLAUDE_CONFIG_DIR="$work/claude-cfg"
check "CLAUDE_CONFIG_DIR moves the skills" '[ -f "$work/claude-cfg/skills/ryucad-start/SKILL.md" ] && [ ! -e "$work/home-claudecfg/.claude" ]'
run older "$older"
check "a ryucad without skills still installs" '[ "$status" -eq 0 ] && [ -x "$work/home-older/.ryucad/bin/ryucad" ]'
check "and says it ships none" 'grep -q "ryucad 0.1.0 ships no agent skills" "$work/out" && [ ! -e "$work/home-older/.claude" ]'
run broken "$broken"
check "a skills step that fails still installs" '[ "$status" -eq 0 ] && [ -x "$work/home-broken/.ryucad/bin/ryucad" ]'
check "and warns to run ryucad skills install" 'grep -q "warning: couldn.t install the agent skills; run: ryucad skills install" "$work/out" && ! grep -q "installed the ryucad skills" "$work/out"'
run onpath "$good" PATH="$work/home-onpath/.ryucad/bin:/usr/bin:/bin"
check "no PATH edit when already on PATH" '[ "$status" -eq 0 ] && [ ! -e "$work/home-onpath/.profile" ]'

# An unsupported platform, through a fake uname.
mkdir -p "$work/fakebin"
printf '#!/bin/sh\ncase "$1" in -s) echo Plan9 ;; *) echo mips ;; esac\n' >"$work/fakebin/uname"
chmod +x "$work/fakebin/uname"
TEST_PATH="$work/fakebin:/usr/bin:/bin" run plan9 "$good"
check "unsupported platform fails" '[ "$status" -ne 0 ] && grep -q "no ryucad build for Plan9 mips" "$work/out"'

if [ "$failures" -ne 0 ]; then
    echo "$failures installer test(s) failed"
    exit 1
fi
echo "all installer tests passed"
