#!/bin/bash
# Scratch (#2507): small mesh requests on the 10,000-part benchmark.
set -eo pipefail
top=$PWD
t() { # build mode
  local d=$top; [ "$1" = new ] || d=$top/target/main
  local exe; exe=$(find "$d/target/release/deps" -name 'zz_mesh-*' -type f -perm -u+x ! -name '*.*' | head -1)
  (cd "$d/crates/ryucad-app" && ZZ_MODE=$2 "$exe" --ignored --nocapture --exact zz_mesh) > "$top/target/zz-out.txt" 2>&1 || { tail -c 4000 "$top/target/zz-out.txt"; exit 1; }
  grep '^RESULT' "$top/target/zz-out.txt" | sed "s/^RESULT/$1/"
}
if [ "${1-}" = profile ]; then
  sudo apt-get update -q | tail -1; sudo apt-get install -y -q linux-tools-azure linux-tools-generic 2>&1 | tail -1
  p=$(find /usr/lib -name perf -type f -perm -u+x | sort | tail -1); echo "perf: $p"
  for b in main new; do
    sudo "$p" record -q -a -e cpu-clock -F 499 -o "/tmp/$b.data" sleep 600 & sleep 1
    t $b 1:16
    sudo pkill -INT -x sleep; wait || true
    echo "== $b"
    sudo "$p" report -i "/tmp/$b.data" --comm ryucad --sort symbol --stdio --percent-limit 1 2>/dev/null > /tmp/r.txt || true
    awk '!/^#/ && NF && n++ < 40' /tmp/r.txt | cut -c1-200
  done
  exit
fi
rm -rf "$ZZ_DIR"
for n in 100 10000; do
  echo "== $n parts $(uptime)"
  rm -rf "$ZZ_DIR/p"; t main setup:$n; t new 1:256
  for r in 1 2 3; do
    for m in 1:256 1:16 8:16; do
      order="main new"; [ $((r % 2)) = 1 ] || order="new main"
      for b in $order; do t $b $m; done
    done
  done
done
