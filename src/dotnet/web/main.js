// The page of one game: `game.json` names its files. With `?live` it plays each new build at once.
import * as engine from "./engine.js";
import { dotnet } from "./_framework/dotnet.js";
import { load } from "./loader.js";

const status = document.getElementById("status");
const error = document.getElementById("error");
let over = false; // nothing can play in this page any more
const show = (text, isOver = false) => {
  over ||= isOver;
  error.textContent = text;
  error.hidden = !text;
  if (text) console.error(text);
};
/** Something is wrong, and the game plays on. */
const note = (text) => error.textContent.includes(text) || show([error.textContent, text].filter(Boolean).join("\n"));
// The engine itself broke, in a frame of its own: nobody else would say it.
addEventListener("error", ({ error: err }) => {
  if (err instanceof WebAssembly.RuntimeError) show(`The engine stopped: ${err.message}. The page has to be loaded again.`, true);
});
// The page around this one notices when it hangs, see watch.js.
if (parent !== window) setInterval(() => parent.postMessage({ space3d: "alive" }, "*"), 500);

const asked = new URLSearchParams(location.search);
const game = new URL(asked.get("game") ?? "game/", location.href);
// The dll of a game runs with all that the page's origin keeps, a player's account among it. So neither a link nor a
// game.json makes the page take a file of a game from another origin.
const own = (url) => {
  if (new URL(url).origin !== location.origin) throw new Error(`${url} is of another origin than this page, which plays only a game of its own.`);
  return url;
};
/** The answer for a file of the game. */
const get = async (path) => {
  const answer = await fetch(own(new URL(path, game)));
  // A redirect may have led away. (`mode: "same-origin"` would not do: a sandboxed frame has no origin of its own.)
  if (answer.redirected) own(answer.url);
  if (!answer.ok) throw new Error(`${path}: ${answer.status}`);
  return answer;
};
const bytes = async (path) => new Uint8Array(await (await get(path)).arrayBuffer());
const have = new Map();

/** Fetch what is new in this build, then start the game. */
async function play(space3d) {
  const answer = await get("game.json");
  const about = await answer.json();
  // A game server marks its own pages: its player API is where they are, at whatever name and port.
  const served = answer.headers.has("x-space3d-player-api") ? location.origin : undefined;
  if (about.bundle !== bundle.id)
    throw new Error(`This game was compiled for another bundle of the engine (${about.bundle}) than this page has (${bundle.id}). Compile it again, or play it with its own bundle.`);
  await Promise.all(Object.entries(about.files).map(async ([path, version]) => {
    if (have.get(path) === version) return;
    const file = await bytes(`${path}?v=${version}`);
    have.set(path, version);
    if (path === about.dll) space3d.dll = file;
    else if (path === about.lines) space3d.lines = JSON.parse(new TextDecoder().decode(file));
    else space3d.file(path, file);
  }));
  show("");
  document.title = about.title ?? "Space3d";
  // A multiplayer game joins the server of ?server=, or else the one its code or game.json names, or else the one
  // that serves this page, as ?name=.
  space3d.play(space3d.dll, about.seed ?? 1, space3d.lines,
    { server: asked.get("server"), name: asked.get("name"), gameServer: about.server ?? served, origin: location.origin });
}

let bundle;
try {
  bundle = await (await fetch(new URL("bundle.json", import.meta.url))).json();
  const space3d = await load({ engine, dotnet, onError: show, onProblem: note });
  window.halves = space3d; // for the tools (`window.space3d` is the canvas)
  await play(space3d);
  status.remove();
  if (asked.has("live")) {
    const news = new EventSource("changes");
    news.onmessage = ({ data }) => {
      const { ok, messages } = JSON.parse(data);
      if (ok && over) location.reload();
      // What a multiplayer game shares is part of the engine's start: then the whole page begins again.
      else if (ok) play(space3d).catch((err) => err.reload ? location.reload() : show(String(err.message ?? err)));
      else show(messages.join("\n")); // the old game plays on
    };
  }
} catch (err) {
  status.remove();
  show(String(err.message ?? err));
}
