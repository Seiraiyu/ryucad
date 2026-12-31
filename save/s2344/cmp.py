import re,collections
def rd(p):
    return {int(m[1]):(m[2],m[3].split()) for m in re.finditer(r"CASE (\d+) (k\d)((?: \S+){3})",open(p).read())}
a=rd('/tmp/s2344/count-base-2344.log'); b=rd('/tmp/s2344/count-01MB1DMXRHSB59HYRPHB7DEKNP.log')
print(len(a),len(b)); c=collections.Counter(); k=['cone','frustum','cylinder','sphere','torus']
for i in b:
    for j,op in enumerate(("int","sub","uni")):
        x,y=a[i][1][j],b[i][1][j]; c[(k[i%5],x,y)]+=1
        if y!="right" and (x=="right" or y=="WRONG"): print("BAD",i,op,a[i],b[i])
for q,v in sorted(c.items()): print(q,v)
