//! Translate winit callbacks into platform events, lifecycle changes and input.

use super::*;

impl ApplicationHandler for WinitRunner {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.window.is_none() {
            let Some(w) = self.create_window(event_loop) else {
                event_loop.exit();
                return;
            };
            // iOS: the window joins the app's scene (`crate::ios`).
            #[cfg(target_os = "ios")]
            crate::ios::attach(&w);
            #[cfg(target_arch = "wasm32")]
            crate::web::register_window(&w);
            self.window = Some(w);
        }
        let window = self.window.clone().expect("window");
        let scale = window.scale_factor();
        {
            let s = self.state();
            s.suspended = false;
            s.scale_factor = scale;
        }
        self.ensure_renderer(event_loop, &window);
        self.poll_layout(Instant::now(), true);
        let size = drawable_size(&window);
        self.on_resize(UVec2::new(size.width, size.height));
        self.send(PlatformEvent::Resumed);
        // Android: the system bars hidden again (the system shows them while the app is away).
        #[cfg(target_os = "android")]
        if crate::mobile::immersive()
            && let Some(android) = crate::mobile::android_app()
        {
            crate::android::hide_system_bars(&android);
        }
        space3d_core::BackgroundHooks::run(&mut self.app.resources, false);
        // Avoid a huge dt after returning from background.
        self.last_frame = None;
        window.request_redraw();
    }

    fn suspended(&mut self, _event_loop: &ActiveEventLoop) {
        // Android destroys the native window while in background: drop the surface now and
        // recreate it in `resumed`. Harmless elsewhere.
        if let Some(r) = self.app.resources.get_mut::<Renderer>() {
            r.remove_surface();
        }
        self.state().suspended = true;
        self.release_input();
        // The system hides the on-screen keyboard with the app: ask again after the resume.
        #[cfg(any(target_os = "android", target_os = "ios"))]
        {
            self.keyboard_shown = false;
        }
        self.send(PlatformEvent::Suspended);
        // No frame runs until the resume, so what must stop now (sound) hangs here.
        space3d_core::BackgroundHooks::run(&mut self.app.resources, true);
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, _id: WindowId, event: WindowEvent) {
        match event {
            WindowEvent::CloseRequested => {
                self.send(PlatformEvent::CloseRequested);
                if self.settings.exit_on_close {
                    self.exiting = true;
                    event_loop.exit();
                }
            }
            WindowEvent::Resized(size) => {
                // iOS: the whole screen (`drawable_size`), not the event's safe area. Elsewhere
                // the event's own size, which is the one the system announced.
                let size = if cfg!(target_os = "ios") {
                    self.window.as_deref().map_or(size, drawable_size)
                } else {
                    size
                };
                self.on_resize(UVec2::new(size.width, size.height));
            }
            WindowEvent::ScaleFactorChanged { scale_factor, .. } => {
                self.state().scale_factor = scale_factor;
                #[cfg(target_os = "windows")]
                if let Some(chrome) = &self.chrome {
                    chrome.set_scale(scale_factor as f32);
                }
                self.send(PlatformEvent::ScaleFactorChanged(scale_factor));
            }
            WindowEvent::Focused(focused) => {
                self.state().focused = focused;
                if focused {
                    // The layout may have been switched while another app had focus.
                    self.poll_layout(Instant::now(), true);
                    // Android: a dialog or the notification shade that took the focus may have
                    // shown the bars; hide them again.
                    #[cfg(target_os = "android")]
                    if crate::mobile::immersive()
                        && let Some(android) = crate::mobile::android_app()
                    {
                        crate::android::hide_system_bars(&android);
                    }
                } else {
                    self.release_input();
                }
                self.send(PlatformEvent::Focused(focused));
            }
            WindowEvent::KeyboardInput {
                event,
                #[cfg(target_os = "android")]
                device_id,
                ..
            } => {
                let pressed = event.state == ElementState::Pressed;
                // Android: a gamepad's buttons are keys of no place, and a known pad's arrow
                // keys are its d-pad (`crate::gamepad`).
                #[cfg(target_os = "android")]
                if self.android_pad_key(device_id, &event.physical_key, pressed) {
                    return;
                }
                // winit 0.30 leaves some keys unidentified or reports two keys as one (macOS
                // ISO and JIS keys): see `layout::physical_key`.
                match crate::layout::physical_key(event.physical_key) {
                    PhysicalKey::Code(code) => {
                        #[cfg(target_os = "macos")]
                        let code = if pressed {
                            code
                        } else {
                            let input = self.input();
                            crate::layout::macos_released_key(code, |k| input.pressed(k))
                        };
                        // An input method processed the key (Windows: the logical key `Process`):
                        // it is the IME's, not the game's (`crate::ime`).
                        let held = self.input().pressed(code);
                        if self.ime.swallows_key(&event.logical_key, pressed, held) {
                            return;
                        }
                        let key_event = KeyEvent {
                            physical: code,
                            key_without_modifiers: key_without_modifiers(&event),
                            logical_key: event.logical_key,
                            text: event.text.map(|t| t.to_string()),
                            location: event.location,
                            pressed,
                            repeat: event.repeat,
                        };
                        // Presses/releases the physical key, appends the text, learns the label.
                        self.input().inject_key_event(key_event);
                        // A browser on a Mac tells nothing of the keys let go while Cmd was down.
                        #[cfg(target_arch = "wasm32")]
                        if !pressed
                            && matches!(
                                code,
                                winit::keyboard::KeyCode::SuperLeft | winit::keyboard::KeyCode::SuperRight
                            )
                        {
                            self.input().release_plain_keys();
                        }
                    }
                    PhysicalKey::Unidentified(_) => {
                        // Android: Back is a key of no place (winit 0.30: `Unidentified`, logical
                        // `BrowserBack`).
                        if let Some(keys) = back_as_escape(&event.logical_key, pressed) {
                            for key_event in keys {
                                self.input().inject_key_event(key_event);
                            }
                        } else if pressed && let Some(text) = &event.text {
                            // iOS: the on-screen keyboard's Return is the text "\n" of no key.
                            if let Some(enter) = return_as_enter(text) {
                                for key_event in enter {
                                    self.input().inject_key_event(key_event);
                                }
                            } else {
                                self.input().inject_text(text);
                            }
                        }
                    }
                }
            }
            // The web: a frame that gets the keyboard while Ctrl is down saw no key event of it
            // (the page around it did), but the first key or click says it is.
            #[cfg(target_arch = "wasm32")]
            WindowEvent::ModifiersChanged(modifiers) => self.input().inject_modifiers(modifiers.state()),
            WindowEvent::MouseInput { state, button, .. } => {
                let b = MouseButton::from(button);
                // macOS: the strip under the title bar drags the window; neither that press
                // nor its release is the app's. (On Windows the system never sends them.)
                #[cfg(target_os = "macos")]
                if b == MouseButton::Left {
                    if state == ElementState::Pressed {
                        self.title_drag.0 = self.title_bar_press();
                        if self.title_drag.0 {
                            return;
                        }
                    } else if std::mem::take(&mut self.title_drag.0) {
                        return;
                    }
                }
                match state {
                    ElementState::Pressed => self.input().os_mouse_button(b, true),
                    ElementState::Released => self.input().os_mouse_button(b, false),
                }
            }
            WindowEvent::CursorMoved { position, .. } => {
                let p = Vec2::new(position.x as f32, position.y as f32);
                if self.raw_mouse_motion {
                    self.input().set_mouse_position(Some(p));
                } else {
                    self.input().inject_mouse_move(p);
                }
            }
            WindowEvent::CursorLeft { .. } => self.input().inject_mouse_left(),
            WindowEvent::MouseWheel { delta, .. } => {
                let d = match delta {
                    MouseScrollDelta::LineDelta(x, y) => Vec2::new(x, y),
                    MouseScrollDelta::PixelDelta(p) => Vec2::new(p.x as f32, p.y as f32) / PIXELS_PER_LINE,
                };
                self.input().inject_wheel(d);
            }
            WindowEvent::Touch(t) => {
                let p = Vec2::new(t.location.x as f32, t.location.y as f32);
                let phase = TouchPhase::from(t.phase);
                // Android: a pad's stick comes as a "touch" that never went down; it is the
                // stick, not a finger (`crate::gamepad::AndroidPads::touch`).
                #[cfg(target_os = "android")]
                {
                    let input = self.app.resources.init::<Input>();
                    if self.pads.touch(t.device_id, phase, p, input) {
                        return;
                    }
                }
                self.touch(t.id, phase, p);
                #[cfg(any(target_os = "android", target_os = "ios"))]
                match phase {
                    TouchPhase::Started => {
                        self.touch_down.retain(|(id, _)| *id != t.id);
                        self.touch_down.push((t.id, p));
                    }
                    TouchPhase::Cancelled => self.touch_down.retain(|(id, _)| *id != t.id),
                    TouchPhase::Ended => {
                        // Once the tap's click is through the UI (`touch_pointer`: three
                        // frames). Only a tap asks: a finger that scrolled a list or dragged a
                        // window beside a focused field does not bring back the keyboard the
                        // player put away.
                        let slop = crate::touch_pointer::TouchPointerConfig::SLOP_POINTS
                            * self.state().scale_factor.max(1.0) as f32;
                        let down = self.touch_down.iter().position(|(id, _)| *id == t.id);
                        if down
                            .map(|i| self.touch_down.swap_remove(i).1)
                            .is_some_and(|down| crate::window::lift_is_a_tap(down, p, slop))
                        {
                            self.keyboard_again = 5;
                        }
                    }
                    _ => {}
                }
            }
            // What an input method does. winit 0.30 sends it on a desktop only, when the game
            // allows IME (`apply_window_state`): iOS's on-screen keyboard arrives as key events
            // with text, and Android's only as far as the keyboard sends key events (ASCII;
            // src/docs/platforms.md). A desktop's goes to `Input::ime_events` (and a commit is not
            // also typed text: egui would enter it twice); anywhere else a commit is typed text.
            WindowEvent::Ime(ime) => {
                let input = self.app.resources.init::<Input>();
                self.ime.deliver(ime, input);
            }
            WindowEvent::RedrawRequested => self.frame(event_loop),
            _ => {}
        }
    }

    fn device_event(&mut self, _event_loop: &ActiveEventLoop, _id: DeviceId, event: DeviceEvent) {
        if let DeviceEvent::MouseMotion { delta } = event {
            // Raw motion is unaccelerated and keeps working with a locked cursor; once seen,
            // cursor moves only update the position.
            self.raw_mouse_motion = true;
            let delta = Vec2::new(delta.0 as f32, delta.1 as f32);
            #[cfg(target_arch = "wasm32")]
            let delta = self.spikes.filter(delta, crate::web::pointer_locked());
            self.input().inject_mouse_motion(delta);
        }
    }

    fn about_to_wait(&mut self, _event_loop: &ActiveEventLoop) {
        #[cfg(target_arch = "wasm32")]
        self.poll_pending_renderer();
        // A phone app in the background has no surface to draw to: sleep until the system
        // wakes it (measured on the emulator: a whole core spent polling otherwise). Frames,
        // and with them the game's systems, stand still until it is resumed.
        #[cfg(any(target_os = "android", target_os = "ios"))]
        {
            let suspended = self.state().suspended;
            // Android: the activity was destroyed (`crate::android`). Java's `onDestroy` waits
            // for this thread, so the loop ends here and `android_main_entry` ends the process.
            #[cfg(target_os = "android")]
            if (suspended || self.exiting)
                && !_event_loop.exiting()
                && crate::mobile::android_app().is_some_and(|a| crate::android::activity_destroyed(&a))
            {
                tracing::info!("Android: the activity is destroyed, leaving the event loop");
                self.exiting = true;
                _event_loop.exit();
                return;
            }
            _event_loop.set_control_flow(if suspended { ControlFlow::Wait } else { FRAME_FLOW });
            if suspended {
                return;
            }
        }
        #[cfg(target_arch = "wasm32")]
        {
            // Paused: no redraw request, so the browser stops calling requestAnimationFrame.
            let paused = crate::web::is_web_paused();
            _event_loop.set_control_flow(if paused { ControlFlow::Wait } else { FRAME_FLOW });
            if paused {
                return;
            }
        }
        if let Some(w) = &self.window {
            w.request_redraw();
        }
    }
}

/// The Enter key's press and release for a key event that is only the text of Return. iOS's
/// on-screen keyboard sends Return so (winit 0.30: `PhysicalKey::Unidentified`, text `"\n"`),
/// and a UI drops control characters from text, so the form would never be sent.
fn return_as_enter(text: &str) -> Option<[KeyEvent; 2]> {
    use crate::layout::{LogicalKey, NamedKey};
    matches!(text, "\n" | "\r" | "\r\n").then(|| {
        let enter = LogicalKey::Named(NamedKey::Enter);
        [
            KeyEvent::press(winit::keyboard::KeyCode::Enter, enter.clone()).with_text(None),
            KeyEvent::release(winit::keyboard::KeyCode::Enter, enter),
        ]
    })
}

/// Android's Back as two keys an app can read: `BrowserBack` (it was Back) and `Escape` (what
/// Back means in a UI: close what is open), pressed or released as Back is. winit 0.30 gives
/// Back as a key of no place (`PhysicalKey::Unidentified`) whose logical key is
/// `NamedKey::BrowserBack`, and reports it as handled, so the system does nothing more with
/// it: leaving the app on Back is the app's to do. (An app that targets Android 16 is not sent
/// the key at all unless its manifest opts out of the predictive back gesture.)
fn back_as_escape(logical: &winit::keyboard::Key, pressed: bool) -> Option<[KeyEvent; 2]> {
    use crate::layout::{LogicalKey, NamedKey};
    use winit::keyboard::KeyCode;
    (*logical == LogicalKey::Named(NamedKey::BrowserBack)).then(|| {
        let of = |code: KeyCode, named: NamedKey| {
            let key = LogicalKey::Named(named);
            if pressed {
                KeyEvent::press(code, key).with_text(None)
            } else {
                KeyEvent::release(code, key)
            }
        };
        [
            of(KeyCode::BrowserBack, NamedKey::BrowserBack),
            of(KeyCode::Escape, NamedKey::Escape),
        ]
    })
}

/// winit's `key_without_modifiers` where the platform has it (Windows, macOS, X11, Wayland).
#[cfg(any(
    target_os = "windows",
    target_os = "macos",
    all(
        unix,
        not(any(
            target_os = "ios",
            target_os = "android",
            target_os = "emscripten",
            target_os = "redox"
        ))
    )
))]
fn key_without_modifiers(event: &winit::event::KeyEvent) -> Option<winit::keyboard::Key> {
    use winit::platform::modifier_supplement::KeyEventExtModifierSupplement;
    Some(event.key_without_modifiers())
}

/// Web, Android, iOS: not reported (the logical key is used instead).
#[cfg(not(any(
    target_os = "windows",
    target_os = "macos",
    all(
        unix,
        not(any(
            target_os = "ios",
            target_os = "android",
            target_os = "emscripten",
            target_os = "redox"
        ))
    )
)))]
fn key_without_modifiers(_event: &winit::event::KeyEvent) -> Option<winit::keyboard::Key> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    /// iOS's Return (the text "\n" of an unidentified key) is the Enter key, pressed and
    /// released, with no text; any other text stays text.
    #[test]
    fn the_text_of_return_is_the_enter_key() {
        use winit::keyboard::KeyCode;
        for text in ["\n", "\r", "\r\n"] {
            let [down, up] = return_as_enter(text).expect("Return");
            assert_eq!(
                (down.physical, down.pressed, down.text.as_deref()),
                (KeyCode::Enter, true, None)
            );
            assert_eq!(
                (up.physical, up.pressed, up.text.as_deref()),
                (KeyCode::Enter, false, None)
            );
            let mut input = Input::default();
            input.inject_key_event(down);
            assert!(input.just_pressed(KeyCode::Enter));
            assert_eq!(input.text(), "");
            input.inject_key_event(up);
            assert!(!input.pressed(KeyCode::Enter));
        }
        assert!(return_as_enter("a").is_none());
        assert!(return_as_enter("\n\n").is_none());
        assert!(return_as_enter("").is_none());
    }

    /// Android's Back is the Back key and the Escape key, down with it and up with it; no
    /// other key of no place is.
    #[test]
    fn back_is_also_escape() {
        use crate::layout::{LogicalKey, NamedKey};
        use winit::keyboard::KeyCode;
        let back = LogicalKey::Named(NamedKey::BrowserBack);
        let mut input = Input::default();
        for key_event in back_as_escape(&back, true).expect("Back") {
            assert_eq!(key_event.text, None);
            input.inject_key_event(key_event);
        }
        assert!(input.just_pressed(KeyCode::BrowserBack) && input.just_pressed(KeyCode::Escape));
        assert_eq!(input.text(), "");
        for key_event in back_as_escape(&back, false).expect("Back") {
            input.inject_key_event(key_event);
        }
        assert!(!input.pressed(KeyCode::BrowserBack) && !input.pressed(KeyCode::Escape));
        assert!(back_as_escape(&LogicalKey::Named(NamedKey::BrowserForward), true).is_none());
        assert!(back_as_escape(&LogicalKey::Character("a".into()), true).is_none());
    }
}
