set -e; cargo build -q -p ryucad -p ryueda; python3 .review/probe2717.py target/debug/ryucad target/debug/ryueda
