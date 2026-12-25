// Draws startup.js and turns it into letters with Grainrad (grainrad.com, in
// the browser, ASCII, scale 2, standard characters, export Text), then writes
// startup-<name>.txt: the colours, then per frame its letters and its colours.
// Run: node startup-build.js [name...]   (needs Playwright's Chromium)
const { chromium } = require('playwright');
const fs = require('fs'), path = require('path');

const FIRST = 48; // '0': the letter for colour 0
const COLOURS = 60, EYES = 14; // the eyes' colours come last

/** Few colours that stand for many (k-means, always the same result). */
function palette(all, n) {
  const seen = [...new Map(all.map(c => [c.map(v => v >> 3).join(), c])).values()];
  const light = c => c[0] * 3 + c[1] * 6 + c[2];
  seen.sort((a, b) => light(a) - light(b));
  let mid = Array.from({ length: Math.min(n, seen.length) }, (_, i) => seen[Math.floor((i + .5) * seen.length / Math.min(n, seen.length))]);
  for (let round = 0; round < 12; round++) {
    const sum = mid.map(() => [0, 0, 0, 0]);
    for (const c of seen) { const s = sum[near(mid, c)]; s[0] += c[0]; s[1] += c[1]; s[2] += c[2]; s[3]++; }
    mid = mid.map((c, i) => (sum[i][3] ? sum[i].slice(0, 3).map(v => Math.round(v / sum[i][3])) : c));
  }
  return mid;
}
const near = (list, c) => {
  let best = 0, least = Infinity;
  list.forEach((p, i) => {
    const d = (p[0] - c[0]) ** 2 + (p[1] - c[1]) ** 2 + (p[2] - c[2]) ** 2;
    if (d < least) least = d, best = i;
  });
  return best;
};

(async () => {
  const browser = await chromium.launch({ args: ['--enable-unsafe-webgpu', '--use-webgpu-adapter=swiftshader', '--enable-features=Vulkan', '--ignore-gpu-blocklist'] });
  const desk = await browser.newPage();
  await desk.addScriptTag({ path: path.join(__dirname, 'startup.js') });
  const art = await desk.evaluate(() => Object.fromEntries(Object.entries(ART).map(([k, a]) => [k, { size: a.size, eyes: !!a.eyes, frames: a.frames.length }])));

  const grainrad = await browser.newPage({ viewport: { width: 1500, height: 1000 } });
  await grainrad.goto('https://grainrad.com/', { waitUntil: 'domcontentloaded' });
  await grainrad.waitForTimeout(5000);
  const letters = async (png, [w, h]) => {
    await grainrad.setInputFiles('input[type=file]', { name: 'drawing.png', mimeType: 'image/png', buffer: png });
    await grainrad.waitForTimeout(2500);
    await grainrad.getByRole('button', { name: /^Text\s*\.txt/ }).click();
    const [file] = await Promise.all([grainrad.waitForEvent('download'), grainrad.getByRole('button', { name: /^Export Text/i }).click()]);
    const rows = fs.readFileSync(await file.path(), 'utf8').replace(/\r/g, '').split('\n').slice(0, h);
    if (rows.length !== h || rows.some(r => r.length > w)) throw new Error(`Grainrad gave ${rows[0].length} x ${rows.length}, not ${w} x ${h}`);
    return rows.map(r => r.padEnd(w));
  };

  const wanted = process.argv.slice(2);
  for (const [name, { size: [w, h], eyes, frames }] of Object.entries(art)) {
    if (wanted.length && !wanted.includes(name)) continue;
    const made = [];
    for (let i = 0; i < frames; i++) {
      const drawn = await desk.evaluate(([name, i, w, h]) => {
        const { frames, middle } = ART[name];
        const sheet = (width, height) => {
          const c = document.createElement('canvas');
          c.width = width, c.height = height;
          const g = c.getContext('2d', { willReadFrequently: true });
          g.imageSmoothingQuality = 'high';
          g.fillRect(0, 0, width, height);
          return [c, g];
        };
        const draw = only => {
          const [c, g] = sheet(w * 8, h * 16);
          g.translate(middle, 0);
          frames[i](g, only);
          return c;
        };
        const whole = draw();
        // Grainrad's letters are 9.6 x 16 pixels at scale 2.
        const [wide, q] = sheet(Math.ceil(w * 9.6), h * 16);
        q.drawImage(whole, 0, 0, w * 9.6, h * 16);
        const cells = c => { // each cell's middle colour
          const d = c.getContext('2d').getImageData(0, 0, w * 8, h * 16).data, out = [];
          for (let y = 0; y < h; y++) for (let x = 0; x < w; x++) {
            const s = [0, 0, 0];
            for (let j = 0; j < 16; j++) for (let k = 0; k < 8; k++) for (let n = 0; n < 3; n++) s[n] += d[((y * 16 + j) * w * 8 + x * 8 + k) * 4 + n];
            out.push(s.map(v => Math.round(v / 128)));
          }
          return out;
        };
        return { png: wide.toDataURL('image/png').split(',')[1], colours: cells(whole), eyes: ART[name].eyes ? cells(draw('eyes')).map(c => c[0] + c[1] + c[2] > 60) : null };
      }, [name, i, w, h]);
      made.push({ ...drawn, letters: await letters(Buffer.from(drawn.png, 'base64'), [w, h]) });
      console.log(name, i + 1, 'of', frames);
    }
    const pick = eye => made.flatMap(m => m.colours.filter((c, n) => !!(m.eyes && m.eyes[n]) === eye && c[0] + c[1] + c[2] > 20));
    const [body, shine] = [palette(pick(false), COLOURS), eyes ? palette(pick(true), EYES) : []];
    const lines = [[...body, ...shine].map(c => c.map(v => v.toString(16).padStart(2, '0')).join('')).join(' ')];
    for (const m of made) {
      const ink = [], tint = [];
      for (let y = 0; y < h; y++) {
        let a = '', b = '';
        for (let x = 0; x < w; x++) {
          const n = y * w + x, c = m.colours[n], eye = m.eyes && m.eyes[n];
          const empty = !eye && c[0] + c[1] + c[2] <= 20;
          const l = m.letters[y][x];
          a += empty ? ' ' : l === ' ' ? '.' : l;
          b += empty ? ' ' : String.fromCharCode(FIRST + (eye ? COLOURS + near(shine, c) : near(body, c)));
        }
        ink.push(a.trimEnd()), tint.push(b.trimEnd());
      }
      lines.push('~', ...ink, ...tint);
    }
    fs.writeFileSync(path.join(__dirname, `startup-${name}.txt`), lines.join('\n') + '\n');
  }
  await browser.close();
})();
