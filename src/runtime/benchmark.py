"""Measure complete starter builds. Requires Python 3.11+ and psutil."""
import argparse
import csv
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
import re
import shutil
import statistics
import subprocess
import sys
import tempfile
import threading
import time

import psutil


def build(project, sdk, speed, release, gate):
    source = (sdk / "starter/game.rs").read_text(encoding="utf-8")
    initial = "const SPEED: f32 = 3.0;"
    assert source.count(initial) == 1
    (project / "game.rs").write_text(source.replace(initial, f"const SPEED: f32 = {speed:.2f};"), encoding="utf-8")
    command = [sys.executable, "build.py", "--sdk", str(sdk)]
    if release:
        command.append("--release")
    gate.wait(timeout=60)
    start = time.monotonic()
    with subprocess.Popen(command, cwd=project, stdout=subprocess.PIPE, text=True) as proc:
        root = psutil.Process(proc.pid)
        peak = 0
        while proc.poll() is None:
            try:
                total = 0
                for item in [root, *root.children(recursive=True)]:
                    try:
                        total += item.memory_info().rss
                    except psutil.NoSuchProcess:
                        pass
                peak = max(peak, total)
            except psutil.NoSuchProcess:
                pass
            time.sleep(0.01)
        elapsed = (time.monotonic() - start) * 1000
        log = proc.communicate()[0]
        if proc.returncode:
            raise subprocess.CalledProcessError(proc.returncode, command, log)
    link = float(re.search(r"Compile \+ link ([\d.]+) ms", log)[1])
    game = project / "out" / ("game.exe" if sys.platform == "win32" else "game")
    check = subprocess.check_output([game, "--test"], cwd=project, text=True).strip()
    if not check.endswith(f"x={speed:.4f}"):
        raise ValueError(check)
    return round(elapsed, 1), link, round(peak / (1024 ** 2), 1), check


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--sdk", type=Path, required=True)
    parser.add_argument("--workers", type=int, choices=range(1, 5), default=1)
    parser.add_argument("--edits", type=int, choices=range(1, 51), default=5)
    parser.add_argument("--release", action="store_true")
    parser.add_argument("--csv", type=Path, required=True)
    args = parser.parse_args()
    sdk = args.sdk.resolve()
    gate = threading.Barrier(args.workers)
    with (tempfile.TemporaryDirectory(prefix="space3d-edit-") as tmp,
          ThreadPoolExecutor(args.workers) as pool, args.csv.open("w", newline="") as output):
        writer = csv.writer(output)
        writer.writerow(["round", "worker", "build_ms", "compile_link_ms", "peak_tree_rss_mib", "result"])
        projects = [shutil.copytree(sdk / "starter", Path(tmp) / str(i)) for i in range(args.workers)]
        edits = []
        for n in range(args.edits + 1):
            tasks = [pool.submit(build, p, sdk, 3 + n / 100, args.release, gate) for p in projects]
            for i, task in enumerate(tasks):
                row = task.result()
                writer.writerow([n, i, *row])
                if n:
                    edits.append(row)
                else:
                    print("First build", i, row)
        for label, series in zip(["Build ms", "Compile + link ms", "Peak tree RSS MiB"], zip(*edits)):
            print(label, "median", round(statistics.median(series), 1), "max", max(series))


if __name__ == "__main__":
    main()
