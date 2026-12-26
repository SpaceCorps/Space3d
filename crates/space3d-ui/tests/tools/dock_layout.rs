//! Layout in constrained areas, scaled screens and user resizing.

use super::*;

/// A tools app of `screen` with the overlay (with render stats, as in a game), profiler and
/// console open, docked in `dock`, after a few frames.
fn tools_in(screen: (u32, u32), dock: egui::Rect) -> App {
    let mut app = tools_app(screen, 1.0, false);
    app.insert_resource(window(screen));
    app.insert_resource(space3d_render::RenderStats::default());
    app.resources.expect_mut::<DebugOverlay>().visible = true;
    app.insert_resource(ToolDockArea(dock));
    app.step_ticks(6);
    app
}

/// The overlay, profiler and console inside `dock` (6 pt in), apart (6 pt between them), side
/// by side: the overlay top-left, the console bottom-docked right of it and the profiler
/// top-right, right of the console.
fn assert_side_by_side(app: &App, dock: egui::Rect, label: &str) {
    let (_, profiler, console) = rects(app);
    let overlay = area(app, "space3d_debug_overlay");
    let label = format!("{label}: dock {dock:?}, overlay {overlay:?}, profiler {profiler:?}, console {console:?}");
    let inside = dock.shrink(EDGE - 0.5);
    for r in [overlay, profiler, console] {
        assert!(inside.contains_rect(r), "inside the dock area: {label}");
    }
    let apart = |a: egui::Rect, b: egui::Rect| !a.expand(EDGE - 0.5).intersects(b);
    assert!(
        apart(overlay, profiler) && apart(overlay, console) && apart(profiler, console),
        "no overlaps: {label}"
    );
    assert!(
        overlay.left_top().distance(dock.left_top() + egui::vec2(EDGE, EDGE)) < 1.0,
        "overlay top-left: {label}"
    );
    assert!(
        profiler
            .right_top()
            .distance(dock.right_top() + egui::vec2(-EDGE, EDGE))
            < 1.0,
        "profiler top-right: {label}"
    );
    assert!(
        (console.bottom() - (dock.bottom() - EDGE)).abs() < 1.0,
        "console docked at the bottom: {label}"
    );
    assert!(
        console.left() >= overlay.right() + EDGE - 0.5 && console.right() <= profiler.left() - EDGE + 0.5,
        "console between the overlay and the profiler: {label}"
    );
    assert!(console.width() >= 160.0 - 0.5, "{label}");
}

/// SpaceCorps2027's HUD leaves a 1024 × 233 pt band of a 1024 × 640 screen free: with F3, F4 and
/// the console open the three used to overlap (the profiler's 300 pt minimum height, the overlay
/// over the console's 40 %). In a short area they dock side by side: overlay | console |
/// profiler, each as tall as the area allows.
#[test]
fn tools_dock_side_by_side_in_a_short_dock_area() {
    let band = egui::Rect::from_min_max(egui::pos2(0.0, 300.0), egui::pos2(1024.0, 533.0));
    let mut app = tools_in((1024, 640), band);
    assert_side_by_side(&app, band, "1024 x 233 band");
    let (_, profiler, console) = rects(&app);
    assert_eq!(profiler.width(), 440.0, "the profiler keeps its width");
    assert!(
        console.height() > 0.8 * (band.height() - 2.0 * EDGE),
        "nothing above the console: it takes the area's height, {console:?}"
    );
    app.step_ticks(30);
    assert_eq!(rects(&app), (screen(&app), profiler, console), "stable");
}

/// Short areas of several shapes: side by side, inside, no overlaps.
#[test]
fn short_dock_areas_never_overlap() {
    for (w, h) in [
        (800, 200),
        (1280, 180),
        (1920, 260),
        (640, 240),
        (1024, 233),
        (1100, 280),
    ] {
        let dock = egui::Rect::from_min_size(egui::pos2(0.0, 300.0), egui::vec2(w as f32, h as f32));
        let mut app = tools_in((w, h + 400), dock);
        let label = format!("{w} x {h}");
        assert_side_by_side(&app, dock, &label);
        let before = rects(&app);
        app.step_ticks(20);
        assert_eq!(rects(&app), before, "stable: {label}");
    }
}

/// The overlay, profiler and console in their corners of `dock` and the full 6 pt apart.
fn assert_stacked(app: &App, dock: egui::Rect, label: &str) {
    assert_docked(app, dock, label);
    let (_, profiler, console) = rects(app);
    let overlay = area(app, "space3d_debug_overlay");
    let label = format!("{label}: overlay {overlay:?}, profiler {profiler:?}, console {console:?}");
    let apart = |a: egui::Rect, b: egui::Rect| !a.expand(EDGE - 0.5).intersects(b);
    assert!(
        apart(overlay, profiler) && apart(overlay, console) && apart(profiler, console),
        "apart: {label}"
    );
}

/// A profiler with 14 systems nested 3 deep (a taller flame view), shown.
fn nested_profiler() -> Profiler {
    let mut profiler = Profiler::default();
    for frame in 0..10u64 {
        let spans = (0..14u32)
            .map(|i| TimelineSpan {
                name: Arc::from(format!("game::system_{i}")),
                start: f64::from(i) * 0.0002,
                duration: 0.0001 * f64::from(i + 1),
                depth: i % 3,
            })
            .collect();
        profiler.record(FrameTimeline {
            index: frame + 1,
            duration: 0.004,
            spans,
        });
    }
    profiler.visible = true;
    profiler.frozen = true;
    profiler
}

/// Short areas where the stacked layout fits as the tools are drawn keep it: the console is a
/// whole number of log lines tall (about 125 pt of its default 140), so the overlay ends above it
/// in a 1100 × 300 pt band (at any scale), and a profiler with nested spans (3 rows in about
/// 180 pt) fits above it on a 640 × 330 pt screen. The tools used to go side by side there,
/// going by the console's default height.
#[test]
fn short_areas_where_the_stacked_layout_fits_stay_stacked() {
    let band = egui::Rect::from_min_size(egui::pos2(0.0, 300.0), egui::vec2(1100.0, 300.0));
    for ppp in [1.0f32, 1.5, 2.0] {
        let size = ((1100.0 * ppp) as u32, (700.0 * ppp) as u32);
        let mut app = tools_app(size, ppp, false);
        app.insert_resource(window(size));
        app.insert_resource(space3d_render::RenderStats::default());
        app.resources.expect_mut::<DebugOverlay>().visible = true;
        app.insert_resource(ToolDockArea(band));
        app.step_ticks(6);
        assert_stacked(&app, band, &format!("1100 x 300 band at {ppp}x"));
    }
    let mut app = tools_app((640, 330), 1.0, false);
    app.insert_resource(window((640, 330)));
    app.insert_resource(space3d_render::RenderStats::default());
    app.insert_resource(nested_profiler());
    app.resources.expect_mut::<DebugOverlay>().visible = true;
    app.step_ticks(6);
    assert_stacked(&app, screen(&app), "640 x 330 screen, nested spans");
    let before = rects(&app);
    app.step_ticks(20);
    assert_eq!(rects(&app), before, "stable");
}

/// On a dock area off the pixel grid (the overlay is drawn half a point right of its corner)
/// the tools side by side keep the full 6 pt apart.
#[test]
fn gaps_stay_whole_on_a_dock_area_off_the_pixel_grid() {
    let dock = egui::Rect::from_min_size(egui::pos2(37.5, 123.25), egui::vec2(1011.5, 233.5));
    let app = tools_in((1100, 500), dock);
    assert_side_by_side(&app, dock, "off the grid");
    let (_, profiler, console) = rects(&app);
    let overlay = area(&app, "space3d_debug_overlay");
    let label = format!("overlay {overlay:?}, console {console:?}, profiler {profiler:?}");
    assert!(console.left() - overlay.right() >= EDGE - 0.01, "{label}");
    assert!(profiler.left() - console.right() >= EDGE - 0.01, "{label}");
}

/// A profiler without frames yet shows only its message: it stays top-right above the console
/// (which moves right of the overlay) instead of taking a column of the band's height.
#[test]
fn a_profiler_without_frames_stays_above_the_console() {
    let band = egui::Rect::from_min_max(egui::pos2(0.0, 300.0), egui::pos2(1024.0, 533.0));
    let mut app = tools_app((1024, 640), 1.0, false);
    app.insert_resource(window((1024, 640)));
    app.insert_resource(space3d_render::RenderStats::default());
    let mut empty = Profiler::default();
    empty.visible = true;
    app.insert_resource(empty);
    app.resources.expect_mut::<DebugOverlay>().visible = true;
    app.insert_resource(ToolDockArea(band));
    app.step_ticks(6);
    let (_, profiler, console) = rects(&app);
    let overlay = area(&app, "space3d_debug_overlay");
    let label = format!("overlay {overlay:?}, profiler {profiler:?}, console {console:?}");
    let inside = band.shrink(EDGE - 0.5);
    let apart = |a: egui::Rect, b: egui::Rect| !a.expand(EDGE - 0.5).intersects(b);
    for r in [overlay, profiler, console] {
        assert!(inside.contains_rect(r), "inside: {label}");
    }
    assert!(
        apart(overlay, profiler) && apart(overlay, console) && apart(profiler, console),
        "apart: {label}"
    );
    assert_eq!(profiler.width(), 440.0, "its own width: {label}");
    assert!(profiler.bottom() < console.top(), "above the console: {label}");
    assert!(
        console.left() >= overlay.right() + EDGE - 0.5,
        "right of the overlay: {label}"
    );
}

/// Making a docked tool smaller by a free edge is a resize too (egui remembers a window being
/// resized where the drag moves it next frame; a narrowing drag moved that off the press, so only
/// growing counted): in a short band the console takes the room a narrowed profiler leaves, and
/// both keep the sizes the user gave them when the area changes.
#[test]
fn a_tool_the_user_made_smaller_keeps_its_size() {
    let band = egui::Rect::from_min_max(egui::pos2(0.0, 300.0), egui::pos2(1024.0, 533.0));
    let tall = egui::Rect::from_min_max(egui::pos2(0.0, 23.0), egui::pos2(1024.0, 640.0));
    let mut app = tools_in((1024, 640), band);
    let (_, profiler, console) = rects(&app);
    // The profiler by its left edge (free: it docks top-right), 150 pt narrower.
    let edge = egui::pos2(profiler.left() + 1.0, profiler.center().y);
    drag(&mut app, edge, edge + egui::vec2(150.0, 0.0));
    app.step_ticks(2);
    let (_, narrowed, wider) = rects(&app);
    let label = format!("{profiler:?} -> {narrowed:?}, console {console:?} -> {wider:?}");
    assert!(
        (narrowed.width() - (profiler.width() - 150.0)).abs() < 1.5,
        "resized: {label}"
    );
    assert_side_by_side(&app, band, "narrowed profiler");
    assert!(
        (narrowed.left() - wider.right() - EDGE).abs() < 1.0,
        "the console takes the room: {label}"
    );
    app.insert_resource(ToolDockArea(tall));
    app.step_ticks(6);
    assert_stacked(&app, tall, "tall");
    let (_, after, console) = rects(&app);
    assert!(
        (after.width() - narrowed.width()).abs() < 1.0,
        "the profiler keeps its width: {narrowed:?} -> {after:?}"
    );

    // The console by its top edge (free: it docks bottom-left), 40 pt lower.
    let edge = egui::pos2(console.center().x, console.top() + 1.0);
    drag(&mut app, edge, edge + egui::vec2(0.0, 40.0));
    app.step_ticks(2);
    let (_, _, shorter) = rects(&app);
    let label = format!("{console:?} -> {shorter:?}");
    // (The log is a whole number of lines tall: up to a line more.)
    assert!(
        (26.0..54.0).contains(&(console.height() - shorter.height())),
        "resized: {label}"
    );
    assert!(
        shorter.left_bottom().distance(console.left_bottom()) < 1.0,
        "still docked: {label}"
    );
    let other = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1024.0, 640.0));
    app.insert_resource(ToolDockArea(other));
    app.step_ticks(6);
    let (_, _, after) = rects(&app);
    assert!(
        (after.height() - shorter.height()).abs() < 1.0,
        "the console keeps its height: {shorter:?} -> {after:?}"
    );
    assert_stacked(&app, other, "another area");
}

/// When the dock area gets short the tools go side by side; when it gets tall again they dock
/// back to their corners, at the sizes a fresh start at each area gives them.
#[test]
fn tools_dock_back_when_the_area_is_tall_again() {
    let tall = egui::Rect::from_min_max(egui::pos2(0.0, 23.0), egui::pos2(1024.0, 640.0));
    let band = egui::Rect::from_min_max(egui::pos2(0.0, 300.0), egui::pos2(1024.0, 533.0));
    let mut app = tools_in((1024, 640), tall);
    let fresh_tall = rects(&app);
    assert_docked(&app, tall, "tall");
    let fresh_band = rects(&tools_in((1024, 640), band));
    for (dock, fresh, label) in [
        (band, fresh_band, "short"),
        (tall, fresh_tall, "tall again"),
        (band, fresh_band, "short again"),
    ] {
        app.insert_resource(ToolDockArea(dock));
        app.step_ticks(6);
        let now = rects(&app);
        assert!(
            same_rect(now.1, fresh.1) && same_rect(now.2, fresh.2),
            "{label}: {now:?} vs fresh {fresh:?}"
        );
        if dock == tall {
            assert_docked(&app, dock, label);
        } else {
            assert_side_by_side(&app, dock, label);
        }
    }
}

/// A tools app of a `screen` (points) at `ppp` physical pixels per point, with the overlay (with
/// render stats), profiler and console open, docked in `dock` (with the overlay closed when
/// `overlay` is false), after a few frames.
fn tools_scaled(screen: (f32, f32), ppp: f32, dock: egui::Rect, overlay: bool) -> App {
    let size = ((screen.0 * ppp).round() as u32, (screen.1 * ppp).round() as u32);
    let mut app = tools_app(size, ppp, false);
    app.insert_resource(window(size));
    app.insert_resource(space3d_render::RenderStats::default());
    app.resources.expect_mut::<DebugOverlay>().visible = overlay;
    app.insert_resource(ToolDockArea(dock));
    app.step_ticks(6);
    app
}

/// Press at `from`, move to `to` in 10 steps, release (points, at `ppp`), calling `each` after
/// every step of the move; then the pointer rests away from the tools.
fn drag_scaled(app: &mut App, ppp: f32, from: egui::Pos2, to: egui::Pos2, mut each: impl FnMut(&App, usize)) {
    let at = |app: &mut App, p: egui::Pos2| {
        app.resources
            .expect_mut::<Input>()
            .inject_mouse_move(Vec2::new(p.x * ppp, p.y * ppp));
        app.step_ticks(1);
    };
    at(app, from);
    app.resources
        .expect_mut::<Input>()
        .inject_mouse_button_down(MouseButton::Left);
    app.step_ticks(1);
    for i in 1..=10 {
        at(app, from + (to - from) * (i as f32 / 10.0));
        each(app, i);
    }
    app.resources
        .expect_mut::<Input>()
        .inject_mouse_button_up(MouseButton::Left);
    app.step_ticks(2);
    at(app, egui::pos2(2.0, 2.0));
    app.step_ticks(4);
}

/// The console's right edge, the profiler's left edge and the console's top edge, where a press
/// grabs them.
fn console_right(r: egui::Rect) -> egui::Pos2 {
    egui::pos2(r.right() - 1.0, r.center().y)
}

fn profiler_left(r: egui::Rect) -> egui::Pos2 {
    egui::pos2(r.left() + 1.0, r.center().y)
}

fn console_top(r: egui::Rect) -> egui::Pos2 {
    egui::pos2(r.center().x, r.top() + 1.0)
}

fn same_size(a: egui::Rect, b: egui::Rect) -> bool {
    (a.size() - b.size()).abs().max_elem() < 0.5
}

/// A console and a profiler the user resized in a tall area are squeezed side by side in a
/// short band and get their sizes back when the area is tall again, at any scale: egui keeps
/// only the size a window was last squeezed to (the console came back at the 347 pt the band
/// left it instead of the user's 890 pt, the profiler at 467 pt instead of 640 pt, and the
/// console's height at the band's instead of the user's).
#[test]
fn resized_tools_get_their_sizes_back_after_a_short_area() {
    let tall = egui::Rect::from_min_max(egui::pos2(0.0, 23.0), egui::pos2(1024.0, 640.0));
    let band = egui::Rect::from_min_max(egui::pos2(0.0, 300.0), egui::pos2(1024.0, 533.0));
    for ppp in [1.0f32, 1.5, 2.0] {
        let mut app = tools_scaled((1024.0, 640.0), ppp, tall, true);
        let (_, profiler, console) = rects(&app);
        drag_scaled(
            &mut app,
            ppp,
            console_right(console),
            console_right(console) + egui::vec2(250.0, 0.0),
            |_, _| {},
        );
        let (_, _, console) = rects(&app);
        drag_scaled(
            &mut app,
            ppp,
            console_top(console),
            console_top(console) - egui::vec2(0.0, 120.0),
            |_, _| {},
        );
        drag_scaled(
            &mut app,
            ppp,
            profiler_left(profiler),
            profiler_left(profiler) - egui::vec2(200.0, 0.0),
            |_, _| {},
        );
        let sized = rects(&app);
        let label = format!("{ppp}x, resized {sized:?}");
        assert!((sized.2.width() - 890.0).abs() < 1.0, "console widened: {label}");
        assert!(sized.2.height() > 300.0, "console taller: {label}");
        assert!((sized.1.width() - 640.0).abs() < 1.0, "profiler widened: {label}");
        assert_stacked(&app, tall, &label);

        app.insert_resource(ToolDockArea(band));
        app.step_ticks(6);
        assert_side_by_side(&app, band, &format!("{label}, band"));
        for (dock, what) in [(tall, "tall again"), (band, "band again"), (tall, "tall once more")] {
            app.insert_resource(ToolDockArea(dock));
            app.step_ticks(6);
            let now = rects(&app);
            let label = format!("{label}, {what}: {now:?}");
            if dock == tall {
                assert!(
                    same_size(now.1, sized.1) && same_size(now.2, sized.2),
                    "the user's sizes: {label}"
                );
                assert_stacked(&app, tall, &label);
            } else {
                assert_side_by_side(&app, band, &label);
            }
        }
    }
}

/// Dragging the console's edge toward the profiler beside it stops a gap from it on every
/// frame of the drag, whatever width the console starts from, and neither loses a log line nor
/// becomes resized when it could not move (the console's width limit was lifted every other
/// frame: it was drawn over the profiler); in a wide, short area either tool resized toward the
/// other stops a gap from it, and the tools keep their layout.
#[test]
fn an_edge_dragged_toward_the_other_tool_stops_a_gap_from_it() {
    let apart = |app: &App, label: &str| {
        let (_, profiler, console) = rects(app);
        assert!(
            console.right() + EDGE <= profiler.left() + 0.5,
            "a gap apart: {label}: console {console:?}, profiler {profiler:?}"
        );
    };
    let band = egui::Rect::from_min_max(egui::pos2(0.0, 300.0), egui::pos2(1024.0, 533.0));
    for ppp in [1.0f32, 1.5, 2.0] {
        let mut app = tools_scaled((1024.0, 640.0), ppp, band, true);
        let before = rects(&app);
        let from = console_right(before.2);
        drag_scaled(&mut app, ppp, from, from + egui::vec2(300.0, 0.0), |app, i| {
            let label = format!("{ppp}x, toward the profiler, move {i}");
            apart(app, &label);
            assert!(
                same_size(rects(app).2, before.2),
                "{label}: {:?} vs {before:?}",
                rects(app)
            );
        });
        assert_eq!(rects(&app), before, "{ppp}x: unchanged");
        // Narrowed, then widened toward the profiler again: up to the same limit.
        let from = console_right(before.2);
        drag_scaled(&mut app, ppp, from, from - egui::vec2(150.0, 0.0), |_, _| {});
        let narrowed = rects(&app).2;
        assert!(
            (narrowed.width() - (before.2.width() - 150.0)).abs() < 1.5,
            "{ppp}x: {narrowed:?}"
        );
        let from = console_right(narrowed);
        drag_scaled(&mut app, ppp, from, from + egui::vec2(300.0, 0.0), |app, i| {
            apart(app, &format!("{ppp}x, narrowed, then toward the profiler, move {i}"));
        });
        let after = rects(&app);
        assert!(
            same_size(after.2, before.2) && after.1 == before.1,
            "{ppp}x: {after:?} vs {before:?}"
        );
        assert_side_by_side(&app, band, &format!("{ppp}x, widened again"));
    }

    let wide = egui::Rect::from_min_size(egui::pos2(0.0, 300.0), egui::vec2(1920.0, 260.0));
    for overlay in [true, false] {
        let mut app = tools_scaled((1920.0, 640.0), 1.0, wide, overlay);
        let before = rects(&app);
        let from = console_right(before.2);
        drag_scaled(&mut app, 1.0, from, from + egui::vec2(1000.0, 0.0), |app, i| {
            apart(app, &format!("wide, overlay {overlay}, console widened, move {i}"));
        });
        let (_, profiler, console) = rects(&app);
        let label = format!("overlay {overlay}: {before:?} -> {profiler:?} {console:?}");
        assert!(
            (profiler.left() - console.right() - EDGE).abs() < 1.0,
            "up to the profiler: {label}"
        );
        assert_eq!(console.height(), before.2.height(), "{label}");
        assert_eq!(profiler, before.1, "{label}");

        let mut app = tools_scaled((1920.0, 640.0), 1.0, wide, overlay);
        let from = profiler_left(before.1);
        drag_scaled(&mut app, 1.0, from, from - egui::vec2(1000.0, 0.0), |_, _| {});
        app.step_ticks(4);
        let (_, profiler, console) = rects(&app);
        let label = format!("overlay {overlay}: {before:?} -> {profiler:?} {console:?}");
        assert!(
            (profiler.left() - console.right() - EDGE).abs() < 1.0,
            "up to the console: {label}"
        );
        assert!(
            (profiler.right() - (wide.right() - EDGE)).abs() < 0.5,
            "still docked: {label}"
        );
        assert_eq!(console, before.2, "the console keeps its place and size: {label}");
    }
}
