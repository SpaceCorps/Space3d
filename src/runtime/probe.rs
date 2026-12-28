//! Minimal Rust extension. Build with the matching compiler and the packaged metadata.
use space3d::prelude::*;

fn main() {
    assert_eq!(space3d::s3d_abi_version(), 1 << 16);
    let mut app = App::new();
    app.step_ticks(1);
    println!("Space3D ABI 1, layout {:016x}", space3d::s3d_hash());
}
