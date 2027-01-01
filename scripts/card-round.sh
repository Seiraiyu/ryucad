#!/bin/bash
# A timing round on a real graphics card (#2474, #2537, #2612, #2824).
#   bash scripts/card-round.sh <folder on disk> [<when to stop, default 2027-01-01T12:00Z>]
# It draws offscreen only and builds nothing. It downloads three builds
# from two runs, checks their SHA-256s, and keeps everything in that
# folder; what to send back is in <folder>/results.
set -u
run() { case $1 in c) echo 53124559666;; *) echo 53122017537;; esac; }
SUMS='f74c970c71ed774d090074275efbbd36c821ef7e6cb6df278b630b1947deaa2f  side-a/target/release/deps/zz_card
ceea93ec7bde3d9df7fb6eaad680a6872b356f60fefdd7ee9ab3c95ea25d2010  side-a/target/release/deps/zz_pick
80c68b919e9c61f4a535add03fa5cbdf3bf082957957fb6982e70f04090e7a0c  side-a/target/release/ryucad
818a73046a192178156a5141397d15aca92d51e7fec6231bf7837622da10b222  side-b/target/release/deps/zz_card
07bac5e3ce7acda07097f8954de39ff919912ba134d5dac37c2040df68ef536e  side-b/target/release/deps/zz_pick
0bf03cc6962ec406e194f36887fbdc57da42603df43c5830f21e20c714cc00d4  side-b/target/release/ryucad
a97f93cd2ebec826a0de3f69655a1ac381e8f5ff31aaf2a7fa44e76ac7e5d6c1  side-c/target/release/deps/zz_card
1b5a4bb85ddd8a2915046465e1d4336db3f7e1b598c34b93593637a4e9b94486  side-c/target/release/deps/zz_pick
7656f29542341c9772897b457b62c1a94acf5d64d89e0accb121fab90225bfa0  side-c/target/release/ryucad'
mkdir -p "$1" && dir=$(realpath "$1") && cd "$dir" || exit 1
stop_at=$(date -d "${2:-2027-01-01T12:00Z}" +%s) || exit 1
left() { echo $((stop_at - $(date +%s))); }
no() { echo "REFUSED: $*"; exit 1; }
[ "$(stat -f -c %T .)" = tmpfs ] && no "$dir is held in memory; give a folder on disk"
[ "$(df --output=avail -BG . | tail -1 | tr -dc 0-9)" -ge 15 ] || no "under 15 GB free in $dir"
[ "$(left)" -gt 1200 ] || no "under 20 minutes left"
building() { pgrep -x 'cargo|rustc|cc1plus|ld|mold|rust-lld|cargo-nextest' >/dev/null; }
building && no "somebody is building here"
mkdir -p results; exec > >(tee -a results/round.txt) 2>&1
echo "START $(date -u +%FT%TZ) $(uname -n) until $(date -u -d @$stop_at +%TZ)"
for s in a b c; do
  [ -f card-$s.tgz ] || gh run download "$(run $s)" --repo Seiraiyu/ryucad -n card-$s -D . || no "card-$s didn't download"
  rm -rf "./side-$s"; mkdir "side-$s"; tar xzf card-$s.tgz -C "side-$s" --strip-components=1 || no "card-$s doesn't unpack"
done
# What the hosted runner said it built, not what came in the archive.
echo "$SUMS" | sha256sum -c --quiet || no "a file isn't what the run built"
export RYUCAD_TEST_PREBUILT=1 RYUCAD_REQUIRE_GPU=1 ZZ_DIR=$dir/zz ZZ_TMP=$dir/tmp; mkdir -p "$ZZ_DIR" "$ZZ_TMP"
unset DISPLAY WAYLAND_DISPLAY
nvidia-smi --query-gpu=name,driver_version,utilization.gpu,memory.used --format=csv,noheader
bin() { echo "side-$1/target/release"; }
# The programs running from this folder's builds, and nobody else's.
ours() { for p in /proc/[0-9]*; do case "$(readlink "$p/exe" 2>/dev/null)" in "$dir"/side-[abc]/*) echo "${p#/proc/}";; esac; done; }
stop() {
  sleep 2; for p in $(ours); do kill "$p" 2>/dev/null; done
  for _ in $(seq 20); do [ -z "$(ours)" ] && return; sleep 1; done
  for p in $(ours); do kill -9 "$p" 2>/dev/null; done; sleep 1
}
rm -f low
# Too little memory left takes every session on the box down: under 4 GB
# free, this round's own programs end and no other starts.
guard() {
  while sleep 1; do
    [ "$(awk '/MemAvailable/{print int($2/1024)}' /proc/meminfo)" -ge 4096 ] && continue
    touch low; for p in $(ours); do kill -9 "$p" 2>/dev/null; done
  done
}
guard & guard=$!; trap 'kill $guard 2>/dev/null; stop' EXIT
ZZ_ONLY=none ZZ_HITS=/dev/null ZZ_PARTS=${PARTS:-10000} timeout "$(left)" "$(bin c)/deps/zz_pick" --ignored --nocapture 2>&1 | tail -4 | cut -c1-200
stop; n=0
# The first of each isn't counted, so that each finds its own cache warm.
for s in a b c  a b c  c a b  b c a; do
  [ -e low ] && { echo "STOPPED: under 4 GB of memory left"; break; }
  [ "$(left)" -gt 240 ] || { echo "OUT OF TIME after $n"; break; }
  n=$((n + 1)); k=$([ $n -le 3 ] && echo warmup || echo round)
  building && echo "NOTE: somebody is building"
  echo "== $k $n $s from $(date -u +%TZ) load $(cut -d' ' -f1-3 /proc/loadavg) $(free -m | awk '/Mem/{printf "avail %s ", $7} /Swap/{print "swap " $3}')"
  timeout "$(($(left) - 90))" "$(bin $s)/deps/zz_card" --ignored --nocapture > results/$n-$s.txt 2>&1; e=$?
  grep -E '^(ADAPTER|LOAD|LATE|HOVER|AGENT|ERRORS|DONE|thread|assertion)' results/$n-$s.txt | cut -c1-400
  echo "== $k $n $s to $(date -u +%TZ) exit $e"
  stop
done
echo "ROUND ENDED $(date -u +%FT%TZ)"
