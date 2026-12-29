"""Audit raw files and print the article tables. Run next to a results/ folder."""
from pathlib import Path
import csv
import json
import statistics as st


def read(f):
    with f.open(newline='') as fp:
        return list(csv.DictReader(fp))

data = read(Path("results/runs.csv"))
assert len(data)==15
for count in (500,1000,2000,5000,10000):
    rows = [r for r in data if int(r["cubes"])==count]
    assert len(rows)==3
    for r in rows:
        directory = Path('results') / f'{count}-{r["repeat"]}'
        sim = read(directory/'simulation.csv')
        gpu = read(directory/'gpu.csv')
        assert [int(t['step']) for t in sim] == list(range(1,301))
        assert all(int(t['bodies'])==count+1 for t in sim)
        assert len(gpu) == len(set(t['frame'] for t in gpu)) == int(r["gpu_samples"])
        assert all(31<=int(t['frame'])<=300 and float(t['scene_ms'])>0 for t in gpu)
        assert int(sim[-1]["awake_at_end"]) == int(r["awake"])
        n, low, high, bodies = (directory/"validation.txt").read_text().strip().split(",")
        assert int(n)==count and int(bodies)==count+1 and 0.4<float(low)<0.6 and float(high)>1
        assert 'gpu errors: 0' in (directory/"adapter.txt").read_text()
        values = sorted(float(t['ms']) for t in sim)
        assert float(r['mean_ms']) == st.mean(values)
        assert float(r['p95_ms']) == values[284]
        for k in ('scene_ms','shadow_ms','pass_sum_ms'):
            assert st.median(float(t[k]) for t in gpu) == float(r[k])
    def aggregate(key, fn=st.median):
        return fn(float(r[key]) for r in rows)
    print(count, 'mean %.4f, p95 %.4f, awake %d, GPU passes %.4f, scene %.4f, shadow %.4f, memory %.1f MiB, folder %.2f MiB' %
          (aggregate('mean_ms',st.mean), aggregate('p95_ms',st.mean), aggregate('awake'),
           aggregate('pass_sum_ms'),aggregate('scene_ms'),aggregate('shadow_ms'),
           aggregate('peak_working_set_bytes')/2**20,aggregate('folder_bytes')/2**20))

print("CPU range", min(float(r['host_cpu_percent']) for r in data),
      max(float(r['host_cpu_percent']) for r in data))
wave = Path("wave-results")
summary = json.loads((wave/"summary.json").read_text())
renderer = (wave/'renderer.txt').read_text()
assert 'instances=20000' in renderer and 'errors=0' in renderer
samples = read(wave/'wave.csv')
assert len(samples) == summary['frames']
ids = [int(x['gpu_frame']) for x in samples if x['gpu_frame']]
assert len(set(ids)) == len(ids) == summary['gpu_samples']
assert 15 <= float(samples[0]['seconds']) < 16
assert 134 <= float(samples[-1]['seconds']) <= 135
for key in ('interval_ms', 'pass_sum_ms', 'scene_ms'):
    data = sorted(float(x[key]) for x in samples if x[key])
    assert st.median(data) == summary[key]
    assert data[(len(data)*95-1)//100] == summary[key+'_p95']
mem = [int(x['resident_bytes']) for x in read(wave/'memory.csv') if 20 <= float(x['seconds']) < 130]
assert st.median(mem) == summary['rss_bytes']
print('Wave', summary)
