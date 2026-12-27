use std::ops::Range;

/// What an input method tells the app (`Input::ime_events`, one frame's worth in order).
///
/// winit's `Ime` with the cursor in characters. The usual order on Windows is
/// `Enabled`, `Preedit` (growing), then `Preedit("")` and `Commit`, then `Disabled`; macOS
/// sends an empty `Preedit` before every `Commit` and Wayland empty ones with no composition, so
/// a consumer must not rely on the order beyond this: a `Preedit` with text starts or updates a
/// composition; an empty one, a `Commit` or a `Disabled` ends it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ImeEvent {
    /// The input method started (winit `Ime::Enabled`).
    Enabled,
    /// What is being composed. An empty `text` ends the composition (nothing is committed).
    Preedit {
        /// The composition string.
        text: String,
        /// The part of `text` the IME is converting now (the active clause, or the caret as an
        /// empty range) as **character** offsets into `text`; `None`: it shows none. (winit
        /// gives byte offsets: [`ImeEvent::from_winit`] converts them.)
        cursor: Option<Range<usize>>,
    },
    /// The finished text.
    Commit(String),
    /// The input method ended (winit `Ime::Disabled`), or the window turned it off.
    Disabled,
}

impl ImeEvent {
    /// winit's event as ours: the preedit's cursor from byte offsets to character offsets
    /// (`你好` is 6 bytes and 2 characters), clamped to the text and to character boundaries.
    pub fn from_winit(ime: winit::event::Ime) -> Self {
        use winit::event::Ime;
        match ime {
            Ime::Enabled => Self::Enabled,
            Ime::Preedit(text, cursor) => {
                let cursor = cursor.map(|(start, end)| char_range(&text, start, end));
                Self::Preedit { text, cursor }
            }
            Ime::Commit(text) => Self::Commit(text),
            Ime::Disabled => Self::Disabled,
        }
    }
}

/// The byte range `start..end` of `text` as a range of characters. An offset past the end or
/// inside a character (an IME that counts in another unit) moves back to the boundary before it;
/// a backwards range is turned around.
fn char_range(text: &str, start: usize, end: usize) -> Range<usize> {
    let to_chars = |mut byte: usize| {
        byte = byte.min(text.len());
        while !text.is_char_boundary(byte) {
            byte -= 1;
        }
        text[..byte].chars().count()
    };
    let (a, b) = (to_chars(start), to_chars(end));
    a.min(b)..a.max(b)
}
