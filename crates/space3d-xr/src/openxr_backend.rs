//! Desktop OpenXR backend (feature `openxr`).
//!
//! Setup follows `XR_KHR_vulkan_enable2`: the runtime creates the Vulkan instance and device
//! (it may add the extensions its compositor needs), wgpu wraps them through `wgpu::hal`, and
//! the engine's [`Renderer`] is built on that device ([`Renderer::from_device`]). Each eye has
//! its own swapchain; after the frame the eye's render target is drawn into the acquired image
//! ([`EyeBlitter`]) on the queue the session was created with, then released, and the frame
//! ends with one projection layer.
//!
//! The Vulkan instance and device are never destroyed by wgpu (no-op drop callbacks): the
//! session must outlive them and resources drop in no defined order, so they live until the
//! process exits.

use crate::{
    ControllerState, EyeBlitter, Fov, Pose, SessionState, XrBackend, XrBackendKind, XrError, XrFrame, XrPlugin, XrView,
};
use ash::vk::{self, Handle};
use glam::{Quat, Vec2, Vec3};
use openxr as xr;
use space3d_core::Resources;
use space3d_render::{Renderer, RendererConfig};
use std::sync::Mutex;
use wgpu::hal;

const VIEW_TYPE: xr::ViewConfigurationType = xr::ViewConfigurationType::PRIMARY_STEREO;

fn unsupported(what: &str, e: impl std::fmt::Display) -> XrError {
    XrError::Unsupported(format!("{what}: {e}"))
}

fn runtime(what: &str, e: impl std::fmt::Display) -> XrError {
    XrError::Runtime(format!("{what}: {e}"))
}

/// Load the Khronos loader: `SPACE3D_OPENXR_LOADER` (a path to `openxr_loader.dll` /
/// `libopenxr_loader.so.1`) when set, else the system's search path.
fn load_entry() -> Result<xr::Entry, XrError> {
    // SAFETY: the library is the Khronos OpenXR loader (or a conformant replacement).
    let entry = match std::env::var_os("SPACE3D_OPENXR_LOADER") {
        Some(path) => unsafe { xr::Entry::load_from(std::path::Path::new(&path), &()) },
        None => unsafe { xr::Entry::load(&()) },
    };
    entry.map_err(|e| {
        unsupported(
            "no OpenXR loader (openxr_loader.dll / libopenxr_loader.so.1; set SPACE3D_OPENXR_LOADER)",
            e,
        )
    })
}

fn create_instance(entry: &xr::Entry, extensions: &xr::ExtensionSet) -> Result<xr::Instance, XrError> {
    let info = xr::ApplicationInfo {
        application_name: "space3d",
        application_version: 1,
        engine_name: "Space3d",
        engine_version: 1,
        api_version: xr::Version::new(1, 0, 0),
    };
    entry.create_instance(&info, extensions, &[], &()).map_err(|e| match e {
        xr::sys::Result::ERROR_RUNTIME_UNAVAILABLE | xr::sys::Result::ERROR_RUNTIME_FAILURE => unsupported(
            "no active OpenXR runtime (install SteamVR, Meta Quest Link, WMR or Monado)",
            e,
        ),
        e => runtime("xrCreateInstance", e),
    })
}

fn hmd(instance: &xr::Instance) -> Result<xr::SystemId, XrError> {
    instance
        .system(xr::FormFactor::HEAD_MOUNTED_DISPLAY)
        .map_err(|e| unsupported("no head-mounted display connected", e))
}

fn runtime_name(instance: &xr::Instance) -> String {
    instance
        .properties()
        .map(|p| format!("{} {}", p.runtime_name, p.runtime_version))
        .unwrap_or_else(|_| "OpenXR runtime".into())
}

pub(crate) fn probe() -> Result<String, XrError> {
    let entry = load_entry()?;
    let instance = create_instance(&entry, &xr::ExtensionSet::default())?;
    hmd(&instance)?;
    Ok(runtime_name(&instance))
}

struct Actions {
    set: xr::ActionSet,
    hands: [xr::Path; 2],
    grip: xr::Action<xr::Posef>,
    /// Kept alive for its spaces (`aim_spaces`).
    _aim: xr::Action<xr::Posef>,
    trigger: xr::Action<f32>,
    squeeze: xr::Action<f32>,
    thumbstick: xr::Action<xr::Vector2f>,
    thumbstick_click: xr::Action<bool>,
    primary: xr::Action<bool>,
    secondary: xr::Action<bool>,
    menu: xr::Action<bool>,
    grip_spaces: [xr::Space; 2],
    aim_spaces: [xr::Space; 2],
}

impl Actions {
    fn new(instance: &xr::Instance, session: &xr::Session<xr::Vulkan>) -> Result<Self, XrError> {
        let e = |what| move |e: xr::sys::Result| runtime(what, e);
        let set = instance
            .create_action_set("space3d", "Space3d", 0)
            .map_err(e("action set"))?;
        let hands = [
            instance.string_to_path("/user/hand/left").map_err(e("path"))?,
            instance.string_to_path("/user/hand/right").map_err(e("path"))?,
        ];
        let grip = set
            .create_action::<xr::Posef>("grip", "Grip pose", &hands)
            .map_err(e("action"))?;
        let aim = set
            .create_action::<xr::Posef>("aim", "Aim pose", &hands)
            .map_err(e("action"))?;
        let trigger = set
            .create_action::<f32>("trigger", "Trigger", &hands)
            .map_err(e("action"))?;
        let squeeze = set
            .create_action::<f32>("squeeze", "Squeeze", &hands)
            .map_err(e("action"))?;
        let thumbstick = set
            .create_action::<xr::Vector2f>("thumbstick", "Thumbstick", &hands)
            .map_err(e("action"))?;
        let thumbstick_click = set
            .create_action::<bool>("thumbstick_click", "Thumbstick click", &hands)
            .map_err(e("action"))?;
        let primary = set
            .create_action::<bool>("primary", "Primary button", &hands)
            .map_err(e("action"))?;
        let secondary = set
            .create_action::<bool>("secondary", "Secondary button", &hands)
            .map_err(e("action"))?;
        let menu = set.create_action::<bool>("menu", "Menu", &hands).map_err(e("action"))?;

        // Suggested bindings per interaction profile; a profile the runtime rejects is skipped.
        let path = |s: &str| instance.string_to_path(s);
        let suggest = |profile: &str, bindings: &[(&str, &str)]| -> xr::Result<()> {
            let mut list = Vec::new();
            for (action, binding) in bindings {
                let p = path(binding)?;
                list.push(match *action {
                    "grip" => xr::Binding::new(&grip, p),
                    "aim" => xr::Binding::new(&aim, p),
                    "trigger" => xr::Binding::new(&trigger, p),
                    "squeeze" => xr::Binding::new(&squeeze, p),
                    "thumbstick" => xr::Binding::new(&thumbstick, p),
                    "thumbstick_click" => xr::Binding::new(&thumbstick_click, p),
                    "primary" => xr::Binding::new(&primary, p),
                    "secondary" => xr::Binding::new(&secondary, p),
                    _ => xr::Binding::new(&menu, p),
                });
            }
            instance.suggest_interaction_profile_bindings(path(profile)?, &list)
        };
        let both = |s: &str| ["left", "right"].map(|h| format!("/user/hand/{h}/input/{s}"));
        let mut profiles: Vec<(&str, Vec<(&str, String)>)> = Vec::new();
        let common = |extra: Vec<(&'static str, String)>| {
            let mut v: Vec<(&str, String)> = Vec::new();
            for (a, s) in [("grip", "grip/pose"), ("aim", "aim/pose")] {
                for p in both(s) {
                    v.push((a, p));
                }
            }
            v.extend(extra);
            v
        };
        let mut simple = Vec::new();
        for p in both("select/click") {
            simple.push(("trigger", p));
        }
        for p in both("menu/click") {
            simple.push(("menu", p));
        }
        profiles.push(("/interaction_profiles/khr/simple_controller", common(simple)));
        let mut touch = Vec::new();
        for (a, s) in [
            ("trigger", "trigger/value"),
            ("squeeze", "squeeze/value"),
            ("thumbstick", "thumbstick"),
            ("thumbstick_click", "thumbstick/click"),
        ] {
            for p in both(s) {
                touch.push((a, p));
            }
        }
        let mut index = touch.clone();
        for (a, s) in [
            ("primary", "/user/hand/left/input/x/click"),
            ("secondary", "/user/hand/left/input/y/click"),
            ("menu", "/user/hand/left/input/menu/click"),
            ("primary", "/user/hand/right/input/a/click"),
            ("secondary", "/user/hand/right/input/b/click"),
        ] {
            touch.push((a, s.to_string()));
        }
        profiles.push(("/interaction_profiles/oculus/touch_controller", common(touch)));
        for (a, s) in [("primary", "a/click"), ("secondary", "b/click")] {
            for p in both(s) {
                index.push((a, p));
            }
        }
        profiles.push(("/interaction_profiles/valve/index_controller", common(index)));
        for (profile, bindings) in &profiles {
            let refs: Vec<(&str, &str)> = bindings.iter().map(|(a, b)| (*a, b.as_str())).collect();
            if let Err(err) = suggest(profile, &refs) {
                tracing::warn!(%profile, "OpenXR bindings not accepted: {err}");
            }
        }
        session.attach_action_sets(&[&set]).map_err(e("attach action sets"))?;
        let space = |a: &xr::Action<xr::Posef>, h| a.create_space(session, h, xr::Posef::IDENTITY);
        let grip_spaces = [
            space(&grip, hands[0]).map_err(e("grip space"))?,
            space(&grip, hands[1]).map_err(e("grip space"))?,
        ];
        let aim_spaces = [
            space(&aim, hands[0]).map_err(e("aim space"))?,
            space(&aim, hands[1]).map_err(e("aim space"))?,
        ];
        Ok(Self {
            set,
            hands,
            grip,
            _aim: aim,
            trigger,
            squeeze,
            thumbstick,
            thumbstick_click,
            primary,
            secondary,
            menu,
            grip_spaces,
            aim_spaces,
        })
    }
}

fn pose(p: xr::Posef) -> Pose {
    Pose::new(
        Vec3::new(p.position.x, p.position.y, p.position.z),
        Quat::from_xyzw(p.orientation.x, p.orientation.y, p.orientation.z, p.orientation.w).normalize(),
    )
}

fn located(l: &xr::SpaceLocation) -> bool {
    l.location_flags
        .contains(xr::SpaceLocationFlags::POSITION_VALID | xr::SpaceLocationFlags::ORIENTATION_VALID)
}

struct Eye {
    swapchain: xr::Swapchain<xr::Vulkan>,
    images: Vec<wgpu::Texture>,
}

struct Inner {
    instance: xr::Instance,
    session: xr::Session<xr::Vulkan>,
    waiter: xr::FrameWaiter,
    stream: xr::FrameStream<xr::Vulkan>,
    blend: xr::EnvironmentBlendMode,
    space: xr::Space,
    view_space: xr::Space,
    actions: Actions,
    eyes: Vec<Eye>,
    format: wgpu::TextureFormat,
    size: (u32, u32),
    state: SessionState,
    running: bool,
    /// The frame begun by `begin_frame`: its display time and located views.
    frame: Option<(xr::Time, bool, Vec<xr::View>)>,
    blitter: Option<EyeBlitter>,
    device: wgpu::Device,
    queue: wgpu::Queue,
}

pub(crate) struct OpenXrBackend {
    inner: Mutex<Inner>,
    runtime: String,
    size: (u32, u32),
}

impl OpenXrBackend {
    /// Instance, system, Vulkan instance/device through the runtime, the renderer on them, the
    /// session, actions and swapchains.
    pub fn start(plugin: &XrPlugin) -> Result<(Self, Option<Renderer>), XrError> {
        let entry = load_entry()?;
        let available = entry
            .enumerate_extensions()
            .map_err(|e| runtime("enumerate extensions", e))?;
        if !available.khr_vulkan_enable2 {
            return Err(XrError::Unsupported(
                "the OpenXR runtime has no XR_KHR_vulkan_enable2 (Vulkan) support".into(),
            ));
        }
        let mut extensions = xr::ExtensionSet::default();
        extensions.khr_vulkan_enable2 = true;
        let instance = create_instance(&entry, &extensions)?;
        let runtime_name = runtime_name(&instance);
        let system = hmd(&instance)?;
        let blend = instance
            .enumerate_environment_blend_modes(system, VIEW_TYPE)
            .map_err(|e| runtime("blend modes", e))?
            .first()
            .copied()
            .unwrap_or(xr::EnvironmentBlendMode::OPAQUE);
        let views = instance
            .enumerate_view_configuration_views(system, VIEW_TYPE)
            .map_err(|e| runtime("view configuration", e))?;
        if views.len() != 2 {
            return Err(XrError::Unsupported(format!(
                "{} views; only stereo is supported",
                views.len()
            )));
        }
        let size = plugin.eye_size.unwrap_or((
            views[0].recommended_image_rect_width,
            views[0].recommended_image_rect_height,
        ));
        let (device_parts, session_info) = create_vulkan(&instance, system)?;
        let (wgpu_instance, adapter, device, queue) = device_parts;
        let renderer = Renderer::from_device(
            wgpu_instance,
            adapter,
            device.clone(),
            queue.clone(),
            RendererConfig {
                width: size.0,
                height: size.1,
                vsync: false,
                ..Default::default()
            },
        )
        .map_err(|e| XrError::Render(e.to_string()))?;
        // SAFETY: the handles come from this instance/system and stay alive (never destroyed).
        let (session, waiter, stream) = unsafe { instance.create_session::<xr::Vulkan>(system, &session_info) }
            .map_err(|e| runtime("xrCreateSession", e))?;
        let reference = session
            .enumerate_reference_spaces()
            .map_err(|e| runtime("reference spaces", e))?;
        let ty = if reference.contains(&xr::ReferenceSpaceType::STAGE) {
            xr::ReferenceSpaceType::STAGE
        } else {
            xr::ReferenceSpaceType::LOCAL
        };
        let space = session
            .create_reference_space(ty, xr::Posef::IDENTITY)
            .map_err(|e| runtime("reference space", e))?;
        let view_space = session
            .create_reference_space(xr::ReferenceSpaceType::VIEW, xr::Posef::IDENTITY)
            .map_err(|e| runtime("view space", e))?;
        let actions = Actions::new(&instance, &session)?;
        let formats = session
            .enumerate_swapchain_formats()
            .map_err(|e| runtime("swapchain formats", e))?;
        let (vk_format, format) = [
            (vk::Format::R8G8B8A8_SRGB, wgpu::TextureFormat::Rgba8UnormSrgb),
            (vk::Format::B8G8R8A8_SRGB, wgpu::TextureFormat::Bgra8UnormSrgb),
            (vk::Format::R8G8B8A8_UNORM, wgpu::TextureFormat::Rgba8Unorm),
            (vk::Format::B8G8R8A8_UNORM, wgpu::TextureFormat::Bgra8Unorm),
        ]
        .into_iter()
        .find(|(f, _)| formats.contains(&(f.as_raw() as u32)))
        .ok_or_else(|| XrError::Runtime(format!("no usable swapchain format among {formats:?}")))?;
        let mut eyes = Vec::new();
        for _ in 0..2 {
            let swapchain = session
                .create_swapchain(&xr::SwapchainCreateInfo {
                    create_flags: xr::SwapchainCreateFlags::EMPTY,
                    usage_flags: xr::SwapchainUsageFlags::COLOR_ATTACHMENT | xr::SwapchainUsageFlags::SAMPLED,
                    format: vk_format.as_raw() as u32,
                    sample_count: 1,
                    width: size.0,
                    height: size.1,
                    face_count: 1,
                    array_size: 1,
                    mip_count: 1,
                })
                .map_err(|e| runtime("xrCreateSwapchain", e))?;
            let raw = swapchain
                .enumerate_images()
                .map_err(|e| runtime("swapchain images", e))?;
            let images = raw
                .into_iter()
                .map(|image| wrap_image(&device, image, size, format))
                .collect();
            eyes.push(Eye { swapchain, images });
        }
        tracing::info!(runtime = %runtime_name, ?size, ?format, space = ?ty, "OpenXR session created");
        let inner = Inner {
            instance,
            session,
            waiter,
            stream,
            blend,
            space,
            view_space,
            actions,
            eyes,
            format,
            size,
            state: SessionState::Idle,
            running: false,
            frame: None,
            blitter: None,
            device,
            queue,
        };
        Ok((
            Self {
                inner: Mutex::new(inner),
                runtime: runtime_name,
                size,
            },
            Some(renderer),
        ))
    }
}

type DeviceParts = (wgpu::Instance, wgpu::Adapter, wgpu::Device, wgpu::Queue);

/// The Vulkan instance and device created by the runtime, wrapped for wgpu.
fn create_vulkan(
    instance: &xr::Instance,
    system: xr::SystemId,
) -> Result<(DeviceParts, xr::vulkan::SessionCreateInfo), XrError> {
    let reqs = instance
        .graphics_requirements::<xr::Vulkan>(system)
        .map_err(|e| runtime("Vulkan requirements", e))?;
    let want = xr::Version::new(1, 2, 0);
    if reqs.min_api_version_supported > want {
        return Err(XrError::Unsupported(format!(
            "the runtime needs Vulkan {} or later",
            reqs.min_api_version_supported
        )));
    }
    let version = if reqs.max_api_version_supported < want {
        vk::make_api_version(0, 1, 1, 0)
    } else {
        vk::make_api_version(0, 1, 2, 0)
    };
    // SAFETY: loads the system's Vulkan loader.
    let entry = unsafe { ash::Entry::load() }.map_err(|e| unsupported("no Vulkan loader", e))?;
    let flags = wgpu::InstanceFlags::from_build_config().with_env();
    let extensions = hal::vulkan::Instance::desired_extensions(&entry, version, flags)
        .map_err(|e| runtime("Vulkan instance extensions", e))?;
    let ext_ptrs: Vec<_> = extensions.iter().map(|e| e.as_ptr()).collect();
    let app = vk::ApplicationInfo::default()
        .application_name(c"space3d")
        .engine_name(c"Space3d")
        .api_version(version);
    let create = vk::InstanceCreateInfo::default()
        .application_info(&app)
        .enabled_extension_names(&ext_ptrs);
    // SAFETY: XR_KHR_vulkan_enable2: the runtime creates the instance from our create info and
    // the loader's vkGetInstanceProcAddr (transmuted between the two crates' identical types).
    let raw_instance = unsafe {
        let gipa = std::mem::transmute::<vk::PFN_vkGetInstanceProcAddr, xr::sys::platform::VkGetInstanceProcAddr>(
            entry.static_fn().get_instance_proc_addr,
        );
        instance
            .create_vulkan_instance(system, gipa, &create as *const _ as *const _)
            .map_err(|e| runtime("xrCreateVulkanInstanceKHR", e))?
            .map_err(|e| runtime("vkCreateInstance", vk::Result::from_raw(e)))?
    };
    let vk_instance = vk::Instance::from_raw(raw_instance as u64);
    // SAFETY: a live instance created from `entry`.
    let ash_instance = unsafe { ash::Instance::load(entry.static_fn(), vk_instance) };
    // SAFETY: the instance was created with `extensions` (a superset of `desired_extensions`)
    // and `version`; the no-op drop callback keeps it alive past wgpu (see the module docs).
    let hal_instance = unsafe {
        hal::vulkan::Instance::from_raw(
            entry.clone(),
            ash_instance.clone(),
            version,
            0,
            None,
            extensions,
            flags,
            Default::default(),
            false,
            Default::default(),
            None,
            Some(Box::new(|| {})),
        )
    }
    .map_err(|e| runtime("wrap Vulkan instance", e))?;
    // SAFETY: the instance came from `create_vulkan_instance` for this system.
    let raw_physical = unsafe { instance.vulkan_graphics_device(system, raw_instance) }
        .map_err(|e| runtime("xrGetVulkanGraphicsDevice2KHR", e))?;
    let physical = vk::PhysicalDevice::from_raw(raw_physical as u64);
    let exposed = hal_instance
        .expose_adapter(physical)
        .ok_or_else(|| XrError::Unsupported("the headset's GPU does not meet wgpu's Vulkan requirements".into()))?;
    let features = exposed.features & Renderer::wanted_features();
    let mut limits = exposed.capabilities.limits.clone();
    // What wgpu-core applies on its own adapter path (`adjust_limits_for_indirect_validation`):
    // indirect-draw validation needs u32 offsets. The hal path does not do it for us.
    limits.max_buffer_size = limits.max_buffer_size.min(u32::MAX as u64);
    limits.max_uniform_buffer_binding_size = limits.max_uniform_buffer_binding_size.min(u32::MAX as u64);
    limits.max_storage_buffer_binding_size = limits
        .max_storage_buffer_binding_size
        .min(u32::MAX as u64 & !(wgpu::wgt::STORAGE_BINDING_SIZE_ALIGNMENT as u64 - 1));
    let device_extensions = exposed.adapter.required_device_extensions(features);
    let mut physical_features = exposed.adapter.physical_device_features(&device_extensions, features);
    // SAFETY: a physical device of this instance.
    let families = unsafe { ash_instance.get_physical_device_queue_family_properties(physical) };
    let family = families
        .iter()
        .position(|f| f.queue_flags.contains(vk::QueueFlags::GRAPHICS))
        .ok_or_else(|| XrError::Unsupported("no graphics queue".into()))? as u32;
    let priorities = [1.0f32];
    let queues = [vk::DeviceQueueCreateInfo::default()
        .queue_family_index(family)
        .queue_priorities(&priorities)];
    let dev_ext_ptrs: Vec<_> = device_extensions.iter().map(|e| e.as_ptr()).collect();
    let info = vk::DeviceCreateInfo::default()
        .queue_create_infos(&queues)
        .enabled_extension_names(&dev_ext_ptrs);
    let info = physical_features.add_to_device_create(info);
    // SAFETY: XR_KHR_vulkan_enable2 device creation on the physical device the runtime chose.
    let raw_device = unsafe {
        let gipa = std::mem::transmute::<vk::PFN_vkGetInstanceProcAddr, xr::sys::platform::VkGetInstanceProcAddr>(
            entry.static_fn().get_instance_proc_addr,
        );
        instance
            .create_vulkan_device(system, gipa, raw_physical, &info as *const _ as *const _)
            .map_err(|e| runtime("xrCreateVulkanDeviceKHR", e))?
            .map_err(|e| runtime("vkCreateDevice", vk::Result::from_raw(e)))?
    };
    // SAFETY: a live device of this instance.
    let ash_device = unsafe { ash::Device::load(ash_instance.fp_v1_0(), vk::Device::from_raw(raw_device as u64)) };
    // SAFETY: created from this adapter with `device_extensions` and `physical_features`, one
    // queue of `family`; kept alive past wgpu by the no-op drop callback.
    let open = unsafe {
        exposed.adapter.device_from_raw(
            ash_device,
            Some(Box::new(|| {})),
            &device_extensions,
            features,
            &limits,
            &wgpu::MemoryHints::Performance,
            family,
            0,
        )
    }
    .map_err(|e| runtime("wrap Vulkan device", e))?;
    // SAFETY: the hal objects above, used only through wgpu from now on.
    let wgpu_instance = unsafe { wgpu::Instance::from_hal::<hal::api::Vulkan>(hal_instance) };
    let adapter = unsafe { wgpu_instance.create_adapter_from_hal(exposed) };
    let (device, queue) = unsafe {
        adapter.create_device_from_hal(
            open,
            &wgpu::DeviceDescriptor {
                label: Some("space3d xr device"),
                required_features: features,
                required_limits: limits,
                ..Default::default()
            },
        )
    }
    .map_err(|e| runtime("wgpu device", e))?;
    let session_info = xr::vulkan::SessionCreateInfo {
        instance: raw_instance,
        physical_device: raw_physical,
        device: raw_device,
        queue_family_index: family,
        queue_index: 0,
    };
    Ok(((wgpu_instance, adapter, device, queue), session_info))
}

/// A swapchain image as a wgpu texture (owned by the runtime: never destroyed by wgpu).
fn wrap_image(device: &wgpu::Device, image: u64, size: (u32, u32), format: wgpu::TextureFormat) -> wgpu::Texture {
    let extent = wgpu::Extent3d {
        width: size.0,
        height: size.1,
        depth_or_array_layers: 1,
    };
    let hal_desc = hal::TextureDescriptor {
        texture_binding_view_dimension: None,
        label: Some("space3d xr swapchain image"),
        size: extent,
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUses::COLOR_TARGET | wgpu::TextureUses::RESOURCE,
        memory_flags: hal::MemoryFlags::empty(),
        view_formats: vec![],
    };
    // SAFETY: the image was created by the runtime with these properties (COLOR_ATTACHMENT |
    // SAMPLED usage); it outlives the texture (no-op drop callback, external memory).
    unsafe {
        let hal_texture = device
            .as_hal::<hal::api::Vulkan>()
            .expect("the XR device is a Vulkan device")
            .texture_from_raw(
                vk::Image::from_raw(image),
                &hal_desc,
                Some(Box::new(|| {})),
                hal::vulkan::TextureMemory::External,
            );
        device.create_texture_from_hal::<hal::api::Vulkan>(
            hal_texture,
            &wgpu::TextureDescriptor {
                texture_binding_view_dimension: None,
                label: Some("space3d xr swapchain image"),
                size: extent,
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            },
            wgpu::TextureUses::UNINITIALIZED,
            false,
        )
    }
}

impl Inner {
    fn poll_events(&mut self) -> Result<(), XrError> {
        let mut buffer = xr::EventDataBuffer::new();
        while let Some(event) = self
            .instance
            .poll_event(&mut buffer)
            .map_err(|e| runtime("xrPollEvent", e))?
        {
            match event {
                xr::Event::SessionStateChanged(e) => {
                    let state = match e.state() {
                        xr::SessionState::READY => SessionState::Ready,
                        xr::SessionState::SYNCHRONIZED => SessionState::Synchronized,
                        xr::SessionState::VISIBLE => SessionState::Visible,
                        xr::SessionState::FOCUSED => SessionState::Focused,
                        xr::SessionState::STOPPING => SessionState::Stopping,
                        xr::SessionState::LOSS_PENDING => SessionState::LossPending,
                        xr::SessionState::EXITING => SessionState::Exiting,
                        _ => SessionState::Idle,
                    };
                    tracing::debug!(?state, "OpenXR session state");
                    match state {
                        SessionState::Ready if !self.running => {
                            self.session
                                .begin(VIEW_TYPE)
                                .map_err(|e| runtime("xrBeginSession", e))?;
                            self.running = true;
                        }
                        SessionState::Stopping if self.running => {
                            self.session.end().map_err(|e| runtime("xrEndSession", e))?;
                            self.running = false;
                        }
                        _ => {}
                    }
                    self.state = state;
                }
                xr::Event::InstanceLossPending(_) => {
                    self.state = SessionState::LossPending;
                    self.running = false;
                }
                _ => {}
            }
        }
        Ok(())
    }

    fn controllers(&self, time: xr::Time) -> Result<[ControllerState; 2], XrError> {
        let a = &self.actions;
        let e = |what| move |e: xr::sys::Result| runtime(what, e);
        self.session
            .sync_actions(&[xr::ActiveActionSet::new(&a.set)])
            .map_err(e("xrSyncActions"))?;
        let mut out = [ControllerState::default(); 2];
        for (i, c) in out.iter_mut().enumerate() {
            let hand = a.hands[i];
            let grip = a.grip_spaces[i].locate(&self.space, time).map_err(e("locate grip"))?;
            let aim = a.aim_spaces[i].locate(&self.space, time).map_err(e("locate aim"))?;
            c.tracked = located(&grip) && a.grip.is_active(&self.session, hand).unwrap_or(false);
            c.grip = pose(grip.pose);
            c.aim = if located(&aim) { pose(aim.pose) } else { c.grip };
            c.trigger = a.trigger.state(&self.session, hand).map_or(0.0, |s| s.current_state);
            c.squeeze = a.squeeze.state(&self.session, hand).map_or(0.0, |s| s.current_state);
            c.thumbstick = a
                .thumbstick
                .state(&self.session, hand)
                .map_or(Vec2::ZERO, |s| Vec2::new(s.current_state.x, s.current_state.y));
            let b = |action: &xr::Action<bool>| action.state(&self.session, hand).is_ok_and(|s| s.current_state);
            c.thumbstick_click = b(&a.thumbstick_click);
            c.primary = b(&a.primary);
            c.secondary = b(&a.secondary);
            c.menu = b(&a.menu);
        }
        Ok(out)
    }

    fn begin(&mut self) -> Result<XrFrame, XrError> {
        self.poll_events()?;
        if !self.running {
            // No frame loop to pace us while the session is idle: don't spin the CPU.
            std::thread::sleep(std::time::Duration::from_millis(10));
            return Ok(XrFrame {
                state: self.state,
                ..Default::default()
            });
        }
        let frame_state = self.waiter.wait().map_err(|e| runtime("xrWaitFrame", e))?;
        self.stream.begin().map_err(|e| runtime("xrBeginFrame", e))?;
        let time = frame_state.predicted_display_time;
        let (_, views) = self
            .session
            .locate_views(VIEW_TYPE, time, &self.space)
            .map_err(|e| runtime("xrLocateViews", e))?;
        let head = self
            .view_space
            .locate(&self.space, time)
            .map_err(|e| runtime("locate head", e))?;
        let controllers = self.controllers(time)?;
        let should_render = frame_state.should_render && views.len() == 2;
        let to_view = |v: &xr::View| XrView {
            pose: pose(v.pose),
            fov: Fov {
                left: v.fov.angle_left,
                right: v.fov.angle_right,
                up: v.fov.angle_up,
                down: v.fov.angle_down,
            },
        };
        let out_views = if views.len() == 2 {
            [to_view(&views[0]), to_view(&views[1])]
        } else {
            [XrView::default(); 2]
        };
        self.frame = Some((time, should_render, views));
        Ok(XrFrame {
            state: self.state,
            should_render,
            head: pose(head.pose),
            views: out_views,
            controllers,
        })
    }

    fn end(&mut self, eyes: [Option<&wgpu::Texture>; 2]) -> Result<(), XrError> {
        let Some((time, should_render, views)) = self.frame.take() else {
            return Ok(());
        };
        let (Some(left), Some(right)) = (eyes[0], eyes[1]) else {
            return self
                .stream
                .end(time, self.blend, &[])
                .map_err(|e| runtime("xrEndFrame", e));
        };
        if !should_render {
            return self
                .stream
                .end(time, self.blend, &[])
                .map_err(|e| runtime("xrEndFrame", e));
        }
        let blitter = self.blitter.get_or_insert_with(|| EyeBlitter::new(&self.device));
        for (eye, source) in self.eyes.iter_mut().zip([left, right]) {
            let index = eye.swapchain.acquire_image().map_err(|e| runtime("acquire image", e))? as usize;
            eye.swapchain
                .wait_image(xr::Duration::INFINITE)
                .map_err(|e| runtime("wait image", e))?;
            let view = eye.images[index].create_view(&Default::default());
            let mut encoder = self.device.create_command_encoder(&Default::default());
            blitter.blit(
                &self.device,
                &mut encoder,
                source,
                &view,
                self.format,
                None,
                true,
                false,
            );
            // Submitted on the session's queue before the release, as the spec requires.
            self.queue.submit([encoder.finish()]);
            eye.swapchain.release_image().map_err(|e| runtime("release image", e))?;
        }
        let rect = xr::Rect2Di {
            offset: xr::Offset2Di { x: 0, y: 0 },
            extent: xr::Extent2Di {
                width: self.size.0 as i32,
                height: self.size.1 as i32,
            },
        };
        let projection_views = [0, 1].map(|i| {
            xr::CompositionLayerProjectionView::new()
                .pose(views[i].pose)
                .fov(views[i].fov)
                .sub_image(
                    xr::SwapchainSubImage::new()
                        .swapchain(&self.eyes[i].swapchain)
                        .image_array_index(0)
                        .image_rect(rect),
                )
        });
        let layer = xr::CompositionLayerProjection::new()
            .space(&self.space)
            .views(&projection_views);
        self.stream
            .end(time, self.blend, &[&layer])
            .map_err(|e| runtime("xrEndFrame", e))
    }
}

impl XrBackend for OpenXrBackend {
    fn kind(&self) -> XrBackendKind {
        XrBackendKind::OpenXr
    }
    fn runtime_name(&self) -> String {
        self.runtime.clone()
    }
    fn eye_size(&self) -> (u32, u32) {
        self.size
    }
    fn begin_frame(&mut self, _resources: &mut Resources) -> Result<XrFrame, XrError> {
        self.inner.get_mut().expect("XR backend poisoned").begin()
    }
    fn end_frame(&mut self, _renderer: Option<&Renderer>, eyes: [Option<&wgpu::Texture>; 2]) -> Result<(), XrError> {
        let inner = self.inner.get_mut().expect("XR backend poisoned");
        inner.end(eyes)
    }
}
