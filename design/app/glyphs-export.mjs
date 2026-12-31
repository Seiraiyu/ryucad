// Writes `glyphs.js`'s table as the file ryu-app draws its icons from:
//
//     node design/app/glyphs-export.mjs
//
// Run it after any change to `glyphs.js`; a test in `ryu_app::icon` fails
// until it has been. Each glyph is `glyph <name>`, then its fills from the
// back and its strokes, in grid units to 0.01:
//
//     fill <colour> <x>,<y> ...
//     line <colour> <width> <x>,<y> ...
//     ring <colour> <width> <cx> <cy> <rx> <ry>
//     disc <colour> <cx> <cy> <rx> <ry>
//     arc <colour> <width> <cx> <cy> <rx> <ry> <from> <to>
//
// A colour is `glyphs.js`'s (`-` for a glyph with none of its own). The
// first line is a hash of `glyphs.js`, without carriage returns.
import { readFileSync, writeFileSync } from "node:fs";

const read = (path) => readFileSync(new URL(path, import.meta.url), "utf8").replaceAll("\r", "");
const source = read("glyphs.js");
const { GLYPHS, COLOURS, STROKE, arcPoint, checkGrid } = new Function(
  `${source}\nreturn { GLYPHS, COLOURS, STROKE, arcPoint, checkGrid };`,
)();

// FNV-1a, 64 bits.
let hash = 0xcbf29ce484222325n;
for (const b of Buffer.from(source, "utf8")) hash = BigInt.asUintN(64, (hash ^ BigInt(b)) * 0x100000001b3n);

const n = (x) => String(Math.round(x * 100) / 100 || 0);
const dots = (l) => l.map(([x, y]) => `${n(x)},${n(y)}`).join(" ");
const bad = checkGrid().map((p) => `outside the grid: ${p}`);

// Whether a closed polygon turns one way all round.
function convex(l) {
  const turns = l.map((a, i) => {
    const b = l[(i + 1) % l.length];
    const c = l[(i + 2) % l.length];
    return (b[0] - a[0]) * (c[1] - b[1]) - (b[1] - a[1]) * (c[0] - b[0]);
  });
  return !(turns.some((t) => t > 1e-6) && turns.some((t) => t < -1e-6));
}

const out = [`glyphs.js ${hash.toString(16).padStart(16, "0")}`];
for (const name of Object.keys(COLOURS)) if (!GLYPHS[name]) bad.push(`colours for no glyph: ${name}`);
for (const [name, strokes] of Object.entries(GLYPHS)) {
  const [lines, fills, other = {}] = COLOURS[name] || ["-", []];
  out.push(`glyph ${name}`);
  for (const f of fills) {
    const l = f.l || Array.from({ length: 24 }, (_, i) => arcPoint(...f.e, i * 15));
    if (!convex(l)) bad.push(`a fill of ${name} is not convex: ${dots(l)}`);
    if (l.flat().some((v) => v < 0 || v > 256)) bad.push(`a fill of ${name} leaves the grid`);
    out.push(`fill ${f.c} ${dots(l)}`);
  }
  for (const i of Object.keys(other)) if (!strokes[i]) bad.push(`${name} has no stroke ${i} to colour`);
  strokes.forEach((s, i) => {
    const c = other[i] || lines;
    const w = s.w || STROKE;
    if (s.l) out.push(`line ${c} ${w} ${dots(s.l)}`);
    else if (s.a) out.push(`arc ${c} ${w} ${s.a.map(n).join(" ")}`);
    else out.push(s.fill ? `disc ${c} ${s.e.map(n).join(" ")}` : `ring ${c} ${w} ${s.e.map(n).join(" ")}`);
  });
}
if (bad.length) {
  console.error(bad.join("\n"));
  process.exit(1);
}
writeFileSync(new URL("../../crates/ryu-app/src/glyphs.txt", import.meta.url), out.join("\n") + "\n");
console.log(`${Object.keys(GLYPHS).length} glyphs`);
