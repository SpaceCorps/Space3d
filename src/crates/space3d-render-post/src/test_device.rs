//! A real offscreen GPU for pass tests. These tests submit their own command
//! buffers, so they only need the device, queue and detected capabilities.

use crate::caps::{GraphicsCaps, RenderCapabilities, WANTED_FEATURES};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

pub(crate) struct TestDevice {
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
    #[cfg(not(target_arch = "wasm32"))]
    pub backend: wgpu::Backend,
    pub graphics: GraphicsCaps,
    error_count: Arc<AtomicU64>,
}

impl TestDevice {
    pub fn errors(&self) -> u64 {
        self.error_count.load(Ordering::Relaxed)
    }
}

pub(crate) async fn request() -> Result<TestDevice, String> {
    if space3d_gpu::gpu_disabled_by_env() {
        return Err("SPACE3D_NO_GPU is set".into());
    }
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle_from_env());
    let adapter = instance
        .request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            ..Default::default()
        })
        .await
        .map_err(|e| e.to_string())?;
    let (device, queue) = adapter
        .request_device(&wgpu::DeviceDescriptor {
            label: Some("space3d post tests"),
            required_features: adapter.features() & WANTED_FEATURES,
            required_limits: adapter.limits(),
            ..Default::default()
        })
        .await
        .map_err(|e| e.to_string())?;
    let error_count = Arc::new(AtomicU64::new(0));
    let errors = Arc::clone(&error_count);
    device.on_uncaptured_error(Arc::new(move |err: wgpu::Error| {
        errors.fetch_add(1, Ordering::Relaxed);
        eprintln!("uncaptured post-processing GPU error: {err}");
    }));
    let caps = RenderCapabilities::detect(&adapter, &device);
    let graphics = GraphicsCaps::detect(&adapter, &device, &caps);
    Ok(TestDevice {
        device,
        queue,
        #[cfg(not(target_arch = "wasm32"))]
        backend: caps.adapter.backend,
        graphics,
        error_count,
    })
}
