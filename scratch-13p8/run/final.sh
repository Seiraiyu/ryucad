#!/bin/bash
# final.sh: v0.13.7's assets from the public URLs, checksums, version, and check.sh on its Linux x64 archive
set -e; cd ~/rel13p7; T=v0.13.7; rm -rf $T x-$T; mkdir $T x-$T; cd $T; U=https://github.com/Seiraiyu/ryucad/releases/download/$T
curl -fsSLO $U/SHA256SUMS; for f in $(awk '{print $2}' SHA256SUMS | tr -d '*') install.sh install.ps1; do curl -fsSLO $U/$f & done; wait
ls | wc -l; sha256sum -c SHA256SUMS; tar -xzf *x86_64-unknown-linux-musl.tar.gz -C ../x-$T; ../x-$T/*/ryucad --version | cut -c1-300
curl -fsSL https://github.com/Seiraiyu/ryucad/releases/latest -o /dev/null -w 'latest -> %{url_effective}\n'
RYUCAD_CACHE_DIR=$(mktemp -d -p ../tmp) sh ../scratch-13p7/last-release/check.sh ../x-$T/*/ryucad
