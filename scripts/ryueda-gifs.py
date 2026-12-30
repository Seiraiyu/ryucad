#!/usr/bin/env python3
"""Makes assets/ryueda-board.gif from commands: our buck converter, from its
schematic to a placed, routed and poured board.

Made with ryueda 0.4.1. Needs ryueda on PATH (or RYUEDA_EXE), Pillow, and
DejaVu Sans Mono:

  python3 scripts/ryueda-gifs.py

Every frame is one render by ryueda; the captions are drawn here. The frames
are rendered one by one, so playback isn't real time. The commands are
in ryueda-gifs/buck.jsonl: each `run` is a ryueda command line, and each one
with a `caption` gets a frame.

The circuit follows maudeve-it's 3.3V-3A-step-down-converter-powered-by-USB-C
(MIT; see crates/ryueda/tests/support/buck.rs). The footprints' pads are
transcribed from KiCad 9.0.9's library (buck_parts.rs there; see NOTICE). The
symbols, the part bodies, the board and its enclosure are ours.
"""

import json
import os
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

from PIL import Image, ImageDraw, ImageFont

ROOT = Path(__file__).resolve().parent.parent
DATA = ROOT / "crates/ryueda/tests/data"
RYUEDA_EXE = os.environ.get("RYUEDA_EXE", "ryueda")
W, H = 960, 540
TEXT = (214, 218, 224)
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


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as tmp:
        board(Path(tmp))
