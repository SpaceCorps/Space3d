"""Regenerate the offline CC0 file index from reviewed, pinned Git trees (Python 3.10+)."""
import json
import re
import struct
import tempfile
import zipfile
from pathlib import Path
from urllib.parse import quote
from urllib.request import urlopen

# Check the linked asset licenses and selections again BEFORE changing a pin.
SOURCES = [
    ("kits", "Touhid-HZ/shooter-asset-library", "1009454e3be1490de7e25a14191a3f3248b06a6d", "ATTRIBUTION.md"),
    ("nature", "syuhei176/ai-game-assets", "ebfd758dea8db5793c765cc72564efadb36a4ed0", "README.md"),
    ("khronos", "KhronosGroup/glTF-Sample-Assets", "6927e3f720516e33929f0361d564a2c075f4b3d2", "Models/{model}/README.md"),
    ("ui", "hipdiscovery/Free-Sound-Effects", "ccf4e003cecb43b020e2b03a685a3f76cd732d9f", "README.md"),
    ("sfx", "Mcamento8/open-game-sfx-index", "34bbe8b525b5ceff3804915ea745532af11f6055", "ATTRIBUTION.md"),
    ("foley", "lavenderdotpet/CC0-Public-Domain-Sounds", "f2b6264f9ab89fabc266914c3654685d68c5a39b", "LICENSE"),
]
PACKS = {
    "oga-512-retro": "SubspaceAudio", "oga-rpg-pack": "artisticdude",
    "oga-gui-lokif": "LokiF", "oga-hits-punches": "qubodup",
    "oga-levelup-powerup": "wobbleboxx", "oga-zombies": "artisticdude",
    "oga-footsteps": "TinyWorlds", "oga-battle": "Ogrebane",
    **dict.fromkeys(("casino-audio", "digital-audio", "impact-sounds", "rpg-audio",
                     "sci-fi-sounds", "ui-audio", "voiceover-pack", "voiceover-pack-fighter"), "Kenney"),
}


def credit(source, path):
    parts = path.split("/")
    if source == "kits" and path.startswith("assets/") and path.endswith(".glb"):
        return {"k-": "Kenney", "q-": "Quaternius"}[parts[-1][:2]]
    if source == "nature" and path.startswith("models/environment/") and path.endswith(".glb"):
        return "Kenney"
    if source == "khronos" and re.fullmatch(r"Models/(Avocado|BoomBox|WaterBottle|Lantern)/glTF-Binary/\1\.glb", path):
        return "Microsoft, Frank Galligan" if parts[1] == "Lantern" else "Microsoft"
    if source == "ui" and path.startswith("audio/kenney-interface/") and path.endswith(".ogg"):
        return "Kenney"
    if source == "sfx" and path.startswith("audio/") and path.endswith((".ogg", ".wav", ".flac")):
        return PACKS.get(parts[1])
    if source == "foley" and re.match(r"Micro Pack - (Cat Meows|Organic Wooshes|Kitchen Knives|Paper Cutter|Small Can)/.*\.wav$", path):
        return "Ben Burnes"


def standalone_models(archive, rev):
    """Report only self-contained kits. Never extract files into the working tree."""
    allowed = set()
    with zipfile.ZipFile(archive) as kit:
        for entry in kit.infolist():
            if not entry.filename.endswith(".glb"):
                continue
            root, path = entry.filename.split("/", 1)
            if not root.endswith("-" + rev) or entry.file_size > 32 * 1024**2:
                raise ValueError(entry.filename)
            with kit.open(entry) as model:
                magic, version, length, size, chunk = struct.unpack("<4sIII4s", model.read(20))
                if (magic, version, length, chunk) != (b"glTF", 2, entry.file_size, b"JSON") or size > length:
                    raise ValueError(path)
                doc = json.loads(model.read(size))
            if not doc.get("meshes") or doc.get("extensionsRequired"):
                continue
            if any("uri" in ref for field in ("images", "buffers") for ref in doc.get(field, [])):
                continue
            allowed.add(path)
    return allowed


def kits(repo, rev):
    # The upstream collection omits sidecars referenced by some of the GLBs.
    url = f"https://codeload.github.com/{repo}/zip/{rev}"
    with tempfile.TemporaryFile() as archive, urlopen(url, timeout=180) as response:
        while chunk := response.read(1024**2):
            archive.write(chunk)
            if archive.tell() > 512 * 1024**2:
                raise ValueError("Unexpected kit archive size")
        return standalone_models(archive, rev)



def generate(read_tree, read_kits=kits):
    ids = set()
    lines = []
    for source, repo, rev, evidence in SOURCES:
        tree = read_tree(repo, rev)
        if tree["truncated"] or tree["sha"] != rev:
            raise ValueError(f"Incomplete or unpinned tree for {repo}")
        lines.append(f"@{source}\t{repo}\t{rev}\t{evidence}")
        allowed = read_kits(repo, rev) if source == "kits" else None
        count = 0
        for item in sorted(tree["tree"], key=lambda entry: entry["path"]):
            path = item["path"]
            if allowed is not None and path not in allowed:
                continue
            author = credit(source, path)
            if not author or item["mode"] != "100644" or Path(path).name.startswith("."):
                continue
            if not 256 <= item["size"] <= 32 * 1024**2 or ".." in path.split("/"):
                raise ValueError(path)
            name = Path(path).stem
            if source == "sfx":
                pack = path.split("/")[1]
                if pack.startswith("voiceover"):
                    name = "-".join(path.split("/")[2:-1] + [name])
                name = pack + "-" + name
            slug = re.sub("[^a-z0-9]+", "-", name.lower()).strip("-")
            key = f"{source}-{slug}"
            if key in ids or len(key) > 105:
                raise ValueError(f"Ambiguous or long id {key} for {path}")
            ids.add(key)
            lines.append(f"{key}\t{author}\t{item['size']}\t{quote(path)}")
            count += 1
        if not count:
            raise ValueError(f"Empty source {source}")
        print(source, count)
    return "\n".join(lines) + "\n"


def github(repo, rev):
    with urlopen(f"https://api.github.com/repos/{repo}/git/trees/{rev}?recursive=1", timeout=60) as response:
        return json.load(response)


if __name__ == "__main__":
    Path(__file__).with_name("catalog.tsv").write_text(generate(github), encoding="utf-8", newline="\n")
