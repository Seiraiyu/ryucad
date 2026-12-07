#!/bin/sh
# Prints the tag a release's generated notes start at: of the tags on stdin
# (one a line, as `git tag --list` prints them), the highest PREFIX tag
# below TAG, or nothing when there is none. A final TAG (no - in its
# version) starts at the final release before it, never at its own
# pre-releases (#1302); a pre-release starts at the tag just before it,
# pre-releases included. Other lines' tags are ignored.
# Used by ryueda-release.yml (ryudfm's and ryuplm's lines can call it the same way):
#
#   git tag --list 'ryueda-v*' | sh scripts/notes-start-tag.sh ryueda-v ryueda-v0.2.0
set -eu
[ $# -eq 2 ] || { echo "usage: notes-start-tag.sh PREFIX TAG" >&2; exit 2; }
LC_ALL=C awk -v prefix="$1" -v tag="$2" '
# A version as a string that sorts as versions do: X, Y and Z padded, then
# 1 for a final version, or 0 and the suffix, its numbers padded too.
function key(v,    i, n, p, core, suf, k) {
    core = v
    suf = ""
    i = index(v, "-")
    if (i) {
        core = substr(v, 1, i - 1)
        suf = substr(v, i + 1)
    }
    split(core, p, ".")
    k = sprintf("%010d.%010d.%010d.", p[1], p[2], p[3])
    if (suf == "") return k "1"
    k = k "0"
    n = split(suf, p, ".")
    for (i = 1; i <= n; i++) k = k "." (p[i] ~ /^[0-9]+$/ ? sprintf("%010d", p[i]) : p[i])
    return k
}
function version(t,    v) {
    if (index(t, prefix) != 1) return ""
    v = substr(t, length(prefix) + 1)
    return v ~ /^[0-9]+\.[0-9]+\.[0-9]+(-[0-9A-Za-z.-]+)?$/ ? v : ""
}
BEGIN {
    v = version(tag)
    if (v == "") {
        print "notes-start-tag.sh: " tag " is not " prefix "X.Y.Z or " prefix "X.Y.Z-..." > "/dev/stderr"
        exit 2
    }
    final = index(v, "-") == 0
    below = key(v)
    best = ""
}
{
    v = version($0)
    if (v == "" || (final && index(v, "-"))) next
    k = key(v)
    if (k < below && (best == "" || k > bestkey)) {
        best = $0
        bestkey = k
    }
}
END { if (best != "") print best }
'
