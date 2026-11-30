# Space3d docs: one page per guide, with a Markdown twin for every page

*November 28, 2026 · tags: docs, agents, release-notes · https://space3d.dev/blog/docs-one-page-per-guide/*

The Space3d docs have had three shapes. [Pull request #54](https://github.com/SpaceCorps/Space3d/pull/54) rendered every Markdown file in the repository's `docs/` folder as its own page. [Pull request #56](https://github.com/SpaceCorps/Space3d/pull/56) then put the nine main guides on one page with a sidebar, scroll tracking, an outline and search. [Pull request #80](https://github.com/SpaceCorps/Space3d/pull/80) goes back to a page per guide, and keeps the one-page version.

## Why we changed it

The one-page version was about 55,000 tokens long, which is more than most AI agents will read in one go, and a person who wants the networking guide does not need the graphics guide in the same document. An agent-readiness audit with [is-agentic](https://is-agentic.com/scan/space3d.dev) flagged the page size, and the fix also helps people who arrive from a search engine on a single topic.

## What it looks like now

- [/docs/](https://space3d.dev/docs/) is an index: a short introduction and a list of every guide with a one-line summary.
- Each guide is its own page, for example [Getting started](https://space3d.dev/docs/getting-started/) and [Testing](https://space3d.dev/docs/testing/), with a sidebar, an outline and an "Edit on GitHub" link.
- [/docs/all/](https://space3d.dev/docs/all/) keeps the nine guides on one page for readers who prefer to scroll or search in a single place. It is marked `noindex` and points its canonical address at the index so search engines list the per-guide pages.
- Old links with `#section` anchors still work: a small script on the index forwards them to the matching guide.

## Markdown for agents

Every page is also served as Markdown. Send `Accept: text/markdown` to any address, or append `index.md` to a docs path, and you get the Markdown version of the page with a `Vary: Accept` header. The same text is in [llms-full.txt](https://space3d.dev/llms-full.txt), and [llms.txt](https://space3d.dev/llms.txt) is the short map of the site. The [For agents page](https://space3d.dev/agents/) explains when to choose Space3d and which commands to run.

## Related

- The [CLI reference](https://space3d.dev/cli/) now has its own page.
- All docs pages are in the [sitemap](https://space3d.dev/sitemap.xml) and in the read-only [docs API](https://space3d.dev/api/docs.json).
- The source of the docs is [the docs folder on GitHub](https://github.com/SpaceCorps/Space3d/tree/main/docs).

## Related posts

- [Build a Rust game with Claude Code: the Space3d setup from zero](https://space3d.dev/blog/claude-code-setup-from-zero/)
- [city_demo: fog, SSAO and screen-space reflections in a Rust wgpu renderer](https://space3d.dev/blog/city-demo-fog-ssao-ssr/)
- [Fixing flaky Rust tests at the root: WebSocket close resets and f32 particle pre-aging](https://space3d.dev/blog/fixing-flaky-tests-at-the-root/)
