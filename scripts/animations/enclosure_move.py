"""Moves the red LED for the second loop: enclosure_move.py <ryueda> <project>.
D3's tracks are removed, it is placed by the board's top edge and routed again.
No step passes --allow-errors, and the board must end with no error and nothing open."""
import json, subprocess, sys
def run(*a):
    r = json.loads(subprocess.run([sys.argv[1], "-C", sys.argv[2], "board", *a], capture_output=True, text=True).stdout)
    if not r["ok"]: sys.exit(f"{a}: {json.dumps(r['error'])[:1500]}")
    return r["result"]
run("unroute", "D3")
run("place", "D3", "--at", "40,23.1")
run("route", "--from", "D3/1", "--to", "R8/2")
run("route", "--from", "D3/2", "--to", "39,23.4", "--via", "39,23.4", "--to-layer", "in2")
run("via", "delete", "v3led")                               # its old supply via, now a stub
drc, left = run("drc"), run("ratsnest")["connections"]
if drc["errors"] or left: sys.exit(f"{drc['errors']} errors, {len(left)} connections open")
print("D3 moved:", drc["errors"], "errors,", drc["by_code"])
