"""Launch wave.exe and collect Windows working set samples. Python 3.11+."""
import csv
import json
import os
from pathlib import Path
import statistics
import subprocess
import sys
import time

import psutil

root = Path(sys.argv[1]).resolve()
root.mkdir()
env = dict(os.environ, SPACE3D_BACKGROUND='1', SPACE3D_HEADLESS='1920x1080',
           SPACE3D_HEADLESS_UNPACED='1')
for key in ('SPACE3D_EXIT_AFTER_FRAMES', 'SPACE3D_SCREENSHOT', 'SPACE3D_EXIT_AFTER_SECS'):
    env.pop(key, None)
exe = Path('wave.exe').resolve()
if len(sys.argv) > 2 and sys.argv[2] == 'capture':
    subprocess.run([exe], cwd=root, env=dict(env, SPACE3D_SCREENSHOT=str(root/'wave.png'),
                   SPACE3D_SCREENSHOT_AT_FRAME='120', SPACE3D_EXIT_AFTER_FRAMES='140'), check=True)
    sys.exit()

psutil.cpu_percent()
start = time.perf_counter()
p = subprocess.Popen([exe], cwd=root, env=env, stdout=subprocess.PIPE, text=True,
                     creationflags=subprocess.ABOVE_NORMAL_PRIORITY_CLASS)
proc = psutil.Process(p.pid)
with (root/'memory.csv').open('w', newline='') as f:
    memory = csv.writer(f)
    memory.writerow(['seconds','resident_bytes'])
    while p.poll() is None:
        try:
            memory.writerow([round(time.perf_counter()-start, 4), proc.memory_info().rss])
        except psutil.NoSuchProcess:
            break
        time.sleep(0.1)
output = p.communicate()[0].strip()
(root/'renderer.txt').write_text(output)
if p.returncode or 'errors=0' not in output or 'instances=20000' not in output:
    raise RuntimeError(output)
with (root/'wave.csv').open() as f:
    rows = list(csv.DictReader(f))
with (root/'memory.csv').open() as f:
    memory = [int(x['resident_bytes']) for x in csv.DictReader(f) if 20 <= float(x['seconds']) < 130]
summary = dict(host_cpu_percent=psutil.cpu_percent(), frames=len(rows), gpu_samples=sum(bool(r['gpu_frame']) for r in rows),
               rss_bytes=statistics.median(memory), exe_bytes=exe.stat().st_size)
for key in ('interval_ms','pass_sum_ms','scene_ms'):
    data = sorted(float(x[key]) for x in rows if x[key])
    summary[key] = statistics.median(data)
    summary[key+'_p95'] = data[(len(data)*95-1)//100]
print(output, summary)
(root/'summary.json').write_text(json.dumps(summary, indent=2)+'\n')
