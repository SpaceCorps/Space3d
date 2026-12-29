//! Upload the generated materials and populate the scene.

use super::*;

/// Register the generated content and spawn the city.
pub(super) fn dress(ctx: &mut SystemCtx, l: Loading) {
    let models = l.got_models.unwrap();
    let (sky, a, b, rest, city) = (
        l.got_sky.unwrap(),
        l.got_a.unwrap(),
        l.got_b.unwrap(),
        l.got_rest.unwrap(),
        l.got_city.unwrap(),
    );
    let quality0 = ctx.resources.expect::<Demo>().quality.unwrap_or_default();
    let assets = ctx.resources.expect_mut::<RenderAssets>();
    let sun = sky.sun;
    let sky = assets.add_cubemap(sky.source);
    let emissive = knob("CITY_WINDOWS", 2.45);
    let windows = assets.add_shader(CustomShader::new("city_windows", include_str!("windows.wgsl")));
    // Real walls (tiled at world scale) under alpha-masked window layers; glass towers are the
    // atlas alone (opaque, smooth, dark, metallic).
    let mut wall_mats: [Option<Material>; 4] = [None, None, None, None];
    for (slot, w) in rest.walls.into_iter().enumerate() {
        if let Some((set, tile)) = w {
            let maps = upload(assets, set);
            wall_mats[slot] = Some(lit_material(&maps, 0.0).with_tiling(4.0 / tile, 4.0 / tile));
        }
    }
    let mut facade_mats: [Option<Material>; 4] = [None, None, None, None];
    for (kind, set) in a.facades.into_iter().chain(b.facades) {
        let maps = upload(assets, set);
        let slot = match kind {
            Facade::Concrete => 0,
            Facade::Brick => 1,
            Facade::Glass => 2,
            Facade::Stone => 3,
        };
        let mat = lit_material(&maps, emissive).with_shader(windows);
        facade_mats[slot] = Some(if wall_mats[slot].is_some() {
            mat.with_alpha_mask(0.5)
        } else {
            mat
        });
    }
    let shop_mat = lit_material(&upload(assets, rest.shop), knob("CITY_SHOPS", 2.8));
    let asphalt = upload(assets, rest.asphalt);
    let mut road_mat = lit_material(&asphalt, 0.0);
    road_mat.normal_scale = knob("CITY_ROAD_NORMAL", 0.85);
    let road_shader = assets.add_shader(CustomShader::new("city_road", include_str!("road.wgsl")));
    road_mat = road_mat.with_shader(road_shader);
    let paint_mat = Material::color(Vec4::ONE)
        .with_texture(assets.add_image(rest.paint))
        .with_normal_map(asphalt.normal, 0.55)
        .with_metallic_roughness(0.0, 0.52)
        .with_alpha_mask(0.42);
    let paving_mat = lit_material(&upload(assets, rest.paving), 0.0)
        .with_parallax(knob("CITY_PARALLAX", 0.0))
        .with_shader(assets.add_shader(CustomShader::new("city_kerb", include_str!("kerb.wgsl"))));
    let roof_mat = lit_material(&upload(assets, rest.roof), 0.0);
    let (pb, po, pe) = (
        assets.add_texture(rest.palette.base),
        assets.add_texture(rest.palette.orm),
        assets.add_texture(rest.palette.emissive),
    );
    let props = |emissive: f32| {
        Material::color(Vec4::ONE)
            .with_texture(pb)
            .with_orm_map(po)
            .with_metallic_roughness(1.0, 1.0)
            .with_emissive_map(pe, Vec3::splat(emissive))
    };
    let hot = props(knob("CITY_PROPS_GLOW", 10.0));
    let cold = props(0.0);
    let glow_tex = assets.add_image(rest.glow);
    let glow_mat = Material::additive(Vec4::ONE)
        .with_texture(glow_tex)
        .with_render_order(-5);

    let ripple_handles: Vec<TextureHandle> = rest.ripples.into_iter().map(|i| assets.add_image_linear(i)).collect();
    let puddle_mat = Material::color(Vec4::new(0.012, 0.014, 0.018, 1.0))
        .with_metallic_roughness(0.0, 0.02)
        .with_normal_map(ripple_handles[0], knob("CITY_RIPPLE", 1.0));
    let leaf_tex = assets.add_image(rest.leaf);
    let mut leaf_mat = Material::color(Vec4::ONE)
        .with_texture(leaf_tex)
        .with_alpha_mask(0.41)
        .with_metallic_roughness(0.0, 0.94);
    leaf_mat.double_sided = true;
    leaf_mat.shader = Some(assets.add_shader(CustomShader::new("city_leaves", include_str!("leaves.wgsl"))));
    for piece in city.ground {
        let meshes = piece.meshes.map(|m| assets.add_mesh(m));
        ctx.world.spawn((
            Transform::IDENTITY,
            Mesh3d(meshes[0]),
            lod::SquareLod {
                meshes,
                min: piece.min,
                max: piece.max,
            },
            road_mat.clone(),
        ));
    }
    // beyond the city: damp dark earth, rough (no mirror), and the distant skyline in the haze
    let far_mat = Material::color(Vec4::new(0.05, 0.047, 0.045, 1.0)).with_metallic_roughness(0.0, 0.85);
    spawn_mesh(ctx.world, assets, city.far_ground, &far_mat);
    spawn_mesh(ctx.world, assets, city.far_city, &props(0.0));
    let mut parked = Vec::new();
    let mut signal_meshes = Vec::new();
    let mut streaks = Vec::new();
    let mut street_props = Vec::new();
    let mut walkers: Vec<people::Walker> = Vec::new();
    let trunks = rest.trunks.map(|m| assets.add_mesh(m));
    let crowns = rest.crowns.map(|m| assets.add_mesh(m));
    let bark = rest
        .bark
        .map(|set| lit_material(&upload(assets, set), 0.))
        .unwrap_or_else(|| Material::color(Vec4::new(0.154, 0.113, 0.089, 1.)).with_metallic_roughness(0., 0.86));
    let mut groves: std::collections::BTreeMap<[i32; 2], Vec<_>> = Default::default();
    for chunk in city.chunks {
        parked.extend(chunk.parked);
        walkers.extend(chunk.walkers);
        street_props.extend(chunk.props);
        for (i, f) in chunk.facade.into_iter().enumerate() {
            spawn_mesh(ctx.world, assets, f, facade_mats[i].as_ref().unwrap());
        }
        for (i, w) in chunk.wall.into_iter().enumerate() {
            if let Some(m) = &wall_mats[i] {
                spawn_mesh(ctx.world, assets, w, m);
            }
        }
        spawn_mesh(ctx.world, assets, chunk.paint, &paint_mat);
        spawn_mesh(ctx.world, assets, chunk.shop, &shop_mat);
        spawn_mesh(ctx.world, assets, chunk.roof, &roof_mat);
        spawn_mesh(ctx.world, assets, chunk.paving, &paving_mat);
        spawn_mesh(ctx.world, assets, chunk.props_hot, &hot);
        spawn_mesh(ctx.world, assets, chunk.props_cold, &cold);
        spawn_mesh(ctx.world, assets, chunk.glow, &glow_mat);
        if !chunk.streaks.indices.is_empty() {
            let h = assets.add_mesh(chunk.streaks);
            streaks.push(ctx.world.spawn((Transform::IDENTITY, Mesh3d(h), glow_mat.clone())));
        }
        for (meshes, mat) in [(chunk.signals, &hot), (chunk.signal_glow, &glow_mat)] {
            let handles = meshes.map(|m| assets.add_mesh(m));
            let e = ctx.world.spawn((Transform::IDENTITY, Mesh3d(handles[0]), mat.clone()));
            signal_meshes.push((e, handles));
        }
        if !chunk.puddle.indices.is_empty() {
            let h = assets.add_mesh(chunk.puddle);
            ctx.world
                .spawn((Transform::IDENTITY, Mesh3d(h), puddle_mat.clone(), Puddle));
        }
        for tree in chunk.trees {
            let [x, _, z] = tree.translation;
            let cell = [x, z].map(|v| (v / lod::SQUARE).floor() as i32);
            groves.entry(cell).or_default().push(tree);
        }
    }
    let bus_mesh = assets.add_mesh(city.bus);
    let [left, right] = [-1., 1.].map(|side| assets.add_mesh(props::bus_wheel(side)));
    let bus = Rolling {
        body: bus_mesh,
        wheels: [left, right, left, right],
        indicators: [-1., 1.].map(|side| assets.add_mesh(props::bus_indicator(side))),
        z: [-3.6, 3.6],
        track_half: 1.14,
        radius: 0.5,
    };
    let paint = models.paint.map(|set| {
        set.map(|set| {
            let maps = upload(assets, set);
            [0., 7.5].map(|light| {
                let mut m = lit_material(&maps, light);
                m.normal_scale = 0.53;
                m.with_clear_coat(knob("CITY_COAT", 0.0), 0.2).with_vertex_coat_mask()
            })
        })
    });
    let mut amber = Material::unlit(Vec4::new(11., 2.05, 0.024, 1.));
    amber.double_sided = true;
    let materials = TrafficMaterials {
        amber,
        palette: [cold.clone(), hot.clone()],
        paint,
    };
    let fleet: Vec<_> = models
        .cars
        .into_iter()
        .map(|m| {
            let mut sb = MeshBuilder::new();
            for side in [-1.0, 1.0] {
                city::streak(
                    &mut sb,
                    Vec3::new(side * 0.55, 0.05, m.half + 3.4),
                    Vec3::Z,
                    3.3,
                    0.22,
                    Vec3::new(1.0, 0.92, 0.75) * 1.4,
                );
                city::streak(
                    &mut sb,
                    Vec3::new(side * 0.55, 0.05, -m.half - 2.3),
                    Vec3::Z,
                    2.2,
                    0.2,
                    Vec3::new(1.0, 0.06, 0.03) * 1.4,
                );
            }
            (
                [m.far, m.distant].map(|m| assets.add_mesh(m)),
                m.near.upload(assets),
                m.half,
                assets.add_mesh(sb.finish()),
                m.mid.map(|(body, mesh)| (assets.add_mesh(mesh), body)),
            )
        })
        .collect();
    // Through traffic, passing streets and turning circuits share the same signal clock.
    let mut cars = Vec::new();
    let mut rng = city::Rng::new(4242);
    let (mut sim, lane_cars) = traffic::routes(&mut rng);
    let (contact_mesh, contact_mat) = coachwork::footprint(assets);
    let mut footprints = Vec::new();
    for traffic::Spawn {
        lane,
        along,
        bus: coach,
    } in lane_cars
    {
        let ([far, distant], near, half_len, reflection, mid) = if coach {
            ([bus_mesh; 2], bus, 5.5, None, None)
        } else {
            let (far, near, len, reflection, mid) = fleet[rng.int(fleet.len() as u32) as usize];
            (far, near, len, Some(reflection), mid)
        };
        let gear = near;
        let id = sim.add(
            lane,
            along,
            traffic::Chassis {
                half: half_len,
                z: gear.z,
                track: gear.track_half,
            },
        );
        let entity = ctx.world.spawn((
            Transform::IDENTITY,
            Mesh3d(far),
            materials.finish(mid, true).clone(),
            VehicleLod {
                far,
                distant,
                near,
                mid,
                driver: Some(id),
                shadow: footprints.len(),
            },
        ));
        footprints.push(near.footprint(&Transform::IDENTITY));
        let reflection = reflection.map(|h| {
            let e = ctx.world.spawn((Transform::IDENTITY, Mesh3d(h), glow_mat.clone()));
            streaks.push(e);
            e
        });
        cars.push(Car { entity, reflection, id });
    }
    // Parked cars (no lights on).
    for (pos, yaw, seed) in parked.into_iter().take(1500) {
        let rot = Quat::from_rotation_y(yaw);
        let ([far, distant], near, _, _, mid) = fleet[seed as usize % fleet.len()];
        let t = Transform::from_xyz(pos.x, pos.y, pos.z).with_rotation(rot);
        ctx.world.spawn((
            t,
            Mesh3d(far),
            materials.finish(mid, false).clone(),
            VehicleLod {
                far,
                distant,
                near,
                mid,
                driver: None,
                shadow: footprints.len(),
            },
        ));
        footprints.push(near.footprint(&t));
    }
    // Hydrants, bins and benches (high-detail scans: only near the flythrough).
    let path: Vec<Vec3> = (0..flight::duration() as i32)
        .map(|t| flight::sample(t as f32).0)
        .collect();
    let near_path = |p: Vec3| path.iter().any(|q| q.distance_squared(p) < 70.0 * 70.0);
    let prop_models = [models.hydrant, models.trash, models.bench].map(|m| m.map(|m| m.upload(assets)));
    let mut counts = [0u32; 3];
    let caps = [150, 150, 100];
    for (kind, pos, yaw) in street_props {
        let k = kind as usize;
        let Some(model) = &prop_models[k] else {
            continue;
        };
        if counts[k] >= caps[k] || !near_path(pos) {
            continue;
        }
        counts[k] += 1;
        let t = Transform::from_xyz(pos.x, pos.y, pos.z).with_rotation(Quat::from_rotation_y(yaw));
        model.spawn(ctx.world, t);
    }

    // Pedestrians near the flythrough: the walking human (its frames shared by everyone) in
    // 16 outfits (a palette texture each), some under an umbrella.
    let ped_cap = match quality0 {
        GraphicsQuality::Low => 150,
        GraphicsQuality::Medium => 350,
        _ => 700,
    };
    let mut pedestrians = Vec::new();
    // (no pedestrian file: no pedestrians)
    if let (Some((frames, cycle)), Some((held, _))) = (people::walk_cycle(false), people::walk_cycle(true)) {
        let meshes: std::sync::Arc<Vec<MeshHandle>> =
            std::sync::Arc::new(frames.into_iter().map(|f| assets.add_mesh(f)).collect());
        // umbrella carriers walk with the right forearm raised, the shaft in that hand
        let held: std::sync::Arc<Vec<MeshHandle>> =
            std::sync::Arc::new(held.into_iter().map(|f| assets.add_mesh(f)).collect());
        let outfits: Vec<(Material, Option<MeshHandle>)> = (0..people::OUTFITS as u32)
            .map(|i| {
                let o = people::outfit(i);
                let tex = assets.add_image(people::outfit_palette(&o));
                let cloth = Material::color(Vec4::ONE)
                    .with_texture(tex)
                    .with_metallic_roughness(0.0, 0.85);
                (cloth, people::umbrella_mesh(&o).map(|m| assets.add_mesh(m)))
            })
            .collect();
        for w in walkers
            .into_iter()
            .filter(|w| path.iter().any(|q| q.distance_squared(w.origin) < 75.0 * 75.0))
        {
            if pedestrians.len() >= ped_cap {
                break;
            }
            let (cloth, umbrella) = &outfits[w.outfit as usize];
            let meshes = if umbrella.is_some() { &held } else { &meshes };
            let (p, yaw, phase) = people::pose(&w, 0.0, cycle);
            let frame = people::frame_index(phase, meshes.len());
            let entity = ctx.world.spawn((
                Transform::from_xyz(p.x, p.y, p.z).with_rotation(Quat::from_rotation_y(yaw)),
                Mesh3d(meshes[frame]),
                cloth.clone(),
            ));
            if let Some(u) = umbrella {
                ctx.world
                    .spawn((Transform::IDENTITY, Mesh3d(*u), cold.clone(), Parent(entity)));
            }
            sim.yield_to(&w);
            pedestrians.push(Pedestrian {
                entity,
                walker: w,
                meshes: meshes.clone(),
                cycle,
                frame,
            });
        }
    }

    // Particle effects: steam on the streets and roofs, drizzle and mist around the camera.
    let mut handles = Vec::new();
    {
        let reg = ctx.resources.expect_mut::<ParticleEffects>();
        for src in [effects::STEAM, effects::RAIN, effects::MIST] {
            match ParticleEffect::from_ron(src)
                .map_err(|e| e.to_string())
                .and_then(|fx| reg.add(fx).map_err(|e| e.to_string()))
            {
                Ok(h) => handles.push(h),
                Err(e) => eprintln!("city_demo: effect failed: {e}"),
            }
        }
    }
    let quality = ctx.resources.expect::<Demo>().quality.unwrap_or_default();
    let camera = ctx.resources.expect::<Demo>().camera;
    if handles.len() == 3 {
        let steam_count = match quality {
            GraphicsQuality::Low => 20,
            GraphicsQuality::Medium => 40,
            _ => 70,
        };
        for p in city.steam.iter().filter(|p| far_from_path(**p)).take(steam_count) {
            ctx.world.spawn((
                Transform::from_xyz(p.x, p.y, p.z),
                ParticleEmitter::new(handles[0]).with_prewarm(5.0),
            ));
        }
        // `CITY_RAIN=0`: no drizzle and mist (A/B captures)
        if let Some(cam) = camera.filter(|_| knob("CITY_RAIN", 1.0) > 0.5) {
            for (h, prewarm) in [(handles[1], 1.2), (handles[2], 8.0)] {
                let e = ctx
                    .world
                    .spawn((Transform::IDENTITY, ParticleEmitter::new(h).with_prewarm(prewarm)));
                let _ = ctx.world.insert_one(e, Parent(cam));
            }
        }
    }

    // The sky is the background and the light.
    // The HDRI's sun is turned to the streets' azimuth and lights the city with its elevation.
    let target_az = 18f32.to_radians();
    let (rot, sun_dir) = match sun {
        Some((az, el)) => (
            Quat::from_rotation_y(az - target_az),
            Vec3::new(el.cos() * target_az.sin(), el.sin(), -el.cos() * target_az.cos()),
        ),
        None => (Quat::IDENTITY, procgen::sun_direction()),
    };
    for (t, _) in ctx.world.query_mut::<(&mut Transform, &DirectionalLight)>() {
        *t = Transform::IDENTITY.looking_at(-sun_dir, Vec3::Y);
    }
    if let Some(cam) = camera {
        let mut env =
            EnvironmentLight::new(sky).with_intensity(knob("CITY_ENV_DIFFUSE", 0.53), knob("CITY_ENV_SPECULAR", 0.59));
        env.rotation = rot;
        let mut sb = Skybox::new(sky);
        sb.rotation = rot;
        sb.intensity = knob("CITY_SKY", 0.45);
        sb.ground = Some((Vec3::new(0.18, 0.295, 0.46) * knob("CITY_GROUND", 0.7), 0.07));
        let _ = ctx.world.insert(cam, (sb, env));
    }
    let contact = ctx
        .resources
        .expect_mut::<InstanceBuffers>()
        .insert(InstanceBuffer::from_vec(footprints, BufferUsage::Dynamic));
    ctx.world.spawn((InstancedMesh {
        mesh: contact_mesh,
        material: contact_mat,
        instances: contact,
    },));
    for ([x, z], trees) in groves {
        let min = Vec2::new(x as f32, z as f32) * lod::SQUARE;
        let instances = ctx
            .resources
            .expect_mut::<InstanceBuffers>()
            .insert(InstanceBuffer::from_vec(trees, BufferUsage::Static));
        for (meshes, material) in [(trunks, &bark), (crowns, &leaf_mat)] {
            ctx.world.spawn((
                InstancedMesh {
                    mesh: meshes[0],
                    material: material.clone(),
                    instances,
                },
                lod::SquareLod {
                    meshes,
                    min,
                    max: min + lod::SQUARE,
                },
            ));
        }
    }
    let d = ctx.resources.expect_mut::<Demo>();
    d.sky = Some(sky);
    d.spots = city.lights;
    d.signals_spots = city.signals;
    d.cars = cars;
    d.traffic = Some(sim);
    d.materials = Some(materials);
    d.contact = Some(contact);
    d.signals = signal_meshes;
    d.signal_phase = usize::MAX;
    if knob("CITY_DEBUG", 0.0) > 0.5 {
        for p in pedestrians.iter().take(6) {
            println!("ped at {:?} axis {:?}", p.walker.origin, p.walker.axis);
        }
    }
    d.walkers = pedestrians;
    d.streaks = streaks;
    d.streak_fade = 1.0;
    d.ripples = ripple_handles;
    d.dressed = 0;
}
