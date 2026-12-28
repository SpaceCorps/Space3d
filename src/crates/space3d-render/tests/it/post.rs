//! Post-processing effects (graphics spec §5.2 P-POST) on the default backend: bloom (PO1), auto
//! exposure (PO2), FXAA, vignette, chromatic aberration and film grain (PO3), color grading, 3D
//! LUTs and grading hooks (PO4), hardening (PO6: GPU timings, pass and memory counts, resizes,
//! device loss). Distortion (PO5) is in `tests/post_distortion.rs`.
//! The bodies live in `common/post/`, shared with the GL run (`tests/gl_post.rs`);
//! `WGPU_BACKEND=gl` runs this file on GL too.

use crate::common;
use crate::post_common;

use common::headless_app;
use post_common::{bloom, exposure, grading, hardening, lens};

#[test]
fn bloom_only_above_threshold() {
    bloom::bloom_only_above_threshold(headless_app);
}

#[test]
fn bloom_is_in_exposed_units() {
    bloom::bloom_is_in_exposed_units(headless_app);
}

#[test]
fn energy_conserving_preserves_mean() {
    bloom::energy_conserving_preserves_mean(headless_app);
}

#[test]
fn bloom_does_not_bleed_across_viewports() {
    bloom::bloom_does_not_bleed_across_viewports(headless_app);
}

#[test]
fn hdr_scene_overlays_feed_bloom() {
    bloom::hdr_scene_overlays_feed_bloom(headless_app);
}

#[test]
fn bloom_off_in_ldr_fallback() {
    bloom::bloom_off_in_ldr_fallback(headless_app);
}

#[test]
fn bloom_skips_small_rects() {
    bloom::bloom_skips_small_rects(headless_app);
}

#[test]
fn transparent_rt_bloom_weighted_by_alpha() {
    bloom::transparent_rt_bloom_weighted_by_alpha(headless_app);
}

#[test]
fn bloom_steady_state() {
    bloom::bloom_steady_state(headless_app);
}

#[test]
fn bloom_halo_is_independent_of_position() {
    bloom::bloom_halo_is_independent_of_position(headless_app);
}

#[test]
fn bloom_downlevel_parity() {
    bloom::bloom_downlevel_parity(headless_app);
}

#[test]
fn fxaa_softens_edges() {
    lens::fxaa_softens_edges(headless_app);
}

#[test]
fn fxaa_intermediate_is_dithered() {
    lens::fxaa_intermediate_is_dithered(headless_app);
}

#[test]
fn fxaa_keeps_a_still_picture_still() {
    lens::fxaa_keeps_a_still_picture_still(headless_app);
}

#[test]
fn film_grain_is_seeded() {
    lens::film_grain_is_seeded(headless_app);
}

#[test]
fn grain_after_fxaa() {
    lens::grain_after_fxaa(headless_app);
}

#[test]
fn after_tonemap_overlays_untouched_by_grain_ca_vignette() {
    lens::after_tonemap_overlays_untouched_by_grain_ca_vignette(headless_app);
}

#[test]
fn vignette_darkens_corners() {
    lens::vignette_darkens_corners(headless_app);
}

#[test]
fn chromatic_aberration_splits_toward_corners() {
    lens::chromatic_aberration_splits_toward_corners(headless_app);
}

#[test]
fn lens_effects_do_not_bleed_across_viewports() {
    lens::lens_effects_do_not_bleed_across_viewports(headless_app);
}

#[test]
fn fxaa_ldr_fallback_and_steady_state() {
    lens::fxaa_ldr_fallback_and_steady_state(headless_app);
}

#[test]
fn transparent_rt_lens_effects_keep_alpha() {
    lens::transparent_rt_lens_effects_keep_alpha(headless_app);
}

#[test]
fn auto_exposure_converges_and_matches_reference() {
    exposure::auto_exposure_converges_and_matches_reference(headless_app, false);
}

/// The render-pass metering path (WebGL2 class) on the default backend: ±0.5 EV.
#[test]
fn auto_exposure_downlevel_matches_reference() {
    exposure::auto_exposure_converges_and_matches_reference(headless_app, true);
}

#[test]
fn instant_converges_frame_1() {
    exposure::instant_converges_frame_1(headless_app);
}

#[test]
fn render_to_image_is_idempotent_with_ae_and_grain() {
    exposure::render_to_image_is_idempotent_with_ae_and_grain(headless_app);
}

#[test]
fn auto_exposure_feeds_bloom() {
    exposure::auto_exposure_feeds_bloom(headless_app);
}

#[test]
fn auto_exposure_per_post_group() {
    exposure::auto_exposure_per_post_group(headless_app);
}

#[test]
fn auto_exposure_history_and_steady_state() {
    exposure::auto_exposure_history_and_steady_state(headless_app, false);
}

#[test]
fn auto_exposure_downlevel_history_and_steady_state() {
    exposure::auto_exposure_history_and_steady_state(headless_app, true);
}

#[test]
fn grading_matches_formulas() {
    grading::grading_matches_formulas(headless_app);
}

#[test]
fn display_gamma_matches_formula() {
    grading::display_gamma_matches_formula(headless_app);
}

#[test]
fn lut_identity_is_neutral() {
    grading::lut_identity_is_neutral(headless_app);
}

#[test]
fn lut_changes_colors() {
    grading::lut_changes_colors(headless_app);
}

#[test]
fn invalid_grading_hook_falls_back() {
    grading::invalid_grading_hook_falls_back(headless_app);
}

#[test]
fn post_gpu_timings_are_labelled() {
    hardening::post_gpu_timings_are_labelled(headless_app);
}

#[test]
fn post_pass_and_memory_counts() {
    hardening::post_pass_and_memory_counts(headless_app);
}

#[test]
fn resize_reallocates_once_and_stays_bounded() {
    hardening::resize_reallocates_once_and_stays_bounded(headless_app);
}

#[test]
fn a_lost_device_degrades_with_every_effect() {
    hardening::a_lost_device_degrades_with_every_effect(headless_app);
}

#[test]
fn wide_split_is_a_spectrum() {
    lens::wide_split_is_a_spectrum(headless_app);
}
