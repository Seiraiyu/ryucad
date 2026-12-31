"""The star board: enclosure_board.py <ryueda> <RP2040 project> <KiCad libraries folder>.
Attaches KiCad 9.0.9's 3D models (fetched, never committed; CC-BY-SA 4.0 with
KiCad's library exception) through `ryueda import kicad`, grows the outline
and drills four M2.5 mounting holes."""
import json, os, pathlib, shutil, subprocess, sys, tempfile
exe, p, k = os.path.abspath(sys.argv[1]), pathlib.Path(sys.argv[2]), pathlib.Path(sys.argv[3])
def run(d, *a, ok=True):
    r = subprocess.run([exe, "-C", str(d), *a], capture_output=True, text=True)
    if ok and r.returncode: sys.exit(" ".join(a)[:200] + "\n" + r.stdout[:1500])
    return json.loads(r.stdout)
FP = {"r_0402": "Resistor_SMD:R_0402_1005Metric", "c_0402": "Capacitor_SMD:C_0402_1005Metric",
      "c_0603": "Capacitor_SMD:C_0603_1608Metric", "led_0603": "LED_SMD:LED_0603_1608Metric",
      "sw_tl3342": "Button_Switch_SMD:SW_SPST_TL3342", "sot23_5": "Package_TO_SOT_SMD:SOT-23-5",
      "soic8_5_3": "Package_SO:SOIC-8_5.3x5.3mm_P1.27mm", "xtal_3225": "Crystal:Crystal_SMD_3225-4Pin_3.2x2.5mm",
      "qfn56": "Package_DFN_QFN:QFN-56-1EP_7x7mm_P0.4mm_EP3.2x3.2mm", "d_sod323": "Diode_SMD:D_SOD-323",
      "usb_c_4105": "Connector_USB:USB_C_Receptacle_GCT_USB4105-xx-A_16P_TopMnt_Horizontal"}
t = tempfile.mkdtemp(); run(t, "init"); (p / "library/models").mkdir(exist_ok=True)
for our, name in FP.items():
    lib, fp = name.split(":")
    a = run(t, "import", "kicad", str(k / f"kicad-footprints-9.0.9/{lib}.pretty/{fp}.kicad_mod"),
            str(k / f"kicad-packages3D-9.0.9/{lib}.3dshapes"))["result"]
    fid = (a["footprints"]["added"] or a["footprints"]["updated"])[0].rsplit("/", 1)[1]
    models = json.loads(pathlib.Path(t, f"library/footprints/{fid}.json").read_text()).get("models")
    if not models: sys.exit(f"{name}: no model")
    for m in models: shutil.copy(pathlib.Path(t, m["model"]["step"]["path"]), p / m["model"]["step"]["path"])
    f = p / f"library/footprints/{our}.json"; v = json.loads(f.read_text()); v["models"] = models
    f.write_text(json.dumps(v, indent=2, sort_keys=True, ensure_ascii=False) + "\n")
mm = lambda x: f"{x} mm"
X, Y0, Y1, R = 52, -5.5, 27.5, 2.5; q = R * (1 - 2 ** -.5)
def arc(to, mid): return {"type": "arc", "to": [mm(to[0]), mm(to[1])], "mid": [f"{mid[0]:.6f} mm", f"{mid[1]:.6f} mm"]}
def line(x, y): return {"type": "line", "to": [mm(x), mm(y)]}
o = {"start": [mm(R), mm(Y0)], "edges": [line(X - R, Y0), arc((X, Y0 + R), (X - q, Y0 + q)), line(X, Y1 - R), arc((X - R, Y1), (X - q, Y1 - q)),
     line(R, Y1), arc((0, Y1 - R), (q, Y1 - q)), line(0, Y0 + R), arc((R, Y0), (q, Y0 + q))]}
print(json.dumps(run(p, "board", "edit", "pico", "--outline", json.dumps(o), "--allow-errors", "--brief"))[:700])
for i, (x, y) in enumerate([(4, -2.3), (48, -2.3), (48, 24.3), (4, 24.3)]):
    print(json.dumps(run(p, "board", "hole", "add", "pico", "--at", f"{x},{y}", "--drill", "2.7mm", "--id", f"mh{i+1}", "--allow-errors", "--brief"))[:300])
d = run(p, "board", "drc", "pico", ok=False)
r = d["result"] if d["ok"] else d["error"]["details"]["report"]
print(r["errors"], r["by_code"]); [print(f["message"]) for f in r["findings"] if f["severity"] == "error"][:8]
