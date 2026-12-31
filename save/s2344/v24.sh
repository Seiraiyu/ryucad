cd /tmp/scr-2353; while :; do sleep 900
 s=$(gh api repos/Seiraiyu/ryucad/actions/jobs/163193802028 -q '.status+"/"+(.conclusion//"")'); date -u +"%H:%M $s"
 case "$s" in completed*) gh api --allow-escape-sequences repos/Seiraiyu/ryucad/actions/jobs/163193802028/logs > /tmp/s2344/job-v24.log; grep -aE "parts and assemblies|imported again|test result: |FAILED|panicked" /tmp/s2344/job-v24.log | cut -c1-220; echo "V24-ENDED $s"; break;; esac
done
