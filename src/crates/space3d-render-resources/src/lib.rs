//! Internal device resources and render-node contracts. The user-facing API
//! is re-exported by space3d-render. This layer has no frame driver.

// Only the frame driver creates these records. Keep them non-exhaustive for
// users while giving the backend named fields for initialization. The Init
// types stay internal to the engine and are not re-exported by the facade.
#[doc(hidden)]
#[macro_export]
macro_rules! frame_record {
    (
        $(#[$attr:meta])*
        pub struct $record:ident $(<$lt:lifetime>)? => $init:ident {
            $( $(#[$doc:meta])* $vis:vis $field:ident: $ty:ty, )*
        }
    ) => {
        $(#[$attr])*
        pub struct $record $(<$lt>)? {
            $( $(#[$doc])* $vis $field: $ty, )*
        }

        #[doc(hidden)]
        pub struct $init $(<$lt>)? {
            $( pub $field: $ty, )*
        }

        impl $(<$lt>)? From<$init $(<$lt>)?> for $record $(<$lt>)? {
            fn from(init: $init $(<$lt>)?) -> Self {
                Self { $( $field: init.$field, )* }
            }
        }
    };
}

pub mod assets;
pub mod caps;
pub mod cubemap;
pub mod node;
pub mod output;
pub mod rt;
pub mod texture;

use space3d_gpu::{gpu, timing};
use space3d_render_data::{components, handles, material, shader};
use space3d_render_geometry::arena;
use space3d_render_math::culling;
use space3d_render_pipeline::pipeline;
use space3d_render_settings::{settings, stats};
