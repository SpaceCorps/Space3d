"""Audit fresh runs, or read paired-samples.zip without writing into the benchmark directory."""
from pathlib import Path
import statistics as st
import sys
import tempfile
import zipfile

from pair import digest, summarise
from pair_wave import metrics
from run import SIZES, rows


def verify(record, calculated):
    for k, v in calculated.items():
        if isinstance(v, str):
            assert record[k] == v, k
        else:
            assert abs(float(record[k]) - v) < 1e-8, k


def median(items, key):
    return st.median(float(r[key]) for r in items)


def report(root):
    piles = root/'paired-piles'
    waves = root/'paired-waves'
    captures = root/'paired-captures'
    games = rows(piles/'runs.csv')
    wave = rows(waves/'runs.csv')
    images = rows(captures/'runs.csv')
    assert len(games)==80 and len(wave)==8 and len(images)==10
    for n in SIZES:
        group = [r for r in games if int(r['cubes'])==n]
        assert len({r['poses'] for r in group}) == len({r['awake'] for r in group}) == 1
        shots = [r for r in images if int(r['cubes'])==n]
        assert len(shots)==2 and shots[0]['image']==shots[1]['image']
        for r in shots:
            png = captures/f"{n}-1-{r['language']}-render"/'frame.png'
            if not png.exists():
                png = captures/'images'/(r['image']+'.png')
            assert digest(png.read_bytes())==r['image']
        print(f"\n{n:,} cubes, awake {group[0]['awake']}, pose and screenshot checks passed")
        for lang in ('csharp','rust'):
            tests = [r for r in group if r['language']==lang and r['mode']=='test']
            renders = [r for r in group if r['language']==lang and r['mode']=='render']
            for block in (tests,renders):
                assert [int(r['repeat']) for r in block]==[1,2,3,4]
                for r in block:
                    out = piles/f"{n}-{r['repeat']}-{lang}-{r['mode']}"
                    shared = piles/'poses'/(r['poses']+'.bin')
                    verify(r, summarise(out, n, r['mode']=='render', shared if shared.exists() else None))
            ticks = [float(r['tick_ms']) for r in tests]
            print(lang, 'tick %.4f [%.4f to %.4f], p95 %.4f, physics %.4f, outside %.4f, GPU %.4f, peak %.1f MiB, disk %.1f MiB' %
                  (st.median(ticks), min(ticks), max(ticks), median(tests,'p95_ms'),
                   median(tests,'physics_ms'), median(tests,'outside_ms'), median(renders,'pass_sum_ms'),
                   median(renders,'peak_bytes')/2**20, median(renders,'folder_bytes')/2**20))
            if lang=='csharp':
                print('bridge, pack, callback, commands, rows',*[round(median(tests,k),6) for k in
                      ('bridge_ms','pack_ms','rules_ms','commands_ms','rows_ms')])
    for lang in ('csharp','rust'):
        group = [r for r in wave if r['language']==lang]
        assert [int(r['repeat']) for r in group]==[1,2,3,4]
        for r in group:
            verify(r, metrics(waves/f"{r['repeat']}-{lang}"))
        print('Wave',lang, {k:median(group,k) for k in ('update_ms','update_ms_p95','interval_ms',
                                                      'interval_ms_p95','pass_sum_ms')})
    print('Max error',*[max(float(r[k]) for r in wave) for k in ('height_error','green_error')])
    for label,group in [('piles',games),('wave',wave)]:
        cpu = [float(r['host_cpu_percent']) for r in group]
        print(label,'CPU range', min(cpu), max(cpu), 'median', st.median(cpu))


if __name__ == '__main__':
    if len(sys.argv)==1:
        report(Path.cwd())
    else:
        with tempfile.TemporaryDirectory(prefix='cube-pair-audit-') as tmp:
            with zipfile.ZipFile(sys.argv[1]) as z:
                z.extractall(tmp)
            report(Path(tmp))
