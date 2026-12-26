// node tools/measure/all.mjs <space3d CLI> <project made from the 3d template> [names]: every measurement, one after
// the other and nothing beside them. Waits up to ten minutes before each for a moment when the computer is half free.
// With FIRST=1 it does not wait but puts itself before the work of others (first.ps1), for a computer that is never free.
import { spawn, spawnSync } from "node:child_process";
import path from "node:path";
import { sleep } from "../chrome.mjs";
import { load, say } from "./common.mjs";

const [cli, project, ...names] = process.argv.slice(2);
// Where C# and Rust are compared, both sides follow each other directly.
const all = [["ticks"], ["steer"], ["change"], ["rust", cli, project], ["start", path.join(project, "dist/release")], ["minute"], ["churn", "6"], ["break"], ["ticks", "4"]];
const first = Boolean(process.env.FIRST);
const helper = first && spawn("powershell", ["-NoProfile", "-ExecutionPolicy", "Bypass", "-File", "tools/measure/first.ps1", String(process.pid)], { stdio: "inherit", windowsHide: true });
for (const [name, ...given] of all.filter(([name]) => !names.length || names.includes(name))) {
  const start = Date.now();
  let now;
  load();
  do {
    await sleep(10000);
    now = load();
  } while (!first && now > 50 && Date.now() - start < 600000);
  say("all.txt", `${new Date().toISOString()} ${name} ${given.at(-1) ?? ""}: begins at CPU ${now} % busy${first ? ", before the work of others (priority High)" : ""}, after waiting ${Math.round((Date.now() - start) / 1000)} s`);
  const { status } = spawnSync(process.execPath, [`tools/measure/${name}.mjs`, ...given], { stdio: "inherit", windowsHide: true });
  if (status) say("all.txt", `${name} FAILED with ${status}`);
}
if (helper) helper.kill(); // it waits for us, and node for it
