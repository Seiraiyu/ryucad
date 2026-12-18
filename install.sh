#!/bin/sh
# Install ryucad from a GitHub release: Linux, macOS and WSL.
#
#   curl -fsSL https://github.com/Seiraiyu/ryucad/releases/latest/download/install.sh | sh
#
# Environment:
#   RYUCAD_VERSION          tag to install (default: the latest release)
#   RYUCAD_HOME             install root (default: ~/.ryucad); the binary goes in bin/
#   RYUCAD_NO_MODIFY_PATH   set to 1 to leave shell profiles alone, and Git's
#                           global config, the desktop's registration of the
#                           app and the agent skills with them (#1331)
#   RYUCAD_NO_GIT_CONFIG    set to 1 to leave Git's global config alone (no
#                           `ryucad git install --global`: try-outs, CI caches)
#   RYUCAD_NO_APP           set to 1 to install the ryucad command only, not the
#                           desktop app (servers, CI)
#   RYUCAD_NO_SKILLS        set to 1 to leave the agent skills out; by default
#                           `ryucad skills install` puts them in ~/.claude/skills
#                           ($CLAUDE_CONFIG_DIR/skills when that is set)
#   GH_TOKEN, GITHUB_TOKEN  a token for a private repository (else `gh auth token`)
#   RYUCAD_DOWNLOAD_BASE    a mirror laid out as <base>/latest and
#                           <base>/download/<tag>/<asset>; used by tests
set -eu

REPO="Seiraiyu/ryucad"
API="https://api.github.com/repos/$REPO"
MARKER="# added by the ryucad installer"

say() { printf 'ryucad-install: %s\n' "$*" >&2; }
die() {
    say "error: $*"
    exit 1
}

# The release target for this machine, or exit with the supported list.
detect_target() {
    os=$(uname -s)
    arch=$(uname -m)
    case "$arch" in
        x86_64 | amd64) arch=x86_64 ;;
        aarch64 | arm64) arch=aarch64 ;;
    esac
    # An x86_64 shell under Rosetta on Apple silicon still wants arm64.
    if [ "$os" = Darwin ] && [ "$arch" = x86_64 ] &&
        [ "$(sysctl -n sysctl.proc_translated 2>/dev/null || echo 0)" = 1 ]; then
        arch=aarch64
    fi
    case "$os-$arch" in
        Linux-x86_64) echo x86_64-unknown-linux-musl ;;
        Linux-aarch64) echo aarch64-unknown-linux-musl ;;
        Darwin-aarch64) echo aarch64-apple-darwin ;;
        *) die "no ryucad build for $os $arch. Supported: Linux x86_64 and aarch64, macOS arm64 (and Windows x64 through install.ps1)" ;;
    esac
}

# A token for the GitHub API, or nothing for anonymous access.
find_token() {
    if [ -n "${GH_TOKEN:-}" ]; then
        echo "$GH_TOKEN"
    elif [ -n "${GITHUB_TOKEN:-}" ]; then
        echo "$GITHUB_TOKEN"
    elif command -v gh >/dev/null 2>&1; then
        gh auth token 2>/dev/null || true
    fi
}

# fetch URL OUT [HEADER...]: download URL to OUT (`-` for stdout).
fetch() {
    url=$1
    out=$2
    shift 2
    if command -v curl >/dev/null 2>&1; then
        # The remaining arguments are headers.
        n=$#
        for h; do set -- "$@" -H "$h"; done
        shift "$n"
        curl -fsSL --proto '=https,file' "$@" -o "$out" "$url"
    elif command -v wget >/dev/null 2>&1; then
        [ "$#" -eq 0 ] || die "downloading with a token needs curl"
        wget -q -O "$out" "$url"
    else
        die "need curl or wget"
    fi
}

# GitHub answers 404 both for a missing release and a private repository.
private_hint() {
    if [ -n "${auth:-}" ]; then
        die "could not reach $1: no such release, or the token cannot read $REPO"
    fi
    die "could not reach $1. If the repository is private, set GH_TOKEN or run 'gh auth login' first"
}

# register BIN SHARE: lets the desktop open projects in the app: a desktop
# entry and the project MIME type on Linux, ~/Applications/ryucad.app on
# macOS. Running it again replaces them.
register() {
    case "$(uname -s)" in
        Linux)
            data=${XDG_DATA_HOME:-$HOME/.local/share}
            mkdir -p "$data/applications" "$data/mime/packages"
            # The program, quoted only if it must be: xdg-open's generic
            # mode can't run a quoted one. Inside quotes the desktop-entry
            # spec escapes \ " ` and $ with a backslash, itself escaped.
            exe="$1/ryucad-app"
            case "$exe" in
                *[!A-Za-z0-9/._+-]*)
                    exe=$(printf '%s' "$exe" | sed 's/[\\"`$]/\\\\&/g')
                    exe="\"$exe\""
                    ;;
            esac
            # As a sed replacement, & | and \ are special.
            exe=$(printf '%s' "$exe" | sed 's/[&|\\]/\\&/g')
            sed "s|@EXEC@|$exe|g" "$2/ryucad.desktop" >"$data/applications/ryucad.desktop"
            cp "$2/ryucad.xml" "$data/mime/packages/ryucad.xml"
            if command -v update-mime-database >/dev/null 2>&1; then
                update-mime-database "$data/mime" >/dev/null 2>&1 || true
            fi
            if command -v update-desktop-database >/dev/null 2>&1; then
                update-desktop-database "$data/applications" >/dev/null 2>&1 || true
            fi
            ;;
        Darwin)
            # The window is the bundle's own executable, so Apple events sent
            # to com.seiraiyu.ryucad reach it (#1022), and Finder's Open With
            # hands it folders itself. ryucad is copied beside it: the app
            # finds ryucad there before PATH, and a Finder launch has no
            # shell PATH (a link out of the bundle would break its signature).
            mkdir -p "$HOME/Applications"
            app="$HOME/Applications/ryucad.app"
            rm -rf "$app"
            mkdir -p "$app/Contents/MacOS"
            cp "$1/ryucad-app" "$app/Contents/MacOS/ryucad-app"
            cp "$1/ryucad" "$app/Contents/MacOS/ryucad"
            sed "s|@VERSION@|$version|g" "$2/Info.plist" >"$app/Contents/Info.plist"
            # The command on PATH is the bundle's, so both are one build.
            ln -sf "$app/Contents/MacOS/ryucad-app" "$1/ryucad-app"
            # Signed ad hoc, as Apple silicon needs, and told to Launch
            # Services.
            codesign --force --sign - "$app" >/dev/null 2>&1 || true
            lsregister=/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister
            if [ -x "$lsregister" ]; then
                "$lsregister" -f "$app" >/dev/null 2>&1 || true
            fi
            ;;
    esac
}

main() {
    target=$(detect_target)
    token=$(find_token)
    base=${RYUCAD_DOWNLOAD_BASE:-}
    auth=""
    [ -n "$token" ] && auth="Authorization: Bearer $token"

    tmp=$(mktemp -d)
    trap 'rm -rf "$tmp"' EXIT

    # Which version.
    tag=${RYUCAD_VERSION:-}
    if [ -z "$tag" ]; then
        if [ -n "$base" ]; then
            fetch "$base/latest" "$tmp/latest" || die "no latest version at $base"
            tag=$(tr -d ' \r\n' <"$tmp/latest")
        else
            if [ -n "$auth" ]; then
                fetch "$API/releases/latest" "$tmp/latest.json" "$auth" || private_hint "$API"
            else
                fetch "$API/releases/latest" "$tmp/latest.json" || private_hint "$API"
            fi
            tag=$(sed -n 's/.*"tag_name": *"\([^"]*\)".*/\1/p' "$tmp/latest.json" | head -n 1)
        fi
    fi
    case "$tag" in v*) ;; *) tag="v$tag" ;; esac
    [ "$tag" != v ] || die "could not work out the latest version"
    version=${tag#v}
    asset="ryucad-$version-$target.tar.gz"
    say "installing ryucad $version for $target"

    # Download the archive and the checksums.
    if [ -n "$base" ]; then
        fetch "$base/download/$tag/$asset" "$tmp/$asset" || die "no $asset in release $tag"
        fetch "$base/download/$tag/SHA256SUMS" "$tmp/SHA256SUMS" || die "no SHA256SUMS in release $tag"
    elif [ -n "$auth" ]; then
        # The API's asset endpoint works for private and public repositories.
        fetch "$API/releases/tags/$tag" "$tmp/release.json" "$auth" || private_hint "release $tag"
        for name in "$asset" SHA256SUMS; do
            url=$(awk -v want="$name" '
                /"url": *"[^"]*\/releases\/assets\/[0-9]+"/ { u = $0; sub(/.*"url": *"/, "", u); sub(/".*/, "", u) }
                /"name": *"/ { n = $0; sub(/.*"name": *"/, "", n); sub(/".*/, "", n); if (n == want && u != "") { print u; exit } }
            ' "$tmp/release.json")
            [ -n "$url" ] || die "no $name in release $tag"
            fetch "$url" "$tmp/$name" "$auth" "Accept: application/octet-stream" || die "could not download $name"
        done
    else
        dl="https://github.com/$REPO/releases/download/$tag"
        fetch "$dl/$asset" "$tmp/$asset" || private_hint "$dl/$asset"
        fetch "$dl/SHA256SUMS" "$tmp/SHA256SUMS" || die "no SHA256SUMS in release $tag"
    fi

    # Verify before anything is installed.
    want=$(awk -v f="$asset" '$2 == f || $2 == "*" f { print $1 }' "$tmp/SHA256SUMS")
    [ -n "$want" ] || die "$asset is not listed in SHA256SUMS"
    if command -v sha256sum >/dev/null 2>&1; then
        got=$(sha256sum "$tmp/$asset" | awk '{ print $1 }')
    else
        got=$(shasum -a 256 "$tmp/$asset" | awk '{ print $1 }')
    fi
    [ "$got" = "$want" ] || die "checksum mismatch for $asset: expected $want, got $got"

    # Install: a rename in the same directory replaces a running binary atomically.
    tar -xzf "$tmp/$asset" -C "$tmp"
    home=${RYUCAD_HOME:-$HOME/.ryucad}
    bin="$home/bin"
    mkdir -p "$bin"
    cp "$tmp/ryucad-$version-$target/ryucad" "$bin/.ryucad.new"
    chmod 755 "$bin/.ryucad.new"
    mv -f "$bin/.ryucad.new" "$bin/ryucad"
    # Daemons from the old version must not keep running.
    # One still running after the wait (#1023) is said, not hidden.
    stopped=$("$bin/ryucad" daemon stop --all 2>/dev/null) || true
    # One that took the connection and never answered (#1042) is said too.
    case $stopped in
    *'"answered":false'*)
        say "warning: a ryucad daemon didn't stop (not answering) and still runs the old version; end it, then run: ryucad daemon stop --all"
        ;;
    *still_running*)
        say "warning: a ryucad daemon didn't stop and still runs the old version; close its window, or end it, then run: ryucad daemon stop --all"
        ;;
    esac
    # git diff reads ryucad's files through ryucad: its driver, in the
    # user's Git config.
    # Not when told to leave user-wide files alone (#1137): an install into
    # another RYUCAD_HOME would re-point every repository's drivers at it.
    if [ "${RYUCAD_NO_GIT_CONFIG:-0}" = 1 ] || [ "${RYUCAD_NO_MODIFY_PATH:-0}" = 1 ]; then
        say "Git's global config left alone; for git diff and merge of ryucad files run: $bin/ryucad git install --global"
    elif command -v git >/dev/null 2>&1; then
        if "$bin/ryucad" git install --global >/dev/null 2>&1; then
            say "registered $bin/ryucad with Git (global diff.ryucad.textconv, merge.ryucad.driver)"
        else
            say "warning: couldn't register ryucad with Git; run: ryucad git install --global"
        fi
    fi

    # Agent skills (ryucad 49, design 1436): the guides agents load,
    # written by the binary itself, which knows the folder, marks its own
    # and replaces only those; `ryucad docs` prints the same text. Never
    # a failed install: the binary works without them.
    if [ "${RYUCAD_NO_SKILLS:-0}" = 1 ] || [ "${RYUCAD_NO_MODIFY_PATH:-0}" = 1 ]; then
        say "agent skills left out (RYUCAD_NO_SKILLS=1 or RYUCAD_NO_MODIFY_PATH=1); install them later with: $bin/ryucad skills install"
    elif skills=$("$bin/ryucad" skills install 2>/dev/null) &&
        case "$skills" in *'"ok":true'*) true ;; *) false ;; esac; then
        where=$(printf '%s' "$skills" | sed -n 's/.*"dir":"\([^"]*\)".*/\1/p')
        names=$(printf '%s' "$skills" | sed -n 's/.*"installed":\[\([^]]*\)\].*/\1/p' | sed 's/"//g; s/,/, /g')
        say "installed the ryucad skills in ${where:-$HOME/.claude/skills} ($names); ryucad docs prints them too"
        case "$skills" in
            *'"skipped":[]'*) ;;
            *) say "warning: some ryucad skills were not installed: a folder of the same name isn't ryucad's (it has no .ryucad-skill); move it aside, then run: ryucad skills install" ;;
        esac
    else
        case "$skills" in
            *"unrecognized subcommand"*) say "ryucad $version ships no agent skills; a newer ryucad installs them" ;;
            *) say "warning: couldn't install the agent skills; run: ryucad skills install" ;;
        esac
    fi

    # The desktop app, unless only the command is wanted.
    staged="$tmp/ryucad-$version-$target"
    if [ "${RYUCAD_NO_APP:-0}" = 1 ]; then
        say "RYUCAD_NO_APP=1: the desktop app is not installed"
    elif [ -f "$staged/ryucad-app" ]; then
        cp "$staged/ryucad-app" "$bin/.ryucad-app.new"
        chmod 755 "$bin/.ryucad-app.new"
        mv -f "$bin/.ryucad-app.new" "$bin/ryucad-app"
        # #1331 (as ryuplm's #1326): the desktop has one registration, the
        # user's; an install told to leave the environment alone leaves it too.
        if [ "${RYUCAD_NO_MODIFY_PATH:-0}" = 1 ]; then
            say "RYUCAD_NO_MODIFY_PATH=1: the desktop registration is left as it was; run $bin/ryucad-app directly"
        else
            register "$bin" "$staged/share"
        fi
        "$bin/ryucad-app" --version >/dev/null 2>&1 ||
            say "warning: ryucad-app doesn't run on this machine (on Linux it needs glibc 2.35 or newer); the ryucad command works without it"
    fi

    # PATH.
    case ":$PATH:" in
        *":$bin:"*) ;;
        *)
            if [ "${RYUCAD_NO_MODIFY_PATH:-0}" = 1 ]; then
                say "add $bin to your PATH"
            else
                line="export PATH=\"$bin:\$PATH\""
                # .profile always; bash's own files when they exist (a login
                # bash skips .profile if .bash_profile exists); zsh reads
                # .zshenv in every shell, so it is created when zsh is installed.
                rcs="$HOME/.profile"
                for rc in "$HOME/.bash_profile" "$HOME/.bashrc"; do
                    [ -f "$rc" ] && rcs="$rcs $rc"
                done
                command -v zsh >/dev/null 2>&1 && rcs="$rcs ${ZDOTDIR:-$HOME}/.zshenv"
                wrote=
                for rc in $rcs; do
                    if ! grep -qF "$MARKER" "$rc" 2>/dev/null; then
                        printf '\n%s\n%s\n' "$MARKER" "$line" >>"$rc"
                        wrote=1
                    fi
                done
                fish="$HOME/.config/fish/conf.d"
                if [ -d "$HOME/.config/fish" ]; then
                    [ -f "$fish/ryucad.fish" ] || wrote=1
                    mkdir -p "$fish"
                    printf '%s\nfish_add_path "%s"\n' "$MARKER" "$bin" >"$fish/ryucad.fish"
                fi
                if [ -n "$wrote" ]; then
                    say "added $bin to PATH in your shell profile; open a new shell or run: $line"
                else
                    say "$bin is in your shell profile but not this shell's PATH; open a new shell or run: $line"
                fi
            fi
            ;;
    esac

    "$bin/ryucad" version
}

main "$@"
