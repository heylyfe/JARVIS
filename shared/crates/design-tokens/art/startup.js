// Original drawings for the Dream and Cat startups. Runs in a browser page:
// startup-build.js opens it, draws, and turns the result into the .txt files.
// All coordinates are in a picture 1024 high; the middle is x = 0.
const TAU = Math.PI * 2;
const mix = (a, b, t) => a + (b - a) * t;
const clamp = (x, a = 0, b = 1) => Math.min(b, Math.max(a, x));
const ease = (a, b, x) => { const t = clamp((x - a) / (b - a)); return t * t * (3 - 2 * t); };
const blend = (a, b, t) => a.map((v, i) => mix(v, b[i], clamp(t)));
const css = (c, k = 1, a = 1) => `rgba(${c.map(v => Math.round(clamp(v * k, 0, 255))).join()},${a})`;
/** A colour in the shade turns warmer, not grey. */
const warm = (c, k) => css([c[0] * k, c[1] * k ** 1.18, c[2] * k ** 1.42]);
/** Always the same "random" numbers, so a drawing can be made again. */
const dice = seed => () => {
  seed = (seed + 0x6D2B79F5) | 0;
  let t = Math.imul(seed ^ (seed >>> 15), 1 | seed);
  t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t;
  return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
};

// ---------------------------------------------------------------- the cat
const GINGER = [226, 128, 58], DARK = [142, 62, 22], CREAM = [255, 236, 208], PINK = [246, 124, 132];
const EYE = [140, 226, 176];

/** pose: yaw, pitch (radians), open (0 shut, 1 wide), pupil (0 slit, 1 round), ear (0 up, 1 turned).
 *  only = 'eyes' draws just what shines in the dark. */
function cat(g, pose, only) {
  const { yaw = 0, pitch = 0, open = 1, pupil = .5, ear = 0 } = pose;
  const cx = 0, cy = 520, RX = 372, RY = 318;
  // The face is a rounded mask: a flat drawing with a depth, then turned.
  const depth = (u, v) => {
    const r = (u / RX) ** 2 + (v / RY) ** 2;
    const muzzle = 95 * Math.exp(-((u / 120) ** 2 + ((v - 130) / 100) ** 2));
    return 250 * Math.sqrt(Math.max(0, 1 - r)) + muzzle;
  };
  const turn = (u, v, z = depth(u, v)) => [
    cx + u * Math.cos(yaw) + z * Math.sin(yaw),
    cy + v * Math.cos(pitch) + z * Math.sin(pitch),
  ];
  const path = (pts, close = true) => {
    g.beginPath();
    pts.forEach(([x, y], i) => (i ? g.lineTo(x, y) : g.moveTo(x, y)));
    if (close) g.closePath();
  };
  const light = (u, v) => {
    const e = 6, dx = (depth(u + e, v) - depth(u - e, v)) / 12, dy = (depth(u, v + e) - depth(u, v - e)) / 12;
    const l = Math.hypot(dx, dy, 1), n = [-dx / l, -dy / l, 1 / l];
    return .44 + .72 * Math.max(0, n[0] * -.5 + n[1] * -.55 + n[2] * .67);
  };
  const random = dice(7);
  /** One lock of fur, thick at the root and thin at the tip. */
  const lock = (x, y, a, len, wide, colour) => {
    const [dx, dy] = [Math.cos(a), Math.sin(a)], bend = (random() - .5) * len * .35;
    g.fillStyle = colour;
    g.beginPath();
    g.moveTo(x - dy * wide, y + dx * wide);
    g.quadraticCurveTo(x + dx * len * .5 - dy * (wide + bend), y + dy * len * .5 + dx * (wide + bend), x + dx * len, y + dy * len);
    g.quadraticCurveTo(x + dx * len * .5 + dy * (wide - bend), y + dy * len * .5 - dx * (wide - bend), x + dy * wide, y - dx * wide);
    g.fill();
  };

  if (!only) {
    // Chest: long locks hanging from the neck, cream in the middle.
    const chest = [];
    for (let i = 0; i < 2600; i++) chest.push([(random() - .5) * 2, random()]);
    chest.sort((a, b) => a[1] - b[1]);
    for (const [s, t] of chest.reverse()) {
      const half = mix(250, 400, Math.sqrt(t)), x = s * half + yaw * 60, y = mix(700, 1090, t);
      const bib = Math.exp(-((s / .5) ** 2));
      let c = blend(Math.sin(y * .045 + Math.abs(s) * 5) > .35 ? DARK : GINGER, CREAM, bib * 1.15);
      const k = (.95 - .42 * s - .25 * s * s) * (1 - .7 * t * t) * (.55 + .45 * ease(760, 860, y + 60 * Math.abs(s))) * mix(.72, 1.12, random());
      lock(x, y, Math.PI / 2 + s * .55 + (random() - .5) * .3, mix(60, 110, random()), 8, warm(c, k));
    }
    // Ears, behind the face.
    for (const side of [-1, 1]) {
      const flick = side > 0 ? ear : 0;
      const base = [[side * 338, -150], [side * 84, -270]];
      const tip = [side * (300 + 80 * flick), -462 + 90 * flick];
      const at = (a, b) => { // a along the base, b towards the tip
        const x = mix(base[0][0], base[1][0], a), y = mix(base[0][1], base[1][1], a);
        const bow = Math.sin(Math.PI * b) * 60 * (a - .5) * -2 * side;
        return turn(mix(x, tip[0], b) + bow, mix(y, tip[1], b), 60 - 60 * b);
      };
      const edge = [];
      for (let i = 0; i <= 20; i++) edge.push(at(0, i / 20));
      for (let i = 20; i >= 0; i--) edge.push(at(1, i / 20));
      path(edge);
      g.fillStyle = css(DARK, side < 0 ? .9 : .6);
      g.fill();
      const lit = side < 0 ? 1.08 : .8;
      for (let i = 0; i < 900; i++) {
        const b = 1 - i / 900, a = random();
        const rim = Math.min(a, 1 - a) * (1 - b * .2);
        const [x, y] = at(a, b * .96);
        const inside = rim > .17 && b < .8;
        const c = inside ? blend([150, 66, 62], PINK, .25 + .5 * b) : blend(GINGER, DARK, b > .82 ? .75 : .12);
        const [tx, ty] = at(.5, 1);
        lock(x, y, Math.atan2(ty - y, tx - x) + (random() - .5) * .5, inside ? 26 : 34, 6, warm(c, lit * mix(.72, 1.15, random()) * (inside ? .85 : 1)));
      }
      // Pale tufts growing out of the ear.
      for (let i = 0; i < 70; i++) {
        const [x, y] = at(.86 - .5 * random(), .05 + .3 * random());
        lock(x, y, -Math.PI / 2 - side * mix(-.15, .75, random()), mix(60, 130, random()), 4.5, warm(CREAM, lit * mix(.6, .95, random())));
      }
    }
    // Skin under the fur, so no gap shows, then the fur from the outside in:
    // it grows away from the nose.
    g.fillStyle = css(GINGER, .8);
    g.beginPath();
    g.ellipse(...turn(0, 0, 60), RX * .9, RY * .9, 0, 0, TAU);
    g.fill();
    const fur = [];
    while (fur.length < 9000) {
      const a = random() * TAU, r = Math.sqrt(random());
      const cheek = 1 + .1 * Math.max(0, Math.sin(a)) * Math.abs(Math.cos(a));
      fur.push([Math.cos(a) * r * RX * .97 * cheek, Math.sin(a) * r * RY * .97, r]);
    }
    fur.sort((a, b) => b[2] - a[2]);
    for (const [u, v, r] of fur) {
      const x = Math.abs(u);
      // Markings: the tabby M on the forehead, bars on the cheeks.
      const brow = ease(-70, -130, v) * ease(250, 200, x) * ease(.1, .5, Math.cos(x * .062 - (v + 120) * .006 * Math.sign(1)));
      const bars = ease(190, 235, x) * ease(-150, -90, v) * ease(.05, .5, Math.sin(v * .058 + x * .012 + 1.2));
      const corner = Math.exp(-(((v + 5 - (x - 215) * -.12) / 15) ** 2)) * ease(205, 235, x);
      const nose = Math.exp(-((x / 34) ** 2)) * ease(120, 20, v) * ease(-150, -60, v);
      const muzzle = Math.exp(-(((x - 58) / 92) ** 4 + ((v - 150) / 78) ** 4)) + Math.exp(-((x / 95) ** 4 + ((v - 235) / 70) ** 4));
      const lids = Math.exp(-(((x - 142) / 105) ** 4 + ((v + 20) / 92) ** 4)) * .75;
      let c = blend(GINGER, DARK, Math.max(brow, bars, corner) * .95);
      c = blend(c, [244, 160, 92], nose * .7);
      c = blend(c, CREAM, Math.max(muzzle, lids));
      const k = light(u, v) * mix(.8, 1.16, random()) * (1 - .3 * ease(.86, 1, r));
      const [px, py] = turn(u, v), [qx, qy] = turn(u * 1.06, v * 1.06 + (v > 60 ? 3 : -3));
      lock(px, py, Math.atan2(qy - py, qx - px) + (random() - .5) * .5, mix(18, 30, r) + 26 * ease(.75, 1, r) * random(), mix(3.5, 7, r), warm(c, k));
    }
  }

  // Eyes.
  for (const side of [-1, 1]) {
    const ex = side * 146, ey = -28, w = 88, h = 74;
    const lid = (t, up, grow = 0) => { // t from the inner corner to the outer one
      const s = Math.sin(Math.PI * clamp(t)) ** .72;
      const x = side * mix(-w - grow, w + grow, t), slant = -22 * (t - .5);
      const o = up ? -h * open : h * mix(.12, .82, open);
      return turn(ex + x, ey + slant + s * (o + (up ? -grow : grow)) + (1 - open) * 22, 215 - Math.abs(x) * .35);
    };
    const shape = grow => {
      const pts = [];
      for (let i = 0; i <= 24; i++) pts.push(lid(i / 24, true, grow));
      for (let i = 24; i >= 0; i--) pts.push(lid(i / 24, false, grow));
      return pts;
    };
    if (!only) {
      path(shape(15));
      g.fillStyle = css([44, 18, 14]);
      g.fill();
    }
    if (open < .08) continue;
    g.save();
    path(shape(0));
    g.clip();
    const [ix, iy] = turn(ex + yaw * 60, ey + 4 + pitch * 50, 215);
    const iris = g.createRadialGradient(ix, iy + 14, 8, ix, iy, 92);
    iris.addColorStop(0, css([236, 244, 150]));
    iris.addColorStop(.45, css(EYE));
    iris.addColorStop(.85, css([48, 138, 112]));
    iris.addColorStop(1, css([12, 48, 46]));
    g.fillStyle = iris;
    g.fillRect(ix - 130, iy - 110, 260, 220);
    for (let i = 0; i < 60; i++) { // threads in the iris
      const a = i / 60 * TAU;
      g.strokeStyle = css(i % 2 ? [220, 255, 200] : [40, 120, 100], 1, .28);
      g.lineWidth = 3;
      g.beginPath();
      g.moveTo(ix + 26 * Math.cos(a), iy + 30 * Math.sin(a));
      g.lineTo(ix + 82 * Math.cos(a), iy + 76 * Math.sin(a));
      g.stroke();
    }
    g.fillStyle = '#04080a';
    g.beginPath();
    g.ellipse(ix, iy, mix(11, 54, pupil), mix(68, 60, pupil), 0, 0, TAU);
    g.fill();
    // The upper lid's shadow, then the window's light.
    const shade = g.createLinearGradient(0, iy - 80, 0, iy - 10);
    shade.addColorStop(0, 'rgba(0,16,18,.75)');
    shade.addColorStop(1, 'rgba(0,16,18,0)');
    g.fillStyle = shade;
    g.fillRect(ix - 130, iy - 110, 260, 110);
    g.fillStyle = '#fff';
    g.beginPath();
    g.ellipse(ix - 30, iy - 30, 17, 15, 0, 0, TAU);
    g.fill();
    g.restore();
  }
  if (only) return;

  // Nose, mouth and chin.
  const p = (u, v) => turn(u, v);
  path([p(-60, 72), p(-32, 56), p(32, 56), p(60, 72), p(38, 104), p(0, 126), p(-38, 104)]);
  g.fillStyle = css(PINK, .98);
  g.fill();
  path([p(-44, 74), p(-26, 64), p(22, 64), p(4, 80)]);
  g.fillStyle = css([255, 196, 190]);
  g.fill();
  g.strokeStyle = css([70, 26, 24]);
  g.lineCap = 'round';
  g.lineWidth = 11;
  const smile = side => {
    const pts = [p(0, 122), p(0, 152)];
    for (let i = 1; i <= 10; i++) pts.push(p(side * i * 9.5, 152 + Math.sin(i / 10 * Math.PI * .8) * 34));
    path(pts, false);
    g.stroke();
  };
  smile(-1), smile(1);
  for (const side of [-1, 1]) for (let i = 0; i < 7; i++) { // whisker roots
    const [x, y] = p(side * (62 + (i % 4) * 24), 118 + Math.floor(i / 4) * 24 + (i % 4) * 3);
    g.fillStyle = css(DARK, .8);
    g.beginPath();
    g.arc(x, y, 5, 0, TAU);
    g.fill();
  }
  // The long whiskers are lines, so the program draws them itself.
}

// ------------------------------------------------------------- the night sky
const NIGHT = [8, 14, 64], COBALT = [24, 69, 245], SKY = [166, 201, 245], PAPER = [245, 245, 242];

/** Smooth noise in 0..1, wrapping every `wrap` steps along x. */
const field = (seed, wrap) => {
  const at = (x, y) => dice(seed + ((x % wrap + wrap) % wrap) * 7919 + y * 104729)();
  const one = (x, y) => {
    const [i, j] = [Math.floor(x), Math.floor(y)], [a, b] = [ease(0, 1, x - i), ease(0, 1, y - j)];
    return mix(mix(at(i, j), at(i + 1, j), a), mix(at(i, j + 1), at(i + 1, j + 1), a), b);
  };
  return (x, y) => (one(x, y) * 8 + one(x * 2, y * 2) * 4 + one(x * 4, y * 4) * 2 + one(x * 8, y * 8)) / 15;
};

/** The whole moon, evenly lit, 1024 across. The program adds the phase. */
function moon(g) {
  const R = 500, random = dice(21), noise = field(5, 1 << 20);
  const craters = [];
  for (let i = 0; i < 55; i++) {
    const a = random() * TAU, r = Math.sqrt(random()) * .95, size = i < 7 ? mix(.13, .21, random()) : mix(.04, .1, random() ** 2);
    craters.push([Math.cos(a) * r, Math.sin(a) * r, size]);
  }
  const height = (x, y) => {
    let h = noise(x * 5 + 40, y * 5 + 40) * .05;
    for (const [a, b, s] of craters) {
      const z = Math.sqrt(Math.max(.1, 1 - a * a - b * b));
      const d = Math.hypot(x - a, y - b) / s / mix(1, z, .5);
      if (d < 1.5) h += s * (d < 1 ? .34 * (d * d - 1) + .12 : .12 * (1 - ease(1, 1.5, d)));
    }
    return h;
  };
  const picture = g.createImageData(1024, 1024);
  for (let py = 0; py < 1024; py++) for (let px = 0; px < 1024; px++) {
    const x = (px - 512) / R, y = (py - 512) / R, r = Math.hypot(x, y);
    if (r > 1) continue;
    const e = .012, h = height(x, y);
    const slope = (height(x + e, y) - h) * .9 + (height(x, y + e) - h) * .45;
    const seas = ease(.5, .6, noise(x * 1.7 + 9, y * 1.7 + 3.4));
    const l = clamp(.8 - seas * .36 + (slope / e) * .62 + (noise(x * 9 + 70, y * 9 + 70) - .5) * .22 - .22 * r ** 6);
    const c = l < .45 ? blend(NIGHT, COBALT, l / .45) : l < .75 ? blend(COBALT, SKY, (l - .45) / .3) : blend(SKY, PAPER, (l - .75) / .25);
    picture.data.set([...c, 255], (py * 1024 + px) * 4);
  }
  g.putImageData(picture, 0, 0);
}

/** A bank of curling clouds, `w` wide and joined at its ends. */
function clouds(g, w, h, near) {
  const random = dice(near ? 3 : 11);
  const tone = near ? [[20, 46, 172], [226, 238, 254]] : [[7, 15, 74], [44, 84, 214]];
  const puffs = [];
  const n = near ? 7 : 6;
  for (let row = 0; row < 2; row++) for (let i = 0; i < n; i++) {
    const crest = .5 + .5 * Math.sin((i + .5) / n * TAU * 2 + (near ? 0 : 2.4));
    puffs.push([(i + .5 * (row % 2) + (random() - .5) * .5) / n * w, h * mix(.72, .48, crest) + row * h * .3, h * mix(.36, .5, random()) * (.72 + .28 * crest), random() < .5 ? -1 : 1]);
  }
  for (const [x0, y, r, way] of puffs) for (const x of [x0 - w, x0, x0 + w]) {
    const fill = g.createRadialGradient(x - r * .35, y - r * .5, r * .1, x, y, r);
    fill.addColorStop(0, css(blend(tone[0], tone[1], .5)));
    fill.addColorStop(1, css(tone[0]));
    g.fillStyle = fill;
    g.beginPath();
    g.arc(x, y, r, 0, TAU);
    g.fill();
    // The curl: one line that winds in from the rim.
    g.strokeStyle = css(tone[1]);
    g.lineCap = 'round';
    g.lineWidth = h * .055;
    g.beginPath();
    for (let i = 0; i <= 60; i++) {
      const t = i / 60, a = -Math.PI * .5 + way * (t * TAU * 1.35 - 1.5), q = r * mix(.95, .16, t);
      g[i ? 'lineTo' : 'moveTo'](x + q * Math.cos(a), y + q * Math.sin(a));
    }
    g.stroke();
  }
}

// ------------------------------------------------- what startup-build.js makes
/** Columns and rows of letters, and one drawing per frame. A letter covers
 *  8 x 16 of the drawing, and Grainrad takes at most 213 columns. The cat's order is known to src/ui/startup.rs. */
const TURNS = [...Array(11).keys()].map(i => ({ yaw: (i - 5) * .06, pitch: .012 * Math.abs(i - 5) }));
const ART = {
  cat: {
    size: [128, 64], middle: 512, eyes: true,
    frames: [
      ...TURNS,                                             // 0 to 10, 5 looks ahead
      { ...TURNS[0], ear: .5 }, { ...TURNS[0], ear: 1 },    // 11, 12
      { pupil: .95 },                                       // 13, in the dark
      { open: .72 }, { open: .4 }, { open: .15 }, { open: 0 }, // 14 to 17, a blink
    ].map(pose => (g, only) => cat(g, pose, only)),
  },
  moon: { size: [128, 64], middle: 0, frames: [moon] },
  clouds: { size: [208, 24], middle: 0, frames: [g => clouds(g, 1664, 384, false), g => clouds(g, 1664, 384, true)] },
};
