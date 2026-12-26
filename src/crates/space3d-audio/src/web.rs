//! The browser's output device.
//!
//! The same as kira's own web backend, except that it keeps hold of the stream. A browser holds
//! an `AudioContext` suspended until the page has had a click, a key or a touch, and cpal asks it
//! to resume only once, when the stream is made, which is before any of those. Without asking
//! again a web build stays silent.

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use kira::backend::{Backend, Renderer};
use send_wrapper::SendWrapper;
use wasm_bindgen::JsCast;
use wasm_bindgen::closure::Closure;

/// The input a browser takes as the user's go-ahead for sound.
const GESTURES: [&str; 4] = ["keydown", "pointerdown", "pointerup", "touchend"];

pub(crate) struct WebBackend {
    // The browser's handles stay on the one thread a web build has.
    state: SendWrapper<State>,
}

enum State {
    Ready {
        device: cpal::Device,
        config: cpal::StreamConfig,
    },
    Playing {
        _output: Output,
    },
    Empty,
}

/// The page listeners that let the running stream be heard. Their closure owns the stream.
struct Output {
    window: web_sys::Window,
    resume: Closure<dyn FnMut()>,
}

impl Output {
    /// Ask the stream to play again on every gesture: the first one starts the sound, and a
    /// later one brings it back if the browser suspended it. Asking while it plays does nothing.
    fn new(window: web_sys::Window, stream: cpal::Stream) -> Result<Self, String> {
        let resume = Closure::<dyn FnMut()>::new(move || {
            if let Err(err) = stream.play() {
                tracing::warn!(%err, "could not resume audio");
            }
        });
        let output = Self { window, resume };
        for gesture in GESTURES {
            // Capture: heard even if something on the page stops the event on its way.
            output
                .window
                .add_event_listener_with_callback_and_bool(gesture, output.resume.as_ref().unchecked_ref(), true)
                .map_err(|_| "could not listen for input on the page".to_string())?;
        }
        Ok(output)
    }
}

impl Drop for Output {
    fn drop(&mut self) {
        for gesture in GESTURES {
            let _ = self.window.remove_event_listener_with_callback_and_bool(
                gesture,
                self.resume.as_ref().unchecked_ref(),
                true,
            );
        }
    }
}

impl Backend for WebBackend {
    type Settings = ();
    type Error = String;

    fn setup((): (), _internal_buffer_size: usize) -> Result<(Self, u32), String> {
        let device = cpal::default_host()
            .default_output_device()
            .ok_or("no default output device")?;
        let config = device.default_output_config().map_err(|e| e.to_string())?.config();
        let sample_rate = config.sample_rate;
        let state = SendWrapper::new(State::Ready { device, config });
        Ok((Self { state }, sample_rate))
    }

    fn start(&mut self, mut renderer: Renderer) -> Result<(), String> {
        let State::Ready { device, config } = std::mem::replace(&mut *self.state, State::Empty) else {
            return Err("audio output already started".into());
        };
        let window = web_sys::window().ok_or("no window")?;
        let channels = config.channels;
        let stream = device
            .build_output_stream(
                config,
                move |data: &mut [f32], _| {
                    renderer.on_start_processing();
                    renderer.process(data, channels);
                },
                |_| {},
                None,
            )
            .map_err(|e| e.to_string())?;
        // Starts at once where the browser already allows sound.
        stream.play().map_err(|e| e.to_string())?;
        *self.state = State::Playing {
            _output: Output::new(window, stream)?,
        };
        Ok(())
    }
}
