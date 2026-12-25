//! Direct calls: C# needs the answer in the same line.

use crate::words::{Reader, Writer};
use crate::{Bridge, commands, extension};
use serde_json::Value;
use space3d::core::SystemCtx;
use space3d::glam::Vec3;
use space3d::physics::{Physics, RayFilter};
use space3d_dotnet_scenes::SceneFile;
use space3d_dotnet_wire as wire;

pub fn answer(ctx: &mut SystemCtx, op: u32, request: &[u8]) -> Result<Vec<u8>, String> {
    let mut words = Reader(request);
    let mut reply = Writer::default();
    match op {
        wire::DESCRIBE => {
            let (path, from) = (words.text().ok_or("bad request")?, words.u32().ok_or("bad request")?);
            describe(ctx.resources.expect_mut::<Bridge>(), path, from as usize, &mut reply)?;
        }
        wire::RAYS => rays(ctx, &mut words, &mut reply).ok_or("bad request")?,
        wire::FLUSH => commands::run(ctx),
        _ => extension::with(ctx, |extension, ctx| extension.call(ctx, op, words, &mut reply))
            .flatten()
            .unwrap_or_else(|| Err(format!("there is no call {op}")))?,
    }
    Ok(reply.0)
}

/// The part of the description that begins at `from`.
fn describe(bridge: &mut Bridge, path: &str, from: usize, reply: &mut Writer) -> Result<(), String> {
    if from == 0 {
        let file = bridge.scene(path)?;
        bridge.loading.extend_from_slice(file.files());
        let mut all = Writer::default();
        describe_all(&file, path, &mut all)?;
        bridge.described = (path.into(), all.0);
    }
    let (of, all) = &bridge.described;
    let rest = all.get(from..).filter(|_| of == path).ok_or("bad request")?;
    reply.u32(all.len() as u32);
    let room = wire::CALL_BYTES as usize - reply.0.len();
    reply.0.extend(&rest[..rest.len().min(room)]);
    Ok(())
}

fn describe_all(file: &SceneFile, path: &str, reply: &mut Writer) -> Result<(), String> {
    reply.u32(file.entities().len() as u32);
    for entity in file.entities() {
        reply.text(&entity.name);
        reply.u32(entity.body.into());
        reply.floats(&entity.transform.translation.to_array());
        reply.floats(&entity.transform.rotation.to_array());
        reply.floats(&entity.transform.scale.to_array());
        reply.u32(entity.components.len() as u32);
        for (class, fields) in &entity.components {
            reply.text(class);
            reply.u32(fields.len() as u32);
            for (name, value) in fields {
                reply.text(name);
                put_value(reply, value).map_err(|err| format!("{path}: {class}.{name} {err}"))?;
            }
        }
    }
    Ok(())
}

fn put_value(reply: &mut Writer, value: &Value) -> Result<(), &'static str> {
    let number = |value: &Value| value.as_f64().map(|v| v as f32);
    match value {
        Value::Bool(yes) => {
            reply.u32(wire::VALUE_BOOL);
            reply.u32((*yes).into());
        }
        Value::Number(_) => {
            reply.u32(wire::VALUE_NUMBER);
            reply.floats(&[number(value).unwrap_or_default()]);
        }
        Value::String(text) => {
            reply.u32(wire::VALUE_TEXT);
            reply.text(text);
        }
        Value::Array(list) => {
            let list: Option<Vec<f32>> = list.iter().map(number).collect();
            let list = list.ok_or("must be a list of numbers")?;
            reply.u32(wire::VALUE_NUMBERS);
            reply.u32(list.len() as u32);
            reply.floats(&list);
        }
        _ => return Err("must be true, false, a number, text or a list of numbers"),
    }
    Ok(())
}

fn rays(ctx: &mut SystemCtx, words: &mut Reader, reply: &mut Writer) -> Option<()> {
    let physics = ctx.resources.get::<Physics>()?;
    let bridge = ctx.resources.get::<Bridge>()?;
    let count = words.u32()?;
    reply.u32(count);
    for _ in 0..count {
        let (origin, direction) = (Vec3::from(words.floats::<3>()?), Vec3::from(words.floats::<3>()?));
        let (longest, ignored) = (words.f32()?, words.u32()?);
        let filter = RayFilter {
            exclude: ignored.checked_sub(1).and_then(|slot| bridge.slots.at(slot)),
            ..Default::default()
        };
        let good = origin.is_finite() && direction.is_finite() && longest >= 0.0;
        let hit = if good {
            physics.raycast_with(origin, direction, longest, filter)
        } else {
            None
        };
        let (slot, generation) = match &hit {
            // A thing without a slot cannot be named; the hit still counts.
            Some(hit) => bridge
                .slots
                .of(ctx.world, hit.entity)
                .map_or((u32::MAX, 0), |(s, g)| (s + 1, g)),
            None => (0, 0),
        };
        reply.u32(slot);
        reply.u32(generation);
        let (distance, point, normal) = hit.map_or_else(Default::default, |hit| (hit.toi, hit.point, hit.normal));
        reply.floats(&[distance]);
        reply.floats(&point.to_array());
        reply.floats(&normal.to_array());
    }
    Some(())
}
