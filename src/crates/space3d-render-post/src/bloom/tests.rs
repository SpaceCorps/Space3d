use super::*;

#[test]
fn chain_sizes() {
    let glow = Bloom::glow();
    let c = |rect| {
        let ChainSize { size, mips, merged, .. } = chain_size(rect, &glow);
        (size, mips, merged)
    };
    let ChainSize {
        size,
        mips,
        merged,
        half,
    } = chain_size((1920, 1080), &glow);
    assert_eq!((size, mips, merged, half), ((960, 540), 6, 0, None));
    let levels: Vec<_> = (0..mips).map(|l| level_size(size, l)).collect();
    assert_eq!(
        levels,
        [(960, 540), (480, 270), (240, 135), (120, 67), (60, 33), (30, 16)]
    );
    // 4K is capped: the same chain as 1080p.
    assert_eq!(c((3840, 2160)), ((960, 540), 6, 0));
    // 1440p: capped to 540 high.
    assert_eq!(c((2560, 1440)), ((960, 540), 6, 0));
    // Below 1080p the levels keep the reference heights (the halo keeps its size relative to
    // the frame): 720p drops the 540 level (270 is the power of two nearest to its 360),
    // 360p and the 180p goldens drop 2 and 3.
    assert_eq!(c((1280, 720)), ((480, 270), 5, 1));
    // 900p: 540 would be resampled up from 450: level 0 is the half rect itself.
    assert_eq!(c((1600, 900)), ((800, 450), 6, 0));
    assert_eq!(c((640, 360)), ((240, 135), 4, 2));
    assert_eq!(c((320, 180)), ((121, 68), 3, 3));
    for rect in [(1920, 1080), (1280, 720), (640, 360), (320, 180)] {
        let ChainSize { size, mips, .. } = chain_size(rect, &glow);
        let last = level_size(size, mips - 1).1;
        assert!((16..=17).contains(&last), "{rect:?}: smallest level {last} px high");
    }
    // The prefilter halves the rect exactly (rounded up); level 0 is resampled from that
    // unless it is that size (1080p; 2160p with a 1080 cap).
    let half = |rect, bloom: &Bloom| chain_size(rect, bloom).half;
    assert_eq!(half((1920, 1080), &glow), None);
    assert_eq!(half((960, 1080), &glow), None);
    assert_eq!(half((1280, 720), &glow), Some((640, 360)));
    assert_eq!(half((1600, 900), &glow), None);
    assert_eq!(half((2560, 1440), &glow), Some((1280, 720)));
    assert_eq!(half((3840, 2160), &glow), Some((1920, 1080)));
    assert_eq!(half((320, 180), &glow), Some((160, 90)));
    assert_eq!(half((321, 181), &glow), Some((161, 91)));
    assert_eq!(half((1920, 1079), &glow), None);
    let tall = Bloom {
        max_mip_height: 1080,
        ..glow
    };
    assert_eq!(half((3840, 2160), &tall), None);
    // Tiny and odd rects never produce 0-sized levels, and the last level keeps ≥ 2 px.
    for rect in [(1, 1), (3, 5), (17, 9), (64, 32), (101, 7), (4000, 3), (3, 4000)] {
        let ChainSize {
            size,
            mips,
            merged,
            half,
        } = chain_size(rect, &glow);
        assert!(size.0 >= 1 && size.1 >= 1 && (1..=6).contains(&mips), "{rect:?}");
        assert!(merged + mips <= 6, "{rect:?}");
        let last = level_size(size, mips - 1);
        assert!(mips == 1 || last.0.min(last.1) >= 2, "{rect:?}: {size:?} × {mips}");
        assert!(half.is_none_or(|(w, h)| w >= 1 && h >= 1), "{rect:?}");
    }
    assert_eq!(c((64, 32)), ((32, 16), 1, 5));
    assert_eq!(c((1, 1)), ((1, 1), 1, 5));
    assert_eq!(half((1, 1), &glow), None);
    // mip_count 0 and 20 clamp to 1 and 8.
    let b = |mip_count| Bloom { mip_count, ..glow };
    assert_eq!(chain_size((4096, 4096), &b(0)).mips, 1);
    assert_eq!(chain_size((4096, 4096), &b(20)).mips, 8);
    // Low quality: 4 levels below 270.
    let low = Bloom {
        mip_count: 4,
        max_mip_height: 270,
        ..glow
    };
    let ChainSize { size, mips, merged, .. } = chain_size((1440, 810), &low);
    assert_eq!((size, mips, merged), ((480, 270), 4, 0));
    // The quality tiers at 1080p: High (7 / 720) and Ultra (8 / 720) run at the half rect
    // (never a 1280 × 720 level 0 resampled up from 960 × 540), Ultra one level wider.
    for (mip_count, mips) in [(7, 7), (8, 8)] {
        let tier = Bloom {
            mip_count,
            max_mip_height: 720,
            ..glow
        };
        let ChainSize {
            size,
            mips: m,
            merged,
            half,
        } = chain_size((1920, 1080), &tier);
        assert_eq!(
            (size, m, merged, half),
            ((960, 540), mips, 0, None),
            "{mip_count} levels"
        );
    }
}

/// CPU mirror of `fs_resample` in bloom.wgsl along one axis: the bilinear taps (position,
/// weight) of the destination pixel `j` of `dst` pixels over `src` source pixels.
fn area_taps(j: u32, src: u32, dst: u32) -> Vec<(f32, f32)> {
    let b = src as f32 / dst as f32;
    let c = (j as f32 + 0.5) * b;
    let (lo, hi) = ((c - 0.5 * b).max(0.0), (c + 0.5 * b).min(src as f32));
    let first = lo.floor();
    (0..resample_taps(b))
        .map(|k| {
            let i = first + 2.0 * k as f32;
            let w0 = ((i + 1.0).min(hi) - i.max(lo)).max(0.0);
            let w1 = ((i + 2.0).min(hi) - (i + 1.0).max(lo)).max(0.0);
            let w = w0 + w1;
            (i + 0.5 + w1 / w.max(1e-6), w)
        })
        .collect()
}

/// The resample is an area average: summed over the destination pixels, every source
/// pixel's weight (its share of each pixel it lands in) is exactly the destination/source
/// area ratio, wherever it sits: no gaps, no double counting (a lone bright pixel keeps its
/// energy at every position). Bilinear taps land between the two pixels they average.
#[test]
fn resample_keeps_every_pixel_energy() {
    for (src, dst) in [
        (720u32, 540u32),
        (1440, 1080),
        (2160, 1080),
        (360, 270),
        (180, 136),
        (1081, 1080),
        (4320, 1080),
        (3, 2),
        (450, 540),
    ] {
        let mut received = vec![0.0f64; src as usize];
        for j in 0..dst {
            let taps = area_taps(j, src, dst);
            let total: f32 = taps.iter().map(|t| t.1).sum();
            assert!(
                (total - src as f32 / dst as f32).abs() < 1e-3,
                "{src}->{dst} px {j}: {total}"
            );
            for (p, w) in taps {
                if w == 0.0 {
                    continue;
                }
                // Bilinear: texel centers at +0.5.
                let i = (p - 0.5).floor();
                let f = p - 0.5 - i;
                assert!((0.0..=1.0).contains(&f));
                for (k, share) in [(i, 1.0 - f), (i + 1.0, f)] {
                    if share > 1e-6 {
                        assert!((0.0..src as f32).contains(&k), "{src}->{dst} px {j} reads {k}");
                        received[k as usize] += (w * share) as f64 / total as f64;
                    }
                }
            }
        }
        let want = dst as f64 / src as f64;
        for (i, r) in received.iter().enumerate() {
            assert!(
                (r - want).abs() < 2e-3,
                "{src}->{dst}: pixel {i} weighs {r}, want {want}"
            );
        }
    }
    // Taps per axis: 1 up to a box of 1 pixel, 2 up to 3 pixels.
    assert_eq!(
        [0.833, 1.0, 1.333, 2.0, 2.5, 3.0, 4.0].map(resample_taps),
        [1, 1, 2, 2, 2, 2, 3]
    );
}

/// Level 0 of a chain that merged `n` reference levels carries their weights: the final
/// weights of the levels equal the reference chain's (1 − s)·s^k, summed over the merged
/// ones, and add up to 1.
#[test]
fn merged_levels_keep_their_weights() {
    let s = 0.7f32;
    let reference: Vec<f32> = (0..6)
        .map(|k| if k < 5 { (1.0 - s) * s.powi(k) } else { s.powi(5) })
        .collect();
    for merged in 0..6u32 {
        let mips = 6 - merged;
        // Level j's final weight: (1 − c_j) · Π_{i<j} c_i (the last level: Π c_i).
        let mut weights = Vec::new();
        let mut carried = 1.0;
        for j in 0..mips {
            if j + 1 == mips {
                weights.push(carried);
            } else {
                let c = upsample_blend(s, merged, j);
                weights.push(carried * (1.0 - c));
                carried *= c;
            }
        }
        let want0: f32 = reference[..=merged as usize].iter().sum();
        assert!((weights[0] - want0).abs() < 1e-6, "merged {merged}: {weights:?}");
        for j in 1..mips as usize {
            assert!(
                (weights[j] - reference[j + merged as usize]).abs() < 1e-6,
                "merged {merged}: {weights:?}"
            );
        }
        assert!((weights.iter().sum::<f32>() - 1.0).abs() < 1e-6);
    }
}

#[test]
fn soft_threshold_is_continuous_and_cuts() {
    let (t, knee) = (1.0, 0.5);
    let at = |v: f32| soft_threshold(Vec3::splat(v), t, knee).x;
    assert_eq!(at(0.4), 0.0, "below the knee");
    assert!(at(0.6) > 0.0 && at(0.6) < 0.01, "in the knee: {}", at(0.6));
    // Continuous at both ends of the knee, and ≥ c − t above it.
    let eps = 1e-3;
    assert!((at(0.5 - eps) - at(0.5 + eps)).abs() < 1e-4);
    assert!((at(1.5 - eps) - at(1.5 + eps)).abs() < 1e-2);
    assert!((at(8.0) - 7.0).abs() < 1e-5);
    // Monotonic.
    let mut last = 0.0;
    for i in 0..400 {
        let v = at(i as f32 * 0.01);
        assert!(v >= last - 1e-6, "not monotonic at {}", i as f32 * 0.01);
        last = v;
    }
    // Hard cut: nothing up to t, c − t above.
    assert_eq!(soft_threshold(Vec3::splat(0.99), 1.0, 0.0), Vec3::ZERO);
    assert!((soft_threshold(Vec3::splat(3.0), 1.0, 0.0).x - 2.0).abs() < 1e-6);
    // Threshold 0: everything blooms unchanged.
    let c = Vec3::new(0.2, 0.5, 0.1);
    assert!((soft_threshold(c, 0.0, 0.5) - c).abs().max_element() < 1e-6);
    // The ratio applies to the whole color (hue kept).
    let c = soft_threshold(Vec3::new(4.0, 2.0, 0.0), 1.0, 0.5);
    assert!((c.y / c.x - 0.5).abs() < 1e-6 && c.z == 0.0);
}

#[test]
fn pass_uniforms() {
    let glow = Bloom::glow();
    let chain = chain_size((1920, 1080), &glow);
    let mips = chain.mips;
    let mut all = Vec::new();
    passes((1920, 1080), [0, 0, 1920, 1080], &chain, &glow, (2.0, false), |p| {
        all.push(p)
    });
    assert_eq!(all.len() as u32, pass_count(mips, false));
    assert_eq!(all.len(), 11);
    let pre = all[0];
    assert_eq!(pre.src_rect, [0.0, 0.0, 1920.0, 1080.0]);
    assert_eq!(pre.src_texel, [1.0 / 1920.0, 1.0 / 1080.0, 1.0, 2.0]);
    assert_eq!(pre.threshold, [1.0, 0.5, 1.0, 0.5]);
    assert_eq!(pre.flags, [0; 4]);
    // Downsample into level 1 reads level 0.
    assert_eq!(all[1].src_rect, [0.0, 0.0, 960.0, 540.0]);
    assert_eq!(all[1].src_texel[2], 1.0);
    // The first upsample reads the last level.
    assert_eq!(all[mips as usize].src_rect, [0.0, 0.0, 30.0, 16.0]);
    // The last upsample reads level 1.
    assert_eq!(all[10].src_rect, [0.0, 0.0, 480.0, 270.0]);

    // 720p (a viewport at y = 360 of a 1280 × 1080 scene texture): the prefilter halves
    // the rect exactly (step 1), the resample boxes 4/3 of its pixels into each level-0 one.
    let run = |scene, rect: [u32; 4]| {
        let chain = chain_size((rect[2], rect[3]), &glow);
        let mut all = Vec::new();
        passes(scene, rect, &chain, &glow, (2.0, false), |p| all.push(p));
        assert_eq!(all.len() as u32, pass_count(chain.mips, chain.half.is_some()));
        all
    };
    let all = run((1280, 1080), [0, 360, 1280, 720]);
    assert_eq!(all.len(), 10);
    let (pre, resample) = (all[0], all[1]);
    assert_eq!(pre.src_rect, [0.0, 360.0, 1280.0, 720.0]);
    assert_eq!(pre.src_texel, [1.0 / 1280.0, 1.0 / 1080.0, 1.0, 2.0]);
    assert_eq!(pre.threshold, [1.0, 0.5, 1.0, 0.5]);
    assert_eq!(resample.src_rect, [0.0, 0.0, 640.0, 360.0]);
    assert_eq!(resample.src_texel, [1.0 / 640.0, 1.0 / 360.0, 0.0, 1.0]);
    assert_eq!(resample.threshold, [4.0 / 3.0, 4.0 / 3.0, 0.0, 0.0]);
    assert_eq!(resample.flags, [0, 2, 2, 0]);
    // Then the chain as before: the first downsample reads level 0.
    assert_eq!(all[2].src_rect, [0.0, 0.0, 480.0, 270.0]);
    // 4K: 2 × 2 half-resolution pixels per level-0 pixel (2 taps per axis: robust to
    // rounding). 900p: level 0 is the half rect, no resample (it would be one up).
    let all = run((3840, 2160), [0, 0, 3840, 2160]);
    assert_eq!(all.len(), 12);
    assert_eq!(all[1].threshold, [2.0, 2.0, 0.0, 0.0]);
    assert_eq!(all[1].flags, [0, 2, 2, 0]);
    let all = run((1600, 900), [0, 0, 1600, 900]);
    assert_eq!(all.len(), 11, "prefilter, 5 downsamples, 5 upsamples");
    assert_eq!(all[1].src_rect, [0.0, 0.0, 800.0, 450.0]);
}

/// GPU milliseconds of one bloom chain over a 1920 × 1080 scene texture in `format` with the
/// GPU loaded: after a warm-up, `rounds` command buffers of `chains` chains are submitted back
/// to back (no idle between them); each round is timed from the start of its first pass to
/// the end of its last, and the best round counts (other processes' GPU work only ever adds).
/// `None` without an adapter or `TIMESTAMP_QUERY`.
fn gpu_ms_per_chain(bloom: &Bloom, format: wgpu::TextureFormat, chains: u32, rounds: u32) -> Option<f64> {
    gpu_ms_per_chain_at((1920, 1080), bloom, format, chains, rounds)
}

fn gpu_ms_per_chain_at(
    scene_size: (u32, u32),
    bloom: &Bloom,
    format: wgpu::TextureFormat,
    chains: u32,
    rounds: u32,
) -> Option<f64> {
    measure_chains(scene_size, bloom, format, chains, rounds, false)
}

/// In comparison mode, interleave raster and compute ABBA on the same device
/// and report raw CPU and GPU samples after warming both paths.
fn measure_chains(
    scene_size: (u32, u32),
    bloom: &Bloom,
    format: wgpu::TextureFormat,
    chains: u32,
    rounds: u32,
    compare: bool,
) -> Option<f64> {
    use wgpu::TextureUsages as U;
    let r = pollster::block_on(crate::test_device::request()).ok()?;
    if compare && !r.graphics.compact_hdr_storage {
        return None;
    }
    if !r.graphics.timestamps {
        return None;
    }
    let (device, queue) = (&r.device, &r.queue);
    let texture = |size: (u32, u32), format, usage| {
        device
            .create_texture(&wgpu::TextureDescriptor {
                texture_binding_view_dimension: None,
                label: Some("bloom gate"),
                size: wgpu::Extent3d {
                    width: size.0,
                    height: size.1,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage,
                view_formats: &[],
            })
            .create_view(&Default::default())
    };
    let scene = texture(
        scene_size,
        wgpu::TextureFormat::Rgba16Float,
        U::RENDER_ATTACHMENT | U::TEXTURE_BINDING,
    );
    let exposure = texture((1, 1), wgpu::TextureFormat::Rgba8Unorm, U::TEXTURE_BINDING);
    let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
        mag_filter: wgpu::FilterMode::Linear,
        min_filter: wgpu::FilterMode::Linear,
        ..Default::default()
    });
    let align = device.limits().min_uniform_buffer_offset_alignment as usize;
    let mut state = BloomState::new(device, align, &r.graphics);
    let chain = chain_size(scene_size, bloom);
    if compare {
        state.down_params(format)?;
        eprintln!(
            "GPU {:?}, {} levels, {} chains/sample",
            device.adapter_info().name,
            chain.mips,
            chains
        );
        assert!(chain.mips >= 7);
    }
    let ChainSize {
        size,
        mips,
        merged,
        half,
    } = chain;
    let mut reallocs = 0;
    let mut n = 0;
    let slot = state.slot;
    let params = &mut state.params;
    let rect = [0, 0, scene_size.0, scene_size.1];
    passes(scene_size, rect, &chain, bloom, (1.0, false), |p| {
        params.write_at(n * slot, bytemuck::bytes_of(&p), &mut reallocs);
        n += 1;
    });
    state.slots = n as u32;
    let plan = BloomPlan {
        compact_storage: r.graphics.compact_hdr_storage,
        format,
        size,
        mips,
        merged,
        half,
        first_slot: 0,
        scatter: bloom.scatter,
    };
    let queries = device.create_query_set(&wgpu::QuerySetDescriptor {
        label: Some("bloom gate"),
        ty: wgpu::QueryType::Timestamp,
        count: 2 * rounds,
    });
    let bytes = 16 * rounds as u64;
    let buffer = |usage| {
        device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("bloom gate"),
            size: bytes,
            usage,
            mapped_at_creation: false,
        })
    };
    let resolve = buffer(wgpu::BufferUsages::QUERY_RESOLVE | wgpu::BufferUsages::COPY_SRC);
    let read = buffer(wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST);
    let mut pool = crate::pool::TexturePool::default();
    let mut stats = crate::RenderStats::default();
    let mut up = Uploader::new(device);
    // Scene content (the passes have no data-dependent branches) and uniforms.
    let mut encoder = device.create_command_encoder(&Default::default());
    encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
            view: &scene,
            depth_slice: None,
            resolve_target: None,
            ops: wgpu::Operations {
                load: wgpu::LoadOp::Clear(wgpu::Color {
                    r: 4.0,
                    g: 2.0,
                    b: 1.0,
                    a: 1.0,
                }),
                store: wgpu::StoreOp::Store,
            },
        })],
        ..Default::default()
    });
    state.flush(device, &mut encoder, &mut up, &sampler);
    up.finish();
    queue.submit([encoder.finish()]);
    let timer = crate::timing::GpuTimer::new(false, 1.0);
    let compute = |round: u32| !compare || matches!(round % 4, 1 | 2);
    let mut record = |encoder: &mut wgpu::CommandEncoder, round: u32, timed: bool| {
        let plan = BloomPlan {
            compact_storage: plan.compact_storage && compute(round),
            ..plan
        };
        for i in 0..chains {
            pool.begin_frame(0);
            let mut cx = PostEncode {
                device,
                queue,
                encoder,
                stats: &mut stats,
                pool: &mut pool,
                timing: &timer,
            };
            let timestamps = timed.then_some(ChainTimestamps {
                query_set: &queries,
                begin: (i == 0).then_some(2 * round),
                end: (i + 1 == chains).then_some(2 * round + 1),
            });
            state
                .encode(&mut cx, (&scene, 1), &plan, (&exposure, 0), 0, timestamps)
                .expect("params");
            pool.release_all();
        }
    };
    // Warm-up, so the GPU runs at its loaded clocks.
    for i in 0..30 {
        let mut encoder = device.create_command_encoder(&Default::default());
        record(&mut encoder, i, false);
        queue.submit([encoder.finish()]);
    }
    let mut cpu = Vec::with_capacity(rounds as usize);
    for round in 0..rounds {
        let mut encoder = device.create_command_encoder(&Default::default());
        let start = std::time::Instant::now();
        record(&mut encoder, round, true);
        let recorded = start.elapsed();
        let commands = encoder.finish();
        cpu.push((recorded.as_nanos(), start.elapsed().as_nanos()));
        queue.submit([commands]);
    }
    // Resolve once every pass finished (Metal writes end-of-pass samples late).
    device.poll(wgpu::PollType::wait_indefinitely()).expect("poll");
    let mut encoder = device.create_command_encoder(&Default::default());
    encoder.resolve_query_set(&queries, 0..2 * rounds, &resolve, 0);
    encoder.copy_buffer_to_buffer(&resolve, 0, &read, 0, bytes);
    queue.submit([encoder.finish()]);
    read.slice(..).map_async(wgpu::MapMode::Read, |_| {});
    device.poll(wgpu::PollType::wait_indefinitely()).expect("poll");
    let t: Vec<u64> = bytemuck::pod_collect_to_vec(&read.slice(..).get_mapped_range().expect("mapped"));
    read.unmap();
    let period = queue.get_timestamp_period() as f64 * 1e-6;
    if compare {
        assert_eq!(stats.compute_passes, (15 + rounds / 2) * chains);
        eprintln!("round,compute,record_ns,cpu_ns,gpu_ns");
        for (i, (pair, (record, total))) in t.as_chunks::<2>().0.iter().zip(cpu).enumerate() {
            let gpu = pair[1].saturating_sub(pair[0]) as f64 * queue.get_timestamp_period() as f64;
            eprintln!(
                "{i},{},{},{},{:.0}",
                compute(i as u32),
                record / chains as u128,
                total / chains as u128,
                gpu / chains as f64
            );
        }
    }
    let best = t
        .chunks(2)
        .map(|p| p[1].saturating_sub(p[0]) as f64 * period / chains as f64)
        .filter(|ms| *ms > 0.0)
        .fold(f64::MAX, f64::min);
    assert_eq!(r.errors(), 0);
    Some(best)
}

fn high() -> Bloom {
    Bloom {
        mip_count: 7,
        max_mip_height: 720,
        fast: false,
        ..Bloom::glow()
    }
}

#[test]
#[ignore = "release Vulkan A/B measurement; run alone with --ignored --nocapture"]
fn bloom_high_recording() {
    if measure_chains((1920, 1080), &high(), wgpu::TextureFormat::Rg11b10Ufloat, 1, 1000, true).is_none() {
        eprintln!("skipping: needs discrete Vulkan compact HDR storage and GPU timestamps");
    }
}

/// Measurement for src/docs/graphics/post.md ("Cost"): the chain's GPU time (loaded, best of 3
/// runs of 40 rounds) by rect size, with the default glow and the Low-quality chain. Run
/// alone: `cargo test -p space3d-render --lib bloom_gpu_time_by_size -- --ignored --nocapture`.
#[test]
#[ignore = "perf measurement: run alone with --ignored"]
fn bloom_gpu_time_by_size() {
    let glow = Bloom::glow();
    let low = Bloom {
        mip_count: 4,
        max_mip_height: 270,
        ..glow
    };
    let cases = [
        ("720p", (1280, 720), glow),
        ("1080p", (1920, 1080), glow),
        ("1440p", (2560, 1440), glow),
        ("4K", (3840, 2160), glow),
        ("Low 1440x810", (1440, 810), low),
    ];
    for (name, size, bloom) in cases {
        let Some(format) = pollster::block_on(crate::test_device::request())
            .ok()
            .and_then(|r| r.graphics.bloom_format)
        else {
            eprintln!("skipping: no adapter or no float targets");
            return;
        };
        let best = (0..3)
            .filter_map(|_| gpu_ms_per_chain_at(size, &bloom, format, 5, 40))
            .fold(f64::MAX, f64::min);
        eprintln!("{name}: {best:.3} ms GPU per chain ({format:?}, loaded)");
    }
}

/// Gate (graphics spec §4.4): bloom with 6 levels at 1080p ≤ 0.20 ms of GPU time on the dev
/// machine (Apple M4 Max), loaded (measured 0.14–0.17 ms). Skips without `TIMESTAMP_QUERY`;
/// `SPACE3D_PERF_BUDGET_SCALE` relaxes it on slower machines. Each run is the best of 40
/// rounds; a run disturbed by other processes' GPU work (this machine is shared: 30–70 %
/// device utilization from other apps reads 0.19–0.30 ms) is retried, best of 3 runs, like
/// `gpu_100k_within_budget`. Ignored by default: next to the other GPU tests of this binary
/// (run in parallel) the timing is not the chain's alone, and hosted CI runners cannot
/// measure Dev-machine budgets. Run it alone on an idle Dev machine: `cargo test -p
/// space3d-render --lib bloom_gate -- --ignored --nocapture`.
#[test]
#[ignore = "perf gate: run alone with --ignored"]
fn bloom_gate_1080p() {
    const GATE_MS: f64 = 0.20;
    let glow = Bloom::glow();
    assert_eq!(chain_size((1920, 1080), &glow).mips, 6);
    let scale = std::env::var("SPACE3D_PERF_BUDGET_SCALE")
        .ok()
        .and_then(|s| s.parse::<f64>().ok())
        .unwrap_or(1.0);
    let caps = pollster::block_on(crate::test_device::request()).map(|r| r.graphics.clone());
    let Some(format) = caps.ok().and_then(|c| c.bloom_format) else {
        eprintln!("skipping GPU test: no adapter or no float targets");
        return;
    };
    let mut best = f64::MAX;
    for run in 0..3 {
        for f in [format, wgpu::TextureFormat::Rgba16Float] {
            let Some(ms) = gpu_ms_per_chain(&glow, f, 5, 40) else {
                eprintln!("skipping GPU timing: no TIMESTAMP_QUERY");
                return;
            };
            eprintln!("run {run}: bloom 6 mips @1080p, {f:?} chain: {ms:.3} ms GPU (loaded)");
            if f == format {
                best = best.min(ms);
            }
        }
        if best <= GATE_MS * scale {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(500));
    }
    assert!(
        best <= GATE_MS * scale,
        "bloom {best:.3} ms > {:.3} ms",
        GATE_MS * scale
    );
}

/// Level 0 of the chain (after the upsamples) for a `size` scene texture holding `radiance`
/// on the pixels of `lit`, black elsewhere, exposure 1: `(level 0 size, texels)`, read back
/// in `Rgba16Float`. `None` without an adapter.
fn level0_of(
    r: &crate::test_device::TestDevice,
    size: (u32, u32),
    lit: &[(u32, u32)],
    radiance: f32,
    bloom: &Bloom,
) -> Option<((u32, u32), Vec<f32>)> {
    let (size, bytes, _) = read_chain(r, size, lit, radiance, bloom, wgpu::TextureFormat::Rgba16Float, false)?;
    let out = bytes
        .as_chunks::<8>()
        .0
        .iter()
        .map(|p| crate::instance::f16_to_f32(u16::from_le_bytes([p[0], p[1]])))
        .collect();
    Some((size, out))
}

type ChainReadback = ((u32, u32), Vec<u8>, crate::RenderStats);
fn read_chain(
    r: &crate::test_device::TestDevice,
    size: (u32, u32),
    lit: &[(u32, u32)],
    radiance: f32,
    bloom: &Bloom,
    format: wgpu::TextureFormat,
    compact_storage: bool,
) -> Option<ChainReadback> {
    use wgpu::TextureUsages as U;
    let (device, queue) = (&r.device, &r.queue);
    let scene_texture = device.create_texture(&wgpu::TextureDescriptor {
        texture_binding_view_dimension: None,
        label: Some("bloom motion scene"),
        size: wgpu::Extent3d {
            width: size.0,
            height: size.1,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba16Float,
        usage: U::TEXTURE_BINDING | U::COPY_DST,
        view_formats: &[],
    });
    let mut data = vec![0u16; (size.0 * size.1 * 4) as usize];
    let one = crate::instance::f32_to_f16(1.0);
    for i in 0..(size.0 * size.1) as usize {
        data[i * 4 + 3] = one;
    }
    let v = crate::instance::f32_to_f16(radiance);
    for &(x, y) in lit {
        let i = ((y * size.0 + x) * 4) as usize;
        data[i..i + 3].copy_from_slice(&[v; 3]);
    }
    queue.write_texture(
        scene_texture.as_image_copy(),
        bytemuck::cast_slice(&data),
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(size.0 * 8),
            rows_per_image: None,
        },
        scene_texture.size(),
    );
    let scene = scene_texture.create_view(&Default::default());
    let exposure = device
        .create_texture(&wgpu::TextureDescriptor {
            texture_binding_view_dimension: None,
            label: Some("bloom motion exposure"),
            size: wgpu::Extent3d {
                width: 1,
                height: 1,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: U::TEXTURE_BINDING,
            view_formats: &[],
        })
        .create_view(&Default::default());
    let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
        mag_filter: wgpu::FilterMode::Linear,
        min_filter: wgpu::FilterMode::Linear,
        ..Default::default()
    });
    let align = device.limits().min_uniform_buffer_offset_alignment as usize;
    let mut state = BloomState::new(device, align, &r.graphics);
    let chain = chain_size(size, bloom);
    let (mut reallocs, mut n) = (0, 0);
    let slot = state.slot;
    let params = &mut state.params;
    passes(size, [0, 0, size.0, size.1], &chain, bloom, (1.0, false), |p| {
        params.write_at(n * slot, bytemuck::bytes_of(&p), &mut reallocs);
        n += 1;
    });
    state.slots = n as u32;
    let plan = BloomPlan {
        compact_storage,
        format,
        size: chain.size,
        mips: chain.mips,
        merged: chain.merged,
        half: chain.half,
        first_slot: 0,
        scatter: bloom.scatter,
    };
    let mut pool = crate::pool::TexturePool::default();
    let mut stats = crate::RenderStats::default();
    let mut up = Uploader::new(device);
    let mut encoder = device.create_command_encoder(&Default::default());
    state.flush(device, &mut encoder, &mut up, &sampler);
    let timer = crate::timing::GpuTimer::new(false, 1.0);
    let (level0, _) = {
        let mut cx = PostEncode {
            device,
            queue,
            encoder: &mut encoder,
            stats: &mut stats,
            pool: &mut pool,
            timing: &timer,
        };
        state.encode(&mut cx, (&scene, 1), &plan, (&exposure, 0), 0, None)?
    };
    let texture = level0.texture();
    let (w, h) = chain.size;
    let width = w * format.block_copy_size(None).unwrap();
    let row = width.next_multiple_of(256);
    let buffer = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("bloom motion readback"),
        size: (row * h) as u64,
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    encoder.copy_texture_to_buffer(
        texture.as_image_copy(),
        wgpu::TexelCopyBufferInfo {
            buffer: &buffer,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(row),
                rows_per_image: None,
            },
        },
        wgpu::Extent3d {
            width: w,
            height: h,
            depth_or_array_layers: 1,
        },
    );
    up.finish();
    queue.submit([encoder.finish()]);
    buffer.slice(..).map_async(wgpu::MapMode::Read, |_| {});
    device.poll(wgpu::PollType::wait_indefinitely()).expect("poll");
    let bytes = buffer.slice(..).get_mapped_range().expect("mapped");
    let out = bytes
        .chunks_exact(row as usize)
        .flat_map(|line| &line[..width as usize])
        .copied()
        .collect();
    assert_eq!(r.errors(), 0);
    Some((chain.size, out, stats))
}

/// The light bloom adds to a `size` frame: the composite's lookup of level 0 at every pixel
/// center (composite.wgsl `post_bloom`: half a scene pixel on, cubic B-spline), summed, red
/// channel.
fn added_light(size: (u32, u32), level: (u32, u32), texels: &[f32]) -> f64 {
    let (lw, lh) = (level.0 as f32, level.1 as f32);
    let at = |x: i64, y: i64| {
        let x = x.clamp(0, level.0 as i64 - 1) as usize;
        let y = y.clamp(0, level.1 as i64 - 1) as usize;
        texels[y * level.0 as usize + x] as f64
    };
    let bspline = |t: f64| {
        let (t2, t3) = (t * t, t * t * t);
        [
            (1.0 - t).powi(3) / 6.0,
            (3.0 * t3 - 6.0 * t2 + 4.0) / 6.0,
            (-3.0 * t3 + 3.0 * t2 + 3.0 * t + 1.0) / 6.0,
            t3 / 6.0,
        ]
    };
    let mut sum = 0.0;
    for py in 0..size.1 {
        for px in 0..size.0 {
            let u = (px as f32 + 1.0) / size.0 as f32 * lw - 0.5;
            let v = (py as f32 + 1.0) / size.1 as f32 * lh - 0.5;
            let (x0, y0) = (u.floor(), v.floor());
            let (wx, wy) = (bspline((u - x0) as f64), bspline((v - y0) as f64));
            for (j, wy) in wy.iter().enumerate() {
                for (i, wx) in wx.iter().enumerate() {
                    sum += at(x0 as i64 - 1 + i as i64, y0 as i64 - 1 + j as i64) * wx * wy;
                }
            }
        }
    }
    sum
}

/// Sub-pixel motion (the M1 review's shimmer finding): a `px` × `px` source of radiance
/// `radiance`, rasterized (whole pixels), moved one pixel at a time over 8 positions of each
/// axis (every phase of the prefilter's 2 × 2 blocks and of level 0's texels); returns the
/// spread `(max − min) / mean` of the light bloom adds.
fn motion_spread(
    r: &crate::test_device::TestDevice,
    size: (u32, u32),
    px: u32,
    radiance: f32,
    bloom: &Bloom,
) -> Option<f32> {
    let mut added = Vec::new();
    for step in 0..8u32 {
        let (x0, y0) = (size.0 / 2 + step, size.1 / 2 + step / 2);
        let lit: Vec<(u32, u32)> = (0..px)
            .flat_map(|dy| (0..px).map(move |dx| (x0 + dx, y0 + dy)))
            .collect();
        let (level, texels) = level0_of(r, size, &lit, radiance, bloom)?;
        added.push(added_light(size, level, &texels));
    }
    let mean = added.iter().sum::<f64>() / added.len() as f64;
    let (lo, hi) = added
        .iter()
        .fold((f64::MAX, f64::MIN), |(a, b), v| (a.min(*v), b.max(*v)));
    Some(((hi - lo) / mean) as f32)
}

/// The M1 review's shimmer finding: a small bright source moving over the pixel grid (every
/// phase of the prefilter's 2 × 2 blocks and of level 0's texels) gets the same added light
/// within 0.3 % (0.02–0.1 % measured; M1: 2 px sources varied by 11 %, 4 px ones by 4 %, at
/// 720p, 1080p and 1440p). The per-pixel prefilter makes level 0's energy exact; the
/// composite's B-spline magnification keeps it exact at 2.67× (bilinear left 3 %).
#[test]
fn bloom_is_stable_under_motion() {
    let Ok(r) = pollster::block_on(crate::test_device::request()) else {
        eprintln!("skipping GPU test: no adapter available");
        return;
    };
    let glow = Bloom::glow();
    for size in [(1280, 720), (1920, 1080), (2560, 1440)] {
        let limit = 0.003;
        for (px, radiance) in [(1, 30.0), (2, 10.0), (3, 6.0), (4, 4.0)] {
            let spread = motion_spread(&r, size, px, radiance, &glow).expect("chain");
            eprintln!("{size:?}: {px} px of {radiance}: spread {:.2} %", spread * 100.0);
            assert!(spread <= limit, "{size:?}, {px} px: {spread}");
        }
    }
}

/// The glow is proportional to the energy above the threshold whatever the source's size
/// (M1: 1–2 px sources got a third of it, 8 px ones 70 %), and a hot pixel is limited: a
/// pixel of 500 glows like one of about 63.
#[test]
fn bloom_energy_is_proportional_and_limited() {
    let Ok(r) = pollster::block_on(crate::test_device::request()) else {
        eprintln!("skipping GPU test: no adapter available");
        return;
    };
    let glow = Bloom::glow();
    let size = (1920, 1080);
    let added = |px: u32, radiance: f32| {
        let lit: Vec<(u32, u32)> = (0..px)
            .flat_map(|dy| (0..px).map(move |dx| (960 + dx, 540 + dy)))
            .collect();
        let (level, texels) = level0_of(&r, size, &lit, radiance, &glow).expect("chain");
        added_light(size, level, &texels)
    };
    for (px, radiance) in [(1u32, 30.0f32), (2, 10.0), (4, 4.0), (8, 4.0), (32, 4.0)] {
        let above = (px * px) as f64 * (radiance as f64 - 1.0);
        let ratio = added(px, radiance) / above;
        assert!((ratio - 1.0).abs() < 0.02, "{px} px of {radiance}: {ratio}");
    }
    let spike = added(1, 500.0);
    let limited = limit(Vec3::splat(499.0)).x as f64;
    assert!((spike / limited - 1.0).abs() < 0.02, "{spike} vs {limited}");
    assert!(limited < 64.0);
}

/// `Bloom::fast` (the low tiers' prefilter: 4 bilinear taps, one threshold on their mean): a
/// large source keeps its glow (its inside is the same; only its rim, averaged with the
/// dark around it, loses), a small one glows less but never more, and the pass uniforms
/// carry the switch.
#[test]
fn the_fast_prefilter_keeps_large_sources_and_dims_small_ones() {
    let fast = Bloom::glow().with_fast(true);
    let chain = chain_size((1920, 1080), &fast);
    let mut all = Vec::new();
    passes((1920, 1080), [0, 0, 1920, 1080], &chain, &fast, (1.0, false), |p| {
        all.push(p)
    });
    assert_eq!(all[0].flags, [0, 0, 0, 1]);
    assert!(all[1..].iter().all(|p| p.flags[3] == 0));
    let Ok(r) = pollster::block_on(crate::test_device::request()) else {
        eprintln!("skipping GPU test: no adapter available");
        return;
    };
    let size = (1920, 1080);
    let added = |px: u32, radiance: f32| {
        let lit: Vec<(u32, u32)> = (0..px)
            .flat_map(|dy| (0..px).map(move |dx| (960 + dx, 540 + dy)))
            .collect();
        let (level, texels) = level0_of(&r, size, &lit, radiance, &fast).expect("chain");
        added_light(size, level, &texels) / ((px * px) as f64 * (radiance as f64 - 1.0))
    };
    let (large, medium, small) = (added(32, 4.0), added(8, 4.0), added(2, 10.0));
    eprintln!("fast prefilter, glow kept: 32 px {large:.3}, 8 px {medium:.3}, 2 px {small:.3}");
    assert!((0.9..=1.02).contains(&large), "{large}");
    assert!((0.6..=1.02).contains(&medium), "{medium}");
    assert!((0.2..=1.02).contains(&small), "{small}");
}

/// CPU mirror of `bloom_limit` in bloom.wgsl.
fn limit(c: Vec3) -> Vec3 {
    const KNEE: f32 = 32.0;
    let br = c.max_element();
    if br <= KNEE {
        return c;
    }
    let x = br - KNEE;
    c * ((KNEE + x / (1.0 + x / KNEE)) / br)
}

#[test]
fn firefly_limit_is_continuous_and_bounded() {
    assert_eq!(limit(Vec3::new(20.0, 5.0, 1.0)), Vec3::new(20.0, 5.0, 1.0));
    let at = |v: f32| limit(Vec3::splat(v)).x;
    assert!((at(32.0 + 1e-3) - 32.0).abs() < 1e-2, "continuous at the knee");
    // Slope 1 at the knee, falling; never above 64.
    assert!((at(33.0) - at(32.0) - 1.0).abs() < 0.05);
    let mut last = 0.0;
    for v in [1.0, 10.0, 32.0, 40.0, 64.0, 100.0, 1e3, 1e5] {
        assert!(at(v) >= last && at(v) < 64.0, "{v}: {}", at(v));
        last = at(v);
    }
    // The hue is kept.
    let c = limit(Vec3::new(200.0, 100.0, 50.0));
    assert!((c.y / c.x - 0.5).abs() < 1e-6 && (c.z / c.x - 0.25).abs() < 1e-6);
}

#[test]
fn gpu_bloom_pass_matches_wgsl() {
    let src = bloom_source();
    crate::pipeline::validate_wgsl(&(src.clone() + include_str!("../shaders/bloom_down.wgsl")))
        .unwrap_or_else(|e| panic!("{e}"));
    let module = naga::front::wgsl::parse_str(&src).unwrap();
    let (_, pass) = module
        .types
        .iter()
        .find(|(_, t)| t.name.as_deref() == Some("BloomPass"))
        .unwrap();
    let naga::TypeInner::Struct { members, span } = &pass.inner else {
        panic!("BloomPass is a struct")
    };
    assert_eq!(*span as usize, std::mem::size_of::<GpuBloomPass>());
    let offset = |name: &str| members.iter().find(|m| m.name.as_deref() == Some(name)).unwrap().offset as usize;
    assert_eq!(offset("src_texel"), std::mem::offset_of!(GpuBloomPass, src_texel));
    assert_eq!(offset("threshold"), std::mem::offset_of!(GpuBloomPass, threshold));
    assert_eq!(offset("flags"), std::mem::offset_of!(GpuBloomPass, flags));
    crate::pipeline::validate_wgsl(&src).unwrap_or_else(|e| panic!("{e}"));
}

#[test]
fn bloom_high_downsamples_match_render_passes() {
    let Ok(r) = pollster::block_on(crate::test_device::request()) else {
        return;
    };
    if !supports_downsample(&r.device, &r.graphics) {
        eprintln!("skipping: needs discrete Vulkan compact HDR storage");
        return;
    }
    let format = wgpu::TextureFormat::Rg11b10Ufloat;
    let ultra = Bloom { mip_count: 8, ..high() };
    for (size, bloom) in [
        ((1920u32, 1080u32), high()),
        ((1923, 1085), high()),
        ((2591, 1445), high()),
        ((1920, 1080), ultra),
    ] {
        let (w, h) = size;
        let mut lit = vec![(0, 0), (w / 2, h / 2), (w - 1, h - 1)];
        for y in (0..h).step_by(13) {
            for x in (0..w).step_by(11) {
                lit.push(((x + 17 * y) % w, y));
            }
        }
        let read = |b: &Bloom, storage| read_chain(&r, size, &lit, 25.0, b, format, storage).expect("chain");
        let downs = bloom.mip_count - 1;
        let (a, raster, before) = read(&bloom, false);
        let (b, compute, after) = read(&bloom, true);
        assert_eq!(a, b);
        assert_eq!(before.compute_passes, 0);
        assert_eq!((after.compute_passes, after.compute_dispatches), (1, downs));
        assert_eq!(after.render_passes + downs, before.render_passes);
        assert_eq!(after.fullscreen_passes + downs, before.fullscreen_passes);
        assert_eq!(after.post_passes + downs, before.post_passes);
        assert_eq!(compute.len(), raster.len());
        assert!(raster.iter().any(|&v| v != 0));
        // Compare all three components in representable R11G11B10 steps.
        let mut changed = 0;
        let mut max_error = 0u32;
        for (a, b) in raster.as_chunks::<4>().0.iter().zip(compute.as_chunks::<4>().0) {
            let a = u32::from_le_bytes(*a);
            let b = u32::from_le_bytes(*b);
            changed += usize::from(a != b);
            for (shift, mask) in [(0u32, 2047u32), (11, 2047), (22, 1023)] {
                max_error = max_error.max(((a >> shift) & mask).abs_diff((b >> shift) & mask));
            }
        }
        eprintln!("{size:?}: {changed} pixels changed, maximum {max_error} steps");
        assert!(max_error <= 2);
        if size == (1920, 1080) && downs == 6 {
            let (_, _, short) = read(&Bloom::glow(), true);
            assert_eq!((short.compute_passes, short.render_passes), (0, 11));
            let (_, _, full) =
                read_chain(&r, size, &lit, 25.0, &bloom, wgpu::TextureFormat::Rgba16Float, true).unwrap();
            assert_eq!((full.compute_passes, full.render_passes), (0, 13));
        }
    }
}
