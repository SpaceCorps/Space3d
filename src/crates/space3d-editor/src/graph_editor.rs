//! Dock integration for the visual script editor.

use egui::{Key, Modifiers};
use space3d_graph::NodeRegistry;
pub use space3d_graph_editor::{GraphEditor, GraphView, pin_color};

/// Adds the [`GraphEditor`] to the editor as a dock tab (an [`crate::EditorPanel`], id
/// [`GraphEditor::PANEL_ID`], bottom dock; Window menu or F6). It edits the script of the
/// selected entity (or the first entity with one).
#[derive(Clone, Copy, Debug, Default)]
pub struct GraphEditorPlugin;

impl space3d_core::Plugin for GraphEditorPlugin {
    fn build(&self, app: &mut space3d_core::App) {
        use crate::EditorAppExt;
        if !app.resources.contains::<NodeRegistry>() {
            app.insert_resource(NodeRegistry::with_builtins());
        }
        app.add_editor_panel(GraphEditor::default());
    }
}

impl crate::EditorPanel for GraphEditor {
    fn id(&self) -> &str {
        Self::PANEL_ID
    }

    fn title(&self) -> String {
        GraphEditor::title(self)
    }

    fn ui(&mut self, ui: &mut egui::Ui, cx: &mut crate::PanelCtx) {
        if self.edit(ui, cx.world, cx.resources, cx.selection.primary()) {
            cx.history.touch();
        }
    }

    fn shortcut(&self) -> Option<egui::KeyboardShortcut> {
        Some(egui::KeyboardShortcut::new(Modifiers::NONE, Key::F6))
    }
}
