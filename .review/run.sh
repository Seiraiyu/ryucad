set -e
export N=${N:-1500}
cargo test --release -p ryukei --test review_2723 --test narrow_cuts --no-run
cargo test --release -p ryukei --test narrow_cuts
cargo test --release -p ryukei --test review_2723 -- --nocapture | grep -o 'CASE .*' | sort > /tmp/head
git fetch -q --depth=1 origin 9fc12dac825434b60e11f9b0081ac6198dca1995
git checkout -q 9fc12dac825434b60e11f9b0081ac6198dca1995 -- crates/ryukei/src
git diff --cached --stat
cargo test --release -p ryukei --test review_2723 -- --nocapture | grep -o 'CASE .*' | sort > /tmp/main
for v in main head; do echo "== $v"; sed 's/.*| \([A-Z]*\).*/\1/' /tmp/$v | sort | uniq -c; done
echo "== main -> head"; diff /tmp/main /tmp/head || true
echo "== still wrong"; grep -E 'WRONG|INVALID' /tmp/head | head -60 || true
