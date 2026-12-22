//! HDR display output (`HdrOutput`): the frame as an HDR window presents it, read back with
//! `Renderer::capture_display_hdr_blocking` (1.0 = SDR white). Headless, so the headroom comes
//! from the asked nits: 1000 / 250 = 4.

mod common;
#[path = "common/post/mod.rs"]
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

/// Render a frame and read it back in nits, as a Windows (scRGB) window would emit it.
fn capture_nits(app: &mut App) -> HdrImageData {
    render(app);
    let nits = app
        .resources
        .expect_mut::<Renderer>()
        .capture_display_nits_blocking()
        .expect("nits capture");
    assert_eq!(app.resources.expect::<Renderer>().gpu_error_count(), 0);
    nits
}

#[track_caller]
fn assert_nits(got: f32, want: f32) {
    // (half-float surface values: a thousandth, and a nit for the dark end)
    assert!((got - want).abs() <= want * 0.005 + 0.5, "{got} nits, wanted {want}");
}

/// SDR white is the paper white the output asks for, in nits, whatever the peak: an opaque white
/// interface, and a scene color of 0.25 (below white, so it stays as in SDR), each at the paper
/// white's share; a highlight is above it and never over the peak.
#[test]
fn paper_white_is_the_nits_of_sdr_white() {
    let tonemapper = Tonemapper::KhronosPbrNeutralNoToe;
    for paper in [80.0f32, 100.0, 203.0, 300.0, 400.0, 500.0] {
        let Some(mut app) = halves(Some(plain(tonemapper))) else {
            return;
        };
        app.insert_resource(HdrOutput {
            mode: HdrOutputMode::On,
            paper_white_nits: Some(paper),
            peak_nits: Some(1000.0),
        });
        let at = OverlayStage::AfterTonemap;
        let overlays = app.resources.expect_mut::<RenderOverlays>();
        overlays.insert("white", 0, FillOverlay::new(at, [0, 0, 4, 4], [1.0, 1.0, 1.0, 1.0]));
        let nits = capture_nits(&mut app);
        let white = rgb(&nits, (1, 1));
        for c in [white.x, white.y, white.z] {
            assert_nits(c, paper);
        }
        // The dim half: scene light 0.25 / 0.2 / 0.15, SDR's own, so a quarter of the paper white.
        let mid = rgb(&nits, RIGHT);
        assert_close(mid, MID * paper, 0.01 * paper);
        // The highlight: the curve's own, in nits, and not over the peak.
        let bright = rgb(&nits, LEFT);
        let want = tonemapper.apply_hdr(BRIGHT, 1000.0f32.max(paper) / paper) * paper;
        assert!(bright.x > paper * 1.2, "{paper}: {bright}");
        assert!(bright.max_element() <= 1000.5, "{paper}: over the peak: {bright}");
        assert_close(bright, want, want.max_element() * 0.02);
        eprintln!(
            "paper white {paper:>5.0} nits: UI white {:.1}, scene 0.25 {:.1}, highlight {:.1} nits (peak 1000)",
            white.x, mid.x, bright.x
        );
    }
}

/// A calibration ladder: each patch at its nits (paper white 250), the ones over the peak at the
/// peak, the patches over the overlay layer and the picture, nothing outside their rects.
#[test]
fn calibration_patches_show_their_nits_and_stop_at_the_peak() {
    let Some(mut app) = halves(Some(plain(Tonemapper::KhronosPbrNeutralNoToe))) else {
        return;
    };
    app.insert_resource(hdr_on());
    let at = OverlayStage::AfterTonemap;
    let overlays = app.resources.expect_mut::<RenderOverlays>();
    overlays.insert("solid", 0, FillOverlay::new(at, [0, 0, W, 6], [0.5, 0.25, 0.125, 1.0]));
    let ladder = [100.0, 250.0, 500.0, 1000.0, 1500.0, 2000.0];
    let patches = ladder
        .iter()
        .enumerate()
        .map(|(i, nits)| HdrPatch {
            rect: [i as f32 * 4.0 + 1.0, 1.0, i as f32 * 4.0 + 4.0, 5.0],
            nits: *nits,
        })
        .collect();
    app.insert_resource(HdrCalibration { patches });
    let nits = capture_nits(&mut app);
    for (i, want) in ladder.iter().enumerate() {
        let got = rgb(&nits, (i as u32 * 4 + 2, 3));
        assert_close(got, Vec3::splat(want.min(1000.0)), want.min(1000.0) * 0.005 + 0.5);
    }
    // Next to a patch (its right and bottom edges are outside it) the overlay is still there.
    let around = rgb(&nits, (0, 3));
    // (the overlay layer is 8-bit sRGB: a few nits of rounding)
    assert_close(around, Vec3::new(0.5, 0.25, 0.125) * 250.0, 3.0);
    assert_close(rgb(&nits, (4, 5)), Vec3::new(0.5, 0.25, 0.125) * 250.0, 3.0);
    // They were taken, and the next frame has none unless the screen sets them again.
    assert!(app.resources.expect::<HdrCalibration>().patches.is_empty());
    let nits = capture_nits(&mut app);
    assert_close(rgb(&nits, (2, 3)), Vec3::new(0.5, 0.25, 0.125) * 250.0, 3.0);
    // A peak under the patch: 400 nits patch with a 300 peak shows 300.
    app.insert_resource(HdrOutput {
        peak_nits: Some(300.0),
        ..hdr_on()
    });
    app.insert_resource(HdrCalibration {
        patches: vec![HdrPatch {
            rect: [8.0, 8.0, 12.0, 12.0],
            nits: 400.0,
        }],
    });
    let nits = capture_nits(&mut app);
    assert_close(rgb(&nits, (10, 10)), Vec3::splat(300.0), 2.0);
}

/// SDR is untouched: patches posted with the output off change nothing in the SDR picture, are
/// dropped, and the display capture shows the SDR picture without them.
#[test]
fn patches_do_nothing_while_the_output_is_off() {
    let Some(mut app) = halves(Some(plain(Tonemapper::AgX))) else {
        return;
    };
    let sdr = render(&mut app);
    let off = capture_hdr(&mut app);
    app.insert_resource(HdrCalibration {
        patches: vec![HdrPatch {
            rect: [0.0, 0.0, W as f32, H as f32],
            nits: 800.0,
        }],
    });
    assert_eq!(render(&mut app), sdr, "the SDR picture changed");
    assert!(app.resources.expect::<HdrCalibration>().patches.is_empty());
    let after = capture_hdr(&mut app);
    assert_eq!(after, off, "the display capture shows a patch with the output off");
}
