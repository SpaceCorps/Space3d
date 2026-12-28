---
title: Space3d docs: one page per guide, with a Markdown twin for every page
description: The Space3d documentation moved from one long page to one page per guide, each with a Markdown version for people and AI agents. What changed on space3d.dev and why.
date: 2026-11-28
slug: docs-one-page-per-guide
tags: [docs, agents, release-notes]
---
The Space3d docs have had three shapes. [Pull request #54](https://github.com/SpaceCorps/Space3d/pull/54) rendered every Markdown file in the repository's `src/docs/` folder as its own page. [Pull request #56](https://github.com/SpaceCorps/Space3d/pull/56) then put the nine main guides on one page with a sidebar, scroll tracking, an outline and search. [Pull request #80](https://github.com/SpaceCorps/Space3d/pull/80) goes back to a page per guide, and keeps the one-page version.

## Why we changed it

The one-page version was about 55,000 tokens long, which is more than most AI agents will read in one go, and a person who wants the networking guide does not need the graphics guide in the same document. An agent-readiness audit with [is-agentic](https://is-agentic.com/scan/space3d.dev) flagged the page size, and the fix also helps people who arrive from a search engine on a single topic.

## What it looks like now

- [/docs/](/docs/) is an index: a short introduction and a list of every guide with a one-line summary.
- Each guide is its own page, for example [Getting started](/docs/getting-started/) and [Testing](/docs/testing/), with a sidebar, an outline and an "Edit on GitHub" link.
- [/docs/all/](/docs/all/) keeps the nine guides on one page for readers who prefer to scroll or search in a single place. It is marked `noindex` and points its canonical address at the index so search engines list the per-guide pages.
- Old links with `#section` anchors still work: a small script on the index forwards them to the matching guide.

## Markdown for agents

Every page is also served as Markdown. Send `Accept: text/markdown` to any address, or append `index.md` to a docs path, and you get the Markdown version of the page with a `Vary: Accept` header. The same text is in [llms-full.txt](/llms-full.txt), and [llms.txt](/llms.txt) is the short map of the site. The [For agents page](/agents/) explains when to choose Space3d and which commands to run.

## Related

- The [CLI reference](/cli/) now has its own page.
- All docs pages are in the [sitemap](/sitemap.xml) and in the read-only [docs API](/api/docs.json).
- The source of the docs is [the docs folder on GitHub](https://github.com/SpaceCorps/Space3d/tree/main/src/docs).
