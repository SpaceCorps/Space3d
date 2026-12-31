use super::*;

/// A device limited to 1 MiB buffers (skips without an adapter).
fn small_device() -> Option<wgpu::Device> {
    if crate::gpu_disabled_by_env() {
        return None;
    }
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle_from_env());
    let adapter = pollster::block_on(instance.request_adapter(&Default::default())).ok()?;
    let limits = wgpu::Limits {
        max_buffer_size: 1 << 20,
        ..adapter.limits()
    };
    let (device, _queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        required_limits: limits,
        ..Default::default()
    }))
    .ok()?;
    Some(device)
}

fn device_queue() -> Option<(wgpu::Device, wgpu::Queue)> {
    if crate::gpu_disabled_by_env() {
        return None;
    }
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle_from_env());
    let adapter = pollster::block_on(instance.request_adapter(&Default::default())).ok()?;
    pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        required_limits: adapter.limits(),
        ..Default::default()
    }))
    .ok()
}

/// The parallel gather write matches the serial one: same shadow, same dirty ranges while
/// changes are sparse (≤ 4 runs per chunk), and dirty ranges that still cover every
/// changed element when they are dense.
#[test]
fn parallel_gather_writes_match_serial_writes() {
    let n = 100_000usize;
    let mut seed = 7u64;
    let mut rand = move || {
        seed = seed
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (seed >> 33) as usize
    };
    let order: Vec<u32> = (0..n as u32).rev().collect();
    let mut items: Vec<[f32; 4]> = (0..n).map(|i| [i as f32; 4]).collect();
    let usage = wgpu::BufferUsages::VERTEX;
    let (mut serial, mut parallel) = (TrackedBuffer::new("s", usage), TrackedBuffer::new("p", usage));
    let mut r = 0;
    for changes in [0usize, 10, 40, 3000, 60_000] {
        for _ in 0..changes {
            items[rand() % n][1] += 1.0;
        }
        serial.dirty.clear();
        parallel.dirty.clear();
        serial.begin();
        parallel.begin();
        serial.write_all(0, n, order.iter().map(|&i| &items[i as usize]), &mut r);
        parallel.write_gather(0, &order, &items, &mut r);
        assert_eq!(serial.shadow, parallel.shadow, "{changes} changes");
        assert_eq!(serial.len(), parallel.len());
        if changes <= 40 {
            assert_eq!(serial.pending(), parallel.pending(), "{changes} sparse changes");
        } else {
            let covered = |ranges: &[Range<usize>], x: usize| ranges.iter().any(|q| q.contains(&x));
            for q in serial.pending() {
                assert!(covered(parallel.pending(), q.start) && covered(parallel.pending(), q.end - 1));
            }
        }
    }
}

/// The rayon split of large staging copies (disjoint chunks, a shorter last one) writes
/// every byte to its own offset; checked without a GPU through `WriteOnly::from_mut`.
#[test]
fn parallel_staging_copies_are_exact() {
    for len in [
        PARALLEL_COPY_THRESHOLD - 4,
        PARALLEL_COPY_THRESHOLD,
        3_200_000,
        (5 << 20) + 12,
    ] {
        let src: Vec<u8> = (0..len).map(|i| (i * 7 + i / 4093) as u8).collect();
        let mut dst = vec![0u8; len];
        copy_in_parallel(wgpu::WriteOnly::from_mut(&mut dst[..]), &src);
        let first_bad = dst.iter().zip(&src).position(|(a, b)| a != b);
        assert_eq!(first_bad, None, "len {len}");
    }
}

/// One "frame": the given writes into `target`, submit, recycle, wait for the GPU.
fn frame(device: &wgpu::Device, queue: &wgpu::Queue, up: &mut Uploader, target: &wgpu::Buffer, writes: &[&[u8]]) {
    let mut encoder = device.create_command_encoder(&Default::default());
    let mut offset = 0;
    for w in writes {
        up.write(&mut encoder, target, offset, w);
        offset += w.len() as u64;
    }
    up.finish();
    queue.submit([encoder.finish()]);
    up.recall();
    device.poll(wgpu::PollType::wait_indefinitely()).expect("poll");
}

/// Regression: `StagingBelt` never frees a chunk and creates a new one of exactly the
/// request size whenever a write is larger than every chunk it has, so an upload that grows
/// a little each frame (a growing particle `Stream` buffer, a reallocated ECS buffer)
/// leaked one ever-larger mapped chunk per frame. Every chunk now has the same size, large
/// writes are split, and the ring stays proportional to one frame's traffic.
#[test]
fn growing_uploads_do_not_accumulate_staging_memory() {
    let Some((device, queue)) = device_queue() else { return };
    let mut up = Uploader::new(&device);
    let max = 4 * STAGING_CHUNK as usize;
    let target = device.create_buffer(&wgpu::BufferDescriptor {
        label: None,
        size: max as u64 + 256,
        usage: wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let data = vec![7u8; max];
    let mut peak = 0;
    for i in 0..64 {
        let n = (STAGING_CHUNK as usize + (64 << 10) + i * (192 << 10)).min(max);
        frame(&device, &queue, &mut up, &target, &[&[1u8; 256], &data[..n]]);
        peak = peak.max(up.resident_chunks());
    }
    // A frame needs at most 5 chunks; frames in flight, spares for the next frame and
    // one-frame latency of the returns fit well within 16. The belt reached 64+.
    assert!(peak <= 16, "resident staging chunks: {peak}");
}

/// Regression (review): with several frames queued on the GPU, each frame's chunk is still
/// in flight when the next frame allocates. Trimming idle chunks to twice the per-frame peak
/// dropped the returning ones, so a still HDR scene (16 bytes of post seeds per frame)
/// created and dropped a 4 MiB chunk every few frames (0.5–1 ms of CPU each). The ring now
/// keeps what the recent in-flight depth needs: nothing is created in the steady state.
#[test]
fn queued_frames_do_not_churn_staging_chunks() {
    let Some((device, queue)) = device_queue() else { return };
    let mut up = Uploader::new(&device);
    let target = device.create_buffer(&wgpu::BufferDescriptor {
        label: None,
        size: 256,
        usage: wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    // The GPU is waited for only every `pace`th frame: up to `pace` frames (chunks) in
    // flight.
    let run = |up: &mut Uploader, frames: u32, pace: u32| {
        for i in 0..frames {
            let mut encoder = device.create_command_encoder(&Default::default());
            up.write(&mut encoder, &target, 0, &[7u8; 16]);
            up.finish();
            queue.submit([encoder.finish()]);
            up.recall();
            if i % pace == pace - 1 {
                device.poll(wgpu::PollType::wait_indefinitely()).expect("poll");
            }
        }
    };
    // The ring grows to the queue's depth (at most 7 chunks: a wait every 6th frame
    // returns them all; exactly when it gets there depends on the GPU's timing) and then
    // creates nothing, across depth windows (512 frames) while the depth recurs. Trimming
    // the in-flight chunks away created one every few frames: hundreds here.
    run(&mut up, 1260, 6);
    let created = up.chunks_created();
    assert!(
        created <= 8,
        "{created} chunks created in 1260 frames of a 6-deep queue"
    );
    assert!(up.resident_chunks() <= 8, "{}", up.resident_chunks());
    // A one-off stall (up to 40 frames unwaited: the ring grows to however far the GPU fell
    // behind); once frames are paced again its chunks are released within two depth
    // windows.
    run(&mut up, 40, 40);
    let grown = up.resident_chunks();
    run(&mut up, 2 * DEPTH_WINDOW + 8, 1);
    let kept = up.resident_chunks();
    assert!(kept <= 2, "{kept} of {grown} chunks kept after the stall");
}

/// A one-off burst (e.g. a big asset upload) is released once it is no longer the recent
/// peak.
#[test]
fn idle_staging_chunks_are_released_after_a_burst() {
    let Some((device, queue)) = device_queue() else { return };
    let mut up = Uploader::new(&device);
    let big = vec![3u8; 10 * STAGING_CHUNK as usize];
    let target = device.create_buffer(&wgpu::BufferDescriptor {
        label: None,
        size: big.len() as u64,
        usage: wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    frame(&device, &queue, &mut up, &target, &[&big]);
    assert!(up.resident_chunks() >= 10);
    for _ in 0..2 * TRIM_WINDOW + 2 {
        frame(&device, &queue, &mut up, &target, &[&[1u8; 64]]);
    }
    assert!(up.resident_chunks() <= 3, "{}", up.resident_chunks());
}

/// Writes split across chunks land intact and in order, and so do concatenated parts
/// (of any length, empty ones included) that straddle chunk boundaries.
#[test]
fn split_writes_arrive_intact() {
    let Some((device, queue)) = device_queue() else { return };
    let mut up = Uploader::new(&device);
    let n = 2 * STAGING_CHUNK as usize + 1036;
    let data: Vec<u8> = (0..n).map(|i| (i * 7 + i / 4096) as u8).collect();
    let size = 2 * (n as u64 + 8);
    let target = device.create_buffer(&wgpu::BufferDescriptor {
        label: None,
        size,
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::COPY_SRC,
        mapped_at_creation: false,
    });
    let readback = device.create_buffer(&wgpu::BufferDescriptor {
        label: None,
        size,
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut encoder = device.create_command_encoder(&Default::default());
    up.write(&mut encoder, &target, 0, &[9u8; 8]);
    up.write(&mut encoder, &target, 8, &data);
    let k = STAGING_CHUNK as usize + 501;
    let parts: [&[u8]; 5] = [&[5u8; 8], &data[..101], &[], &data[101..k], &data[k..]];
    up.write_parts(&mut encoder, &target, n as u64 + 8, n + 8, parts);
    encoder.copy_buffer_to_buffer(&target, 0, &readback, 0, size);
    up.finish();
    queue.submit([encoder.finish()]);
    up.recall();
    readback.slice(..).map_async(wgpu::MapMode::Read, |r| r.expect("map"));
    device.poll(wgpu::PollType::wait_indefinitely()).expect("poll");
    let view = readback.slice(..).get_mapped_range().expect("mapped");
    assert_eq!(&view[..8], &[9u8; 8]);
    assert!(view[8..n + 8] == data[..], "split upload corrupted");
    assert_eq!(&view[n + 8..n + 16], &[5u8; 8]);
    assert!(view[n + 16..] == data[..], "concatenated upload corrupted");
    assert_eq!(up.bytes, size);
}

#[test]
fn needed_flush_keeps_the_rest_pending() {
    let Some((device, queue)) = device_queue() else { return };
    let mut up = Uploader::new(&device);
    let mut t = TrackedBuffer::new("test", wgpu::BufferUsages::VERTEX);
    let mut r = 0;
    t.begin();
    t.write_all(0, 8, [[1u32; 16]; 8].iter(), &mut r);
    let mut encoder = device.create_command_encoder(&Default::default());
    assert_eq!(
        t.flush(&device, &mut encoder, &mut up),
        8 * 64,
        "first flush uploads all"
    );
    // Change elements 1, 2 and 6: two runs, one dirty range each.
    t.begin();
    let mut v = [[1u32; 16]; 8];
    v[1][0] = 2;
    v[2][3] = 2;
    v[6][15] = 2;
    t.write_all(0, 8, v.iter(), &mut r);
    assert_eq!(t.pending(), &[64..192, 384..448]);
    // Only element 2's range is needed now: 64 bytes go up, the rest stays pending.
    let n = t.flush_needed(&device, &mut encoder, &mut up, &[128..256]);
    assert_eq!(n, 64);
    assert_eq!(t.pending(), &[64..128, 384..448]);
    assert_eq!(t.flush(&device, &mut encoder, &mut up), 128);
    assert!(t.pending().is_empty());
    up.finish();
    queue.submit([encoder.finish()]);
    up.recall();
    assert_eq!(r, 1, "one shadow allocation");
}

/// Regression: 1.5x growth ignored `max_buffer_size`, so a buffer whose contents fit the
/// limit could still request more and fail validation (a panic by default).
#[test]
fn growth_is_clamped_to_max_buffer_size() {
    let Some(device) = small_device() else { return };
    let mut up = Uploader::new(&device);
    let mut b = GrowBuffer::new("test", wgpu::BufferUsages::VERTEX);
    assert!(b.ensure(&device, 700_000, false, &mut up));
    assert!(b.ensure(&device, 800_000, false, &mut up));
    assert_eq!(b.capacity(), 1 << 20, "1.5x would be 1.05 MB");
    assert!(!b.ensure(&device, 1 << 20, false, &mut up));
}

/// A paced renderer can need all its staging buffers again after a shallow queue.
/// Keep existing ones while small uploads continue, then release them when idle.
#[test]
fn staging_reserve_reuses_existing_chunks_only_while_active() {
    let Some((device, queue)) = device_queue() else { return };
    let mut up = Uploader::new(&device);
    let big = vec![3u8; 5 * STAGING_CHUNK as usize];
    let target = device.create_buffer(&wgpu::BufferDescriptor {
        label: None,
        size: big.len() as u64,
        usage: wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let upload = |up: &mut Uploader, data: &[u8]| {
        let mut encoder = device.create_command_encoder(&Default::default());
        up.write(&mut encoder, &target, 0, data);
        up.finish();
        queue.submit([encoder.finish()]);
        up.recall_with_reserve(4);
        device.poll(wgpu::PollType::wait_indefinitely()).expect("poll");
    };
    upload(&mut up, &big[..16]);
    assert_eq!(up.chunks_created(), 1);
    upload(&mut up, &big);
    let created = up.chunks_created();
    for _ in 0..2 * TRIM_WINDOW {
        upload(&mut up, &big[..16]);
    }
    assert_eq!(up.resident_chunks(), 4);
    upload(&mut up, &big[..4 * STAGING_CHUNK as usize]);
    assert_eq!(up.chunks_created(), created);
    for _ in 0..2 * TRIM_WINDOW {
        up.recall_with_reserve(4);
    }
    assert_eq!(up.resident_chunks(), 1);
}
