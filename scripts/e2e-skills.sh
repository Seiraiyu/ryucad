#!/bin/sh
# e2e.yml's skills check (design 1606, ryucad 56.A).
#
#   scripts/e2e-skills.sh applies INSTALLER
#     prints true when the release's own installer (its install*.sh, as
#     published) writes the agent skills (`skills install`), else false:
#     v0.12.x's and ryueda-v0.3.x's don't, so their check is n/a; every
#     release since ryucad 49 and ryueda 15.F does, and is checked.
#   scripts/e2e-skills.sh check HOME PRODUCT VERSION
#     fails unless HOME/.claude/skills/PRODUCT-start/SKILL.md is stamped
#     PRODUCT-version: "VERSION".
set -eu
case "${1:-}" in
    applies)
        if grep -q 'skills install' "$2"; then echo true; else echo false; fi
        ;;
    check)
        f="$2/.claude/skills/$3-start/SKILL.md"
        if [ ! -f "$f" ]; then
            echo "::error::no $f: the installer wrote no $3 skills"
            exit 1
        fi
        if ! grep -q "^  $3-version: \"$4\"" "$f"; then
            echo "::error::$f isn't stamped $4"
            exit 1
        fi
        echo "$f is stamped $4"
        ;;
    *)
        echo "usage: e2e-skills.sh applies INSTALLER | check HOME PRODUCT VERSION" >&2
        exit 2
        ;;
esac
