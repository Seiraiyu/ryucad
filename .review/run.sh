set -e
N=45 LIMIT=20 cargo test --release -p ryukei --test review_2720 -- --nocapture
