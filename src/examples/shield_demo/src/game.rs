//! The demo's rules and simulation, ported from the browser prototype: volleys from the guns of
//! the shooter, the shield / hull split (clamp(absorbance − penetration)), piercing, siphon,
//! blasts, shield wear, break and regeneration, and the Aegis.

use crate::catalog::*;
use crate::envelope;
use crate::node::*;
use crate::sbe;
use space3d::assets::render::{ModelUploadOptions, PreparedModel, RenderModel, prepare_model, spawn_model};
use space3d::assets::{AssetPath, AssetSource, LoadContext, default_source};
use space3d::glam::Mat4;
use space3d::particles::prelude::*;
use space3d::prelude::*;
use space3d::render::{GraphicsQuality, Projection, Renderer};
use std::collections::{HashMap, VecDeque};
use std::f32::consts::{PI, TAU};
use std::sync::Arc;

/// World units per model unit of your ship (the client draws its models × 110).
pub const SCALE: f32 = 110.0;
/// Margin used to place the ships and fit the Aegis around them.
pub const MARGIN: f32 = 1.08;
const MAX_IMPACTS: usize = 12;
const BREAK_MAX: f32 = 1.2;
const AEGIS_DUR: f32 = 8.0;
const AEGIS_DEPLOY: f32 = 0.4;
const AEGIS_RETRACT: f32 = 0.4;
const AEGIS_FATIGUE: f32 = 20.0;
const SIPHON_COL: [f32; 3] = [0.12, 1.5, 1.25];
/// A drain's packets leave one after the other over this time (s)…
const SIPHON_SPREAD: f32 = 0.2;
/// …and each flies for this long (s).
const SIPHON_FLIGHT: f32 = 0.3;
/// What your Siphon gives your shield (%): x1, what a drain takes from yours with wear.
const SIPHON_GAIN: f32 = 7.0;
const BLAST_COL: [f32; 3] = [3.2, 1.6, 0.5];
const HULL_SPARK_COL: [f32; 3] = [3.0, 1.1, 0.25];
const FOV_Y: f32 = 35.0;

/// A test option: an environment variable natively, a URL parameter on the web.
pub fn config(key: &str) -> Option<String> {
    // the tests set their state themselves, whatever the shell exports
    if cfg!(test) {
        return None;
    }
    #[cfg(target_arch = "wasm32")]
    {
        let search = web_sys::window()?.location().search().ok()?;
        web_sys::UrlSearchParams::new_with_str(&search).ok()?.get(key)
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        std::env::var(key).ok()
    }
}

/// A player command, applied at the next fixed tick (rule 4 of AGENTS.md).
#[derive(Clone, Copy, Debug)]
pub enum Cmd {
    /// A volley at a unit (`None`: the chosen target) from an angle (`None`: a side that
    /// doesn't cross the neighbours).
    Fire(Option<f32>, Option<usize>),
    Break,
    Restore,
    Aegis,
    /// The shield slider moved.
    Pct,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Lang {
    Fr,
    En,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Target {
    All,
    You,
    Player,
    Mob,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Role {
    Main,
    Ally,
    Foe,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum State {
    Up,
    Breaking,
    Down,
    Restoring,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum AegisState {
    Off,
    Deploy,
    On,
    Retract,
    Break,
}

/// Everything the panel can change.
pub struct Settings {
    pub lang: Lang,
    pub main: usize,
    pub ally: usize,
    pub foe: usize,
    pub multi: bool,
    pub skin: [f32; 3],
    pub ally_skin: usize,
    pub mob_colors: HashMap<usize, [f32; 3]>,
    pub absorb: f32,
    pub ally_absorb: f32,
    pub weapon: usize,
    pub pen: f32,
    pub miss: bool,
    pub shooter: usize,
    pub view_self: bool,
    /// Bolts per volley: 0 = as seen in game.
    pub shots: usize,
    pub auto: bool,
    pub rate: f32,
    pub speed: f32,
    pub paused: bool,
    pub target: Target,
    pub sound: bool,
    pub volume: f32,
    pub spin: bool,
    pub orbit: bool,
    pub piercing_fx: bool,
    pub wear: bool,
    pub regen: f32,
    pub aegis_cooldown: f32,
    pub pct: f32,
    pub intensity: f32,
    pub rest: f32,
    pub fresnel: f32,
    pub back: f32,
    pub hex: bool,
    pub hex_scale: f32,
    pub wave_speed: f32,
    pub wave_width: f32,
    pub wave_life: f32,
    pub flash: f32,
    pub bloom: f32,
    pub exposure: f32,
    pub quality: GraphicsQuality,
}

impl Default for Settings {
    fn default() -> Self {
        let env = config;
        let hull = |k: &str, d: &str| env(k).and_then(|v| hull_index(&v)).or(hull_index(d)).unwrap_or(0);
        let weapon = env("SHIELD_WEAPON")
            .and_then(|k| WEAPONS.iter().position(|w| w.key == k))
            .unwrap_or(0);
        let target = match env("SHIELD_TARGET").as_deref() {
            Some("you") => Target::You,
            Some("player") => Target::Player,
            Some("mob") => Target::Mob,
            _ => Target::All,
        };
        let quality = match env("SHIELD_QUALITY").as_deref() {
            Some("low") => GraphicsQuality::Low,
            Some("medium") => GraphicsQuality::Medium,
            Some("ultra") => GraphicsQuality::Ultra,
            _ => GraphicsQuality::High,
        };
        Self {
            lang: if env("SHIELD_LANG").as_deref() == Some("en") {
                Lang::En
            } else {
                Lang::Fr
            },
            main: hull("SHIELD_MAIN", "Storm"),
            ally: hull("SHIELD_ALLY", "Nomad"),
            foe: hull("SHIELD_FOE", "seeker"),
            multi: env("SHIELD_SOLO").is_none(),
            skin: PALETTES[0].2,
            ally_skin: 1,
            mob_colors: HashMap::new(),
            absorb: 62.0,
            ally_absorb: 91.0,
            weapon,
            pen: 0.0,
            miss: false,
            shooter: 3,
            view_self: true,
            shots: 0,
            auto: true,
            rate: env("SHIELD_RATE").and_then(|v| v.parse().ok()).unwrap_or(1.0),
            speed: 1.0,
            paused: false,
            target,
            sound: true,
            volume: 0.6,
            spin: true,
            orbit: false,
            piercing_fx: true,
            wear: env("SHIELD_WEAR").is_some(),
            regen: 15.0,
            aegis_cooldown: 5.0,
            pct: 100.0,
            intensity: 1.0,
            rest: 0.35,
            fresnel: 3.0,
            back: 0.45,
            hex: true,
            hex_scale: 14.0,
            wave_speed: 1.6,
            wave_width: 0.07,
            wave_life: 0.9,
            flash: 1.0,
            bloom: 0.35,
            exposure: 0.0,
            quality,
        }
    }
}

// ---------------------------------------------------------------- hull assets

/// CPU part of a hull, built off the frame.
pub struct HullContent {
    model: PreparedModel,
    center: Vec3,
    size: Vec3,
    radii: Vec3,
    shell: MeshData,
    shell_tris: Vec<[Vec3; 3]>,
    ship_tris: Vec<[Vec3; 3]>,
}

/// A hull ready to spawn. Everything is in the shield's local space: model units, centred on the
/// ship's bounding box.
pub struct HullAsset {
    pub model: RenderModel,
    pub shell_mesh: MeshHandle,
    pub center: Vec3,
    pub size: Vec3,
    pub len: f32,
    pub radii: Vec3,
    pub shell_tris: Vec<[Vec3; 3]>,
    pub shell_pts: Vec<(Vec3, Vec3)>,
    pub shell_z: (f32, f32),
    pub ship_tris: Vec<[Vec3; 3]>,
}

/// A model and, when it was baked, its envelope.
type FetchResult = Result<(Vec<u8>, Option<Vec<u8>>), String>;
/// Sound files read from the assets folder: (name, MP3 bytes).
type SoundFiles = Vec<(&'static str, Vec<u8>)>;

pub enum Slot {
    Idle,
    Fetch(Task<FetchResult>),
    Build(Task<Result<Box<HullContent>, String>>),
    Ready(Arc<HullAsset>),
    Failed(String),
}

/// The engine's small test ship: what a hull falls back to when its model can't be read or built.
const FALLBACK_GLB: &[u8] = include_bytes!("../../../crates/space3d-stories/assets/ship.glb");

/// The game sounds looked up in `<assets>/sfx/` (optional: without them the demo is silent).
const SFX_NAMES: [&str; 31] = [
    "dodge",
    "explosion_small_1",
    "explosion_small_2",
    "explosion_small_3",
    "hit_hull_1",
    "hit_hull_2",
    "hit_hull_3",
    "hit_shield_1",
    "hit_shield_2",
    "hit_shield_3",
    "immune_hit",
    "laser_siphon_1",
    "laser_siphon_2",
    "laser_siphon_3",
    "laser_x1_1",
    "laser_x1_2",
    "laser_x1_3",
    "laser_x2_1",
    "laser_x2_2",
    "laser_x2_3",
    "laser_x3_1",
    "laser_x3_2",
    "laser_x3_3",
    "laser_x4_1",
    "laser_x4_2",
    "laser_x4_3",
    "rocket_launch_1",
    "rocket_launch_2",
    "rocket_launch_3",
    "shield_buff_off",
    "shield_buff_on",
];

/// The models committed with the example (`src/examples/shield_demo/assets`).
#[cfg(not(target_arch = "wasm32"))]
const COMMITTED_ASSETS: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/assets");

/// Where the SpaceCorps models (`<name>.glb`, `<name>.sbe`) and sounds (`sfx/*.mp3`) live:
/// `SPACE3D_SHIELD_DEMO_ASSETS` (a URL parameter on the web), else an `assets/` folder next to
/// the executable, else the example's own `assets/` folder (`../assets` next to the page on the
/// web).
fn asset_root() -> String {
    if let Some(dir) = config("SPACE3D_SHIELD_DEMO_ASSETS") {
        return dir;
    }
    #[cfg(target_arch = "wasm32")]
    {
        // the page is in web/, the shared assets next to it
        "../assets".to_string()
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        std::env::current_exe()
            .ok()
            .and_then(|e| e.parent().map(|p| p.join("assets")))
            .filter(|dir| dir.is_dir())
            .unwrap_or_else(|| COMMITTED_ASSETS.into())
            .to_string_lossy()
            .into_owned()
    }
}

/// Ellipsoid around the hull (the prototype's fit): half extents (at least 35 % of the largest),
/// grown until every vertex is inside.
fn fit_radii(points: &[[f32; 3]], center: Vec3, half: Vec3) -> Vec3 {
    let h = half.max(Vec3::splat(0.35 * half.max_element()));
    let mut s_max = 0.0f32;
    for p in points {
        s_max = s_max.max(((Vec3::from_array(*p) - center) / h).length_squared());
    }
    h * if s_max > 0.0 { s_max.sqrt() } else { 1.0 }
}

/// The CPU part of a hull. `sbe_bytes`: its baked envelope; `None` computes one here (48 cells,
/// a few milliseconds for the test ship).
fn build_hull(name: &str, glb: Vec<u8>, sbe_bytes: Option<Vec<u8>>) -> Result<HullContent, String> {
    let ctx = LoadContext::new(format!("{name}.glb"));
    let model = space3d::assets::loaders::load_gltf(&glb, &ctx, true).map_err(|e| e.to_string())?;
    let merged = model.merged_mesh();
    if merged.positions.is_empty() {
        return Err(format!("{name}: empty model"));
    }
    let (mut min, mut max) = (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN));
    for p in &merged.positions {
        let p = Vec3::from_array(*p);
        min = min.min(p);
        max = max.max(p);
    }
    let center = (min + max) * 0.5;
    let size = max - min;
    let radii = fit_radii(&merged.positions, center, size * 0.5);
    let computed = || {
        let e = envelope::envelope(
            &merged.positions,
            &merged.indices,
            envelope::Settings {
                offset: 0.035,
                cells: 48,
            },
        );
        sbe::Sbe {
            positions: e.positions,
            normals: e.normals,
            indices: e.indices,
        }
    };
    let shell = match sbe_bytes.map(|b| sbe::decode(&b)) {
        Some(Ok(shell)) => shell,
        Some(Err(e)) => {
            space3d::tracing::warn!("{name}: {e}; envelope computed instead");
            computed()
        }
        None => computed(),
    };
    if shell.indices.is_empty() {
        return Err(format!("{name}: empty envelope"));
    }
    let local: Vec<Vec3> = shell.positions.iter().map(|p| Vec3::from_array(*p) - center).collect();
    let tris = |pts: &[Vec3], idx: &[u32]| -> Vec<[Vec3; 3]> {
        idx.as_chunks::<3>()
            .0
            .iter()
            .map(|t| [pts[t[0] as usize], pts[t[1] as usize], pts[t[2] as usize]])
            .collect()
    };
    let shell_tris = tris(&local, &shell.indices);
    let ship_pts: Vec<Vec3> = merged.positions.iter().map(|p| Vec3::from_array(*p) - center).collect();
    let ship_tris = tris(&ship_pts, &merged.indices);
    Ok(HullContent {
        model: prepare_model(&model, &ModelUploadOptions::default()),
        center,
        size,
        radii,
        shell: MeshData {
            positions: local.iter().map(|p| p.to_array()).collect(),
            normals: shell.normals,
            uvs: vec![[0.0, 0.0]; local.len()],
            indices: shell.indices,
            ..MeshData::default()
        },
        shell_tris,
        ship_tris,
    })
}

// ---------------------------------------------------------------- simulation state

/// A wave on a shield, sent to the shader as is. `kind`: 0 a shot, 1 a siphon drain, 2 a blast,
/// 3 your siphon's gain (`leak` is then the number of packets and `w` the time between them).
pub struct Impact {
    pub(crate) p: Vec3,
    t: f32,
    s: f32,
    leak: f32,
    pub(crate) kind: f32,
    w: f32,
    vid: u64,
}

pub struct Unit {
    pub role: Role,
    pub hull: usize,
    pub root: Entity,
    pub asset: Arc<HullAsset>,
    pub pos: Vec3,
    pub s: f32,
    pub side: f32,
    pub model: Mat4,
    pub impacts: Vec<Impact>,
}

impl Unit {
    pub fn bound(&self) -> f32 {
        self.asset.radii.max_element() * self.s * MARGIN
    }
    fn flat_radius(&self) -> f32 {
        self.asset.radii.x.max(self.asset.radii.z) * self.s * MARGIN
    }
}

#[derive(Default, Clone, Copy)]
struct Cast {
    shield: Option<(f32, Vec3)>,
    hull: Option<Option<f32>>,
}

struct Bolt {
    p: Vec3,
    o: Vec3,
    v: Vec3,
    speed: f32,
    life: f32,
    unit: usize,
    weapon: usize,
    miss: bool,
    centre: Vec3,
    best: f32,
    shown: bool,
    vid: u64,
    n: usize,
    quiet: bool,
    t0: f32,
    started: bool,
    passed: bool,
    leak: f32,
    rem: Option<f32>,
    aegis_done: bool,
    pre_aegis: bool,
    /// Fired by your ship (your Siphon at a neighbour), not by a shooter out of view.
    from_you: bool,
    travel: f32,
    cast: Option<Cast>,
    color: Vec3,
    half_width: f32,
    length: f32,
    trail: Option<Entity>,
}

struct Packet {
    loc: Vec3,
    unit: usize,
    from: Option<Vec3>,
    to: Vec3,
    /// Your own Siphon: where the packet enters your shield (it follows your ship).
    home: Option<Home>,
    /// The first packet of your drain carries the gain and the number of packets.
    gain: Option<usize>,
    t0: f32,
    dur: f32,
}

/// A point on your shield, in its own space: the hull shield, or the Aegis bubble while it is up.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Home {
    Hull(Vec3),
    Aegis(Vec3),
}

struct BreakFx {
    pt: Vec3,
    speed: f32,
    width: f32,
    dur: f32,
}

pub struct Aegis {
    pub state: AegisState,
    t0: f32,
    t_deploy: f32,
    pct_before: f32,
    pub reserve: f32,
    pub full: f32,
    pub absorb: f32,
    pub radii: Vec3,
    pub(crate) impacts: Vec<Impact>,
    cd_end: f32,
    fatigue_end: f32,
    pub message: String,
    message_t: f32,
    brk: Option<BreakFx>,
    worn: VecDeque<u64>,
}

pub struct FloatText {
    pub text: &'static str,
    pub pos: Vec3,
    pub t: f32,
}

pub struct Game {
    pub s: Settings,
    slots: Vec<Slot>,
    source: Option<Arc<dyn AssetSource>>,
    scene_key: Option<(usize, usize, usize, bool)>,
    wanted: Option<(usize, usize, usize, bool)>,
    pub units: Vec<Unit>,
    pub world_len: f32,
    pub sim: f32,
    pub state: State,
    state_t: f32,
    last_hit: f32,
    brk: Option<BreakFx>,
    pub aegis: Aegis,
    bolts: Vec<Bolt>,
    packets: Vec<Packet>,
    worn: VecDeque<u64>,
    volley_seq: u64,
    next_shot: f32,
    base_angle: f32,
    spin: f32,
    rng: u32,
    pub hits: u64,
    pub floats: Vec<FloatText>,
    // particles
    next_particle: u32,
    particle_count: u32,
    write_seq: u64,
    writes: VecDeque<(u64, u32, Arc<Vec<f32>>, u32)>,
    // sound
    sounds: HashMap<String, Vec<StaticSoundData>>,
    sound_task: Option<Task<HashMap<String, Vec<StaticSoundData>>>>,
    sound_fetch: Option<Task<SoundFiles>>,
    sounds_tried: bool,
    /// The SpaceCorps models were not found: every hull is the engine's test ship.
    pub fallback: bool,
    /// A model failed to build once: the next failure is reported instead of retried.
    fallback_failed: bool,
    /// Commands from the keyboard, the mouse and the panel, applied at the next fixed tick.
    pending: Vec<Cmd>,
    /// Random numbers of the visual and sound effects, apart from those of the rules: the
    /// simulation must not depend on the quality tier or on the sounds being loaded.
    fx_rng: u32,
    /// Simulation time to draw (the last fixed step plus the frame's share of the next one).
    render_t: f32,
    sound_last: HashMap<&'static str, f32>,
    // scene objects
    sphere: Option<MeshHandle>,
    ring: Option<MeshHandle>,
    light: Option<Entity>,
    light_t: f32,
    light_shield: bool,
    light_k: f32,
    light_col: [f32; 3],
    light_pos: Vec3,
    // view
    pub yaw: f32,
    pub pitch: f32,
    pub orbit_dist: f32,
    pub ui_busy: bool,
    press: Option<Vec2>,
    pressed_on_ui: bool,
    // quality
    quality_auto: bool,
    quality_applied: Option<GraphicsQuality>,
    // readout
    pub fps: f32,
    fps_t: f64,
    fps_n: u32,
    pub(crate) break_at: Option<u64>,
    pub(crate) aegis_at: Option<u64>,
    pub(crate) fire_at: Option<u64>,
    log_at: Option<u64>,
    switch_at: Option<u64>,
    /// Frames since the ships are on screen (the test options count from there).
    pub scene_frames: u64,
    sfx_played: u64,
    audio_state: (bool, u64),
}

impl Default for Game {
    fn default() -> Self {
        let frame_env = |k: &str| config(k).and_then(|v| v.parse().ok());
        Self {
            quality_auto: config("SHIELD_QUALITY").is_none(),
            s: Settings::default(),
            slots: (0..HULLS.len()).map(|_| Slot::Idle).collect(),
            source: None,
            scene_key: None,
            wanted: None,
            units: Vec::new(),
            world_len: 100.0,
            sim: 0.0,
            state: State::Up,
            state_t: 0.0,
            last_hit: -100.0,
            brk: None,
            aegis: Aegis {
                state: AegisState::Off,
                t0: 0.0,
                t_deploy: 0.0,
                pct_before: 100.0,
                reserve: 0.0,
                full: 0.0,
                absorb: 0.0,
                radii: Vec3::ONE,
                impacts: Vec::new(),
                cd_end: -99.0,
                fatigue_end: -99.0,
                message: String::new(),
                message_t: -99.0,
                brk: None,
                worn: VecDeque::new(),
            },
            bolts: Vec::new(),
            packets: Vec::new(),
            worn: VecDeque::new(),
            volley_seq: 0,
            next_shot: 0.4,
            base_angle: 0.0,
            spin: 0.0,
            rng: 0x9e37_79b9,
            hits: 0,
            floats: Vec::new(),
            next_particle: 0,
            particle_count: 0,
            write_seq: 0,
            writes: VecDeque::new(),
            sounds: HashMap::new(),
            sound_task: None,
            sound_fetch: None,
            sounds_tried: false,
            fallback: false,
            fallback_failed: false,
            pending: Vec::new(),
            fx_rng: 0x85eb_ca6b,
            render_t: 0.0,
            sound_last: HashMap::new(),
            sphere: None,
            ring: None,
            light: None,
            light_t: -9.0,
            light_shield: true,
            light_k: 1.0,
            light_col: [1.0; 3],
            light_pos: Vec3::ZERO,
            yaw: 0.0,
            pitch: 62f32.to_radians(),
            orbit_dist: 0.0,
            ui_busy: false,
            press: None,
            pressed_on_ui: false,
            quality_applied: None,
            fps: 0.0,
            fps_t: 0.0,
            fps_n: 0,
            break_at: frame_env("SHIELD_BREAK_AT"),
            aegis_at: frame_env("SHIELD_AEGIS_AT"),
            fire_at: frame_env("SHIELD_FIRE_AT"),
            log_at: frame_env("SHIELD_LOG_FRAME"),
            switch_at: frame_env("SHIELD_SWITCH_AT"),
            scene_frames: 0,
            sfx_played: 0,
            audio_state: (false, 0),
        }
    }
}

fn norm_or(v: Vec3, d: Vec3) -> Vec3 {
    v.try_normalize().unwrap_or(d)
}

/// Ray against triangles: nearest distance and the (unnormalised) face normal.
fn ray_tris(o: Vec3, d: Vec3, tris: &[[Vec3; 3]]) -> Option<(f32, Vec3)> {
    let mut best: Option<(f32, Vec3)> = None;
    for [a, b, c] in tris {
        let e1 = *b - *a;
        let e2 = *c - *a;
        let p = d.cross(e2);
        let det = e1.dot(p);
        if det.abs() < 1e-14 {
            continue;
        }
        let inv = 1.0 / det;
        let s = o - *a;
        let u = s.dot(p) * inv;
        if !(0.0..=1.0).contains(&u) {
            continue;
        }
        let q = s.cross(e1);
        let v = d.dot(q) * inv;
        if v < 0.0 || u + v > 1.0 {
            continue;
        }
        let t = e2.dot(q) * inv;
        if t > 1e-6 && best.is_none_or(|b| t < b.0) {
            best = Some((t, e1.cross(e2)));
        }
    }
    best
}

mod aegis;
mod damage;
mod effects;
mod equipment;
mod frame;
mod loading;
mod projectiles;
mod publish;

enum AegisResult {
    Stop,
    Go,
    Relay,
}

impl Bolt {
    fn o_at(&self, travel: f32) -> Vec3 {
        self.p + self.v * (travel - self.travel)
    }

    /// A copy for a one-off ray test.
    fn clone_shallow(&self) -> Bolt {
        Bolt {
            p: self.p,
            o: self.o,
            v: self.v,
            speed: self.speed,
            life: self.life,
            unit: self.unit,
            weapon: self.weapon,
            miss: self.miss,
            centre: self.centre,
            best: self.best,
            shown: self.shown,
            vid: self.vid,
            n: self.n,
            quiet: self.quiet,
            t0: self.t0,
            started: self.started,
            passed: self.passed,
            leak: self.leak,
            rem: self.rem,
            aegis_done: self.aegis_done,
            pre_aegis: self.pre_aegis,
            from_you: self.from_you,
            travel: self.travel,
            cast: None,
            color: self.color,
            half_width: self.half_width,
            length: self.length,
            trail: None,
        }
    }
}

fn upload_hull(c: HullContent, resources: &mut Resources) -> HullAsset {
    let assets = resources.expect_mut::<RenderAssets>();
    let shell_pts: Vec<(Vec3, Vec3)> = c
        .shell
        .positions
        .iter()
        .zip(&c.shell.normals)
        .map(|(p, n)| (Vec3::from_array(*p), Vec3::from_array(*n)))
        .collect();
    let shell_z = shell_pts
        .iter()
        .fold((f32::MAX, f32::MIN), |(a, b), p| (a.min(p.0.z), b.max(p.0.z)));
    HullAsset {
        model: c.model.upload(assets),
        shell_mesh: assets.add_mesh(c.shell),
        center: c.center,
        size: c.size,
        len: c.size.max_element(),
        radii: c.radii,
        shell_tris: c.shell_tris,
        shell_pts,
        shell_z,
        ship_tris: c.ship_tris,
    }
}

fn ring_mesh() -> MeshData {
    let seg = 240u32;
    let (r0, r1) = (0.97f32, 1.04f32);
    let mut m = MeshData::default();
    for i in 0..=seg {
        let a = i as f32 / seg as f32 * TAU;
        let (s, c) = a.sin_cos();
        for r in [r0, r1] {
            m.positions.push([r * s, 0.0, r * c]);
            m.normals.push([0.0, 1.0, 0.0]);
            m.uvs.push([0.0, 0.0]);
        }
    }
    for i in 0..seg {
        let k = i * 2;
        m.indices.extend_from_slice(&[k, k + 1, k + 2, k + 2, k + 1, k + 3]);
    }
    m
}

// ---------------------------------------------------------------- systems

pub fn setup(ctx: &mut SystemCtx) {
    ctx.world.spawn((
        Transform::from_xyz(0.0, 520.0, 260.0).looking_at(Vec3::ZERO, Vec3::Y),
        Camera3d::default().with_clear_color(Vec4::new(0.004, 0.005, 0.012, 1.0)),
        PostProcess::default()
            .with_tonemapper(Tonemapper::AgX)
            .with_bloom(Bloom::glow()),
    ));
    ctx.world.spawn((
        Transform::IDENTITY.looking_at(Vec3::new(-0.4, -1.0, -0.5), Vec3::Y),
        DirectionalLight {
            color: Vec3::new(1.0, 0.95, 0.88),
            intensity: 2.2,
        },
    ));
    ctx.world.spawn((
        Transform::IDENTITY.looking_at(Vec3::new(0.8, -0.4, 0.6), Vec3::Y),
        DirectionalLight {
            color: Vec3::new(0.5, 0.66, 1.0),
            intensity: 0.6,
        },
    ));
    ctx.resources.insert(AmbientLight {
        color: Vec3::new(0.6, 0.7, 1.0),
        intensity: 0.25,
    });
    let assets = ctx.resources.expect_mut::<RenderAssets>();
    let sphere = assets.add_mesh(MeshData::sphere(1.0, 128, 64));
    let ring = assets.add_mesh(ring_mesh());
    let game = ctx.resources.expect_mut::<Game>();
    game.sphere = Some(sphere);
    game.ring = Some(ring);
}

/// Test report: the console, and `window.__shield` on the web for the test scripts.
fn report_state(line: &str) {
    space3d::tracing::warn!("SHIELD_STATE {line}");
    #[cfg(target_arch = "wasm32")]
    if let Some(w) = web_sys::window() {
        let _ = js_sys::Reflect::set(&w, &"__shield".into(), &line.into());
    }
}

/// The simulation, one fixed step (`TickRate`, 60 Hz by default): shots, rules, Aegis.
pub fn tick(ctx: &mut SystemCtx) {
    let Some(mut g) = ctx.resources.remove::<Game>() else {
        return;
    };
    g.sync_scene(ctx);
    if !g.units.is_empty() {
        g.scene_frames += 1;
        g.apply_commands(ctx);
    }
    let dt = if g.s.paused {
        0.0
    } else {
        ctx.time().fixed_delta_secs() * g.s.speed
    };
    g.step(ctx, dt);
    if g.log_at.is_some_and(|f| g.scene_frames >= f) {
        g.log_at = None;
        report_state(&g.debug_line());
    }
    ctx.resources.insert(g);
}

/// Tests: install the test ship for every hull now, without the asynchronous loading.
#[cfg(test)]
pub(crate) fn preload_fallback(resources: &mut Resources) {
    let content = build_hull("ship", FALLBACK_GLB.to_vec(), None).expect("test ship");
    let asset = Arc::new(upload_hull(content, resources));
    let g = resources.expect_mut::<Game>();
    for slot in &mut g.slots {
        *slot = Slot::Ready(asset.clone());
    }
    g.fallback = true;
    g.sounds_tried = true;
}

/// Everything else, once per frame: loading, input, camera and the node's data.
pub fn update(ctx: &mut SystemCtx) {
    let Some(mut g) = ctx.resources.remove::<Game>() else {
        return;
    };
    let elapsed = ctx.time().elapsed_secs();
    g.fps_n += 1;
    if elapsed - g.fps_t >= 1.0 {
        g.fps = g.fps_n as f32 / (elapsed - g.fps_t) as f32;
        g.fps_t = elapsed;
        g.fps_n = 0;
    }
    g.apply_quality(ctx);
    g.poll_sounds();
    if let Some(a) = ctx.resources.get::<Audio>() {
        g.audio_state = (a.is_enabled(), a.ignored_calls());
    }
    g.controls(ctx);
    if let Some(p) = ctx.resources.get_mut::<ParticleSettings>() {
        p.time_scale = if g.s.paused { 0.0 } else { g.s.speed };
    }
    let ahead = if g.s.paused {
        0.0
    } else {
        ctx.time().alpha * ctx.time().fixed_delta_secs() * g.s.speed
    };
    g.render_t = g.sim + ahead;
    g.update_light(ctx);
    g.update_camera(ctx);
    g.publish(ctx);
    ctx.resources.insert(g);
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use super::*;

    /// Every hull of the catalog is committed, loads, and comes with a readable baked envelope.
    #[test]
    fn the_committed_models_load_with_their_envelopes() {
        let dir = std::path::Path::new(COMMITTED_ASSETS);
        for h in &HULLS {
            let glb =
                std::fs::read(dir.join(format!("{}.glb", h.file))).unwrap_or_else(|e| panic!("{}.glb: {e}", h.file));
            let sbe_bytes =
                std::fs::read(dir.join(format!("{}.sbe", h.file))).unwrap_or_else(|e| panic!("{}.sbe: {e}", h.file));
            if let Err(e) = sbe::decode(&sbe_bytes) {
                panic!("{}.sbe: {e}", h.file);
            }
            let hull = build_hull(h.file, glb, Some(sbe_bytes)).unwrap_or_else(|e| panic!("{e}"));
            assert!(!hull.shell_tris.is_empty() && !hull.ship_tris.is_empty(), "{}", h.file);
        }
    }
}
