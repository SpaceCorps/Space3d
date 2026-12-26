# Space3d daily post

One runnable example a day, rendered headless by the engine itself, with a long search-friendly post on https://space3d.dev/blog/.

```
src/scripts/daily.py prepare [--example ID]   render the next example (SPACE3D_SCREENSHOT), write a DRAFT in src/daily/drafts/
(someone writes the post: status: published, then it is moved into src/site/content/blog/ with the image)
src/scripts/daily.py publish                  move every published draft into src/site/content/blog + src/site/public/img/blog, build the blog
```

`examples.json` is the rotation; `state.json` records the last use. Drafts and shots live in `src/daily/` (not built) until published.

## Writing the post (the rules)

Same as the game's (`marketing/daily/README.md` in the game repo): long, SEO-optimised, facts only from sources.

- **900 to 1,400 words**, `##` sections only (no `# ` in the body: the title comes from the front matter), 5 to 8 sections,
  each answering one question a developer would search ("How do I ...", "Why ...", "What does it cost").
- Open with 2 to 3 sentences with the main keyword and what the picture shows.
- Must contain **a code snippet from the example's real source** (copy it from `src/examples/<id>/src`, never write API from memory), a
  command to run it (`cargo run -p <example> --release`) and the headless capture command
  (`SPACE3D_HEADLESS=1920x1080 SPACE3D_SCREENSHOT=out.png SPACE3D_SCREENSHOT_AT_FRAME=N cargo run -p <example> --release`).
- A `## Questions developers ask` section with 3 `###` questions, and a closing `## Try it` with the GitHub link and the docs link.
- Link inside the site: `/docs/` pages for the features, earlier blog posts when related.
- **At least 10 links in the body** (`daily.py publish` refuses fewer): the example's source files on GitHub (`https://github.com/SpaceCorps/Space3d/blob/main/...`),
  2 or more `/docs/` pages, earlier posts in `/blog/` that really relate, the wgpu / glTF / Rust references the text depends on (official docs, Khronos, Wikipedia),
  and the other SpaceCorps sites when relevant (the game: https://play.spacecorps.tech/blog/). Each URL must be one you know exists.
- **One topic, one post.** Never write about an example that already has a post; if the subject overlaps an old post, link to it instead of repeating it.
- Every number, API name and claim must be in the example code or docs. No hype, no emoji, no invented benchmarks.
- Front matter: `title` (<60 chars, keyword first), `description` (120 to 165 chars), `date`, `slug`, `tags: [..]` (include `daily`),
  `image`, `alt`, `image_width`, `image_height`; the script fills the image fields and the draft's machine fields.
- Look at the image before publishing; reject a black, empty or broken frame.

## Entries that are not run by `prepare`

An entry can carry a `note`: it says how the images of an already published post were captured when the topic comes from a
`space3d-render` example binary, the storybook gallery or a server's own output rather than from the ScreenshotPlugin.
Those ids are marked used in `state.json`. Entries without a note (`mobile-android-ios`, `quality-tiers`) are the open topics.

Open entries can carry a `capture` field instead of a `note`: how their images are to be made when `prepare` alone is not enough
(`editor-panels`, `web-size`, `build-speed` are the spare topics added on 2026-12-09; city-demo and shield-demo already had posts on 2026-11-28 and 2026-11-21 and are marked used).
