//! Editor panel sizes, standalone tools, docking and review captures.

use super::*;

/// A book whose story has one knob of every kind (the viewer's side panel shows all widgets).
fn knob_book() -> Storybook {
    let mut b = Storybook::new();
    b.add(
        Story::new("Demo/Scene/Knobs", |app, k| {
            let c = k.color("clear");
            app.world.spawn((
                Transform::from_xyz(0.0, 0.0, 3.0),
                Camera3d::default().with_clear_color(Vec4::from(c)),
            ));
        })
        .description("One knob of every kind.")
        .knob_color("clear", [0.1, 0.3, 0.6, 1.0])
        .knob_f32("roughness", 0.5, 0.0..=1.0)
        .knob_i64("count", 12, 1..=100)
        .knob_bool("wireframe", false)
        .knob_choice("projection", &["perspective", "orthographic"], 0)
        .knob_text("label", "hello")
        .tag("demo")
        .size(320, 180)
        .ticks(2),
    );
    b.add(Story::new("Demo/Scene/Other", |_, _| {}).size(64, 64));
    b.add(Story::new("Demo/UI/Panel", |_, _| {}).size(64, 64));
    b
}

/// The standalone tools opt into the compact density; `EditorPlugin` added to a game leaves the
/// game's egui style alone.
#[test]
fn standalone_tools_are_compact_and_the_plugin_keeps_a_games_style() {
    let config = EditorConfig {
        headless: Some((320, 200)),
        ..EditorConfig::new("test")
    };
    let mut editor = editor_app(&config);
    assert_eq!(editor.resources.get::<UiTheme>(), Some(&UiTheme::compact()));
    editor.step_ticks(2);
    let ctx = editor.resources.expect::<EguiContext>().ctx().clone();
    assert_eq!(UiDensity::of(&ctx), Some(UiDensity::compact()));
    assert_eq!(
        ctx.global_style().spacing.item_spacing,
        UiDensity::compact().item_spacing
    );
    let viewer = storybook_app(
        demo_book(),
        StorybookConfig {
            headless: Some((320, 200)),
            ..Default::default()
        },
    );
    assert_eq!(viewer.resources.get::<UiTheme>(), Some(&UiTheme::compact()));

    // A game with its own style adds the in-game editor: nothing restyles egui.
    let mut game = App::new();
    game.add_plugin(space3d_ui::UiPlugin::deterministic());
    let ctx = game.resources.expect::<EguiContext>().ctx().clone();
    ctx.global_style_mut(|s| s.spacing.item_spacing = egui::vec2(12.0, 8.0));
    let style = ctx.global_style();
    game.add_plugin(EditorPlugin::default());
    game.step_ticks(3);
    assert!(game.resources.get::<UiTheme>().is_none());
    assert!(
        std::sync::Arc::ptr_eq(&style, &ctx.global_style()),
        "the game's style is untouched"
    );
}

/// The editor's viewport: under the menu bar and toolbar, between the side docks, above the
/// bottom dock.
fn editor_viewport(ctx: &egui::Context) -> egui::Rect {
    let panel = |id: &str| egui::containers::panel::PanelState::load(ctx, editor_panel_id(id)).map(|p| p.outer_rect);
    let screen = ctx.content_rect();
    let top = panel("space3d_editor_toolbar")
        .or(panel("space3d_editor_menu"))
        .map_or(screen.top(), |r| r.bottom());
    let left = panel("space3d_editor_hierarchy").map_or(screen.left(), |r| r.right());
    let right = panel("space3d_editor_inspector").map_or(screen.right(), |r| r.left());
    let bottom = panel("space3d_editor_bottom").map_or(screen.bottom(), |r| r.top());
    egui::Rect::from_min_max(egui::pos2(left, top), egui::pos2(right, bottom))
}

// These fixtures draw the editor in the first EguiContext::with_root_ui scope.
// egui 0.38 derives panel IDs from their parent UI and the panel salt.
fn editor_panel_id(id: &str) -> egui::Id {
    egui::Id::unique(("space3d_root_ui", 1_u64)).with(id)
}

/// Width of an egui side panel after the last frame.
fn panel_width(app: &App, id: &str) -> f32 {
    let ctx = app.resources.expect::<EguiContext>().ctx().clone();
    egui::containers::panel::PanelState::load(&ctx, editor_panel_id(id))
        .unwrap_or_else(|| panic!("panel {id} shown"))
        .outer_rect
        .width()
}

/// The inspector's rows (sliders with their value boxes, vec3 fields, checkboxes, combo boxes)
/// never ask for more than the panel's width, whatever the style: the panels keep their width
/// frame after frame (they used to grow every frame until the viewport was gone) and it does not
/// depend on the selection — also with every graphics section open (camera frame,
/// post-processing, skybox, environment light, directional shadow).
#[test]
fn editor_panels_keep_their_width_under_any_style() {
    let styles: [(&str, Option<UiTheme>, bool); 4] = [
        ("egui default", None, false),
        ("compact", Some(UiTheme::compact()), false),
        (
            "custom 14 pt",
            Some(UiTheme::Custom(UiDensity {
                body_size: 14.0,
                button_size: 14.0,
                ..UiDensity::compact()
            })),
            false,
        ),
        ("roomy game style", None, true),
    ];
    for (name, theme, roomy) in styles {
        let mut app = App::new();
        app.add_plugin(space3d_ui::UiPlugin {
            install_tracing: false,
            ..space3d_ui::UiPlugin::deterministic()
        });
        if let Some(t) = theme {
            app.insert_resource(t);
        }
        if roomy {
            let ctx = app.resources.expect::<EguiContext>().ctx().clone();
            ctx.all_styles_mut(|s| {
                s.spacing.item_spacing = egui::vec2(14.0, 10.0);
                s.spacing.button_padding = egui::vec2(12.0, 6.0);
                s.spacing.interact_size = egui::vec2(48.0, 32.0);
                for font in s.text_styles.values_mut() {
                    font.size += 4.0;
                }
            });
        }
        app.add_plugin(EditorPlugin::default());
        scene(&mut app);
        let cube = entity_named(&app, "Cube").unwrap();
        let camera = entity_named(&app, "Main camera").unwrap();
        let _ = app.world.insert_one(cube, Transform::from_xyz(-12.345, 0.5, 1234.5));
        let sky = RenderAssets::default().add_cubemap(CubemapSource::from_equirect_image(ImageData::new(8, 4)));
        let mut post = PostProcess::default();
        post.chromatic_aberration.enabled = true;
        let graphics = app.world.spawn((
            Name("Graphics".into()),
            Transform::IDENTITY,
            Camera3d {
                active: false,
                ..Camera3d::default()
            },
            CameraFrame {
                render_scale: Some(0.75),
                ..CameraFrame::default()
            },
            post,
            DirectionalLight::default(),
            DirectionalShadow::default(),
            Skybox::new(sky),
            EnvironmentLight::new(sky),
        ));
        app.resources.expect_mut::<EditorState>().selected = Some(cube);
        app.step_ticks(6);
        let widths = |app: &App| {
            (
                panel_width(app, "space3d_editor_hierarchy"),
                panel_width(app, "space3d_editor_inspector"),
            )
        };
        let first = widths(&app);
        app.step_ticks(60);
        assert_eq!(widths(&app), first, "{name}: panels keep their width");
        assert!(first.1 <= 480.0 && first.0 <= 400.0, "{name}: {first:?}");
        for selection in [Some(camera), Some(graphics), None, Some(cube)] {
            app.resources.expect_mut::<EditorState>().selected = selection;
            app.step_ticks(6);
            // Different selections lay out different text, and glyph metrics differ by a
            // fraction of a pixel between platforms (0.1875 px on macOS): the width must not
            // depend on the selection beyond that. Growth over frames stays exact (above).
            let now = widths(&app);
            assert!(
                (now.0 - first.0).abs() < 1.0 && (now.1 - first.1).abs() < 1.0,
                "{name}: same width with {selection:?} selected: {now:?} vs {first:?}"
            );
        }
    }
}

/// The menu bar is as tall as egui's own top panel (one control plus 2 pt above and below), and
/// the texture and model editors open over the viewport: never over the menu bar or the side
/// panels.
#[test]
fn tool_windows_stay_over_the_viewport() {
    let mut app = App::new();
    app.add_plugin(space3d_ui::UiPlugin {
        install_tracing: false,
        fallback_size: (1280, 720),
        ..space3d_ui::UiPlugin::deterministic()
    });
    app.insert_resource(UiTheme::compact());
    app.add_plugin(EditorPlugin::default());
    scene(&mut app);
    app.resources.expect_mut::<TextureEditor>().open = true;
    app.resources.expect_mut::<ModelEditor>().open = true;
    app.step_ticks(6);
    let ctx = app.resources.expect::<EguiContext>().ctx().clone();
    let panel = |id: &str| {
        egui::containers::panel::PanelState::load(&ctx, editor_panel_id(id))
            .unwrap_or_else(|| panic!("panel {id} shown"))
            .outer_rect
    };
    let (menu, hierarchy, inspector) = (
        panel("space3d_editor_menu"),
        panel("space3d_editor_hierarchy"),
        panel("space3d_editor_inspector"),
    );
    // One control, 2 pt above and below, and the panel's 1 pt separator line.
    let control = UiDensity::compact().control_height;
    assert!((menu.height() - (control + 5.0)).abs() < 0.5, "menu bar {menu:?}");
    let _ = (hierarchy, inspector);
    let viewport = editor_viewport(&ctx);
    for id in ["space3d_texture_editor", "space3d_model_editor"] {
        let window = ctx
            .memory(|m| m.area_rect(egui::Id::unique(id)))
            .unwrap_or_else(|| panic!("{id} shown"));
        // 6 pt clear of the panels (the model editor's 820 pt used to touch both at 1280 x 720).
        assert!(
            viewport.shrink(5.5).contains_rect(window),
            "{id} {window:?} within the viewport {viewport:?}, 6 pt in"
        );
    }
}

/// The texture and model editors share the engine tools' foreground layer (the tools sit there
/// so a game's windows never cover them): the window opened or clicked last is in front, so an
/// editor window is never stuck under F3 / F4 / the console (they docked over its title bar,
/// toolbar and canvas for good).
#[test]
fn editor_windows_and_engine_tools_come_to_the_front_when_clicked() {
    let mut app = App::new();
    app.add_plugin(space3d_ui::UiPlugin {
        install_tracing: false,
        fallback_size: (1280, 720),
        ..space3d_ui::UiPlugin::deterministic()
    });
    app.insert_resource(UiTheme::compact());
    app.add_plugin(EditorPlugin::default());
    scene(&mut app);
    app.resources.expect_mut::<space3d_ui::DebugOverlay>().visible = true;
    app.resources.expect_mut::<space3d_ui::Profiler>().visible = true;
    app.resources.expect_mut::<space3d_ui::Console>().visible = true;
    // No bottom dock: the windows overlap the way this test expects in the taller viewport.
    let layout = &mut app.resources.expect_mut::<EditorState>().layout;
    layout.close(panels::builtin::CONSOLE);
    layout.close(panels::builtin::HISTORY);
    app.step_ticks(6);
    let ctx = app.resources.expect::<EguiContext>().ctx().clone();
    let rect = |id: &str| {
        ctx.memory(|m| m.area_rect(egui::Id::unique(id)))
            .unwrap_or_else(|| panic!("{id} shown"))
    };
    let front = || {
        ctx.memory(|m| m.areas().top_layer_id(egui::Order::Foreground))
            .map(|l| l.id)
    };
    let at = |p: egui::Pos2| ctx.layer_id_at(p).map(|l| l.id);
    let (texture_editor, profiler) = (
        egui::Id::unique("space3d_texture_editor"),
        egui::Id::unique("space3d_profiler"),
    );

    // Opened after the tools: in front of all of them.
    app.resources.expect_mut::<TextureEditor>().open = true;
    app.step_ticks(4);
    assert_eq!(front(), Some(texture_editor), "opens in front");
    let (tex, tools) = (
        rect("space3d_texture_editor"),
        [
            rect("space3d_debug_overlay"),
            rect("space3d_profiler"),
            rect("space3d_console"),
        ],
    );
    let both = tex.intersect(tools[1]);
    assert!(
        both.is_positive(),
        "the texture editor {tex:?} overlaps the profiler {:?}",
        tools[1]
    );
    assert_eq!(at(both.center()), Some(texture_editor));

    // A click on the profiler (where the texture editor leaves it free) brings it in front.
    let y = tools[1].center().y;
    let free = (tools[1].left() as i32..tools[1].right() as i32)
        .rev()
        .map(|x| egui::pos2(x as f32, y))
        .find(|&p| tools[1].shrink(4.0).contains(p) && !tex.expand(1.0).contains(p))
        .expect("a part of the profiler outside the texture editor");
    click_at(&mut app, Vec2::new(free.x, free.y));
    assert_eq!(front(), Some(profiler));
    assert_eq!(at(both.center()), Some(profiler));
    // Docked = same position. Its height follows the profiler's content (frame history), which
    // grows between frames on a slow machine, so the size is not compared.
    assert_eq!(rect("space3d_profiler").min, tools[1].min, "a click leaves it docked");

    // A click on the texture editor's title bar (clear of the tools) brings it back in front,
    // above the overlay too.
    let title = (tex.left() as i32 + 30..tex.right() as i32 - 30)
        .map(|x| egui::pos2(x as f32, tex.top() + 8.0))
        .find(|p| tools.iter().all(|t| !t.expand(2.0).contains(*p)))
        .expect("a part of the title bar clear of the tools");
    click_at(&mut app, Vec2::new(title.x, title.y));
    assert_eq!(front(), Some(texture_editor));
    assert_eq!(at(both.center()), Some(texture_editor));

    // The model editor too.
    app.resources.expect_mut::<TextureEditor>().open = false;
    app.resources.expect_mut::<ModelEditor>().open = true;
    app.step_ticks(4);
    assert_eq!(front(), Some(egui::Id::unique("space3d_model_editor")));
}

/// The engine tools (F3 overlay, F4 profiler, console) dock inside the editor's viewport: never
/// over the menu bar, the hierarchy or the inspector, at any window size, and they follow the
/// viewport when the window is resized. With the editor UI hidden (F1) they use the whole screen.
#[test]
fn engine_tools_dock_inside_the_viewport() {
    let mut app = App::new();
    app.add_plugin(space3d_ui::UiPlugin {
        install_tracing: false,
        ..space3d_ui::UiPlugin::deterministic()
    });
    app.insert_resource(space3d_platform::WindowState {
        physical_size: space3d_core::glam::UVec2::new(1280, 720),
        scale_factor: 1.0,
        focused: true,
        suspended: false,
        title: String::new(),
        cursor_visible: true,
        cursor_grab: false,
    });
    app.insert_resource(UiTheme::compact());
    app.add_plugin(EditorPlugin::default());
    scene(&mut app);
    app.resources.expect_mut::<space3d_ui::DebugOverlay>().visible = true;
    app.resources.expect_mut::<space3d_ui::Profiler>().visible = true;
    app.resources.expect_mut::<space3d_ui::Console>().visible = true;
    let tools = |app: &App| {
        let ctx = app.resources.expect::<EguiContext>().ctx().clone();
        ["space3d_debug_overlay", "space3d_profiler", "space3d_console"].map(|id| {
            ctx.memory(|m| m.area_rect(egui::Id::unique(id)))
                .unwrap_or_else(|| panic!("{id} shown"))
        })
    };
    for size in [(1280, 720), (1920, 1080), (1280, 720)] {
        app.resources
            .expect_mut::<space3d_platform::WindowState>()
            .physical_size = space3d_core::glam::UVec2::new(size.0, size.1);
        app.step_ticks(6);
        let ctx = app.resources.expect::<EguiContext>().ctx().clone();
        let panel = |id: &str| {
            egui::containers::panel::PanelState::load(&ctx, editor_panel_id(id))
                .unwrap_or_else(|| panic!("panel {id} shown"))
                .outer_rect
        };
        let (menu, hierarchy, inspector) = (
            panel("space3d_editor_menu"),
            panel("space3d_editor_hierarchy"),
            panel("space3d_editor_inspector"),
        );
        let screen = ctx.content_rect();
        assert_eq!(screen.size(), egui::vec2(size.0 as f32, size.1 as f32));
        let _ = (menu, hierarchy, inspector);
        let viewport = editor_viewport(&ctx);
        let [overlay, profiler, console] = tools(&app);
        let label =
            format!("{size:?}: viewport {viewport:?}, overlay {overlay:?}, profiler {profiler:?}, console {console:?}");
        for tool in [overlay, profiler, console] {
            assert!(viewport.shrink(5.5).contains_rect(tool), "inside the viewport: {label}");
        }
        assert!(
            overlay.left_top().distance(viewport.left_top() + egui::vec2(6.0, 6.0)) < 1.0,
            "{label}"
        );
        assert!(
            profiler
                .right_top()
                .distance(viewport.right_top() + egui::vec2(-6.0, 6.0))
                < 1.0,
            "{label}"
        );
        assert!(
            console
                .left_bottom()
                .distance(viewport.left_bottom() + egui::vec2(6.0, -6.0))
                < 1.0,
            "{label}"
        );
    }
    // F1 hides the editor UI: the tools take the screen's corners.
    app.resources.expect_mut::<EditorState>().visible = false;
    app.step_ticks(3);
    let screen = app.resources.expect::<EguiContext>().ctx().content_rect();
    let [overlay, profiler, _] = tools(&app);
    assert!(overlay.left_top().distance(egui::pos2(6.0, 6.0)) < 1.0, "{overlay:?}");
    assert!(
        profiler
            .right_top()
            .distance(screen.right_top() + egui::vec2(-6.0, 6.0))
            < 1.0,
        "{profiler:?}"
    );
}

/// Editor, texture editor, model editor and storybook viewer captures, written to
/// `$SPACE3D_EDITOR_SNAPSHOT_DIR` (for reviewing the tools' layout by eye).
#[test]
fn tool_layouts_for_review() {
    let Some(mut app) = headless_editor(1280, 720) else {
        return;
    };
    let cube = entity_named(&app, "Cube").unwrap();
    let child = app.world.spawn((
        Name("Cube child".into()),
        Transform::from_xyz(1.0, 0.0, 0.0),
        space3d_core::Parent(cube),
    ));
    let _ = child;
    app.world.spawn((
        Name("Sun".into()),
        Transform::IDENTITY,
        DirectionalLight {
            color: Vec3::ONE,
            intensity: 2.0,
        },
    ));
    app.resources.expect_mut::<EditorState>().selected = Some(cube);
    app.step_ticks(4);
    let img = render_to_image(&mut app).expect("capture");
    maybe_save("review_editor", &img);

    {
        let tex = app.resources.expect_mut::<TextureEditor>();
        tex.open = true;
        tex.open_image(ImageData::filled(64, 64, [0, 200, 90, 255]));
    }
    app.step_ticks(12);
    let img = render_to_image(&mut app).expect("capture");
    maybe_save("review_texture_editor", &img);
    app.resources.expect_mut::<TextureEditor>().open = false;
    app.resources.expect_mut::<ModelEditor>().open = true;
    app.step_ticks(12);
    let img = render_to_image(&mut app).expect("capture");
    maybe_save("review_model_editor", &img);
    app.resources.expect_mut::<ModelEditor>().open = false;

    // The inspector's graphics sections: camera frame and post-processing (on an inactive camera:
    // the viewport keeps its look), then skybox, environment light and directional shadow.
    let camera = app.world.spawn((
        Name("Post camera".into()),
        Transform::IDENTITY,
        Camera3d {
            active: false,
            ..Camera3d::default()
        },
        CameraFrame::default(),
        PostProcess::default(),
    ));
    app.resources.expect_mut::<EditorState>().selected = Some(camera);
    app.step_ticks(4);
    let img = render_to_image(&mut app).expect("capture");
    maybe_save("review_inspector_post", &img);
    let sky = app
        .resources
        .expect_mut::<RenderAssets>()
        .add_cubemap(CubemapSource::from_equirect_image(ImageData::filled(
            8,
            4,
            [40, 60, 90, 255],
        )));
    let environment = app.world.spawn((
        Name("Environment".into()),
        DirectionalLight::default(),
        DirectionalShadow::default(),
        Skybox::new(sky),
        EnvironmentLight::new(sky),
    ));
    app.resources.expect_mut::<EditorState>().selected = Some(environment);
    app.step_ticks(4);
    let img = render_to_image(&mut app).expect("capture");
    maybe_save("review_inspector_lighting", &img);

    let config = StorybookConfig {
        headless: Some((1280, 720)),
        ..Default::default()
    };
    let mut app = storybook_app(knob_book(), config);
    for _ in 0..400 {
        app.update(Duration::from_millis(16));
        let frames = app
            .resources
            .expect::<StorybookViewer>()
            .view()
            .map_or(0, LiveView::frames);
        if frames >= 2 {
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    let img = render_to_image(&mut app).expect("capture");
    maybe_save("review_storybook", &img);
}
