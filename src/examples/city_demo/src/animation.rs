//! Pedestrian and vehicle movement, puddle ripples and street lighting.

use super::*;

pub(super) fn pedestrians(ctx: &mut SystemCtx) {
    let d = ctx.resources.expect_mut::<Demo>();
    let time = d.time;
    for p in &mut d.walkers {
        let (pos, yaw, phase) = people::pose(&p.walker, time, p.cycle);
        let frame = people::frame_index(phase, p.meshes.len());
        if let Ok(mut t) = ctx.world.get::<&mut Transform>(p.entity) {
            t.translation = pos;
            t.rotation = Quat::from_rotation_y(yaw);
        }
        if frame != p.frame {
            p.frame = frame;
            if let Ok(mut m) = ctx.world.get::<&mut Mesh3d>(p.entity) {
                m.0 = p.meshes[frame];
            }
        }
    }
}

/// Plays the ripple frames on every puddle.
pub(super) fn ripples(ctx: &mut SystemCtx) {
    let d = ctx.resources.expect_mut::<Demo>();
    if d.ripples.is_empty() {
        return;
    }
    let frame = (d.time * foliage::RIPPLE_FPS) as usize % d.ripples.len();
    if frame == d.ripple_frame {
        return;
    }
    d.ripple_frame = frame;
    let tex = d.ripples[frame];
    for (m, _) in ctx.world.query_mut::<(&mut Material, &Puddle)>() {
        m.normal_texture = Some(tex);
    }
}

/// Steps the traffic to the demo's time and switches the signals to the phase showing.
pub(super) fn traffic(ctx: &mut SystemCtx) {
    let d = ctx.resources.expect_mut::<Demo>();
    let time = d.time;
    let phase = city::signal_phase(time);
    if phase != d.signal_phase {
        d.signal_phase = phase;
        for (e, meshes) in &d.signals {
            if let Ok(mut m) = ctx.world.get::<&mut Mesh3d>(*e) {
                m.0 = meshes[phase];
            }
        }
    }
    let Some(sim) = d.traffic.as_mut() else {
        return;
    };
    sim.advance_to(time);
    for c in &d.cars {
        let (p, yaw) = sim.pose(c.id, time);
        // Keep the reflection on the road as the chassis rolls and pitches.
        for e in std::iter::once(c.entity).chain(c.reflection) {
            if let Ok(mut t) = ctx.world.get::<&mut Transform>(e) {
                t.translation = p;
                t.rotation = Quat::from_rotation_y(yaw);
            }
        }
    }
    let Some(cam_pos) = d
        .camera
        .and_then(|e| ctx.world.get::<&Transform>(e).ok().map(|t| t.translation))
    else {
        return;
    };
    let Some(materials) = &d.materials else { return };
    let mut shadows = Vec::with_capacity(d.cars.len());
    let mut draws = Vec::with_capacity(d.vehicle_parts.len());
    let low = d.quality == Some(GraphicsQuality::Low);
    let radius = if low { 24.0 } else { 48.0 };
    for (t, mesh, lod) in ctx.world.query_mut::<(&mut Transform, &mut Mesh3d, &VehicleLod)>() {
        let d2 = t.translation.distance_squared(cam_pos);
        let model = lod.near;
        let material = materials.finish(lod.mid, lod.driver.is_some());
        // Hysteresis only affects geometry. Paint, shading, indicators and
        // chassis are invariant across distances, including on parked cars.
        let limit = if mesh.0 == model.body { radius + 6. } else { radius };
        let rolling = lod.far == model.body || d2 < limit * limit;
        let mid_limit = if mesh.0 == lod.far || mesh.0 == lod.distant {
            radius * 2.
        } else {
            radius * 2. + 10.
        };
        let distant_limit = if mesh.0 == lod.distant {
            crate::lod::CARS_DISTANT - 10.
        } else {
            crate::lod::CARS_DISTANT
        };
        mesh.0 = if rolling {
            model.body
        } else if let Some((mid, _)) = lod.mid
            && d2 < mid_limit * mid_limit
        {
            mid
        } else if d2 < distant_limit * distant_limit {
            lod.far
        } else {
            lod.distant
        };
        if lod.driver.is_some() {
            shadows.push((lod.shadow, model.footprint(t)));
        }
        if rolling {
            let ride = lod.driver.map(|i| sim.ride(i, time));
            for (i, wheel) in model.wheels.into_iter().enumerate() {
                let (distance, curvature, ground) = ride
                    .as_ref()
                    .map_or((0., 0., 0.), |r| (r.distance[i], r.curvature, r.ground[i]));
                draws.push((model.wheel(t, i, distance, curvature, ground), Mesh3d(wheel), material));
            }
            if let Some(r) = ride {
                t.translation.y += r.body.x;
                t.rotation *= Quat::from_rotation_x(r.body.y) * Quat::from_rotation_z(r.body.z);
            }
        }
        if d2 < 95. * 95.
            && let Some(side) = lod.driver.and_then(|id| sim.indicator(id, time))
        {
            draws.push((*t, Mesh3d(model.indicators[side]), &materials.amber));
        }
    }
    // Reuse a small pool as the camera moves. Wheels and bodies are submitted
    // in the same update so transforms and shadows never lag a frame.
    for e in d.vehicle_parts.drain(draws.len().min(d.vehicle_parts.len())..) {
        let _ = ctx.world.despawn(e);
    }
    for (i, (pose, wheel, material)) in draws.into_iter().enumerate() {
        if let Some(&e) = d.vehicle_parts.get(i) {
            if let Ok((t, m, mat)) = ctx
                .world
                .query_one_mut::<(&mut Transform, &mut Mesh3d, &mut Material)>(e)
            {
                *t = pose;
                if m.0 != wheel.0 || *mat != *material {
                    *m = wheel;
                    *mat = material.clone();
                }
            }
        } else {
            d.vehicle_parts.push(ctx.world.spawn((pose, wheel, material.clone())));
        }
    }
    if let Some(handle) = d.contact
        && let Some(buf) = ctx
            .resources
            .expect_mut::<InstanceBuffers>()
            .get_mut::<InstanceTransform>(handle)
    {
        for (index, shadow) in shadows {
            buf.set(index, shadow);
        }
    }
}

/// Hand the lamps, signals, signs and car headlights nearest the camera to the real lights,
/// fading them in and out so none pops.
pub(super) fn street_lights(ctx: &mut SystemCtx) {
    let dt = ctx.time().delta_secs();
    let d = ctx.resources.expect_mut::<Demo>();
    let Some(cam) = d.camera else {
        return;
    };
    let Ok(cam_pos) = ctx.world.get::<&Transform>(cam).map(|t| t.translation) else {
        return;
    };
    let lamp_scale = knob("CITY_LAMPS", 1.0);
    // candidates: (id, distance², spot)
    let mut cands: Vec<(u32, f32, LightSpot)> = Vec::new();
    for (i, s) in d.spots.iter().enumerate() {
        let d2 = s.pos.distance_squared(cam_pos);
        if d2 < 110.0 * 110.0 {
            cands.push((i as u32, d2, *s));
        }
    }
    let (sz, sx) = city::SIGNAL_PHASES[city::signal_phase(d.time)];
    for (i, &(red, along_z)) in d.signals_spots.iter().enumerate() {
        let state = if along_z { sz } else { sx };
        let pos = red - Vec3::Y * (0.36 * state as f32);
        let d2 = pos.distance_squared(cam_pos);
        if d2 < 110.0 * 110.0 {
            cands.push((
                3_000_000 + i as u32,
                d2,
                LightSpot {
                    pos,
                    color: city::signal_color(state),
                    intensity: 3.0,
                    range: 11.0,
                },
            ));
        }
    }
    let sim = d.traffic.as_ref();
    for (i, c) in d.cars.iter().enumerate() {
        let Some(sim) = sim else {
            break;
        };
        let (p, yaw) = sim.pose(c.id, d.time);
        let half_len = sim.half_len(c.id);
        if p.distance_squared(cam_pos) > 90.0 * 90.0 {
            continue;
        }
        let fwd = Vec3::new(yaw.sin(), 0.0, yaw.cos());
        let head = p + fwd * (half_len + 1.8) + Vec3::Y * 0.8;
        cands.push((
            1_000_000 + i as u32,
            head.distance_squared(cam_pos),
            LightSpot {
                pos: head,
                color: Vec3::new(1.0, 0.9, 0.72),
                intensity: 7.0,
                range: 17.0,
            },
        ));
        let tail = p - fwd * (half_len + 0.6) + Vec3::Y * 0.7;
        cands.push((
            2_000_000 + i as u32,
            tail.distance_squared(cam_pos) + 400.0,
            LightSpot {
                pos: tail,
                color: Vec3::new(1.0, 0.06, 0.03),
                intensity: 1.6,
                range: 6.0,
            },
        ));
    }
    // Rank by distance discounted by reach and keep the best 14.
    cands.sort_by(|a, b| {
        let ka = a.1.sqrt() - a.2.range * 0.6;
        let kb = b.1.sqrt() - b.2.range * 0.6;
        ka.total_cmp(&kb)
    });
    cands.truncate(14);
    let mut taken = vec![false; cands.len()];
    for slot in &mut d.slots {
        if let Some(id) = slot.id {
            match cands.iter().position(|c| c.0 == id) {
                Some(k) => taken[k] = true,
                None => {
                    slot.fade = (slot.fade - dt * 3.0).max(0.0);
                    if slot.fade <= 0.0 {
                        slot.id = None;
                    }
                }
            }
        }
    }
    for (k, c) in cands.iter().enumerate() {
        if taken[k] {
            continue;
        }
        if let Some(slot) = d.slots.iter_mut().find(|s| s.id.is_none()) {
            slot.id = Some(c.0);
            slot.fade = 0.0;
        }
    }
    for slot in &mut d.slots {
        let spot = slot.id.and_then(|id| cands.iter().find(|c| c.0 == id));
        let Ok((t, l)) = ctx
            .world
            .query_one_mut::<(&mut Transform, &mut PointLight)>(slot.entity)
        else {
            continue;
        };
        if let Some(c) = spot {
            slot.fade = (slot.fade + dt * 3.0).min(1.0);
            let f = slot.fade * slot.fade * (3.0 - 2.0 * slot.fade);
            t.translation = c.2.pos;
            l.color = c.2.color;
            l.intensity = c.2.intensity * lamp_scale * f;
            l.range = c.2.range;
        } else if slot.id.is_none() {
            l.intensity = 0.0;
            t.translation.y = -500.0;
        } else {
            // leaving: its fade runs down (the light stays where it was)
            l.intensity *= 0.92;
        }
    }
}
