//! Project settings ([`ProjectSettings`], saved to `project.ron`) and their panel.

use serde::{Deserialize, Serialize};

/// Settings of the edited project (resource; the editor loads and saves it as RON).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ProjectSettings {
    /// Project name (window title of the game).
    pub name: String,
    /// Fixed simulation rate in Hz (`TickRate`).
    pub tick_hz: f64,
    /// Scene the game opens first.
    pub startup_scene: String,
    /// Folder the asset browser shows. Models and pictures get into a scene only from the assets
    /// folder of the game (the root of its `AssetsPlugin`), or from a folder in it.
    pub asset_dir: String,
    /// Window size of the game.
    pub window_size: (u32, u32),
    /// Vertical sync.
    pub vsync: bool,
}

impl Default for ProjectSettings {
    fn default() -> Self {
        Self {
            name: "Space3d project".into(),
            tick_hz: 60.0,
            startup_scene: "scene.ron".into(),
            asset_dir: "assets".into(),
            window_size: (1280, 720),
            vsync: true,
        }
    }
}

impl ProjectSettings {
    /// Serialize as pretty RON.
    pub fn to_ron(&self) -> Result<String, String> {
        ron::ser::to_string_pretty(self, ron::ser::PrettyConfig::default()).map_err(|e| e.to_string())
    }

    /// Parse RON (missing fields take their defaults).
    pub fn from_ron(text: &str) -> Result<Self, String> {
        ron::from_str(text).map_err(|e| e.to_string())
    }

    /// A usable copy: tick rate in 1..=1000 Hz, non-empty paths.
    pub fn sanitized(mut self) -> Self {
        if !self.tick_hz.is_finite() || self.tick_hz < 1.0 {
            self.tick_hz = 1.0;
        }
        self.tick_hz = self.tick_hz.min(1000.0);
        if self.asset_dir.trim().is_empty() {
            self.asset_dir = ".".into();
        }
        self.window_size = (self.window_size.0.max(64), self.window_size.1.max(64));
        self
    }
}

/// What the project panel asked for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProjectAction {
    /// Save the current settings.
    Save,
    /// Replace the settings with their saved values.
    Reload,
    /// A setting changed (apply the tick rate).
    Changed,
}

/// Draw the project settings editor.
pub fn project_ui(ui: &mut egui::Ui, s: &mut ProjectSettings, path: &mut String) -> Option<ProjectAction> {
    use crate::widgets::property;
    let mut action = None;
    let mut changed = false;
    property(ui, "Name", |ui| {
        changed |= ui.text_edit_singleline(&mut s.name).changed();
    });
    property(ui, "Tick rate", |ui| {
        changed |= ui
            .add(egui::DragValue::new(&mut s.tick_hz).range(1.0..=1000.0).suffix(" Hz"))
            .changed();
    });
    property(ui, "Startup scene", |ui| {
        changed |= ui.text_edit_singleline(&mut s.startup_scene).changed();
    });
    property(ui, "Asset folder", |ui| {
        changed |= ui.text_edit_singleline(&mut s.asset_dir).changed();
    });
    property(ui, "Window", |ui| {
        ui.horizontal(|ui| {
            changed |= ui
                .add(egui::DragValue::new(&mut s.window_size.0).range(64..=8192))
                .changed();
            ui.label("x");
            changed |= ui
                .add(egui::DragValue::new(&mut s.window_size.1).range(64..=8192))
                .changed();
        });
    });
    property(ui, "VSync", |ui| {
        changed |= ui.checkbox(&mut s.vsync, "").changed();
    });
    ui.separator();
    property(ui, "File", |ui| {
        ui.text_edit_singleline(path);
    });
    ui.horizontal(|ui| {
        if ui.button("Save").clicked() {
            action = Some(ProjectAction::Save);
        }
        if ui.button("Reload").clicked() {
            action = Some(ProjectAction::Reload);
        }
    });
    if changed && action.is_none() {
        action = Some(ProjectAction::Changed);
    }
    action
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_and_defaults() {
        let s = ProjectSettings {
            name: "Demo".into(),
            tick_hz: 30.0,
            ..Default::default()
        };
        let text = s.to_ron().unwrap();
        assert_eq!(ProjectSettings::from_ron(&text).unwrap(), s);
        // Missing fields take defaults.
        let partial = ProjectSettings::from_ron("(name: \"X\")").unwrap();
        assert_eq!(partial.name, "X");
        assert_eq!(partial.tick_hz, 60.0);
        let bad = ProjectSettings {
            tick_hz: f64::NAN,
            asset_dir: " ".into(),
            ..Default::default()
        }
        .sanitized();
        assert_eq!((bad.tick_hz, bad.asset_dir.as_str()), (1.0, "."));
    }
}
