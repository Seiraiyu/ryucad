:
cd /tmp/rv-2558; [ -z "$(git status --porcelain -uno)" ] || { echo "Q76 ENDED dirty"; exit; }
export CARGO_TARGET_DIR=/tmp/rv-2267-target CARGO_BUILD_JOBS=6; C="nice -n 5 $HOME/.cargo/bin/cargo"; T=/tmp/rv-2267-target/release; L=/tmp/rv2576/heads; mkdir -p $L; : > $L/done
co(){ O=$(git rev-parse HEAD); git checkout -q --detach $1 || exit; git diff --name-only $O HEAD | while read f; do [ -f "$f" ] && touch "$f"; done; }
D(){ docker run --rm --network none -u 1000:1000 -e HOME=/tmp/rv2545/home -e RYUCAD_REQUIRE_GPU=1 -e RYUCAD_TEST_PREBUILT=1 -e CARGO_MANIFEST_DIR=/tmp/rv-2558/crates/ryucad-app -v /tmp/rv-2558:/tmp/rv-2558 -v /tmp/rv-2267-target:/tmp/rv-2267-target -v /tmp/rv2545:/tmp/rv2545 -w /tmp/rv-2558/crates/ryucad-app ryucad-dev:local "$@" </dev/null; }
for h in 2576n 2600 2599; do co refs/rv/$h
 $C build --release -p ryucad > $L/$h-b.log 2>&1 && $C test --release -p ryucad-app --no-run --lib --test window --test snapshot --test looks --test workspace --test reconnect $( [ -f crates/ryucad-app/tests/typed.rs ] && echo --test typed ) >> $L/$h-b.log 2>&1 || { echo "$h build 1" >> $L/done; echo "Q76 $h BUILD FAILED"; continue; }
 for b in $(grep -oE 'deps/(window|snapshot|looks|workspace|reconnect|typed|ryucad_app)-[0-9a-f]+' $L/$h-b.log | sort -u); do n=$(basename $b); D $T/$b --test-threads=4 > $L/$h-${n%-*}.log 2>&1; echo "$h ${n%-*} $?" >> $L/done; done
 if [ $h = 2599 ]; then $C test --release -p ryucad --lib -- branch worktree server > $L/2599-cad.log 2>&1; echo "2599 cad $?" >> $L/done; $C test --release -p ryucad --test daemon > $L/2599-daemon.log 2>&1; echo "2599 daemon $?" >> $L/done; fi
 echo "Q76 $h SUITES $(grep "^$h" $L/done | cut -d' ' -f2- | paste -sd' ')"
done; echo "Q76 ENDED"
