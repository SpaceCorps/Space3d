import { desktop, downloads, releaseData } from "./downloads.mjs";

const snapshot = JSON.parse(document.querySelector("#snapshot").textContent);
const root = document.querySelector("#downloads");
function render(release, hints) {
  // Avoid moving a link once someone has started using the page.
  if (root.contains(document.activeElement) || root.querySelector("details[open]")) return;
  root.innerHTML = downloads(release, desktop(navigator.userAgent, hints));
}
render(snapshot);
async function latest() {
  const res = await fetch("https://api.github.com/repos/SpaceCorps/Space3d/releases/latest", {
    credentials: "omit",
    referrerPolicy: "no-referrer",
    signal: AbortSignal.timeout(4500),
  });
  if (!res.ok) return snapshot;
  const release = releaseData(await res.json());
  // Release workflows upload in stages. Keep the last complete set during a rollout.
  if (
    !release ||
    !snapshot.names.every((n) => release.names.includes(n.replace(snapshot.tag, release.tag)))
  )
    return snapshot;
  return release;
}
const hints = navigator.userAgentData
  ?.getHighEntropyValues?.(["architecture", "bitness"])
  .catch(() => undefined);
Promise.all([latest().catch(() => snapshot), hints]).then(([release, cpu]) => render(release, cpu));
