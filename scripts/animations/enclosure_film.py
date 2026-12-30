"""The enclosure loop: enclosure_film.py <ryucad> <project> <out.gif> [still].
After ryucad, the frames get what film.py says: a dark background and the caption."""
import os, subprocess, sys, tempfile, json
from concurrent.futures import ProcessPoolExecutor
import numpy as np
from PIL import Image, ImageDraw, ImageFilter, ImageFont
exe, proj, gif = map(os.path.abspath, sys.argv[1:4]); which = (sys.argv[4:] or ["all"])[0]
BG, DARK, INK = (245, 246, 248), (30, 32, 36), (214, 218, 224)
FONT = ImageFont.truetype(os.environ.get("FONT", "/usr/share/fonts/truetype/dejavu/DejaVuSansMono.ttf"), 16)
import math
ease = lambda t: t * t * (3 - 2 * t)
UP, HOLD, DOWN, REST, LEAD = 62, 28, 36, 14, 12         # frames
NEAR, FAR = (138, 34, 26, 11, 0), (236, 27, 26, 11, 29) # mm away, degrees up, target
def cam(k, turn):
    r, p, *t = (x + (y - x) * k for x, y in zip(NEAR, FAR)); a, p = math.radians(turn), math.radians(p)
    return [t[0] + r * math.cos(p) * math.cos(a), t[1] + r * math.cos(p) * math.sin(a), t[2] + r * math.sin(p), *t]
N = LEAD + UP + HOLD + DOWN + REST
def at(i):
    j = i - LEAD
    boom = 0 if j < 0 else min(1, j / UP) if j < UP + HOLD else max(0, 1 - (j - UP - HOLD) / DOWN)
    zoom = ease(min(1, boom * 3)) if j < UP else ease(min(1, boom * 1.6))
    s = ease(min(1, max(0, j / UP))) if j < UP + HOLD else ease(boom)   # turns only while something moves: still frames cost nothing
    return dict(boom=boom, cam=cam(zoom, -136 + 74 * s))
story = [at(i) for i in range(N)]
if which == "still": story = [at(0), at(LEAD + UP // 5), at(LEAD + UP // 2), at(LEAD + UP + 10)]
def flags(f): return ["--explode", "open", "--fraction", f"{f['boom']:.3f}"]

def dark(im):
    a = np.asarray(im.convert("RGB")).astype(np.float32); bg = (a == BG).all(-1)
    m = Image.fromarray((~bg).astype(np.uint8) * 255)
    solid = np.asarray(m.filter(ImageFilter.MinFilter(7)).filter(ImageFilter.MaxFilter(11))) > 0
    rim = (np.asarray(m.filter(ImageFilter.MinFilter(5))) == 0) & ~bg   # within 2 px of the background
    grey = a.max(-1) - a.min(-1) < 14
    k = np.clip((a.mean(-1) - 20) / (246.3 - 20), 0, 1)[..., None]      # the share of background in it
    out = np.where((rim & grey & solid)[..., None], a * 0 + 20 * (1 - k) + np.array(DARK) * k, a)
    out = np.where((grey & ~solid)[..., None], np.array(INK) * .75 * (1 - k) + np.array(DARK) * k, out)
    out[bg] = DARK
    return Image.fromarray(out.clip(0, 255).astype(np.uint8))

tmp = tempfile.mkdtemp()
def shoot(i_f):
    i, f = i_f; p = f"{tmp}/{i:04}.png"; c = f["cam"]
    cmd = [exe, "-C", proj, "render", "product", "--out", p, "--size", "1920x1080", "--fov", "30", "--no-datums", "--up=0,0,1",
           "--eye=" + ",".join(f"{v:.3f}" for v in c[:3]), "--target=" + ",".join(f"{v:.3f}" for v in c[3:]), *flags(f)]
    r = subprocess.run(cmd, capture_output=True, text=True)
    if r.returncode: sys.exit(r.stdout)
    im = dark(Image.open(p)).resize((960, 540), Image.LANCZOS); os.remove(p)
    ImageDraw.Draw(im).text((44, 520), "ryucad render product " + " ".join(flags(f)), font=FONT, fill=INK, anchor="ls")
    return im
with ProcessPoolExecutor(8, mp_context=__import__("multiprocessing").get_context("fork")) as ex: frames = list(ex.map(shoot, enumerate(story)))
if which == "still":
    for i, f in enumerate(frames): f.save(f"{gif}.{i}.png")
    sys.exit()
pick = frames[:: max(1, len(frames) // 12)]
sheet = Image.new("RGB", (960, 540 * len(pick)))
for i, f in enumerate(pick): sheet.paste(f, (0, 540 * i))
a = np.asarray(sheet).reshape(-1, 3); vivid = a[(a.max(1).astype(int) - a.min(1)) > 110]   # the small bright parts, counted more
vivid = np.tile(vivid, (max(1, len(a) // 4 // max(1, len(vivid))), 1)); vivid = vivid[: len(vivid) // 960 * 960].reshape(-1, 960, 3)
pal = Image.fromarray(np.concatenate([np.asarray(sheet), vivid])).quantize(colors=int(os.environ.get("COLOURS", 128)), method=Image.Quantize.MEDIANCUT)
q = [f.quantize(palette=pal, dither=Image.Dither.NONE) for f in frames]
q[0].save(gif, save_all=True, append_images=q[1:], duration=50, loop=0, optimize=True)
s = Image.new("RGB", (960 * 3, 540 * 3))
for i in range(9): s.paste(frames[i * (len(frames) - 1) // 8], (960 * (i % 3), 540 * (i // 3)))
s.resize((1920, 1080)).save(gif + ".sheet.png")
print(which, len(frames), "frames", os.path.getsize(gif) / 1e6, "MB")
