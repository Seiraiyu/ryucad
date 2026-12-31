C="nice -n 5 $HOME/.cargo/bin/cargo"; O=/tmp/rv2504/tl; mkdir -p $O
(cd /tmp/rv-merge; CARGO_BUILD_JOBS=4 CARGO_TARGET_DIR=/tmp/rv-2267p-target $C test --release -p ryukei --test tolerant_booleans --test lost_cuts --test determinism --test rvtolp -- --nocapture > $O/new.log 2>&1; echo "new $?" >> $O/done) &
(cd /tmp/rv-heal13; CARGO_BUILD_JOBS=3 CARGO_TARGET_DIR=/tmp/rv2344-target $C test --release -p ryukei --test rvtolp a_shallow -- --nocapture > $O/main.log 2>&1; echo "main $?" >> $O/done) &
wait; echo "TL ENDED $(paste -sd' ' $O/done)"
