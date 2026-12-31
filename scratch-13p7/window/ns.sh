#!/bin/sh
# ns.sh <command...>: runs it with the unpacked X programs laid over /usr, in a namespace of its own
R=/home/stonelyd/rel13p7/tmp/x/root/usr
exec unshare -rm sh -c 'for d in bin share lib; do mount -t overlay overlay -o ro,lowerdir='$R'/$d:/usr/$d /usr/$d || exit 9; done; exec "$@"' sh "$@"
