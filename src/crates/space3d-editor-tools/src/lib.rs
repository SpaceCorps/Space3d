//! Editor panels shared by the standalone editor and embedded tools.
//!
//! The host owns the selection, scene and preview renderer. The panels keep
//! their own editing state, so tests can run them without a window.
//!
//! ```
//! use space3d_editor_tools::texture_editor::TextureEditor;
//!
//! let mut editor = TextureEditor::default();
//! editor.new_image(16, 16);
//! editor.apply("red pixel", |img| img.set(0, 0, [255, 0, 0, 255]));
//! assert_eq!(editor.image().unwrap().get(0, 0), [255, 0, 0, 255]);
//! assert!(editor.undo());
//! ```
#![warn(missing_docs)]

pub mod asset_browser;
pub mod files;
pub mod project;
pub mod texture_editor;
pub mod widgets;
