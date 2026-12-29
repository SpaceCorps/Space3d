"""Run in the scratch directory after the build in PAIR.md. Windows x64."""
import csv
import hashlib
import shutil
import statistics as st
import struct
import subprocess
import sys
import time
from pathlib import Path

import psutil
from run import DLL, ENV, GAME, PLAYER, SIZES, TEST, rows, setup

RUST = Path("paired_drop.exe").resolve()
FLAGS = subprocess.ABOVE_NORMAL_PRIORITY_CLASS


def wait_for_load():
    # Bound waiting on a shared workstation. Keep every completed pair.
    for _ in range(30):
        if psutil.cpu_percent(2) <= 65:
            return


def digest(data):
    return hashlib.sha256(data).hexdigest()


def summarise(out, n, render, pose_file=None):
    physics = rows(out/'physics.csv')
    assert [int(r['step']) for r in physics] == list(range(1, 301))
    assert int(physics[-1]['bodies']) == n + 1
    poses = (pose_file or out/'poses.bin').read_bytes()
    assert len(poses) == 28*n
    values = list(struct.iter_unpack('<7f', poses))
    assert all(abs(sum(v*v for v in p[3:])-1) < .001 for p in values)
    low = min(p[1] for p in values)
    assert .4 < low < .6
    result = dict(poses=digest(poses), low_y=low, awake=int(physics[-1]['awake_at_end']))
    if render:
        info = (out/'adapter.txt').read_text()
        gpu = rows(out/'gpu.csv')
        ids = [int(g['frame']) for g in gpu]
        assert 'gpu errors: 0' in info and '1920, 1080' in info
        assert len(set(ids)) == len(ids) >= 100 and min(ids) >= 31 and max(ids) <= 300
        result.update(gpu_samples=len(gpu))
        for key in ('pass_sum_ms', 'scene_ms', 'shadow_ms'):
            result[key] = st.median(float(g[key]) for g in gpu)
        return result

    ticks = rows(out/'ticks.csv')
    assert [int(r['step']) for r in ticks] == list(range(1, 301))
    # Exclude first-step world creation and the pose and CSV dump at step 300.
    work = ticks[1:-1]
    result['first_ms'] = float(ticks[0]['ms'])
    result['tick_ms'] = st.mean(float(r['ms']) for r in work)
    result['p95_ms'] = sorted(float(r['ms']) for r in work)[(len(work)*95-1)//100]
    result['physics_ms'] = st.mean(float(r['ms']) for r in physics[1:-1])
    result['outside_ms'] = result['tick_ms'] - result['physics_ms']
    if 'pack_ms' in work[0]:
        keys = ['pack_ms','rules_ms','commands_ms','rows_ms']
        for k in keys:
            result[k] = st.mean(float(r[k]) for r in work)
        result['bridge_ms'] = sum(result[k] for k in keys)
    return result


def launch(out, language, n, render, capture):
    out.mkdir(parents=True)
    shutil.copytree(GAME/'assets', out/'assets')
    args = (['dotnet', TEST/'Tests.dll', str(n)] if not render else [PLAYER/'Drop.exe'])
    if language == 'rust':
        args = [RUST, str(n), 'render' if render else 'test']
    env = ENV.copy()
    if capture:
        env.update(SPACE3D_SCREENSHOT=str(out/'frame.png'), SPACE3D_SCREENSHOT_AT_FRAME='90')
    psutil.cpu_percent()
    peak = 0
    with (out/'player.log').open('w') as log:
        player = subprocess.Popen(args, cwd=out, env=env, stdout=log, stderr=log, creationflags=FLAGS)
        proc = psutil.Process(player.pid)
        while player.poll() is None:
            try:
                peak = max(peak, proc.memory_info().peak_wset)
            except psutil.NoSuchProcess:
                break
            time.sleep(.025)
        if player.wait():
            raise RuntimeError(f'{out}: {player.returncode}, see player.log')
    load = psutil.cpu_percent()
    if capture:
        return dict(image=digest((out/'frame.png').read_bytes()))
    assert peak > 0
    result = summarise(out, n, render)
    result.update(host_cpu_percent=load, peak_bytes=peak)
    return result


def main():
    root = Path(sys.argv[1]).resolve()
    resume = 'resume' in sys.argv
    root.mkdir(exist_ok=resume)
    for dest in (TEST, PLAYER):
        shutil.copyfile('paired.dll', dest/DLL)
    capture = 'capture' in sys.argv
    smoke = 'smoke' in sys.argv
    sizes = [500] if smoke else list(SIZES)
    records = rows(root/'runs.csv') if resume else []
    done = {(int(r['cubes']), int(r['repeat']), r['mode']) for r in records}
    assert len(records) == 2*len(done)
    for n, rep, mode in done:
        assert {r['language'] for r in records if int(r['cubes'])==n and int(r['repeat'])==rep
                and r['mode']==mode} == {'csharp','rust'}
    for rep in range(1, 2 if smoke or capture else 5):
        for n in sizes:
            cs_bytes = setup(n)
            rust_bytes = RUST.stat().st_size + sum(f.stat().st_size for f in (GAME/'assets').glob('*.ron'))
            order = ['csharp', 'rust'] if rep % 2 else ['rust', 'csharp']
            for mode in (['render'] if capture else ['test', 'render']):
                if (n, rep, mode) in done:
                    continue
                if not capture and not smoke:
                    wait_for_load()
                pair = []
                for lang in order:
                    path = root/f'{n}-{rep}-{lang}-{mode}'
                    result = launch(path, lang, n, mode == 'render', capture)
                    row = dict(cubes=n, repeat=rep, language=lang, mode=mode,
                               folder_bytes=cs_bytes if lang=='csharp' else rust_bytes, **result)
                    records.append(row)
                    pair.append(row)
                    print(path.name, {k: round(v, 4) if type(v) is float else v for k,v in result.items()
                                      if k in ('tick_ms','physics_ms','bridge_ms','pass_sum_ms',
                                               'host_cpu_percent','image')}, flush=True)
                for key in (['image'] if capture else ['poses', 'awake']):
                    if pair[0][key] != pair[1][key]:
                        raise ValueError(f'{n}-{rep} {mode} different {key}')
                with (root/'runs.tmp').open('w', newline='') as f:
                    writer = csv.DictWriter(f, fieldnames=list(dict.fromkeys(k for r in records for k in r)))
                    writer.writeheader()
                    writer.writerows(records)
                (root/'runs.tmp').replace(root/'runs.csv')


if __name__ == '__main__':
    main()
