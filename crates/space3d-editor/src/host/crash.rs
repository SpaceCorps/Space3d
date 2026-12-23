//! A panic ends the program for good: no frame runs after it, so that nobody would tell the page.

use super::line::cut;
use space3d_editor_protocol::Event;

/// From now on a panic is told to the page around the frame, and the browser's console as before.
pub(crate) fn tell_the_page_of_a_crash() {
    console_error_panic_hook::set_once();
    let before = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |panic| {
        before(panic);
        let why = panic.payload_as_str().unwrap_or("no reason was given");
        let error = Event::Error {
            message: cut(format!("The editor stopped: {why}")),
            fatal: true,
        };
        space3d_host_bridge::post(&error.to_json());
    }));
}
