//! Optional game-local DLSS provider for the desktop SDK.
//! The Rust interface is private to one SDK build. The provider links the same
//! engine and registers callbacks only after an exact build ID check.
use std::sync::{Arc, OnceLock};
use wgpu::{Adapter, CommandBuffer, CommandEncoder, Device, DeviceDescriptor, Instance, Queue, TextureView};

/// Error messages from the game extension.
pub type Result<T> = std::result::Result<T, String>;
/// Device session retained across resizes.
pub type Sdk = Arc<dyn Session>;
/// Per-size upscaling context.
pub type Resolution = Box<dyn SuperResolution>;

/// Per-application extension negotiation, carried from instance to device creation.
pub trait Provider: Send {
    /// Create an instance with the required Vulkan extensions.
    fn open(&mut self, project: u128) -> Result<Instance>;
    /// Create a compatible device and initialize the application session.
    fn device(&mut self, adapter: &Adapter, desc: &DeviceDescriptor<'_>) -> Result<(Device, Queue, Sdk)>;
}

/// Keeps NGX alive across resizes.
pub trait Session: Send + Sync {
    /// Create a Quality context for this output size.
    fn context(&self, device: &Device, queue: &Queue, size: [u32; 2]) -> Result<Resolution>;
}

/// Frame resources submitted after the scene has been rendered.
pub struct Frame<'a> {
    /// Linear HDR input at the requested render resolution.
    pub color: &'a TextureView,
    /// Single-sample reversed depth.
    pub depth: &'a TextureView,
    /// Current-to-previous offsets in input pixels.
    pub motion_vectors: &'a TextureView,
    /// Full resolution HDR target.
    pub dlss_output: &'a TextureView,
    /// Invalidate history after a camera cut or skipped frame.
    pub reset: bool,
    /// Projection jitter used for this frame, in input pixels.
    pub jitter_offset: [f32; 2],
}

/// Device-specific implementation of the temporal resolve.
pub trait SuperResolution: Send + Sync {
    /// Preferred input size in pixels.
    fn render_resolution(&self) -> [u32; 2];
    /// Projection jitter at a specific frame index.
    fn suggested_jitter(&self, frame: u32, size: [u32; 2]) -> [f32; 2];
    /// Encode the resolve and return commands to submit after the scene.
    fn render(&mut self, frame: Frame<'_>, encoder: &mut CommandEncoder, adapter: &Adapter) -> Result<CommandBuffer>;
}

type Factory = fn() -> Box<dyn Provider>;
static FACTORY: OnceLock<Factory> = OnceLock::new();

/// Install the game provider once, before creating a renderer.
pub fn register(factory: Factory) -> bool {
    FACTORY.set(factory).is_ok()
}

/// Exact native extension compatibility identifier for this SDK.
pub const BUILD_ID: Option<&str> = option_env!("SPACE3D_PROVIDER_ID");

fn load() -> Result<()> {
    let id = BUILD_ID.ok_or("provider requires a packaged desktop SDK")?;
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let path = exe.with_file_name(if cfg!(windows) {
        "space3d_dlss.dll"
    } else {
        "libspace3d_dlss.so"
    });
    if !path.is_file() {
        return Err("optional Space3D DLSS provider missing beside game executable".into());
    }
    // SAFETY: this is trusted native game code in the application's directory.
    // No DLL search by basename, working directory or user-supplied path. The
    // entry point checks the SDK ID before crossing the typed Rust boundary.
    let library = unsafe { libloading::Library::new(path) }.map_err(|e| e.to_string())?;
    type Install = unsafe extern "C" fn(*const u8, usize) -> bool;
    // SAFETY: fixed C ABI for version negotiation. Keep code resident while any
    // registered factory, GPU resource or outstanding callback can reference it.
    unsafe {
        let install = library
            .get::<Install>(b"space3d_install_dlss_v1\0")
            .map_err(|e| e.to_string())?;
        if !install(id.as_ptr(), id.len()) {
            return Err("DLSS provider belongs to another SDK build".into());
        }
    }
    std::mem::forget(library);
    Ok(())
}

pub(super) fn create() -> Result<Box<dyn Provider>> {
    static LOADED: OnceLock<Result<()>> = OnceLock::new();
    if FACTORY.get().is_none() {
        LOADED.get_or_init(load).clone()?;
    }
    Ok(FACTORY.get().ok_or("provider did not register")?())
}
