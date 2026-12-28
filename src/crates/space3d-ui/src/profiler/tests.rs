//! Timeline aggregation, dock sizing and table layout checks.

use super::*;

/// A flame graph whose depth changes every frame must not change the height the dock plan
/// works with (that flipped short areas between layouts every frame): the tallest recent
/// layout holds until a smaller one has lasted `FIT_PEAK_FRAMES`.
#[test]
fn the_dock_height_ignores_a_flame_depth_that_changes_every_frame() {
    let ctx = egui::Context::default();
    let mut p = Profiler::default();
    let deep = TableFit {
        rows_offset: 120.0,
        pitch: 17.0,
    };
    let shallow = TableFit {
        rows_offset: 85.0,
        pitch: 17.0,
    };
    p.record_fit(deep);
    let tall = p.min_height(&ctx, 3);
    for i in 0..(2 * FIT_PEAK_FRAMES) {
        p.record_fit(if i % 2 == 0 { shallow } else { deep });
        assert_eq!(p.min_height(&ctx, 3), tall, "frame {i}");
    }
    for _ in 0..FIT_PEAK_FRAMES {
        p.record_fit(shallow);
    }
    p.record_fit(shallow);
    assert!(p.min_height(&ctx, 3) < tall, "a lasting smaller layout is used");
    p.record_fit(deep);
    assert_eq!(p.min_height(&ctx, 3), tall, "a taller one is used at once");
}

#[test]
fn short_names_and_aggregation() {
    assert_eq!(short_name("render::render_frame"), "render::render_frame");
    assert_eq!(short_name("a::b::c::d"), "c::d");
    assert_eq!(short_name("app::sys::{{closure}}"), "app::sys::{{closure}}");
    assert_eq!(short_name("x::app::sys::{{closure}}"), "app::sys::{{closure}}");
    assert_eq!(short_name("tick"), "tick");
    assert_eq!(
        short_name("space3d_core::events::Events<space3d_core::app::AppExit>"),
        "events::Events<AppExit>"
    );
    assert_eq!(
        short_name("a::b::c::run::<x::y::Foo, Vec<z::Bar>>::{{closure}}"),
        "c::run<Foo, Vec<Bar>>::{{closure}}"
    );
    let mut p = Profiler::default();
    let span = |n: &str, d: f64| TimelineSpan {
        name: intern(n),
        start: 0.0,
        duration: d,
        depth: 0,
    };
    p.record(FrameTimeline {
        index: 1,
        duration: 0.01,
        spans: vec![span("a", 0.002), span("b", 0.004), span("a", 0.001)],
    });
    assert_eq!(p.stats()[0].name.as_ref(), "b");
    let a = p.get("a").unwrap();
    assert_eq!(a.calls, 2);
    assert!((a.last_ms - 3.0).abs() < 1e-9);
    p.record(FrameTimeline {
        index: 2,
        duration: 0.01,
        spans: vec![span("a", 0.0)],
    });
    assert_eq!(p.get("b").unwrap().calls, 0);
    assert_eq!(p.get("a").unwrap().total_calls, 3);
}

/// A profiler with `n` systems of distinct timings.
fn profiler_with(n: u32) -> Profiler {
    let mut p = Profiler::default();
    for frame in 0..8u64 {
        let spans = (0..n)
            .map(|i| TimelineSpan {
                name: intern(&format!("game::system_{i}")),
                start: f64::from(i) * 0.0001,
                duration: 0.0001 * f64::from(n - i) * (1.0 + 0.1 * frame as f64),
                depth: 0,
            })
            .collect();
        p.record(FrameTimeline {
            index: frame + 1,
            duration: 0.004,
            spans,
        });
    }
    p
}

fn texts(shape: &egui::Shape, out: &mut Vec<(String, egui::Rect)>) {
    match shape {
        egui::Shape::Text(t) => out.push((t.galley.text().to_owned(), t.galley.rect.translate(t.pos.to_vec2()))),
        egui::Shape::Vec(v) => v.iter().for_each(|s| texts(s, out)),
        _ => {}
    }
}

/// The texts painted by the profiler shown in a docked tool window `size` big, and the
/// window's rect.
fn painted(p: &mut Profiler, size: egui::Vec2) -> (Vec<(String, egui::Rect)>, egui::Rect) {
    let ctx = egui::Context::default();
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1280.0, 720.0));
    let mut shapes = Vec::new();
    for _ in 0..4 {
        let raw = egui::RawInput {
            screen_rect: Some(screen),
            ..Default::default()
        };
        let mut out = ctx.run_ui(raw, |ui| {
            let ctx = ui.ctx().clone();
            let mut open = true;
            let fit = crate::tool::window(
                &ctx,
                crate::tool::ToolWindow {
                    id: PROFILER_ID,
                    title: "Profiler",
                    anchor: egui::Align2::RIGHT_TOP,
                    dock_pos: screen.shrink(6.0).right_top(),
                    bounds: screen.shrink(6.0),
                    size,
                    fit_height: true,
                    max_width: f32::INFINITY,
                    height_slack: 0.0,
                },
                &mut open,
                |_| {},
                |ui, max_bottom| p.ui_until(ui, max_bottom),
            );
            if let Some(Some(fit)) = fit {
                p.record_fit(fit);
            }
        });
        shapes = out.shapes;
        out.textures_delta.clear();
    }
    let mut all = Vec::new();
    for s in &shapes {
        texts(&s.shape, &mut all);
    }
    let window = ctx
        .memory(|m| m.area_rect(egui::Id::unique(PROFILER_ID)))
        .expect("shown");
    (all, window)
}

/// Table rows shown in `window` (each with 3 numbers with a decimal point; egui paints a
/// row below the scroll area too, clipped).
fn rows(texts: &[(String, egui::Rect)], window: egui::Rect) -> usize {
    let numbers = texts
        .iter()
        .filter(|(t, r)| t.contains('.') && t.parse::<f64>().is_ok() && r.bottom() <= window.bottom());
    numbers.count() / 3
}

/// Right edges of the table's header titles and of the numbers painted in its rows (one
/// entry per distinct column), and how many rows were painted, for the profiler shown in a
/// docked tool window `size` big.
fn table_columns(p: &mut Profiler, size: egui::Vec2) -> (Vec<(String, f32)>, Vec<f32>, usize) {
    let (all, _) = painted(p, size);
    let headers = all
        .iter()
        .filter(|(t, _)| ["avg", "last", "max", "calls"].contains(&t.as_str()))
        .map(|(t, r)| (t.clone(), r.right()))
        .collect();
    let numbers: Vec<&(String, egui::Rect)> = all.iter().filter(|(t, _)| t.parse::<f64>().is_ok()).collect();
    let rows = numbers.iter().filter(|(t, _)| t.contains('.')).count();
    let mut columns: Vec<f32> = Vec::new();
    for (_, r) in numbers {
        if !columns.iter().any(|&x| (x - r.right()).abs() < 0.5) {
            columns.push(r.right());
        }
    }
    (headers, columns, rows)
}

/// A window too short for the sections and 3 table rows leaves the section headers out
/// (the flame and the table stay); `min_height` is the height of that layout with n rows.
#[test]
fn a_short_profiler_leaves_out_its_section_headers() {
    let ctx = egui::Context::default();
    for (height, headers, min_rows) in [(168.0, false, 4), (189.0, false, 5), (190.0, true, 3), (221.0, true, 4)] {
        let mut p = profiler_with(14);
        let (texts, window) = painted(&mut p, egui::vec2(440.0, height));
        let shown = rows(&texts, window);
        let label = format!("{height} pt: {window:?}, {shown} rows");
        let sections = ["Timeline", "Systems (14)"].map(|h| texts.iter().any(|(t, _)| t == h));
        assert_eq!(sections, [headers; 2], "section headers: {label}");
        assert!(shown >= min_rows, "{label}");
        assert!(window.height() <= height + 0.5, "{label}");
    }
    // The measured minimum: exactly n whole rows in the compact layout.
    let mut p = profiler_with(14);
    let _ = painted(&mut p, egui::vec2(440.0, 400.0));
    for n in [1, 3] {
        let min = p.min_height(&ctx, n);
        let (texts, window) = painted(&mut p, egui::vec2(440.0, min));
        assert_eq!(rows(&texts, window), n, "{min}: {window:?}");
        assert!((window.height() - min).abs() < 0.5, "{min}: {window:?}");
    }
    assert!(
        p.min_height(&ctx, 3) <= 150.0,
        "a small minimum: {}",
        p.min_height(&ctx, 3)
    );
}

/// With fewer systems than 3 rows, the sections stay wherever they fit with all the rows
/// (they were left out wherever 3 rows would not have fit: 133 pt instead of 173 pt tall).
#[test]
fn a_profiler_with_few_systems_keeps_its_sections_where_they_fit() {
    let mut p = profiler_with(2);
    let (_, full) = painted(&mut p, egui::vec2(440.0, 400.0));
    let (texts, window) = painted(&mut p, egui::vec2(440.0, full.height()));
    let label = format!("{full:?} -> {window:?}");
    let sections = ["Timeline", "Systems (2)"].map(|h| texts.iter().any(|(t, _)| t == h));
    assert_eq!(sections, [true; 2], "section headers: {label}");
    assert_eq!(rows(&texts, window), 2, "{label}");
    assert!((window.height() - full.height()).abs() < 0.5, "{label}");
    // A point shorter, the compact layout.
    let (texts, window) = painted(&mut p, egui::vec2(440.0, full.height() - 1.0));
    assert!(!texts.iter().any(|(t, _)| t == "Timeline"), "{window:?}");
    assert_eq!(rows(&texts, window), 2, "{window:?}");
}

/// The header titles sit right above their right-aligned numbers, whether the table
/// scrolls (its scroll bar takes a column of its own) or not; a narrow table keeps avg and
/// calls only.
#[test]
fn table_headers_line_up_with_their_columns() {
    for (systems, size, scrolls, titles) in [
        (40, egui::vec2(440.0, 320.0), true, 4),
        (6, egui::vec2(440.0, 600.0), false, 4),
        (40, egui::vec2(250.0, 320.0), true, 2),
    ] {
        let mut p = profiler_with(systems);
        let (headers, mut columns, rows) = table_columns(&mut p, size);
        let label = format!("{systems} systems in {size:?}: headers {headers:?}, columns {columns:?}");
        assert_eq!(rows / (titles - 1) < systems as usize, scrolls, "scrolling: {label}");
        assert_eq!(headers.len(), titles, "{label}");
        columns.sort_by(f32::total_cmp);
        assert_eq!(columns.len(), titles, "{label}");
        let mut edges: Vec<f32> = headers.iter().map(|(_, x)| *x).collect();
        edges.sort_by(f32::total_cmp);
        for (h, c) in edges.iter().zip(&columns) {
            assert!((h - c).abs() < 0.5, "header {h} over column {c}: {label}");
        }
    }
}
