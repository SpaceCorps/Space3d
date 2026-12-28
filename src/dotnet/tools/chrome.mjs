// A headless Chrome over the DevTools protocol, for the tools and measurements.
import { spawn } from "node:child_process";
import { existsSync, mkdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import path from "node:path";

/** CHROME names another one, and CHROME_FLAGS adds to its arguments (a computer without a graphics card). */
const program = process.env.CHROME ?? {
  win32: "C:/Program Files/Google/Chrome/Application/chrome.exe",
  darwin: "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
}[process.platform] ?? "google-chrome";
const more = process.env.CHROME_FLAGS?.split(" ").filter(Boolean) ?? [];

export const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

let profiles = 0;
export async function open(url, out, { width = 1280, height = 800, scale = 1, flags = [] } = {}) {
  out = path.resolve(out); // Chrome has another working folder
  mkdirSync(out, { recursive: true });
  let profile, chrome, socket;
  // On a full computer a Chrome sometimes hangs before it listens: then another one, with another profile.
  for (let tries = 1; !socket; tries++) {
    profile = path.join(out, `chrome-profile-${process.pid}-${++profiles}`);
    chrome = spawn(program, [
      "--headless=new", `--remote-debugging-port=0`, `--user-data-dir=${profile}`, `--window-size=${width},${height}`,
      "--no-first-run", "--no-default-browser-check", "--enable-unsafe-webgpu", "--disable-component-update",
      "--disable-background-networking", "--disable-extensions", "--disable-sync", "--mute-audio", ...more, ...flags, "about:blank",
    ], { stdio: "ignore", windowsHide: true });
    for (let i = 0; !socket && i < 200; i++) {
      // Chrome takes a free port and writes it down, with the path of its socket.
      const [port, where] = existsSync(path.join(profile, "DevToolsActivePort")) ? readFileSync(path.join(profile, "DevToolsActivePort"), "utf8").split("\n") : [];
      if (where) socket = `ws://127.0.0.1:${port}${where.trim()}`;
      else await sleep(200);
    }
    if (socket) break;
    chrome.kill();
    if (tries === 3) throw new Error("chrome did not start");
    await sleep(1000);
    rmSync(profile, { recursive: true, force: true, maxRetries: 10, retryDelay: 500 });
  }
  const ws = new WebSocket(socket);
  await new Promise((r, j) => { ws.onopen = r; ws.onerror = j; });
  let nextId = 1;
  const pending = new Map();
  const lines = [];
  const listeners = new Map();
  const send = (method, params = {}, sessionId) => {
    const id = nextId++;
    ws.send(JSON.stringify({ id, method, params, sessionId }));
    return new Promise((resolve, reject) => pending.set(id, { resolve, reject }));
  };
  const attach = (s) => {
    for (const domain of ["Runtime", "Log"]) send(`${domain}.enable`, {}, s).catch(() => {});
    return send("Target.setAutoAttach", { autoAttach: true, waitForDebuggerOnStart: false, flatten: true }, s).catch(() => {});
  };
  ws.onmessage = ({ data }) => {
    const m = JSON.parse(data);
    if (pending.has(m.id)) {
      const { resolve, reject } = pending.get(m.id);
      pending.delete(m.id);
      return m.error ? reject(new Error(JSON.stringify(m.error))) : resolve(m.result);
    }
    const p = m.params;
    listeners.get(m.method)?.(p);
    if (m.method === "Target.attachedToTarget") { attach(p.sessionId); }
    if (m.method === "Runtime.consoleAPICalled") lines.push(`${p.type}: ${p.args.map((a) => a.value ?? a.description ?? "").join(" ")}`);
    if (m.method === "Runtime.exceptionThrown") lines.push(`EXCEPTION: ${p.exceptionDetails.exception?.description ?? p.exceptionDetails.text}`);
    if (m.method === "Log.entryAdded") lines.push(`${p.entry.level}: ${p.entry.text} ${p.entry.url ?? ""}`);
  };
  const { targetId } = await send("Target.createTarget", { url: "about:blank" });
  const { sessionId: page } = await send("Target.attachToTarget", { targetId, flatten: true });
  await send("Page.enable", {}, page);
  await attach(page);
  const size = (w, h, s = scale) => send("Emulation.setDeviceMetricsOverride", { width: w, height: h, deviceScaleFactor: s, mobile: false }, page);
  await size(width, height);
  await send("Page.navigate", { url }, page);

  const evaluate = async (expression) => {
    const r = await send("Runtime.evaluate", { expression, returnByValue: true, awaitPromise: true }, page);
    if (r.exceptionDetails) throw new Error(r.exceptionDetails.exception?.description ?? r.exceptionDetails.text);
    return r.result.value;
  };
  const down = (code, key, vk, modifiers = 0) => send("Input.dispatchKeyEvent", { type: "rawKeyDown", code, key, windowsVirtualKeyCode: vk, modifiers }, page);
  const up = (code, key, vk, modifiers = 0) => send("Input.dispatchKeyEvent", { type: "keyUp", code, key, windowsVirtualKeyCode: vk, modifiers }, page);
  const key = async (code, k, vk, modifiers = 0, ms = 50) => { await down(code, k, vk, modifiers); await sleep(ms); await up(code, k, vk, modifiers); await sleep(50); };
  const shot = async (name) => {
    const { data } = await send("Page.captureScreenshot", { format: "png" }, page);
    const file = path.resolve(out, name);
    writeFileSync(file, Buffer.from(data, "base64"));
    return file;
  };
  const close = async () => {
    writeFileSync(path.join(out, "console.log"), lines.join("\n") + "\n");
    await send("Browser.close").catch(() => {});
    ws.close();
    await sleep(1500);
    chrome.kill();
    for (let i = 0; i < 40; i++) { try { rmSync(profile, { recursive: true, force: true }); break; } catch { await sleep(500); } }
  };
  const on = (method, what) => listeners.set(method, what);
  return { send, on, page, size, evaluate, down, up, key, shot, close, lines, pid: chrome.pid };
}
