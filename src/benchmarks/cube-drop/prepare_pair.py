"""Apply after instrument.py, to a disposable v0.3.0 source export."""
from pathlib import Path
import shutil
import sys

crates = Path(sys.argv[1]) / 'src/crates'
host = crates/'space3d-dotnet-host/src/lib.rs'
with host.open('a', encoding='utf8') as f:
    f.write('\npub use space3d_dotnet_files as pair_files;\npub use space3d_dotnet_scenes as pair_scenes;\n')

# Give the native example the same GPU timer installed by instrument.py.
window = crates/'space3d-dotnet-window'
lib = window/'src/lib.rs'
s = lib.read_text(encoding='utf8')
start = s.index('    app.insert_resource(space3d::render::FrameSettings')
end = s.index('\n    app\n}', start)
lib.write_text(s[:start]+'    pair_timer(&mut app);'+s[end:]+
               '\npub fn pair_timer(app: &mut App) {\n'+s[start:end]+'}\n', encoding='utf8')
(window/'examples').mkdir(exist_ok=True)
shutil.copyfile(Path(__file__).with_name('paired_drop.rs'), window/'examples/paired_drop.rs')

# Compare the sorted multiset of final positions AND rotations bit for bit.
physics = crates/'space3d-physics/src/lib.rs'
s = physics.read_text(encoding='utf8')
at = s.index('                let mut out = String::from("step,ms')
s = s[:at]+r"""
                let mut poses = Vec::new();
                for (_, body) in sim.raw().bodies.iter().filter(|(_, b)| b.is_dynamic()) {
                    let p = body.position();
                    let t = p.translation;
                    let q = p.rotation;
                    poses.push([t.x, t.y, t.z, q.x, q.y, q.z, q.w].map(f32::to_bits));
                }
                poses.sort_unstable();
                let bytes: Vec<u8> = poses.iter().flatten().flat_map(|x| x.to_le_bytes()).collect();
                std::fs::write("poses.bin", bytes).unwrap();
""" + s[at:]
physics.write_text(s, encoding='utf8')
