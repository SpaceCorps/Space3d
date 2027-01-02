use space3d_prepared::{Prepared, Snapshot};
use std::fs;
use std::sync::atomic::{AtomicUsize, Ordering};

static BUILDS: AtomicUsize = AtomicUsize::new(0);
static SHARED: Prepared<Vec<u32>> = Prepared::new(|| {
    BUILDS.fetch_add(1, Ordering::SeqCst);
    std::thread::yield_now();
    vec![1, 2, 3]
});

#[test]
fn builds_once_and_gives_independent_copies() {
    std::thread::scope(|scope| {
        for i in 0..8 {
            scope.spawn(move || {
                let mut mine = SHARED.fresh();
                mine.push(i);
                assert_eq!(mine.len(), 4);
            });
        }
    });
    assert_eq!(SHARED.get(), &[1, 2, 3]);
    assert_eq!(BUILDS.load(Ordering::SeqCst), 1);
}

#[test]
fn snapshot_is_built_once_until_an_input_changes() {
    let tmp = tempfile::tempdir().unwrap();
    let (dir, assets) = (tmp.path().join("snapshots"), tmp.path().join("assets"));
    fs::create_dir_all(assets.join("sub")).unwrap();
    fs::write(assets.join("sub/level.ron"), "one").unwrap();

    let builds = AtomicUsize::new(0);
    let get = |seed: u8| {
        Snapshot::new("level")
            .dir(&dir)
            .input([seed])
            .input_path(&assets)
            .get_or_build(|| vec![builds.fetch_add(1, Ordering::SeqCst) as u8])
    };
    assert_eq!((get(1), get(1)), (vec![0], vec![0]));
    assert_eq!(get(2), [1], "another seed");
    fs::write(assets.join("sub/level.ron"), "two").unwrap();
    assert_eq!(get(2), [2], "a changed file");
    fs::write(assets.join("new.ron"), "").unwrap();
    assert_eq!(get(2), [3], "a new file");
    assert_eq!(get(2), [3]);
    let kept = fs::read_dir(&dir)
        .unwrap()
        .filter(|e| e.as_ref().unwrap().path().extension().is_some_and(|x| x == "bin"))
        .count();
    assert_eq!(kept, 1, "earlier snapshots of the name are removed");
}

#[test]
fn waiting_askers_load_what_the_first_one_built() {
    let tmp = tempfile::tempdir().unwrap();
    let builds = AtomicUsize::new(0);
    std::thread::scope(|scope| {
        for _ in 0..8 {
            scope.spawn(|| {
                let bytes = Snapshot::new("slow").dir(tmp.path()).get_or_build(|| {
                    builds.fetch_add(1, Ordering::SeqCst);
                    std::thread::sleep(std::time::Duration::from_millis(20));
                    vec![9]
                });
                assert_eq!(bytes, [9]);
            });
        }
    });
    assert_eq!(builds.load(Ordering::SeqCst), 1);
}

/// Run by `processes_share_one_build` in processes of their own; does nothing otherwise.
#[test]
fn child_process() {
    let Some(dir) = std::env::var_os("PREPARED_CHILD_DIR") else {
        return;
    };
    let dir = std::path::PathBuf::from(dir);
    let bytes = Snapshot::new("shared").dir(&dir).get_or_build(|| {
        fs::write(dir.join(format!("built-by-{}", std::process::id())), "").unwrap();
        std::thread::sleep(std::time::Duration::from_millis(100));
        vec![5]
    });
    assert_eq!(bytes, [5]);
}

#[test]
fn processes_share_one_build() {
    let tmp = tempfile::tempdir().unwrap();
    let children: Vec<_> = (0..4)
        .map(|_| {
            std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", "child_process"])
                .env("PREPARED_CHILD_DIR", tmp.path())
                .stdout(std::process::Stdio::null())
                .spawn()
                .unwrap()
        })
        .collect();
    for mut child in children {
        assert!(child.wait().unwrap().success());
    }
    let built = fs::read_dir(tmp.path())
        .unwrap()
        .filter(|e| {
            e.as_ref()
                .unwrap()
                .file_name()
                .to_string_lossy()
                .starts_with("built-by-")
        })
        .count();
    assert_eq!(built, 1);
}

#[test]
#[should_panic(expected = "cannot read input")]
fn a_missing_input_is_not_ignored() {
    Snapshot::new("x").input_path("no/such/file").get_or_build(Vec::new);
}
