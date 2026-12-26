#![warn(missing_docs)]
//! Space3d XR: stereo rendering into a headset, head and controller tracking, session state.
//!
//! [`XrPlugin`] spawns one camera per eye, each rendering with the existing renderer into its
//! own render target, and drives them from the head pose every frame. Controllers move the
//! entities tagged [`XrController`], and their buttons and sticks arrive as a virtual gamepad
//! ([`XR_GAMEPAD_ID`]) in `space3d_platform::Input`, so `ActionMap` bindings work unchanged.
//!
//! Backends ([`XrBackendKind`]):
//! * **OpenXR** (desktop, feature `openxr`): the Khronos loader and whatever runtime the PC
//!   has (SteamVR, Meta/Oculus, WMR, Monado, …). The Vulkan instance and device are created
//!   through the runtime (`XR_KHR_vulkan_enable2`) and wrapped for wgpu with its hal interop;
//!   each eye's image is blitted into the runtime's swapchain after the frame.
//! * **WebXR** (wasm32, feature `webxr`): `navigator.xr` immersive-vr sessions; see
//!   `src/docs/xr.md` for what renders into the XR layer and what falls back to mono.
//! * **Simulated**: scripted poses ([`XrSimScript`]), no runtime and no window. Renders both
//!   eyes headless; tests and the golden screenshots use it.
//!
//! The plugin is opt-in: nothing in the default engine build depends on this crate, and the
//! `openxr` / `webxr` features add their dependencies only when enabled.
//!
//! ```no_run
//! use space3d_core::prelude::*;
//! use space3d_render::RenderPlugin;
//! use space3d_xr::{XrPlugin, XrState};
//! let mut app = App::new();
//! app.add_plugin(RenderPlugin::headless(64, 64));
//! app.add_plugin(XrPlugin::simulated());
//! app.step_ticks(1);
//! let xr = app.resources.expect::<XrState>();
//! assert!(xr.is_running());
//! ```

mod blit;
#[cfg(not(target_arch = "wasm32"))]
mod capture;
#[cfg(all(feature = "openxr", not(any(target_arch = "wasm32", target_vendor = "apple"))))]
mod openxr_backend;
mod sim;
#[cfg(all(feature = "webxr", target_arch = "wasm32"))]
mod webxr;

pub use blit::EyeBlitter;
#[cfg(not(target_arch = "wasm32"))]
pub use capture::{capture_eyes, capture_texture};
pub use sim::{SimFrame, XrSimScript};
#[cfg(all(feature = "webxr", target_arch = "wasm32"))]
pub use webxr::{WebXrStatus, end_webxr_session, request_webxr_session, webxr_supported};

use glam::{Mat4, Quat, Vec2, Vec3, Vec4};
use space3d_core::prelude::*;
use space3d_core::{AppExit, Events};
use space3d_platform::{GamepadAxis, GamepadButton, Input};
use space3d_render::{Camera3d, Projection, RenderAssets, RenderTarget, Renderer, TextureHandle};

/// Gamepad id of the XR controllers in `space3d_platform::Input` (`"XR\0\0"`). Both hands share
/// one virtual pad, laid out like a gamepad (see [`XrPlugin`]).
pub const XR_GAMEPAD_ID: u32 = 0x5852_0000;

/// Errors of XR setup and frames.
#[derive(Debug, thiserror::Error)]
pub enum XrError {
    /// No XR runtime / API on this machine or build: no OpenXR loader, no active runtime, no
    /// headset (`XR_ERROR_FORM_FACTOR_UNAVAILABLE`), no `navigator.xr`, or the backend's
    /// feature is not compiled in. The app can keep running without XR.
    #[error("XR unsupported: {0}")]
    Unsupported(String),
    /// The runtime or graphics interop failed.
    #[error("XR runtime error: {0}")]
    Runtime(String),
    /// The renderer could not be created on the runtime's device.
    #[error("XR renderer error: {0}")]
    Render(String),
}

/// A rigid pose: position (meters) and orientation, right-handed, +Y up, -Z forward (the
/// engine's and OpenXR's/WebXR's convention).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pose {
    /// Position.
    pub position: Vec3,
    /// Orientation.
    pub orientation: Quat,
}

impl Default for Pose {
    fn default() -> Self {
        Self::IDENTITY
    }
}

impl Pose {
    /// At the origin, looking down -Z.
    pub const IDENTITY: Pose = Pose {
        position: Vec3::ZERO,
        orientation: Quat::IDENTITY,
    };
    /// A pose at `position` with `orientation`.
    pub fn new(position: Vec3, orientation: Quat) -> Self {
        Self { position, orientation }
    }
    /// The pose as a matrix (local → parent space).
    pub fn matrix(&self) -> Mat4 {
        Mat4::from_rotation_translation(self.orientation, self.position)
    }
    /// The pose in the space `parent` maps into (e.g. world from tracking space).
    pub fn transformed(&self, parent: &Mat4) -> Pose {
        let (_, r, t) = (*parent * self.matrix()).to_scale_rotation_translation();
        Pose::new(t, r.normalize())
    }
    /// As a `Transform` (unit scale).
    pub fn to_transform(&self) -> Transform {
        Transform {
            translation: self.position,
            rotation: self.orientation,
            scale: Vec3::ONE,
        }
    }
}

/// One eye's field of view: four half-angles in radians from the view axis (`left` and `down`
/// usually negative), as OpenXR's `XrFovf`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Fov {
    /// Left edge (negative to the left).
    pub left: f32,
    /// Right edge.
    pub right: f32,
    /// Top edge.
    pub up: f32,
    /// Bottom edge (negative below).
    pub down: f32,
}

impl Fov {
    /// A symmetric field of view with the given full horizontal and vertical angles.
    pub fn symmetric(horizontal: f32, vertical: f32) -> Self {
        Self {
            left: -horizontal * 0.5,
            right: horizontal * 0.5,
            up: vertical * 0.5,
            down: -vertical * 0.5,
        }
    }
    /// The camera projection of this field of view.
    pub fn projection(&self, near: f32, far: f32) -> Projection {
        Projection::Asymmetric {
            left: self.left,
            right: self.right,
            up: self.up,
            down: self.down,
            near,
            far,
        }
    }
}

impl Default for Fov {
    /// A typical headset eye: 90° × 90°, slightly off-axis toward the nose.
    fn default() -> Self {
        Self {
            left: -0.785,
            right: 0.785,
            up: 0.785,
            down: -0.785,
        }
    }
}

/// One rendered view (eye): its pose in tracking space and its field of view.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct XrView {
    /// Pose in tracking space.
    pub pose: Pose,
    /// Field of view.
    pub fov: Fov,
}

/// Left or right hand.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Hand {
    /// Left hand.
    Left,
    /// Right hand.
    Right,
}

impl Hand {
    /// 0 for left, 1 for right.
    pub const fn index(self) -> usize {
        match self {
            Hand::Left => 0,
            Hand::Right => 1,
        }
    }
}

/// One controller this frame (tracking space). Buttons are named after a Touch-style
/// controller: `primary` is A/X, `secondary` B/Y.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ControllerState {
    /// The controller is tracked this frame (pose valid).
    pub tracked: bool,
    /// Grip pose: where the hand holds it (attach held objects here).
    pub grip: Pose,
    /// Aim pose: pointing ray origin and direction (-Z).
    pub aim: Pose,
    /// Trigger 0..1.
    pub trigger: f32,
    /// Grip / squeeze 0..1.
    pub squeeze: f32,
    /// Thumbstick -1..1 (+Y forward/up).
    pub thumbstick: Vec2,
    /// Thumbstick pressed.
    pub thumbstick_click: bool,
    /// A (right) / X (left).
    pub primary: bool,
    /// B (right) / Y (left).
    pub secondary: bool,
    /// Menu button.
    pub menu: bool,
}

/// Session lifecycle (OpenXR's `XrSessionState`; WebXR and the simulator map onto it).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum SessionState {
    /// No session (yet), or the backend is unavailable.
    #[default]
    Idle,
    /// The runtime is ready for the app to begin the session.
    Ready,
    /// Frames are submitted but not shown yet.
    Synchronized,
    /// Shown, but another app (system menu, guardian) has input focus.
    Visible,
    /// Shown with input focus: the normal running state.
    Focused,
    /// The runtime wants the session to end (headset removed, user quit).
    Stopping,
    /// The runtime is going away; the session is lost.
    LossPending,
    /// The session is over; the app should exit or go flat.
    Exiting,
}

impl SessionState {
    /// Frames are being submitted (Synchronized, Visible or Focused).
    pub fn is_running(self) -> bool {
        matches!(
            self,
            SessionState::Synchronized | SessionState::Visible | SessionState::Focused
        )
    }
}

/// Which backend drives the session.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum XrBackendKind {
    /// Desktop OpenXR (feature `openxr`).
    OpenXr,
    /// Browser WebXR (feature `webxr`, wasm32).
    WebXr,
    /// Scripted poses ([`XrSimScript`]), rendered headless.
    Simulated,
}

/// Events of the XR session (registered by [`XrPlugin`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum XrEvent {
    /// The session state changed.
    StateChanged(SessionState),
    /// The session is over (the runtime ended it, or the user left the immersive session).
    SessionEnded,
}

/// What the XR session reports this frame (resource, read it in any stage after `PreUpdate`).
#[derive(Clone, Debug, Default)]
pub struct XrState {
    /// The backend in use; `None` when XR is unavailable (see [`Self::unavailable`]).
    pub backend: Option<XrBackendKind>,
    /// Why XR is unavailable, when it is.
    pub unavailable: Option<String>,
    /// Runtime name ("SteamVR/OpenXR", "Monado", "Space3d simulator", the browser's, …).
    pub runtime: String,
    /// Session state.
    pub state: SessionState,
    /// Head pose in tracking space.
    pub head: Pose,
    /// Eye views in tracking space (left, right).
    pub views: [XrView; 2],
    /// Controllers in tracking space (left, right).
    pub controllers: [ControllerState; 2],
    /// Tracking space → world (the [`XrOrigin`] entity's transform; identity without one).
    pub origin: Mat4,
    /// Size of each eye's render target in pixels.
    pub eye_size: (u32, u32),
    /// The runtime asked for this frame to be rendered.
    pub should_render: bool,
    /// Frames submitted to the runtime so far.
    pub frames: u64,
    /// Mono fallback (WebXR): the left eye camera renders into the primary target (the
    /// canvas), which the backend shows in both eyes; the right eye camera stays inactive.
    pub mono: bool,
}

impl XrState {
    /// A session is running (frames go to the headset or simulator).
    pub fn is_running(&self) -> bool {
        self.state.is_running()
    }
    /// The app has input focus (not behind a system menu).
    pub fn is_focused(&self) -> bool {
        self.state == SessionState::Focused
    }
    /// Head pose in world space.
    pub fn head_world(&self) -> Pose {
        self.head.transformed(&self.origin)
    }
    /// A controller in tracking space.
    pub fn controller(&self, hand: Hand) -> &ControllerState {
        &self.controllers[hand.index()]
    }
    /// A controller's grip pose in world space.
    pub fn grip_world(&self, hand: Hand) -> Pose {
        self.controllers[hand.index()].grip.transformed(&self.origin)
    }
    /// A controller's aim pose in world space.
    pub fn aim_world(&self, hand: Hand) -> Pose {
        self.controllers[hand.index()].aim.transformed(&self.origin)
    }
}

/// Marks the entity whose `Transform` places the tracking space in the world (move it to move
/// the player). Without one, tracking space is world space.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct XrOrigin;

/// An eye camera spawned by [`XrPlugin`] (0 left, 1 right).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct XrEye(pub usize);

/// The entity follows the head (its `Transform` is set to the head pose every frame).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct XrHead;

/// The entity follows a controller's grip pose; it is hidden (`Visibility::Hidden`) while the
/// controller is not tracked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct XrController(pub Hand);

/// One frame from a backend.
#[derive(Clone, Copy, Debug, Default)]
pub struct XrFrame {
    /// Session state now.
    pub state: SessionState,
    /// Render and submit this frame.
    pub should_render: bool,
    /// Head pose.
    pub head: Pose,
    /// Eye views.
    pub views: [XrView; 2],
    /// Controllers.
    pub controllers: [ControllerState; 2],
}

/// A backend: begins frames (poses) and takes the rendered eyes. Implemented by the OpenXR,
/// WebXR and simulated backends; apps can plug in their own (a replay, a network headset).
pub trait XrBackend: Send + Sync + 'static {
    /// Which backend this is.
    fn kind(&self) -> XrBackendKind;
    /// Runtime name for [`XrState::runtime`].
    fn runtime_name(&self) -> String;
    /// Recommended per-eye render size.
    fn eye_size(&self) -> (u32, u32);
    /// Render one eye into the primary target instead of two eye targets (see
    /// [`XrState::mono`]). Default false.
    fn mono_primary(&self) -> bool {
        false
    }
    /// `Stage::PreUpdate`: poll the runtime's events, wait for and begin the frame, and return
    /// the poses predicted for its display time. `world`/`resources` give simulated backends
    /// their script.
    fn begin_frame(&mut self, resources: &mut Resources) -> Result<XrFrame, XrError>;
    /// `Stage::Last` (after the frame was rendered): hand the eye render targets to the
    /// runtime and end the frame. Called once per `begin_frame`, also when nothing rendered.
    fn end_frame(&mut self, renderer: Option<&Renderer>, eyes: [Option<&wgpu::Texture>; 2]) -> Result<(), XrError>;
}

/// The active backend (resource).
pub struct XrSession {
    backend: Box<dyn XrBackend>,
    /// A frame was begun and must be ended.
    pending: bool,
}

impl XrSession {
    /// Wrap a backend.
    pub fn new(backend: Box<dyn XrBackend>) -> Self {
        Self {
            backend,
            pending: false,
        }
    }
    /// The backend.
    pub fn backend(&self) -> &dyn XrBackend {
        &*self.backend
    }
}

/// Which backend [`XrPlugin`] starts.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum XrMode {
    /// OpenXR on desktop (with the `openxr` feature), WebXR on the web (with `webxr`). When
    /// neither is available XR stays off: [`XrState::unavailable`] says why, and the app runs
    /// as a flat app.
    #[default]
    Auto,
    /// OpenXR only.
    OpenXr,
    /// WebXR only.
    WebXr,
    /// The scripted simulator (tests, CI, development without a headset).
    Simulated,
}

/// Adds XR: eye cameras, tracking, the controller gamepad and session handling.
///
/// Add it after `RenderPlugin`. With OpenXR the plugin creates the [`Renderer`] itself on the
/// runtime's Vulkan device, so don't give `RenderPlugin` a headless size or a window then; the
/// simulator uses whatever renderer the app has (usually `RenderPlugin::headless`).
///
/// Controller mapping on [`XR_GAMEPAD_ID`]: triggers → `LeftTrigger`/`RightTrigger` (axis and
/// button at half travel), squeeze → `LeftShoulder`/`RightShoulder`, A/B → `South`/`East`,
/// X/Y → `West`/`North`, thumbsticks → the stick axes and `LeftThumb`/`RightThumb`, menu →
/// `Start`. Buttons read as released while the session lacks focus.
#[derive(Clone, Debug)]
pub struct XrPlugin {
    /// Backend selection.
    pub mode: XrMode,
    /// Per-eye render size; `None` uses the runtime's recommendation (simulator: 640×640).
    pub eye_size: Option<(u32, u32)>,
    /// Near plane of the eye cameras.
    pub near: f32,
    /// Far plane of the eye cameras.
    pub far: f32,
    /// Clear color of the eye cameras (linear).
    pub clear_color: Vec4,
    /// Render order of the eye cameras (the left eye; the right one is `order + 1`).
    pub order: i32,
    /// Send `AppExit` when the session ends. Default true.
    pub exit_on_session_end: bool,
}

impl Default for XrPlugin {
    fn default() -> Self {
        Self {
            mode: XrMode::Auto,
            eye_size: None,
            near: 0.05,
            far: 500.0,
            clear_color: Vec4::new(0.02, 0.02, 0.03, 1.0),
            order: -100,
            exit_on_session_end: true,
        }
    }
}

impl XrPlugin {
    /// The scripted simulator ([`XrMode::Simulated`]).
    pub fn simulated() -> Self {
        Self {
            mode: XrMode::Simulated,
            ..Default::default()
        }
    }
    /// OpenXR only ([`XrMode::OpenXr`]).
    pub fn openxr() -> Self {
        Self {
            mode: XrMode::OpenXr,
            ..Default::default()
        }
    }
    /// Set the per-eye render size.
    pub fn with_eye_size(mut self, width: u32, height: u32) -> Self {
        self.eye_size = Some((width, height));
        self
    }
    /// Set the eye cameras' clear color (linear).
    pub fn with_clear_color(mut self, color: Vec4) -> Self {
        self.clear_color = color;
        self
    }

    /// The backend for `self.mode`, or why there is none.
    fn start_backend(&self, app: &mut App) -> Result<Box<dyn XrBackend>, XrError> {
        match self.mode {
            XrMode::Simulated => Ok(Box::new(sim::SimulatedBackend::new(
                self.eye_size.unwrap_or((640, 640)),
            ))),
            XrMode::OpenXr => start_openxr(app, self),
            XrMode::WebXr => start_webxr(app, self),
            XrMode::Auto => {
                if cfg!(target_arch = "wasm32") {
                    start_webxr(app, self)
                } else {
                    start_openxr(app, self)
                }
            }
        }
    }
}

#[cfg(all(feature = "openxr", not(any(target_arch = "wasm32", target_vendor = "apple"))))]
fn start_openxr(app: &mut App, plugin: &XrPlugin) -> Result<Box<dyn XrBackend>, XrError> {
    let (backend, renderer) = openxr_backend::OpenXrBackend::start(plugin)?;
    if let Some(renderer) = renderer {
        app.insert_resource(renderer);
    }
    Ok(Box::new(backend))
}

#[cfg(not(all(feature = "openxr", not(any(target_arch = "wasm32", target_vendor = "apple")))))]
fn start_openxr(_app: &mut App, _plugin: &XrPlugin) -> Result<Box<dyn XrBackend>, XrError> {
    Err(XrError::Unsupported(if cfg!(target_arch = "wasm32") {
        "OpenXR is desktop-only; use WebXR in the browser".into()
    } else if cfg!(target_vendor = "apple") {
        "OpenXR needs Vulkan, which wgpu does not offer on Apple platforms".into()
    } else {
        "space3d-xr was built without its `openxr` feature".into()
    }))
}

#[cfg(all(feature = "webxr", target_arch = "wasm32"))]
fn start_webxr(_app: &mut App, plugin: &XrPlugin) -> Result<Box<dyn XrBackend>, XrError> {
    Ok(Box::new(webxr::WebXrBackend::new(plugin)))
}

#[cfg(not(all(feature = "webxr", target_arch = "wasm32")))]
fn start_webxr(_app: &mut App, _plugin: &XrPlugin) -> Result<Box<dyn XrBackend>, XrError> {
    Err(XrError::Unsupported(if cfg!(target_arch = "wasm32") {
        "space3d-xr was built without its `webxr` feature".into()
    } else {
        "WebXR is web-only; use OpenXR on desktop".into()
    }))
}

/// Probe for a desktop OpenXR runtime without starting a session: `Ok(runtime name)` when the
/// loader, an active runtime and a head-mounted display are there, else
/// [`XrError::Unsupported`] with the reason (no loader, no runtime, no headset, feature off).
pub fn probe_openxr() -> Result<String, XrError> {
    #[cfg(all(feature = "openxr", not(any(target_arch = "wasm32", target_vendor = "apple"))))]
    {
        openxr_backend::probe()
    }
    #[cfg(not(all(feature = "openxr", not(any(target_arch = "wasm32", target_vendor = "apple")))))]
    {
        Err(XrError::Unsupported(
            "space3d-xr was built without its `openxr` feature (or for the web or an Apple platform)".into(),
        ))
    }
}

/// Render targets of the eye cameras (resource).
#[derive(Clone, Copy, Debug)]
pub struct XrEyeTargets {
    /// Left and right render target.
    pub targets: [TextureHandle; 2],
    /// Left and right eye camera entities.
    pub cameras: [Entity; 2],
}

#[derive(Clone, Copy, Debug)]
struct XrConfig {
    near: f32,
    far: f32,
    exit_on_session_end: bool,
}

impl Plugin for XrPlugin {
    fn build(&self, app: &mut App) {
        app.add_event::<XrEvent>();
        app.init_resource::<XrState>();
        app.init_resource::<RenderAssets>();
        app.init_resource::<Input>();
        app.insert_resource(XrConfig {
            near: self.near,
            far: self.far,
            exit_on_session_end: self.exit_on_session_end,
        });
        let backend = match self.start_backend(app) {
            Ok(b) => b,
            Err(e) => {
                tracing::warn!("XR not started: {e}");
                app.resources.expect_mut::<XrState>().unavailable = Some(e.to_string());
                return;
            }
        };
        let eye_size = self.eye_size.unwrap_or_else(|| backend.eye_size());
        {
            let state = app.resources.expect_mut::<XrState>();
            state.backend = Some(backend.kind());
            state.runtime = backend.runtime_name();
            state.eye_size = eye_size;
            state.origin = Mat4::IDENTITY;
            state.mono = backend.mono_primary();
        }
        tracing::info!(backend = ?backend.kind(), runtime = %backend.runtime_name(), ?eye_size, "XR started");
        let targets = {
            let assets = app.resources.expect_mut::<RenderAssets>();
            [
                assets.add_render_target(eye_size.0, eye_size.1),
                assets.add_render_target(eye_size.0, eye_size.1),
            ]
        };
        let fov = Fov::default();
        let cameras = [0, 1].map(|i| {
            app.world.spawn((
                Transform::default(),
                Camera3d {
                    projection: fov.projection(self.near, self.far),
                    clear_color: Some(self.clear_color),
                    target: RenderTarget::Texture(targets[i]),
                    order: self.order + i as i32,
                    viewport: None,
                    active: false,
                },
                XrEye(i),
            ))
        });
        app.insert_resource(XrEyeTargets { targets, cameras });
        app.insert_resource(XrSession::new(backend));
        // Before `input::update_actions` (order 0): actions see this frame's controllers.
        app.add_system_ordered(Stage::PreUpdate, -100, "xr::begin_frame", begin_frame_system);
        // After gameplay moved the origin: eyes and tracked entities follow it this frame.
        app.add_system_ordered(Stage::PostUpdate, -100, "xr::apply_poses", apply_poses_system);
        // After every Last system that might still render (none does by default).
        app.add_system_ordered(Stage::Last, 100, "xr::end_frame", end_frame_system);
    }
}

fn begin_frame_system(ctx: &mut SystemCtx) {
    let Some(mut session) = ctx.resources.remove::<XrSession>() else {
        return;
    };
    let result = session.backend.begin_frame(ctx.resources);
    session.pending = true;
    let config = *ctx.resources.expect::<XrConfig>();
    match result {
        Ok(frame) => {
            let previous = ctx.resources.expect::<XrState>().state;
            {
                let state = ctx.resources.expect_mut::<XrState>();
                state.state = frame.state;
                state.should_render = frame.should_render && frame.state.is_running();
                state.head = frame.head;
                state.views = frame.views;
                state.controllers = frame.controllers;
            }
            if previous != frame.state {
                tracing::info!(?previous, now = ?frame.state, "XR session state");
                let events = ctx.resources.expect_mut::<Events<XrEvent>>();
                events.send(XrEvent::StateChanged(frame.state));
                if frame.state == SessionState::Exiting || frame.state == SessionState::LossPending {
                    events.send(XrEvent::SessionEnded);
                    if config.exit_on_session_end {
                        ctx.resources.expect_mut::<Events<AppExit>>().send(AppExit);
                    }
                }
            }
            let focused = frame.state == SessionState::Focused;
            if let Some(input) = ctx.resources.get_mut::<Input>() {
                map_controllers(input, &frame.controllers, focused);
            }
        }
        Err(e) => {
            tracing::error!("XR frame failed: {e}");
            ctx.resources.expect_mut::<XrState>().should_render = false;
        }
    }
    ctx.resources.insert(session);
}

/// Feed both controllers into the virtual XR gamepad. Without focus everything reads released.
fn map_controllers(input: &mut Input, controllers: &[ControllerState; 2], focused: bool) {
    let none = ControllerState::default();
    let [l, r] = if focused {
        [&controllers[0], &controllers[1]]
    } else {
        [&none, &none]
    };
    let id = XR_GAMEPAD_ID;
    if input.gamepad(id).is_none() {
        input.inject_gamepad_connected_named(id, "XR controllers");
    }
    input.inject_gamepad_axis(id, GamepadAxis::LeftTrigger, l.trigger);
    input.inject_gamepad_axis(id, GamepadAxis::RightTrigger, r.trigger);
    input.inject_gamepad_axis(id, GamepadAxis::LeftStickX, l.thumbstick.x);
    input.inject_gamepad_axis(id, GamepadAxis::LeftStickY, l.thumbstick.y);
    input.inject_gamepad_axis(id, GamepadAxis::RightStickX, r.thumbstick.x);
    input.inject_gamepad_axis(id, GamepadAxis::RightStickY, r.thumbstick.y);
    let buttons = [
        (GamepadButton::LeftTrigger, l.trigger > 0.5),
        (GamepadButton::RightTrigger, r.trigger > 0.5),
        (GamepadButton::LeftShoulder, l.squeeze > 0.5),
        (GamepadButton::RightShoulder, r.squeeze > 0.5),
        (GamepadButton::South, r.primary),
        (GamepadButton::East, r.secondary),
        (GamepadButton::West, l.primary),
        (GamepadButton::North, l.secondary),
        (GamepadButton::LeftThumb, l.thumbstick_click),
        (GamepadButton::RightThumb, r.thumbstick_click),
        (GamepadButton::Start, l.menu || r.menu),
    ];
    for (button, down) in buttons {
        let held = input.gamepad(id).is_some_and(|p| p.buttons.pressed(button));
        if held != down {
            input.inject_gamepad_button(id, button, down);
        }
    }
}

fn apply_poses_system(ctx: &mut SystemCtx) {
    let Some(targets) = ctx.resources.get::<XrEyeTargets>().copied() else {
        return;
    };
    let config = *ctx.resources.expect::<XrConfig>();
    let origin = ctx
        .world
        .query::<(&Transform, &XrOrigin)>()
        .iter()
        .next()
        .map_or(Mat4::IDENTITY, |(t, _)| t.matrix());
    let state = ctx.resources.expect_mut::<XrState>();
    state.origin = origin;
    let state = state.clone();
    for (i, camera) in targets.cameras.into_iter().enumerate() {
        if let Ok((t, cam)) = ctx.world.query_one_mut::<(&mut Transform, &mut Camera3d)>(camera) {
            let view = state.views[i];
            *t = view.pose.transformed(&origin).to_transform();
            cam.projection = view.fov.projection(config.near, config.far);
            cam.active = state.should_render && !(state.mono && i == 1);
            if state.mono && i == 0 {
                cam.target = RenderTarget::Primary;
            }
        }
    }
    for (t, _) in ctx.world.query_mut::<(&mut Transform, &XrHead)>() {
        *t = state.head_world().to_transform();
    }
    for (t, c, vis) in ctx
        .world
        .query_mut::<(&mut Transform, &XrController, Option<&mut space3d_render::Visibility>)>()
    {
        let controller = state.controllers[c.0.index()];
        if controller.tracked {
            let scale = t.scale;
            *t = controller.grip.transformed(&origin).to_transform();
            t.scale = scale;
        }
        if let Some(vis) = vis {
            *vis = if controller.tracked {
                space3d_render::Visibility::Visible
            } else {
                space3d_render::Visibility::Hidden
            };
        }
    }
}

fn end_frame_system(ctx: &mut SystemCtx) {
    let Some(mut session) = ctx.resources.remove::<XrSession>() else {
        return;
    };
    if session.pending {
        session.pending = false;
        let should_render = ctx.resources.expect::<XrState>().should_render;
        let targets = ctx.resources.get::<XrEyeTargets>().copied();
        let eyes = match (should_render, targets, ctx.resources.get::<RenderAssets>()) {
            (true, Some(t), Some(assets)) => t.targets.map(|h| assets.render_target_texture(h)),
            _ => [None, None],
        };
        let renderer = ctx.resources.get::<Renderer>();
        match session
            .backend
            .end_frame(renderer, [eyes[0].as_ref(), eyes[1].as_ref()])
        {
            Ok(()) => {
                if eyes[0].is_some() {
                    ctx.resources.expect_mut::<XrState>().frames += 1;
                }
            }
            Err(e) => tracing::error!("XR end frame failed: {e}"),
        }
    }
    ctx.resources.insert(session);
}

/// Run `app` paced by the XR runtime (native): every frame advances by the real time since the
/// previous one, and the backend's frame wait (`xrWaitFrame`) sets the rate, so no other
/// pacing is added. Returns when the app exits (`AppExit`, sent when the session ends unless
/// [`XrPlugin::exit_on_session_end`] is off). Use it instead of `App::run` for headset apps
/// without a desktop window. `SPACE3D_EXIT_AFTER_FRAMES=n` stops after `n` frames (scripted
/// runs against a simulated runtime).
#[cfg(not(target_arch = "wasm32"))]
pub fn run_xr(app: &mut App) {
    let limit: Option<u64> = std::env::var("SPACE3D_EXIT_AFTER_FRAMES")
        .ok()
        .and_then(|v| v.trim().parse().ok());
    let mut last = std::time::Instant::now();
    let mut frames = 0u64;
    loop {
        let now = std::time::Instant::now();
        app.update(now - last);
        last = now;
        frames += 1;
        if app.should_exit() || limit.is_some_and(|n| frames >= n) {
            break;
        }
    }
}

/// Common imports.
pub mod prelude {
    #[cfg(not(target_arch = "wasm32"))]
    pub use crate::run_xr;
    pub use crate::{
        ControllerState, Hand, Pose, SessionState, SimFrame, XR_GAMEPAD_ID, XrController, XrEvent, XrHead, XrMode,
        XrOrigin, XrPlugin, XrSimScript, XrState,
    };
}
