//! Textures of the GPU shown in the UI. egui samples gamma-encoded values, so an sRGB texture is
//! shown through a linear twin with the same bytes. WebGL2 and GLES cannot copy sRGB texels into
//! such a twin, so on the GL backend the twin is drawn instead.
//!
//! The GL tests skip without a GL adapter. A desktop GL driver accepts the copy that WebGL2
//! rejects, so a source with `COPY_SRC`, which render targets have, looks the same drawn or
//! copied. One without it does not: only the draw can fill its twin, so its test fails if the
//! overlay stops drawing on GL.

use crate::pattern::{gpu, pattern, srgb_texture};
use space3d_core::glam::Vec4;
use space3d_core::{App, ImageData, Transform};
use space3d_render::wgpu;
use space3d_render::{Camera3d, RenderAssets, RenderPlugin, RenderTarget, Renderer, render_to_image};
use space3d_ui::{EguiContext, UiAppExt, UiPlugin, UiTextures, egui};

const WIDTH: u32 = 64;
const HEIGHT: u32 = 48;

/// A sampled texture that the CPU writes: all the GL backend asks of a source.
const WRITTEN: wgpu::TextureUsages = wgpu::TextureUsages::TEXTURE_BINDING.union(wgpu::TextureUsages::COPY_DST);
/// One that can also be copied from, as every other backend needs.
const COPYABLE: wgpu::TextureUsages = WRITTEN.union(wgpu::TextureUsages::COPY_SRC);

fn ui_app(renderer: Renderer) -> App {
    let mut app = App::new();
    app.add_plugin(RenderPlugin::default());
    app.add_plugin(UiPlugin {
        install_tracing: false,
        ..UiPlugin::deterministic()
    });
    app.insert_resource(renderer);
    app
}

/// Shows the texture `id` over the whole target.
fn show(app: &mut App, id: egui::TextureId) {
    app.add_ui_system(move |ctx, _| {
        let size = egui::vec2(WIDTH as f32, HEIGHT as f32);
        ctx.layer_painter(egui::LayerId::background()).image(
            id,
            egui::Rect::from_min_size(egui::Pos2::ZERO, size),
            egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
            egui::Color32::WHITE,
        );
    });
}

fn capture(app: &mut App) -> ImageData {
    app.step_ticks(2);
    let image = render_to_image(app).expect("capture");
    assert_eq!(app.resources.expect::<Renderer>().gpu_error_count(), 0);
    image
}

/// The largest difference of any channel of any pixel.
fn difference(a: &[u8], b: &[u8]) -> u8 {
    assert_eq!(a.len(), b.len());
    a.iter().zip(b).map(|(a, b)| a.abs_diff(*b)).max().unwrap_or(0)
}

/// An opaque sRGB view of known bytes, pixel for pixel.
fn shows_a_texture(backends: Option<wgpu::Backends>, usage: wgpu::TextureUsages) {
    let Some(renderer) = gpu(WIDTH, HEIGHT, backends) else {
        return;
    };
    let backend = renderer.capabilities().adapter.backend;
    let bytes = pattern(WIDTH, HEIGHT, |_| 255);
    let format = wgpu::TextureFormat::Rgba8UnormSrgb;
    let texture = srgb_texture(
        renderer.device(),
        renderer.queue(),
        format,
        usage,
        (WIDTH, HEIGHT),
        &bytes,
    );
    let mut app = ui_app(renderer);
    let ctx = app.resources.expect::<EguiContext>().ctx().clone();
    let id = app
        .resources
        .expect_mut::<UiTextures>()
        .register_view(&ctx, texture.create_view(&Default::default()));
    show(&mut app, id);
    let max = difference(&capture(&mut app).pixels, &bytes);
    eprintln!("{backend:?}: the texture as the UI shows it differs from its bytes by at most {max}");
    // egui's shader goes from gamma to linear and the sRGB target back.
    assert!(max <= 1, "{backend:?}: {max}");
}

/// What a 3D preview is: a camera's render target in the UI. It follows the camera from frame to
/// frame, and through a resize of the target.
fn shows_a_render_target(backends: Option<wgpu::Backends>) {
    let Some(renderer) = gpu(WIDTH, HEIGHT, backends) else {
        return;
    };
    let backend = renderer.capabilities().adapter.backend;
    let mut app = ui_app(renderer);
    let target = app.resources.expect_mut::<RenderAssets>().add_render_target(32, 24);
    let camera = app.world.spawn((
        Transform::default(),
        Camera3d::default()
            .with_clear_color(Vec4::new(0.2, 0.05, 0.8, 1.0))
            .with_target(RenderTarget::Texture(target)),
    ));
    let ctx = app.resources.expect::<EguiContext>().ctx().clone();
    let id = app
        .resources
        .expect_mut::<UiTextures>()
        .register_render_target(&ctx, target);
    show(&mut app, id);
    let is = |image: &ImageData, color: [u8; 4], when: &str| {
        let max = difference(&image.pixels, &color.repeat((WIDTH * HEIGHT) as usize));
        assert!(max <= 1, "{backend:?} {when}: {:?}, not {color:?}", image.get(0, 0));
    };
    // The sRGB encoding of the clear color, which is linear.
    is(&capture(&mut app), [124, 63, 231, 255], "at first");

    app.world.get::<&mut Camera3d>(camera).unwrap().clear_color = Some(Vec4::new(0.8, 0.2, 0.05, 1.0));
    is(&capture(&mut app), [231, 124, 63, 255], "a later frame");

    let assets = app.resources.expect_mut::<RenderAssets>();
    assert!(assets.resize_render_target(target, WIDTH, HEIGHT));
    app.world.get::<&mut Camera3d>(camera).unwrap().clear_color = Some(Vec4::new(0.05, 0.8, 0.2, 1.0));
    is(&capture(&mut app), [63, 231, 124, 255], "after a resize");
}

#[test]
fn an_srgb_texture_is_shown_on_the_default_backend() {
    shows_a_texture(None, COPYABLE);
}

#[test]
fn an_srgb_texture_is_shown_on_the_gl_backend() {
    shows_a_texture(Some(wgpu::Backends::GL), COPYABLE);
}

#[test]
fn an_srgb_texture_without_copy_src_is_shown_on_the_gl_backend() {
    shows_a_texture(Some(wgpu::Backends::GL), WRITTEN);
}

#[test]
fn a_render_target_is_shown_on_the_default_backend() {
    shows_a_render_target(None);
}

#[test]
fn a_render_target_is_shown_on_the_gl_backend() {
    shows_a_render_target(Some(wgpu::Backends::GL));
}
