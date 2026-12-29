cd $(dirname $0); while kill -0 2753461 2>/dev/null; do sleep 2; done; mkdir -p fy; rm -f fy/*
ls bodies/*.step branch/crates/ryustep/tests/corpus/nist*.stp | xargs -P 4 -I{} sh fixrun.sh one fy 1e-3 {}; echo FIX3_DONE
