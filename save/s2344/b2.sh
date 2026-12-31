. ~/.cargo/env
cd /home/stonelyd/.coxswain/worktrees/01MB1DMXRHSB59HYRPHB7DEKNP
export CARGO_BUILD_JOBS=4
cargo clippy -p ryukei --all-targets -- -D warnings > /tmp/s2344/clippy.log 2>&1; echo "clippy $?"
cargo test -p ryukei -p ryustep -p ryuformats --release --no-run > /tmp/s2344/build.log 2>&1; echo "build kernel $?"
cargo test -p ryucad --release --no-run --lib --test determinism --test corpus > /tmp/s2344/build2.log 2>&1; echo "build ryucad $?"
echo DONE-B2
