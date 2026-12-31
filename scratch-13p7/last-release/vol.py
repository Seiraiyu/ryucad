import json,sys
# the first "volume" in ryucad mass's answer, as a number of mm3
def find(o):
    if isinstance(o,dict):
        for k,v in o.items():
            if k.startswith("volume"):
                if isinstance(v,dict): v=v.get("value")
                if isinstance(v,str): v=v.split()[0]
                try: return float(v)
                except (TypeError,ValueError): pass
        o=list(o.values())
    if isinstance(o,list):
        for v in o:
            r=find(v)
            if r is not None: return r
t=sys.stdin.read()
try: r=json.loads(t)
except ValueError: r=None
v=find(r); print("none" if v is None else v)
