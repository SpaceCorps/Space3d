// Space3d Studio launch catalogue. Keep in sync with services/api/src/plans.rs
// in SpaceCorps/space3d-studio. All dollar prices are before applicable taxes.
export const num = (n) => n.toLocaleString("en-US");
export const usd = (n) => "$" + num(n);

export const PLANS = [
  { id: "free", name: "Free", tagline: "Try the editor and bring your own agent.", price: 0, credits: 0, minutes: 500, storage: 1, games: 0 },
  { id: "creator", name: "Creator", tagline: "Publish your first games on Hangar.", price: 19, credits: 10, minutes: 3000, storage: 10, games: 2, traffic: 100, cut: 20 },
  { id: "pro", name: "Pro", tagline: "Ship frequent updates with your team.", price: 99, credits: 100, minutes: 12000, storage: 50, games: 10, traffic: 500, cut: 15, seat: { price: 49, credits: 50 }, popular: true },
  { id: "studio", name: "Studio", tagline: "Run a growing catalogue of games.", price: 499, credits: 500, minutes: 60000, storage: 250, games: 50, traffic: 2000, cut: 10, seat: { price: 199, credits: 200 } },
];

export const PACKS = [[10, 10], [25, 24], [50, 45], [100, 85], [250, 210], [500, 400]];
export const MINUTE_USD = 0.02;

export const PAGE = {
  title: "Studio pricing",
  description: "Build and preview a game for free. Compare Space3d Studio plans for AI, priority builds and publishing games on Hangar.",
  eyebrow: "Space3d Studio",
  lead: "Start building for free. Paid plans are coming soon with AI credits, more priority minutes and publishing on Hangar.",
};

export const FEATURES = Object.fromEntries(PLANS.map((p) => [p.id, [
  num(p.minutes) + " priority minutes / mo",
  "Free standard queue",
  p.storage + " GB storage",
  ...(p.games ? [
    "Publish up to " + p.games + " games",
    num(p.traffic) + " GB monthly distribution",
    p.cut + "% commission on paid games",
  ] : [
    "Private previews and project export",
    'Connect <a href="/claude-code.html">your own coding agent</a>',
  ]),
  ...(p.seat ? ["Add seats for " + usd(p.seat.price) + " each per month"] : []),
]]));

export const UI = {
  popular: "Recommended",
  cta: "Start free",
  noCredits: "Bring your own AI",
  perMonth: "/ month",
  creditsPerMonth: "AI credits / month",
};

export const CREDITS = {
  eyebrow: "Builds and AI",
  title: "One balance for priority builds",
  lead: "Priority builds use your balance by the second. You can save your minutes by choosing the free queue. Waiting time is always free.",
  cards: [
    { icon: "spark", title: "Skip the free queue", text: "Priority puts your builds ahead of standard work. Extra minutes cost " + usd(MINUTE_USD) + " each, sold in packs of 500 for " + usd(500 * MINUTE_USD) + "." },
    { icon: "loop", title: "Keep building for free", text: "When your balance runs out, standard builds run as spare capacity becomes available. Fair use applies. There is no automatic top-up." },
    { icon: "plus", title: "Choose your model", text: "The Studio agent spends two AI credits per dollar of provider usage. Compare models to make your balance go further." },
    { icon: "users", title: "Share with your team", text: "Your team shares the plan's priority minutes. Each paid seat gets a separate AI key and its own monthly AI credits." },
  ],
};

export const PACK_HEAD = {
  eyebrow: "One-time top-ups",
  title: "AI credit packs",
  lead: "Each credit covers $0.50 of provider usage. Unspent purchased credits stay on your account and can be used on a paid plan.",
};

export const SALES = {
  eyebrow: "Hangar",
  title: "Keep more of every sale",
  lead: "Paid publishing is coming soon. The commission below applies to each pre-tax sale and includes payment processing. The minimum commission is $1 and the minimum paid game price is $4.99. You can publish free games on any paid plan.",
};

export const SEATS = {
  eyebrow: "Teams",
  title: "Add a teammate",
  lead: "Each plan includes one seat. Add more seats to Pro and Studio when your team grows.",
  seatName: (plan) => "Extra seat on " + plan.name,
  credits: "AI credits / month",
};

export const FAQ = [
  ["What can I do for free?", "Use the editor, preview your game privately and export your project. The [Space3d engine](https://github.com/SpaceCorps/Space3d) stays free and open source. Public hosting on Hangar requires a paid plan."],
  ["Can I use my own agent?", "Yes. Connect your coding agent through MCP on any plan. [See how to connect Claude Code](/claude-code.html). Your own agent uses no Studio AI credits."],
  ["What happens to unused minutes and credits?", "Included priority minutes reset each month. Included AI credits roll over while you stay subscribed. Purchased minutes and credits do not expire. Using purchased AI credits requires an active paid plan."],
  ["What does a priority minute cover?", "A minute covers 60 seconds of execution for one eligible build. Two simultaneous builds that take a minute each use two minutes. Priority affects queue order. Start times depend on capacity."],
  ["What does publishing include?", "When publishing opens, link your Hangar publisher organization to host web games and distribute downloads. Dedicated multiplayer servers are outside the plan. Prices are in US dollars before applicable taxes."],
];

export const FAQ_HEAD = {
  eyebrow: "FAQ",
  title: "Frequently asked questions",
  lead: "Read the [docs](/docs/) or [get in touch](/contact/).",
};

export const BAND = {
  title: "Build your first game",
  text: "Try Studio now. Paid plans and top-ups will open later.",
  cta: "Start free",
  more: ["Read the docs", "/docs/"],
};
