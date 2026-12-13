// Crownkit site: an original pixel-art dusk scene drawn into a small
// buffer and scaled up by a whole number. Every pixel is a palette colour;
// no gradients, no smoothing. Layers pan sideways on their own and with
// page scroll, at different speeds. A lake below mirrors the scene with a
// per-row ripple.
(() => {
  "use strict";
  const canvas = document.getElementById("scene");
  if (!canvas) return;
  const ctx = canvas.getContext("2d", { alpha: false });
  const reduce = matchMedia("(prefers-reduced-motion: reduce)");

  // Palette (dusk). Shared with style.css.
  const hex = (h) => {
    const n = parseInt(h.slice(1), 16);
    // ImageData is RGBA in memory; Uint32 on little-endian is ABGR.
    return (0xff << 24) | ((n & 0xff) << 16) | (n & 0xff00) | (n >> 16);
  };
  const P = {
    sky: ["#140f26", "#1d1636", "#2b1d48", "#43275a", "#633062", "#8c3f62", "#b8535e", "#de7458", "#f29d5e", "#f8c674"].map(hex),
    star: hex("#f3e3c8"), starDim: hex("#8f7fa8"),
    sun: hex("#ffe3a0"), sunRim: hex("#f8c674"),
    hillFar: hex("#6e3561"), hillFar2: hex("#7d3c63"),
    hillMid: hex("#4a2552"),
    forest: hex("#2f1a3f"),
    wall: hex("#1f1330"), wallLit: hex("#3a1f3c"),
    ground: hex("#120a1a"), grass: hex("#26142e"),
    fire1: hex("#fff0b0"), fire2: hex("#ffb347"), fire3: hex("#e8582c"),
    glow1: hex("#6a2f3e"), glow2: hex("#8a3f42"),
    lantern: hex("#ffd27a"),
    water: [hex("#1a0f24"), hex("#22132e"), hex("#2b1838")],
    glint: hex("#f29d5e"), glint2: hex("#8c3f62"),
  };

  let W = 0, H = 0, scale = 1, horizon = 0, buf, img, u32;
  let scrollPx = 0;

  // Small deterministic hash for world features.
  const hash = (n) => {
    n = (n ^ 61) ^ (n >>> 16); n = Math.imul(n, 9); n ^= n >>> 4;
    n = Math.imul(n, 0x27d4eb2d); n ^= n >>> 15; return (n >>> 0) / 4294967296;
  };
  // 4x4 Bayer matrix for dithered band edges and glow.
  const BAYER = [0, 8, 2, 10, 12, 4, 14, 6, 3, 11, 1, 9, 15, 7, 13, 5];
  const dith = (x, y, f) => BAYER[(y & 3) * 4 + (x & 3)] < f * 16;

  function resize() {
    const dpr = window.devicePixelRatio || 1;
    const box = canvas.parentElement;
    const vw = box.clientWidth || window.innerWidth, vh = box.clientHeight || window.innerHeight;
    // Whole device pixels per scene pixel; tall phones get bigger pixels.
    const devW = vw * dpr, devH = vh * dpr;
    const fit = Math.min(devW / 300, devH / 190);
    scale = Math.max(2, Math.round((fit + devH / 190) / 2 - 0.25));
    if (scale > fit * 1.6) scale = Math.max(2, Math.floor(fit * 1.6));
    W = Math.ceil(devW / scale) + 1;
    H = Math.ceil(devH / scale) + 1;
    canvas.width = W; canvas.height = H;
    canvas.style.width = (W * scale) / dpr + "px";
    canvas.style.height = (H * scale) / dpr + "px";
    horizon = Math.round(H * (H > W * 1.3 ? 0.74 : 0.62));
    img = ctx.createImageData(W, H);
    buf = img.data.buffer;
    u32 = new Uint32Array(buf);
  }

  const put = (x, y, c) => { if (x >= 0 && x < W && y >= 0 && y < horizon) u32[y * W + x] = c; };
  const vline = (x, y0, y1, c) => {
    if (x < 0 || x >= W) return;
    y0 = Math.max(0, y0); y1 = Math.min(horizon - 1, y1);
    for (let y = y0; y <= y1; y++) u32[y * W + x] = c;
  };

  function drawSky(t) {
    const bands = P.sky.length;
    for (let y = 0; y < horizon; y++) {
      const f = (y / horizon) * (bands - 1);
      const i = Math.floor(f), frac = f - i;
      // Dither only in the lower quarter of each band, so bands stay flat.
      const edge = frac > 0.75 ? (frac - 0.75) * 4 : 0;
      for (let x = 0; x < W; x++) {
        const c = edge && dith(x, y, edge) ? P.sky[Math.min(i + 1, bands - 1)] : P.sky[i];
        u32[y * W + x] = c;
      }
    }
    // Stars in the upper sky, fixed to the far layer.
    const off = Math.floor(camX(0.02));
    for (let x = 0; x < W; x++) {
      const wx = x + off;
      const h = hash(wx * 7 + 3);
      if (h < 0.05) {
        const y = Math.floor(hash(wx * 13 + 1) * horizon * 0.4);
        const tw = hash(wx + Math.floor(t * 1.5)) < 0.12;
        put(x, y, tw ? P.starDim : (h < 0.012 ? P.star : P.starDim));
      }
    }
    // Setting sun: a banded disc sitting on the far hills.
    const sx = Math.round(W * 0.8), sy = horizon - 44, r = 15;
    for (let dy = -r; dy <= r; dy++) {
      const w = Math.floor(Math.sqrt(r * r - dy * dy));
      const band = dy > 3 && (dy % 3 === 0); // horizontal cut lines
      for (let dx = -w; dx <= w; dx++) {
        if (band) continue;
        put(sx + dx, sy + dy, Math.abs(dx) >= w - 1 || dy <= -r + 1 ? P.sunRim : P.sun);
      }
    }
  }

  function camX(f) {
    return (time * 9 + scrollPx * 0.35) * f;
  }

  function hills(f, base, amp, freq, colA, colB, seed) {
    const off = Math.floor(camX(f));
    for (let x = 0; x < W; x++) {
      const wx = x + off;
      const h = Math.sin(wx * freq + seed) * amp + Math.sin(wx * freq * 2.3 + seed * 2) * amp * 0.45 + Math.sin(wx * freq * 5.1) * amp * 0.12;
      const top = Math.round(horizon - base - h);
      // Stepped ridge: snap to 2-pixel steps for a hand-placed look.
      vline(x, top - (top & 1), horizon - 1, colA);
      if (colB && (wx % 23 === 0 || hash(wx * 5 + seed) < 0.02)) put(x, top - (top & 1) + 3, colB);
    }
  }

  function forest(f, base, col) {
    const off = Math.floor(camX(f));
    const cell = 7;
    for (let x = 0; x < W; x++) {
      const wx = x + off;
      let top = horizon - base;
      const c0 = Math.floor(wx / cell);
      for (let c = c0 - 2; c <= c0 + 2; c++) {
        const hc = hash(c * 31 + 7);
        if (hc < 0.25) continue; // gaps
        const cx = c * cell + Math.floor(hash(c * 17) * cell);
        const ph = 12 + Math.floor(hash(c * 11 + 5) * 20);
        const d = Math.abs(wx - cx);
        // Pine: a stepped triangle, 1 pixel wider every 2 rows.
        const t = horizon - base - ph + d * 2 + ((d & 1) ? 1 : 0);
        if (d <= Math.floor(ph / 2.6) && t < top) top = t;
      }
      vline(x, top, horizon - 1, col);
    }
  }

  // The wall: sections with crenellations and towers, a campfire in each gap.
  const SEG = 150;
  let fires = [];
  function wall(f, t) {
    const off = Math.floor(camX(f));
    fires = [];
    const ground = horizon - 6;
    for (let x = 0; x < W; x++) {
      const wx = x + off;
      const s = Math.floor(wx / SEG), p = ((wx % SEG) + SEG) % SEG;
      const len = 96 + Math.floor(hash(s * 3 + 1) * 30);
      if (p < len) {
        let top = ground - 18;
        if (p < 7 || p > len - 8) top = ground - 28; // towers
        if (((p < 7 || p > len - 8) ? p : p) % 4 < 2) top -= 2; // crenels
        vline(x, top, ground, P.wall);
        // Lit stones near the fire end.
        if (p > len - 30 && (p * 7 + top) % 5 === 0) put(x, ground - 5 - (p % 7), P.wallLit);
      }
      if (p === len + 20) fires.push(x);
    }
    for (const fx of fires) drawFire(fx, ground, t);
  }

  function drawFire(fx, ground, t) {
    const frame = Math.floor(t * 8) % 3;
    // Dithered glow: two rings, checker patterns, no gradient.
    for (let dy = -14; dy <= 2; dy++) for (let dx = -18; dx <= 18; dx++) {
      const d = Math.sqrt(dx * dx + dy * dy * 2);
      const x = fx + dx, y = ground + dy;
      if (d < 10 && dith(x, y, 0.5)) put(x, y, P.glow2);
      else if (d < 17 && dith(x, y, 0.25)) put(x, y, P.glow1);
    }
    // Logs.
    for (let dx = -3; dx <= 3; dx++) put(fx + dx, ground, P.wall);
    // Flames: three hand-drawn frames.
    const F = [
      ["..1..", ".121.", ".232.", "23332"],
      [".1...", ".12..", "1232.", "23332"],
      ["...1.", "..21.", ".2321", "23332"],
    ][frame];
    const cols = { 1: P.fire1, 2: P.fire2, 3: P.fire3 };
    for (let r = 0; r < 4; r++) for (let c = 0; c < 5; c++) {
      const ch = F[r][c];
      if (ch !== ".") put(fx - 2 + c, ground - 4 + r, cols[ch]);
    }
    // Sparks.
    for (let i = 0; i < 3; i++) {
      const life = (t * 0.9 + i / 3) % 1;
      const sx = fx + Math.round(Math.sin((t + i) * 3) * 2);
      const sy = ground - 6 - Math.floor(life * 14);
      if (life < 0.8) put(sx, sy, life < 0.4 ? P.fire2 : P.fire3);
    }
  }

  function groundStrip() {
    const off = Math.floor(camX(1));
    for (let x = 0; x < W; x++) {
      const wx = x + off;
      vline(x, horizon - 5, horizon - 1, P.ground);
      const g = hash(wx * 3 + 11);
      if (g < 0.3) put(x, horizon - 6, P.grass);
      if (g < 0.08) put(x, horizon - 7, P.grass);
    }
  }

  // A lone rider with a lantern, our own little sprite (12x10), 4 walk frames.
  const RIDER_BODY = [
    "....LL......",
    "....kk......",
    "...kkkk.....",
    "...kkkk.....",
    ".k.kkk......",
    "kkkkkkkkkk..",
    ".kkkkkkkkkkk",
    "..kkkkkkk.kk",
  ];
  const LEGS = [
    ["..k..k.k..k.", ".k...k..k.k."],
    ["...k.k..kk..", "...k.k..k.k."],
    ["..k..k.k..k.", "..k.k...k..k"],
    ["...kk...k.k.", "...k.k..k.k."],
  ];
  function rider(t) {
    const x0 = Math.round(W * 0.62), y0 = horizon - 5 - 10;
    const frame = reduce.matches ? 0 : Math.floor(t * 6) % 4;
    const bob = frame % 2;
    const rows = RIDER_BODY.concat(LEGS[frame]);
    for (let r = 0; r < rows.length; r++) for (let c = 0; c < 12; c++) {
      const ch = rows[r][c];
      if (ch === ".") continue;
      const y = y0 + r + (r < 8 ? bob : 0);
      put(x0 + c, y, ch === "L" ? P.lantern : P.ground);
    }
    // Lantern halo, dithered.
    for (let dy = -3; dy <= 3; dy++) for (let dx = -3; dx <= 3; dx++) {
      const x = x0 + 4 + dx, y = y0 + bob + dy;
      if (dx * dx + dy * dy <= 9 && dith(x, y, 0.3) && u32[y * W + x] !== P.ground && u32[y * W + x] !== P.lantern) put(x, y, P.glow2);
    }
  }

  function lake(t) {
    const rows = H - horizon;
    for (let d = 0; d < rows; d++) {
      const y = horizon + d;
      const src = horizon - 1 - Math.floor(d * 0.9);
      const sy = Math.max(0, src);
      const amp = d < 3 ? 0 : d < 14 ? 1 : 2;
      const dx = amp ? Math.round(Math.sin(d * 0.8 + t * 2.2) * amp) : 0;
      // Darker with depth, in steps.
      const shade = d < rows * 0.3 ? 0.5 : d < rows * 0.65 ? 0.34 : 0.22;
      const wc = P.water[d < rows * 0.3 ? 2 : d < rows * 0.65 ? 1 : 0];
      const wr = wc & 0xff, wg = (wc >> 8) & 0xff, wb = (wc >> 16) & 0xff;
      for (let x = 0; x < W; x++) {
        let sx = x + dx; if (sx < 0) sx = 0; else if (sx >= W) sx = W - 1;
        const c = u32[sy * W + sx];
        const r = (c & 0xff) * shade + wr * (1 - shade);
        const g = ((c >> 8) & 0xff) * shade + wg * (1 - shade);
        const b = ((c >> 16) & 0xff) * shade + wb * (1 - shade);
        // Quantise to 16 steps per channel so colours stay flat.
        const q = (v) => Math.min(240, Math.round(v / 16) * 16);
        u32[y * W + x] = (0xff << 24) | (q(b) << 16) | (q(g) << 8) | q(r);
      }
      // Glints: a few short dashes that drift, one band lighter than the water under them.
      const off = Math.floor(camX(1) + t * 3 * (d % 3 - 1));
      if (d % 3 === 1) for (let x = 0; x < W; x++) {
        const wx = x + off;
        const h = hash(Math.floor(wx / 6) * 97 + d * 13);
        if (h < 0.018 && (wx % 6) < 3 + (d >> 4)) {
          const c = u32[y * W + x];
          const up = (v) => Math.min(255, v + 40);
          u32[y * W + x] = (0xff << 24) | (up((c >> 16) & 0xff) << 16) | (up((c >> 8) & 0xff) << 8) | up(c & 0xff);
        }
      }
    }
    // Shore line.
    for (let x = 0; x < W; x++) u32[horizon * W + x] = P.ground;
  }

  let time = 0;
  function render(t) {
    time = t;
    drawSky(t);
    hills(0.08, 40, 14, 0.018, P.hillFar, P.hillFar2, 1.3);
    hills(0.2, 24, 10, 0.03, P.hillMid, 0, 4.1);
    forest(0.4, 10, P.forest);
    wall(0.7, t);
    groundStrip();
    rider(t);
    lake(t);
    ctx.putImageData(img, 0, 0);
  }

  // Frame loop: the scene steps at 12 frames a second, like hand animation.
  let raf = 0, last = -1, start = performance.now(), visible = true;
  function loop(now) {
    raf = requestAnimationFrame(loop);
    const t = (now - start) / 1000;
    const step = Math.floor(t * 12);
    if (step === last) return;
    last = step;
    render(step / 12);
  }
  function startLoop() {
    cancelAnimationFrame(raf);
    if (reduce.matches || !visible) { render(4); return; }
    raf = requestAnimationFrame(loop);
  }

  resize();
  render(4); // first frame now, also for reduced motion
  startLoop();

  // Follow the box's size (also catches viewport changes without a resize event).
  let lastSize = "";
  new ResizeObserver(() => {
    const k = canvas.parentElement.clientWidth + "x" + canvas.parentElement.clientHeight + "@" + devicePixelRatio;
    if (k === lastSize) return;
    lastSize = k;
    resize(); render(time || 4);
  }).observe(canvas.parentElement);
  addEventListener("scroll", () => {
    if (reduce.matches) return;
    scrollPx = Math.round((window.scrollY * (window.devicePixelRatio || 1)) / scale);
    if (!raf || !visible) render(time);
    else last = -1; // redraw on the next frame
  }, { passive: true });
  reduce.addEventListener("change", startLoop);
  document.addEventListener("visibilitychange", () => {
    visible = document.visibilityState === "visible";
    startLoop();
  });
})();
