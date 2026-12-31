#!/bin/sh
# fetch.sh <tag>: every asset of a release into ./<tag>, checked against SHA256SUMS; Linux x64 unpacked into ./x-<tag>
set -e; cd "$(dirname "$0")/.."; T=$1; mkdir "$T" "x-$T"
gh release view "$T" -R Seiraiyu/ryucad --json tagName,isPrerelease,targetCommitish,publishedAt,assets --jq '.tagName,.isPrerelease,.targetCommitish,.publishedAt,(.assets|length)'
gh release download "$T" -R Seiraiyu/ryucad -D "$T"; (cd "$T"; ls; sha256sum -c SHA256SUMS)
tar -xzf "$T"/*x86_64-unknown-linux-musl.tar.gz -C "x-$T"; "x-$T"/*/ryucad --version | cut -c1-200
