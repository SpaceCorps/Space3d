"""Print the cited Unity PhysX rows from their pinned source. Requires GitHub CLI."""
import csv
import statistics
import subprocess

REVISION = 'b86a064bcf6fae0552785976c9ada22c8a907ef2'


def read(kind):
    path = (f'repos/wumeiyao/unity_box3d_bechmark/contents/BenchmarkResults/PlayerBuild/'
            f'PlayerBatchScale{kind}3x_20260704_151737.csv?ref={REVISION}')
    data = subprocess.check_output(['gh', 'api', '-H', 'Accept: application/vnd.github.raw+json', path])
    return [r for r in csv.DictReader(data.decode('utf-8-sig').splitlines()) if r['backend'] == 'Unity PhysX']


raw = read('Raw')
summary = read('Aggregate')
assert len(raw) == 15 and len(summary) == 5
print('Unity PhysX cubes, mean ms, mean p95 ms, median awake')
for row in summary:
    runs = [r for r in raw if r['count'] == row['count']]
    assert len(runs) == int(row['samples']) == 3
    for key, column in [('avgMs', 'avgMeanMs'), ('p95Ms', 'p95MeanMs')]:
        assert abs(statistics.mean(float(r[key]) for r in runs) - float(row[column])) <= 1.01e-6
    print(row['count'], row['avgMeanMs'], row['p95MeanMs'], statistics.median(int(r['awake']) for r in runs))
