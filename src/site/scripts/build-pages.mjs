// Renders site/content/pages/*.md (frontmatter: title, description, path) to site/<path>/index.html,
// with the site's chrome. These are vite inputs (see vite.config.ts); the directories are generated
// and ignored by git (see site/.gitignore, one line per page path).
import { mkdirSync, readFileSync, readdirSync, rmSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { frontmatter, loadChrome, page, renderMarkdown, site } from "./lib/render.mjs";

const dir = join(site, "content", "pages");
const chrome = loadChrome();
const made = [];
for (const f of readdirSync(dir).filter((x) => x.endsWith(".md")).sort()) {
  const { data, body } = frontmatter(readFileSync(join(dir, f), "utf8"));
  if (!data.title || !data.description) throw new Error(`${f}: needs title and description in its frontmatter`);
  data.path = f.replace(/\.md$/, ""); // the file name is the URL path: /about/ for about.md
  const { html } = renderMarkdown(body, { slug: data.path, lazy: false });
  const out = join(site, data.path, "index.html");
  rmSync(join(site, data.path), { recursive: true, force: true });
  mkdirSync(join(site, data.path), { recursive: true });
  writeFileSync(
    out,
    page(chrome, {
      title: data.title.includes("Space3d") ? data.title : `${data.title} — Space3d`,
      desc: data.description,
      mainClass: "wrap",
      current: `/${data.path}/`,
      inner: `<article class="doc page">${html}</article>`,
    }),
  );
  made.push(data.path);
}
console.log(`pages: ${made.join(", ")}`);
