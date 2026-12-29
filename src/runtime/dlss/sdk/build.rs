use std::{env, path::PathBuf};

fn main() {
    println!("cargo:rerun-if-env-changed=SPACE3D_SDK");
    let sdk = PathBuf::from(env::var_os("SPACE3D_SDK").expect("Use the installer with an extracted runtime SDK"));
    println!("cargo:rerun-if-changed={}", sdk.join("manifest.json").display());
    for (kind, dir) in [
        ("crate", "bin"),
        ("dependency", "bin"),
        ("dependency", "deps"),
        ("native", "native"),
    ] {
        println!("cargo:rustc-link-search={kind}={}", sdk.join(dir).display());
    }
}
