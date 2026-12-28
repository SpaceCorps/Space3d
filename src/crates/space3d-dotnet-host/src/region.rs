//! The engine's own copy of the shared memory. On the desktop C# uses this very copy.

use space3d_dotnet_wire::{self as wire, Action, Event, Header, Out, Row};

/// [`wire::REGION_BYTES`] bytes that never move.
///
/// All access goes through raw pointers, because the other half writes here while it is called.
pub struct Region(*mut u8);

// SAFETY: the pointer is to memory that only this value frees, and the engine runs its systems on
// one thread at a time.
unsafe impl Send for Region {}
// SAFETY: as above; nothing is read through a shared reference.
unsafe impl Sync for Region {}

fn layout() -> std::alloc::Layout {
    std::alloc::Layout::from_size_align(wire::REGION_BYTES as usize, 16).expect("a good layout")
}

impl Default for Region {
    fn default() -> Self {
        // SAFETY: the size is not zero.
        let start = unsafe { std::alloc::alloc_zeroed(layout()) };
        assert!(!start.is_null(), "no memory for the shared region");
        Self(start)
    }
}

impl Drop for Region {
    fn drop(&mut self) {
        // SAFETY: made in `default` with the same layout.
        unsafe { std::alloc::dealloc(self.0, layout()) }
    }
}

impl Region {
    pub fn address(&self) -> *mut u8 {
        self.0
    }

    /// `count` values from byte `at` on.
    fn slice<T>(&mut self, at: u32, count: u32) -> &mut [T] {
        assert!(at as usize + count as usize * size_of::<T>() <= wire::REGION_BYTES as usize);
        // SAFETY: in range, aligned (every place is a multiple of 16), any bits are a valid value of
        // the 32-bit types used below, and the borrow of `self` ends before C# is called.
        unsafe { std::slice::from_raw_parts_mut(self.0.add(at as usize).cast(), count as usize) }
    }

    pub fn header(&mut self) -> &mut Header {
        &mut self.slice(0, 1)[0]
    }

    pub fn actions(&mut self) -> &mut [Action] {
        self.slice(wire::ACTIONS_AT, wire::MAX_ACTIONS)
    }

    pub fn events(&mut self) -> &mut [Event] {
        self.slice(wire::EVENTS_AT, wire::MAX_EVENTS)
    }

    pub fn rows(&mut self, used: u32) -> &mut [Row] {
        self.slice(wire::ROWS_AT, used.min(wire::MAX_ROWS))
    }

    pub fn out(&mut self) -> &mut Out {
        &mut self.slice(wire::OUT_AT, 1)[0]
    }

    /// Take the commands so far.
    pub fn take_commands(&mut self) -> Vec<u8> {
        let used = std::mem::take(&mut self.out().commands_used);
        self.slice(wire::COMMANDS_AT, used.min(wire::COMMAND_BYTES)).to_vec()
    }

    pub fn call(&mut self) -> &mut [u8] {
        self.slice(wire::CALL_AT, wire::CALL_BYTES)
    }
}
