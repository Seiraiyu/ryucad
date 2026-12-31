until grep -q x /tmp/s2344/bset.done 2>/dev/null; do sleep 5; done
bash /tmp/s2344/build.sh /tmp/base-2344 B_i11 zz_i11; /tmp/s2344/B_i11 --nocapture > /tmp/s2344/i11.txt 2>&1; bash /tmp/s2344/rowrun.sh
