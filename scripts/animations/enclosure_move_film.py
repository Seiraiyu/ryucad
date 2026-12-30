"""The second enclosure loop: enclosure_move_film.py <ryucad> <project> <moved board>.pcba.json <x,y> <out.gif> [still].
The red LED moves on the board, then the lid's opening and the light pipe go to it.
Both boards are real: the second is ryueda's file for the board with D3 moved and
routed again. Every frame of the opening's slide is a rebuild with d3_x, d3_y set."""
import json, math, os, re, shutil, subprocess, sys, tempfile
from concurrent.futures import ThreadPoolExecutor
import numpy as np
from PIL import Image, ImageDraw, ImageFont
exe, proj, pcba, gif = os.path.abspath(sys.argv[1]), *map(os.path.abspath, sys.argv[2:4]), os.path.abspath(sys.argv[5])
still = sys.argv[6:] == ["still"]; new = tuple(map(float, sys.argv[4].split(",")))
here = os.path.dirname(os.path.abspath(__file__)); film = open(f"{here}/enclosure_film.py").read()
BG, DARK, INK = (245, 246, 248), (30, 32, 36), (214, 218, 224)
ImageFilter = __import__("PIL.ImageFilter").ImageFilter
exec(film[film.index("def dark"):film.index("tmp =")])      # the first loop's dark background
FONT = ImageFont.truetype(os.environ.get("FONT", "/usr/share/fonts/truetype/dejavu/DejaVuSansMono.ttf"), 17)
tmp = tempfile.mkdtemp()
def run(p, *a):
    r = subprocess.run([exe, "-C", p, *a], capture_output=True, text=True)
    if r.returncode: sys.exit(f"{a}: {r.stdout[:800]}")
old = [float(json.load(open(f"{proj}/parameters.json"))["parameters"][k].split()[0]) for k in ("d3_x", "d3_y")]
R, UP, TURN, T = 130, 36, 66, (36, 17, 13)
eye = [T[0] + R * math.cos(math.radians(UP)) * math.cos(math.radians(TURN)), T[1] + R * math.cos(math.radians(UP)) * math.sin(math.radians(TURN)), T[2] + R * math.sin(math.radians(UP))]
def setup(k, moved):
    p = f"{tmp}/p{k}"; shutil.copytree(proj, p)
    S = [f"screw-{i+1}" for i in range(4)]
    run(p, "explode", "save", "product", "beat", "--steps", json.dumps([{"instances": S + ["lid"], "translate": [0, 0, "26 mm"]}, {"instances": S, "translate": [0, 0, "60 mm"]}, {"instances": ["button-sw1", "button-sw2", "pipe-d2", "pipe-d3"], "translate": [0, 0, "2.5 mm"]}]))
    if moved: run(p, "import", pcba, "--update", "imports/pico.pcba.json")
    run(p, "colour", "product/board/d3", "--colour", "#ff4d42"); run(p, "colour", "product/board/d2", "--colour", "#46a6ff")
    return p
def shot(p, f, k):
    x, y = (a + (b - a) * k for a, b in zip(old, new))
    run(p, "param", "set", "--project", f"d3_x={x:.4f} mm", f"d3_y={y:.4f} mm"); run(p, "feature", "edit", "product", "pipe-d3", f"--origin={x:.4f} mm,{y:.4f} mm,0 mm")
    run(p, "render", "product", "--out", f, "--size", "1920x1080", "--fov", "30", "--no-datums", "--up=0,0,1", "--eye=" + ",".join(f"{v:.3f}" for v in eye), "--target=" + ",".join(map(str, T)), "--explode", "beat", "--fraction", "1")
    return dark(Image.open(f)).resize((960, 540), Image.LANCZOS)
ease = lambda t: t * t * (3 - 2 * t)
SLIDE = 1 if still else 28; ks = [ease(i / SLIDE) for i in range(SLIDE + 1)]
def lane(n):                                                # its own copy of the project: one position at a time
    p = setup(n, True); got = [(i, shot(p, f"{tmp}/{n}.png", ks[i])) for i in range(n, len(ks), 4)]
    run(p, "daemon", "stop"); return got
def first():
    p = setup("a", False); im = shot(p, f"{tmp}/a.png", 0); run(p, "daemon", "stop"); return im
with ThreadPoolExecutor(5) as ex:
    a = ex.submit(first); lanes = [ex.submit(lane, n) for n in range(min(4, len(ks)))]
    A = a.result(); L = [im for _, im in sorted((x for l in lanes for x in l.result()), key=lambda x: x[0])]
def say(im, *lines):
    im = im.copy(); d = ImageDraw.Draw(im)
    for i, (s, c) in enumerate(lines): d.text((40, 500 + 24 * i), s, font=FONT, fill=c, anchor="ls")
    return im
DIM = (120, 126, 136); C0 = ("ryueda: D3 unrouted, placed at " + ",".join(f"{v:g}" for v in new) + ", rerouted: 0 DRC errors", INK); C1 = ("a script reads D3's place from the board file: opening and light pipe follow", INK)
mix = lambda p, q, n: [Image.blend(p, q, ease((i + 1) / (n + 1))) for i in range(n)]
a0, b0 = say(A), say(L[0], C0)
frames = [a0] * 16 + [say(A, C0)] * 24 + mix(say(A, C0), b0, 6) + [b0] * 24 + [say(im, (C0[0], DIM), C1) for im in L] + [say(L[-1], (C0[0], DIM), C1)] * 48 + mix(say(L[-1]), a0, 7) + [a0]
if still: [f.save(f"{gif}.{i}.png") for i, f in enumerate((a0, b0, say(L[-1], (C0[0], DIM), C1)))]; shutil.rmtree(tmp); sys.exit()
a = np.concatenate([np.asarray(f).reshape(-1, 3) for f in frames[::9]]); v = a[(a.max(1).astype(int) - a.min(1)) > 110]
v = np.tile(v, (max(1, len(a) // 4 // max(1, len(v))), 1)); a = np.concatenate([a, v]); a = a[: len(a) // 960 * 960].reshape(-1, 960, 3)
pal = Image.fromarray(a).quantize(colors=int(os.environ.get("COLOURS", 128)), method=Image.Quantize.MEDIANCUT)
q = [f.quantize(palette=pal, dither=Image.Dither.NONE) for f in frames]
q[0].save(gif, save_all=True, append_images=q[1:], duration=50, loop=0, optimize=True); shutil.rmtree(tmp)
print(len(frames), "frames", os.path.getsize(gif) / 1e6, "MB")
