//! Apple's Simulator has no indirect command buffers, and its Metal device ends the process when asked
//! for one: `-[MTLSimDevice newIndirectCommandBufferWithDescriptor:maxCommandCount:options:]` fails the
//! assertion "not supported in the simulator". wgpu 31.0.1 asks while it opens a device, to find out
//! whether multi-draws may go through such buffers (gfx-rs/wgpu#11504), so every renderer in the
//! Simulator died there.
//!
//! [`refuse_indirect_command_buffers`] makes the Simulator's device give that method's other answer,
//! nil. wgpu takes it: its multi-draws stay a loop of draws. Builds for devices and for other systems
//! have none of this. wgpu's own fix (gfx-rs/wgpu#11209, in no 31.x release yet) makes this crate
//! unneeded.
#![warn(missing_docs)]

/// Call before a wgpu device is opened. Calling it again does nothing, and so does calling it anywhere
/// but in Apple's Simulator.
pub fn refuse_indirect_command_buffers() {
    #[cfg(all(target_vendor = "apple", target_abi = "sim"))]
    simulator::refuse_indirect_command_buffers();
}

#[cfg(all(target_vendor = "apple", target_abi = "sim"))]
mod simulator {
    use objc2::ffi::{class_replaceMethod, method_getTypeEncoding};
    use objc2::runtime::{AnyClass, AnyObject, Imp, Sel};
    use objc2::sel;
    use objc2_metal::MTLCreateSystemDefaultDevice;

    type NewBuffer = unsafe extern "C-unwind" fn(*mut AnyObject, Sel, *mut AnyObject, usize, usize) -> *mut AnyObject;

    /// `-[id<MTLDevice> newIndirectCommandBufferWithDescriptor:maxCommandCount:options:]`, answering nil.
    unsafe extern "C-unwind" fn no_buffer(
        _device: *mut AnyObject,
        _cmd: Sel,
        _descriptor: *mut AnyObject,
        _max_count: usize,
        _options: usize,
    ) -> *mut AnyObject {
        std::ptr::null_mut()
    }

    pub(super) fn refuse_indirect_command_buffers() {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            // The class of the device that wgpu will ask: the Simulator's own, or the wrapper that
            // Xcode's Metal validation puts around it.
            let Some(device) = MTLCreateSystemDefaultDevice() else {
                return;
            };
            let device: &AnyObject = (*device).as_ref();
            let class = device.class();
            let name = sel!(newIndirectCommandBufferWithDescriptor:maxCommandCount:options:);
            let Some(method) = class.instance_method(name) else {
                return;
            };
            // SAFETY: `no_buffer` takes the method's arguments (self, _cmd, an object and two
            // NSUIntegers) and returns an object, and it goes in under the method's own type encoding.
            // nil is an answer callers must expect, for a buffer that cannot be made; wgpu checks for it.
            unsafe {
                class_replaceMethod(
                    std::ptr::from_ref::<AnyClass>(class).cast_mut(),
                    name,
                    std::mem::transmute::<NewBuffer, Imp>(no_buffer),
                    method_getTypeEncoding(method),
                );
            }
        });
    }
}
