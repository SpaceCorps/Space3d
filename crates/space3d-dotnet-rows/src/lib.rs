//! Which entity is in which slot, and the way between entities and [`Row`]s.

use space3d::core::Transform;
use space3d::core::hecs::{Entity, World};
use space3d::glam::{Quat, Vec3};
use space3d::physics::Velocity;
use space3d_dotnet_wire::{self as wire, Row};

/// On every entity that C# can name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Slot(pub u32);

/// The entity in each slot. C# chooses the slots; a slot whose generation does not fit is refused.
#[derive(Debug, Default)]
pub struct Slots {
    list: Vec<Option<(Entity, u32)>>,
    /// Commands and rows for things that were gone already.
    pub stale: u64,
    /// Values that are no numbers, and were dropped.
    pub not_finite: u64,
}

impl Slots {
    /// Slots up to here can be in use.
    pub fn used(&self) -> u32 {
        self.list.len() as u32
    }

    /// Things that are there.
    pub fn count(&self) -> usize {
        self.list.iter().flatten().count()
    }

    /// Forget everything.
    pub fn clear(&mut self) {
        self.list.clear();
    }

    /// Put an entity into a slot. `false` when the slot is taken or out of range.
    pub fn put(&mut self, slot: u32, generation: u32, entity: Entity) -> bool {
        if slot >= wire::MAX_ROWS {
            return false;
        }
        if self.list.len() <= slot as usize {
            self.list.resize(slot as usize + 1, None);
        }
        let place = &mut self.list[slot as usize];
        let free = place.is_none();
        if free {
            *place = Some((entity, generation));
        }
        free
    }

    /// Whatever is in this slot now.
    pub fn at(&self, slot: u32) -> Option<Entity> {
        (*self.list.get(slot as usize)?).map(|(entity, _)| entity)
    }

    /// The entity of a handle; an old handle is counted.
    pub fn get(&mut self, slot: u32, generation: u32) -> Option<Entity> {
        match self.list.get(slot as usize) {
            Some(Some((entity, current))) if *current == generation => Some(*entity),
            _ => {
                self.stale += 1;
                None
            }
        }
    }

    /// Take the entity out of its slot.
    pub fn take(&mut self, slot: u32, generation: u32) -> Option<Entity> {
        let entity = self.get(slot, generation)?;
        self.list[slot as usize] = None;
        Some(entity)
    }

    /// Slot and generation of an entity.
    pub fn of(&self, world: &World, entity: Entity) -> Option<(u32, u32)> {
        let slot = world.get::<&Slot>(entity).ok()?.0;
        let (_, generation) = (*self.list.get(slot as usize)?)?;
        Some((slot, generation))
    }

    /// Write the row of every thing.
    pub fn pack(&self, world: &mut World, rows: &mut [Row]) {
        for (row, place) in rows.iter_mut().zip(&self.list) {
            if place.is_none() {
                row.flags = 0;
            }
        }
        for (slot, transform, velocity) in world.query_mut::<(&Slot, &Transform, Option<&Velocity>)>() {
            let Some(Some((_, generation))) = self.list.get(slot.0 as usize) else {
                continue;
            };
            rows[slot.0 as usize] = row(transform, velocity, *generation);
        }
    }

    /// Read back what C# changed, and only that: physics takes every difference as a teleport.
    pub fn apply(&mut self, world: &mut World, rows: &mut [Row]) {
        // One walk over the world, as `pack` does: a lookup for each changed row costs several times as much when
        // most things moved.
        for (entity, slot, transform, velocity) in
            world.query_mut::<(Entity, &Slot, &mut Transform, Option<&mut Velocity>)>()
        {
            let Some(row) = rows.get_mut(slot.0 as usize) else {
                continue;
            };
            if row.changed == 0 || self.list.get(slot.0 as usize) != Some(&Some((entity, row.generation))) {
                continue;
            }
            let changed = std::mem::take(&mut row.changed);
            let mut set = |bit: u32, value: [f32; 3], target: &mut Vec3| {
                if changed & bit == 0 {
                } else if value.iter().all(|v| v.is_finite()) {
                    *target = value.into();
                } else {
                    self.not_finite += 1;
                }
            };
            set(wire::CHANGED_POSITION, row.position, &mut transform.translation);
            set(wire::CHANGED_SCALE, row.scale, &mut transform.scale);
            if let Some(velocity) = velocity {
                set(wire::CHANGED_VELOCITY, row.velocity, &mut velocity.linear);
                set(wire::CHANGED_SPIN, row.spin, &mut velocity.angular);
            }
            if changed & wire::CHANGED_ROTATION != 0 {
                let rotation = Quat::from_array(row.rotation);
                if rotation.is_finite() && rotation.length_squared() > 1e-12 {
                    transform.rotation = rotation.normalize();
                } else {
                    self.not_finite += 1;
                }
            }
        }
        // What is still marked was written for a thing that is gone, which `get` counts, or one without a place.
        for (slot, row) in rows.iter_mut().enumerate() {
            if std::mem::take(&mut row.changed) != 0 {
                let _ = self.get(slot as u32, row.generation);
            }
        }
    }
}

/// The row of one thing.
pub fn row(transform: &Transform, velocity: Option<&Velocity>, generation: u32) -> Row {
    let moving = velocity.copied().unwrap_or_default();
    Row {
        position: transform.translation.to_array(),
        flags: wire::ALIVE | if velocity.is_some() { wire::BODY } else { 0 },
        rotation: transform.rotation.to_array(),
        scale: transform.scale.to_array(),
        changed: 0,
        velocity: moving.linear.to_array(),
        generation,
        spin: moving.angular.to_array(),
        spare: 0,
    }
}
