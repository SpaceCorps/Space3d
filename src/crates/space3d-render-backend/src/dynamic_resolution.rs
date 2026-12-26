pub use space3d_render_settings::dynamic_resolution::*;

/// The renderer's clock for [`DynamicResolution::frame`]: the time from one Render stage to
/// the next.
#[derive(Default)]
pub(crate) struct FrameClock(Option<web_time::Instant>);

pub(crate) fn dynamic_resolution_system(resources: &mut space3d_core::Resources) {
    let now = web_time::Instant::now();
    let last = resources.get_mut::<FrameClock>().and_then(|clock| clock.0.replace(now));
    if let (Some(last), Some(d)) = (last, resources.get_mut::<DynamicResolution>()) {
        d.frame((now - last).as_secs_f32() * 1000.0);
    }
}
