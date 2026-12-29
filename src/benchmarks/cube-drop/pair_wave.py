"""Run the same .NET launcher and native renderer with either wave routine."""
import csv
from pathlib import Path
import statistics as st
import subprocess
import sys

import psutil
from run import ENV, rows
from pair import wait_for_load

def metrics(out):
    info = (out/'adapter.txt').read_text()
    assert 'errors=0 instances=20000 draws=1 triangles=240000' in info and '1920, 1080' in info
    delta = rows(out/'errors.csv')[0]
    assert all(0 <= float(value) < .00001 for value in delta.values())
    data = rows(out/'frames.csv')
    assert [int(r['frame']) for r in data] == list(range(3601,14401))
    valid = [int(r['gpu_frame']) for r in data if r['gpu_frame'] and int(r['gpu_frame']) > 3600]
    assert len(set(valid)) == len(valid) >= 5000
    summary = dict(gpu_samples=len(valid), height_error=delta['height'], green_error=delta['green'])
    for k in ('update_ms','interval_ms','pass_sum_ms'):
        values = sorted(float(r[k]) for r in data if k != 'pass_sum_ms' or int(r['gpu_frame'] or 0)>3600)
        summary[k] = st.median(values)
        summary[k+'_p95'] = values[(len(values)*95-1)//100]
    return summary


def main():
    root = Path(sys.argv[1]).resolve()
    root.mkdir()
    with (root/'runs.csv').open('w',newline='') as f:
        writer = None
        for rep in range(1,5):
            wait_for_load()
            for lang in (['csharp','rust'] if rep%2 else ['rust','csharp']):
                out = root/f'{rep}-{lang}'
                out.mkdir()
                psutil.cpu_percent()
                env = ENV.copy()
                del env['SPACE3D_EXIT_AFTER_FRAMES']
                with (out/'player.log').open('w') as log:
                    subprocess.run(['dotnet',Path('wave-bin/WavePair.dll').resolve(),lang],
                                   cwd=out, env=env, check=True, stdout=log, stderr=log,
                                   creationflags=subprocess.ABOVE_NORMAL_PRIORITY_CLASS)
                result = dict(repeat=rep,language=lang,host_cpu_percent=psutil.cpu_percent(),**metrics(out))
                print(result, flush=True)
                if writer is None:
                    writer = csv.DictWriter(f, fieldnames=result)
                    writer.writeheader()
                writer.writerow(result)
                f.flush()


if __name__ == '__main__':
    main()
