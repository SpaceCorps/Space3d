//! The simulated backend: poses from a script, no runtime. Deterministic (driven by the frame
//! index, never the wall clock), so tests and golden screenshots can use it.

use crate::{ControllerState, Fov, Pose, SessionState, XrBackend, XrBackendKind, XrError, XrFrame, XrView};
use glam::{Quat, Vec3};
use space3d_core::Resources;
use space3d_render::Renderer;

/// What a simulator script returns for one frame (tracking space).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SimFrame {
    /// Session state to report (default `Focused`; script `Visible` to simulate a system menu
    /// taking focus, `Stopping`/`Exiting` to end the session).
    pub state: SessionState,
    /// Head pose.
    pub head: Pose,
    /// Distance between the eyes in meters (along the head's +X).
    pub ipd: f32,
    /// Left eye's field of view; the right eye mirrors it.
    pub left_fov: Fov,
    /// Controllers (left, right).
    pub controllers: [ControllerState; 2],
}

impl Default for SimFrame {
    /// Standing at the origin, eyes at 1.6 m looking down -Z, both controllers held in front at
    /// waist height.
    fn default() -> Self {
        let tilt = Quat::from_rotation_x(-0.5);
        let controller = |x: f32| ControllerState {
            tracked: true,
            grip: Pose::new(Vec3::new(x, 1.1, -0.35), tilt),
            aim: Pose::new(Vec3::new(x, 1.12, -0.4), tilt),
            ..Default::default()
        };
        Self {
            state: SessionState::Focused,
            head: Pose::new(Vec3::new(0.0, 1.6, 0.0), Quat::IDENTITY),
            ipd: 0.064,
            // Wider toward the temple than toward the nose, like a real headset.
            left_fov: Fov {
                left: -0.82,
                right: 0.72,
                up: 0.78,
                down: -0.84,
            },
            controllers: [controller(-0.2), controller(0.2)],
        }
    }
}

impl SimFrame {
    /// The two eye views of this frame.
    pub fn views(&self) -> [XrView; 2] {
        let right_fov = Fov {
            left: -self.left_fov.right,
            right: -self.left_fov.left,
            ..self.left_fov
        };
        let eye = |offset: f32, fov| XrView {
            pose: Pose::new(
                self.head.position + self.head.orientation * Vec3::new(offset, 0.0, 0.0),
                self.head.orientation,
            ),
            fov,
        };
        [eye(-self.ipd * 0.5, self.left_fov), eye(self.ipd * 0.5, right_fov)]
    }
}

type Script = dyn FnMut(u64) -> SimFrame + Send + Sync;

/// The simulator's script (resource): called once per frame with the frame index (0, 1, …),
/// returns that frame's poses, buttons and session state. Without this resource the simulator
/// reports [`SimFrame::default`] every frame.
pub struct XrSimScript(Box<Script>);

impl XrSimScript {
    /// A script from a closure of the frame index.
    pub fn new(f: impl FnMut(u64) -> SimFrame + Send + Sync + 'static) -> Self {
        Self(Box::new(f))
    }
}

pub(crate) struct SimulatedBackend {
    eye_size: (u32, u32),
    frame: u64,
    state: SessionState,
}

impl SimulatedBackend {
    pub fn new(eye_size: (u32, u32)) -> Self {
        Self {
            eye_size,
            frame: 0,
            state: SessionState::Idle,
        }
    }
}

impl XrBackend for SimulatedBackend {
    fn kind(&self) -> XrBackendKind {
        XrBackendKind::Simulated
    }
    fn runtime_name(&self) -> String {
        "Space3d simulator".into()
    }
    fn eye_size(&self) -> (u32, u32) {
        self.eye_size
    }
    fn begin_frame(&mut self, resources: &mut Resources) -> Result<XrFrame, XrError> {
        let sim = match resources.get_mut::<XrSimScript>() {
            Some(script) => (script.0)(self.frame),
            None => SimFrame::default(),
        };
        self.frame += 1;
        // Once over, a session stays over (like a real runtime).
        if !matches!(self.state, SessionState::Exiting | SessionState::LossPending) {
            self.state = sim.state;
        }
        Ok(XrFrame {
            state: self.state,
            should_render: self.state.is_running(),
            head: sim.head,
            views: sim.views(),
            controllers: sim.controllers,
        })
    }
    fn end_frame(&mut self, _renderer: Option<&Renderer>, _eyes: [Option<&wgpu::Texture>; 2]) -> Result<(), XrError> {
        Ok(())
    }
}
