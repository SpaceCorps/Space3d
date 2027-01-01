//! Preserve triangle order when adjoining meshes share an index buffer.
use egui::epaint::{Color32, Mesh, PathStroke, TextureId, pos2, tessellator::Path};

fn polygon(n: u32) -> Path {
    let mut path = Path::default();
    path.add_line_loop(
        &(0..n)
            .map(|i| {
                let angle = std::f32::consts::TAU * i as f32 / n as f32;
                pos2(100.0 + 80.0 * angle.cos(), 100.0 + 80.0 * angle.sin())
            })
            .collect::<Vec<_>>(),
    );
    path
}

#[test]
fn feathered_fill_preserves_winding_and_texture_order() {
    for textured in [false, true] {
        let mut mesh = Mesh::default();
        let mut expected = Vec::new();
        for n in [3, 4, 7, 16, 65] {
            let start = mesh.vertices.len() as u32;
            let mut path = polygon(n);
            if textured {
                path.fill_with_uv(1.0, Color32::WHITE, TextureId::Managed(2), |p| p, &mut mesh);
                for i in 2..n {
                    expected.extend([start + 2 * (i - 1), start, start + 2 * i]);
                }
            } else {
                path.fill(1.0, Color32::WHITE, &mut mesh);
            }
            for i in 0..n {
                let from = start + 2 * ((i + n - 1) % n);
                let to = start + 2 * i;
                expected.extend([to, from, from + 1]);
                expected.extend([from + 1, to + 1, to]);
            }
            if !textured {
                for i in 2..n {
                    expected.extend([start, start + 2 * (i - 1), start + 2 * i]);
                }
            }
            assert_eq!(mesh.vertices.len() as u32, start + 2 * n);
            assert_eq!(mesh.indices, expected);
        }
    }
}

#[test]
fn stroke_connects_each_strip_in_order_and_caps_only_open_ends() {
    for closed in [false, true] {
        for (width, stride) in [(0.5, 3), (1.0, 4), (3.25, 4)] {
            let mut mesh = Mesh::default();
            let stroke = PathStroke::new(width, Color32::LIGHT_BLUE);
            let mut expected = Vec::new();
            for n in [2, 3, 4, 9, 24, 67] {
                if closed && n == 2 {
                    continue;
                }
                let start = mesh.vertices.len() as u32;
                let mut path = if closed {
                    polygon(n)
                } else {
                    let mut line = Path::default();
                    let points: Vec<_> = (0..n).map(|i| pos2(i as f32, 0.)).collect();
                    line.add_open_points(&points);
                    line
                };
                let cap = |base| [base, base + 1, base + 2, base, base + 2, base + 3];
                if closed {
                    path.fill_and_stroke(1.0, Color32::WHITE, &stroke, &mut mesh);
                } else {
                    path.stroke_open(1.0, &stroke, &mut mesh);
                    if stride == 4 {
                        expected.extend(cap(start));
                    }
                }
                for i in u32::from(!closed)..n {
                    for lane in 0..stride - 1 {
                        let a = start + stride * ((i + n - 1) % n) + lane;
                        let b = start + stride * i + lane;
                        expected.extend([a, a + 1, b]);
                        expected.extend([a + 1, b, b + 1]);
                    }
                }
                if closed {
                    let inner = start + stride - 1;
                    for i in 2..n {
                        expected.extend([inner, inner + stride * (i - 1), inner + stride * i]);
                    }
                } else if stride == 4 {
                    expected.extend(cap(start + stride * (n - 1)));
                }
                if !closed {
                    for i in 1..n - 1 {
                        let group = &mesh.vertices[(start + stride * i) as usize..][..stride as usize];
                        let r = if stride == 3 { 1.0 } else { (width + 1.) * 0.5 };
                        assert_eq!(group[0].pos, pos2(i as f32, -r));
                        assert_eq!(group[stride as usize - 1].pos, pos2(i as f32, r));
                        assert_eq!(group[0].color, Color32::TRANSPARENT);
                        assert_eq!(group[stride as usize - 1].color, Color32::TRANSPARENT);
                        assert!(group.iter().all(|v| v.uv == egui::epaint::WHITE_UV));
                        let ink = if stride == 3 {
                            Color32::LIGHT_BLUE.gamma_multiply(width)
                        } else {
                            Color32::LIGHT_BLUE
                        };
                        assert!(group[1..stride as usize - 1].iter().all(|v| v.color == ink));
                    }
                }
                assert_eq!(mesh.vertices.len() as u32, start + stride * n);
                assert_eq!(mesh.indices, expected);
            }
        }
    }
}

/// Exercise the same triangle paths without a window or GPU. Time only tessellation.
#[test]
#[ignore = "manual release benchmark, run with --ignored --nocapture"]
fn hud_shape_cpu() {
    use egui::epaint::{ClippedShape, Rect, RectShape, Shape, Stroke, StrokeKind, Tessellator, vec2};
    use std::{hint::black_box, time::Instant};

    let clip = Rect::from_min_size(pos2(0., 0.), vec2(1920., 1080.));
    for (name, width, round, fill) in [
        ("fill", 0., 6, true),
        ("border", 1., 7, false),
        ("both", 1., 7, true),
        ("thin", 0.5, 4, true),
    ] {
        let frames: Vec<Vec<_>> = (0..24)
            .map(|frame| {
                (0..128)
                    .map(|i| {
                        let x = (i % 16) as f32 * 90. + frame as f32 * 0.25;
                        let y = (i / 16) as f32 * 65. + (i as f32 * 0.044).sin();
                        let shape = RectShape::new(
                            Rect::from_min_max(pos2(x, y), pos2(x + 83.4, y + 49.8)),
                            egui::CornerRadius::same(round),
                            if fill {
                                Color32::LIGHT_BLUE
                            } else {
                                Color32::TRANSPARENT
                            },
                            Stroke::new(width, Color32::WHITE),
                            StrokeKind::Inside,
                        );
                        ClippedShape::new(clip, Shape::Rect(shape))
                    })
                    .collect()
            })
            .collect();
        let mut times = Vec::with_capacity(960);
        for step in 0..1032 {
            let input = black_box(frames[step % frames.len()].clone());
            let start = Instant::now();
            let mut tess = Tessellator::new(1.0, Default::default(), [2048, 1024], vec![]);
            let meshes = black_box(tess.tessellate_shapes(input));
            let elapsed = start.elapsed();
            assert!(!meshes.is_empty());
            if step >= 72 {
                times.push(elapsed);
            }
        }
        times.sort_unstable();
        let q = |percent: usize| times[(percent * times.len()).div_ceil(100) - 1];
        eprintln!("{name} p50 {:?} p95 {:?} p99 {:?}", q(50), q(95), q(99));
    }
}
