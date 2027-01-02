#!/usr/bin/env bash
# ci-skip.sh over a repository made for it: what skips, and all that must not.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
dir=$(mktemp -d)
trap 'rm -rf "$dir"' EXIT
cd "$dir"
git init -q -b main
git config user.name Test
git config user.email t@example.com
git config commit.gpgsign false
mkdir -p assets .github/ISSUE_TEMPLATE .github/workflows crates/a/assets docs/claude
for f in README.md CLAUDE.md assets/app.gif .github/ISSUE_TEMPLATE/bug.yml .github/workflows/ci.yml \
  crates/a/lib.rs crates/a/README.md crates/a/assets/x.gif docs/claude/a.md LICENSE Cargo.toml; do
  printf 'one line that a rename keeps\n%s\n' "$f" >"$f"
done
git add -A && git commit -qm base
base=$(git rev-parse HEAD)

# want <true|false> <what>: the pull request made by the change since base.
want() {
  git add -A && git commit -q --allow-empty -m "$2"
  got=$(bash "$here/ci-skip.sh" full "$base" HEAD 2>/dev/null)
  if [ "$got" != "full=$1" ]; then
    echo "$2: got $got, want full=$1" >&2
    exit 1
  fi
  git reset -q --hard "$base"
}

echo x >>README.md; want false "a top-level page"
echo x >>README.md; echo x >assets/new.gif; rm assets/app.gif; want false "pages and animations"
echo x >>.github/ISSUE_TEMPLATE/bug.yml; want false "an issue form"
echo x >"assets/a \"b\"
c.gif"; want false "an animation with a strange name"

echo x >>README.md; echo x >>crates/a/lib.rs; want true "a page and code"
echo x >>crates/a/README.md; want true "a page inside a crate"
echo x >>crates/a/assets/x.gif; want true "a crate's own assets"
echo x >README.md.rs; want true "a name that starts as a listed one"
echo x >assets2; want true "a name that starts as a listed folder"
git mv crates/a/lib.rs assets/lib.rs; want true "code moved into a listed folder"
git mv assets/app.gif crates/a/app.gif; want true "an animation moved into a crate"
rm crates/a/lib.rs; want true "code deleted"
echo x >>.github/workflows/ci.yml; want true "a workflow"
echo x >>docs/claude/a.md; want true "a guide"
echo x >>LICENSE; want true "the licence"
want true "nothing"

# What it can't work out runs everything.
echo x >>README.md; git commit -qam page
for pair in "0000000000000000000000000000000000000000 HEAD" "$base nowhere" "'' HEAD"; do
  eval "set -- $pair"
  [ "$(bash "$here/ci-skip.sh" full "$1" "$2" 2>/dev/null)" = full=true ] || { echo "$pair: must run everything" >&2; exit 1; }
done
[ "$(bash "$here/ci-skip.sh" full 2>/dev/null)" = full=true ] || { echo "no commits: must run everything" >&2; exit 1; }

# Main moving on after the pull request left it isn't its change.
git checkout -q -b main2 "$base"; echo x >>crates/a/lib.rs; git commit -qam "main moves"
[ "$(bash "$here/ci-skip.sh" full main2 main 2>/dev/null)" = full=false ] || { echo "main's own changes counted" >&2; exit 1; }

# hide removes the listed paths, from any folder, and nothing else.
git reset -q --hard "$base"
(cd crates/a && bash "$here/ci-skip.sh" hide)
left=$(git ls-files -d | LC_ALL=C sort | tr '\n' ' ')
[ "$left" = ".github/ISSUE_TEMPLATE/bug.yml CLAUDE.md README.md assets/app.gif " ] || { echo "hid: $left" >&2; exit 1; }

# Each listed path is there: one renamed or deleted leaves the list too, and
# a release copies the README (release.yml), which no CI run would miss.
while IFS= read -r p; do
  [ -e "$here/../$p" ] || { echo "$p is on the list but isn't in the repository" >&2; exit 1; }
done < <(bash "$here/ci-skip.sh" list)

# The question is asked only of a pull request onto main.
grep -q "if: github.event_name == 'pull_request' && github.event.pull_request.base.ref == 'main'$" \
  "$here/../.github/workflows/ci.yml" || { echo "ci.yml may skip a pull request that isn't onto main" >&2; exit 1; }

# Every job but these waits for the answer, and hides the paths first if it
# checks out: a job added without either is caught here. (A test job runs
# unless its build was skipped, and main-red runs only for main.)
wf="$here/../.github/workflows/ci.yml"
awk '
  function done_() {
    if (job == "" || job == "changes" || job == "main-red") return
    if (!asks) { print job " doesn'"'"'t ask changes, nor a job that does"; bad = 1 }
    if (job != "fmt" && out && hide != out + 1) { print job " builds or tests without hiding the listed paths right after its checkout"; bad = 1 }
  }
  /^jobs:/ { on = 1; next }
  !on { next }
  /^  [a-z0-9-]+:$/ { done_(); job = $1; sub(":", "", job); asks = out = hide = n = 0; jobs++; next }
  /^    needs: changes$/ { needs = job }
  /^    if: \$\{\{ !cancelled\(\) && needs\.changes\.outputs\.full != .false. \}\}$/ { if (needs == job) asks = 1 }
  /^    needs: build-(linux-x64|windows)$/ { build = job; on_build = $2 }
  /^    if: / { if (build == job && $0 == "    if: ${{ !cancelled() && needs." on_build ".result != \047skipped\047 }}") asks = 1 }
  /^      - uses:|^      - run:|^      - name:|^      - if:/ { n++ }
  /^      - uses: actions\/checkout/ { out = n }
  /^      - run: bash scripts\/ci-skip.sh hide$/ { hide = n }
  END { done_(); if (jobs < 10) { print "only " jobs " jobs read from ci.yml"; bad = 1 }; exit bad }
' "$wf"
echo "ci-skip.sh: all as it should be"
