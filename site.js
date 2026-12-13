// Lightbox for the screenshots: a native modal <dialog>.
(() => {
  "use strict";
  const dialog = document.getElementById("lightbox");
  const img = document.getElementById("lightbox-img");
  const cap = document.getElementById("lightbox-cap");
  if (!dialog || !dialog.showModal) return;

  for (const btn of document.querySelectorAll(".shot")) {
    btn.addEventListener("click", () => {
      const thumb = btn.querySelector("img");
      const w = +btn.dataset.w, h = +btn.dataset.h;
      // Largest whole-number scale that fits the window (at least 1).
      const k = Math.max(1, Math.min(
        Math.floor((window.innerWidth - 48) / w),
        Math.floor((window.innerHeight - 140) / h)));
      img.src = btn.dataset.full;
      img.alt = thumb.alt;
      img.width = w * k;
      img.height = h * k;
      cap.textContent = btn.closest("figure").querySelector("figcaption").textContent;
      dialog.showModal();
    });
  }

  // Light dismiss for browsers without <dialog closedby>.
  if (!("closedBy" in HTMLDialogElement.prototype)) {
    dialog.addEventListener("click", (event) => {
      if (event.target !== dialog) return;
      const r = dialog.getBoundingClientRect();
      const inside = r.top <= event.clientY && event.clientY <= r.bottom &&
        r.left <= event.clientX && event.clientX <= r.right;
      if (!inside) dialog.close();
    });
  }
})();
