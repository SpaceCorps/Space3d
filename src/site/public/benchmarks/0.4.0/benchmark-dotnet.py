"""Windows .NET starter build benchmark. Python 3.11+, psutil and the .NET 11 SDK."""
import argparse
import csv
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
import hashlib
import os
import statistics
import subprocess
import tempfile
import threading
import time
import zipfile

import psutil


def sha(path):
    with path.open('rb') as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def run(project, n, gate):
    game = project / "src/Game.cs"
    if n:
        before = game.read_text(encoding="utf-8")
        current = "7f" if n == 1 else f"7.{n-1:02d}f"
        key = f"public float Speed = {current};"
        if before.count(key) != 1:
            raise RuntimeError("Unexpected starter speed")
        game.write_text(before.replace(key, f"public float Speed = 7.{n:02d}f;"), encoding="utf-8")
    cmd = ["dotnet", "build", "-c", "Release", "--nologo", "-v:q", "-p:UseSharedCompilation=false"]
    if n:
        cmd.append("--no-restore")
    gate.wait(timeout=120)
    start = time.monotonic()
    peak = 0
    with (project / "build.log").open("w") as log, subprocess.Popen(cmd, cwd=project, stdout=log, stderr=subprocess.STDOUT) as proc:
        parent = psutil.Process(proc.pid)
        while proc.poll() is None:
            try:
                peak = max(peak, sum(child.memory_info().rss for child in [parent, *parent.children(recursive=True)]))
            except psutil.NoSuchProcess:
                pass
            time.sleep(.01)
    elapsed = round(1000 * (time.monotonic() - start), 1)
    if proc.returncode:
        raise RuntimeError((project / "build.log").read_text(errors="replace")[-2000:])
    engine = project / "bin/desktop/win-x64/runtime/space3d.dll"
    if sha(engine) != sha(project / "space3d/player/win-x64/runtime/space3d.dll"):
        raise RuntimeError("Unexpected engine change")
    output = project / "bin/desktop/win-x64/game"
    dlls = sorted(output.rglob("*.dll"))
    if not dlls:
        raise RuntimeError("Missing game DLL")
    return elapsed, round(peak/1048576, 1), hashlib.sha256("".join(map(sha, dlls)).encode()).hexdigest()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--starter", type=Path, required=True, help="Verified signed Windows 0.4.0 starter zip")
    parser.add_argument("--csv", type=Path, required=True)
    parser.add_argument("--workers", type=int, choices=[1,4], default=1)
    parser.add_argument("--edits", type=int, choices=range(1,11), default=3)
    args = parser.parse_args()
    os.environ.update(MSBUILDDISABLENODEREUSE="1", DOTNET_CLI_DO_NOT_USE_MSBUILD_SERVER="1")
    gate = threading.Barrier(args.workers)
    with (tempfile.TemporaryDirectory(prefix="space3d-csharp-edits-") as tmp, ThreadPoolExecutor(args.workers) as pool,
          args.csv.open("w", newline="") as out, zipfile.ZipFile(args.starter) as z):
        writer = csv.writer(out)
        writer.writerow(["round","worker","build_ms","peak_tree_rss_mib","output_sha256"])
        projects = [Path(tmp)/str(i) for i in range(args.workers)]
        for p in projects:
            z.extractall(p)
        edits = []
        previous = {}
        for n in range(args.edits+1):
            tasks = [pool.submit(run, p, n, gate) for p in projects]
            for i, task in enumerate(tasks):
                row = task.result()
                if previous.get(i) == row[2]:
                    raise RuntimeError("Game assembly did not change")
                previous[i] = row[2]
                writer.writerow([n,i,*row])
                if n:
                    edits.append(row)
                else:
                    print("First build", i, row[:2])
        for name, series in zip(["Build ms","Peak tree RSS MiB"],zip(*edits)):
            print(name,"median",round(statistics.median(series),1),"max",max(series))
        subprocess.run(["dotnet", "run", "--project", "tests", "-c", "Release"], cwd=projects[0], check=True)


if __name__ == "__main__":
    main()
