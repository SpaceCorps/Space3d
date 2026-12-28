"""Time warm test and game rebuilds. Run from a disposable checkout, with an idle cache."""

import argparse
from pathlib import Path
from statistics import median
import subprocess
import sys
from time import perf_counter

# Parent package, original source, focused package, new source, edit and restore.
WORKFLOWS = [
    ("github", "templates.rs", "workflow-templates", "lib.rs",
     'main_branch: "main".into()', 'main_branch: "trunk".into()', 'main_branch: "stable".into()'),
]

CASES = [
    ("assets", "edit/mesh/topology.rs", "mesh-edit", "topology.rs",
     "attribute_epsilon: 1e-4,", "attribute_epsilon: 2e-4,", "attribute_epsilon: 3e-4,"),
    ("assets", "edit/texture/color.rs", "texture-edit", "color.rs",
     "clamp(-1.0, 0.999)", "clamp(-1.0, 0.998)", "clamp(-1.0, 0.997)"),
    ("replication", "protocol/mod.rs", "replication-protocol", "protocol/mod.rs",
     "max_blocks: 64,", "max_blocks: 65,", "max_blocks: 66,"),
    ("replication", "time.rs", "replication-transport", "time.rs",
     "SLEW_TICKS_PER_SEC: f64 = 1.0", "SLEW_TICKS_PER_SEC: f64 = 1.1", "SLEW_TICKS_PER_SEC: f64 = 1.2"),
]

STORY_DATA = [
    ("stories", "lib.rs", "story-data", "lib.rs",
     "rgba({r:.3}, {g:.3}, {b:.3}, {a:.3})", "rgba({r:.2}, {g:.2}, {b:.2}, {a:.2})",
     "rgba({r:.4}, {g:.4}, {b:.4}, {a:.4})"),
    ("stories", "gallery.rs", "stories", "gallery.rs",
     "{:.1} ms", "{:.2} ms", "{:.3} ms"),
]

EDITOR_HOST = (
    "editor", "lib.rs", "editor", "lib.rs",
    'title: "Space3d Editor".into()', 'title: "Space3d Studio".into()', 'title: "Space3d Author".into()',
)

SERVER_SETTINGS = [
    ("server", "config.rs", "server-security", "config.rs",
     "max_wait: Duration::from_secs(60),", "max_wait: Duration::from_secs(61),", "max_wait: Duration::from_secs(62),"),
]

BUCKET_TEST = [
    ("replication", "server/receive.rs", "server-admission", "lib.rs",
     "TokenBucket::new(10.0, 2.0)", "TokenBucket::new(11.0, 2.0)", "TokenBucket::new(12.0, 2.0)"),
]

# The two action bridges are exercised by integration tests. Specify the feature
# set and test binary after the three source values for each case.
DIRECT_INPUT = [
    ("graph", "runtime.rs", "graph", "runtime.rs",
     "step_budget: 10_000,", "step_budget: 9_000,", "step_budget: 11_000,", "platform", "interpreter"),
    ("xr", "lib.rs", "xr", "lib.rs",
     "near: 0.05,", "near: 0.04,", "near: 0.06,", None, "sim"),
]

EDITOR_SCENE = [
    ("editor", "scene_ops.rs", "editor-scene", "scene_ops.rs",
     'AddKind::DirectionalLight => "Directional light"', 'AddKind::DirectionalLight => "Directional lamp"',
     'AddKind::DirectionalLight => "Sun light"'),
    EDITOR_HOST,
]

ASSET_BROWSER = [
    ("editor", "asset_browser.rs", "editor-browser", "lib.rs",
     "tile_width: 84.0", "tile_width: 86.0", "tile_width: 88.0"),
]

GAMEPAD = [
    ("platform", "gamepad.rs", "gamepad", "lib.rs",
     "STICK_DEAD_ZONE: f32 = 0.15", "STICK_DEAD_ZONE: f32 = 0.14", "STICK_DEAD_ZONE: f32 = 0.16"),
]

EDITOR_MODEL = [
    ("editor", "model_editor/panel.rs", "editor-model", "panel.rs",
     'egui::Window::new("Model editor")', 'egui::Window::new("Edit model")', 'egui::Window::new("Model tools")'),
    EDITOR_HOST,
]

TEST_INPUT = [
    ("test", "input.rs", "test-input", "lib.rs",
     "self.mouse_up(tick + ticks + 1, button)", "self.mouse_up(tick + ticks + 2, button)",
     "self.mouse_up(tick + ticks + 3, button)"),
]

UI_INPUT = [
    ("ui", "input.rs", "ui-input", "lib.rs",
     "REPEAT_DELAY: f64 = 0.5;", "REPEAT_DELAY: f64 = 0.45;", "REPEAT_DELAY: f64 = 0.55;"),
    ("ui", "context.rs", "ui", "context.rs",
     "dt.clamp(1.0 / 1000.0, 0.25)", "dt.clamp(1.0 / 1000.0, 0.24)", "dt.clamp(1.0 / 1000.0, 0.26)"),
]

TOOLS = [
    ("platform", "touch_pointer.rs", "input", "touch_pointer.rs",
     "long_press: 0.5,", "long_press: 0.6,", "long_press: 0.7,"),
    ("particles", "cpu.rs", "particle-sim", "cpu.rs",
     "PRE_AGE_SERIES: f32 = 0.05;", "PRE_AGE_SERIES: f32 = 0.04;", "PRE_AGE_SERIES: f32 = 0.06;"),
    ("editor", "texture_editor.rs", "editor-tools", "texture_editor.rs",
     "noise_scale: 32.0,", "noise_scale: 31.0,", "noise_scale: 33.0,"),
    ("ui", "theme.rs", "ui-theme", "lib.rs",
     "tooltip_delay: 0.3,", "tooltip_delay: 0.2,", "tooltip_delay: 0.4,"),
]


def measure(parent, old_path, package, new_path, original, first, second, features=None, integration=None, *, parents):
    path = Path(f"src/crates/space3d-{package}/src") / new_path
    if not path.exists():
        path = Path(f"src/crates/space3d-{parent}/src") / old_path
        package = parent
    target = "space3d-" + (parent if parents else package)
    binary = ["--test", integration] if integration else ["--lib"]
    measure_target(target, path, original, first, second, binary, features=features)


def measure_jungle(*, parents, build):
    examples = Path("src/examples")
    path = examples / "jungle-world/src/collide.rs"
    if not path.exists():
        path = examples / "jungle_shooter/src/collide.rs"
        parents = True
    target = "jungle_shooter" if parents or build else "jungle-world"
    binary = ["--bin", target] if target == "jungle_shooter" else ["--lib"]
    measure_target(target, path, "STEP: f32 = 0.55", "STEP: f32 = 0.54", "STEP: f32 = 0.56", binary, build=build)


def measure_target(target, path, original, first, second, binary, *, build=False, features=None):
    source = path.read_bytes()
    if source.count(original.encode()) != 1:
        raise ValueError(f"Expected exactly one occurrence of {original} in {path}")
    subprocess.run(["git", "diff", "--quiet", "HEAD", "--", path], check=True)
    cmd = ["cargo", "build" if build else "test", "--locked", "--profile", "iterate", "-p", target, *binary]
    if not build:
        cmd.append("--no-run")
    flags = ["--features", features] if features else []
    cmd.extend(flags)
    edges = "normal,build" if build else "normal,build,dev"
    tree = subprocess.check_output(
        ["cargo", "tree", "--locked", "--prefix", "none", "-p", target, "--format", "{p}", "-e", edges, *flags],
        text=True,
    )
    packages = {line.removesuffix(" (*)") for line in tree.splitlines()}
    print(target, path.name, cmd[1], len(packages), "packages including root and", edges, "dependencies", flush=True)
    subprocess.run(cmd, check=True)
    samples = []
    current = source
    try:
        # Cycle through distinct edits so a discarded rebuild never becomes a no-op.
        for value in (first, second, original) * 3:
            if path.read_bytes() != current:
                raise RuntimeError(f"Concurrent edit to {path}")
            current = source.replace(original.encode(), value.encode())
            path.write_bytes(current)
            start = perf_counter()
            result = subprocess.run(cmd, stderr=subprocess.PIPE, text=True)
            elapsed = round(perf_counter() - start, 3)
            sys.stderr.write(result.stderr)
            result.check_returncode()
            if "Blocking waiting for file lock" in result.stderr:
                print(f"Discarding {elapsed}s sample with lock contention", flush=True)
            else:
                samples.append(elapsed)
                if len(samples) == 3:
                    break
    finally:
        if current != source and path.read_bytes() == current:
            path.write_bytes(source)
    print(target, path.name, samples, "median", median(samples) if samples else "n/a", flush=True)


def measure_harness(*, parents):
    # The scroll change is in the window runner. The frame limit is a control
    # inside the harness. Build the same test target for both edits.
    target = "stories" if parents else "test"
    scroll = tuple(f"PIXELS_PER_LINE: f32 = {px}.0" for px in (40, 42, 44))
    cap = tuple(f"MAX_FRAME_DELTA: Duration = Duration::from_millis({ms})" for ms in (250, 240, 260))
    for package, path, values in [("platform", "runner.rs", scroll), ("test", "app.rs", cap)]:
        measure(target, path, package, path, *values, parents=True)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--parents", action="store_true", help="build the original package even after extraction")
    parser.set_defaults(cases=CASES)
    group = parser.add_mutually_exclusive_group()
    group.add_argument("--test-input", action="store_const", const=TEST_INPUT, dest="cases",
                       help="measure a scripted drag edit")
    group.add_argument("--ui-input", action="store_const", const=UI_INPUT, dest="cases",
                       help="measure egui key repeat and a UI host frame edit")
    group.add_argument("--asset-browser", action="store_const", const=ASSET_BROWSER, dest="cases",
                       help="measure an asset tile size change")
    group.add_argument("--gamepad", action="store_const", const=GAMEPAD, dest="cases",
                       help="measure the controller stick dead zone")
    group.add_argument("--tools", action="store_const", const=TOOLS, dest="cases",
                       help="measure input, particle simulation, editor tools and UI theme")
    group.add_argument("--workflows", action="store_const", const=WORKFLOWS, dest="cases",
                       help="measure workflow generation for game projects")
    group.add_argument("--editor-scene", action="store_const", const=EDITOR_SCENE, dest="cases",
                       help="measure a scene edit and a host edit")
    group.add_argument("--server-settings", action="store_const", const=SERVER_SETTINGS, dest="cases",
                       help="change the default queue wait in server settings")
    group.add_argument("--bucket-test", action="store_const", const=BUCKET_TEST, dest="cases",
                       help="edit a token bucket unit test")
    group.add_argument("--direct-input", action="store_const", const=DIRECT_INPUT, dest="cases",
                       help="measure graph action support and simulated XR")
    group.add_argument("--jungle-world", action="store_true", help="measure collision tests for a step height edit")
    group.add_argument("--jungle-build", action="store_true", help="measure the playable game for the same edit")
    group.add_argument("--jungle-player", action="store_true", help="measure a player radius edit in the game binary")
    group.add_argument("--editor-model", action="store_const", const=EDITOR_MODEL, dest="cases",
                       help="measure a model panel edit and a host edit")
    group.add_argument("--story-data", action="store_const", const=STORY_DATA, dest="cases",
                       help="measure knob formatting and gallery edits")
    group.add_argument("--harness", action="store_true", help="measure scroll scaling and headless frame time edits")
    args = parser.parse_args()
    if args.jungle_player:
        measure_target("jungle_shooter", Path("src/examples/jungle_shooter/src/player.rs"),
                       "RADIUS: f32 = 0.36", "RADIUS: f32 = 0.35", "RADIUS: f32 = 0.37",
                       ["--bin", "jungle_shooter"], build=True)
    elif args.jungle_world or args.jungle_build:
        measure_jungle(parents=args.parents, build=args.jungle_build)
    elif args.harness:
        measure_harness(parents=args.parents)
    else:
        for case in args.cases:
            measure(*case, parents=args.parents)
