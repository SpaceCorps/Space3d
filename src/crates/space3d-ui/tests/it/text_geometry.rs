//! Outlined labels stress tessellation with repeated single-color copies of the same galley.
use egui::epaint::{
    ClippedShape, Color32, FontId, Fonts, Mesh, Primitive, Rect, Stroke, Tessellator, TextOptions, TextShape, pos2,
    text::FontDefinitions, vec2,
};

fn labels(count: usize, copies: bool, reference: bool, scale: f32) -> Vec<ClippedShape> {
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
        let face = fonts.layout_no_wrap(text.clone(), font.clone(), Color32::LIGHT_BLUE);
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
    for (count, shadows) in [(200, false), (30, true), (200, true)] {
        let input = labels(count, shadows, false, 1.0);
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
            "{count} labels shadows={shadows} {vertices} vertices median {:.3} us p95 {:.3} us",
            times[500], times[949]
        );
    }
}
