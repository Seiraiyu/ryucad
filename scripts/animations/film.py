"""Renders a storyboard with `ryucad render`, one command a frame, and makes
the GIF (made with ryucad v0.13.5): film.py <ryucad> <project> <out.gif> [all|motion|section|explode].
Each frame is rendered at 1920x1080 and halved. After ryucad, only this is
done to a frame: its plain light background, (245, 246, 248), is made dark,
with the edges that blend into it, thin lines and the axis triad are drawn
light, and the caption is written (it leaves out the camera flags)."""
import os, subprocess, sys, tempfile, json
from concurrent.futures import ProcessPoolExecutor
import numpy as np
from PIL import Image, ImageDraw, ImageFilter, ImageFont
exe, proj, gif = map(os.path.abspath, sys.argv[1:4]); which = (sys.argv[4:] or ["all"])[0]
BG, DARK, INK = (245, 246, 248), (30, 32, 36), (214, 218, 224)
FONT = ImageFont.truetype(os.environ.get("FONT", "/usr/share/fonts/truetype/dejavu/DejaVuSansMono.ttf"), 16)
NEAR, FAR = (225, 122, 476, 0, 4, 5), (110, 655, 560, 0, -12, 42)
ease = lambda t: t * t * (3 - 2 * t)
mix = lambda a, b, t: tuple(x + (y - x) * t for x, y in zip(a, b))
FRONT, CUT, REV = 58, 11, 60           # mm in front of the engine, mm of the cut, frames a turn

def frame(turn=None, cut=None, boom=None, cam=NEAR): return dict(turn=turn, cut=cut, boom=boom, cam=cam)
def section():
    n = 2 * REV
    for i in range(n):
        t = i / n
        a = 0 if t < .06 else ease(min(1, (t - .06) / .24)); a = min(a, ease(min(1, max(0, (.96 - t) / .22))))
        yield frame(turn=i % REV / REV, cut=FRONT + (CUT - FRONT) * a)
def motion():
    for i in range(2 * REV): yield frame(turn=i / (2 * REV), cut=CUT)
def explode():
    up, hold, down = 60, 20, 40
    for i in range(up): yield frame(boom=i / up, cam=mix(NEAR, FAR, ease(min(1, i / up * 3.5))))
    for i in range(hold): yield frame(boom=1, cam=FAR)
    for i in range(down): yield frame(boom=1 - i / down, cam=mix(FAR, NEAR, ease(max(0, i / down * 3.5 - 2.5))))
    for i in range(20): yield frame(boom=0)
story = [f for n, g in (("section", section), ("motion", motion), ("explode", explode)) if which == n or which == "all" and n != "motion" for f in g()]

def flags(f):
    a = ["--motion", "spin", "--fraction", f"{f['turn']:.3f}"] if f["turn"] is not None else ["--explode", "open", "--fraction", f"{f['boom']:.3f}"]
    return a + (["--section", f"xy,offset={f['cut']:.1f}mm"] if f["cut"] is not None else ["--no-section"])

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
    cmd = [exe, "-C", proj, "render", "engine", "--out", p, "--size", "1920x1080", "--fov", "30", "--up=0,1,0",
           "--eye=" + ",".join(f"{v:.3f}" for v in c[:3]), "--target=" + ",".join(f"{v:.3f}" for v in c[3:]), *flags(f)]
    r = subprocess.run(cmd, capture_output=True, text=True)
    if r.returncode: sys.exit(r.stdout)
    im = dark(Image.open(p)).resize((960, 540), Image.LANCZOS); os.remove(p)
    ImageDraw.Draw(im).text((44, 520), "ryucad render engine " + " ".join(flags(f)), font=FONT, fill=INK, anchor="ls")
    return im
with ProcessPoolExecutor(8, mp_context=__import__("multiprocessing").get_context("fork")) as ex: frames = list(ex.map(shoot, enumerate(story)))
pick = frames[:: max(1, len(frames) // 12)]
sheet = Image.new("RGB", (960, 540 * len(pick)))
for i, f in enumerate(pick): sheet.paste(f, (0, 540 * i))
pal = sheet.quantize(colors=int(os.environ.get("COLOURS", 128)), method=Image.Quantize.MEDIANCUT)
q = [f.quantize(palette=pal, dither=Image.Dither.NONE) for f in frames]
q[0].save(gif, save_all=True, append_images=q[1:], duration=50, loop=0, optimize=True)
s = Image.new("RGB", (960 * 3, 540 * 3))
for i in range(9): s.paste(frames[i * (len(frames) - 1) // 8], (960 * (i % 3), 540 * (i // 3)))
s.resize((1920, 1080)).save(gif + ".sheet.png")
print(which, len(frames), "frames", os.path.getsize(gif) / 1e6, "MB")
