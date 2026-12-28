"""Run from this directory on Windows x64, using the v0.3.0 starter and a profiling DLL."""
import csv
import hashlib
import json
import math
import os
from pathlib import Path
import shutil
import statistics
import subprocess
import sys
import time
import uuid
import zipfile

import psutil

HERE = Path(__file__).resolve().parent
SIZES = {500: (10, 10, 5), 1000: (10, 10, 10), 2000: (20, 20, 5),
         5000: (25, 20, 10), 10000: (25, 20, 20)}
DLL = 'space3d_dotnet_native.dll'
GAME = Path('drop-game').resolve()
PLAYER = GAME / 'bin/desktop/win-x64'
TEST = GAME / 'tests/bin/Release/net11.0'
ENV = dict(os.environ, SPACE3D_BACKGROUND='1', SPACE3D_HEADLESS='1920x1080',
           SPACE3D_EXIT_AFTER_FRAMES='320', SPACE3D_HEADLESS_UNPACED='1')
for key in ('SPACE3D_SCREENSHOT', 'SPACE3D_BUNDLE', 'SPACE3D_EXIT_AFTER_SECS'):
    ENV.pop(key, None)


def entity(index, name, xyz, fields, scale=(1, 1, 1), rot=(0, 0, 0, 1)):
    transform = dict(translation=list(map(float, xyz)), rotation=list(map(float, rot)),
                     scale=list(map(float, scale)))
    components = dict(Name=name, Transform=transform, **fields)
    return f'(id: "{uuid.UUID(int=index)}", components: {json.dumps(components)})'


def block(index, xyz, colour, floor=False):
    fields = dict(Body=dict(kind='fixed' if floor else 'dynamic', friction=0.6, bounce=0.0),
                  MeshSource={'Cube': {'size': 1.0}},
                  Material=dict(base_color=colour+[1.0], metallic=0.0, roughness=0.64,
                                emissive=[0.0, 0.0, 0.0]))
    if floor:
        fields['StackSize'] = {'Layers': floor}
        return entity(index, 'floor', xyz, fields, (1000, 2, 1000))
    return entity(index, 'box', xyz, fields)


def layout(count, directory):
    nx, nz, layers = SIZES[count]
    assert nx*nz*layers == count
    layer = []
    for x in range(nx):
        for z in range(nz):
            at = ((x-(nx-1)/2)*1.05, 0, (z-(nz-1)/2)*1.05)
            palette = [[0.08, 0.41, 0.69], [0.09, 0.65, 0.63], [0.96, 0.39, 0.09]]
            layer.append(block(len(layer)+10, at, palette[(x+z) % 3]))
    scene = [
        block(1, (0, -1, 0), [0.065, 0.085, 0.14], floor=layers),
        entity(2, 'sun', (0, 12, 0), dict(DirectionalLight=dict(color=[1., .96, .9],
               intensity=2.6), DirectionalShadow={}), rot=(-.46831396, .4094242, .25956193, .73870265)),
        entity(3, 'camera', (0, 36, 48), dict(Camera3d=dict(active=True,
               clear_color=[.05, .06, .1, 1.], order=0, viewport=None,
               projection={'Perspective': dict(fov_y_degrees=52., near=.1, far=1500.)})),
               rot=(-.31622777, 0, 0, .9486833)).replace('null', '()')]
    for name, items in [('scene', scene), ('layer', layer)]:
        (directory/f'{name}.ron').write_text('(entities: [\n'+',\n'.join(items)+'\n])', encoding='utf8')


def build():
    package = Path('space3d-dotnet-starter-win-x64-signed.zip')
    digest = hashlib.sha256(package.read_bytes()).hexdigest()
    if digest not in Path(str(package)+'.sha256').read_text().lower():
        raise ValueError('Starter checksum mismatch')
    GAME.mkdir()
    with zipfile.ZipFile(package) as z:
        for name in z.namelist():
            if name.startswith('space3d/') or name in ('Directory.Build.props','Game.csproj','tests/Tests.csproj'):
                z.extract(name, GAME)
    for folder in ('src', 'assets'):
        (GAME/folder).mkdir()
    shutil.copy(HERE/'Drop.cs', GAME/'src/Drop.cs')
    shutil.copy(HERE/'Measure.cs', GAME/'tests/Program.cs')
    project = GAME/'Game.csproj'
    project.write_text(project.read_text().replace('Gem Hunt','Drop'))
    layout(10000, GAME/'assets')
    for csproj in ['Game.csproj', 'tests/Tests.csproj']:
        subprocess.run(['dotnet','build',csproj,'-c','Release','--disable-build-servers'],
                       cwd=GAME, env=ENV, check=True)


def setup(count):
    layout(count, GAME/'assets')
    manifest = PLAYER/'game/game.json'
    data = json.loads(manifest.read_text(encoding='utf-8-sig'))
    for src in (GAME/'assets').glob('*.ron'):
        rel = 'assets/'+src.name
        assert rel in data['files']
        shutil.copy(src, PLAYER/'game'/rel)
        data['files'][rel] = hashlib.sha256(src.read_bytes()).hexdigest().upper()
    manifest.write_text(json.dumps(data))
    return sum(f.stat().st_size for f in PLAYER.rglob('*') if f.is_file())


def rows(path):
    with path.open(newline='') as f:
        return list(csv.DictReader(f))


def run(count, rep, root):
    size = setup(count)
    out = root/f'{count}-{rep}'
    out.mkdir(parents=True)
    # TestGame loads assets relative to its working directory.
    shutil.copytree(GAME/'assets', out/'assets')
    psutil.cpu_percent()
    sim = subprocess.run(['dotnet', TEST/'Tests.dll', str(count)], cwd=out, env=ENV,
                         text=True, capture_output=True, creationflags=subprocess.ABOVE_NORMAL_PRIORITY_CLASS)
    if sim.returncode:
        raise RuntimeError(f'Test exit {sim.returncode}: {sim.stderr}')
    load = psutil.cpu_percent()
    (out/'validation.txt').write_text(sim.stdout+sim.stderr)
    physics = rows(out/'physics.csv')
    (out/'physics.csv').rename(out/'simulation.csv')
    if sim.stderr.strip():
        raise RuntimeError(sim.stderr)
    if len(physics) != 300 or int(physics[-1]['bodies']) != count+1:
        raise ValueError('Physics count')
    with (out/'player.log').open('w') as log:
        player = subprocess.Popen([PLAYER/'Drop.exe'], cwd=out, env=ENV,
                                  stdout=log, stderr=log, creationflags=subprocess.ABOVE_NORMAL_PRIORITY_CLASS)
        process = psutil.Process(player.pid)
        peak = 0
        while player.poll() is None:
            try:
                peak = max(peak, process.memory_info().peak_wset)
            except psutil.NoSuchProcess:
                break
            time.sleep(.025)
        if player.wait() or not peak:
            raise RuntimeError(f'Player exit {player.returncode}, peak {peak}, check {out}/player.log')
    gpu = rows(out/'gpu.csv')
    info = (out/'adapter.txt').read_text()
    if 'gpu errors: 0' not in info or len(gpu) < 100:
        raise RuntimeError(f'Check {out}, GPU samples: {len(gpu)}')
    steps = sorted(float(r['ms']) for r in physics)
    results = dict(cubes=count, repeat=rep, host_cpu_percent=load, mean_ms=statistics.mean(steps),
                   p95_ms=steps[math.ceil(.95*len(steps))-1], awake=int(physics[-1]['awake_at_end']),
                   gpu_samples=len(gpu), peak_working_set_bytes=peak, folder_bytes=size, adapter=info)
    for key in ('pass_sum_ms', 'scene_ms', 'shadow_ms'):
        results[key] = statistics.median(float(r[key]) for r in gpu)
    print(results, flush=True)
    return results


def main():
    if sys.argv[1] == 'build':
        build()
        return
    probe = Path(sys.argv[2]).resolve()
    for dest in [TEST, PLAYER]:
        shutil.copyfile(probe, dest/DLL)
    root = Path(sys.argv[3]).resolve()
    root.mkdir()
    if sys.argv[1] == 'capture':
        setup(10000)
        subprocess.run([PLAYER/'Drop.exe'], cwd=root, check=True, env=dict(ENV,
            SPACE3D_SCREENSHOT=str(root/'cubes.png'), SPACE3D_SCREENSHOT_AT_FRAME='48'))
        return
    with (root/'runs.csv').open('w', newline='') as f:
        writer = None
        for rep in range(1, 4):
            for count in SIZES:
                result = run(count, rep, root)
                if writer is None:
                    writer = csv.DictWriter(f, fieldnames=result)
                    writer.writeheader()
                writer.writerow(result)
                f.flush()
                if sys.argv[1] == 'smoke':
                    return


if __name__ == '__main__':
    main()
