#![warn(missing_docs)]
//! Space3d renderer: a wgpu 31 forward renderer built around instancing and minimal
//! CPU→GPU traffic. Works windowed (via `space3d-platform`) and **headless** (tests,
//! storybook, CI screenshots). See `ARCHITECTURE.md` for the full data-flow description.
//!
//! * **ECS path** — entities with [`Mesh3d`] + [`Material`] + `GlobalTransform` are batched
//!   automatically: one instanced draw per (pipeline, material, mesh), sorted to minimize
//!   state changes.
//! * **Explicit path** — [`InstancedMesh`] + user-owned [`InstanceBuffer<T>`] of custom
//!   [`InstanceData`] for 100k–1M+ instances with dirty-range uploads.
//! * **GPU-driven culling** — compute-shader frustum culling writing indirect args, drawn with
//!   `multi_draw_indexed_indirect[_count]` where supported; CPU culling + direct draws on
//!   WebGL2/downlevel ([`DrawPath`]).
//! * **Custom shaders** — [`CustomShader`] WGSL hooks per [`Material`], with access to custom
//!   per-instance attributes ([`InstanceSemantic::Custom`]).
//! * **Headless capture** — [`Renderer::capture`] / [`render_to_image`].
//! * **Overlays** — [`RenderOverlay`]s registered in [`RenderOverlays`] draw after the 3D scene
//!   into the final target (window surface or capture target), e.g. the egui UI — or, with
//!   [`OverlayStage::HdrScene`], into the HDR scene color before post.
//! * **Render nodes** — [`RenderNode`]s registered in [`RenderNodes`] draw into the frame's own
//!   passes per phase (Opaque, Skybox, Transparent, Distortion), optionally reading scene depth.
//!
//! ```no_run
//! use space3d_core::prelude::*;
//! use space3d_render::*;
//! let mut app = App::new();
//! app.add_plugin(RenderPlugin::headless(256, 256));
//! let mesh = app.resources.expect_mut::<RenderAssets>().add_mesh(MeshData::cube(1.0));
//! app.world.spawn((Transform::default(), Mesh3d(mesh), Material::srgb(0.8, 0.2, 0.2)));
//! app.world.spawn((Transform::from_xyz(0.0, 0.0, 3.0), Camera3d::default()));
//! let image = render_to_image(&mut app).expect("GPU available");
//! assert_eq!((image.width, image.height), (256, 256));
//! ```

// Keep the GPU backend and CPU mesh processing as sibling dependencies.
// An edit to either implementation only invalidates this small re-export layer.
pub use space3d_render_backend::*;

pub mod lod {
    //! Levels of detail: simpler meshes for objects that are small on screen.
    //!
    //! A crowd of models a few dozen pixels tall costs the GPU their full triangle count, in the
    //! scene pass and again in every shadow map. [`simplify`] makes a coarser mesh from a detailed
    //! one, [`MeshLod`] lists an entity's meshes from the most detailed down, and the renderer
    //! picks one each frame from the size of the entity's bounding sphere on screen
    //! ([`LodSettings`]): the largest it has in any active camera, so a model shown close up in a
    //! preview keeps its detail while the same model far away in the world does not.
    //!
    //! ```ignore
    //! let (coarse, extras) = lod::simplify_to(&data, &extras, 0.25);
    //! let low = assets.add_mesh_with(coarse, extras);
    //! world.spawn((Transform::default(), Mesh3d(full), material, MeshLod::new(radius, &[full, low])));
    //! ```
    //!
    //! A level can also be no mesh at all ([`MeshLod::from_levels`]): a model of many parts then
    //! draws one merged mesh far away, on one entity, while its parts draw nothing.

    pub use space3d_mesh_lod::{EdgeCollapse, simplify, simplify_edges, simplify_edges_steps, simplify_to};
    pub use space3d_render_backend::lod::*;
}
