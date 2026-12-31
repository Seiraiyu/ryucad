import re,sys
t=open(sys.argv[1]).read(); body=sys.argv[2]
m=re.search(r'r(\S+) s\[(.*?)\]',t); s=m[2].split(', '); c=re.search(r'c Point3 \{ x: (\S+), y: (\S+), z: (\S+) \} x Vector3 \{ x: (\S+), y: (\S+), z: (\S+) \} z Vector3 \{ x: (\S+), y: (\S+), z: (\S+) \}',t)
g=c.groups(); r=float(m[1]); R=m[1]
B={'sphere':f'sphere --param radius={R}m','cylinder':f'cylinder --param radius={R}m --param height={4*r!r}m','torus':f'torus --param major_radius={R}m --param minor_radius={0.3*r!r}m'}[body]
print('X=${X:-ryucad}; export RYUCAD_NO_DAEMON=1; $X init --no-agents-md; for op in cut join intersect; do $X part create $op; $X feature add $op '+B+f' --id ball; $X feature add $op box --id box --param x={s[0]}m --param y={s[1]}m --param z={s[2]}m --origin={g[0]}m,{g[1]}m,{g[2]}m --x={",".join(g[3:6])} --z={",".join(g[6:9])} --operation $op --target ball; $X measure $op/ball; done; $X check')
