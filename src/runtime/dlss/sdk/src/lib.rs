extern crate space3d as runtime;
pub use runtime::*;
const _: &[u8] = include_bytes!(concat!(env!("SPACE3D_SDK"), "/manifest.json"));
