// Static, read-only JSON for agents: /api/examples.json, /openapi.json (describing exactly the
// static files the site serves, no more), /.well-known/api-catalog, /.well-known/agent-skills/index.json
// and the JSON error bodies nginx returns for unknown /api/* paths. Output goes to public/ (git-ignored).
import { createHash } from "node:crypto";
import { mkdirSync, readFileSync, writeFileSync, existsSync } from "node:fs";
import { join } from "node:path";
import { GH, ORIGIN, site } from "./lib/render.mjs";

const pub = join(site, "public");
const write = (rel, data) => {
  const p = join(pub, rel);
  mkdirSync(join(p, ".."), { recursive: true });
  writeFileSync(p, typeof data === "string" ? data : JSON.stringify(data, null, 2) + "\n");
};

const examples = JSON.parse(readFileSync(join(site, "examples.json"), "utf8")).map((e) => ({
  id: e.id,
  title: e.title,
  description: e.blurb,
  controls: e.controls,
  playUrl: `${ORIGIN}/play/${e.path ?? e.id}/`,
  sourceUrl: `${GH}/tree/main/src/examples/${e.id}`,
}));
write("api/examples.json", { count: examples.length, examples });

const errorBody = (status, code, message) => ({
  error: { status, code, message, hint: `See ${ORIGIN}/openapi.json for the endpoints that exist, or ${ORIGIN}/llms.txt for a map of the site.` },
});
write("api/error-404.json", errorBody(404, "not_found", "No such API resource. This site serves a small read-only set of static JSON files."));

const errorSchema = {
  type: "object",
  required: ["error"],
  properties: {
    error: {
      type: "object",
      required: ["status", "code", "message"],
      properties: {
        status: { type: "integer", description: "HTTP status code." },
        code: { type: "string", description: "Machine-readable error code, e.g. not_found." },
        message: { type: "string", description: "What went wrong." },
        hint: { type: "string", description: "Where to look next." },
      },
    },
  },
};
const errRef = { description: "Error", content: { "application/json": { schema: { $ref: "#/components/schemas/Error" } } } };
const hasDocs = existsSync(join(pub, "api", "docs.json"));
const hasPosts = existsSync(join(pub, "api", "posts.json"));

const paths = {
  "/api/examples.json": {
    get: {
      operationId: "listExamples",
      summary: "List the playable examples",
      description: "Every example that runs in the browser at space3d.dev/play/<id>/, with its title, description, controls and source link.",
      responses: {
        200: { description: "The examples", content: { "application/json": { schema: { $ref: "#/components/schemas/ExampleList" } } } },
        404: errRef,
      },
    },
  },
};
if (hasDocs)
  paths["/api/docs.json"] = {
    get: {
      operationId: "listDocs",
      summary: "List the documentation pages",
      description: "Every documentation page with its title, summary, URL and the URL of its Markdown twin.",
      responses: {
        200: { description: "The docs", content: { "application/json": { schema: { $ref: "#/components/schemas/DocList" } } } },
        404: errRef,
      },
    },
  };
if (hasPosts)
  paths["/api/posts.json"] = {
    get: {
      operationId: "listPosts",
      summary: "List the blog posts",
      description: "Every blog post, newest first, with its title, description, date, tags and URLs.",
      responses: {
        200: { description: "The posts", content: { "application/json": { schema: { $ref: "#/components/schemas/PostList" } } } },
        404: errRef,
      },
    },
  };

const schemas = {
  Error: errorSchema,
  Example: {
    type: "object",
    required: ["id", "title", "description", "playUrl"],
    properties: {
      id: { type: "string", description: "Example id, also its directory under examples/." },
      title: { type: "string" },
      description: { type: "string" },
      controls: { type: "string", description: "Keyboard, mouse and touch controls." },
      playUrl: { type: "string", format: "uri", description: "Page that runs the example in a browser." },
      sourceUrl: { type: "string", format: "uri", description: "The example's source on GitHub." },
    },
  },
  ExampleList: {
    type: "object",
    required: ["count", "examples"],
    properties: { count: { type: "integer" }, examples: { type: "array", items: { $ref: "#/components/schemas/Example" } } },
  },
  DocEntry: {
    type: "object",
    required: ["slug", "title", "url"],
    properties: {
      slug: { type: "string" },
      title: { type: "string" },
      description: { type: "string" },
      url: { type: "string", format: "uri" },
      markdown: { type: "string", format: "uri", description: "Same page as Markdown." },
    },
  },
  DocList: {
    type: "object",
    properties: { count: { type: "integer" }, docs: { type: "array", items: { $ref: "#/components/schemas/DocEntry" } } },
  },
  PostEntry: {
    type: "object",
    required: ["slug", "title", "date", "url"],
    properties: {
      slug: { type: "string" },
      title: { type: "string" },
      description: { type: "string" },
      date: { type: "string", format: "date" },
      tags: { type: "array", items: { type: "string" } },
      url: { type: "string", format: "uri" },
      markdown: { type: "string", format: "uri" },
    },
  },
  PostList: {
    type: "object",
    properties: { count: { type: "integer" }, posts: { type: "array", items: { $ref: "#/components/schemas/PostEntry" } } },
  },
};

// Inline every $ref under `paths` so each operation carries its full typed schema (tools that build
// function-calling definitions read the operation, not components). `components` stays for humans.
const inline = (o, seen = []) => {
  if (Array.isArray(o)) return o.map((x) => inline(x, seen));
  if (o && typeof o === "object") {
    if (o.$ref) {
      const name = o.$ref.split("/").pop();
      return seen.includes(name) ? {} : inline(schemas[name], [...seen, name]);
    }
    return Object.fromEntries(Object.entries(o).map(([k, v]) => [k, inline(v, seen)]));
  }
  return o;
};
const typedPaths = inline(paths);

write("openapi.json", {
  openapi: "3.1.0",
  info: {
    title: "Space3d site data",
    version: "1.0.0",
    summary: "Read-only static JSON describing the Space3d examples, docs and blog.",
    description:
      "space3d.dev is a static site. These files are generated at build time and served unchanged; there is no server-side API, no authentication and no writes. Unknown /api/ paths return a JSON error with status 404. The engine itself is driven through the space3d command-line tool, documented at /cli/.",
    contact: { name: "SpaceCorps", url: `${ORIGIN}/contact/`, email: "support@spacecorpstechnology.com" },
    license: { name: "Apache-2.0", identifier: "Apache-2.0" },
  },
  servers: [{ url: ORIGIN }],
  externalDocs: { description: "Documentation", url: `${ORIGIN}/docs/` },
  paths: typedPaths,
  components: { schemas },
});

write(".well-known/api-catalog", {
  linkset: [
    {
      anchor: `${ORIGIN}/api/`,
      "service-desc": [{ href: `${ORIGIN}/openapi.json`, type: "application/json" }],
      "service-doc": [{ href: `${ORIGIN}/docs/`, type: "text/html" }],
      describedby: [{ href: `${ORIGIN}/llms.txt`, type: "text/plain" }],
    },
  ],
});

const skill = readFileSync(join(pub, "claude", "SKILL.md"));
write(".well-known/agent-skills/index.json", {
  $schema: "https://schemas.agentskills.io/discovery/0.2.0/schema.json",
  skills: [
    {
      name: "space3d-game",
      type: "skill-md",
      description: "Build, test and screenshot Space3d (Rust 3D engine) games from Claude Code and other agents.",
      url: `${ORIGIN}/claude/SKILL.md`,
      digest: "sha256:" + createHash("sha256").update(skill).digest("hex"),
    },
  ],
});
console.log(`api: ${examples.length} examples, openapi (${Object.keys(paths).length} paths)`);
