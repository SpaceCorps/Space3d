const root = document.documentElement;
const reduce = matchMedia("(prefers-reduced-motion: reduce)").matches;

/* Theme: dark by default (the inline head script applies a remembered choice first). */
for (const b of document.querySelectorAll(".theme-btn")) {
  b.setAttribute("aria-pressed", String(root.classList.contains("dark")));
  b.addEventListener("click", () => {
    const dark = !root.classList.contains("dark");
    root.classList.toggle("dark", dark);
    try { localStorage.setItem("s3d-theme", dark ? "dark" : "light"); } catch {}
    b.setAttribute("aria-pressed", String(dark));
  });
}

/* Mobile menu: close on link click or Escape. */
const menu = document.querySelector("details.menu");
if (menu) {
  menu.addEventListener("click", (e) => { if (e.target.closest("a")) menu.open = false; });
  addEventListener("keydown", (e) => { if (e.key === "Escape" && menu.open) { menu.open = false; menu.querySelector("summary").focus(); } });
}

/* Copy buttons on every code block (and [data-copy] elements). */
const copyIcon = '<svg viewBox="0 0 24 24" width="14" height="14" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><rect x="9" y="9" width="12" height="12" rx="2"/><path d="M5 15V5a2 2 0 0 1 2-2h10"/></svg>';
function attach(btn, getText) {
  btn.addEventListener("click", async () => {
    try { await navigator.clipboard.writeText(getText()); } catch { return; }
    btn.dataset.done = "1";
    btn.innerHTML = "Copied";
    setTimeout(() => { delete btn.dataset.done; btn.innerHTML = copyIcon + "Copy"; }, 1600);
  });
}
for (const pre of document.querySelectorAll("pre")) {
  const b = document.createElement("button");
  b.type = "button"; b.className = "copy"; b.innerHTML = copyIcon + "Copy";
  b.setAttribute("aria-label", "Copy code to clipboard");
  pre.append(b);
  attach(b, () => (pre.querySelector("code") ?? pre).innerText.replace(/\s+#.*$/gm, "").trim());
}
for (const el of document.querySelectorAll("[data-copy]")) {
  const b = el.querySelector(".copy");
  if (b) b.innerHTML = copyIcon + "Copy";
  if (b) attach(b, () => el.dataset.copy);
}

/* Scroll reveal. Content is visible without JS; reduced motion shows everything immediately. */
const rv = [...document.querySelectorAll(".rv")];
if (reduce || !("IntersectionObserver" in window)) rv.forEach((e) => e.classList.add("in"));
else {
  const io = new IntersectionObserver((es) => { for (const e of es) if (e.isIntersecting) { e.target.classList.add("in"); io.unobserve(e.target); } }, { rootMargin: "0px 0px -8% 0px" });
  rv.forEach((e, n) => { e.style.setProperty("--i", String(n % 4)); io.observe(e); });
}

/* Hero video: nothing is downloaded until the page has loaded, and never with reduced motion or data saving;
   the poster stays then. Narrow screens get the small files. Pauses off screen, and on request. */
const hv = document.querySelector("[data-hero-video]");
const link = navigator.connection;
if (hv && !reduce && !link?.saveData && !/2g/.test(link?.effectiveType ?? "") && !matchMedia("(prefers-reduced-data: reduce)").matches) {
  const btn = document.querySelector(".hero-pause");
  let visible = true, paused = false;
  const sync = () => { if (visible && !paused) hv.play().catch(() => {}); else hv.pause(); };
  const start = () => {
    const small = matchMedia("(max-width:720px)").matches ? "-sm" : "";
    for (const type of ["webm", "mp4"]) {
      const s = document.createElement("source");
      s.src = `/video/hero${small}.${type}`; s.type = `video/${type}`;
      hv.append(s);
    }
    hv.muted = true;
    hv.addEventListener("playing", () => { hv.classList.add("on"); if (btn) btn.hidden = false; });
    hv.load();
    new IntersectionObserver(([e]) => { visible = e.isIntersecting; sync(); }).observe(hv);
  };
  btn?.addEventListener("click", () => { paused = !paused; btn.textContent = paused ? "Play video" : "Pause video"; sync(); });
  if (document.readyState === "complete") start();
  else addEventListener("load", start, { once: true });
}
