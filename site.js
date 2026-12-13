// Screenshot lightbox and mod panels: native modal <dialog>s.
(() => {
  "use strict";
  if (!window.HTMLDialogElement || !HTMLDialogElement.prototype.showModal) return;

  // Largest whole-number scale that fits the window (at least 1).
  const fitScale = (w, h, padW, padH) => Math.max(1, Math.min(
    Math.floor((window.innerWidth - padW) / w),
    Math.floor((window.innerHeight - padH) / h)));

  // ---- Screenshot lightbox ----
  const lightbox = document.getElementById("lightbox");
  const img = document.getElementById("lightbox-img");
  const cap = document.getElementById("lightbox-cap");
  for (const btn of document.querySelectorAll(".shot")) {
    btn.addEventListener("click", () => {
      const thumb = btn.querySelector("img");
      const w = +btn.dataset.w, h = +btn.dataset.h;
      const k = fitScale(w, h, 48, 140);
      img.src = btn.dataset.full;
      img.alt = thumb.alt;
      img.width = w * k;
      img.height = h * k;
      cap.textContent = btn.closest("figure").querySelector("figcaption").textContent;
      lightbox.showModal();
    });
  }

  // ---- Mod panels: each badge opens its description ----
  const panel = document.getElementById("mod-panel");
  const title = document.getElementById("mod-title");
  const body = document.getElementById("mod-body");
  const shot = document.getElementById("mod-img");

  const openMod = (id) => {
    const tpl = document.getElementById("mod-" + id);
    const badge = document.querySelector('.badge[data-mod="' + id + '"]');
    if (!tpl || !badge) return false;
    title.replaceChildren(
      badge.querySelector("svg").cloneNode(true),
      badge.querySelector("span").cloneNode(true));
    body.replaceChildren(tpl.content.cloneNode(true));
    if (tpl.dataset.shot) {
      // Natural size; CSS shrinks it to the panel width.
      const w = +tpl.dataset.w, h = +tpl.dataset.h;
      shot.src = tpl.dataset.shot;
      shot.width = w;
      shot.height = h;
      const fig = document.querySelector('.shot[data-full="' + tpl.dataset.shot + '"] img');
      shot.alt = fig ? fig.alt : "";
      shot.hidden = false;
    } else {
      shot.hidden = true;
      shot.removeAttribute("src");
    }
    panel.dataset.mod = id;
    if (!panel.open) panel.showModal();
    panel.scrollTop = 0;
    return true;
  };

  for (const badge of document.querySelectorAll(".badge")) {
    badge.addEventListener("click", () => openMod(badge.dataset.mod));
  }

  // Deep link: #mod=coinfall opens that panel.
  const fromHash = () => {
    const m = /^#mod=([a-z]+)$/.exec(location.hash);
    if (m) openMod(m[1]);
  };
  fromHash();
  window.addEventListener("hashchange", fromHash);
  panel.addEventListener("close", () => {
    if (/^#mod=/.test(location.hash)) {
      history.replaceState(null, "", location.pathname + location.search);
    }
  });

  // Light dismiss for browsers without <dialog closedby>: press and release outside the box.
  if (!("closedBy" in HTMLDialogElement.prototype)) {
    const outside = (e, d) => {
      const r = d.getBoundingClientRect();
      return e.clientX < r.left || e.clientX > r.right || e.clientY < r.top || e.clientY > r.bottom;
    };
    for (const d of document.querySelectorAll('dialog[closedby="any"]')) {
      let pressedOutside = false;
      d.addEventListener("pointerdown", (e) => { pressedOutside = outside(e, d); });
      d.addEventListener("pointerup", (e) => { if (pressedOutside && outside(e, d)) d.close(); });
    }
  }
})();
