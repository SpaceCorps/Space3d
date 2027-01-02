//! Prepare a test fixture once, then let every test run in it.
//!
//! * [`Prepared`] builds a value once per process. Tests read it ([`Prepared::get`]) or take a copy
//!   of their own ([`Prepared::fresh`]).
//! * [`Snapshot`] keeps the bytes of a built fixture on disk, for runners that start one process per
//!   test (cargo-nextest) and across runs. One process builds under a file lock, the others load.
//!
//! The crate has no dependencies, so tests of pure game logic can use it without the renderer.
//! `space3d test guide` explains the pattern and the usual mistakes.
//!
//! ```
//! use space3d_prepared::{Prepared, Snapshot};
//!
//! static LEVEL: Prepared<Vec<u8>> = Prepared::new(|| {
//!     Snapshot::new("level").get_or_build(|| vec![7; 1024]) // the slow step
//! });
//!
//! let mut mine = LEVEL.fresh();
//! mine[0] = 1;
//! assert_eq!(LEVEL.get()[0], 7);
//! ```
//!
//! # When a snapshot is built again
//! Its key holds the path, size and modification time of the running test program, so a rebuild
//! after any code change makes a new key. It does **not** see files or environment variables that
//! the builder reads at run time: name them with [`Snapshot::input_path`] and [`Snapshot::input`].
//! Where the program cannot be inspected (the web), nothing is kept and the builder runs.

use std::collections::hash_map::DefaultHasher;
use std::fs::{self, File};
use std::hash::Hasher;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::UNIX_EPOCH;

/// Environment variable: the folder snapshots are kept in. By default `space3d-prepared` beside the
/// `deps` folder of the test program, so `cargo clean` removes them.
pub const ENV_DIR: &str = "SPACE3D_PREPARED_DIR";

/// A fixture that is built once per process, on first use. Meant for a `static`.
///
/// `T` has to be `Send + Sync`. Keep data here (a generated level, parsed content, a settled
/// simulation) and build what cannot be shared, such as an app, from it in each test.
pub struct Prepared<T> {
    value: OnceLock<T>,
    build: fn() -> T,
}

impl<T> Prepared<T> {
    /// A fixture that `build` makes when a test first asks for it.
    pub const fn new(build: fn() -> T) -> Self {
        Self {
            value: OnceLock::new(),
            build,
        }
    }

    /// The shared fixture, read only. Tests that arrive while it is built wait for it.
    pub fn get(&self) -> &T {
        self.value.get_or_init(self.build)
    }

    /// A copy for one test to change as it likes.
    pub fn fresh(&self) -> T
    where
        T: Clone,
    {
        self.get().clone()
    }
}

/// The bytes of a fixture, kept on disk. Writing and reading them is the caller's job.
#[derive(Clone, Debug)]
pub struct Snapshot {
    name: String,
    inputs: Vec<Vec<u8>>,
    paths: Vec<PathBuf>,
    dir: Option<PathBuf>,
}

impl Snapshot {
    /// A snapshot called `name` (letters, digits, `-` and `_`; anything else becomes `_`).
    pub fn new(name: &str) -> Self {
        let safe = |c: char| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        };
        Self {
            name: name.chars().map(safe).collect(),
            inputs: Vec::new(),
            paths: Vec::new(),
            dir: None,
        }
    }

    /// Something the result depends on, such as a seed or an environment variable.
    pub fn input(mut self, bytes: impl AsRef<[u8]>) -> Self {
        self.inputs.push(bytes.as_ref().to_vec());
        self
    }

    /// A file or folder the builder reads. Names and contents of everything in it count.
    pub fn input_path(mut self, path: impl AsRef<Path>) -> Self {
        self.paths.push(path.as_ref().to_path_buf());
        self
    }

    /// Keep the snapshot in `dir`.
    pub fn dir(mut self, dir: impl Into<PathBuf>) -> Self {
        self.dir = Some(dir.into());
        self
    }

    /// The kept bytes, or else what `build` returns, which is then kept. Of several processes that
    /// ask at once, one builds and the others wait for it.
    ///
    /// A folder that cannot be written only costs the time: `build` runs and nothing is kept.
    ///
    /// # Panics
    /// When a path named with [`input_path`](Self::input_path) cannot be read.
    pub fn get_or_build(&self, build: impl FnOnce() -> Vec<u8>) -> Vec<u8> {
        let mut key = DefaultHasher::new();
        for input in &self.inputs {
            hash_bytes(&mut key, input);
        }
        for path in &self.paths {
            if let Err(e) = hash_path(&mut key, path) {
                panic!("snapshot {}: cannot read input {}: {e}", self.name, path.display());
            }
        }
        let Some((program, exe)) = program(&mut key) else {
            return build();
        };
        let Some(dir) = self
            .dir
            .clone()
            .or_else(|| std::env::var_os(ENV_DIR).map(PathBuf::from))
            .or_else(|| default_dir(&exe))
        else {
            return build();
        };
        let prefix = format!("{program}.{}.", self.name);
        let file = dir.join(format!("{prefix}{:016x}.bin", key.finish()));
        if let Ok(bytes) = fs::read(&file) {
            return bytes;
        }
        // Held until this function returns; the system frees it if the process dies.
        let Ok(_lock) = lock(&dir, &prefix) else {
            return build();
        };
        if let Ok(bytes) = fs::read(&file) {
            return bytes;
        }
        let bytes = build();
        // Renamed into place, so nobody reads half a file. Only the holder of the lock writes.
        let part = dir.join(format!("{prefix}part"));
        if fs::write(&part, &bytes).and_then(|()| fs::rename(&part, &file)).is_ok() {
            remove_others(&dir, &prefix, &file);
        }
        bytes
    }
}

fn hash_bytes(key: &mut DefaultHasher, bytes: &[u8]) {
    key.write_usize(bytes.len());
    key.write(bytes);
}

fn hash_path(key: &mut DefaultHasher, path: &Path) -> io::Result<()> {
    if fs::metadata(path)?.is_dir() {
        let mut entries = fs::read_dir(path)?
            .map(|entry| entry.map(|e| e.file_name()))
            .collect::<io::Result<Vec<_>>>()?;
        entries.sort();
        key.write_usize(entries.len());
        for name in entries {
            hash_bytes(key, name.as_encoded_bytes());
            hash_path(key, &path.join(&name))?;
        }
    } else {
        hash_bytes(key, &fs::read(path)?);
    }
    Ok(())
}

/// Adds the running program to the key. Returns its name and path.
fn program(key: &mut DefaultHasher) -> Option<(String, PathBuf)> {
    let exe = std::env::current_exe().ok()?;
    let meta = fs::metadata(&exe).ok()?;
    let changed = meta.modified().ok()?.duration_since(UNIX_EPOCH).ok()?;
    hash_bytes(key, exe.as_os_str().as_encoded_bytes());
    key.write_u64(meta.len());
    key.write_u128(changed.as_nanos());
    Some((exe.file_stem()?.to_string_lossy().into_owned(), exe))
}

fn default_dir(exe: &Path) -> Option<PathBuf> {
    let mut dir = exe.parent()?;
    if dir.ends_with("deps") {
        dir = dir.parent()?;
    }
    Some(dir.join("space3d-prepared"))
}

fn lock(dir: &Path, prefix: &str) -> io::Result<File> {
    fs::create_dir_all(dir)?;
    let file = File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(dir.join(format!("{prefix}lock")))?;
    file.lock()?;
    Ok(file)
}

/// Snapshots of this name that an earlier build of this program left.
fn remove_others(dir: &Path, prefix: &str, keep: &Path) {
    let Ok(entries) = fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if name.starts_with(prefix) && name.ends_with(".bin") && entry.path() != keep {
            // A leftover only takes room.
            let _ = fs::remove_file(entry.path());
        }
    }
}
