//! The line to the page ([`Line`]), which keeps errors from flooding it.

use super::HostTransport;
use space3d_editor_protocol::Event;
use std::collections::HashSet;

/// So many different errors are told in one frame, and then how many more there were.
const ERRORS_A_FRAME: usize = 16;
/// The longest error, in characters.
const LONGEST_ERROR: usize = 300;

pub(super) struct Line {
    transport: Box<dyn HostTransport>,
    /// The errors of this frame.
    errors: HashSet<String>,
    /// How many more there were.
    unsaid: usize,
}

impl Line {
    pub(super) fn new(transport: impl HostTransport) -> Self {
        Self {
            transport: Box::new(transport),
            errors: HashSet::new(),
            unsaid: 0,
        }
    }

    pub(super) fn receive(&mut self) -> Vec<String> {
        self.transport.receive()
    }

    pub(super) fn send(&mut self, event: Event) {
        self.transport.send(&event.to_json());
    }

    /// Tell an error that the page waits for.
    pub(super) fn surely(&mut self, message: impl Into<String>) {
        let message = cut(message.into());
        self.errors.insert(message.clone());
        self.send(Event::Error { message, fatal: false });
    }

    /// Tell an error, but the same one only once a frame, and not without end.
    pub(super) fn error(&mut self, message: impl Into<String>) {
        let message = cut(message.into());
        if self.errors.contains(&message) {
            return;
        }
        if self.errors.len() < ERRORS_A_FRAME {
            self.surely(message);
        } else {
            self.unsaid += 1;
        }
    }

    pub(super) fn end_frame(&mut self) {
        let unsaid = std::mem::take(&mut self.unsaid);
        if unsaid > 0 {
            self.surely(format!("and {unsaid} more errors"));
        }
        self.errors.clear();
    }
}

pub(super) fn cut(mut message: String) -> String {
    if let Some((end, _)) = message.char_indices().nth(LONGEST_ERROR) {
        message.truncate(end);
        message.push('…');
    }
    message
}
