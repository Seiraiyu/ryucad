#!/bin/sh
# Install ryueda from a GitHub release: Linux, macOS and WSL.
#
#   gh release download ryueda-v0.1.0 -R Seiraiyu/ryucad -p install-ryueda.sh -O - | sh
#
# ryueda's releases are tagged ryueda-vX.Y.Z, apart from ryucad's vX.Y.Z,
# so GitHub's "latest" release is never ryueda's: with no version given,
# this installs the newest ryueda release that isn't a pre-release.
#
# Environment:
#   RYUEDA_VERSION          version or tag to install: 0.1.0, v0.1.0 or
#                           ryueda-v0.1.0 (default: the newest release)
#   RYUEDA_HOME             install root (default: ~/.ryueda); the binary goes in bin/
#   RYUEDA_NO_MODIFY_PATH   set to 1 to leave shell profiles alone, and Git's
#                           global config and the desktop's registration of
#                           the app with them (#1332)
#   RYUEDA_NO_GIT_CONFIG    set to 1 to leave Git's global config alone (no
#                           `ryueda git install --global`: try-outs, CI caches)
#   RYUEDA_NO_APP           set to 1 to install the ryueda command only, not
#                           the desktop app (servers, CI)
#   RYUEDA_NO_SKILLS        set to 1 to leave the agent skills out; by default
#                           they go in ~/.claude/skills (CLAUDE_CONFIG_DIR's
#                           skills when that is set). RYUEDA_NO_MODIFY_PATH=1
#                           leaves them out too
#   GH_TOKEN, GITHUB_TOKEN  a token for a private repository (else `gh auth token`)
#   RYUEDA_DOWNLOAD_BASE    a mirror laid out as <base>/releases (the API's
#                           list of releases) and <base>/download/<tag>/<asset>;
#                           used by tests
set -eu

REPO="Seiraiyu/ryucad"
API="https://api.github.com/repos/$REPO"
MARKER="# added by the ryueda installer"

say() { printf 'ryueda-install: %s\n' "$*" >&2; }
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
        *) die "no ryueda build for $os $arch. Supported: Linux x86_64 and aarch64, macOS arm64 (and Windows x64 through install-ryueda.ps1)" ;;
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

# newest FILE: the newest ryueda release in the API's list of releases
# (newest first, one key a line), drafts and pre-releases left out.
newest() {
    awk '
        /"tag_name": *"/ { t = $0; sub(/.*"tag_name": *"/, "", t); sub(/".*/, "", t); d = "" }
        /"draft": *(true|false)/ { d = ($0 ~ /true/) ? "true" : "false" }
        /"prerelease": *(true|false)/ {
            if (t ~ /^ryueda-v/ && d == "false" && $0 ~ /false/) { print t; exit }
        }
    ' "$1"
}

# register BIN SHARE: lets the desktop open projects in the app: a desktop
# entry and the project MIME type on Linux, ~/Applications/ryueda.app on
# macOS. Running it again replaces them.
register() {
    case "$(uname -s)" in
        Linux)
            data=${XDG_DATA_HOME:-$HOME/.local/share}
            mkdir -p "$data/applications" "$data/mime/packages"
            # The program, quoted only if it must be: xdg-open's generic
            # mode can't run a quoted one. Inside quotes the desktop-entry
            # spec escapes \ " ` and $ with a backslash, itself escaped.
            exe="$1/ryueda-app"
            case "$exe" in
                *[!A-Za-z0-9/._+-]*)
                    exe=$(printf '%s' "$exe" | sed 's/[\\"`$]/\\\\&/g')
                    exe="\"$exe\""
                    ;;
            esac
            # As a sed replacement, & | and \ are special.
            exe=$(printf '%s' "$exe" | sed 's/[&|\\]/\\&/g')
            sed "s|@EXEC@|$exe|g" "$2/ryueda.desktop" >"$data/applications/ryueda.desktop"
            cp "$2/ryueda.xml" "$data/mime/packages/ryueda.xml"
            if command -v update-mime-database >/dev/null 2>&1; then
                update-mime-database "$data/mime" >/dev/null 2>&1 || true
            fi
            if command -v update-desktop-database >/dev/null 2>&1; then
                update-desktop-database "$data/applications" >/dev/null 2>&1 || true
            fi
            ;;
        Darwin)
            # A launcher compiled here, so it knows where the binaries are.
            if command -v osacompile >/dev/null 2>&1; then
                mkdir -p "$HOME/Applications"
                sed "s|@BIN@|$1|g" "$2/ryueda.applescript" >"$tmp/ryueda.applescript"
                app="$HOME/Applications/ryueda.app"
                rm -rf "$app"
                # osacompile signs what it makes and says so on stderr
                # ("replacing existing signature"); only real faults show.
                status=0
                osacompile -o "$app" "$tmp/ryueda.applescript" 2>"$tmp/osacompile.err" || status=$?
                grep -v 'replacing existing signature' "$tmp/osacompile.err" >&2 || true
                [ "$status" -eq 0 ] || die "could not compile the launcher $app"
                # Offered by Finder (Open With, not the default) for
                # folders and JSON files: ryueda.json is plain JSON.
                plutil -replace CFBundleIdentifier -string com.seiraiyu.ryueda "$app/Contents/Info.plist"
                plutil -replace CFBundleDocumentTypes -json '[
                    {"CFBundleTypeName": "Folder", "CFBundleTypeRole": "Viewer",
                     "LSHandlerRank": "Alternate", "LSItemContentTypes": ["public.folder"]},
                    {"CFBundleTypeName": "ryueda project", "CFBundleTypeRole": "Viewer",
                     "LSHandlerRank": "Alternate", "LSItemContentTypes": ["public.json"]}
                ]' "$app/Contents/Info.plist"
                codesign --force --sign - "$app" >/dev/null 2>&1 || true
                lsregister=/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister
                if [ -x "$lsregister" ]; then
                    "$lsregister" -f "$app" >/dev/null 2>&1 || true
                fi
            fi
            ;;
    esac
}

main() {
    target=$(detect_target)
    token=$(find_token)
    base=${RYUEDA_DOWNLOAD_BASE:-}
    auth=""
    [ -n "$token" ] && auth="Authorization: Bearer $token"

    tmp=$(mktemp -d)
    trap 'rm -rf "$tmp"' EXIT

    # Which version.
    tag=${RYUEDA_VERSION:-}
    if [ -z "$tag" ]; then
        if [ -n "$base" ]; then
            fetch "$base/releases" "$tmp/releases.json" || die "no list of releases at $base"
        elif [ -n "$auth" ]; then
            fetch "$API/releases?per_page=100" "$tmp/releases.json" "$auth" || private_hint "$API"
        else
            fetch "$API/releases?per_page=100" "$tmp/releases.json" || private_hint "$API"
        fi
        tag=$(newest "$tmp/releases.json")
        [ -n "$tag" ] || die "no ryueda release yet; set RYUEDA_VERSION to a pre-release's tag"
    fi
    case "$tag" in
        ryueda-v*) ;;
        v*) tag="ryueda-$tag" ;;
        *) tag="ryueda-v$tag" ;;
    esac
    version=${tag#ryueda-v}
    [ -n "$version" ] || die "could not work out the version"
    asset="ryueda-$version-$target.tar.gz"
    say "installing ryueda $version for $target"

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
    home=${RYUEDA_HOME:-$HOME/.ryueda}
    bin="$home/bin"
    mkdir -p "$bin"
    cp "$tmp/ryueda-$version-$target/ryueda" "$bin/.ryueda.new"
    chmod 755 "$bin/.ryueda.new"
    mv -f "$bin/.ryueda.new" "$bin/ryueda"
    # Daemons from the old version must not keep running.
    "$bin/ryueda" daemon stop --all >/dev/null 2>&1 || true
    # git diff and git merge read ryueda's files through ryueda: its
    # textconv and merge driver, in the user's Git config.
    if [ "${RYUEDA_NO_GIT_CONFIG:-0}" = 1 ] || [ "${RYUEDA_NO_MODIFY_PATH:-0}" = 1 ]; then
        say "Git's global config left alone; for git diff and merge of ryueda files run: $bin/ryueda git install --global"
    elif command -v git >/dev/null 2>&1; then
        if "$bin/ryueda" git install --global >/dev/null 2>&1; then
            say "registered $bin/ryueda with Git (global diff.ryueda.textconv, merge.ryueda.driver)"
        else
            say "warning: couldn't register ryueda with Git; run: ryueda git install --global"
        fi
    fi

    # Agent skills (ryueda 15.F): the guides agents load, written by the
    # binary itself; `ryueda docs` prints the same text.
    if [ "${RYUEDA_NO_SKILLS:-0}" = 1 ] || [ "${RYUEDA_NO_MODIFY_PATH:-0}" = 1 ]; then
        say "agent skills left out (RYUEDA_NO_SKILLS=1 or RYUEDA_NO_MODIFY_PATH=1); install them with: $bin/ryueda skills install"
    elif skills=$("$bin/ryueda" skills install 2>/dev/null); then
        where=$(printf '%s' "$skills" | sed -n 's/.*"dir":"\([^"]*\)".*/\1/p')
        say "installed the ryueda skills in ${where:-~/.claude/skills} (ryueda docs prints them too)"
        case "$skills" in
            *'"skipped":[]'*) ;;
            *) say "warning: some skills were not installed: a folder of the same name isn't ryueda's: $skills" ;;
        esac
    else
        say "warning: couldn't install the agent skills; run: ryueda skills install"
    fi

    # The desktop app, unless only the command is wanted.
    staged="$tmp/ryueda-$version-$target"
    if [ "${RYUEDA_NO_APP:-0}" = 1 ]; then
        say "RYUEDA_NO_APP=1: the desktop app is not installed"
    elif [ -f "$staged/ryueda-app" ]; then
        cp "$staged/ryueda-app" "$bin/.ryueda-app.new"
        chmod 755 "$bin/.ryueda-app.new"
        mv -f "$bin/.ryueda-app.new" "$bin/ryueda-app"
        # #1332 (as ryuplm's #1326): the desktop has one registration, the
        # user's; an install told to leave the environment alone leaves it too.
        if [ "${RYUEDA_NO_MODIFY_PATH:-0}" = 1 ]; then
            say "RYUEDA_NO_MODIFY_PATH=1: the desktop registration is left as it was; run $bin/ryueda-app directly"
        else
            register "$bin" "$staged/share"
        fi
        "$bin/ryueda-app" --version >/dev/null 2>&1 ||
            say "warning: ryueda-app doesn't run on this machine (on Linux it needs glibc 2.35 or newer); the ryueda command works without it"
    fi

    # PATH.
    case ":$PATH:" in
        *":$bin:"*) ;;
        *)
            if [ "${RYUEDA_NO_MODIFY_PATH:-0}" = 1 ]; then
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
                    [ -f "$fish/ryueda.fish" ] || wrote=1
                    mkdir -p "$fish"
                    printf '%s\nfish_add_path "%s"\n' "$MARKER" "$bin" >"$fish/ryueda.fish"
                fi
                if [ -n "$wrote" ]; then
                    say "added $bin to PATH in your shell profile; open a new shell or run: $line"
                else
                    say "$bin is in your shell profile but not this shell's PATH; open a new shell or run: $line"
                fi
            fi
            ;;
    esac

    "$bin/ryueda" version
}

main "$@"
