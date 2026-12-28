use super::*;
use wgpu::{DisplayCoarseRange, DisplayHdrInfo, DisplayHeadroom, DisplayLuminance};

fn windows(hdr: bool, max: f32, white: f32) -> DisplayHdrInfo {
    DisplayHdrInfo {
        luminance: Some(DisplayLuminance {
            max_nits: Some(max),
            sdr_white_nits: Some(white),
            ..Default::default()
        }),
        coarse: Some(DisplayCoarseRange {
            high_dynamic_range: Some(hdr),
            gamut: None,
        }),
        ..Default::default()
    }
}

fn output(mode: HdrOutputMode) -> HdrOutput {
    HdrOutput {
        mode,
        ..Default::default()
    }
}

#[test]
fn auto_follows_the_display_and_off_is_sdr() {
    let hdr = windows(true, 1000.0, 200.0);
    let sdr = windows(false, 270.0, 80.0);
    let auto = output(HdrOutputMode::Auto);
    let plan = plan_display(&auto, &hdr, true, OutputUnits::ScRgb);
    assert!(plan.active);
    assert_eq!((plan.headroom, plan.scale), (5.0, 2.5));
    assert_eq!((plan.paper_white_nits, plan.peak_nits), (Some(200.0), Some(1000.0)));
    assert_eq!(plan_display(&auto, &sdr, true, OutputUnits::ScRgb), DisplayPlan::SDR);
    assert_eq!(
        plan_display(&auto, &hdr, false, OutputUnits::ScRgb),
        DisplayPlan::SDR,
        "no color space"
    );
    assert_eq!(
        plan_display(&output(HdrOutputMode::Off), &hdr, true, OutputUnits::ScRgb),
        DisplayPlan::SDR
    );
    // A platform that says nothing about the display: Auto stays SDR, On does not.
    let unknown = DisplayHdrInfo::default();
    assert_eq!(
        plan_display(&auto, &unknown, true, OutputUnits::Relative),
        DisplayPlan::SDR
    );
    let on = plan_display(&output(HdrOutputMode::On), &unknown, true, OutputUnits::Relative);
    assert_eq!((on.active, on.headroom, on.scale), (true, 4.0, 1.0));
}

#[test]
fn forced_on_an_sdr_display_is_the_sdr_picture() {
    let plan = plan_display(
        &output(HdrOutputMode::On),
        &windows(false, 270.0, 80.0),
        true,
        OutputUnits::ScRgb,
    );
    assert_eq!((plan.active, plan.headroom, plan.scale), (true, 1.0, 1.0));
}

#[test]
fn asked_nits_override_the_display_and_are_kept_sane() {
    let info = windows(true, 600.0, 240.0);
    let asked = |paper, peak| HdrOutput {
        mode: HdrOutputMode::On,
        paper_white_nits: Some(paper),
        peak_nits: Some(peak),
    };
    let plan = plan_display(&asked(160.0, 800.0), &info, true, OutputUnits::ScRgb);
    assert_eq!((plan.headroom, plan.scale), (5.0, 2.0));
    // A peak under SDR white is no headroom, not an inverted range.
    assert_eq!(
        plan_display(&asked(300.0, 100.0), &info, true, OutputUnits::ScRgb).headroom,
        1.0
    );
    // Nonsense is ignored.
    let plan = plan_display(&asked(f32::NAN, -1.0), &info, true, OutputUnits::ScRgb);
    assert_eq!((plan.paper_white_nits, plan.peak_nits), (Some(240.0), Some(600.0)));
    // Nothing reported: BT.2408's white and 1000 nits.
    let bare = DisplayHdrInfo {
        coarse: info.coarse,
        ..Default::default()
    };
    let plan = plan_display(&output(HdrOutputMode::Auto), &bare, true, OutputUnits::ScRgb);
    assert_eq!((plan.paper_white_nits, plan.peak_nits), (Some(203.0), Some(1000.0)));
}

/// macOS: 1.0 is SDR white and the headroom is a multiplier; the potential one says that the
/// display can, even while the current one is still 1.
#[test]
fn relative_headroom_platforms() {
    let mac = |current, potential| DisplayHdrInfo {
        headroom: Some(DisplayHeadroom {
            current: Some(current),
            potential: Some(potential),
            reference: None,
        }),
        ..Default::default()
    };
    let auto = output(HdrOutputMode::Auto);
    let plan = plan_display(&auto, &mac(2.5, 16.0), true, OutputUnits::Relative);
    assert_eq!((plan.active, plan.headroom, plan.scale), (true, 2.5, 1.0));
    assert_eq!(display_shows_hdr(&mac(1.0, 16.0)), Some(true));
    assert_eq!(
        plan_display(&auto, &mac(1.0, 16.0), true, OutputUnits::Relative).headroom,
        1.0
    );
    assert_eq!(
        plan_display(&auto, &mac(1.0, 1.0), true, OutputUnits::Relative),
        DisplayPlan::SDR
    );
}

#[test]
fn the_headless_headroom_comes_from_the_asked_nits() {
    assert_eq!(headless_plan(&HdrOutput::default()).headroom, 1.0);
    let hdr = HdrOutput {
        mode: HdrOutputMode::On,
        paper_white_nits: Some(250.0),
        peak_nits: Some(1000.0),
    };
    assert_eq!(headless_plan(&hdr).headroom, 4.0);
}

/// Left to the display, the peak is what it reports inside 400..=2000 nits; asked for, it is
/// the asker's (up to 10 000). The paper white is held to 80..=500.
#[test]
fn a_reported_peak_is_trusted_inside_its_range_and_an_asked_one_is_not() {
    let auto = output(HdrOutputMode::Auto);
    let peak = |max: f32| plan_display(&auto, &windows(true, max, 200.0), true, OutputUnits::ScRgb).peak_nits;
    assert_eq!(peak(1000.0), Some(1000.0));
    assert_eq!(peak(4000.0), Some(2000.0), "a reference monitor's number");
    assert_eq!(peak(10_000.0), Some(2000.0));
    assert_eq!(peak(300.0), Some(400.0), "below DisplayHDR 400");
    assert_eq!(auto_peak(&DisplayHdrInfo::default()), DEFAULT_PEAK_NITS);
    let asked = |paper, peak| HdrOutput {
        mode: HdrOutputMode::On,
        paper_white_nits: Some(paper),
        peak_nits: Some(peak),
    };
    let info = windows(true, 4000.0, 200.0);
    let plan = plan_display(&asked(203.0, 3000.0), &info, true, OutputUnits::ScRgb);
    assert_eq!(plan.peak_nits, Some(3000.0));
    assert_eq!(
        plan_display(&asked(203.0, 50_000.0), &info, true, OutputUnits::ScRgb).peak_nits,
        Some(MAX_PEAK_NITS)
    );
    let paper = |asked_nits| plan_display(&asked(asked_nits, 1000.0), &info, true, OutputUnits::ScRgb);
    assert_eq!(paper(20.0).paper_white_nits, Some(80.0));
    assert_eq!(paper(900.0).paper_white_nits, Some(500.0));
    assert_eq!(paper(203.0).scale, 203.0 / 80.0);
}

/// A window-less renderer (captures) works from the asked nits, held to the same ranges.
#[test]
fn the_headless_plan_holds_the_asked_nits_to_the_ranges() {
    let asked = |paper, peak| HdrOutput {
        mode: HdrOutputMode::On,
        paper_white_nits: paper,
        peak_nits: peak,
    };
    assert_eq!(headless_plan(&HdrOutput::default()), DisplayPlan::SDR);
    let plan = headless_plan(&asked(None, None));
    assert_eq!((plan.paper_white_nits, plan.peak_nits), (Some(203.0), Some(1000.0)));
    assert!(!plan.active && plan.scale == 1.0, "never a window");
    let plan = headless_plan(&asked(Some(20.0), Some(800.0)));
    assert_eq!((plan.paper_white_nits, plan.headroom), (Some(80.0), 10.0));
    let plan = headless_plan(&asked(Some(400.0), Some(100.0)));
    assert_eq!(
        (plan.peak_nits, plan.headroom),
        (Some(400.0), 1.0),
        "no peak under white"
    );
}

/// Patches: scaled by the paper white, held to the headroom, the bad ones and the surplus
/// dropped, in order.
#[test]
fn patches_are_held_to_the_headroom_and_the_bad_ones_dropped() {
    let patch = |nits, rect| HdrPatch { rect, nits };
    let good = [0.0, 0.0, 4.0, 4.0];
    let list = PatchList::new(
        &[
            patch(100.0, good),
            patch(203.0, good),
            patch(1500.0, good),
            patch(f32::NAN, good),
            patch(-1.0, good),
            patch(100.0, [4.0, 4.0, 4.0, 8.0]),
            patch(100.0, [0.0, f32::INFINITY, 4.0, 8.0]),
            patch(400.0, [1.0, 2.0, 3.0, 4.0]),
        ],
        200.0,
        5.0,
    );
    assert_eq!(list.count, 4);
    assert_eq!(&list.levels[..4], &[0.5, 1.015, 5.0, 2.0], "1500 nits stops at 5 x 200");
    assert_eq!(list.rects[3], [1.0, 2.0, 3.0, 4.0]);
    let many = vec![patch(100.0, good); MAX_CALIBRATION_PATCHES + 5];
    assert_eq!(PatchList::new(&many, 200.0, 5.0).count, MAX_CALIBRATION_PATCHES);
    assert_eq!(
        PatchList::new(&many, 200.0, 0.2).levels[0],
        0.5,
        "no headroom: SDR white"
    );
}

/// The renderer takes the patches of a frame and clears the resource; with HDR off they are
/// dropped, so an SDR window never sees them.
#[test]
fn the_frames_patches_are_taken_and_dropped_while_the_output_is_off() {
    let patch = HdrPatch {
        rect: [0.0, 0.0, 2.0, 2.0],
        nits: 400.0,
    };
    let mut res = HdrCalibration { patches: vec![patch] };
    let mut state = HdrState::default();
    state.take_patches(Some(&mut res), true);
    assert_eq!((state.patches.len(), res.patches.len()), (1, 0));
    state.take_patches(None, true);
    assert!(state.patches.is_empty(), "nothing set this frame: nothing shown");
    res.patches = vec![patch];
    state.take_patches(Some(&mut res), false);
    assert!(state.patches.is_empty() && res.patches.is_empty());
}

#[test]
fn the_surface_color_space_is_scrgb_else_extended_srgb() {
    let caps = |spaces| wgpu::SurfaceCapabilities {
        format_capabilities: vec![wgpu::SurfaceFormatCapabilities {
            format: HDR_FORMAT,
            color_spaces: spaces,
        }],
        ..Default::default()
    };
    use wgpu::SurfaceColorSpaces as S;
    let hdr_surface_format = |caps: &wgpu::SurfaceCapabilities| super::hdr_surface_format(caps, false);
    let both = hdr_surface_format(&caps(S::EXTENDED_SRGB_LINEAR | S::EXTENDED_SRGB));
    assert_eq!(
        both.map(|f| f.color_space == wgpu::SurfaceColorSpace::ExtendedSrgb),
        Some(false)
    );
    assert_eq!(
        hdr_surface_format(&caps(S::EXTENDED_SRGB)).map(|f| f.color_space == wgpu::SurfaceColorSpace::ExtendedSrgb),
        Some(true)
    );
    assert_eq!(hdr_surface_format(&caps(S::SRGB)), None);
    assert_eq!(hdr_surface_format(&wgpu::SurfaceCapabilities::default()), None);
}

#[test]
fn present_shader_validates() {
    space3d_render_pipeline::pipeline::validate_wgsl(&present_source()).unwrap_or_else(|e| panic!("{e}"));
}

#[test]
fn headless_frame_updates_consume_calibration_and_clear_hdr_on_disable() {
    let mut state = HdrState::default();
    let mut calibration = HdrCalibration {
        patches: vec![HdrPatch {
            rect: [0.0, 0.0, 1.0, 1.0],
            nits: 1_200.0,
        }],
    };
    let on = HdrOutput {
        mode: HdrOutputMode::On,
        paper_white_nits: Some(200.0),
        peak_nits: Some(800.0),
    };

    assert_eq!(state.update(on, Some(&mut calibration), 1, None), None);
    assert!(!state.plan.active, "headless frames do not switch a surface");
    assert!(calibration.patches.is_empty());
    assert_eq!(state.plan.headroom, 4.0);
    assert_eq!(state.patch_list().count, 1);
    assert_eq!(state.patch_list().levels[0], 4.0, "the peak limits calibration");

    assert_eq!(state.update(output(HdrOutputMode::Off), None, 2, None), None);
    assert_eq!(state.patch_list().count, 0);
    assert_eq!(state.plan.headroom, 1.0);
    assert_eq!(state.plan.paper_white_nits, None);
}

#[test]
fn mobile_requires_both_pq_surface_and_hdr_display() {
    use wgpu::{SurfaceColorSpaces as S, TextureFormat as F};
    let mut caps = wgpu::SurfaceCapabilities::default();
    let mobile = |caps: &wgpu::SurfaceCapabilities| hdr_surface_format(caps, true);
    caps.format_capabilities.push(wgpu::SurfaceFormatCapabilities {
        format: HDR_FORMAT,
        color_spaces: S::EXTENDED_SRGB_LINEAR | S::DISPLAY_P3,
    });
    assert_eq!(mobile(&caps), None);
    caps.format_capabilities[0].color_spaces |= S::BT2100_PQ;
    assert_eq!(mobile(&caps).unwrap().format, HDR_FORMAT);
    caps.format_capabilities.push(wgpu::SurfaceFormatCapabilities {
        format: F::Rgb10a2Unorm,
        color_spaces: S::BT2100_PQ,
    });
    let selected = mobile(&caps).unwrap();
    assert_eq!(selected.format, F::Rgb10a2Unorm);
    assert_eq!(selected.color_space, wgpu::SurfaceColorSpace::Bt2100Pq);
    let mut request = output(HdrOutputMode::Auto);
    let plan = |req: &HdrOutput, info: &DisplayHdrInfo| plan_display(req, info, true, OutputUnits::Pq);
    assert_eq!(plan(&request, &DisplayHdrInfo::default()), DisplayPlan::SDR);
    assert_eq!(plan(&request, &windows(false, 300.0, 80.0)), DisplayPlan::SDR);
    let android = windows(true, 1200.0, 0.0);
    let auto = plan(&request, &android);
    assert_eq!(auto.peak_nits, Some(1200.0));
    assert_eq!(auto.scale, 203.0 / 10000.0);
    let ios = DisplayHdrInfo {
        headroom: Some(DisplayHeadroom {
            current: Some(1.0),
            potential: Some(5.0),
            reference: None,
        }),
        ..Default::default()
    };
    request.paper_white_nits = Some(250.0);
    request.peak_nits = Some(800.0);
    let manual = plan(&request, &ios);
    assert_eq!((manual.scale, manual.headroom), (0.025, 3.2));
    assert_eq!(plan_display(&request, &ios, false, OutputUnits::Pq), DisplayPlan::SDR);
    assert_eq!(plan(&HdrOutput::default(), &ios), DisplayPlan::SDR);
}
