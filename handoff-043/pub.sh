#!/bin/bash
# pub.sh TAG RUN: every 15 minutes until TAG's release is published, or RUN fails
R=repos/Seiraiyu/ryucad
while :; do
  p=$(gh api $R/releases/tags/$1 --jq '[.published_at,(.assets|length)]|@tsv' 2>/dev/null) && [ -n "$p" ] && case $p in *'"message"'*) ;; *) echo "PUB-WAKE published $p"; exit;; esac
  s=$(gh api $R/actions/runs/$2 --jq '.status+"/"+(.conclusion//"-")'); f=$(gh api "$R/actions/runs/$2/jobs?per_page=100" --jq '[.jobs[]|select(.conclusion=="failure" or .conclusion=="cancelled")|.name]|join("; ")')
  echo "$(date -u +%H:%MZ) $s $f"; [ -n "$f" ] && { echo "PUB-WAKE failed $f"; exit; }
  case $s in completed*) echo "PUB-WAKE ended unpublished $s"; exit;; esac
  sleep 900
done
