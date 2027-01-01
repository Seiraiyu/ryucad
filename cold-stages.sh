set -euo pipefail
lscpu | grep 'Model name'; nproc; df -h . | tail -1
sudo rm -rf /usr/share/dotnet /usr/local/lib/android /opt/ghc || true
T=a_scale_board_is_checked_and_edited_within_its_bars
i=0
for v in before=e4ca94c4935^ after=e4ca94c4935 main=c71fe93dc4df58fe897ce1df4f9783738f269d40; do
  n=${v%%=*}; c=${v#*=}
  git worktree add -q --detach ../w-$n "$c"
  (cd ../w-$n && CARGO_INCREMENTAL=0 CARGO_PROFILE_RELEASE_DEBUG=0 cargo test -q -p ryueda --release --test bar --no-run 2>&1 | tail -3
   ls -t target/release/deps/bar-* | grep -v '\.d$' | head -1 > ../bin-$n
   echo "built $n $(git rev-parse HEAD) $(sha256sum "$(cat ../bin-$n)")")
done
for r in 1 2 3 4 5; do
  for n in before after main; do
    p=$PWD/../prof-$n-$r; : > "$p"
    (cd ../w-$n/crates/ryueda && CARGO_MANIFEST_DIR=$PWD RYUEDA_PROFILE=$p timeout 600 "../../$(cat ../../../bin-$n)" --exact $T --nocapture --test-threads=1 2>&1 | grep -E 'filled|test result|panicked' | sed "s/^/R $n $r /") || echo "R $n $r FAILED"
    sed "s/^ryueda profile/P $n $r/" "$p"
  done
done
echo "DONE"
