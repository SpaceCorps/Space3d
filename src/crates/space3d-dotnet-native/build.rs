//! An Android library says its own name (`DT_SONAME`): Android expects it of every library that an app brings,
//! and rustc does not write it. Nothing for the other systems.

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    if std::env::var("CARGO_CFG_TARGET_OS").is_ok_and(|os| os == "android") {
        println!("cargo:rustc-cdylib-link-arg=-Wl,-soname,libspace3d_dotnet_native.so");
    }
}
