//! HDR display output (`HdrOutput`): the frame as an HDR window presents it, read back with
//! `Renderer::capture_display_hdr_blocking` (1.0 = SDR white). Headless, so the headroom comes
//! from the asked nits: 1000 / 250 = 4.

mod common;
#[path = "common/post.rs"]
mod post_common;

use common::*;
use post_common::*;
use space3d_core::HdrImageData;
use space3d_core::prelude::*;
use space3d_render::*;

const W: u32 = 32;
const H: u32 = 16;
const BRIGHT: Vec3 = Vec3::splat(8.0);
const MID: Vec3 = Vec3::new(0.25, 0.2, 0.15);
/// Centers of the two halves.
const LEFT: (u32, u32) = (W / 4, H / 2);
const RIGHT: (u32, u32) = (3 * W / 4, H / 2);

fn hdr_on() -> HdrOutput {
    HdrOutput {
        mode: HdrOutputMode::On,
        paper_white_nits: Some(250.0),
        peak_nits: Some(1000.0),
    }
}

/// Post without bloom (nothing bleeds between the halves) or dither.
fn plain(tonemapper: Tonemapper) -> PostProcess {
    PostProcess {
        tonemapper,
        dither: false,
        bloom: Bloom {
            enabled: false,
            ..Bloom::glow()
        },
        ..PostProcess::default()
    }
}

/// A bright quad on the left half, a dim one on the right half.
fn halves(post: Option<PostProcess>) -> Option<App> {
    let mut app = headless_app(W, H)?;
    quad(&mut app, BRIGHT, Vec2::new(-1.0, 0.0), Vec2::new(2.0, 2.0));
    quad(&mut app, MID, Vec2::new(1.0, 0.0), Vec2::new(2.0, 2.0));
    camera(&mut app, 0.0, Vec4::new(0.0, 0.0, 0.0, 1.0), post);
    Some(app)
}

/// Render a frame and read it back as an HDR window shows it.
fn capture_hdr(app: &mut App) -> HdrImageData {
    render(app);
    let hdr = app
        .resources
        .expect_mut::<Renderer>()
        .capture_display_hdr_blocking()
        .expect("hdr capture");
    assert_eq!(app.resources.expect::<Renderer>().gpu_error_count(), 0);
    assert_eq!((hdr.width, hdr.height), (W, H));
    hdr
}

fn rgb(img: &HdrImageData, (x, y): (u32, u32)) -> Vec3 {
    let p = img.get(x, y);
    Vec3::new(p[0], p[1], p[2])
}

#[track_caller]
fn assert_close(got: Vec3, want: Vec3, tolerance: f32) {
    assert!((got - want).abs().max_element() <= tolerance, "{got} vs {want}");
}

/// The post path: highlights above SDR white at what the CPU mirror of the tonemapper says,
/// everything below scene white as in SDR, and the SDR capture untouched by the setting.
#[test]
fn highlights_go_above_sdr_white_and_the_rest_keeps_its_look() {
    for tonemapper in [Tonemapper::KhronosPbrNeutralNoToe, Tonemapper::AgX] {
        let Some(mut app) = halves(Some(plain(tonemapper))) else {
            return;
        };
        let sdr = render(&mut app);
        app.insert_resource(hdr_on());
        let hdr = capture_hdr(&mut app);
        let want = tonemapper.apply_hdr(BRIGHT, 4.0);
        assert!(want.x > 1.5, "{tonemapper:?} {want}");
        assert_close(rgb(&hdr, LEFT), want, want.max_element() * 0.02);
        assert_close(rgb(&hdr, RIGHT), lin(&sdr, RIGHT.0, RIGHT.1), 0.01);
        assert_eq!(render(&mut app), sdr, "{tonemapper:?}: the SDR capture changed");
    }
}

/// Without a post camera scene colors reach the screen as they are: clipped at the headroom
/// instead of at SDR white. With the output off the HDR capture is the SDR picture.
#[test]
fn direct_mode_clips_at_the_headroom_and_off_is_sdr() {
    let Some(mut app) = halves(None) else { return };
    let off = capture_hdr(&mut app);
    assert_close(rgb(&off, LEFT), Vec3::ONE, 0.01);
    assert_close(rgb(&off, RIGHT), MID, 0.01);
    app.insert_resource(hdr_on());
    let hdr = capture_hdr(&mut app);
    assert_close(rgb(&hdr, LEFT), Vec3::splat(4.0), 0.02);
    assert_close(rgb(&hdr, RIGHT), MID, 0.01);
}

/// The overlay layer: an opaque overlay is exactly its own color whatever is under it, and under
/// a translucent one the highlight comes down towards SDR white as far as the overlay covers it.
#[test]
fn overlays_keep_their_sdr_look_over_highlights() {
    let Some(mut app) = halves(Some(plain(Tonemapper::KhronosPbrNeutralNoToe))) else {
        return;
    };
    app.insert_resource(hdr_on());
    let overlays = app.resources.expect_mut::<RenderOverlays>();
    let at = OverlayStage::AfterTonemap;
    overlays.insert("solid", 0, FillOverlay::new(at, [0, 0, 4, 4], [0.5, 0.25, 0.125, 1.0]));
    // Premultiplied: a half-covering gray.
    overlays.insert("veil", 1, FillOverlay::new(at, [4, 0, 4, 4], [0.1, 0.1, 0.1, 0.5]));
    let hdr = capture_hdr(&mut app);
    assert_close(rgb(&hdr, (1, 1)), Vec3::new(0.5, 0.25, 0.125), 0.01);
    let bright = rgb(&hdr, LEFT);
    assert!(bright.x > 1.5, "no overlay here: {bright}");
    let under = bright.lerp(bright.min(Vec3::ONE), 0.5);
    assert_close(rgb(&hdr, (5, 1)), Vec3::splat(0.1) + under * 0.5, 0.02);
}

/// FXAA's intermediate keeps the range of the frame.
#[test]
fn fxaa_keeps_the_highlights() {
    let tonemapper = Tonemapper::KhronosPbrNeutralNoToe;
    let post = plain(tonemapper).with_fxaa(FxaaQuality::High);
    let Some(mut app) = halves(Some(post)) else { return };
    app.insert_resource(hdr_on());
    let hdr = capture_hdr(&mut app);
    let want = tonemapper.apply_hdr(BRIGHT, 4.0);
    assert_close(rgb(&hdr, LEFT), want, want.max_element() * 0.02);
    assert_close(rgb(&hdr, RIGHT), MID, 0.01);
}

/// Before the first frame there is nothing to present.
#[test]
fn a_capture_before_the_first_frame_fails() {
    let Some(mut app) = headless_app(W, H) else { return };
    let renderer = app.resources.expect_mut::<Renderer>();
    assert!(renderer.capture_display_hdr_blocking().is_err());
    assert!(!renderer.hdr_status().active);
}
