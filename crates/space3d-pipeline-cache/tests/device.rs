//! The cache on a real device: what one run compiled the next one finds, and whatever is wrong
//! with the file, there is a cache that works.

use space3d_pipeline_cache::{CacheFile, file, of};
use std::fs;
use std::path::{Path, PathBuf};

/// A device that has pipeline caches. `None`: this machine has none, nothing to test.
fn device() -> Option<(wgpu::Device, wgpu::AdapterInfo)> {
    let found = || {
        if std::env::var_os("SPACE3D_NO_GPU").is_some_and(|v| !v.is_empty() && v != "0") {
            return None;
        }
        let mut desc = wgpu::InstanceDescriptor::new_without_display_handle_from_env();
        desc.backends = wgpu::Backends::VULKAN;
        let adapter = pollster::block_on(wgpu::Instance::new(desc).request_adapter(&Default::default())).ok()?;
        let wanted = wgpu::DeviceDescriptor {
            required_features: wgpu::Features::PIPELINE_CACHE,
            ..Default::default()
        };
        let (device, _) = pollster::block_on(adapter.request_device(&wanted)).ok()?;
        Some((device, adapter.get_info()))
    };
    let found = found();
    if found.is_none() {
        eprintln!("skipping GPU test: no adapter with pipeline caches");
    }
    found
}

/// Compile something with the cache of `device`. (wgpu panics if anything is wrong with it.)
fn compile(device: &wgpu::Device) {
    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: None,
        source: wgpu::ShaderSource::Wgsl(
            "@group(0) @binding(0) var<storage, read_write> v: array<f32>;
             @compute @workgroup_size(64)
             fn main(@builtin(global_invocation_id) id: vec3<u32>) {
                 v[id.x] = sin(v[id.x]) * cos(f32(id.x)) + sqrt(abs(v[id.x]));
             }"
            .into(),
        ),
    });
    let _pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
        label: None,
        layout: None,
        module: &module,
        entry_point: Some("main"),
        compilation_options: Default::default(),
        cache: of(device).as_ref(),
    });
}

/// A run of a program: open the cache, compile, end. Returns the file and how much of it was
/// used.
fn run(folder: &Path) -> Option<(PathBuf, usize)> {
    let (device, card) = device()?;
    let cache = CacheFile::open(&device, &card, folder).expect("the device has caches");
    compile(&device);
    let found = (cache.path().to_owned(), cache.loaded());
    drop(cache);
    assert_eq!(of(&device), None, "a closed cache is not used any more");
    Some(found)
}

#[test]
fn the_next_run_finds_what_the_last_one_compiled() {
    let folder = tempfile::tempdir().unwrap();
    let inner = folder.path().join("made").join("on demand");
    let Some((path, loaded)) = run(&inner) else { return };
    assert_eq!(loaded, 0, "there was no file");
    let (_, loaded) = run(&inner).unwrap();
    assert!(loaded > 0 && loaded < fs::metadata(&path).unwrap().len() as usize);
    let files = fs::read_dir(&inner).unwrap().count();
    assert_eq!(files, 1, "nothing is left of writing it");
}

#[test]
fn a_file_that_does_not_fit_is_thrown_away() {
    let folder = tempfile::tempdir().unwrap();
    let Some((path, _)) = run(folder.path()) else { return };
    let (_, card) = device().unwrap();
    let whole = fs::read(&path).unwrap();
    let data = file::open(&whole, &file::stamp(&card)).expect("the file of this card");

    let mut changed = whole.clone();
    *changed.last_mut().unwrap() ^= 1;
    let other = |change: fn(&mut wgpu::AdapterInfo)| {
        let mut card = card.clone();
        change(&mut card);
        file::seal(&file::stamp(&card), data).unwrap()
    };
    for (what, bytes) in [
        ("empty", Vec::new()),
        ("cut in the header", whole[..20].to_vec()),
        ("cut in half", whole[..whole.len() / 2].to_vec()),
        ("cut at the end", whole[..whole.len() - 1].to_vec()),
        ("changed", changed),
        ("nonsense", vec![0xa5; 100_000]),
        ("of another card", other(|c| c.device ^= 1)),
        ("of another maker", other(|c| c.vendor ^= 1)),
        ("of another driver", other(|c| c.driver_info.push('1'))),
    ] {
        fs::write(&path, bytes).unwrap();
        let (_, loaded) = run(folder.path()).unwrap();
        assert_eq!(loaded, 0, "a file {what}");
        let (_, loaded) = run(folder.path()).unwrap();
        assert!(loaded > 0, "after a file {what} there is a good one again");
    }

    // Should a file ever pass for one of this card that no driver wrote, wgpu makes an empty
    // cache of it.
    let nonsense = vec![0x5a; 4096];
    fs::write(&path, file::seal(&file::stamp(&card), &nonsense).unwrap()).unwrap();
    assert_eq!(run(folder.path()).unwrap().1, nonsense.len());
    let again = fs::read(&path).unwrap();
    assert_ne!(file::open(&again, &file::stamp(&card)).unwrap(), nonsense);
}

#[test]
fn every_device_has_its_own_cache() {
    let folder = tempfile::tempdir().unwrap();
    let Some((a, card)) = device() else { return };
    let (b, _) = device().unwrap();
    assert_eq!(of(&a), None);
    let first = CacheFile::open(&a, &card, folder.path()).unwrap();
    let second = CacheFile::open(&b, &card, folder.path()).unwrap();
    assert!(of(&a).is_some() && of(&a) == of(&a) && of(&a) != of(&b));
    compile(&a);
    assert!(first.save().unwrap(), "something new");
    assert!(!first.save().unwrap(), "nothing new");
    drop(first);
    assert!(of(&a).is_none() && of(&b).is_some());
    drop(second);
    assert_eq!(of(&b), None);
}

/// The file is written by itself, once nothing new was compiled for some seconds.
#[test]
fn the_file_is_written_while_the_program_runs() {
    let folder = tempfile::tempdir().unwrap();
    let Some((device, card)) = device() else { return };
    let mut cache = CacheFile::open(&device, &card, folder.path()).unwrap();
    compile(&device);
    let start = std::time::Instant::now();
    while !cache.path().exists() {
        assert!(start.elapsed().as_secs() < 60, "it was never written");
        cache.tick(false);
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert!(start.elapsed().as_secs() >= 3, "it did not wait for more");
}
