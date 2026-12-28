//! What C# asked for, done in the order it asked.

use crate::hud::Text;
use crate::words::Reader;
use crate::{Bridge, action_name, extension, keys};
use space3d::audio::{Audio, PlayParams};
use space3d::core::SystemCtx;
use space3d::glam::Vec3;
use space3d::platform::ActionMap;
use space3d::render::{AmbientLight, RenderAssets};
use space3d::tracing;
use space3d_dotnet_rows::Slot;
use space3d_dotnet_wire as wire;

pub fn run(ctx: &mut SystemCtx) {
    let bytes = ctx.resources.expect_mut::<Bridge>().region.take_commands();
    let mut words = Reader(&bytes);
    while let Some(first) = words.u32() {
        let (op, length) = (first & 0xffff, (first >> 16) as usize * 4);
        let Some((arguments, rest)) = words.0.split_at_checked(length) else {
            tracing::error!("a command of C# is cut off");
            return;
        };
        words = Reader(rest);
        if one(ctx, op, Reader(arguments)).is_none() {
            tracing::error!("command {op} of C# has bad arguments");
        }
    }
}

fn one(ctx: &mut SystemCtx, op: u32, mut words: Reader) -> Option<()> {
    match op {
        wire::SPAWN => {
            let path = words.text()?;
            let placed = words.u32()? != 0;
            let at = Vec3::from(words.floats::<3>()?);
            let slots: Option<Vec<_>> = (0..words.u32()?).map(|_| Some((words.u32()?, words.u32()?))).collect();
            if let Err(err) = spawn(ctx, path, if placed { at } else { Vec3::ZERO }, &slots?) {
                ctx.resources.expect_mut::<Bridge>().problem(format!("{path}: {err}"));
            }
        }
        wire::DESPAWN => {
            let (slot, generation) = (words.u32()?, words.u32()?);
            if let Some(entity) = ctx.resources.expect_mut::<Bridge>().slots.take(slot, generation) {
                space3d_dotnet_scenes::despawn(ctx.world, entity);
            }
        }
        wire::COLOUR => {
            let (slot, generation, colour) = (words.u32()?, words.u32()?, words.floats::<4>()?);
            if let Some(entity) = ctx.resources.expect_mut::<Bridge>().slots.get(slot, generation) {
                space3d_dotnet_scenes::paint(ctx.world, entity, colour);
            }
        }
        wire::SOUND => {
            let (path, volume, pitch) = (words.text()?, words.f32()?, words.f32()?);
            let sound = ctx.resources.expect_mut::<Bridge>().sound(path);
            match sound {
                Ok(sound) => {
                    if let Some(audio) = ctx.resources.get_mut::<Audio>() {
                        let id = audio.play(&sound, PlayParams::sfx().volume(volume).pitch(pitch.into()));
                        ctx.resources.expect_mut::<Bridge>().playing.push(id);
                    }
                    ctx.resources.expect_mut::<Bridge>().numbers.sounds += 1.0;
                }
                Err(err) => ctx
                    .resources
                    .expect_mut::<Bridge>()
                    .problem(format!("{path} cannot be played: {err}")),
            }
        }
        wire::TEXT => {
            let (name, value) = (words.text()?, words.text()?);
            let (corner, size, colour) = (words.u32()?, words.f32()?, words.floats::<4>()?);
            let texts = &mut ctx.resources.expect_mut::<Bridge>().texts;
            if value.is_empty() {
                texts.remove(name);
            } else {
                let size = if size.is_finite() { size.clamp(4.0, 400.0) } else { 16.0 };
                texts.insert(
                    name.into(),
                    Text {
                        value: value.into(),
                        corner,
                        size,
                        colour,
                    },
                );
            }
        }
        wire::BIND => {
            let (action, part, name) = (words.u32()?, words.u32()?, words.text()?);
            let bridge = ctx.resources.expect_mut::<Bridge>();
            bridge.bound = bridge.bound.max(action.saturating_add(1).min(wire::MAX_ACTIONS));
            if part == wire::PART_DRAG {
                bridge.dragged |= 1u32.checked_shl(action)?;
            } else if let Some(binding) = keys::binding(name) {
                let map = ctx.resources.expect_mut::<ActionMap>();
                map.bind(action_name(action, part), binding);
            } else {
                tracing::error!("there is no key or button {name}");
            }
        }
        wire::AMBIENT => {
            let color = Vec3::from(words.floats::<3>()?);
            ctx.resources.insert(AmbientLight {
                color,
                intensity: words.f32()?,
            });
        }
        wire::SCREEN_BUTTON => {
            let (action, corner, label) = (words.u32()?, words.u32()?, words.text()?);
            if action >= wire::MAX_ACTIONS {
                return None;
            }
            let bridge = ctx.resources.expect_mut::<Bridge>();
            bridge.bound = bridge.bound.max(action + 1);
            bridge.buttons.set(action, label, corner);
        }
        wire::QUIT => ctx.resources.expect_mut::<Bridge>().quit = true,
        wire::LOG => match (words.u32()?, words.text()?) {
            (0, line) => tracing::info!("{line}"),
            (1, line) => tracing::warn!("{line}"),
            (_, line) => tracing::error!("{line}"),
        },
        _ => return extension::command(ctx, op, words),
    }
    Some(())
}

fn spawn(ctx: &mut SystemCtx, path: &str, moved: Vec3, slots: &[(u32, u32)]) -> Result<(), String> {
    let world = &mut *ctx.world;
    ctx.resources.scope::<Bridge, _>(|resources, bridge| {
        let file = bridge.scene(path)?;
        let assets = resources.get_mut::<RenderAssets>();
        let new = space3d_dotnet_scenes::spawn(&file, moved, world, &bridge.registry, assets, &mut bridge.meshes)?;
        if new.len() != slots.len() {
            return Err(format!("C# counted {} things and there are {}", slots.len(), new.len()));
        }
        for (&entity, &(slot, generation)) in new.iter().zip(slots) {
            if bridge.slots.put(slot, generation, entity) {
                let _ = world.insert_one(entity, Slot(slot));
            } else {
                space3d_dotnet_scenes::despawn(world, entity);
                return Err(format!("slot {slot} is not free"));
            }
        }
        Ok(())
    })
}
