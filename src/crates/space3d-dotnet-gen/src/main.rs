//! `cargo run -p space3d-dotnet-gen` writes the files; with `--check` it only compares them.

use std::path::Path;
use std::process::ExitCode;

fn main() -> ExitCode {
    let check = std::env::args().any(|arg| arg == "--check");
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut same = true;
    for (path, text) in space3d_dotnet_gen::files() {
        let file = root.join(path);
        let old = std::fs::read_to_string(&file).unwrap_or_default().replace("\r\n", "\n");
        if old == text {
            continue;
        }
        same = false;
        if check {
            eprintln!("{path} is not what space3d-dotnet-wire says; run `cargo run -p space3d-dotnet-gen`");
        } else {
            std::fs::create_dir_all(file.parent().expect("a file has a folder")).expect("make the folder");
            std::fs::write(&file, text).expect("write the file");
            println!("wrote {path}");
        }
    }
    if check && !same {
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    }
}
