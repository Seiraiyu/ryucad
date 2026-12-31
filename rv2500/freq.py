# how many poses of the sphere family have the plane's circle's lowest point within 10 nm of the box's edge
exec(open('/tmp/rv2500/s1009.py').read().split('r,e,tn')[0])
c=0; near=[]
for sh in range(2,6):
    for s in range(sh*1000,sh*1000+400):
        p=pose(s)
        if abs(p[1])<=5e-8: near.append(s)
print(len(near),near[:10])
