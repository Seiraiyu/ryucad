cd /tmp/s2344; cat Bnw-*.log > win_B.log; cat Lnw-*.log > win_L.log
echo CORNER; python3 cornercmp.py Bcc Lcc | cut -c1-90; echo WIN; python3 wincmp.py win_B.log win_L.log | cut -c1-90
for v in L B; do grep -h "^RND" ${v}nr-*.log | sort > round-$v; done; wc -l < round-L; echo ROUND; diff round-B round-L | grep '^[<>]' | awk '{print $1,$NF}' | sort | uniq -c
python3 - <<'E'
import subprocess,re,collections
c=collections.Counter(); n=0
for k in 'graze touch near steep'.split():
    for l in subprocess.run(['python3','rvcmp.py','B','L',k,'0'],capture_output=True,text=True).stdout.splitlines():
        m=re.match(r"(\d+) \('(\w+)', '(.*?)', '(.*?)'\)",l)
        if m:
            n+=int(m[1])
            if m[3]!=m[4]: c[m[2],m[3],m[4]]+=int(m[1])
            elif 'OK'!=m[3] and 'ERR' not in m[3]: print('same leftover',k,l[:70])
print('GEN',n,dict(c),sum(c.values()))
E
