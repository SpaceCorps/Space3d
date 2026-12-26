// The words and the numbers of the /pricing/ page, rendered by scripts/build-pricing.mjs.
// Every price, credit count and percentage is written ONCE, in PLANS and TOPUP, and all the copy below is
// built from them, so the cards, the sections and the FAQ cannot disagree. The plans themselves are
// enforced by Space3d Studio (the repo SpaceCorps/space3d-studio); change both together.
//
// Decided (owner, 2026-12-20): Free $0, Pro $99 and Studio $499 a month. AI is sold and shown in credits:
// Free none, Pro 1,000 a month, Studio 5,000 a month; an extra seat adds 500 (Pro, $49) or 2,500 (Studio,
// $249) a month and every seat has its own credits and key. Top-ups are $10 per 100 credits on a paid plan.
// Credits roll over while subscribed and end with the subscription. A credit is about five US cents of
// model usage at the model provider's price. Our cut of game sales in the Store: 5% / 3% / 1%.
//
// Paid games are not open yet (the Store has no payment keys), so the page says "once paid games open".
// Change that wording when the owner switches selling on. Store accounts are also by invitation until then.

export const num = (n) => n.toLocaleString("en-US");
export const usd = (n) => `$${num(n)}`;

export const PLANS = [
  { id: "free", name: "Free", tagline: "Build and publish, bring your own agent", price: 0, credits: 0, cut: 5 },
  { id: "pro", name: "Pro", tagline: "The Studio agent builds games with you", price: 99, credits: 1000, cut: 3, seat: { price: 49, credits: 500 }, popular: true },
  { id: "studio", name: "Studio", tagline: "For teams that ship games", price: 499, credits: 5000, cut: 1, seat: { price: 249, credits: 2500 } },
];
export const TOPUP = { price: 10, credits: 100 };
const [free, pro, studio] = PLANS;

export const PAGE = {
  title: "Pricing",
  description: `Free, Pro at ${usd(pro.price)} and Studio at ${usd(studio.price)} a month. AI is paid in credits, the Store is on every plan, and the Space3d engine stays free and open source.`,
  eyebrow: "Space3d Studio",
  lead: "Start free. Upgrade when you want an AI agent that builds games with you, paid for in credits.",
};

/** What each plan lists under its price (inline HTML). The first line of Pro and Studio is bold. */
export const FEATURES = {
  free: [
    "Editor, web preview and share link",
    "Publish to the Store, where people can play it in their browser (by invitation for now)",
    `Once paid games open, we keep ${free.cut}% of each sale`,
    'Connect your own coding agent through MCP (<a href="/claude-code.html">Claude Code</a> and others)',
  ],
  pro: [
    { lead: "Everything in Free, plus" },
    "The Studio agent, with any model we serve",
    "Credits roll over while you are subscribed",
    `Top up at ${usd(TOPUP.price)} per ${num(TOPUP.credits)} credits`,
    `Once paid games open, we keep ${pro.cut}% of each sale`,
    `Extra seats at ${usd(pro.seat.price)} a month, each with its own ${num(pro.seat.credits)} credits a month`,
  ],
  studio: [
    { lead: "Everything in Pro, plus" },
    `${num(studio.credits)} credits a month`,
    `Once paid games open, we keep only ${studio.cut}% of each sale`,
    `Extra seats at ${usd(studio.seat.price)} a month, each with its own ${num(studio.seat.credits)} credits a month`,
  ],
};

/** The small words of the layout. */
export const UI = {
  popular: "Recommended",
  cta: "Get started",
  noCredits: "No AI credits",
  perMonth: "/ month",
  creditsPerMonth: "credits / month",
};

export const CREDITS = {
  eyebrow: "Credits",
  title: "How credits work",
  lead: "The Studio agent spends credits as it works. Credits are how AI is measured, sold and shown in Studio.",
  cards: [
    {
      icon: "spark",
      title: "What a credit is",
      text: "About five US cents of model usage, at the model provider's price. A cheaper model costs fewer credits for the same work, so it stretches further.",
    },
    {
      icon: "loop",
      title: "Credits roll over",
      text: "Credits you do not use stay with you while you are subscribed. They end if you cancel.",
    },
    {
      icon: "plus",
      title: "Top up any time",
      text: `Running low before the month is out? Top up at ${usd(TOPUP.price)} per ${num(TOPUP.credits)} credits on any paid plan.`,
    },
    {
      icon: "users",
      title: "Every seat has its own",
      text: "Each seat has its own credits and its own AI key, so one person's work does not use up another's.",
    },
  ],
};

export const SALES = {
  eyebrow: "The Store",
  title: "What we keep of your game sales",
  lead: "Paid games are not open yet. Once they are, we keep a share of each sale, and a bigger plan makes our share smaller. Card fees and sales tax also come out of your side. Publishing to the Store, where people can play your game in their browser, is on every plan; Store accounts are by invitation for now.",
};

export const SEATS = {
  eyebrow: "Seats",
  title: "Seats and teams",
  lead: "Your plan includes you. Add a seat for each person who joins. Each seat has its own credits and its own AI key.",
  seatName: (plan) => `Extra seat on ${plan.name}`,
  credits: "credits / month, each seat",
};

/** Markdown answers. [question, answer] */
export const FAQ = [
  [
    "What is Space3d Studio?",
    `Space3d Studio is the hosted way to make web games with the Space3d engine: an editor, a web preview, a share link and publishing to the Store. On a paid plan the Studio agent builds with you. On Free you connect your own agent.`,
  ],
  [
    "What is a credit?",
    `A credit is how Studio measures and sells AI. One credit is about five US cents of model usage, at the model provider's price. A cheaper model uses fewer credits for the same work, so choosing one makes your credits go further.`,
  ],
  [
    "Do credits roll over?",
    `Yes, while you are subscribed: the credits you do not use this month are still there next month. They end if you cancel.`,
  ],
  [
    "What if I run out of credits?",
    `Top up at ${usd(TOPUP.price)} per ${num(TOPUP.credits)} credits on Pro or Studio, or pick a cheaper model so the credits you have last longer. Your monthly credits come back every month.`,
  ],
  [
    "Which models can the agent use?",
    `Any model we serve. You pick the model in the chat, and a cheaper model costs fewer credits for the same work.`,
  ],
  [
    "What does the Store cut mean?",
    `It is the share of each sale of your game in the Store that we keep: ${free.cut}% on Free, ${pro.cut}% on Pro and ${studio.cut}% on Studio. Paid games are not open yet, so nothing is sold or kept today. Card fees and sales tax also come out of your side. A Pro or Studio cut applies to the Store organization you link to your plan. Publishing to the Store, where people can play your game in their browser, is on every plan.`,
  ],
  [
    "Can I use my own agent on Free?",
    `Yes. On Free you connect your own coding agent, such as [Claude Code](/claude-code.html), to Studio through MCP. You bring the agent, so it uses no Studio credits. The Studio agent, and the credits that pay for it, start on Pro.`,
  ],
  [
    "Do you charge per seat?",
    `A plan includes your own seat. Add people with extra seats: ${usd(pro.seat.price)} a month on Pro and ${usd(studio.seat.price)} a month on Studio. Each extra seat comes with its own credits (${num(pro.seat.credits)} a month on Pro, ${num(studio.seat.credits)} on Studio) and its own AI key.`,
  ],
  [
    "What happens if I cancel?",
    `You can cancel any time. You go back to Free and keep your games. Your credits end with the subscription.`,
  ],
  [
    "Is the engine free?",
    `Yes. The Space3d engine is free and open source under the Apache-2.0 licence, and you can build with it without Studio. Read the [docs](/docs/) or see the [source on GitHub](https://github.com/SpaceCorps/Space3d).`,
  ],
];

export const FAQ_HEAD = {
  eyebrow: "FAQ",
  title: "Frequently asked questions",
  lead: "Not answered here? Read the [docs](/docs/) or [get in touch](/contact/).",
};

export const BAND = {
  title: "Create a free account",
  text: "Start on Free with the editor, the web preview and the share link. Add the Studio agent when you want an AI to build with you.",
  cta: "Get started",
  more: ["Read the docs", "/docs/"],
};
