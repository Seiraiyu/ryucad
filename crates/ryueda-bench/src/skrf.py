"""ryu-si against scikit-rf (ryueda 12.D, design 1144's question 1570).

Reads cases.json in the folder given, does each case's operation with
scikit-rf on the Touchstone files there, and writes one JSON document to
out.json beside it (scikit-rf prints notices on stdout as it imports):
{"version": skrf's, "cases": [{"name", "freqs", "s": [[[re, im], ...]
row by row per frequency], "z0"?, "t"?, "z"?}]}. Every S matrix is
answered as scikit-rf holds it, its ports in scikit-rf's order.
"""
import json
import os
import sys

import numpy as np
import skrf as rf


def net(d, f):
    return rf.Network(os.path.join(d, f))


def s_out(n):
    return [[[float(x.real), float(x.imag)] for x in m.flatten()] for m in n.s]


def main(d):
    cases = json.load(open(os.path.join(d, "cases.json")))
    out = []
    for c in cases:
        op = c["op"]
        r = {"name": c["name"]}
        if op == "read":
            n = net(d, c["file"])
        elif op == "cascade":
            nets = [net(d, f) for f in c["files"]]
            n = nets[0]
            for x in nets[1:]:
                n = n ** x
        elif op == "connect":
            n = rf.connect(net(d, c["a"]), c["k"], net(d, c["b"]), c["l"])
        elif op == "renormalize":
            n = net(d, c["file"])
            n.renormalize(np.array(c["z0"], dtype=float))
        elif op == "se2gmm":
            n = net(d, c["file"])
            n.se2gmm(p=c["p"])
        elif op == "svd":
            n = net(d, c["file"])
            r["max_sv"] = [float(np.linalg.svd(m, compute_uv=False)[0]) for m in n.s]
        elif op == "tdr":
            # A one-port's step response under a Hann window, from DC
            # (the file's grid starts there), as impedance.
            n = net(d, c["file"])
            one = n.s11 if n.nports > 1 else n
            t, step = one.step_response(window="hann", pad=c.get("pad", 0))
            z0 = float(np.real(n.z0[0, 0]))
            r["t"] = [float(x) for x in t]
            r["z"] = [float(z0 * (1 + s) / (1 - s)) if s < 1 else 1e9 for s in step]
        else:
            raise SystemExit("unknown op " + op)
        r["freqs"] = [float(f) for f in n.f]
        r["z0"] = [[float(np.real(z)) for z in row] for row in n.z0]
        r["s"] = s_out(n)
        out.append(r)
    with open(os.path.join(d, "out.json"), "w") as f:
        json.dump({"version": rf.__version__, "cases": out}, f)


if __name__ == "__main__":
    main(sys.argv[1])
