// Renders the /pricing/ page: site/pricing/index.html, a vite input (see vite.config.ts) that git ignores.
// The words and numbers are in content/pricing.mjs; the look is src/pricing.css. It is a designed page,
// so it is made from structured data here instead of from markdown like the other content pages.
import { mkdirSync, rmSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { BAND, CREDITS, FAQ, FAQ_HEAD, FEATURES, PAGE, PACKS, PACK_HEAD, PLANS, SALES, SEATS, UI, num, usd } from "../content/pricing.mjs";
import { esc, loadChrome, page, renderMarkdown, site } from "./lib/render.mjs";

// Every call to action goes to the sign-up of Studio. @STUDIO_URL@ is swapped for its address by the build.
const SIGNUP = "@STUDIO_URL@/#/signup";

const icon = (paths, fill = "none") =>
  `<svg viewBox="0 0 24 24" fill="${fill}" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">${paths}</svg>`;
const ICON = {
  check: icon('<path d="M20 6 9 17l-5-5"/>'),
  spark: icon('<path d="M12 3l1.8 5.2L19 10l-5.2 1.8L12 17l-1.8-5.2L5 10l5.2-1.8z"/><path d="M19 15l.7 2 2 .7-2 .7-.7 2-.7-2-2-.7 2-.7z"/>'),
  loop: icon('<path d="M21 12a9 9 0 0 0-15.5-6.2L3 8"/><path d="M3 3v5h5"/><path d="M3 12a9 9 0 0 0 15.5 6.2L21 16"/><path d="M16 16h5v5"/>'),
  plus: icon('<circle cx="12" cy="12" r="9"/><path d="M12 8v8M8 12h8"/>'),
  users: icon('<circle cx="9" cy="8" r="3.5"/><path d="M2.5 20a6.5 6.5 0 0 1 13 0M16 4.6a3.5 3.5 0 0 1 0 6.8M18 14.2a6.5 6.5 0 0 1 3.5 5.8"/>'),
};

const md = (text) => renderMarkdown(text, { slug: "pricing", lazy: false }).html.trim();
const head = (id, { eyebrow, title, lead }) =>
  `<div class="s-head"><p class="eyebrow">${esc(eyebrow)}</p><h2 id="${id}">${esc(title)}</h2>${lead ? `<p>${lead}</p>` : ""}</div>`;

const features = (id) =>
  FEATURES[id]
    .map((f) => (typeof f === "string" ? `<li>${ICON.check}<span>${f}</span></li>` : `<li class="lead-in">${ICON.check}<span>${f.lead}</span></li>`))
    .join("\n");

const planCard = (plan) => `<article class="plan${plan.popular ? " popular" : ""}">
<div class="plan-head">
<div class="plan-top"><h3>${plan.name}</h3>${plan.popular ? `<p class="plan-badge">${UI.popular}</p>` : ""}</div>
<p class="plan-tag">${plan.tagline}</p>
<p class="plan-price"><span class="amount">${usd(plan.price)}</span>${plan.price ? ` <span class="per">${UI.perMonth}</span>` : ""}</p>
<div class="plan-buy">
${
  plan.credits
    ? `<p class="credits-pill">${ICON.spark}<span><strong>${num(plan.credits)}</strong> ${UI.creditsPerMonth}</span></p>`
    : `<p class="credits-pill none">${ICON.spark}<span>${UI.noCredits}</span></p>`
}
<a class="btn plan-cta${plan.popular ? "" : " o"}" href="${SIGNUP}" aria-label="${UI.cta} in Studio from ${plan.name}">${UI.cta}</a>
</div>
</div>
<ul class="plan-list">
${features(plan.id)}
</ul>
</article>`;

const inner = `<section class="pr-hero" aria-labelledby="pr-title">
<p class="eyebrow"><span class="dot"></span>${esc(PAGE.eyebrow)}</p>
<h1 id="pr-title">${esc(PAGE.title)}</h1>
<p class="lead">${esc(PAGE.lead)}</p>
</section>

<section aria-labelledby="plans-title">
<h2 id="plans-title" class="sr">Plans</h2>
<div class="plans">
${PLANS.map(planCard).join("\n")}
</div>
</section>

<section class="s" id="credits" aria-labelledby="credits-title">
${head("credits-title", CREDITS)}
<div class="pr-grid">
${CREDITS.cards.map((c) => `<article class="pr-card"><span class="ico">${ICON[c.icon]}</span><h3>${esc(c.title)}</h3><p>${esc(c.text)}</p></article>`).join("\n")}
</div>
</section>

<section class="s" id="packs" aria-labelledby="packs-title">
${head("packs-title", PACK_HEAD)}
<dl class="packs">
${PACKS.map(([credits, price]) => `<div><dt>${credits} credits</dt><dd>${usd(price)}</dd><dd>${credits === price ? "Base price" : "Save " + Math.round(100 * (1 - price / credits)) + "%"}</dd></div>`).join("\n")}
</dl>
</section>

<section class="s" id="sales" aria-labelledby="sales-title">
${head("sales-title", SALES)}
<dl class="sales">
${PLANS.filter((p) => p.cut).map((p) => `<div><dt>${p.name}</dt><dd>${p.cut}%</dd></div>`).join("\n")}
</dl>
</section>

<section class="s" id="seats" aria-labelledby="seats-title">
${head("seats-title", SEATS)}
<div class="seats">
${PLANS.filter((p) => p.seat)
  .map(
    (p) => `<article class="pr-card">
<h3>${esc(SEATS.seatName(p))}</h3>
<p class="plan-price"><span class="amount">${usd(p.seat.price)}</span> <span class="per">${UI.perMonth}</span></p>
<p class="credits-pill">${ICON.spark}<span><strong>${num(p.seat.credits)}</strong> ${SEATS.credits}</span></p>
</article>`,
  )
  .join("\n")}
</div>
</section>

<section class="s faq" id="faq" aria-labelledby="faq-title">
<div class="faq-grid">
${head("faq-title", { ...FAQ_HEAD, lead: md(FAQ_HEAD.lead).replace(/^<p>|<\/p>$/g, "") })}
<div class="faq-list">
${FAQ.map(([q, a], i) => `<details${i === 0 ? " open" : ""}><summary>${esc(q)}</summary><div class="faq-a">${md(a)}</div></details>`).join("\n")}
</div>
</div>
</section>

<section class="band space" aria-labelledby="band-title">
<h2 id="band-title">${esc(BAND.title)}</h2>
<p>${esc(BAND.text)}</p>
<div class="cta"><a class="btn" href="${SIGNUP}">${BAND.cta}</a>
<a class="btn o" href="${BAND.more[1]}">${BAND.more[0]}</a></div>
</section>`;

const dir = join(site, "pricing");
rmSync(dir, { recursive: true, force: true });
mkdirSync(dir, { recursive: true });
writeFileSync(
  join(dir, "index.html"),
  page(loadChrome({ docs: false }), {
    title: `${PAGE.title} — Space3d`,
    desc: PAGE.description,
    head: '<link rel="stylesheet" href="/src/pricing.css">',
    mainClass: "pricing wrap",
    current: "/pricing/",
    inner,
  }),
);
console.log("pricing: 1 page");
