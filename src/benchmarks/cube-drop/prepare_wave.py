"""Adapt the original 20,000-cube scene without duplicating its setup."""
from pathlib import Path
import shutil
import sys

window = Path(sys.argv[1])/'src/crates/space3d-dotnet-window'
manifest = window/'Cargo.toml'
assert 'paired_wave' not in manifest.read_text(encoding='utf8')
with manifest.open('a', encoding='utf8') as f:
    f.write('\n[[example]]\nname = "paired_wave"\ncrate-type = ["cdylib"]\n')
out = window/'examples'
out.mkdir(exist_ok=True)
source = Path(__file__).with_name('wave.rs').read_text(encoding='utf8')
(out/'disc.inc').write_text(source[source.index('use space3d::'):source.index('fn update(')], encoding='utf8')
shutil.copyfile(Path(__file__).with_name('paired_wave.rs'), out/'paired_wave.rs')
