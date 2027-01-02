set -euo pipefail
lscpu | grep 'Model name'; nproc; df -h . | tail -1
sudo rm -rf /usr/share/dotnet /usr/local/lib/android /opt/ghc || true
T=a_scale_board_is_checked_and_edited_within_its_bars
i=0
for v in old=925505a8e89c6fae4d3eac19feb8cff9106ad822 new=a358948e90dcd958e2083521e511f00d3ca5ea96; do
  n=${v%%=*}; c=${v#*=}
  git worktree add -q --detach ../w-$n "$c"
  (cd ../w-$n && CARGO_INCREMENTAL=0 CARGO_PROFILE_RELEASE_DEBUG=0 cargo test -q -p ryueda --release --test bar --no-run 2>&1 | tail -3
   ls -t target/release/deps/bar-* | grep -v '\.d$' | head -1 > ../bin-$n
   echo "built $n $(git rev-parse HEAD) $(sha256sum "$(cat ../bin-$n)")")
done
for r in 1 2 3 4 5 6; do
  for n in old new; do
    p=$PWD/../prof-$n-$r; : > "$p"
    (cd ../w-$n/crates/ryueda && CARGO_MANIFEST_DIR=$PWD RYUEDA_PROFILE=$p timeout 600 "../../$(cat ../../../bin-$n)" --exact $T --nocapture --test-threads=1 2>&1 | grep -E 'filled|test result|panicked' | sed "s/^/R $n $r /") || echo "R $n $r FAILED"
    sed "s/^ryueda profile/P $n $r/" "$p"
  done
done
export RYUEDA_NO_DAEMON=1
same=0; diff=0
while read -r f; do
  d=$(dirname "$(dirname "$(dirname "$f")")"); b=$(basename "$(dirname "$f")")
  [ -f "$d/ryueda.json" ] || continue
  for n in old new; do ../w-$n/target/release/ryueda -C "$d" board drc "$b" > ../drc-$n.json 2>/dev/null || true; done
  if cmp -s ../drc-old.json ../drc-new.json; then same=$((same+1)); else diff=$((diff+1)); echo "DRC DIFFERS $f"; fi
  echo "DRC $b $(wc -c < ../drc-new.json) bytes, $(grep -o 'drc_hole_clearance' ../drc-new.json | wc -l) drc_hole_clearance"
done < <(find ../w-new/crates/ryueda/tests -name board.json -path '*/boards/*')
echo "DRC same $same differ $diff"
echo "DONE"
