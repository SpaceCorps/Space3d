//! Editor view controls shared by the interactive editor and its host.
//! Install [EditorViewportPlugin] to use the camera independently of the editor panels.

use space3d_core::{App, Plugin};

pub mod camera;
pub mod picking;
pub mod viewport;

/// Keeps primary game cameras out of the editor render and restores them afterwards.
pub struct EditorViewportPlugin;

impl Plugin for EditorViewportPlugin {
    fn build(&self, app: &mut App) {
        camera::add_editor_camera(app);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use camera::EditorCamera;
    use space3d_core::{Stage, Transform};
    use space3d_render::Camera3d;

    #[test]
    fn only_enabled_primary_cameras_are_restored_after_an_editor_frame() {
        let mut app = App::new();
        app.add_plugin(EditorViewportPlugin);
        let active = app.world.spawn((Transform::IDENTITY, Camera3d::default()));
        let inactive = app.world.spawn((
            Transform::IDENTITY,
            Camera3d {
                active: false,
                ..Default::default()
            },
        ));
        app.resources.expect_mut::<EditorCamera>().enabled = true;
        app.run_stage(Stage::PostUpdate);
        let editor = app.resources.expect::<EditorCamera>().entity().unwrap();
        let enabled = |app: &App, entity| app.world.get::<&Camera3d>(entity).unwrap().active;
        assert!(enabled(&app, editor));
        assert!(!enabled(&app, active));
        assert!(!enabled(&app, inactive));
        app.run_stage(Stage::Last);
        assert!(enabled(&app, active));
        assert!(!enabled(&app, inactive));
        app.resources.expect_mut::<EditorCamera>().enabled = false;
        app.run_stage(Stage::PostUpdate);
        assert!(!enabled(&app, editor));
        assert!(enabled(&app, active));
    }
}
