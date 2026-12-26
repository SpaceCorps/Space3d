#!/usr/bin/env python3
"""Space3d daily post: render the next example headless with the engine's own ScreenshotPlugin, write a DRAFT.

    src/scripts/daily.py prepare [--example ID] [--date YYYY-MM-DD]
    src/scripts/daily.py publish            # drafts with `status: published` -> src/site/content/blog + src/site/public/img/blog
    src/scripts/daily.py --list
Needs Pillow + numpy (~/build/mobile/.venv-marketing) and a GPU adapter. Posts nothing: git is the caller's business.
"""
import argparse, datetime, json, os, re, shutil, subprocess, sys
from pathlib import Path
import numpy as np
from PIL import Image

ROOT = Path(__file__).resolve().parents[1]
D = ROOT / "daily"
BLOG = ROOT / "site" / "content" / "blog"
IMG = ROOT / "site" / "public" / "img" / "blog"


def state():
    p = D / "state.json"
    return json.loads(p.read_text()) if p.exists() else {"used": {}}


def score(im):
    a = np.asarray(im.convert("RGB").resize((480, 270)), dtype=np.float32)
    lum = a.mean(axis=2)
    if lum.mean() < 6 or (lum > 20).mean() < 0.04:
        return 0.0
    gy, gx = np.gradient(lum)
    return float(np.hypot(gx, gy).mean())


def prepare(a):
    ex = json.loads((D / "examples.json").read_text())["examples"]
    st = state()
    if a.example:
        e = next((x for x in ex if x["id"] == a.example), None) or sys.exit("unknown example")
    else:
        fresh = [x for x in ex if x["id"] not in st["used"]]
        if not fresh and not a.repeat:
            sys.exit("every example has a post: add new examples to src/daily/examples.json (or pass --repeat)")
        e = (fresh or sorted(ex, key=lambda x: st["used"].get(x["id"], "")))[0]
    name = f"{a.date}-{e['id']}"
    (D / "drafts").mkdir(exist_ok=True)
    out = D / "drafts" / f"{name}.png"
    env = dict(os.environ, SPACE3D_HEADLESS=e["size"], SPACE3D_HEADLESS_UNPACED="1", SPACE3D_AUDIO="off", SPACE3D_SCREENSHOT=str(out), SPACE3D_SCREENSHOT_AT_FRAME=str(e["frame"]), **e.get("env", {}))
    print(f"rendering {e['example']} frame {e['frame']} ...")
    subprocess.run(["cargo", "run", "-q", "--release", "-p", e["example"], "--features", "space3d/test"], env=env, cwd=ROOT, check=True, timeout=3000)
    im = Image.open(out)
    if score(im) <= 0:
        sys.exit(f"{out}: black or empty frame, not using it")
    im.convert("RGB").save(D / "drafts" / f"{name}.webp", quality=84, method=6)
    out.unlink()
    w, h = im.size
    post = D / "drafts" / f"{name}.md"
    post.write_text(
        "---\nstatus: draft\n"
        f"title: {e['title']}\ndescription: \ndate: {a.date}\nslug: {e['id']}-in-space3d\ntags: [daily, {', '.join(e['tags'])}]\n"
        f"example: {e['example']}\nimage: /img/blog/{name}.webp\nimage_width: {w}\nimage_height: {h}\nalt: \n---\n\n"
        f"<!-- DRAFT: the long post goes here (see src/daily/README.md). Sources: {', '.join(e['sources'])}. Seed: {e['blurb']} -->\n")
    st["used"][e["id"]] = a.date
    (D / "state.json").write_text(json.dumps(st, indent=1, sort_keys=True) + "\n")
    print("draft:", post.relative_to(ROOT))


def publish(a):
    n = 0
    for p in sorted((D / "drafts").glob("*.md")):
        t = p.read_text()
        if not re.search(r"^status: published$", t, re.M):
            continue
        for k in ("description", "alt"):
            if not re.search(rf"^{k}: .+", t, re.M):
                sys.exit(f"{p.name}: front matter {k} is empty")
        d = re.search(r"^description: (.*)$", t, re.M).group(1)
        if len(d) > 170 or len(re.search(r"^title: (.*)$", t, re.M).group(1)) > 70:
            sys.exit(f"{p.name}: title or description too long")
        n_links = len(re.findall(r"\]\((?:https?://|/)", t))
        if n_links < 10:
            sys.exit(f"{p.name}: {n_links} links; an article needs at least 10 (docs, other posts, the source on GitHub, outside references)")
        if "DRAFT:" in t:
            sys.exit(f"{p.name}: the draft marker is still in the text")
        IMG.mkdir(parents=True, exist_ok=True)
        shutil.copy(p.with_suffix(".webp"), IMG / p.with_suffix(".webp").name)
        (BLOG / p.name).write_text(re.sub(r"^status: published\n", "", t, flags=re.M).replace(re.search(r"^example: .*\n", t, re.M).group(0), ""))
        p.unlink(); p.with_suffix(".webp").unlink()
        print("published", p.name); n += 1
    if n:
        subprocess.run(["node", "scripts/build-blog.mjs"], cwd=ROOT / "site", check=True)
    else:
        print("nothing to publish")


if __name__ == "__main__":
    ap = argparse.ArgumentParser()
    ap.add_argument("cmd", nargs="?", choices=["prepare", "publish"])
    ap.add_argument("--example"); ap.add_argument("--date", default=datetime.date.today().isoformat()); ap.add_argument("--list", action="store_true"); ap.add_argument("--repeat", action="store_true")
    a = ap.parse_args()
    if a.list:
        for e in json.loads((D / "examples.json").read_text())["examples"]:
            print(f"{e['id']:20} last {state()['used'].get(e['id'], 'never')}")
    elif a.cmd == "prepare": prepare(a)
    elif a.cmd == "publish": publish(a)
    else: ap.print_help()
