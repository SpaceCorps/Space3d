"""Review contributors before tagging a release. Run from a full Space3D checkout."""

from pathlib import Path
import subprocess
import sys


def git(*args):
    return subprocess.check_output(["git", *args], encoding="utf-8").strip()


if git("rev-parse", "--is-shallow-repository") == "true":
    sys.exit("A full checkout is required to review the roll.")

credits = Path("src/crates/space3d-ui-theme/src/credits.rs").read_text(encoding="utf-8")
roster = credits.split("pub const ENGINE:", 1)[1].split("];", 1)[0].casefold()
# One public name per person or tool, even when the trailer uses another spelling.
aliases = {"Sgmat": "Sgmat09", "dependabot[bot]": "Dependabot", "github-actions[bot]": "GitHub Actions"}
authors = git("shortlog", "-s", "--group=author", "--group=trailer:co-authored-by", "HEAD")
listed = {
    token.strip(' "')
    for line in roster.splitlines()
    for token in line.strip().rstrip(",").split("·")
}
missing = set()
for row in authors.splitlines():
    name = row.split("\t", 1)[1]
    display = "Claude" if name.startswith(("Claude Opus ", "Claude Sonnet ", "Claude Fable ")) else aliases.get(name, name)
    if display.casefold() not in listed:
        missing.add(name)
if missing:
    sys.exit("Review missing credits: " + ", ".join(sorted(missing)))
print("All Git author and co-author names accounted for.")
