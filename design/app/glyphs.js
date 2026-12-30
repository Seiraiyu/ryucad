// The ryu products' CAD glyphs (design 199, Fonts and icons; design 297 adds
// the datum and path glyphs, design 323 the sweep and loft glyphs, design
// 327 the shell, offset, mirror and split glyphs, design 346 the base
// flange, edge flange, unfold and refold glyphs, design 388 the sheet,
// planar, fill, extract, sew and thicken glyphs, design 400 the draft,
// move-face and replace-face glyphs, design 417 the drawing glyph, design
// 445 the delete-face, delete-blend and resize-blend glyphs, design 1384
// the form glyph, design 1835 the under-defined ring, the glyphs for what
// Phosphor drew before, ryueda's eight and the colours, design 1838
// X-ray's), on Phosphor's
// 256-unit grid with its 16-unit stroke, round caps and joins. Each glyph
// is a list of strokes: `l` a polyline, `e` an ellipse (cx, cy, rx, ry),
// `a` an arc of one (cx, cy, rx, ry, from, to: degrees clockwise from +x,
// y down, as the screen), `arrow` a line with Phosphor's open head, `box`
// a block drawn in cabinet projection (x, y, w, h, dx, dy). `w` overrides
// the stroke width; `fill` fills the shape instead. `COLOURS`, below, says
// which lines and fills are in which of a look's colours. After a change,
// run `node design/app/glyphs-export.mjs`: it writes the table as the file
// ryu-app draws from, so the window draws exactly what the mockups show.
// Every point plus half its stroke lies inside 0..256 (`checkGrid`).
"use strict";

const STROKE = 16;

function box(x, y, w, h, dx = 36, dy = -28) {
  return [
    { l: [[x, y], [x + w, y], [x + w, y + h], [x, y + h], [x, y]] },
    { l: [[x, y], [x + dx, y + dy], [x + w + dx, y + dy], [x + w, y]] },
    { l: [[x + w + dx, y + dy], [x + w + dx, y + h + dy], [x + w, y + h]] },
  ];
}

function arrow(x0, y0, x1, y1) {
  const a = Math.atan2(y1 - y0, x1 - x0);
  const L = 40;
  const s = 0.55;
  return [
    { l: [[x0, y0], [x1, y1]] },
    { l: [[x1 - L * Math.cos(a + s), y1 - L * Math.sin(a + s)], [x1, y1],
          [x1 - L * Math.cos(a - s), y1 - L * Math.sin(a - s)]] },
  ];
}

function dashes(x, from, to, step, len, w) {
  const out = [];
  for (let y = from; y < to; y += step) out.push({ l: [[x, y], [x, y + len]], w });
  return out;
}

// A cube seen from a corner, `r` from its centre to each corner: its top,
// left and right faces.
function cube(cx, cy, r) {
  const h = r * 0.866;
  const q = r / 2;
  return [
    [[cx, cy - r], [cx + h, cy - q], [cx, cy], [cx - h, cy - q]],
    [[cx - h, cy - q], [cx, cy], [cx, cy + r], [cx - h, cy + q]],
    [[cx + h, cy - q], [cx, cy], [cx, cy + r], [cx + h, cy + q]],
  ];
}

function cubeLines(cx, cy, r) {
  return cube(cx, cy, r).map((p) => ({ l: [...p, p[0]] }));
}

function rect(x, y, w, h, width) {
  const l = [[x, y], [x + w, y], [x + w, y + h], [x, y + h], [x, y]];
  return width ? { l, w: width } : { l };
}

const GLYPHS = {
  cone: [
    { e: [128, 198, 88, 26] },
    { l: [[44, 196], [128, 32], [212, 196]] },
  ],
  torus: [
    { e: [128, 132, 108, 60] },
    { a: [128, 136, 44, 24, 20, 160] },
    { a: [128, 135, 32, 15, 200, 340] },
  ],
  extrude: [...box(48, 140, 128, 72), ...arrow(128, 128, 128, 24)],
  "extrude-cut": [
    ...box(40, 112, 152, 96),
    { e: [116, 116, 36, 12] },
    ...arrow(116, 20, 116, 92),
  ],
  revolve: [
    ...dashes(128, 24, 236, 40, 20, 12),
    { l: [[128, 64], [176, 64], [176, 176], [128, 176]] },
    { a: [128, 164, 88, 68, 200, 380] },
    { l: [[178, 168], [206, 176], [222, 150]] },
  ],
  "revolve-cut": [
    ...dashes(128, 24, 236, 40, 20, 12),
    { l: [[128, 48], [192, 48], [192, 96], [160, 112], [192, 128], [192, 192], [128, 192]] },
    { a: [128, 180, 96, 60, 200, 330] },
  ],
  fillet: [
    { l: [[136, 208], [24, 208], [24, 64], [136, 64]] },
    { a: [136, 160, 96, 96, 270, 360] },
    { l: [[232, 160], [232, 208], [136, 208]] },
    { l: [[136, 160], [204, 92]], w: 10 },
    { l: [[126, 150], [146, 170]], w: 10 },
  ],
  chamfer: [
    { l: [[24, 208], [24, 64], [152, 64], [232, 144], [232, 208], [24, 208]] },
    { l: [[172, 52], [240, 120]], w: 10 },
    { l: [[164, 44], [180, 60]], w: 10 },
    { l: [[232, 112], [248, 128]], w: 10 },
  ],
  hole: [
    ...box(32, 112, 160, 96),
    { e: [116, 94, 32, 12] },
    ...dashes(88, 112, 200, 28, 12, 10),
    ...dashes(144, 112, 200, 28, 12, 10),
  ],
  "pattern-linear": [
    ...[32, 104, 176].map((x) => ({ l: [[x, 88], [x + 48, 88], [x + 48, 136], [x, 136], [x, 88]] })),
    ...arrow(32, 196, 224, 196),
  ],
  "pattern-circular": [
    ...[0, 1, 2, 3, 4, 5].map((i) => {
      const a = (i * Math.PI) / 3 - Math.PI / 2;
      const c = [128 + 84 * Math.cos(a), 128 + 84 * Math.sin(a), 22, 22];
      return i === 0 ? { e: c, fill: true } : { e: c, w: 12 };
    }),
    { e: [128, 128, 12, 12], w: 10 },
  ],
  assembly: [...box(24, 124, 88, 88, 28, -22), ...box(124, 64, 88, 88, 28, -22)],
  "mate-cylindrical": [
    { e: [128, 40, 32, 16] },
    { l: [[96, 40], [96, 216]] },
    { l: [[160, 40], [160, 216]] },
    { a: [128, 216, 32, 16, 0, 180] },
    { a: [128, 128, 88, 32, 20, 160] },
    { l: [[48, 140], [60, 116]] },
    ...arrow(224, 200, 224, 64),
  ],
  "mate-planar": [
    { l: [[24, 184], [88, 120], [232, 120], [168, 184], [24, 184]] },
    ...arrow(128, 152, 128, 40),
    ...arrow(128, 152, 204, 152),
  ],
  "mate-ball": [
    { e: [128, 88, 48, 48] },
    { a: [128, 152, 88, 80, 20, 160] },
    { l: [[128, 136], [128, 176]] },
  ],
  "datum-plane": [
    { l: [[16, 192], [80, 64], [240, 64], [176, 192], [16, 192]] },
    { l: [[104, 128], [152, 128]] },
    { l: [[128, 104], [128, 152]] },
  ],
  "datum-axis": [
    ...dashes(128, 64, 240, 40, 20, 16),
    ...arrow(128, 64, 128, 16),
    { e: [128, 144, 72, 24] },
  ],
  "datum-point": [
    { l: [[40, 128], [216, 128]] },
    { l: [[128, 40], [128, 216]] },
    { e: [128, 128, 28, 28], fill: true },
  ],
  path: [
    { a: [80, 128, 48, 48, 180, 360] },
    { a: [176, 128, 48, 48, 0, 180] },
    { e: [32, 128, 16, 16], fill: true },
    { e: [224, 128, 16, 16], fill: true },
  ],
  sweep: [
    { e: [64, 176, 32, 48] },
    { a: [192, 176, 128, 104, 180, 270] },
    { e: [192, 72, 48, 32] },
  ],
  loft: [
    { l: [[40, 208], [136, 208], [216, 176], [120, 176], [40, 208]] },
    { e: [128, 64, 64, 20] },
    { l: [[40, 208], [64, 64]] },
    { l: [[216, 176], [192, 64]] },
  ],
  shell: [
    ...box(40, 128, 144, 88, 56, -56),
    { l: [[72, 120], [108, 84], [208, 84], [172, 120], [72, 120]] },
  ],
  offset: [
    { l: [[96, 104], [160, 104], [160, 168], [96, 168], [96, 104]], w: 10 },
    { l: [[96, 56], [160, 56]] },
    { a: [160, 104, 48, 48, 270, 360] },
    { l: [[208, 104], [208, 168]] },
    { a: [160, 168, 48, 48, 0, 90] },
    { l: [[160, 216], [96, 216]] },
    { a: [96, 168, 48, 48, 90, 180] },
    { l: [[48, 168], [48, 104]] },
    { a: [96, 104, 48, 48, 180, 270] },
  ],
  "mirror-body": [
    ...dashes(128, 24, 236, 40, 20, 12),
    { l: [[104, 48], [32, 48], [32, 120], [72, 152], [72, 208], [104, 208]] },
    { l: [[152, 48], [224, 48], [224, 120], [184, 152], [184, 208], [152, 208]] },
  ],
  split: [
    ...box(56, 80, 136, 48, 40, -32),
    ...box(24, 184, 136, 48, 40, -32),
    ...[16, 64, 112, 160, 208].map((x) => ({ l: [[x, 140], [x + 28, 140]], w: 10 })),
  ],
  "base-flange": [
    ...box(24, 144, 160, 40, 48, -48),
  ],
  "edge-flange": [
    { l: [[32, 176], [176, 176]] },
    { a: [176, 168, 8, 8, 0, 90] },
    { l: [[184, 168], [184, 40], [216, 40], [216, 168]] },
    { a: [176, 168, 40, 40, 0, 90] },
    { l: [[176, 208], [32, 208], [32, 176]] },
  ],
  unfold: [
    { l: [[24, 160], [232, 160], [232, 200], [24, 200], [24, 160]] },
    ...[148, 172, 196].map((y) => ({ l: [[136, y], [136, y + 12]], w: 10 })),
    { a: [136, 160, 80, 80, 270, 360] },
    { l: [[200, 140], [216, 160], [232, 140]] },
  ],
  refold: [
    { l: [[24, 160], [232, 160], [232, 200], [24, 200], [24, 160]] },
    ...[148, 172, 196].map((y) => ({ l: [[136, y], [136, y + 12]], w: 10 })),
    { a: [136, 160, 80, 80, 270, 360] },
    { l: [[156, 64], [136, 80], [156, 96]] },
  ],
  // A plate pressed up into a dimple's bump, the sheet's two faces.
  form: [
    { l: [[24, 160], [72, 160]] },
    { a: [128, 160, 56, 64, 180, 360] },
    { l: [[184, 160], [232, 160], [232, 200], [176, 200]] },
    { a: [128, 200, 48, 56, 180, 360] },
    { l: [[80, 200], [24, 200], [24, 160]] },
  ],
  sheet: [
    { l: [[40, 96], [88, 72], [136, 88], [184, 64]] },
    { l: [[184, 64], [216, 176]] },
    { l: [[216, 176], [168, 200], [120, 184], [72, 208]] },
    { l: [[72, 208], [40, 96]] },
  ],
  "planar-face": [
    { e: [128, 128, 96, 64] },
    { l: [[72, 160], [120, 96]], w: 10 },
    { l: [[112, 176], [168, 96]], w: 10 },
    { l: [[160, 168], [192, 120]], w: 10 },
  ],
  fill: [
    { l: [[40, 64], [128, 40], [216, 48]] },
    { l: [[216, 48], [232, 128], [200, 208]] },
    { l: [[200, 208], [128, 224], [56, 200]] },
    { l: [[56, 200], [24, 128], [40, 64]] },
    { l: [[128, 40], [136, 128], [128, 224]], w: 10 },
    { l: [[24, 128], [128, 120], [232, 128]], w: 10 },
  ],
  extract: [
    ...box(40, 160, 128, 56, 48, -40),
    { l: [[40, 96], [168, 96], [216, 56], [88, 56], [40, 96]] },
  ],
  sew: [
    { l: [[24, 72], [112, 72], [112, 200], [24, 200], [24, 72]] },
    { l: [[144, 72], [232, 72], [232, 200], [144, 200], [144, 72]] },
    ...[96, 136, 176].map((y) => ({ l: [[96, y - 12], [160, y + 12]], w: 10 })),
  ],
  thicken: [
    { l: [[24, 184], [80, 160], [176, 160], [232, 184]] },
    { l: [[24, 136], [80, 112], [176, 112], [232, 136]] },
    { l: [[24, 136], [24, 184]] },
    { l: [[232, 136], [232, 184]] },
    ...arrow(128, 96, 128, 24),
  ],
  draft: [
    { l: [[48, 216], [88, 56], [168, 56], [208, 216], [48, 216]] },
    ...dashes(88, 76, 216, 40, 20, 10),
    { a: [88, 56, 104, 104, 90, 104] },
  ],
  "move-face": [
    ...box(32, 144, 136, 72, 48, -40),
    { l: [[32, 72], [168, 72], [216, 32], [80, 32], [32, 72]], w: 10 },
    ...arrow(120, 136, 120, 84),
  ],
  "replace-face": [
    ...box(40, 128, 144, 88, 48, -40),
    { a: [136, 108, 96, 40, 200, 340], w: 10 },
  ],
  drawing: [
    { l: [[40, 24], [216, 24], [216, 232], [40, 232], [40, 24]] },
    { l: [[128, 232], [128, 192], [216, 192]] },
    { l: [[72, 64], [176, 64], [176, 152], [72, 152], [72, 64]], w: 10 },
    { e: [124, 108, 20, 20], w: 10 },
  ],
  "delete-face": [
    ...box(32, 136, 144, 88, 48, -40),
    { e: [128, 116, 32, 10], w: 10 },
    { l: [[176, 24], [224, 72]], w: 12 },
    { l: [[224, 24], [176, 72]], w: 12 },
  ],
  "delete-blend": [
    { l: [[24, 208], [24, 64], [232, 64], [232, 208], [24, 208]] },
    { a: [136, 160, 96, 96, 270, 360], w: 10 },
    { l: [[56, 120], [104, 168]], w: 12 },
    { l: [[104, 120], [56, 168]], w: 12 },
  ],
  "resize-blend": [
    { l: [[136, 208], [24, 208], [24, 64], [136, 64]] },
    { a: [136, 160, 96, 96, 270, 360] },
    { l: [[232, 160], [232, 208], [136, 208]] },
    { l: [[136, 64], [176, 64]], w: 10 },
    { l: [[232, 120], [232, 160]], w: 10 },
    { a: [176, 120, 56, 56, 270, 360], w: 10 },
    { l: [[136, 160], [204, 92]], w: 10 },
  ],
  "under-defined": [
    { a: [128, 128, 88, 88, 0, 36] },
    { a: [128, 128, 88, 88, 60, 96] },
    { a: [128, 128, 88, 88, 120, 156] },
    { a: [128, 128, 88, 88, 180, 216] },
    { a: [128, 128, 88, 88, 240, 276] },
    { a: [128, 128, 88, 88, 300, 336] },
  ],
  part: cubeLines(128, 128, 112),
  solid: [
    ...cubeLines(128, 128, 76),
    { l: [[24, 64], [24, 24], [64, 24]] },
    { l: [[192, 24], [232, 24], [232, 64]] },
    { l: [[24, 192], [24, 232], [64, 232]] },
    { l: [[192, 232], [232, 232], [232, 192]] },
  ],
  box: box(28, 92, 140, 132, 56, -52),
  cylinder: [
    { e: [128, 52, 72, 26] },
    { l: [[56, 52], [56, 204]] },
    { l: [[200, 52], [200, 204]] },
    { a: [128, 204, 72, 26, 0, 180] },
  ],
  sphere: [
    { e: [128, 128, 100, 100] },
    { a: [128, 128, 100, 34, 0, 180], w: 10 },
  ],
  sketch: [
    { l: [[40, 216], [56, 152], [168, 40], [216, 88], [104, 200], [40, 216]] },
    { l: [[140, 68], [188, 116]] },
    { l: [[136, 224], [228, 224]] },
  ],
  unite: [{ e: [96, 128, 72, 72] }, { e: [160, 128, 72, 72] }],
  subtract: [{ e: [96, 128, 72, 72] }, { e: [160, 128, 72, 72], w: 10 }],
  intersect: [{ e: [96, 128, 72, 72], w: 10 }, { e: [160, 128, 72, 72], w: 10 }],
  import: [
    { l: [[52, 24], [156, 24], [208, 76], [208, 232], [52, 232], [52, 24]] },
    { l: [[156, 24], [156, 76], [208, 76]] },
    ...arrow(130, 104, 130, 192),
  ],
  "coordinate-system": [
    ...arrow(88, 168, 88, 28),
    ...arrow(88, 168, 228, 168),
    ...arrow(88, 168, 28, 228),
  ],
  mates: [{ e: [92, 128, 64, 64] }, { e: [164, 128, 64, 64] }],
  "mate-fastened": [rect(44, 112, 168, 108), { a: [128, 112, 48, 72, 180, 360] }],
  "mate-revolute": [
    { e: [128, 128, 40, 40] },
    { a: [128, 128, 96, 96, 200, 500] },
    { l: [[176, 184], [208, 196], [218, 162]] },
  ],
  "mate-slider": [
    rect(24, 176, 208, 36),
    rect(84, 108, 88, 68),
    { l: [[36, 64], [220, 64]] },
    { l: [[64, 40], [36, 64], [64, 88]] },
    { l: [[192, 40], [220, 64], [192, 88]] },
  ],
  section: [...box(32, 88, 136, 128, 56, -52), { l: [[112, 20], [112, 240]], w: 22 }],
  explode: [...cubeLines(76, 176, 60), ...cubeLines(180, 80, 60), { l: [[112, 140], [144, 112]] }],
  measure: [
    rect(16, 92, 224, 80),
    { l: [[56, 92], [56, 120]], w: 12 },
    { l: [[100, 92], [100, 136]], w: 12 },
    { l: [[144, 92], [144, 120]], w: 12 },
    { l: [[188, 92], [188, 136]], w: 12 },
  ],
  markup: [
    { l: [[28, 40], [228, 40], [228, 180], [120, 180], [68, 228], [68, 180], [28, 180], [28, 40]] },
    { l: [[72, 88], [184, 88]], w: 12 },
    { l: [[72, 128], [148, 128]], w: 12 },
  ],
  // A box, and a round part seen inside it.
  xray: [...box(24, 88, 160, 144, 48, -48), { e: [104, 160, 36, 36] }],
  // ryueda's.
  "schematic-sheet": [
    rect(24, 40, 208, 176),
    { l: [[48, 128], [92, 128]], w: 12 },
    { l: [[92, 96], [92, 160], [152, 128], [92, 96]], w: 12 },
    { l: [[152, 128], [208, 128]], w: 12 },
  ],
  board: [
    rect(24, 48, 208, 160),
    rect(84, 92, 64, 64, 12),
    { l: [[148, 124], [192, 124], [192, 176]], w: 12 },
    { e: [192, 176, 10, 10], fill: true },
  ],
  "board-3d": [
    { l: [[128, 72], [236, 128], [128, 184], [20, 128], [128, 72]] },
    { l: [[20, 128], [20, 156], [128, 212], [236, 156], [236, 128]] },
    { l: [[128, 184], [128, 212]] },
    { l: [[128, 40], [176, 64], [128, 88], [80, 64], [128, 40]], w: 12 },
    { l: [[80, 64], [80, 104], [128, 128], [176, 104], [176, 64]], w: 12 },
    { l: [[128, 88], [128, 128]], w: 12 },
  ],
  document: [
    { l: [[52, 24], [156, 24], [208, 76], [208, 232], [52, 232], [52, 24]] },
    { l: [[156, 24], [156, 76], [208, 76]] },
    { l: [[88, 132], [172, 132]], w: 12 },
    { l: [[88, 176], [172, 176]], w: 12 },
  ],
  "schematic-component": [
    rect(72, 40, 112, 176),
    ...[72, 128, 184].flatMap((y) => [{ l: [[28, y], [72, y]] }, { l: [[184, y], [228, y]] }]),
  ],
  footprint: [60, 128, 196].flatMap((y) => [rect(24, y - 18, 60, 36, 12), rect(172, y - 18, 60, 36, 12)]),
  net: [
    { l: [[40, 200], [40, 72], [216, 72]] },
    { l: [[128, 72], [128, 200]] },
    { e: [128, 72, 20, 20], fill: true },
    { e: [40, 208, 20, 20] },
    { e: [128, 208, 20, 20] },
    { e: [216, 72, 20, 20] },
  ],
  track: [
    { e: [60, 188, 36, 36] },
    { e: [60, 188, 12, 12], fill: true },
    { l: [[88, 164], [168, 84], [236, 84]], w: 26 },
  ],
};

// A glyph's fills and the colours of its lines, by David's approved page
// (design 1835, Icons). `o` is a look's first colour (a part, or what a
// feature makes) and `b` its second (what it works from); `p` is the
// second's pale shades, for the body a feature changes. A fill takes `l`,
// `m` or `d` after it: light, middle or dark. `paper`, `accent` and `text`
// are the look's own. A fill is a colour and a convex shape.
function poly(c, ...l) {
  return { c, l };
}

function oval(c, ...e) {
  return { c, e };
}

function square(c, x, y, w, h) {
  return poly(c, [x, y], [x + w, y], [x + w, y + h], [x, y + h]);
}

// The faces of `box`: front, top and side.
function blockFills(c, x, y, w, h, dx = 36, dy = -28) {
  return [
    square(c + "m", x, y, w, h),
    poly(c + "l", [x, y], [x + dx, y + dy], [x + w + dx, y + dy], [x + w, y]),
    poly(c + "d", [x + w, y], [x + w + dx, y + dy], [x + w + dx, y + h + dy], [x + w, y + h]),
  ];
}

// The faces of `cubeLines`.
function cubeFills(c, cx, cy, r) {
  const [top, left, right] = cube(cx, cy, r);
  return [poly(c + "l", ...top), poly(c + "m", ...left), poly(c + "d", ...right)];
}

// A quarter of a disc, from `from` degrees.
function quarter(c, x, y, r, from) {
  const l = [[x, y]];
  for (let d = from; d <= from + 90; d += 10) l.push(arcPoint(x, y, r, r, d));
  return { c, l };
}

// What the two discs of `intersect` share.
function lens(c) {
  const half = (Math.acos(32 / 72) * 180) / Math.PI;
  const l = [];
  for (let i = 0; i <= 12; i++) l.push(arcPoint(96, 128, 72, 72, -half + (i * half) / 6));
  for (let i = 1; i < 12; i++) l.push(arcPoint(160, 128, 72, 72, 180 - half + (i * half) / 6));
  return { c, l };
}

// By name: the lines' colour, the fills from the back, and the strokes in
// another colour, by their place in `GLYPHS`. A glyph not here
// (`under-defined`) takes the one colour it is given.
const COLOURS = {
  part: ["o", cubeFills("o", 128, 128, 112)],
  solid: ["o", cubeFills("o", 128, 128, 76), { 3: "b", 4: "b", 5: "b", 6: "b" }],
  box: ["o", blockFills("o", 28, 92, 140, 132, 56, -52)],
  cylinder: ["o", [square("om", 56, 52, 144, 152), oval("om", 128, 204, 72, 26), oval("ol", 128, 52, 72, 26)]],
  cone: ["o", [poly("om", [44, 196], [128, 32], [212, 196]), oval("od", 128, 198, 88, 26)]],
  sphere: ["o", [oval("om", 128, 128, 100, 100), oval("ol", 96, 88, 34, 26)]],
  torus: ["o", [oval("om", 128, 132, 108, 60), oval("paper", 128, 134, 38, 18)]],
  sketch: ["b", [poly("bm", [40, 216], [56, 152], [168, 40], [216, 88], [104, 200]), poly("bl", [140, 68], [168, 40], [216, 88], [188, 116])], { 2: "o" }],
  extrude: ["o", blockFills("o", 48, 140, 128, 72), { 3: "b", 4: "b" }],
  "extrude-cut": ["b", [...blockFills("p", 40, 112, 152, 96), oval("om", 116, 116, 36, 12)], { 4: "o", 5: "o" }],
  revolve: ["o", [square("om", 128, 64, 48, 112)], { 0: "b", 1: "b", 2: "b", 3: "b", 4: "b", 5: "b", 7: "b", 8: "b" }],
  "revolve-cut": ["b", [poly("pm", [128, 48], [192, 48], [192, 96], [160, 112], [128, 112]), poly("pm", [128, 112], [160, 112], [192, 128], [192, 192], [128, 192])], { 7: "o" }],
  fillet: ["b", [square("pm", 24, 64, 112, 144), square("pm", 136, 160, 96, 48), quarter("pm", 136, 160, 96, 270)], { 1: "o", 3: "o", 4: "o" }],
  chamfer: ["b", [poly("pm", [24, 208], [24, 64], [152, 64], [232, 144], [232, 208])], { 1: "o", 2: "o", 3: "o" }],
  hole: ["b", [...blockFills("p", 32, 112, 160, 96), oval("om", 116, 94, 32, 12)], { 3: "o", 4: "o", 5: "o", 6: "o", 7: "o", 8: "o", 9: "o", 10: "o", 11: "o" }],
  "pattern-linear": ["b", [square("om", 32, 88, 48, 48), square("pm", 104, 88, 48, 48), square("pm", 176, 88, 48, 48)], { 0: "o" }],
  "pattern-circular": ["b", [0, 60, 120, 180, 240, 300].map((d) => oval(d ? "pm" : "om", ...arcPoint(128, 128, 84, 84, d - 90), 22, 22)), { 0: "om" }],
  assembly: ["o", [...blockFills("o", 24, 124, 88, 88, 28, -22), ...blockFills("b", 124, 64, 88, 88, 28, -22)], { 3: "b", 4: "b", 5: "b" }],
  "mate-cylindrical": ["b", [square("pm", 96, 40, 64, 176), oval("bl", 128, 40, 32, 16)], { 6: "o", 7: "o" }],
  "mate-planar": ["b", [poly("pm", [24, 184], [88, 120], [232, 120], [168, 184])], { 1: "o", 2: "o", 3: "o", 4: "o" }],
  "mate-ball": ["b", [oval("bm", 128, 88, 48, 48)]],
  mates: ["b", [oval("bl", 92, 128, 64, 64)]],
  "mate-fastened": ["b", [square("bm", 44, 112, 168, 108)]],
  "mate-revolute": ["b", [oval("bm", 128, 128, 40, 40)], { 1: "o", 2: "o" }],
  "mate-slider": ["b", [square("pm", 24, 176, 208, 36), square("bm", 84, 108, 88, 68)], { 2: "o", 3: "o", 4: "o" }],
  "datum-plane": ["b", [poly("pl", [16, 192], [80, 64], [240, 64], [176, 192])]],
  "datum-axis": ["b", [oval("pl", 128, 144, 72, 24)]],
  "datum-point": ["b", []],
  "coordinate-system": ["b", []],
  path: ["b", []],
  sweep: ["o", [oval("om", 64, 176, 32, 48), oval("ol", 192, 72, 48, 32)], { 1: "b" }],
  loft: ["o", [poly("om", [40, 208], [64, 64], [192, 64], [216, 176], [136, 208]), oval("ol", 128, 64, 64, 20)]],
  shell: ["o", [...blockFills("o", 40, 128, 144, 88, 56, -56), poly("paper", [72, 120], [108, 84], [208, 84], [172, 120])]],
  offset: ["o", [square("pm", 96, 104, 64, 64)], { 0: "b" }],
  "mirror-body": ["b", [poly("om", [104, 48], [32, 48], [32, 120], [104, 120]), poly("om", [32, 120], [72, 152], [104, 152], [104, 120]), square("om", 72, 152, 32, 56), poly("pm", [152, 48], [224, 48], [224, 120], [152, 120]), poly("pm", [224, 120], [184, 152], [152, 152], [152, 120]), square("pm", 152, 152, 32, 56)], { 6: "o" }],
  split: ["o", [...blockFills("o", 56, 80, 136, 48, 40, -32), ...blockFills("p", 24, 184, 136, 48, 40, -32)], { 3: "b", 4: "b", 5: "b", 6: "b", 7: "b", 8: "b", 9: "b", 10: "b" }],
  "base-flange": ["o", blockFills("o", 24, 144, 160, 40, 48, -48)],
  "edge-flange": ["o", [square("pm", 32, 176, 144, 32), square("om", 184, 40, 32, 130), quarter("om", 176, 168, 40, 0)]],
  unfold: ["b", [square("pm", 24, 160, 112, 40), square("om", 136, 160, 96, 40)], { 4: "o", 5: "o" }],
  refold: ["b", [square("pm", 24, 160, 112, 40), square("om", 136, 160, 96, 40)], { 4: "o", 5: "o" }],
  form: ["o", []],
  sheet: ["o", [poly("ol", [40, 96], [88, 72], [120, 184], [72, 208]), poly("ol", [88, 72], [136, 88], [168, 200], [120, 184]), poly("ol", [136, 88], [184, 64], [216, 176], [168, 200])]],
  "planar-face": ["o", [oval("ol", 128, 128, 96, 64)]],
  fill: ["o", [poly("ol", [40, 64], [128, 40], [216, 48], [232, 128], [200, 208], [128, 224], [56, 200], [24, 128])]],
  extract: ["b", [...blockFills("p", 40, 160, 128, 56, 48, -40), poly("om", [40, 96], [168, 96], [216, 56], [88, 56])], { 3: "o" }],
  sew: ["b", [square("pm", 24, 72, 88, 128), square("pm", 144, 72, 88, 128)], { 2: "o", 3: "o", 4: "o" }],
  thicken: ["o", [poly("om", [24, 184], [24, 136], [80, 112], [80, 160]), square("om", 80, 112, 96, 48), poly("om", [176, 112], [232, 136], [232, 184], [176, 160])], { 4: "b", 5: "b" }],
  draft: ["b", [poly("pm", [88, 56], [168, 56], [208, 216], [88, 216]), poly("om", [48, 216], [88, 56], [88, 216])]],
  "move-face": ["b", [...blockFills("p", 32, 144, 136, 72, 48, -40), poly("om", [32, 72], [168, 72], [216, 32], [80, 32])], { 3: "o", 4: "o", 5: "o" }],
  "replace-face": ["b", [...blockFills("p", 40, 128, 144, 88, 48, -40)], { 3: "o" }],
  drawing: ["b", [square("paper", 40, 24, 176, 208), square("pm", 72, 64, 104, 88)], { 3: "o" }],
  "delete-face": ["b", blockFills("p", 32, 136, 144, 88, 48, -40), { 4: "o", 5: "o" }],
  "delete-blend": ["b", [square("pm", 24, 64, 208, 144)], { 2: "o", 3: "o" }],
  "resize-blend": ["b", [square("pm", 24, 64, 112, 144), square("pm", 136, 160, 96, 48), quarter("pm", 136, 160, 96, 270)], { 1: "o", 5: "o", 6: "o" }],
  unite: ["o", [oval("om", 96, 128, 72, 72), oval("om", 160, 128, 72, 72)]],
  subtract: ["o", [oval("om", 96, 128, 72, 72), oval("paper", 160, 128, 72, 72)], { 1: "b" }],
  intersect: ["b", [oval("pl", 96, 128, 72, 72), oval("pl", 160, 128, 72, 72), lens("om")]],
  import: ["b", [poly("paper", [52, 24], [156, 24], [208, 76], [208, 232], [52, 232])], { 2: "o", 3: "o" }],
  section: ["b", [...blockFills("p", 32, 88, 136, 128, 56, -52)], { 3: "accent" }],
  explode: ["o", [...cubeFills("o", 76, 176, 60), ...cubeFills("b", 180, 80, 60)], { 3: "b", 4: "b", 5: "b", 6: "text" }],
  measure: ["b", [square("pm", 16, 92, 224, 80)]],
  markup: ["b", [poly("bm", [28, 40], [228, 40], [228, 180], [28, 180]), poly("bm", [68, 180], [120, 180], [68, 228])], { 1: "paper", 2: "paper" }],
  xray: ["b", [...blockFills("p", 24, 88, 160, 144, 48, -48), oval("bm", 104, 160, 36, 36)]],
  "schematic-sheet": ["b", [square("paper", 24, 40, 208, 176), poly("om", [92, 96], [92, 160], [152, 128])], { 2: "o" }],
  board: ["b", [square("pm", 24, 48, 208, 160), square("om", 84, 92, 64, 64)], { 1: "o" }],
  "board-3d": ["b", [poly("bl", [128, 72], [236, 128], [128, 184], [20, 128]), poly("bm", [20, 128], [128, 184], [128, 212], [20, 156]), poly("bd", [128, 184], [236, 128], [236, 156], [128, 212]), ...[["ol", [128, 40], [176, 64], [128, 88], [80, 64]], ["om", [80, 64], [128, 88], [128, 128], [80, 104]], ["od", [128, 88], [176, 64], [176, 104], [128, 128]]].map((a) => poly(...a))], { 3: "o", 4: "o", 5: "o" }],
  "schematic-component": ["o", [square("om", 72, 40, 112, 176)], { 1: "b", 2: "b", 3: "b", 4: "b", 5: "b", 6: "b" }],
  net: ["b", [oval("bl", 40, 208, 20, 20), oval("bl", 128, 208, 20, 20), oval("bl", 216, 72, 20, 20)]],
  footprint: ["o", [60, 128, 196].flatMap((y) => [square("om", 24, y - 18, 60, 36), square("om", 172, y - 18, 60, 36)])],
  track: ["o", [oval("ol", 60, 188, 36, 36)], { 2: "om" }],
  document: ["b", [poly("paper", [52, 24], [156, 24], [208, 76], [208, 232], [52, 232])]],
};

function arcPoint(cx, cy, rx, ry, deg) {
  const t = (deg * Math.PI) / 180;
  return [cx + rx * Math.cos(t), cy + ry * Math.sin(t)];
}

function strokePath(s) {
  const f = (n) => Math.round(n * 100) / 100;
  if (s.l) return "M" + s.l.map(([x, y]) => `${f(x)} ${f(y)}`).join("L");
  if (s.e) {
    const [cx, cy, rx, ry] = s.e;
    return `M${f(cx - rx)} ${f(cy)}a${f(rx)} ${f(ry)} 0 1 0 ${f(2 * rx)} 0a${f(rx)} ${f(ry)} 0 1 0 ${f(-2 * rx)} 0Z`;
  }
  if (s.a) {
    const [cx, cy, rx, ry, a0, a1] = s.a;
    const [x0, y0] = arcPoint(cx, cy, rx, ry, a0);
    const [x1, y1] = arcPoint(cx, cy, rx, ry, a1);
    const large = a1 - a0 > 180 ? 1 : 0;
    return `M${f(x0)} ${f(y0)}A${f(rx)} ${f(ry)} 0 ${large} 1 ${f(x1)} ${f(y1)}`;
  }
  throw new Error("unknown stroke " + JSON.stringify(s));
}

// An inline SVG of a glyph, `px` square: in its colours (the page's
// `--ol` and the rest, which app.css gives each look), or, `flat` or with
// none of its own, an outline in currentColor. High contrast hides the
// fills and draws every line in currentColor (app.css).
function glyphSvg(name, px, flat = false) {
  const g = GLYPHS[name];
  if (!g) throw new Error("no ryucad glyph " + name);
  const own = flat ? undefined : COLOURS[name];
  const [lines, fills, other] = own ? [own[0], own[1], own[2] || {}] : ["", [], {}];
  const css = (c) => (c === "o" || c === "b" ? `var(--icon-${c}-line)` : c ? `var(--icon-${c})` : "currentColor");
  const under = fills
    .map((f) => `<path class="rgf" d="${strokePath(f)}Z" style="fill:${css(f.c)}"/>`)
    .join("");
  const paths = g
    .map((s, i) => {
      const c = css(other[i] || lines);
      const w = (s.w || STROKE) * (own ? 0.8 : 1);
      return s.fill
        ? `<path class="rgd" d="${strokePath(s)}" style="fill:${c}"/>`
        : `<path class="rgl" d="${strokePath(s)}" fill="none" style="stroke:${c}" stroke-width="${w}" stroke-linecap="round" stroke-linejoin="round"/>`;
    })
    .join("");
  return `<svg class="rg" width="${px}" height="${px}" viewBox="0 0 256 256" aria-hidden="true">${under}${paths}</svg>`;
}

// The points of every stroke that are more than 0..256 once half the
// stroke is added: none, or the glyph leaves Phosphor's grid.
function checkGrid() {
  const out = [];
  for (const [name, g] of Object.entries(GLYPHS)) {
    for (const s of g) {
      const half = (s.w || STROKE) / 2;
      let pts = s.l || [];
      if (s.e) { const [cx, cy, rx, ry] = s.e; pts = [[cx - rx, cy - ry], [cx + rx, cy + ry]]; }
      if (s.a) { const [cx, cy, rx, ry, a0, a1] = s.a; pts = []; for (let d = a0; d <= a1; d += 5) pts.push(arcPoint(cx, cy, rx, ry, d)); }
      for (const [x, y] of pts) {
        if (x - half < 0 || y - half < 0 || x + half > 256 || y + half > 256) out.push(`${name} ${Math.round(x)},${Math.round(y)}`);
      }
    }
  }
  return out;
}
