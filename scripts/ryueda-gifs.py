#!/usr/bin/env python3
"""Makes the README's two ryueda animations from commands.

  assets/ryueda-board.gif      our buck converter, from its schematic to a
                               placed, routed and poured board
  assets/ryueda-enclosure.gif  the same board, imported into ryucad, in its
                               enclosure

Made with ryueda 0.4.1 and ryucad 0.13.5. Needs both on PATH (or RYUEDA_EXE
and RYUCAD_EXE), Pillow, and DejaVu Sans Mono:

  python3 scripts/ryueda-gifs.py [board|enclosure]

Every frame is one render by ryueda or ryucad; the captions are drawn here.
In the enclosure's frames the renderer's light backdrop is replaced by a dark
one and its axes are left out; the model's own pixels aren't changed. The
frames are rendered one by one, so playback isn't real time. The commands are
in ryueda-gifs/buck.jsonl: each `run` is a ryueda command line, and each one
with a `caption` gets a frame.

The circuit follows maudeve-it's 3.3V-3A-step-down-converter-powered-by-USB-C
(MIT; see crates/ryueda/tests/support/buck.rs). The footprints' pads are
transcribed from KiCad 9.0.9's library (buck_parts.rs there; see NOTICE). The
symbols, the part bodies, the board and its enclosure are ours.
"""

import json
import math
import os
import shutil
import subprocess
import sys
import tempfile
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

from PIL import Image, ImageChops, ImageDraw, ImageFont

ROOT = Path(__file__).resolve().parent.parent
DATA = ROOT / "crates/ryueda/tests/data"
RYUCAD = ROOT / "crates/ryucad/tests"
RYUEDA_EXE = os.environ.get("RYUEDA_EXE", "ryueda")
RYUCAD_EXE = os.environ.get("RYUCAD_EXE", "ryucad")
W, H = 960, 540
DARK, TEXT = (30, 32, 36), (214, 218, 224)
FONT = ImageFont.truetype("DejaVuSansMono.ttf", 16)


def run(exe, cwd, *args):
    out = subprocess.run([exe, *args], cwd=cwd, capture_output=True, text=True).stdout
    answer = json.loads(out)
    if not answer["ok"]:
        sys.exit(f"{exe} {' '.join(args)}: {out}")
    return answer["result"]


def caption(im, text):
    while len(text) > 94:
        text = text[:92].rsplit(" ", 1)[0] + " …"
    ImageDraw.Draw(im).text((20, H - 20), text, font=FONT, fill=TEXT, anchor="ls")
    return im


def palette(frames, colours):
    strip = Image.new("RGB", (W, H * len(frames)))
    for i, f in enumerate(frames):
        strip.paste(f, (0, H * i))
    return strip.quantize(colours, method=Image.Quantize.MEDIANCUT)


def save(name, frames, ms):
    out = ROOT / "assets" / name
    frames[0].save(out, save_all=True, append_images=frames[1:], duration=ms,
                   loop=0, optimize=False, disposal=1)
    print(out.relative_to(ROOT), f"{out.stat().st_size / 1e6:.2f} MB,", len(frames), "frames")


def build(work, frames=None):
    """The buck project, built by ryueda; a frame after each captioned step."""
    project = work / "buck"
    (project / "library/footprints").mkdir(parents=True)
    (project / "library/models").mkdir()
    run(RYUEDA_EXE, project, "init")
    for m in (DATA / "models").glob("body_*.step"):
        shutil.copy(m, project / "library/models")
    for line in (ROOT / "scripts/ryueda-gifs/buck.jsonl").read_text(encoding="utf-8").splitlines():
        step = json.loads(line)
        if "file" in step:
            (project / step["file"]).write_text(json.dumps(step["text"]))
            continue
        run(RYUEDA_EXE, project, *[a.replace("{envelope}", str(DATA / "envelope")) for a in step["run"]])
        if frames is not None and "caption" in step:
            frames.append((step["caption"], look(project, work, "--ratsnest")))
    found = run(RYUEDA_EXE, project, "board", "drc", "buck", "--brief")
    if found["errors"]:
        sys.exit(f"the board has DRC errors: {found['by_code']}")
    return project


def look(project, work, *extra):
    png = work / "board.png"
    run(RYUEDA_EXE, project, "board", "render", "buck", "--window", "-12.5,-3.5,44.5,28.5625",
        "--size", "1920", "--out", str(png), *extra)
    return Image.open(png).convert("RGB").resize((W, H), Image.LANCZOS)


def board(work):
    steps = []
    project = build(work, steps)
    done = caption(look(project, work), "ryueda board drc buck      0 errors")
    png = work / "sheet.png"
    run(RYUEDA_EXE, project, "render", "--theme", "dark", "--fit", "--scale", "6", "--out", str(png))
    drawn = Image.open(png).convert("RGB")
    k = min(900 / drawn.width, 470 / drawn.height)
    drawn = drawn.resize((int(drawn.width * k), int(drawn.height * k)), Image.LANCZOS)
    sheet = Image.new("RGB", (W, H), drawn.getpixel((2, 2)))
    sheet.paste(drawn, ((W - drawn.width) // 2, (490 - drawn.height) // 2))
    caption(sheet, "ryueda render --theme dark --fit --out sheet.png")

    hold = {"envelope": 500, "place": 150, "track": 200, "via": 150, "pour": 350}
    shown = [(done, 600), (sheet, 1500)]
    shown += [(caption(im, text), hold[text.split()[2]]) for text, im in steps]
    shown.append((done, 1500))
    pal = palette([done, shown[10][0], shown[20][0], shown[-4][0]], 128)
    frames = [f.quantize(128) if f is sheet else f.quantize(palette=pal, dither=Image.Dither.NONE)
              for f, _ in shown]
    save("ryueda-board.gif", frames, [ms for _, ms in shown])


COLOURS = {"base": "#7d8a98", "lid": "#7d8a98", "buck-board": "#1f6b45", "hsop8_ep": "#2b2d31",
           "l_srn6045": "#4a4d54", "d_sma": "#2b2d31", "c_0603": "#b98d5a", "c_0805": "#b98d5a",
           "c_1206": "#b98d5a", "r_0603": "#33363c", "pinheader_1x02": "#d3a93f"}
OPEN = [{"instances": ["lid"], "translate": [0, 0, "34 mm"]},
        {"instances": ["board"], "translate": [0, 0, "15 mm"]}]


def enclosure(work):
    run(RYUEDA_EXE, build(work), "board", "mcad", "buck", "--out", str(work / "pcba"))
    case = work / "enclosure"
    shutil.copytree(RYUCAD / "corpus/enclosure", case)
    cad = lambda *a: run(RYUCAD_EXE, case, *a)
    cad("import", str(work / "pcba/buck.pcba.json"))
    cad("feature", "delete", "enclosure", "board")  # the blank that kept the board's place
    cad("feature", "add", "enclosure", "instance", "--id", "board", "--of", "buck",
        "--origin", "4mm,4mm,6mm", "--z", "0,0,1", "--x", "1,0,0", "--fixed", "true")
    if cad("interference", "enclosure")["interferences"]:
        sys.exit("the board doesn't fit its enclosure")
    for part, colour in COLOURS.items():
        cad("colour", part, "--colour", colour)
    cad("explode", "save", "enclosure", "open", "--steps", json.dumps(OPEN))

    count = 150
    ease = lambda t: (lambda t: t * t * (3 - 2 * t))(min(1, max(0, t)))

    def frame(i):
        t = i / count
        open_ = ease((t - 0.08) / 0.27) if t < 0.6 else 1 - ease((t - 0.68) / 0.24)
        turn, z = math.radians(360 * t - 55), 14 + 17 * open_
        png = work / f"e{i}.png"
        cad("render", "enclosure", "--size", "1920x1080", "--no-datums", "--fov", "30",
            "--explode", "open", "--fraction", f"{open_:.4f}", "--up=0,0,1",
            f"--eye={20 + 150 * math.cos(turn):.3f},{17 + 150 * math.sin(turn):.3f},{z + 80:.3f}",
            f"--target=20,17,{z - 3:.3f}", "--out", str(png))
        im = Image.open(png).convert("RGB")
        png.unlink()
        light = im.getpixel((W, 5))
        ImageDraw.Draw(im).rectangle((0, 1000, 90, 1080), fill=light)
        model = ImageChops.difference(im, Image.new("RGB", im.size, light)).convert("L").point(
            lambda v: 255 if v > 60 else 0)
        out = Image.new("RGB", im.size, DARK)
        out.paste(im, (0, 0), model)
        return caption(out.resize((W, H), Image.LANCZOS),
                       f"ryucad render enclosure --explode open --fraction {open_:.2f}")

    with ThreadPoolExecutor(4) as pool:
        shown = list(pool.map(frame, range(count)))
    pal = palette([shown[0], shown[60], shown[82]], 96)
    save("ryueda-enclosure.gif",
         [f.quantize(palette=pal, dither=Image.Dither.NONE) for f in shown], 50)


if __name__ == "__main__":
    makers = {"board": board, "enclosure": enclosure}
    for name in sys.argv[1:] or makers:
        with tempfile.TemporaryDirectory() as tmp:
            makers[name](Path(tmp))
