// For the page around a game (a preview in a closed frame): notices that the game hangs, and starts it anew.
// Nothing in the game's own page can do that: a loop that never ends blocks all of it.
//
// The frame must run in another process than this page, or this page hangs too: another site
// (games.example.com is the SAME site as example.com), or `sandbox` without `allow-same-origin`.

/**
 * Watch the game in `frame`. It says that it is alive twice a second (main.js); when it has been silent for
 * `silent` ms, `onHung(text)` is called once and the frame is empty. `restart()` loads the game again.
 */
export function watch(frame, { silent = 15000, onHung }) {
  let address = frame.src, last = null, checked = performance.now();
  // Only this ends the busy process at once. Taking the frame out of the page does not: for some seconds Chrome
  // then puts the next frame into the same process, and the new game never starts.
  const empty = () => {
    if (frame.src !== "about:blank") address = frame.src;
    last = null;
    frame.src = "about:blank";
  };
  const hear = ({ source, data }) => {
    if (source && source === frame.contentWindow && data?.space3d === "alive") last = performance.now();
  };
  const look = () => {
    const now = performance.now(), away = now - checked > 5000;
    checked = now;
    if (last === null) return; // it still loads
    // A hidden page, or one that slept itself, does not hear in time: that is no hanging game.
    if (document.hidden || away) last = now;
    if (now - last < silent) return;
    empty();
    onHung("The game does not answer any more, so it was stopped. Most likely a loop in it never ends.");
  };
  addEventListener("message", hear);
  const timer = setInterval(look, 1000);
  return {
    restart() {
      frame.addEventListener("load", () => { frame.src = address; }, { once: true });
      empty();
    },
    stop() { clearInterval(timer); removeEventListener("message", hear); },
  };
}
