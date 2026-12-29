//! Same RON files and engine plugins as Drop.cs. No managed runtime or BridgePlugin.
use space3d::level_assets::LevelAssetsPlugin;
use space3d::physics::Physics;
use space3d::prelude::*;
use space3d_dotnet_host::{pair_files::GameFiles, pair_scenes as scenes};
use std::time::Instant;

fn main() {
    let count: usize = std::env::args().nth(1).unwrap().parse().unwrap();
    let render = std::env::args().nth(2).as_deref() == Some("render");
    let mut app = App::new();
    if render {
        let mut plugins = DefaultPlugins::new().window(WindowPlugin::default());
        if let Some(assets) = &mut plugins.assets {
            assets.hot_reload = false;
        }
        app.add_plugin(plugins);
        app.add_plugin(LevelAssetsPlugin::default());
        space3d_dotnet_window::pair_timer(&mut app);
    } else {
        let mut plugins = DefaultPlugins::headless(1, 1);
        plugins.headless = None;
        plugins.ui = None;
        plugins.assets = None;
        app.add_plugin(plugins);
        app.resources
            .expect_mut::<Input>()
            .set_window_size(Vec2::new(1280.0, 720.0));
    }
    let scene = std::fs::read_to_string("assets/scene.ron").unwrap();
    let layer = std::fs::read_to_string("assets/layer.ron").unwrap();
    let mut started = false;
    app.add_system_ordered(Stage::PreUpdate, 10, "rust::begin", move |ctx| {
        if started {
            return;
        }
        started = true;
        ctx.resources.insert(Physics::new(Vec3::new(0.0, -10.0, 0.0)));
        ctx.resources.insert(AmbientLight {
            color: Vec3::new(0.8, 0.87, 1.0),
            intensity: 0.45,
        });
        let registry = scenes::registry();
        let files = GameFiles::default();
        let scene = scenes::SceneFile::read(&scene, &registry, &files).unwrap();
        let layer = scenes::SceneFile::read(&layer, &registry, &files).unwrap();
        let mut meshes = scenes::Meshes::default();
        let mut spawn = |file, offset| {
            scenes::spawn(
                file,
                offset,
                ctx.world,
                &registry,
                ctx.resources.get_mut::<RenderAssets>(),
                &mut meshes,
            )
            .unwrap();
        };
        spawn(&scene, Vec3::ZERO);
        let layers = count / layer.entities().len();
        assert_eq!(layers * layer.entities().len(), count);
        for i in 0..layers {
            spawn(&layer, Vec3::new(0.0, 4.5 + i as f32 * 1.05, 0.0));
        }
    });
    if render {
        app.run();
    } else {
        let mut ticks = Vec::with_capacity(300);
        for _ in 0..300 {
            let start = Instant::now();
            app.step_ticks(1);
            ticks.push(start.elapsed().as_secs_f64() * 1000.0);
        }
        assert_eq!(app.resources.expect::<Physics>().body_count(), count + 1);
        let mut out = String::from("step,ms\n");
        for (i, ms) in ticks.into_iter().enumerate() {
            out.push_str(&format!("{},{ms:.6}\n", i + 1));
        }
        std::fs::write("ticks.csv", out).unwrap();
    }
}
