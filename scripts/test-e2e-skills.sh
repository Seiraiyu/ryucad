#!/bin/sh
# Tests scripts/e2e-skills.sh (ryucad 56.A): this tree's installers, which
# write the skills, make the check apply, so a v0.13+ release can't pass
# as n/a; one that doesn't is n/a; and the check fails on missing or
# wrongly stamped skills.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
root=$(cd "$here/.." && pwd)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
failures=0
skills="$here/e2e-skills.sh"

# expect NAME WANT COMMAND...: COMMAND's output's last line is WANT, or
# with WANT "exit N", it exits N.
expect() {
    name=$1 want=$2
    shift 2
    status=0
    out=$("$@" 2>&1) || status=$?
    case "$want" in
        "exit "*) got="exit $status" ;;
        *) got=$(printf '%s\n' "$out" | tail -n 1) ;;
    esac
    if [ "$got" = "$want" ]; then
        echo "ok   $name"
    else
        echo "FAIL $name: wanted $want, got $got ($out)"
        failures=$((failures + 1))
    fi
}

expect "install.sh writes the skills: checked" true sh "$skills" applies "$root/install.sh"
expect "install-ryueda.sh writes the skills: checked" true sh "$skills" applies "$root/install-ryueda.sh"
printf '#!/bin/sh\necho an installer from before the skills\n' >"$work/old.sh"
expect "an installer without them: n/a" false sh "$skills" applies "$work/old.sh"

expect "missing skills fail" "exit 1" sh "$skills" check "$work/home" ryucad 0.13.1
mkdir -p "$work/home/.claude/skills/ryucad-start"
printf -- '---\nname: ryucad-start\nmetadata:\n  ryucad-version: "0.13.0"\n---\n' >"$work/home/.claude/skills/ryucad-start/SKILL.md"
expect "another version's skills fail" "exit 1" sh "$skills" check "$work/home" ryucad 0.13.1
expect "this version's skills pass" "exit 0" sh "$skills" check "$work/home" ryucad 0.13.0

[ "$failures" = 0 ] || exit 1
echo "e2e-skills tests passed"
