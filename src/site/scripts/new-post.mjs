// pnpm new-post "Title of the post" [tag1,tag2]  ->  site/content/blog/<date>-<slug>.md with the frontmatter filled in.
import { existsSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { site } from "./lib/render.mjs";

const title = process.argv[2];
if (!title) {
  console.error('usage: pnpm new-post "Post title" [tag1,tag2]');
  process.exit(1);
}
const tags = (process.argv[3] ?? "release-notes").split(",").map((t) => t.trim()).filter(Boolean);
const slug = title.toLowerCase().replace(/[^a-z0-9]+/g, "-").replace(/^-|-$/g, "").slice(0, 70).replace(/-$/, "");
const date = new Date().toISOString().slice(0, 10);
const file = join(site, "content", "blog", `${date}-${slug}.md`);
if (existsSync(file)) {
  console.error(`${file} already exists`);
  process.exit(1);
}
writeFileSync(
  file,
  `---
title: ${title}
description: One or two sentences, 120 to 160 characters, that say what a reader learns. Used for search results and social cards.
date: ${date}
slug: ${slug}
tags: [${tags.join(", ")}]
---
Start the body at the first paragraph: the title comes from the frontmatter, so use \`##\` for headings.

Rules for posts: every claim traces to a pull request, commit or release (link it); no invented numbers or benchmarks;
say what was and was not verified; link the docs, examples and related posts (\`/docs/...\`, \`/play/...\`, \`/blog/...\`).

## What changed

## Why

## Links
`,
);
console.log(`created ${file}`);
