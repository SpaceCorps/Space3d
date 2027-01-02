//! Outlined labels stress tessellation with repeated single-color copies of the same galley.
use egui::epaint::{
    ClippedShape, Color32, FontId, Fonts, Mesh, Primitive, Rect, Stroke, Tessellator, TextOptions, TextShape, pos2,
    text::FontDefinitions, vec2,
};

fn labels(count: usize, copies: bool, reference: bool, scale: f32) -> Vec<ClippedShape> {
    label_batch(count, copies, reference, scale, false)
}

fn label_batch(count: usize, copies: bool, reference: bool, scale: f32, mixed: bool) -> Vec<ClippedShape> {
    let mut fonts = Fonts::new(TextOptions::default(), FontDefinitions::default());
    let mut fonts = fonts.with_pixels_per_point(scale);
    let clip = Rect::from_min_size(pos2(0.0, 0.0), vec2(1920.0, 1080.0));
    let mut shapes = Vec::new();
    let ink = Color32::from_black_alpha(200);
    for i in 0..count {
        let font = FontId::proportional(13.0);
        let text = format!("[T] Pilot {i}");
        let at = pos2(3.37 + (i % 16) as f32 * 119.5, 6.24 + (i / 16) as f32 * 62.75);
        let alpha = if i % 4 == 0 { 0.63 } else { 1.0 };
        let face = if mixed {
            use egui::epaint::text::{LayoutJob, TextFormat};
            let mut job = LayoutJob::default();
            let (clan, name) = text.split_at("[T] ".len());
            for (part, color) in [(clan, Color32::GOLD), (name, Color32::LIGHT_BLUE)] {
                job.append(part, 0.0, TextFormat::simple(font.clone(), color));
            }
            fonts.layout_job(job)
        } else {
            fonts.layout_no_wrap(text.clone(), font.clone(), Color32::LIGHT_BLUE)
        };
        if copies {
            let shadow = if reference {
                fonts.layout_no_wrap(text, font, ink)
            } else {
                face.clone()
            };
            for y in [-1.0, 0.0, 1.5] {
                for x in [-1.0, 0.0, 1.0] {
                    if x == 0.0 && y == 0.0 {
                        continue;
                    }
                    let mut shape =
                        TextShape::new(at + vec2(x, y), shadow.clone(), Color32::BLACK).with_opacity_factor(alpha);
                    if !reference {
                        shape.override_text_color = Some(ink);
                    }
                    shapes.push(ClippedShape::new(clip, shape));
                }
            }
        }
        let shape = TextShape::new(at, face, Color32::WHITE).with_opacity_factor(alpha);
        shapes.push(ClippedShape::new(clip, shape));
    }
    shapes
}

fn mesh(shapes: Vec<ClippedShape>, scale: f32) -> Mesh {
    let mut out = Tessellator::new(scale, Default::default(), [2048, 1024], vec![]).tessellate_shapes(shapes);
    assert_eq!(out.len(), 1);
    let Primitive::Mesh(mesh) = out.pop().unwrap().primitive else {
        panic!("expected mesh")
    };
    mesh
}

fn check(actual: Mesh, expected: Mesh) {
    assert!(!expected.vertices.is_empty());
    assert_eq!(actual.texture_id, expected.texture_id);
    assert!(bytemuck::cast_slice::<_, u8>(&actual.vertices) == bytemuck::cast_slice::<_, u8>(&expected.vertices));
    assert!(actual.indices == expected.indices);
}

#[test]
fn outlines_match_precolored_text_including_clipped_and_underlined_rows() {
    for scale in [1.0, 1.25, 2.0] {
        let draw = |reference| {
            let mut shapes = labels(24, true, reference, scale);
            for (i, clipped) in shapes.iter_mut().enumerate() {
                clipped.clip_rect = Rect::from_min_max(pos2(52.0, 0.0), pos2(1260.0, 90.0));
                if i % 5 == 0
                    && let egui::Shape::Text(text) = &mut clipped.shape
                {
                    text.underline = Stroke::new(1.0, Color32::RED);
                }
            }
            mesh(shapes, scale)
        };
        check(draw(false), draw(true));
    }
}

#[test]
#[ignore = "CPU benchmark for text tessellation"]
fn label_cpu() {
    let cases = [(200, false), (30, true), (100, true), (200, true)];
    for (count, shadows, mixed) in [false, true]
        .into_iter()
        .flat_map(|mixed| cases.map(|(n, shadow)| (n, shadow, mixed)))
    {
        let input = label_batch(count, shadows, false, 1.0, mixed);
        let mut times = Vec::new();
        let mut vertices = 0;
        for i in 0..1100 {
            let batch = input.clone();
            let start = std::time::Instant::now();
            let out = mesh(batch, 1.0);
            let elapsed = start.elapsed();
            if i >= 100 {
                times.push(elapsed.as_secs_f64() * 1e6);
            }
            vertices = out.vertices.len();
            std::hint::black_box(out);
        }
        times.sort_by(f64::total_cmp);
        eprintln!(
            "{count} labels shadows={shadows} mixed={mixed} {vertices} vertices median {:.3} us p95 {:.3} us",
            times[500], times[949]
        );
    }
}

#[test]
fn colored_glyphs_backgrounds_and_rotated_rows_keep_their_ink() {
    use egui::epaint::text::{LayoutJob, TextFormat};
    use std::sync::Arc;

    let mut fonts = Fonts::new(TextOptions::default(), FontDefinitions::default());
    let mut fonts = fonts.with_pixels_per_point(1.0);
    for (emoji, background, angle) in [
        (true, Color32::TRANSPARENT, 0.0),
        (false, Color32::BLUE, 0.0),
        (false, Color32::TRANSPARENT, 0.31),
    ] {
        let mut draw = |reference| {
            let ink = Color32::from_rgba_unmultiplied(12, 72, 152, 166);
            let mut format = TextFormat::simple(FontId::proportional(14.0), if reference { ink } else { Color32::RED });
            format.background = background;
            let mut galley = fonts.layout_job(LayoutJob::single_section("A B\nC".to_owned(), format));
            if emoji {
                // Mark a visible glyph after a space, without depending on an installed emoji font.
                let first = &mut Arc::make_mut(&mut galley).rows[0];
                Arc::make_mut(&mut first.row).glyphs[2].is_color = true;
            }
            let mut text = TextShape::new(pos2(32.25, 82.5), galley, Color32::WHITE).with_opacity_factor(0.7);
            text.angle = angle;
            if !reference {
                text.override_text_color = Some(ink);
            }
            mesh(vec![ClippedShape::new(Rect::EVERYTHING, text)], 1.0)
        };
        let actual = draw(false);
        if emoji {
            assert!(
                actual
                    .vertices
                    .iter()
                    .any(|v| v.color == Color32::from_white_alpha(166).gamma_multiply(0.7))
            );
        }
        check(actual, draw(true));
    }
}

#[test]
fn foreground_resolves_fallback_and_opacity_without_losing_clan_colors() {
    use egui::epaint::text::{LayoutJob, TextFormat};
    let mut fonts = Fonts::new(TextOptions::default(), FontDefinitions::default());
    let mut fonts = fonts.with_pixels_per_point(1.25);
    let fallback = Color32::from_rgba_unmultiplied(15, 176, 140, 212);
    for mixed in [false, true] {
        let mut job = LayoutJob::default();
        for (text, ink) in [
            ("Pilot", Color32::PLACEHOLDER),
            (" [tag]", if mixed { Color32::GOLD } else { Color32::PLACEHOLDER }),
            (" 2", Color32::PLACEHOLDER),
        ] {
            job.append(text, 0.0, TextFormat::simple(FontId::proportional(13.0), ink));
        }
        let galley = fonts.layout_job(job);
        let source = &galley.rows[0].visuals.mesh.vertices;
        assert!(source.iter().any(|v| v.color == Color32::PLACEHOLDER));
        assert_eq!(source.iter().any(|v| v.color == Color32::GOLD), mixed);
        for alpha in [0.37, 1.0] {
            let text = TextShape::new(pos2(24.2, 31.7), galley.clone(), fallback).with_opacity_factor(alpha);
            let actual = mesh(vec![ClippedShape::new(Rect::EVERYTHING, text)], 1.25);
            assert_eq!(actual.vertices.len(), source.len());
            for (v, input) in actual.vertices.iter().zip(source) {
                let ink = if input.color == Color32::PLACEHOLDER {
                    fallback
                } else {
                    input.color
                };
                assert_eq!(v.color, ink.gamma_multiply(alpha));
            }
        }
    }
}

/// Compare batch reservation with one-at-a-time tessellation. Interleave
/// different scissors, geometry, a layer transform and fully clipped labels.
#[test]
fn reserving_runs_never_changes_mesh_boundaries_or_draw_order() {
    let mut shapes = labels(200, true, false, 1.25);
    for (i, item) in shapes.iter_mut().enumerate() {
        if i < 40 {
            item.clip_rect = Rect::from_min_size(pos2(0.0, 1024.0), vec2(256.0, 24.0));
        } else if i % 53 == 0 {
            item.shape = egui::Shape::circle_filled(pos2(55.0, 12.0), 4.0, Color32::BLUE);
        } else if i % 79 == 0 {
            item.clip_rect = Rect::from_min_size(pos2(200.0, 0.0), vec2(800.0, 1080.0));
        } else if i % 7 == 0 {
            item.transform_after_tessellation = egui::emath::TSTransform::from_translation(vec2(1.25, 2.75));
        }
    }
    compare_with_individual_shapes(shapes, false);
}

#[test]
fn label_runs_keep_transforms_culling_and_debug_rectangles() {
    for debug in [false, true] {
        let mut shapes = labels(40, true, false, 1.25);
        // A transformed first label leaves a different local clip in the
        // tessellator. Later transforms must also interrupt a borrowed run.
        for i in [0, 29, 30, 93] {
            shapes[i].transform_after_tessellation = egui::emath::TSTransform::from_translation(vec2(800.0, 0.0));
        }
        for item in &mut shapes[102..] {
            item.clip_rect = Rect::from_min_max(pos2(480.0, 0.0), pos2(960.0, 90.0));
        }
        for i in [18, 123, 194] {
            if let egui::Shape::Text(text) = &mut shapes[i].shape {
                text.angle = 0.25;
                text.underline = Stroke::new(1.0, Color32::RED);
            }
        }
        compare_with_individual_shapes(shapes, debug);
    }
}

#[test]
fn repeated_ink_matches_individual_labels_at_clip_edges_and_style_changes() {
    for round in [true, false] {
        for cull in [true, false] {
            let mut shapes = label_batch(28, true, false, 1.25, true);
            // Change the clip between two otherwise identical outline copies.
            for shape in &mut shapes[67..] {
                shape.clip_rect = Rect::from_min_max(pos2(0.0, 0.0), pos2(1700.0, 180.0));
            }
            for (i, shape) in shapes.iter_mut().enumerate() {
                let egui::Shape::Text(text) = &mut shape.shape else {
                    unreachable!()
                };
                match i % 36 {
                    // A clipped copy between two visible copies of the same galley.
                    11 => text.pos.x = -1000.0,
                    13 => text.override_text_color = Some(Color32::LIGHT_RED),
                    20 => text.opacity_factor = 0.25,
                    21 => text.opacity_factor = 0.0,
                    22 => text.angle = 0.05,
                    23 => text.underline = Stroke::new(1.0, Color32::GREEN),
                    28 => shape.transform_after_tessellation = egui::emath::TSTransform::from_scaling(0.6),
                    29 => text.override_text_color = None,
                    _ => {}
                }
            }
            compare_with_options(
                shapes,
                egui::epaint::TessellationOptions {
                    round_text_to_pixels: round,
                    coarse_tessellation_culling: cull,
                    ..Default::default()
                },
            );
        }
    }
}

#[test]
fn repeated_ink_preserves_color_glyphs_and_separate_galleys() {
    use std::sync::Arc;
    let mut shapes = labels(24, true, false, 1.25);
    for (i, shape) in shapes.iter_mut().enumerate() {
        let egui::Shape::Text(text) = &mut shape.shape else {
            unreachable!()
        };
        // Same ink on adjacent names must never cause a different galley to be reused.
        text.override_text_color = Some(Color32::GOLD);
        if i >= 90 {
            shape.clip_rect = Rect::from_min_max(pos2(0.0, 0.0), pos2(2000.0, 180.0));
        }
    }
    let egui::Shape::Text(first) = &shapes[0].shape else {
        unreachable!()
    };
    let mut emoji = first.galley.clone();
    Arc::make_mut(&mut Arc::make_mut(&mut emoji).rows[0].row).glyphs[0].is_color = true;
    for shape in &mut shapes[9..18] {
        let egui::Shape::Text(text) = &mut shape.shape else {
            unreachable!()
        };
        text.galley = emoji.clone();
    }
    compare_with_individual_shapes(shapes, false);
}

fn compare_with_individual_shapes(shapes: Vec<ClippedShape>, debug_paint_text_rects: bool) {
    let options = egui::epaint::TessellationOptions {
        debug_paint_text_rects,
        ..Default::default()
    };
    compare_with_options(shapes, options);
}

fn compare_with_options(shapes: Vec<ClippedShape>, options: egui::epaint::TessellationOptions) {
    let tess = || Tessellator::new(1.25, options, [2048, 1024], vec![]);
    let mut slow = tess();
    let mut expected = Vec::new();
    for shape in shapes.iter().cloned() {
        slow.tessellate_clipped_shape(shape, &mut expected);
    }
    expected.retain(|p| matches!(&p.primitive, Primitive::Mesh(m) if !m.is_empty()));
    let actual = tess().tessellate_shapes(shapes);
    assert_eq!(actual.len(), expected.len());
    assert!(actual.len() > 1);
    for (a, b) in actual.into_iter().zip(expected) {
        assert_eq!(a.clip_rect, b.clip_rect);
        let (Primitive::Mesh(a), Primitive::Mesh(b)) = (a.primitive, b.primitive) else {
            panic!("expected meshes")
        };
        check(a, b);
    }
}

// Populate the spare with unrelated data. Only its allocations can survive.
#[test]
fn recycled_labels_rebuild_the_entire_mesh_including_the_prefix() {
    use egui::epaint::TextureId;
    for scale in [1.0, 1.25, 2.0] {
        let input = label_batch(64, true, false, scale, true);
        let reference = mesh(input.clone(), scale);
        let mut spare = mesh(labels(120, true, false, scale), scale);
        spare.texture_id = TextureId::Managed(99);
        let vertices = spare.vertices.as_ptr();
        let indices = spare.indices.as_ptr();
        let actual = Tessellator::with_label_scratch(spare, || mesh(input, scale));
        assert_eq!(actual.vertices.as_ptr(), vertices);
        assert_eq!(actual.indices.as_ptr(), indices);
        check(actual, reference);
    }
}

#[test]
fn a_small_or_nested_spare_cannot_displace_the_outer_buffer() {
    let labels_now = labels(80, true, false, 1.);
    let outer = mesh(labels(96, true, false, 1.), 1.);
    let reference = mesh(labels_now.clone(), 1.);
    let buffer = outer.vertices.as_ptr();
    let actual = Tessellator::with_label_scratch(outer, || {
        let small = mesh(labels(1, false, false, 1.), 1.);
        let inner = Tessellator::with_label_scratch(small, || mesh(labels_now.clone(), 1.));
        check(inner, reference.clone());
        mesh(labels_now, 1.)
    });
    assert_eq!(actual.vertices.as_ptr(), buffer);
    check(actual, reference);
}

#[test]
#[ignore = "manual CPU comparison for large label runs"]
fn retired_label_cpu() {
    use std::{hint::black_box, time::Instant};

    for count in [30, 100, 150, 200] {
        let input = labels(count, true, false, 1.);
        let mut current = [Mesh::default(), Mesh::default()];
        let mut spare = Mesh::default();
        let mut times = [Vec::new(), Vec::new()];
        for frame in 0..1032 {
            let first = (frame ^ (frame >> 1)) & 1;
            for i in [first, 1 - first] {
                let batch = black_box(input.clone());
                let start = Instant::now();
                let next = if i == 1 && spare.vertices.capacity() > 0 {
                    Tessellator::with_label_scratch(std::mem::take(&mut spare), || mesh(batch, 1.))
                } else {
                    mesh(batch, 1.)
                };
                let mut retired = std::mem::replace(&mut current[i], next);
                if i == 1 {
                    retired.vertices.clear();
                    retired.indices.clear();
                    spare = retired;
                } else {
                    drop(retired);
                }
                let elapsed = start.elapsed();
                if frame >= 72 {
                    times[i].push(elapsed);
                }
            }
            assert!(current[0] == current[1]);
        }
        for (i, t) in times.iter_mut().enumerate() {
            t.sort_unstable();
            eprintln!(
                "{count} labels reuse={} p50 {:?} p95 {:?} p99 {:?}",
                i == 1,
                t[479],
                t[911],
                t[950]
            );
        }
    }
}
