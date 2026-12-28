#!/bin/sh
# scripts/apt-install.sh against a stand-in apt-get, sudo and /etc/apt:
# sh scripts/test-apt-install.sh. Nothing is installed.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
t=$(mktemp -d)
trap 'rm -rf "$t"' EXIT
mkdir "$t/bin"

cat > "$t/bin/sudo" <<'S'
#!/bin/sh
exec "$@"
S
# A download from the runner's own mirror, a regional one, takes $NEAR
# seconds, from any other $OTHER.
cat > "$t/bin/apt-get" <<'S'
#!/bin/sh
echo "$*" >> "$T/calls"
case " $* " in
  *" --download-only "*)
    if grep -qE "$REGIONAL" "$T"/etc/apt-mirrors.txt; then sleep "$NEAR"; else sleep "$OTHER"; fi
    echo "$*" >> "$T/downloaded" ;;
  *" --no-download "*) echo "$*" >> "$T/installed" ;;
esac
S
chmod +x "$t/bin/sudo" "$t/bin/apt-get"

fail() { echo "FAIL: $1"; cat "$t/out"; exit 1; }
# A regional mirror's address: something before archive or ports.
export REGIONAL='//[^/]+\.(archive|ports)\.ubuntu\.com'
mirror=azure
# run NEAR OTHER: the script's exit status in $status, its output in out.
run() {
  rm -rf "${t:?}/etc" "$t/calls" "$t/downloaded" "$t/installed"
  mkdir -p "$t/etc/sources.list.d"
  printf 'http://%s.archive.ubuntu.com/ubuntu/\tpriority:1\nhttps://archive.ubuntu.com/ubuntu/\tpriority:2\nhttps://security.ubuntu.com/ubuntu/\tpriority:3\n' "$mirror" > "$t/etc/apt-mirrors.txt"
  echo "URIs: http://$mirror.ports.ubuntu.com/ubuntu-ports/" > "$t/etc/sources.list.d/ubuntu.sources"
  status=0
  T=$t NEAR=$1 OTHER=$2 PATH="$t/bin:$PATH" APT_INSTALL_ETC="$t/etc" APT_INSTALL_LIMITS="1 2 2" \
    sh "$here/apt-install.sh" one two > "$t/out" 2>&1 || status=$?
}

run 0 0
[ "$status" -eq 0 ] || fail "a fast mirror's install failed"
grep -q -- '--no-download one two$' "$t/installed" || fail "the packages were not installed"
grep -q "//$mirror.archive" "$t/etc/apt-mirrors.txt" || fail "a fast mirror was replaced"
[ "$(wc -l < "$t/downloaded")" -eq 1 ] || fail "a fast mirror was asked twice"

# GitHub's runners are given azure's mirror or one of EC2's.
for mirror in azure us-west-2.ec2; do
  run 30 0
  [ "$status" -eq 0 ] || fail "the other mirror's install failed"
  grep -q 'try 1 ' "$t/out" || fail "the slow try was not named"
  grep -rqE "$REGIONAL" "$t/etc" && fail "the slow mirror was kept"
  grep -q '//archive.ubuntu.com' "$t/etc/apt-mirrors.txt" || fail "no mirror was left"
  grep -q '//security.ubuntu.com' "$t/etc/apt-mirrors.txt" || fail "the security mirror was changed"
  grep -q '//ports.ubuntu.com' "$t/etc/sources.list.d/ubuntu.sources" || fail "ARM's mirror was not replaced"
  [ -f "$t/installed" ] || fail "nothing was installed from the other mirror"
done

run 30 30
[ "$status" -ne 0 ] || fail "it passed with nothing downloaded"
[ ! -f "$t/installed" ] || fail "it installed what was not downloaded"
grep -q '::error::apt-install' "$t/out" || fail "the failure was not named"

echo "apt-install: ok"
