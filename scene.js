// Crownkit site: an original daytime pixel-art scene. Every layer is drawn
// pixel by pixel into its own small canvas once (sky, clouds, mountains,
// three forest rows, the bank, lily pads, reeds), then each frame the layers
// are slid sideways at their own speed and the lake mirrors everything above
// it with a per-row ripple. The canvas is scaled up by a whole number of
// device pixels, so pixels stay square and sharp.
(() => {
  "use strict";
  const canvas = document.getElementById("scene");
  if (!canvas) return;
  const ctx = canvas.getContext("2d", { alpha: false });
  const reduce = matchMedia("(prefers-reduced-motion: reduce)");

  // ImageData is RGBA in memory; a Uint32 on little-endian reads ABGR.
  const col = (h, a = 255) => {
    const n = parseInt(h.slice(1), 16);
    return ((a & 255) << 24) | ((n & 0xff) << 16) | (n & 0xff00) | (n >>> 16);
  };
  const ramp = (...hs) => hs.map((h) => col(h));

  // Palettes, light to dark.
  const SKY = ramp("#2c6cc6", "#3479cf", "#3f87d8", "#4c95df", "#5ba3e6", "#6cb1ec",
    "#80bff1", "#95ccf4", "#abd8f6", "#c1e3f7", "#d6edf8", "#e6f4f8");
  const CLOUD = ramp("#ffffff", "#f5fafd", "#e7f1f9", "#d5e5f3", "#bfd6ec", "#a9c6e3");
  const CLOUD_FAR = ramp("#f4f9fc", "#e6f0f8", "#d6e6f3", "#c4daee");
  const MTN_FAR = ramp("#d7e8f1", "#c3dceb", "#afcfe4", "#9bc1dc", "#88b3d3");
  const SNOW = ramp("#ffffff", "#eef6fb", "#d9e9f3");
  const MTN_NEAR = ramp("#b5d8cf", "#9cc8bf", "#84b7af", "#6fa59e", "#5d938e");
  const HAZE = col("#d4eaf0");
  const F_FAR = ramp("#b3d8bd", "#9dcaab", "#88bb9b", "#74aa8c", "#62987e");
  const F_FAR_P = ramp("#a2cdb6", "#8bbda4", "#76ac95", "#629a86");
  const F_MID = ramp("#a4dc84", "#86c86f", "#69b05f", "#519753", "#3e7f49", "#306a40");
  const F_MID_P = ramp("#8ccb8a", "#6db277", "#529866", "#3e8057", "#2f6a4a");
  const F_NEAR = ramp("#c4ea7c", "#a2d964", "#7fc451", "#61aa45", "#488f3c", "#367534", "#275a2b");
  const F_NEAR_P = ramp("#9ad385", "#74b96c", "#559e59", "#3f844b", "#2e6a3e", "#214f31");
  const TRUNK = ramp("#b4875a", "#8f653f", "#6a482d", "#4c3322");
  const GRASS = ramp("#b4e46a", "#97d65a", "#7cc44c", "#64ad42", "#4f9439");
  const SHORE = ramp("#8fbf5a", "#6fa04a", "#5a8a3e", "#4a7434");
  const REED = ramp("#a6d46a", "#86bd56", "#679f46", "#4e8239", "#3a662d");
  const CATTAIL = ramp("#8a5a34", "#6c4426", "#4f301b");
  const WOOD = ramp("#d7a46a", "#b9864f", "#946739", "#6e4a29", "#4c321c");
  const STONE = ramp("#dcdad2", "#c0bdb2", "#a09d93", "#7f7c74");
  const CANVAS = ramp("#fbf3dc", "#eee0bd", "#d9c79f", "#b9a47c");
  const PAD = ramp("#a8e070", "#84cc5c", "#63b24c", "#4a963f", "#367a35");
  const PINK = ramp("#fff2f7", "#ffd0e3", "#f7a2c6", "#e0749f");
  const WHITE = ramp("#ffffff", "#f1f4f6", "#d9dfe4");
  const FLOWERS = ["#ff6b6b", "#ffd84a", "#ffffff", "#ff9ccc", "#b892ff", "#ffa94d"].map((h) => col(h));
  const BLUE = ramp("#5b8fe0", "#3f6fc4", "#2f559c");
  const GOLD = ramp("#fff0a0", "#ffd24a", "#e0a42a", "#b07418");
  const FIRE = ramp("#fff6c0", "#ffd04a", "#ff9a2e", "#e8582c");

  // 4x4 Bayer matrix: ordered dithering between two palette steps.
  const BAYER = [0, 8, 2, 10, 12, 4, 14, 6, 3, 11, 1, 9, 15, 7, 13, 5];
  const dith = (x, y, f) => BAYER[(y & 3) * 4 + (x & 3)] < f * 16;
  const pick = (R, v, x, y) => {
    v = (v < 0 ? 0 : v > 0.9999 ? 0.9999 : v) * (R.length - 1);
    const i = v | 0;
    return dith(x, y, v - i) ? R[i + 1] : R[i];
  };

  // Deterministic randomness, so the world is the same on every visit.
  const hash = (n) => {
    n = (n ^ 61) ^ (n >>> 16); n = Math.imul(n, 9); n ^= n >>> 4;
    n = Math.imul(n, 0x27d4eb2d); n ^= n >>> 15; return (n >>> 0) / 4294967296;
  };
  const h2 = (a, b) => hash(Math.imul(a | 0, 73856093) ^ Math.imul(b | 0, 19349663));
  let seed = 1;
  const rnd = () => hash(seed++ * 2654435761);
  const between = (a, b) => a + (b - a) * rnd();

  // Value noise that repeats every `period` pixels (period a multiple of cell).
  const pnoise = (x, cell, period, s) => {
    const n = period / cell, fx = x / cell, i = Math.floor(fx), f = fx - i;
    const a = h2(((i % n) + n) % n, s), b = h2((((i + 1) % n) + n) % n, s);
    const u = f * f * (3 - 2 * f);
    return a + (b - a) * u;
  };

  // A layer: its own canvas and pixel buffer. x wraps, so layers tile.
  const layer = (w, h) => {
    const c = document.createElement("canvas");
    c.width = w; c.height = h;
    const x = c.getContext("2d");
    const id = x.createImageData(w, h);
    return { c, x, id, u: new Uint32Array(id.data.buffer), w, h };
  };
  const commit = (L) => L.x.putImageData(L.id, 0, 0);
  const put = (L, x, y, c) => {
    y |= 0;
    if (y < 0 || y >= L.h) return;
    x = (((x | 0) % L.w) + L.w) % L.w;
    L.u[y * L.w + x] = c;
  };
  const get = (L, x, y) => {
    if (y < 0 || y >= L.h) return 0;
    x = (((x | 0) % L.w) + L.w) % L.w;
    return L.u[y * L.w + x];
  };

  // ---- Shapes -------------------------------------------------------------

  // A leafy round tree: a few overlapping blobs with ragged edges, lit from
  // the upper left, leaf clumps from noise, dithered between ramp steps.
  function roundTree(L, cx, by, s, R, trunkLen, opt = {}) {
    const cr = 9 * s * between(0.8, 1.25);
    const th = trunkLen * s * between(0.8, 1.2);
    const cy = by - th - cr * 0.55;
    const tw = Math.max(1, Math.round(s * 1.6));
    // Trunk with a fork or two.
    for (let y = Math.round(cy); y <= by; y++) {
      for (let k = 0; k < tw; k++) {
        const x = Math.round(cx - tw / 2) + k;
        put(L, x, y, k === 0 && tw > 1 ? TRUNK[1] : TRUNK[2 + (k === tw - 1 && tw > 2 ? 1 : 0)]);
      }
    }
    if (s > 0.9) {
      for (let i = 0; i < cr * 0.6; i++) {
        put(L, cx + i * 0.8 + 1, cy + cr * 0.3 - i, TRUNK[2]);
        put(L, cx - i * 0.7 - 1, cy + cr * 0.4 - i * 0.9, TRUNK[2]);
      }
    }
    const n = 4 + ((rnd() * 4) | 0);
    const blobs = [{ x: cx, y: cy, r: cr * 0.72 }];
    for (let i = 0; i < n; i++) {
      const a = between(-Math.PI, 0.2), d = between(0.25, 0.6) * cr;
      blobs.push({ x: cx + Math.cos(a) * d * 1.15, y: cy + Math.sin(a) * d * 0.85, r: cr * between(0.42, 0.62) });
    }
    if (opt.wide) blobs.push({ x: cx - cr * 0.7, y: cy + cr * 0.15, r: cr * 0.5 }, { x: cx + cr * 0.7, y: cy + cr * 0.2, r: cr * 0.5 });
    const top = cy - cr * 1.1, bot = cy + cr * 0.95;
    const sd = (rnd() * 1e6) | 0;
    for (let y = Math.floor(top); y <= bot; y++) {
      for (let x = Math.floor(cx - cr * 1.5); x <= cx + cr * 1.5; x++) {
        let best = 9, bb = null;
        for (const b of blobs) {
          const dx = x - b.x, dy = y - b.y;
          const d = (dx * dx + dy * dy) / (b.r * b.r);
          if (d < best) { best = d; bb = b; }
        }
        const rough = (h2(x * 3 + sd, y * 7) - 0.5) * 0.5;
        if (best > 1 + rough) continue;
        const nx = (x - bb.x) / bb.r, ny = (y - bb.y) / bb.r;
        const lit = nx * -0.55 + ny * -0.83;
        const clump = pnoise(x + sd, 2, 4096, y >> 1) * 0.28 - 0.14;
        let v = 0.45 - lit * 0.32 + ((y - top) / (bot - top)) * 0.3 + clump + best * 0.12 - 0.12;
        put(L, x, y, pick(R, v, x, y));
      }
    }
    // A few bright leaf flecks and, near the front, blossoms.
    for (let i = 0; i < cr * 1.5; i++) {
      const x = Math.round(cx + between(-1, 0.4) * cr), y = Math.round(cy + between(-1, 0.1) * cr);
      if (get(L, x, y) >>> 24 && get(L, x, y - 1) >>> 24) put(L, x, y, R[0]);
    }
    if (opt.blossom) {
      for (let i = 0; i < cr; i++) {
        const x = Math.round(cx + between(-1, 1) * cr), y = Math.round(cy + between(-0.9, 0.7) * cr);
        if (get(L, x, y) >>> 24) put(L, x, y, opt.blossom);
      }
    }
  }

  // A pine: stacked tiers that widen downwards, ragged edges, lit on the left.
  function pineTree(L, cx, by, s, R, height) {
    const ph = height * s * between(0.8, 1.25);
    const top = by - ph, maxw = ph * between(0.18, 0.24);
    const tiers = 4 + ((rnd() * 3) | 0);
    const sd = (rnd() * 1e6) | 0;
    const trunkTop = by - ph * 0.12;
    for (let y = Math.round(trunkTop); y <= by; y++) put(L, cx, y, TRUNK[2]), s > 0.9 && put(L, cx - 1, y, TRUNK[1]);
    for (let y = Math.round(top); y < trunkTop; y++) {
      const t = (y - top) / (trunkTop - top);
      const ft = (t * tiers) % 1;
      const w = maxw * (0.12 + 0.88 * t) * (0.5 + 0.5 * ft) + (h2(y, sd) - 0.5) * 1.6;
      for (let x = Math.round(cx - w); x <= cx + w; x++) {
        const rel = (x - cx) / Math.max(1, w);
        let v = 0.42 + rel * 0.32 + ft * 0.22 - (1 - t) * 0.12 + (h2(x + sd, y) - 0.5) * 0.18;
        put(L, x, y, pick(R, v, x, y));
      }
      put(L, cx, Math.round(top) - 1, R[1]);
    }
  }

  // A low bush, sometimes in flower.
  function bush(L, cx, by, s, R, flower) {
    const r = 4 * s * between(0.8, 1.4);
    const blobs = [];
    for (let i = 0; i < 4; i++) blobs.push({ x: cx + between(-1, 1) * r, y: by - r * between(0.3, 0.8), r: r * between(0.6, 0.95) });
    for (let y = Math.floor(by - r * 2); y <= by; y++) {
      for (let x = Math.floor(cx - r * 2.2); x <= cx + r * 2.2; x++) {
        let best = 9, bb = null;
        for (const b of blobs) {
          const d = ((x - b.x) ** 2 + (y - b.y) ** 2) / (b.r * b.r);
          if (d < best) { best = d; bb = b; }
        }
        if (best > 1 + (h2(x, y * 5) - 0.5) * 0.5) continue;
        const lit = ((x - bb.x) / bb.r) * -0.55 + ((y - bb.y) / bb.r) * -0.83;
        put(L, x, y, pick(R, 0.4 - lit * 0.3 + best * 0.15 + (h2(x >> 1, y >> 1) - 0.5) * 0.2, x, y));
        if (flower && h2(x * 11, y * 13) < 0.09 && lit > -0.2) put(L, x, y, flower);
      }
    }
  }

  // A cumulus cloud: puffs along a flat base, bright tops, blue-grey bellies.
  function cloud(L, x0, base, w, R, s) {
    const puffs = [];
    const n = Math.max(3, Math.round(w / (9 * s)));
    for (let i = 0; i < n; i++) {
      const t = i / (n - 1);
      const r = (6 + 11 * Math.sin(Math.PI * t) * between(0.6, 1.1)) * s;
      puffs.push({ x: x0 + t * w + between(-2, 2) * s, y: base - r * 0.55, r });
    }
    for (let i = 0; i < n / 2; i++) {
      const t = between(0.25, 0.75);
      const r = between(7, 12) * s;
      puffs.push({ x: x0 + t * w, y: base - r * 1.1 - 4 * s, r });
    }
    let top = base;
    for (const p of puffs) top = Math.min(top, p.y - p.r);
    for (let y = Math.floor(top); y <= base; y++) {
      for (let x = Math.floor(x0 - 20 * s); x <= x0 + w + 20 * s; x++) {
        let best = 9, bb = null;
        for (const p of puffs) {
          const d = ((x - p.x) ** 2 + (y - p.y) ** 2) / (p.r * p.r);
          if (d < best) { best = d; bb = p; }
        }
        if (best > 1 + (h2(x * 5, y * 3) - 0.5) * 0.12) continue;
        const lit = ((x - bb.x) / bb.r) * -0.4 + ((y - bb.y) / bb.r) * -0.9;
        const low = (y - top) / Math.max(1, base - top);
        put(L, x, y, pick(R, 0.25 - lit * 0.3 + low * 0.55 + best * 0.1, x, y));
      }
    }
  }

  // ---- Layers -------------------------------------------------------------

  let W = 0, H = 0, HZ = 0, scale = 1, TW = 1024, S = 1;
  let sky, cloudsFar, cloudsNear, mtnFar, mtnNear, forFar, forMid, forNear, bank, padsFar, padsNear, reeds, up, upx;

  function buildSky() {
    sky = layer(W, HZ);
    const sx = Math.round(W * 0.86), sy = Math.round(HZ * 0.2), sr = 7 * S;
    for (let y = 0; y < HZ; y++) {
      const base = Math.pow(y / HZ, 0.9);
      for (let x = 0; x < W; x++) {
        const d = Math.hypot(x - sx, (y - sy) * 1.05);
        let v = base - Math.max(0, 1 - d / (70 * S)) * 0.28;
        let c = pick(SKY, v, x, y);
        if (d < sr + 1.2) c = d < sr ? col("#fffdf0") : col("#fff4c8");
        else if (d < sr * 2.2 && dith(x, y, 1 - (d - sr) / (sr * 1.2))) c = col("#f3fbff");
        sky.u[y * W + x] = c;
      }
    }
    commit(sky);
  }

  function buildClouds() {
    cloudsFar = layer(TW, HZ);
    cloudsNear = layer(TW, HZ);
    seed = 11;
    for (let x = 0; x < TW; x += between(90, 170) * S) cloud(cloudsFar, x, HZ * between(0.3, 0.46), between(30, 60) * S, CLOUD_FAR, S * 0.6);
    seed = 23;
    for (let x = 40; x < TW - 60 * S; x += between(170, 300) * S) cloud(cloudsNear, x, HZ * between(0.12, 0.3), between(50, 110) * S, CLOUD, S);
    commit(cloudsFar); commit(cloudsNear);
  }

  function buildMountains() {
    mtnFar = layer(TW, HZ);
    mtnNear = layer(TW, HZ);
    const ridge = (x, s, cells) => {
      let v = 0, amp = 1, tot = 0;
      for (const c of cells) { v += pnoise(x, c, TW, s + c) * amp; tot += amp; amp *= 0.5; }
      return v / tot;
    };
    const farTop = (x) => HZ - (50 + 120 * Math.pow(ridge(x, 7, [256, 128, 64, 16, 8]), 1.8)) * S;
    const nearTop = (x) => HZ - (30 + 50 * ridge(x, 19, [128, 64, 32, 8])) * S;
    for (let x = 0; x < TW; x++) {
      const t = farTop(x), slope = farTop(x + 2) - farTop(x - 2);
      for (let y = Math.floor(t); y < HZ; y++) {
        const depth = (y - t) / S;
        let v = 0.3 + slope * 0.16 / S + depth * 0.006 + (h2(x >> 1, y >> 2) - 0.5) * 0.14;
        let c = pick(MTN_FAR, v, x, y);
        if (depth < (HZ - t) / S * 0.12 - 7 && HZ - t > 95 * S) c = pick(SNOW, 0.2 + depth * 0.06 + slope * 0.2 / S, x, y);
        const haze = (y - (HZ - 40 * S)) / (40 * S);
        if (haze > 0 && dith(x, y, haze)) c = HAZE;
        put(mtnFar, x, y, c);
      }
      const n = nearTop(x), sl = nearTop(x + 2) - nearTop(x - 2);
      for (let y = Math.floor(n); y < HZ; y++) {
        const depth = (y - n) / S;
        let v = 0.3 + sl * 0.1 / S + depth * 0.008 + (h2(x >> 1, y >> 1) - 0.5) * 0.14;
        let c = pick(MTN_NEAR, v, x, y);
        const haze = (y - (HZ - 24 * S)) / (24 * S);
        if (haze > 0 && dith(x, y, haze * 0.8)) c = HAZE;
        put(mtnNear, x, y, c);
      }
    }
    commit(mtnFar); commit(mtnNear);
  }

  function forestRow(L, sd, base, s, R, RP, spacing, pineP, trunkLen, pineH, extra) {
    seed = sd;
    // The forest floor and the undergrowth behind the trees.
    const floorTop = (x) => base - (4 + 4 * pnoise(x, 32, TW, sd)) * s;
    for (let x = 0; x < TW; x++) {
      for (let y = Math.floor(floorTop(x)); y < L.h; y++) put(L, x, y, pick(R, 0.75 + (h2(x, y) - 0.5) * 0.3, x, y));
    }
    let x = between(0, spacing) * s;
    while (x < TW) {
      const r = rnd();
      const by = base + between(-1, 2) * s;
      if (r < pineP) pineTree(L, Math.round(x), by, s, RP, pineH);
      else roundTree(L, x, by, s * between(0.85, 1.15), R, trunkLen, extra && extra(x));
      if (rnd() < 0.5) bush(L, x + between(-6, 6) * s, base + 2 * s, s * 0.8, R, extra && extra(x).flower);
      x += spacing * s * between(0.55, 1.15);
    }
    commit(L);
  }

  function buildForests() {
    forFar = layer(TW, HZ);
    forMid = layer(TW, HZ);
    forNear = layer(TW, HZ);
    forestRow(forFar, 101, HZ - 4 * S, S * 0.95, F_FAR, F_FAR_P, 11, 0.4, 7, 40);
    forestRow(forMid, 202, HZ - 5 * S, S * 1.35, F_MID, F_MID_P, 17, 0.35, 11, 46);
    const fl = [col("#ffffff"), col("#ffc2dc"), col("#ffe27a")];
    forestRow(forNear, 303, HZ - 6 * S, S * 1.9, F_NEAR, F_NEAR_P, 32, 0.3, 16, 50, (x) => {
      const k = h2(x | 0, 9);
      return { blossom: k < 0.18 ? fl[1] : k < 0.26 ? fl[0] : 0, flower: k > 0.6 ? fl[(k * 30 | 0) % 3] : 0, wide: k > 0.8 };
    });
  }

  // The near bank: grass, flowers, shore, reeds, a wooden wall, a camp.
  function buildBank() {
    bank = layer(TW, HZ);
    seed = 404;
    const yb = HZ - Math.round(7 * S);
    // Grass and shore.
    for (let x = 0; x < TW; x++) {
      const bl = Math.round(h2(x, 1) * 3 * S * 0.8);
      for (let y = yb - bl; y < HZ; y++) {
        const d = (y - yb) / (HZ - yb);
        let c = pick(GRASS, 0.15 + Math.max(0, d) * 0.7 + (h2(x, y) - 0.5) * 0.3, x, y);
        if (y === HZ - 1) c = pick(SHORE, 0.45 + (h2(x * 3, y) - 0.5) * 0.6, x, y);
        put(bank, x, y, c);
      }
    }
    // Things on the bank (drawn before the flowers so flowers sit in front).
    const camp = (x0) => {
      // Palisade: sharpened stakes with a cross beam.
      for (let i = 0; i < 26; i++) {
        const x = x0 + i * 3, h = Math.round((15 + h2(i, x0) * 4) * S);
        for (let y = yb - h; y < yb + 2; y++) {
          const tip = y - (yb - h);
          for (let k = 0; k < 2; k++) {
            if (tip < 2 && k === 1) continue;
            put(bank, x + k, y, k === 0 ? pick(WOOD, 0.25 + (h2(x, y) * 0.2), x, y) : pick(WOOD, 0.55 + h2(x, y) * 0.2, x, y));
          }
          put(bank, x + 2, y, WOOD[4]);
        }
      }
      for (const by of [yb - Math.round(6 * S), yb - Math.round(11 * S)]) {
        for (let x = x0 - 1; x < x0 + 78; x++) { put(bank, x, by, WOOD[3]); put(bank, x, by - 1, WOOD[1]); }
      }
      // Stone tower at the end of the wall.
      const tx = x0 + 78;
      for (let y = yb - Math.round(26 * S); y < yb + 2; y++) {
        for (let x = tx; x < tx + 12; x++) {
          const row = Math.floor((y - yb) / 3), off = (row & 1) * 3;
          const mortar = (y - yb) % 3 === 0 || (x - tx + off) % 6 === 0;
          let c = pick(STONE, (x - tx) / 14 + (mortar ? 0.45 : 0) + h2(x, y) * 0.15, x, y);
          put(bank, x, y, c);
        }
      }
      for (let x = tx - 1; x < tx + 13; x += 3) for (let y = 0; y < 3; y++) put(bank, x, yb - Math.round(26 * S) - y, pick(STONE, (x - tx) / 14, x, y));
      // Banner on the tower.
      const px0 = tx + 6, ptop = yb - Math.round(38 * S);
      for (let y = ptop; y < yb - 26 * S; y++) put(bank, px0, y, WOOD[3]);
      for (let y = 0; y < 8; y++) for (let x = 1; x < 9 - (y > 5 ? (y - 5) * 2 : 0); x++) {
        put(bank, px0 + x, ptop + 1 + y, pick(BLUE, (x / 10) + (y / 14), x, y));
      }
      put(bank, px0 + 4, ptop + 3, GOLD[1]); put(bank, px0 + 4, ptop + 4, GOLD[2]); put(bank, px0 + 3, ptop + 4, GOLD[1]); put(bank, px0 + 5, ptop + 4, GOLD[1]);
      // A tent and a small campfire beside the wall.
      const cx = x0 + 104, th = Math.round(13 * S);
      for (let y = 0; y < th; y++) {
        const w = Math.round((y / th) * 11 * S);
        for (let x = -w; x <= w; x++) {
          let c = pick(CANVAS, 0.15 + (x / (w + 1)) * 0.35 + y / th * 0.25, x, y);
          if (x > -2 && x < 2 && y > th * 0.45) c = col("#5a3e2a");
          put(bank, cx + x, yb - th + y + 1, c);
        }
      }
      put(bank, cx, yb - th, WOOD[3]); put(bank, cx, yb - th - 1, WOOD[3]); put(bank, cx + 1, yb - th - 1, col("#e0474c"));
      const fx = cx + 20;
      for (let i = -2; i <= 2; i++) put(bank, fx + i, yb, STONE[2]);
      [[0, -1, 3], [-1, -1, 2], [1, -1, 2], [0, -2, 1], [0, -3, 0], [-1, -2, 2], [1, -3, 1]].forEach(([dx, dy, k]) => put(bank, fx + dx, yb + dy, FIRE[k]));
    };
    camp(Math.round(TW * 0.3));
    // A wheat field and a little farm wall further along.
    const fx0 = Math.round(TW * 0.68);
    for (let x = fx0; x < fx0 + 70 * S; x++) {
      const h = Math.round((6 + h2(x, 3) * 3) * S);
      for (let y = yb - h; y < yb; y++) put(bank, x, y, pick(GOLD, 0.3 + (y - (yb - h)) / h * 0.6 + (x % 2) * 0.1, x, y));
      if (x % 3 === 0) put(bank, x, yb - h - 1, GOLD[0]);
    }
    // Bushes along the bank.
    for (let x = 10; x < TW; x += between(30, 70) * S) {
      if (Math.abs(x - TW * 0.3 - 55) < 75 * S || Math.abs(x - fx0 - 35 * S) < 45 * S) continue;
      bush(bank, x, yb + 1, S * 1.1, F_NEAR, rnd() < 0.6 ? FLOWERS[(rnd() * 6) | 0] : 0);
    }
    // Flowers in the grass.
    for (let x = 0; x < TW; x++) {
      if (h2(x, 5) < 0.2) {
        const y = yb + Math.round(h2(x, 6) * 3 * S) - 1, c = FLOWERS[(h2(x, 7) * FLOWERS.length) | 0];
        put(bank, x, y + 1, GRASS[3]);
        put(bank, x, y, c);
        if (S > 1.2 && h2(x, 8) < 0.4) { put(bank, x + 1, y, c); put(bank, x, y - 1, c); }
      }
    }
    // Reeds and cattails at the water's edge.
    for (let x = 0; x < TW; x += between(14, 40) * S) {
      const n = 3 + ((rnd() * 6) | 0);
      for (let i = 0; i < n; i++) {
        const rx = Math.round(x + between(-5, 5) * S), h = Math.round(between(7, 16) * S), lean = between(-0.15, 0.15);
        for (let k = 0; k < h; k++) put(bank, rx + Math.round(lean * k), HZ - 1 - k, pick(REED, 0.2 + (k / h) * -0.1 + (i % 3) * 0.25, rx, k));
        if (rnd() < 0.35) for (let k = 0; k < Math.round(3 * S); k++) {
          put(bank, rx + Math.round(lean * (h - 2 - k)), HZ - h + 1 + k, CATTAIL[k === 0 ? 0 : 1]);
        }
      }
    }
    commit(bank);
  }

  // Lily pads and flowers floating on the lake.
  function buildPads() {
    const wh = H - HZ;
    padsFar = layer(TW, wh);
    padsNear = layer(TW, wh);
    const pad = (L, cx, cy, rx, ry, flower) => {
      const notch = between(0, Math.PI * 2);
      for (let y = Math.floor(cy - ry - 1); y <= cy + ry + 1; y++) {
        for (let x = Math.floor(cx - rx - 1); x <= cx + rx + 1; x++) {
          const nx = (x - cx) / rx, ny = (y - cy) / ry, d = nx * nx + ny * ny;
          if (d > 1) continue;
          let a = Math.atan2(ny, nx) - notch; a = Math.atan2(Math.sin(a), Math.cos(a));
          if (Math.abs(a) < 0.28 && d > 0.05) continue;
          const v = 0.35 + ny * 0.3 - nx * 0.12 + (d > 0.75 && ny > 0 ? 0.4 : 0) + (h2(x, y) - 0.5) * 0.15;
          put(L, x, y, pick(PAD, v, x, y));
        }
        // A soft shadow line under the pad.
      }
      for (let x = Math.floor(cx - rx * 0.8); x <= cx + rx * 0.8; x++) if (!(get(L, x, Math.round(cy + ry) + 1) >>> 24)) put(L, x, Math.round(cy + ry) + 1, col("#1f6f82", 110));
      if (flower) {
        const R = flower === 1 ? PINK : WHITE, fx = Math.round(cx + between(-0.3, 0.3) * rx), fy = Math.round(cy - ry * 0.4);
        const big = rx > 7;
        const shape = big
          ? [[-2, 0, 2], [2, 0, 2], [-1, -1, 1], [1, -1, 1], [0, -2, 0], [-1, 0, 1], [1, 0, 1], [0, 0, 3], [-2, -1, 1], [2, -1, 1], [-1, -2, 0], [1, -2, 0], [-3, 0, 2], [3, 0, 2]]
          : [[-1, 0, 1], [1, 0, 1], [0, -1, 0], [0, 0, 3]];
        for (const [dx, dy, k] of shape) put(L, fx + dx, fy + dy, k === 3 ? GOLD[1] : R[k]);
      }
    };
    seed = 505;
    for (let x = 0; x < TW; x += between(25, 70) * S) {
      const y = between(0.12, 0.45) * wh;
      const n = 1 + ((rnd() * 3) | 0);
      for (let i = 0; i < n; i++) {
        const rx = between(3.5, 5.5) * S * (0.7 + y / wh);
        pad(padsFar, x + between(-12, 12) * S, y + between(-3, 3) * S, rx, rx * 0.3, rnd() < 0.35 ? (rnd() < 0.7 ? 1 : 2) : 0);
      }
    }
    seed = 606;
    for (let x = 0; x < TW; x += between(60, 140) * S) {
      const y = between(0.55, 0.92) * wh;
      const n = 2 + ((rnd() * 3) | 0);
      for (let i = 0; i < n; i++) {
        const rx = between(7, 11) * S * (0.6 + y / wh * 0.6);
        pad(padsNear, x + between(-18, 18) * S, y + between(-5, 5) * S, rx, rx * 0.32, rnd() < 0.45 ? (rnd() < 0.65 ? 1 : 2) : 0);
      }
    }
    commit(padsFar); commit(padsNear);
  }

  // Tall reeds and cattails in the very front, rising from the bottom edge.
  function buildReeds() {
    const rh = Math.round(H * 0.4);
    reeds = layer(TW, rh);
    seed = 707;
    for (let x = 0; x < TW; x += between(160, 320) * S) {
      const n = 6 + ((rnd() * 8) | 0);
      for (let i = 0; i < n; i++) {
        const rx = x + between(-14, 14) * S, h = between(0.3, 0.85) * rh, lean = between(-0.18, 0.18);
        const w = S > 1.3 ? 2 : 1;
        for (let k = 0; k < h; k++) {
          const xx = Math.round(rx + lean * k * (k / h));
          for (let j = 0; j < w; j++) put(reeds, xx + j, rh - 1 - k, pick(REED, 0.35 + j * 0.3 + (i % 2) * 0.2 + (k / h) * -0.2, xx, k));
        }
        if (rnd() < 0.45) {
          const len = Math.round(between(5, 8) * S), top = rh - h + 2;
          for (let k = 0; k < len; k++) for (let j = -1; j <= w; j++) {
            const xx = Math.round(rx + lean * (h - 2 - k) * ((h - 2 - k) / h)) + j;
            put(reeds, xx, top + k, CATTAIL[j < 0 ? 2 : j === 0 ? 0 : 1]);
          }
        }
        if (rnd() < 0.4) { // a long leaf that bends over
          let lx = rx, ly = rh - h * 0.4;
          const dir = rnd() < 0.5 ? -1 : 1;
          for (let k = 0; k < h * 0.5; k++) { put(reeds, lx, ly, REED[2]); lx += dir * 0.6; ly -= 1 - k / (h * 0.5) * 1.3; }
        }
      }
    }
    commit(reeds);
  }

  // ---- Sprites drawn each frame --------------------------------------------

  // A monarch on a horse, facing right. Our own small sprite.
  function rider(c, x, y, frame, horse, cloak) {
    const P = (px, py, color) => { c.fillStyle = color; c.fillRect(x + px, y + py, 1, 1); };
    const R = (px, py, w, h, color) => { c.fillStyle = color; c.fillRect(x + px, y + py, w, h); };
    const bob = frame % 2;
    // Legs (gallop: two poses).
    const legs = frame % 2 === 0
      ? [[4, 13, 3, 1], [6, 13, 3, 0], [12, 13, 3, -1], [14, 13, 3, 0]]
      : [[3, 13, 3, 0], [7, 13, 3, 1], [11, 13, 3, 0], [15, 13, 3, 1]];
    for (const [lx, ly, lh, sk] of legs) { R(lx, ly - bob, 1, lh, horse[2]); P(lx + sk, ly + lh - 1 - bob, horse[3]); P(lx + sk, ly + lh - bob, "#2a1d14"); }
    // Body, neck, head.
    R(3, 9 - bob, 13, 4, horse[0]);
    R(3, 12 - bob, 13, 1, horse[1]);
    R(4, 8 - bob, 10, 1, horse[0]);
    R(14, 6 - bob, 3, 4, horse[0]);
    R(15, 4 - bob, 3, 3, horse[0]);
    R(17, 5 - bob, 2, 2, horse[0]);
    P(18, 6 - bob, horse[1]); P(16, 4 - bob, "#1d1410"); P(15, 3 - bob, horse[1]);
    // Mane and tail.
    R(14, 4 - bob, 1, 4, horse[3]); P(13, 6 - bob, horse[3]);
    R(1, 9 - bob, 2, 1, horse[3]); R(1, 10 - bob, 1, 3, horse[3]); P(0, 12 - bob, horse[3]);
    // Saddle cloth.
    R(7, 8 - bob, 5, 3, cloak[1]); R(7, 10 - bob, 5, 1, cloak[2]); P(9, 9 - bob, "#ffd24a");
    // Rider: cloak flowing back, body, head, crown.
    R(8, 2 - bob, 3, 7, cloak[0]);
    R(8, 6 - bob, 3, 2, cloak[1]);
    R(5 - bob, 4 - bob, 3, 4, cloak[1]); P(4 - bob, 6 - bob, cloak[2]); P(4 - bob, 7 - bob, cloak[2]);
    P(11, 4 - bob, "#e7b48c"); P(12, 5 - bob, "#e7b48c");
    R(9, -1 - bob, 2, 3, "#e7b48c"); P(10, 0 - bob, "#3a2a20");
    R(8, -2 - bob, 4, 1, "#ffd24a"); P(8, -3 - bob, "#ffd24a"); P(10, -3 - bob, "#ffd24a"); P(11, -3 - bob, "#fff0a0"); P(9, -2 - bob, "#e0442c");
    R(9, 9 - bob, 1, 3, "#3a2a20");
  }
  const HORSES = [
    ["#8a5a36", "#6c4428", "#5a3820", "#2e1d12"],
    ["#f1ede4", "#cfc8bb", "#bcb4a6", "#8f877c"],
    ["#4a4440", "#36302c", "#2e2925", "#191512"],
  ];
  const CLOAKS = [
    ["#4f86dc", "#3462b8", "#24468a"],
    ["#e0544c", "#b23a36", "#842825"],
    ["#5fbf6a", "#3f9450", "#2c6c3a"],
  ];

  // ---- Frame ----------------------------------------------------------------

  function resize() {
    const dpr = window.devicePixelRatio || 1;
    const box = canvas.parentElement;
    const vw = Math.max(box.clientWidth, window.innerWidth), vh = Math.max(box.clientHeight, window.innerHeight);
    // About 2.5 CSS px per scene pixel, as whole device pixels.
    scale = Math.max(2, Math.round(dpr * (vw < 700 ? 2.4 : 2.8)));
    W = Math.ceil((vw * dpr) / scale) + 1;
    H = Math.ceil((vh * dpr) / scale) + 1;
    canvas.width = W; canvas.height = H;
    canvas.style.width = (W * scale) / dpr + "px";
    canvas.style.height = (H * scale) / dpr + "px";
    const tall = H > W * 1.2;
    HZ = Math.round(H * (tall ? 0.6 : 0.64));
    S = Math.max(0.8, Math.min(1.6, HZ / 200));
    TW = Math.max(1024, Math.ceil((W * 1.5) / 256) * 256);
    up = document.createElement("canvas");
    up.width = W; up.height = HZ;
    upx = up.getContext("2d");
    buildSky(); buildClouds(); buildMountains(); buildForests(); buildBank(); buildPads(); buildReeds();
    ctx.imageSmoothingEnabled = false;
    upx.imageSmoothingEnabled = false;
  }

  // Draw a tiling layer slid left by `off` pixels.
  const slide = (c, L, off, y) => {
    let x = -(((Math.floor(off) % L.w) + L.w) % L.w);
    for (; x < W; x += L.w) c.drawImage(L.c, x, y);
  };

  const ripples = [];
  for (let i = 0; i < 260; i++) ripples.push({ x: hash(i * 3 + 1) * 2048, y: hash(i * 3 + 2), len: 2 + ((hash(i * 3 + 3) * 7) | 0), ph: hash(i * 7) * 6.28 });

  function draw(t) {
    const cam = still() ? 0 : t * 7 + window.scrollY * 0.35 / scale * (window.devicePixelRatio || 1);
    const c = upx;
    c.drawImage(sky.c, 0, 0);
    slide(c, cloudsFar, cam * 0.04 + t * 1.2, 0);
    // Birds, far away.
    for (let i = 0; i < 4; i++) {
      const bx = W + 20 - ((t * (9 + i * 2) + i * 173) % (W + 60));
      const by = HZ * (0.18 + i * 0.07) + Math.sin(t * 1.3 + i) * 3;
      const f = Math.floor(t * 5 + i * 2) % 3;
      c.fillStyle = "#3e5672";
      c.fillRect(bx | 0, by | 0, 1, 1);
      c.fillRect((bx - 1) | 0, (by - (f === 0 ? 1 : 0)) | 0, 1, 1);
      c.fillRect((bx + 1) | 0, (by - (f === 0 ? 1 : 0)) | 0, 1, 1);
      c.fillRect((bx - 2) | 0, (by - (f === 0 ? 2 : f === 1 ? 0 : -1)) | 0, 1, 1);
      c.fillRect((bx + 2) | 0, (by - (f === 0 ? 2 : f === 1 ? 0 : -1)) | 0, 1, 1);
    }
    slide(c, mtnFar, cam * 0.08, 0);
    slide(c, cloudsNear, cam * 0.12 + t * 2.5, 0);
    slide(c, mtnNear, cam * 0.16, 0);
    slide(c, forFar, cam * 0.3, 0);
    slide(c, forMid, cam * 0.5, 0);
    slide(c, forNear, cam * 0.75, 0);
    slide(c, bank, cam, 0);
    // Three monarchs riding together along the bank.
    const rx = Math.round(W * (W < 260 ? 0.3 : 0.38));
    for (let i = 2; i >= 0; i--) {
      const fr = Math.floor(t * 6 + i * 1.3);
      rider(c, rx + i * 24 + Math.round(Math.sin(t * 0.8 + i * 2) * 2), HZ - Math.round(7 * S) - 15, fr, HORSES[i], CLOAKS[i]);
    }
    ctx.drawImage(up, 0, 0);

    // The lake: a mirrored copy of everything above, row by row, rippling.
    const wh = H - HZ;
    ctx.fillStyle = "#7cc6d8";
    ctx.fillRect(0, HZ, W, wh);
    for (let y = 0; y < wh; y++) {
      const sy = HZ - 1 - Math.floor(y * 0.92);
      if (sy < 0) break;
      const a = 0.3 + 2.2 * (y / wh);
      const dx = Math.round(Math.sin(t * 1.9 + y * 0.5 + Math.sin(t * 0.6 + y * 0.11) * 1.6) * a);
      ctx.drawImage(up, 0, sy, W, 1, dx, HZ + y, W, 1);
    }
    // Clear water: a light blue-green tint, a little deeper towards the front.
    ctx.fillStyle = "rgba(120, 210, 225, 0.30)";
    ctx.fillRect(0, HZ, W, wh);
    for (let k = 0; k < 4; k++) {
      ctx.fillStyle = `rgba(40, 140, 175, ${0.05 + k * 0.035})`;
      ctx.fillRect(0, HZ + Math.round(wh * (0.25 + k * 0.19)), W, wh);
    }
    // The bright line where water meets the shore.
    ctx.fillStyle = "rgba(240, 252, 255, 0.55)";
    for (let x = 0; x < W; x += 1) if (h2((x + Math.floor(cam)) | 0, Math.floor(t * 2)) < 0.12) ctx.fillRect(x, HZ, 1, 1);
    // Ripple highlights that drift with depth and blink.
    for (const r of ripples) {
      const y = Math.round(r.y * (wh - 2)) + 1;
      const depth = y / wh;
      const x = ((((r.x - cam * (1 + depth * 0.6)) % 2048) + 2048) % 2048);
      if (x > W + 10) continue;
      const on = Math.sin(t * 2.2 + r.ph);
      if (on < -0.1) continue;
      ctx.fillStyle = on > 0.6 ? "rgba(255,255,255,0.85)" : "rgba(230,248,255,0.45)";
      ctx.fillRect(Math.round(x), HZ + y, Math.round(r.len * (0.6 + depth)), 1);
    }
    // Sun sparkles on the water below the sun.
    const sx = Math.round(W * 0.86);
    for (let i = 0; i < 18; i++) {
      const ph = (t * 1.5 + hash(i * 13) * 10) % 3;
      if (ph > 1) continue;
      const x = sx + Math.round((hash(i * 17 + Math.floor(t * 1.5 + hash(i * 13) * 10)) - 0.5) * 40 * S);
      const y = HZ + 2 + Math.round(hash(i * 19 + Math.floor(t * 1.5 + hash(i * 13) * 10)) * wh * 0.8);
      ctx.fillStyle = "#ffffff";
      ctx.fillRect(x, y, 1, 1);
      if (ph > 0.3 && ph < 0.7) { ctx.fillStyle = "rgba(255,255,240,0.8)"; ctx.fillRect(x - 1, y, 3, 1); ctx.fillRect(x, y - 1, 1, 3); }
    }
    // Lily pads, then the reeds in front.
    slide(ctx, padsFar, cam * 1.1, HZ);
    slide(ctx, padsNear, cam * 1.35, HZ);
    slide(ctx, reeds, cam * 1.7, H - reeds.h);
  }

  // ---- Loop -----------------------------------------------------------------

  let lastW = -1, lastH = -1, raf = 0, last = 0, t0 = performance.now();
  const still = () => reduce.matches;

  function frame(now) {
    raf = 0;
    if (document.hidden) return;
    if (now - last >= 1000 / 30 - 2) { last = now; draw((now - t0) / 1000); }
    if (!still()) raf = requestAnimationFrame(frame);
  }
  function start() {
    if (still()) { draw(0); return; }
    if (!raf) raf = requestAnimationFrame(frame);
  }
  function fit() {
    const box = canvas.parentElement;
    const w = Math.max(box.clientWidth, window.innerWidth), h = Math.max(box.clientHeight, window.innerHeight);
    // Phones change height as the address bar moves: only rebuild on real changes.
    if (w === lastW && Math.abs(h - lastH) < 120) return false;
    lastW = w; lastH = h;
    resize();
    return true;
  }

  fit();
  draw(still() ? 0 : (performance.now() - t0) / 1000);
  start();
  let rt = 0;
  window.addEventListener("resize", () => {
    clearTimeout(rt);
    rt = setTimeout(() => { if (fit()) draw(still() ? 0 : (performance.now() - t0) / 1000); }, 150);
  });
  document.addEventListener("visibilitychange", () => { if (!document.hidden) start(); });
  reduce.addEventListener("change", () => { draw(0); start(); });
})();
