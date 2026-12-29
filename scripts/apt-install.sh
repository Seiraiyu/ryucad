#!/bin/sh
# Installs Ubuntu packages on a GitHub runner without waiting for a slow
# mirror: sh scripts/apt-install.sh <package>...
#
# A runner is given a regional mirror (azure.archive.ubuntu.com, or one of
# EC2's), and azure's now and then sends a package at tens of kB/s: the 23 MB
# of lavapipe took from 3 to 15 minutes, once most of a job's 25. apt's
# timeouts don't see that, since data keeps coming, so each try has a
# wall-clock limit. The tries after the first go to Ubuntu's own mirror and
# go on from what is already downloaded. Only downloading is ever cut short,
# never dpkg. If every try runs out, this fails, and so does the job: its
# tests must not run without the package.
set -eu

[ $# -gt 0 ] || { echo "usage: apt-install.sh <package>..." >&2; exit 2; }

# Seconds for each try; most installs take 10 in all, nine in ten under 25.
limits=${APT_INSTALL_LIMITS:-"45 60 180"}
apt=${APT_INSTALL_ETC:-/etc/apt}

got=
try=0
for limit in $limits; do
  try=$((try + 1))
  if [ "$try" -eq 2 ]; then
    # <region>.archive.ubuntu.com -> archive.ubuntu.com, and on ARM
    # <region>.ports.ubuntu.com -> ports.ubuntu.com, in the sources and in
    # the runner's list of mirrors.
    sudo find "$apt" -type f \( -name '*.list' -o -name '*.sources' -o -name '*mirrors*.txt' \) \
      -exec sed -i -E 's#//[^/ ]+\.(archive|ports)\.ubuntu\.com#//\1.ubuntu.com#g' {} +
  fi
  # shellcheck disable=SC2016 # "$@" is the inner shell's.
  if sudo timeout -k 5 "$limit" sh -c '
    set -e
    set -- -o Acquire::Retries=3 -o Acquire::http::Timeout=15 -o Acquire::https::Timeout=15 \
      install -y --download-only "$@"
    apt-get update
    apt-get "$@"
  ' sh "$@"; then
    got=1
    break
  fi
  echo "::warning::apt-install: try $try for $* failed, or ran past its $limit s"
done
[ -n "$got" ] || { echo "::error::apt-install: could not download $*" >&2; exit 1; }

sudo apt-get install -y --no-download "$@"
