#!/usr/bin/env bash
# Which pull requests need no build and no test: those that change only the
# paths below. Everything else runs the whole of ci.yml, and so does any
# doubt: no base, an empty diff, a git command that fails.
#
#   ci-skip.sh full <base> <head>   prints full=true or full=false
#   ci-skip.sh hide                 removes those paths from the checkout
#   ci-skip.sh list                 prints them
#
# Every ci.yml job that builds or tests hides them first, so a build or a
# test that comes to read one fails in the pull request that makes it so.
# A path may be on the list only while that holds. A trailing slash is a
# folder and all in it; anything else is that one file.
set -euo pipefail

paths=(
  assets/
  .github/ISSUE_TEMPLATE/
  .github/PULL_REQUEST_TEMPLATE.md
  AGENTS.md
  CLAUDE.md
  CONTRIBUTING.md
  README.md
)

listed() {
  local p
  for p in "${paths[@]}"; do
    case "$p" in
      */) [[ "$1" == "$p"* ]] && return 0 ;;
      *) [[ "$1" == "$p" ]] && return 0 ;;
    esac
  done
  return 1
}

# Both names of a renamed file (--no-renames), and names as they are (-z).
full() {
  local changed name any=false
  changed=$(mktemp)
  if ! git diff --name-only --no-renames -z "$1...$2" -- >"$changed" 2>/dev/null; then
    echo "ci-skip.sh: no diff of $1...$2: everything runs" >&2
    echo full=true
    return
  fi
  while IFS= read -r -d '' name; do
    any=true
    if ! listed "$name"; then
      echo "ci-skip.sh: $name isn't on the list: everything runs" >&2
      echo full=true
      return
    fi
  done <"$changed"
  if [ "$any" = true ]; then
    echo "ci-skip.sh: only listed paths changed: nothing to build or test" >&2
    echo full=false
  else
    echo "ci-skip.sh: nothing changed: everything runs" >&2
    echo full=true
  fi
}

case "${1:-}" in
  full) full "${2:-}" "${3:-}" ;;
  hide)
    cd "$(git rev-parse --show-toplevel)"
    rm -rf -- "${paths[@]}"
    ;;
  list) printf '%s\n' "${paths[@]}" ;;
  *)
    echo "usage: ci-skip.sh full <base> <head> | hide | list" >&2
    exit 2
    ;;
esac
