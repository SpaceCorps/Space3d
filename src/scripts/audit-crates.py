"""Print a CSV inventory of a Space3d revision from its Git root (Python 3.11+)."""
import argparse
from collections import Counter, defaultdict
import csv
import io
import subprocess
import sys
import tomllib


def git(*args):
    return subprocess.check_output(["git", *args])


def tracked_sources(revision):
    # Read just manifests and Rust files. Example textures can be large.
    files = git("ls-tree", "-r", "-z", revision, "--", "src/crates", "src/examples")
    entries = []
    for line in files.split(b"\0"):
        if not line:
            continue
        meta, name = line.split(b"\t", 1)
        parts = name.decode().split("/", 3)
        if len(parts) != 4:
            continue
        _, area, folder, path = parts
        if path == "Cargo.toml" or (path.startswith(("src/", "tests/")) and path.endswith(".rs")):
            entries.append((meta.split()[2], (area, folder), path))
    data = git_blobs([oid for oid, _, _ in entries])
    for (_, key, path), blob in zip(entries, data, strict=True):
        yield key, path, blob


def git_blobs(oids):
    batch = subprocess.check_output(["git", "cat-file", "--batch"], input=b"\n".join(oids) + b"\n")
    files = io.BytesIO(batch)
    for oid in oids:
        name, kind, size = files.readline().split()
        if name != oid or kind != b"blob":
            raise ValueError(f"Unexpected git object {name!r}")
        yield files.read(int(size))
        files.read(1)


def changes(revision, limit):
    # Older revisions had crates/ and examples/ directly under the Git root.
    history = git("log", "--no-merges", f"-{limit}", "--format=@@%H", "--name-only",
                  revision, "--", "crates", "examples", "src/crates", "src/examples")
    counts = Counter()
    for commit in history.decode().split("@@")[1:]:
        oid, *paths = commit.splitlines()
        if oid.startswith("4d83f94a"):  # repository-wide move to src/
            continue
        touched = set()
        for filename in paths:
            parts = filename.removeprefix("src/").split("/", 3)
            if len(parts) != 4 or parts[0] not in ("crates", "examples"):
                continue
            area, folder, tree, path = parts
            if tree == "src" and path.endswith(".rs"):
                touched.add((area, folder))
        counts.update(touched)
    return counts


def inventory(revision, limit):
    counts = changes(revision, limit)
    crates = {}
    source = defaultdict(Counter)
    tests = Counter()
    for key, path, blob in tracked_sources(revision):
        if path == "Cargo.toml":
            crates[key] = tomllib.loads(blob.decode())
        elif path.startswith("src/"):
            source[key][path.split("/")[1].removesuffix(".rs")] += len(blob.splitlines())
        else:
            tests[key] += len(blob.splitlines())
    names = {item["package"]["name"] for item in crates.values()}
    assert len(names) == len(crates)
    for key, item in crates.items():
        required, optional, dev = set(), set(), set()
        for table in [item, *item.get("target", {}).values()]:
            for alias, dep in table.get("dependencies", {}).items():
                settings = dep if isinstance(dep, dict) else {}
                group = optional if settings.get("optional") else required
                group.add(settings.get("package", alias))
            for alias, dep in table.get("dev-dependencies", {}).items():
                dev.add(dep.get("package", alias) if isinstance(dep, dict) else alias)
        dev.discard(item["package"]["name"])
        yield (
            key[0], item["package"]["name"], source[key].total(), tests[key], counts[key],
            " ".join(f"{name}={n}" for name, n in source[key].most_common(3)),
            " ".join(sorted(required & names)),
            " ".join(sorted((optional - required) & names)),
            " ".join(sorted((dev - required) & names)),
        )


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("revision", nargs="?", default="HEAD")
    parser.add_argument("--commits", type=int, default=200)
    args = parser.parse_args()
    if args.commits < 0:
        parser.error("--commits must be nonnegative")
    writer = csv.writer(sys.stdout, lineterminator="\n")
    writer.writerow(["area", "package", "src_rs_lines", "tests_rs_lines", "commits_touching_src", "largest_modules",
                     "workspace_dependencies", "optional_workspace_dependencies",
                     "workspace_dev_dependencies"])
    revision = git("rev-parse", "--verify", "--end-of-options", args.revision + "^{commit}").decode().strip()
    writer.writerows(sorted(inventory(revision, args.commits), key=lambda row: (row[0], -row[2], row[1])))
