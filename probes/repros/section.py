import sys, os, json
sys.dont_write_bytecode = True
sys.path.insert(0, os.environ["CORPUS"])
from model import main, mm
from mfg_parts import hole
def build(p):
    p.run("init", "--unit", "mm", "--no-agents-md")
    b = p.part("b"); p.add(b, "box", "body", {"x": 40, "y": 20, "z": 20})
    hole(p, b, "h", (20, 10, 20), 4, "10 mm", bottom="118 deg")
    p.run("drawing", "create", b, "d", "--views", "standard", "--size", "iso_a3")
    for what, v in (("offset through the axis", {"cut": {"plane": "zx", "offset": "10 mm"}, "offset": "100 mm"}),
                    ("offset 0.1 off the axis", {"cut": {"plane": "zx", "offset": "9.9 mm"}, "offset": "100 mm"}),
                    ("placed by at", {"cut": {"plane": "zx", "offset": "9.9 mm"}, "at": ["300 mm", "100 mm"]})):
        ops = [{"op": "add", "kind": "view", "id": "v9", "value": {"type": "section", "sheet": "s1", "from": "v2", "label": "A", **v}}]
        try:
            p.run("drawing", "edit", b, "d", "--ops", json.dumps(ops)); print(what, "ok")
            r = p.run("drawing", "layout", b, "d") if 0 else None
            p.run("drawing", "edit", b, "d", "--ops", json.dumps([{"op": "remove", "id": "v9"}]))
        except Exception as e: print(what, "=>", str(e)[-500:])
if __name__ == "__main__": main(build)
