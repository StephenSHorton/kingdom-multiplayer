// The CROWNKIT logotype: our own letterforms, built from simple shapes on a
// pixel grid, filled with a dithered gold ramp, bevelled, outlined in dark
// brown, with a small crown over the W. Drawn into a small canvas and shown
// at a whole number of device pixels per logo pixel.
(() => {
  "use strict";
  const cv = document.getElementById("logo");
  if (!cv || !cv.getContext) return;

  const GH = 22; // cap height in logo pixels
  const glyphs = {
    C: { w: 17, f: (g) => { ring(g, 8.5, 10.5, 8.6, 10.6, 4.4, 6.4, (x, y) => !(x > 12 && y > 6 && y < 15)); g.rect(12, 1, 15, 6); g.rect(12, 15, 15, 20); } },
    R: { w: 16, f: (g) => { g.rect(1, 0, 5, 21); ring(g, 8, 6, 7.4, 6.2, 3.4, 2.4, (x) => x >= 5); g.rect(5, 0, 8, 3); g.rect(5, 9, 8, 12); g.line(8, 11, 14, 21, 4.6); g.rect(0, 0, 2, 1); g.rect(0, 20, 7, 21); g.rect(12, 20, 16, 21); } },
    O: { w: 18, f: (g) => { ring(g, 8.5, 10.5, 8.7, 10.7, 4.2, 6.6); } },
    W: { w: 24, f: (g) => { g.line(2.5, 0.5, 6.5, 21, 4.4); g.line(6.5, 21, 11.5, 7, 3.4); g.line(11.5, 7, 16.5, 21, 3.4); g.line(16.5, 21, 21, 0.5, 4.4); g.rect(0, 0, 6, 1); g.rect(18, 0, 23, 1); } },
    N: { w: 18, f: (g) => { g.rect(1, 0, 5, 21); g.rect(13, 0, 16, 21); g.line(3, 0.5, 14.5, 21, 4.6); g.rect(0, 20, 6, 21); g.rect(11, 0, 17, 1); } },
    K: { w: 17, f: (g) => { g.rect(1, 0, 5, 21); g.line(5, 12, 14, 1, 4); g.line(8, 9, 15, 21, 4.6); g.rect(0, 0, 6, 1); g.rect(0, 20, 6, 21); g.rect(11, 0, 16, 1); g.rect(12, 20, 17, 21); } },
    I: { w: 9, f: (g) => { g.rect(2, 0, 6, 21); g.rect(0, 0, 8, 2); g.rect(0, 19, 8, 21); } },
    T: { w: 18, f: (g) => { g.rect(0, 0, 17, 4); g.rect(6, 0, 11, 21); g.rect(4, 19, 13, 21); g.rect(0, 0, 1, 7); g.rect(16, 0, 17, 7); } },
  };
  function ring(g, cx, cy, rxo, ryo, rxi, ryi, keep) {
    for (let y = 0; y < GH; y++) for (let x = 0; x < g.w; x++) {
      const px = x + 0.5, py = y + 0.5;
      const o = ((px - cx) / rxo) ** 2 + ((py - cy) / ryo) ** 2;
      const i = ((px - cx) / rxi) ** 2 + ((py - cy) / ryi) ** 2;
      if (o <= 1 && i > 1 && (!keep || keep(x, y))) g.set(x, y);
    }
  }
  function grid(w) {
    const a = new Uint8Array(w * GH);
    return {
      w, a,
      set(x, y) { if (x >= 0 && x < w && y >= 0 && y < GH) a[y * w + x] = 1; },
      rect(x0, y0, x1, y1) { for (let y = y0; y <= y1; y++) for (let x = x0; x <= x1; x++) this.set(x, y); },
      line(x0, y0, x1, y1, th) {
        const dx = x1 - x0, dy = y1 - y0, L = dx * dx + dy * dy;
        for (let y = 0; y < GH; y++) for (let x = 0; x < w; x++) {
          const px = x + 0.5, py = y + 0.5;
          let t = ((px - x0) * dx + (py - y0) * dy) / L; t = Math.max(0, Math.min(1, t));
          const ex = x0 + dx * t - px, ey = y0 + dy * t - py;
          if (ex * ex + ey * ey <= (th / 2) ** 2) this.set(x, y);
        }
      },
    };
  }

  const WORD = "CROWNKIT", GAP = 2, PAD = 3, TOP = 10, SH = 3;
  let total = 0;
  for (const ch of WORD) total += glyphs[ch].w + GAP;
  total -= GAP;
  const LW = total + PAD * 2, LH = TOP + GH + PAD * 2 + SH;
  const mask = new Uint8Array(LW * LH);
  let ox = PAD, wx = 0;
  for (const ch of WORD) {
    const G = glyphs[ch], g = grid(G.w);
    G.f(g);
    for (let y = 0; y < GH; y++) for (let x = 0; x < G.w; x++) if (g.a[y * G.w + x]) mask[(y + TOP + PAD) * LW + x + ox] = 1;
    if (ch === "W") wx = ox + G.w / 2;
    ox += G.w + GAP;
  }
  const at = (x, y) => x >= 0 && y >= 0 && x < LW && y < LH && mask[y * LW + x] === 1;

  const cx = cv.getContext("2d");
  cv.width = LW; cv.height = LH;
  const img = cx.createImageData(LW, LH);
  const d = img.data;
  const set = (x, y, h, a = 255) => {
    if (x < 0 || y < 0 || x >= LW || y >= LH) return;
    const n = parseInt(h.slice(1), 16), i = (y * LW + x) * 4;
    d[i] = n >> 16; d[i + 1] = (n >> 8) & 255; d[i + 2] = n & 255; d[i + 3] = a;
  };
  const BAYER = [0, 8, 2, 10, 12, 4, 14, 6, 3, 11, 1, 9, 15, 7, 13, 5];
  const GOLD = ["#fff7cf", "#ffe98a", "#ffd34d", "#f6b72c", "#e39a22", "#c67a1a", "#a65e16"];
  const pick = (v, x, y) => {
    v = Math.max(0, Math.min(0.9999, v)) * (GOLD.length - 1);
    const i = v | 0;
    return BAYER[(y & 3) * 4 + (x & 3)] < (v - i) * 16 ? GOLD[i + 1] : GOLD[i];
  };

  // Shadow, then outline, then the gold.
  const outline = (x, y) => {
    for (let dy = -1; dy <= 1; dy++) for (let dx = -1; dx <= 1; dx++) if (at(x + dx, y + dy)) return true;
    return false;
  };
  for (let y = 0; y < LH; y++) for (let x = 0; x < LW; x++) {
    if (!at(x, y) && !outline(x, y) && (outline(x - 1, y - SH) || at(x - 1, y - SH))) set(x, y, "#14304f", 150);
  }
  for (let y = 0; y < LH; y++) for (let x = 0; x < LW; x++) {
    if (at(x, y)) {
      const gy = (y - TOP - PAD) / GH;
      let v = 0.08 + gy * 0.78;
      if (!at(x, y - 1)) v = 0;
      else if (!at(x - 1, y)) v -= 0.22;
      if (!at(x, y + 1)) v = 0.95;
      else if (!at(x + 1, y)) v += 0.18;
      // A shine band across the upper third.
      if (gy > 0.22 && gy < 0.3 && at(x, y - 1) && at(x, y + 1)) v -= 0.25;
      set(x, y, pick(v, x, y));
    } else if (outline(x, y)) set(x, y, "#3b1d0c");
  }

  // The crown over the W, sitting on its points.
  const crown = [
    "...a.....a.....a...",
    "..aba...aba...aba..",
    "...a.....a.....a...",
    "..obo...obo...obo..",
    "..obbo.obbbo.obbo..",
    "..obbbobbrbbobbbo..",
    "..obbbbbbbbbbbbbo..",
    "..occcgcccgcccgco..",
    "..oddddddddddddo...",
    "...oooooooooooo....",
  ];
  const CC = { a: "#ffffff", b: "#ffd34d", c: "#e39a22", d: "#a65e16", o: "#3b1d0c", r: "#e8424a", g: "#4fb0ff" };
  const cx0 = Math.round(wx - crown[0].length / 2), cy0 = PAD - 2;
  crown.forEach((row, y) => [...row].forEach((ch, x) => { if (CC[ch]) set(cx0 + x, cy0 + y, CC[ch]); }));
  // Its outline on the sides.
  cx.putImageData(img, 0, 0);

  // Whole device pixels per logo pixel, as large as fits.
  function size() {
    const dpr = window.devicePixelRatio || 1;
    const vw = document.documentElement.clientWidth;
    const avail = Math.min(vw - 24, Math.max(900, vw * 0.5)) * dpr;
    const k = Math.max(1, Math.floor(avail / LW));
    cv.style.width = (LW * k) / dpr + "px";
    cv.style.height = (LH * k) / dpr + "px";
  }
  size();
  document.documentElement.classList.add("has-logo");
  window.addEventListener("resize", size);
})();
