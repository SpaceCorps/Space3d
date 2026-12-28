//! A game with the plugin and an assets folder in memory or on disk, and what it logs.

use space3d_assets::{AssetError, AssetPath, AssetServer, AssetSource, BoxedFuture, MemorySource};
use space3d_core::glam::Vec3;
use space3d_core::hecs::Entity;
use space3d_core::{App, Parent, Transform};
use space3d_level::MeshSource;
use space3d_level_assets::{LevelAssets, LevelAssetsPlugin, ModelPart};
use space3d_render::{Material, Mesh3d, RenderAssets};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant};

/// Keeps the reads of a [`Folder`] waiting until it is opened.
#[derive(Clone, Default)]
pub struct Gate(Arc<(Mutex<bool>, Condvar)>);

impl Gate {
    pub fn open(&self) {
        *self.0.0.lock().unwrap() = true;
        self.0.1.notify_all();
    }

    /// Ends after 30 s without the gate too: a test that never opens it fails instead of hanging.
    fn wait(&self) {
        let (open, opened) = &*self.0;
        let _ = opened
            .wait_timeout_while(open.lock().unwrap(), Duration::from_secs(30), |open| !*open)
            .unwrap();
    }
}

/// Files in memory, and which of them were read.
#[derive(Clone, Default)]
pub struct Folder {
    files: MemorySource,
    pub read: Arc<Mutex<Vec<String>>>,
    gate: Option<Gate>,
}

impl Folder {
    pub fn with(self, path: &str, bytes: impl Into<Vec<u8>>) -> Self {
        self.files.insert(path, bytes);
        self
    }

    /// No file is read until `gate` is opened.
    pub fn held(mut self, gate: Gate) -> Self {
        self.gate = Some(gate);
        self
    }

    pub fn put(&self, path: &str, bytes: impl Into<Vec<u8>>) {
        self.files.insert(path, bytes);
    }

    pub fn reads(&self) -> Vec<String> {
        self.read.lock().unwrap().clone()
    }
}

impl AssetSource for Folder {
    fn read(&self, path: &AssetPath) -> BoxedFuture<Result<Vec<u8>, AssetError>> {
        self.read.lock().unwrap().push(path.path().to_owned());
        let (read, gate) = (self.files.read(path), self.gate.clone());
        Box::pin(async move {
            if let Some(gate) = gate {
                gate.wait();
            }
            read.await
        })
    }
}

/// An app with the plugin, a renderer's assets (no GPU) and `source` as its assets folder.
pub fn game(source: impl AssetSource) -> App {
    game_with(source, LevelAssetsPlugin::default())
}

pub fn game_with(source: impl AssetSource, plugin: LevelAssetsPlugin) -> App {
    log();
    let mut app = App::new();
    app.insert_resource(AssetServer::new(source));
    app.insert_resource(RenderAssets::default());
    app.add_plugin(plugin);
    app
}

pub fn file(path: &str) -> MeshSource {
    MeshSource::File { path: path.into() }
}

pub fn picture(path: &str) -> space3d_level::TextureSource {
    space3d_level::TextureSource { path: path.into() }
}

pub fn model(app: &mut App, path: &str) -> Entity {
    app.world.spawn((Transform::IDENTITY, file(path)))
}

/// Run frames until every file is there or has failed.
pub fn settle(app: &mut App) {
    let start = Instant::now();
    app.step_ticks(1);
    while app.resources.expect::<LevelAssets>().is_loading() {
        assert!(start.elapsed() < Duration::from_secs(30), "still loading");
        std::thread::sleep(Duration::from_millis(1));
        app.step_ticks(1);
    }
}

/// The children that draw `e`.
pub fn parts(app: &App, e: Entity) -> Vec<Entity> {
    let mut query = app.world.query::<(Entity, &Parent)>().with::<&ModelPart>();
    query.iter().filter(|(_, p)| p.0 == e).map(|(part, _)| part).collect()
}

pub fn all_parts(app: &App) -> usize {
    app.world.query::<&ModelPart>().iter().count()
}

pub fn material(app: &App, e: Entity) -> Material {
    (*app.world.get::<&Material>(e).unwrap()).clone()
}

/// The box around `e`, as picking and framing ask for it.
pub fn bounds(app: &App, e: Entity) -> Option<(Vec3, Vec3)> {
    let mesh = app.world.get::<&Mesh3d>(e).ok()?.0;
    let aabb = app.resources.expect::<RenderAssets>().mesh_aabb(mesh)?;
    Some((aabb.min, aabb.max))
}

static LOG: OnceLock<Arc<Mutex<Vec<u8>>>> = OnceLock::new();

struct Writer(Arc<Mutex<Vec<u8>>>);

impl std::io::Write for Writer {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend(bytes);
        Ok(bytes.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// Everything all tests log, from any thread.
fn log() -> &'static Arc<Mutex<Vec<u8>>> {
    LOG.get_or_init(|| {
        let log: Arc<Mutex<Vec<u8>>> = Arc::default();
        let writer = log.clone();
        tracing_subscriber::fmt()
            .with_ansi(false)
            .with_max_level(tracing::Level::WARN)
            .with_writer(move || Writer(writer.clone()))
            .init();
        log
    })
}

/// The warnings and errors that name `file` (use a name that no other test uses).
pub fn logged(file: &str) -> Vec<String> {
    let log = String::from_utf8(log().lock().unwrap().clone()).unwrap();
    log.lines()
        .filter(|line| line.contains(file))
        .map(str::to_owned)
        .collect()
}

/// The one line about `file`, which must be a warning.
#[track_caller]
pub fn the_warning(file: &str) -> String {
    let lines = logged(file);
    assert_eq!(lines.len(), 1, "{lines:#?}");
    assert!(lines[0].contains(" WARN "), "{lines:?}");
    lines[0].clone()
}
