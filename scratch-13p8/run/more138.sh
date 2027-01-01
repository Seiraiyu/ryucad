#!/bin/bash
# more138.sh: v0.13.8's own fixes on pre.1's archive. Untimed parts side by side, then the two timed ones alone, v0.13.7 beside each
cd /home/stonelyd/rel13p7; N=${NEW:-$(echo x-v0.13.8-pre.1/*/)}; L=$(echo x-v0.13.7/*/); O=${OUT:-out138}; G=scratch-13p7/projects/grid-case; mkdir -p $O
p() { local n=$1; shift; "$@" >$O/$n.txt 2>&1; echo "$n exit $?"; }
if [ "$1" != timed ]; then
 p cli138 python3 -I run/cli138.py $N/ryucad $G &
 p k2355-user python3 -I run/k2355-user.py $N/ryucad $L/ryucad &
 p k2567 python3 -I run/k2567.py $N/ryucad &
 (p wait bash run/wclose.sh $N $O/w-wait 151 wait; p stay bash run/wclose.sh $N $O/w-stay 152 stay; p leave bash run/wclose.sh $N $O/w-leave 153 leave) &
 wait; echo "MORE-DONE"; exit; fi
uptime
p branches-old bash run/wbranches.sh $L $O/wb-old 154; p branches-new bash run/wbranches.sh $N $O/wb-new 155
d=160
for v in old new; do [ $v = old ] && B=$L || B=$N; for c in none cancel; do p cancel-$v-$c bash run/wcancel.sh $B v0.13.8/slow64 $O/wc-$v-$c $((d+=1)) $c 90; done; done
uptime; echo "TIMED-DONE"
