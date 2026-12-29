//! Build this game component locally with the developer's NVIDIA and Vulkan SDKs.

use dlss_wgpu::super_resolution::{
    DlssSuperResolution, DlssSuperResolutionExposure, DlssSuperResolutionRenderParameters,
};
use dlss_wgpu::{DlssFeatureFlags as Flags, DlssPerfQualityMode, DlssSdk, FeatureSupport};
use sdk::render::dlss::provider::*;
use std::sync::{Arc, Mutex};
use uuid::Uuid;
use wgpu::{Adapter, CommandBuffer, CommandEncoder, Device, DeviceDescriptor, Instance, Queue};

#[derive(Default)]
struct Backend {
    project: Uuid,
    support: FeatureSupport,
}

struct Ngx(Arc<Mutex<DlssSdk>>);
struct Quality(DlssSuperResolution);

impl Provider for Backend {
    fn open(&mut self, project: u128) -> Result<Instance> {
        self.project = Uuid::from_u128(project);
        dlss_wgpu::create_instance(
            self.project,
            &wgpu::InstanceDescriptor::new_without_display_handle_from_env(),
            &mut self.support,
        )
        .map_err(|e| e.to_string())
    }

    fn device(&mut self, adapter: &Adapter, desc: &DeviceDescriptor<'_>) -> Result<(Device, Queue, Sdk)> {
        let (device, queue) = dlss_wgpu::request_device(self.project, adapter, desc, &mut self.support, None)
            .map_err(|e| e.to_string())?;
        if !self.support.super_resolution_supported {
            return Err("Super Resolution unavailable".into());
        }
        let sdk = DlssSdk::new(self.project, device.clone()).map_err(|e| e.to_string())?;
        Ok((device, queue, Arc::new(Ngx(sdk))))
    }
}

impl Session for Ngx {
    fn context(&self, device: &Device, queue: &Queue, size: [u32; 2]) -> Result<Resolution> {
        let sr = DlssSuperResolution::new(
            size,
            DlssPerfQualityMode::Quality,
            Flags::HighDynamicRange | Flags::LowResolutionMotionVectors | Flags::AutoExposure | Flags::InvertedDepth,
            self.0.clone(),
            device,
            queue,
        )
        .map_err(|e| e.to_string())?;
        Ok(Box::new(Quality(sr)))
    }
}

impl SuperResolution for Quality {
    fn render_resolution(&self) -> [u32; 2] {
        self.0.render_resolution()
    }

    fn suggested_jitter(&self, frame: u32, size: [u32; 2]) -> [f32; 2] {
        self.0.suggested_jitter(frame, size)
    }

    fn render(&mut self, frame: Frame<'_>, encoder: &mut CommandEncoder, adapter: &Adapter) -> Result<CommandBuffer> {
        self.0
            .render(
                DlssSuperResolutionRenderParameters {
                    color: frame.color,
                    depth: frame.depth,
                    motion_vectors: frame.motion_vectors,
                    exposure: DlssSuperResolutionExposure::Automatic,
                    bias: None,
                    dlss_output: frame.dlss_output,
                    reset: frame.reset,
                    jitter_offset: frame.jitter_offset,
                    partial_texture_size: Some(self.render_resolution()),
                    motion_vector_scale: Some([1., 1.]),
                },
                encoder,
                adapter,
            )
            .map_err(|e| e.to_string())
    }
}

/// # Safety
/// Caller provides a readable byte slice for the lifetime of the call and
/// keeps this library loaded while the application can use the registered API.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn space3d_install_dlss_v1(bytes: *const u8, len: usize) -> bool {
    let Some(id) = BUILD_ID else { return false };
    if bytes.is_null() || len != id.len() {
        return false;
    }
    // SAFETY: bounded by the fixed expected ID length and caller's contract.
    let given = unsafe { std::slice::from_raw_parts(bytes, len) };
    given == id.as_bytes() && register(|| Box::<Backend>::default())
}
