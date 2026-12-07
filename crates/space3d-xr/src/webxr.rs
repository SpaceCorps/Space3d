//! WebXR backend (feature `webxr`, wasm32): poses plus a mono fallback.
//!
//! What it does: [`request_webxr_session`] (call it from a click or key handler: browsers only
//! grant immersive sessions on a user gesture) starts an `immersive-vr` session with a
//! `local-floor` space. The session's own animation loop (`XRSession.requestAnimationFrame`, in
//! the small JS module below) records the viewer, both eyes (pose and field of view, read from
//! the projection matrices) and the controllers (`xr-standard` gamepads) into a buffer the
//! engine reads every `PreUpdate`. The left eye's camera renders into the page's canvas, and
//! the JS loop draws that canvas into both eyes of the session's `XRWebGLLayer`: the headset
//! shows a correct-FOV, head-tracked but **mono** image one engine frame behind the headset.
//!
//! Why not stereo straight into the XR layer (docs/xr.md, "WebXR"):
//! * the engine's web device is WebGPU when the browser has it, and WebXR has no WebGPU layer
//!   in stable browsers (`XRGPUBinding` is behind flags); an `XRWebGLLayer` needs a WebGL
//!   context;
//! * on WebGL2, wgpu creates its own context and exposes no public way to draw into an
//!   external `WebGLFramebuffer` (wgpu-hal's GLES `TextureInner::ExternalFramebuffer` exists,
//!   but only through hal and with one color attachment, no depth);
//! * WebXR frames must be drawn inside the session's animation callback, while the engine's
//!   web loop runs on winit's `window.requestAnimationFrame`, which headset browsers throttle
//!   or pause during immersive sessions.

use crate::{
    ControllerState, Fov, Pose, SessionState, XrBackend, XrBackendKind, XrError, XrFrame, XrPlugin, XrView,
};
use glam::{Quat, Vec2, Vec3};
use space3d_core::Resources;
use space3d_render::Renderer;
use wasm_bindgen::prelude::*;

#[wasm_bindgen(inline_js = r#"
const S = { state: 0, buf: new Float32Array(80), session: null, gl: null, prog: null, tex: null, space: null };
export function s3d_xr_supported() {
  if (!navigator.xr) return Promise.resolve(false);
  return navigator.xr.isSessionSupported('immersive-vr').catch(() => false);
}
function compile(gl) {
  const vs = `#version 300 es
  out vec2 uv; void main() { vec2 p = vec2(float((gl_VertexID << 1) & 2), float(gl_VertexID & 2));
  uv = vec2(p.x, 1.0 - p.y); gl_Position = vec4(p * 2.0 - 1.0, 0.0, 1.0); }`;
  const fs = `#version 300 es
  precision mediump float; in vec2 uv; uniform sampler2D t; out vec4 c; void main() { c = texture(t, uv); }`;
  const p = gl.createProgram();
  for (const [ty, src] of [[gl.VERTEX_SHADER, vs], [gl.FRAGMENT_SHADER, fs]]) {
    const s = gl.createShader(ty); gl.shaderSource(s, src); gl.compileShader(s); gl.attachShader(p, s);
  }
  gl.linkProgram(p); return p;
}
function pose(o, i, t) {
  const p = t.position, q = t.orientation;
  o[i] = p.x; o[i + 1] = p.y; o[i + 2] = p.z; o[i + 3] = q.x; o[i + 4] = q.y; o[i + 5] = q.z; o[i + 6] = q.w;
}
function frame(time, xf) {
  const session = xf.session;
  session.requestAnimationFrame(frame);
  const b = S.buf, layer = session.renderState.baseLayer;
  const vp = xf.getViewerPose(S.space);
  if (!vp) return;
  b[1] = layer.framebufferWidth; b[2] = layer.framebufferHeight;
  pose(b, 3, vp.transform);
  for (let v = 0; v < 2 && v < vp.views.length; v++) {
    const view = vp.views[v], m = view.projectionMatrix, o = 10 + v * 11;
    pose(b, o, view.transform);
    b[o + 7] = Math.atan((m[8] - 1) / m[0]); b[o + 8] = Math.atan((m[8] + 1) / m[0]);
    b[o + 9] = Math.atan((m[9] + 1) / m[5]); b[o + 10] = Math.atan((m[9] - 1) / m[5]);
  }
  for (let h = 0; h < 2; h++) b[32 + h * 23] = 0;
  for (const src of session.inputSources) {
    const h = src.handedness === 'left' ? 0 : src.handedness === 'right' ? 1 : -1;
    if (h < 0 || !src.gripSpace) continue;
    const o = 32 + h * 23, g = xf.getPose(src.gripSpace, S.space), a = xf.getPose(src.targetRaySpace, S.space);
    if (!g) continue;
    b[o] = 1; pose(b, o + 1, g.transform); pose(b, o + 8, (a || g).transform);
    const gp = src.gamepad, btn = (i) => (gp && gp.buttons[i] ? gp.buttons[i].value : 0);
    const ax = (i) => (gp && gp.axes.length > i ? gp.axes[i] : 0);
    b[o + 15] = btn(0); b[o + 16] = btn(1); b[o + 17] = ax(2); b[o + 18] = -ax(3);
    b[o + 19] = btn(3); b[o + 20] = btn(4); b[o + 21] = btn(5); b[o + 22] = 0;
  }
  // Mono mirror: the engine's canvas (the left eye camera) into every view of the layer.
  const gl = S.gl, canvas = document.querySelector('canvas');
  gl.bindFramebuffer(gl.FRAMEBUFFER, layer.framebuffer);
  gl.clearColor(0, 0, 0, 1); gl.clear(gl.COLOR_BUFFER_BIT);
  if (canvas && canvas.width > 0) {
    gl.bindTexture(gl.TEXTURE_2D, S.tex);
    try { gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, gl.RGBA, gl.UNSIGNED_BYTE, canvas); } catch (e) {}
    gl.useProgram(S.prog);
    for (const view of vp.views) {
      const v = layer.getViewport(view); gl.viewport(v.x, v.y, v.width, v.height); gl.drawArrays(gl.TRIANGLES, 0, 3);
    }
  }
}
export function s3d_xr_request() {
  if (!navigator.xr) { S.state = 5; return Promise.resolve(false); }
  S.state = 1;
  return navigator.xr.requestSession('immersive-vr', { optionalFeatures: ['local-floor'] }).then(async (session) => {
    const c = document.createElement('canvas');
    const gl = c.getContext('webgl2', { xrCompatible: true, alpha: false });
    S.gl = gl; S.prog = compile(gl); S.tex = gl.createTexture();
    gl.bindTexture(gl.TEXTURE_2D, S.tex);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, gl.LINEAR);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_S, gl.CLAMP_TO_EDGE);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_T, gl.CLAMP_TO_EDGE);
    session.updateRenderState({ baseLayer: new XRWebGLLayer(session, gl) });
    S.space = await session.requestReferenceSpace('local-floor').catch(() => session.requestReferenceSpace('local'));
    session.addEventListener('end', () => { S.state = 4; S.session = null; });
    session.addEventListener('visibilitychange', () => { S.state = session.visibilityState === 'visible' ? 3 : 2; });
    S.session = session; S.state = 3;
    session.requestAnimationFrame(frame);
    return true;
  }).catch((e) => { console.warn('WebXR session refused:', e); S.state = 5; return false; });
}
export function s3d_xr_end() { if (S.session) S.session.end(); }
export function s3d_xr_poll() { S.buf[0] = S.state; return S.buf; }
"#)]
extern "C" {
    fn s3d_xr_supported() -> js_sys::Promise;
    fn s3d_xr_request() -> js_sys::Promise;
    fn s3d_xr_end();
    fn s3d_xr_poll() -> js_sys::Float32Array;
}

/// Whether the browser offers `immersive-vr` sessions (`navigator.xr.isSessionSupported`).
pub async fn webxr_supported() -> bool {
    wasm_bindgen_futures::JsFuture::from(s3d_xr_supported())
        .await
        .ok()
        .and_then(|v| v.as_bool())
        .unwrap_or(false)
}

/// Ask for an immersive-vr session. Call it from a user gesture (click, key press); the result
/// arrives as [`XrState::state`](crate::XrState) (`Focused` once granted, `Exiting` when
/// refused or ended).
pub fn request_webxr_session() {
    wasm_bindgen_futures::spawn_local(async {
        let _ = wasm_bindgen_futures::JsFuture::from(s3d_xr_request()).await;
    });
}

/// End the immersive session, if any.
pub fn end_webxr_session() {
    s3d_xr_end();
}

/// The session's state as the JS side reports it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WebXrStatus {
    /// No session requested.
    Idle,
    /// `requestSession` is pending.
    Requesting,
    /// Shown, without input focus.
    Visible,
    /// Shown with input focus.
    Focused,
    /// The session ended.
    Ended,
    /// The browser refused the session (no headset, no user gesture, no WebXR).
    Refused,
}

pub(crate) struct WebXrBackend {
    eye_size: (u32, u32),
}

impl WebXrBackend {
    pub fn new(plugin: &XrPlugin) -> Self {
        Self {
            eye_size: plugin.eye_size.unwrap_or((1024, 1024)),
        }
    }
}

fn read_pose(b: &[f32], i: usize) -> Pose {
    Pose::new(
        Vec3::new(b[i], b[i + 1], b[i + 2]),
        Quat::from_xyzw(b[i + 3], b[i + 4], b[i + 5], b[i + 6]).normalize(),
    )
}

impl XrBackend for WebXrBackend {
    fn kind(&self) -> XrBackendKind {
        XrBackendKind::WebXr
    }
    fn runtime_name(&self) -> String {
        "WebXR".into()
    }
    fn eye_size(&self) -> (u32, u32) {
        self.eye_size
    }
    fn mono_primary(&self) -> bool {
        true
    }
    fn begin_frame(&mut self, _resources: &mut Resources) -> Result<XrFrame, XrError> {
        let b = s3d_xr_poll().to_vec();
        let status = match b[0] as u32 {
            1 => WebXrStatus::Requesting,
            2 => WebXrStatus::Visible,
            3 => WebXrStatus::Focused,
            4 => WebXrStatus::Ended,
            5 => WebXrStatus::Refused,
            _ => WebXrStatus::Idle,
        };
        let state = match status {
            WebXrStatus::Idle | WebXrStatus::Requesting => SessionState::Idle,
            WebXrStatus::Visible => SessionState::Visible,
            WebXrStatus::Focused => SessionState::Focused,
            // A refused session is idle again: the page can ask once more.
            WebXrStatus::Refused => SessionState::Idle,
            WebXrStatus::Ended => SessionState::Exiting,
        };
        let view = |o: usize| XrView {
            pose: read_pose(&b, o),
            fov: Fov {
                left: b[o + 7],
                right: b[o + 8],
                up: b[o + 9],
                down: b[o + 10],
            },
        };
        let hand = |o: usize| ControllerState {
            tracked: b[o] > 0.5,
            grip: read_pose(&b, o + 1),
            aim: read_pose(&b, o + 8),
            trigger: b[o + 15],
            squeeze: b[o + 16],
            thumbstick: Vec2::new(b[o + 17], b[o + 18]),
            thumbstick_click: b[o + 19] > 0.5,
            primary: b[o + 20] > 0.5,
            secondary: b[o + 21] > 0.5,
            menu: b[o + 22] > 0.5,
        };
        Ok(XrFrame {
            state,
            should_render: state.is_running(),
            head: read_pose(&b, 3),
            views: [view(10), view(21)],
            controllers: [hand(32), hand(55)],
        })
    }
    fn end_frame(&mut self, _renderer: Option<&Renderer>, _eyes: [Option<&wgpu::Texture>; 2]) -> Result<(), XrError> {
        // The JS loop mirrors the canvas into the XR layer in the session's own frame callback.
        Ok(())
    }
}
