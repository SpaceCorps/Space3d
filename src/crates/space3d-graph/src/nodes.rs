//! The built-in node library (see `src/docs/visual-scripting.md` for the list).

use crate::registry::{EventSource, Flow, NodeDef, NodeRegistry, PureCtx};
use crate::runtime::{EntityVars, GraphActions, GraphLog, GraphPrefabs, GraphSound};
use crate::value::{PinType, Value};
use space3d_core::glam::{EulerRot, Quat, Vec3};
use space3d_core::{Events, Name, Time, Transform};
use space3d_scene::ComponentRegistry;

use PinType::{Any, Bool, Entity as Ent, Float, Int, String as Str, Vec3 as V3};

fn math2(kind: &str, title: &str, ty: PinType, f: fn(&Value, &Value) -> Value) -> NodeDef {
    NodeDef::pure(kind, title, "Math", move |c: &mut PureCtx| {
        let v = f(c.input(0), c.input(1));
        c.set(0, v);
        Ok(())
    })
    .input("a", ty)
    .input("b", ty)
    .output("result", ty)
}

fn cmp(kind: &str, title: &str, f: fn(f64, f64) -> bool) -> NodeDef {
    NodeDef::pure(kind, title, "Logic", move |c: &mut PureCtx| {
        let v = f(c.input(0).as_f64(), c.input(1).as_f64());
        c.set(0, Value::Bool(v));
        Ok(())
    })
    .input("a", Float)
    .input("b", Float)
    .output("result", Bool)
}

/// Register every built-in node.
pub fn register_builtins(r: &mut NodeRegistry) {
    // ---- Events
    r.register(
        NodeDef::event("event.start", "On Start", EventSource::Start).doc("Runs once, on the script's first tick."),
    );
    r.register(
        NodeDef::event("event.tick", "On Tick", EventSource::Tick)
            .output("tick", Int)
            .doc("Runs every fixed tick (last, after the other events)."),
    );
    r.register(
        NodeDef::event("event.action", "On Action", EventSource::Action)
            .input_default("action", Str, Value::String("interact".into()))
            .doc("Runs when the input action is pressed (GraphActions)."),
    );
    for (kind, title, sensor, started) in [
        ("event.trigger_enter", "On Trigger Enter", true, true),
        ("event.trigger_exit", "On Trigger Exit", true, false),
        ("event.collision_enter", "On Collision", false, true),
        ("event.collision_exit", "On Collision End", false, false),
    ] {
        r.register(
            NodeDef::event(kind, title, EventSource::Collision { sensor, started })
                .output("other", Ent)
                .doc("Runs when this entity's collider touches (or a trigger overlaps) another."),
        );
    }
    r.register(
        NodeDef::event("event.custom", "On Event", EventSource::Custom)
            .input_default("name", Str, Value::String("my_event".into()))
            .output("payload", Any)
            .output("sender", Ent)
            .doc("Runs when a custom event with this name arrives (the tick after it was sent)."),
    );
    r.register(
        NodeDef::exec("event.send", "Send Event", "Events", |c| {
            let name = c.input(0).as_string();
            let payload = c.input(1).clone();
            let target = match c.input(2) {
                Value::None => None,
                v => v.as_entity(c.me),
            };
            c.resources
                .init::<crate::GraphEvents>()
                .send_from(&name, payload, target, Some(c.me));
            Ok(Flow::Then(0))
        })
        .input_default("name", Str, Value::String("my_event".into()))
        .input("payload", Any)
        .input_default("target", Ent, Value::None)
        .doc("Send a custom event to `target`, or to every script when unconnected."),
    );

    // ---- Flow
    r.register(
        NodeDef::exec("flow.branch", "Branch", "Flow", |c| {
            Ok(Flow::Then(if c.input(0).as_bool() { 0 } else { 1 }))
        })
        .input("condition", Bool)
        .exec_outs(&["true", "false"])
        .doc("Continue on `true` or `false`."),
    );
    r.register(
        NodeDef::exec("flow.sequence", "Sequence", "Flow", |_| Ok(Flow::All))
            .exec_outs(&["then 0", "then 1", "then 2"])
            .doc("Run each output in order (each chain to its end)."),
    );
    r.register(
        NodeDef::exec("flow.delay", "Delay", "Flow", |c| {
            if c.state.as_bool() {
                return Ok(Flow::Stop); // already waiting
            }
            *c.state = Value::Bool(true);
            Ok(Flow::Wait {
                ticks: c.input(0).as_i64().max(1) as u64,
                out: 0,
            })
        })
        .input_default("ticks", Int, Value::Int(60))
        .doc("Continue after N fixed ticks (ignored while already waiting)."),
    );
    r.register(
        NodeDef::exec("flow.do_once", "Do Once", "Flow", |c| {
            if c.exec_in == 1 {
                *c.state = Value::None;
                return Ok(Flow::Stop);
            }
            if c.state.as_bool() {
                return Ok(Flow::Stop);
            }
            *c.state = Value::Bool(true);
            Ok(Flow::Then(0))
        })
        .doc("Pass the first time only (until `reset`)."),
    );
    if let Some(d) = r.get("flow.do_once").cloned() {
        let mut d = (*d).clone();
        d.exec_in = vec!["in".into(), "reset".into()];
        r.register(d);
    }

    // ---- Math
    r.register(math2("math.add", "Add", Float, |a, b| {
        Value::Float(a.as_f64() + b.as_f64())
    }));
    r.register(math2("math.sub", "Subtract", Float, |a, b| {
        Value::Float(a.as_f64() - b.as_f64())
    }));
    r.register(math2("math.mul", "Multiply", Float, |a, b| {
        Value::Float(a.as_f64() * b.as_f64())
    }));
    r.register(
        NodeDef::pure("math.div", "Divide", "Math", |c| {
            let b = c.input(1).as_f64();
            if b == 0.0 {
                return Err("division by zero".into());
            }
            let v = c.input(0).as_f64() / b;
            c.set(0, Value::Float(v));
            Ok(())
        })
        .input("a", Float)
        .input_default("b", Float, Value::Float(1.0))
        .output("result", Float),
    );
    r.register(math2("math.min", "Min", Float, |a, b| {
        Value::Float(a.as_f64().min(b.as_f64()))
    }));
    r.register(math2("math.max", "Max", Float, |a, b| {
        Value::Float(a.as_f64().max(b.as_f64()))
    }));
    r.register(math2("math.add_int", "Add Int", Int, |a, b| {
        Value::Int(a.as_i64().wrapping_add(b.as_i64()))
    }));
    r.register(math2("math.sub_int", "Subtract Int", Int, |a, b| {
        Value::Int(a.as_i64().wrapping_sub(b.as_i64()))
    }));
    r.register(
        NodeDef::pure("math.lerp", "Lerp", "Math", |c| {
            let (a, b, t) = (c.input(0).as_f64(), c.input(1).as_f64(), c.input(2).as_f64());
            c.set(0, Value::Float(a + (b - a) * t));
            Ok(())
        })
        .input("a", Float)
        .input("b", Float)
        .input("t", Float)
        .output("result", Float),
    );
    r.register(math2("vec3.add", "Vec3 Add", V3, |a, b| {
        Value::vec3(a.as_vec3() + b.as_vec3())
    }));
    r.register(math2("vec3.sub", "Vec3 Subtract", V3, |a, b| {
        Value::vec3(a.as_vec3() - b.as_vec3())
    }));
    r.register(
        NodeDef::pure("vec3.scale", "Vec3 Scale", "Math", |c| {
            let v = c.input(0).as_vec3() * c.input(1).as_f64() as f32;
            c.set(0, Value::vec3(v));
            Ok(())
        })
        .input("v", V3)
        .input_default("s", Float, Value::Float(1.0))
        .output("result", V3),
    );
    r.register(
        NodeDef::pure("vec3.make", "Make Vec3", "Math", |c| {
            let v = Vec3::new(
                c.input(0).as_f64() as f32,
                c.input(1).as_f64() as f32,
                c.input(2).as_f64() as f32,
            );
            c.set(0, Value::vec3(v));
            Ok(())
        })
        .input("x", Float)
        .input("y", Float)
        .input("z", Float)
        .output("v", V3),
    );
    r.register(
        NodeDef::pure("vec3.break", "Break Vec3", "Math", |c| {
            let v = c.input(0).as_vec3();
            for (i, x) in v.to_array().into_iter().enumerate() {
                c.set(i, Value::Float(x.into()));
            }
            Ok(())
        })
        .input("v", V3)
        .output("x", Float)
        .output("y", Float)
        .output("z", Float),
    );
    r.register(
        NodeDef::pure("vec3.distance", "Distance", "Math", |c| {
            let d = c.input(0).as_vec3().distance(c.input(1).as_vec3());
            c.set(0, Value::Float(d.into()));
            Ok(())
        })
        .input("a", V3)
        .input("b", V3)
        .output("result", Float),
    );

    // ---- Logic
    r.register(cmp("logic.greater", "Greater", |a, b| a > b));
    r.register(cmp("logic.less", "Less", |a, b| a < b));
    r.register(cmp("logic.greater_eq", "Greater or Equal", |a, b| a >= b));
    r.register(
        NodeDef::pure("logic.equal", "Equal", "Logic", |c| {
            let v = c.input(0).loose_eq(c.input(1));
            c.set(0, Value::Bool(v));
            Ok(())
        })
        .input("a", Any)
        .input("b", Any)
        .output("result", Bool),
    );
    r.register(math2("logic.and", "And", Bool, |a, b| {
        Value::Bool(a.as_bool() && b.as_bool())
    }));
    r.register(math2("logic.or", "Or", Bool, |a, b| {
        Value::Bool(a.as_bool() || b.as_bool())
    }));
    r.register(
        NodeDef::pure("logic.not", "Not", "Logic", |c| {
            let v = !c.input(0).as_bool();
            c.set(0, Value::Bool(v));
            Ok(())
        })
        .input("a", Bool)
        .output("result", Bool),
    );
    r.register(
        NodeDef::pure("logic.select", "Select", "Logic", |c| {
            let v = if c.input(0).as_bool() { c.input(1) } else { c.input(2) }.clone();
            c.set(0, v);
            Ok(())
        })
        .input("condition", Bool)
        .input("if true", Any)
        .input("if false", Any)
        .output("result", Any),
    );

    // ---- Variables
    r.register(
        NodeDef::pure("var.get", "Get Variable", "Variables", |c| {
            let name = c.input(0).as_string();
            let v = c.vars.get(&name).cloned().unwrap_or_default();
            c.set(0, v);
            Ok(())
        })
        .input_default("name", Str, Value::String("score".into()))
        .output("value", Any),
    );
    r.register(
        NodeDef::exec("var.set", "Set Variable", "Variables", |c| {
            let (name, v) = (c.input(0).as_string(), c.input(1).clone());
            c.vars.insert(name, v.clone());
            c.set(0, v);
            Ok(Flow::Then(0))
        })
        .input_default("name", Str, Value::String("score".into()))
        .input("value", Any)
        .output("value", Any),
    );
    r.register(
        NodeDef::exec("var.add", "Add To Variable", "Variables", |c| {
            let name = c.input(0).as_string();
            let cur = c.vars.get(&name).cloned().unwrap_or(Value::Int(0));
            let v = match (&cur, c.input(1)) {
                (Value::Int(a), Value::Int(b)) => Value::Int(a.wrapping_add(*b)),
                (a, b) => Value::Float(a.as_f64() + b.as_f64()),
            };
            c.vars.insert(name, v.clone());
            c.set(0, v);
            Ok(Flow::Then(0))
        })
        .input_default("name", Str, Value::String("score".into()))
        .input_default("amount", Any, Value::Int(1))
        .output("value", Any),
    );
    r.register(
        NodeDef::pure("var.get_entity", "Get Entity Var", "Variables", |c| {
            let name = c.input(1).as_string();
            let v = c
                .entity(0)
                .and_then(|e| c.world.get::<&EntityVars>(e).ok().and_then(|v| v.0.get(&name).cloned()))
                .unwrap_or_default();
            c.set(0, v);
            Ok(())
        })
        .input("entity", Ent)
        .input_default("name", Str, Value::String("health".into()))
        .output("value", Any),
    );
    r.register(
        NodeDef::exec("var.set_entity", "Set Entity Var", "Variables", |c| {
            let e = c.entity(0).ok_or("no entity")?;
            let (name, v) = (c.input(1).as_string(), c.input(2).clone());
            if !c.world.contains(e) {
                return Err("entity does not exist".into());
            }
            if let Ok(mut vars) = c.world.get::<&mut EntityVars>(e) {
                vars.0.insert(name, v);
            } else {
                let mut vars = EntityVars::default();
                vars.0.insert(name, v);
                c.world.insert_one(e, vars).map_err(|e| e.to_string())?;
            }
            Ok(Flow::Then(0))
        })
        .input("entity", Ent)
        .input_default("name", Str, Value::String("health".into()))
        .input("value", Any),
    );

    // ---- Transform / entities
    r.register(
        NodeDef::pure("transform.get", "Get Transform", "Transform", |c| {
            let e = c.entity(0).ok_or("no entity")?;
            let t = *c.world.get::<&Transform>(e).map_err(|_| "entity has no Transform")?;
            let (y, x, z) = t.rotation.to_euler(EulerRot::YXZ);
            c.set(0, Value::vec3(t.translation));
            c.set(1, Value::vec3(Vec3::new(x, y, z) * (180.0 / std::f32::consts::PI)));
            c.set(2, Value::vec3(t.scale));
            Ok(())
        })
        .input("entity", Ent)
        .output("position", V3)
        .output("rotation", V3)
        .output("scale", V3)
        .doc("Position, rotation (Euler degrees, YXZ) and scale."),
    );
    r.register(
        NodeDef::exec("transform.set_position", "Set Position", "Transform", |c| {
            let e = c.entity(0).ok_or("no entity")?;
            let p = c.input(1).as_vec3();
            let mut t = c
                .world
                .get::<&mut Transform>(e)
                .map_err(|_| "entity has no Transform")?;
            t.translation = p;
            Ok(Flow::Then(0))
        })
        .input("entity", Ent)
        .input("position", V3),
    );
    r.register(
        NodeDef::exec("transform.set_rotation", "Set Rotation", "Transform", |c| {
            let e = c.entity(0).ok_or("no entity")?;
            let d = c.input(1).as_vec3() * (std::f32::consts::PI / 180.0);
            let mut t = c
                .world
                .get::<&mut Transform>(e)
                .map_err(|_| "entity has no Transform")?;
            t.rotation = Quat::from_euler(EulerRot::YXZ, d.y, d.x, d.z);
            Ok(Flow::Then(0))
        })
        .input("entity", Ent)
        .input("degrees", V3),
    );
    r.register(
        NodeDef::exec("transform.set_scale", "Set Scale", "Transform", |c| {
            let e = c.entity(0).ok_or("no entity")?;
            let s = c.input(1).as_vec3();
            let mut t = c
                .world
                .get::<&mut Transform>(e)
                .map_err(|_| "entity has no Transform")?;
            t.scale = s;
            Ok(Flow::Then(0))
        })
        .input("entity", Ent)
        .input_default("scale", V3, Value::Vec3([1.0; 3])),
    );
    r.register(
        NodeDef::exec("transform.translate", "Translate", "Transform", |c| {
            let e = c.entity(0).ok_or("no entity")?;
            let d = c.input(1).as_vec3();
            let mut t = c
                .world
                .get::<&mut Transform>(e)
                .map_err(|_| "entity has no Transform")?;
            t.translation += d;
            Ok(Flow::Then(0))
        })
        .input("entity", Ent)
        .input("delta", V3),
    );
    r.register(
        NodeDef::exec("transform.move_towards", "Move Towards", "Transform", |c| {
            let e = c.entity(0).ok_or("no entity")?;
            let target = c.input(1).as_vec3();
            let step = c.input(2).as_f64() as f32;
            let arrived = {
                let mut t = c
                    .world
                    .get::<&mut Transform>(e)
                    .map_err(|_| "entity has no Transform")?;
                let d = target - t.translation;
                let len = d.length();
                if len <= step {
                    t.translation = target;
                    true
                } else {
                    t.translation += d / len * step;
                    false
                }
            };
            c.set(0, Value::Bool(arrived));
            Ok(Flow::Then(0))
        })
        .input("entity", Ent)
        .input("target", V3)
        .input_default("step", Float, Value::Float(0.05))
        .output("arrived", Bool)
        .doc("Move up to `step` units toward `target` (call every tick)."),
    );
    r.register(
        NodeDef::pure("entity.self", "Self", "Entity", |c| {
            c.set(0, Value::entity(c.me));
            Ok(())
        })
        .output("entity", Ent),
    );
    r.register(
        NodeDef::pure("entity.find", "Find By Name", "Entity", |c| {
            let name = c.input(0).as_string();
            let found = c
                .world
                .query::<(space3d_core::Entity, &Name)>()
                .iter()
                .filter(|(_, n)| n.0 == name)
                .map(|(e, _)| e)
                .min_by_key(|e| e.to_bits());
            c.set(0, found.map_or(Value::None, Value::entity));
            c.set(1, Value::Bool(found.is_some()));
            Ok(())
        })
        .input_default("name", Str, Value::String("Door".into()))
        .output("entity", Ent)
        .output("found", Bool),
    );
    r.register(
        NodeDef::pure("entity.name", "Get Name", "Entity", |c| {
            let n = c
                .entity(0)
                .and_then(|e| c.world.get::<&Name>(e).ok().map(|n| n.0.clone()))
                .unwrap_or_default();
            c.set(0, Value::String(n));
            Ok(())
        })
        .input("entity", Ent)
        .output("name", Str),
    );
    r.register(
        NodeDef::exec("entity.spawn_prefab", "Spawn Prefab", "Entity", |c| {
            let name = c.input(0).as_string();
            let at = Transform::from_xyz(0.0, 0.0, 0.0);
            let at = Transform {
                translation: c.input(1).as_vec3(),
                ..at
            };
            let prefab = c
                .resources
                .get::<GraphPrefabs>()
                .and_then(|p| p.0.get(&name).cloned())
                .ok_or_else(|| format!("no prefab `{name}` in GraphPrefabs"))?;
            let registry = c.resources.init::<ComponentRegistry>();
            let spawned = prefab.instantiate(c.world, registry, at).map_err(|e| e.to_string())?;
            c.set(0, spawned.first().map_or(Value::None, |e| Value::entity(*e)));
            Ok(Flow::Then(0))
        })
        .input_default("prefab", Str, Value::String("crate".into()))
        .input("position", V3)
        .output("entity", Ent),
    );
    r.register(
        NodeDef::exec("entity.despawn", "Despawn", "Entity", |c| {
            let e = c.entity(0).ok_or("no entity")?;
            c.world.despawn(e).map_err(|_| "entity does not exist")?;
            Ok(Flow::Then(0))
        })
        .input("entity", Ent),
    );

    // ---- Input
    r.register(
        NodeDef::pure("input.held", "Is Action Held", "Input", |c| {
            let a = c.input(0).as_string();
            let held = c.resources.get::<GraphActions>().is_some_and(|g| g.is_held(&a));
            c.set(0, Value::Bool(held));
            Ok(())
        })
        .input_default("action", Str, Value::String("interact".into()))
        .output("held", Bool),
    );

    // ---- Utility
    r.register(
        NodeDef::exec("util.log", "Log", "Utility", |c| {
            let text = c.input(0).as_string();
            let (tick, me) = (c.tick, c.me);
            c.resources.init::<GraphLog>().push(tick, me, text);
            Ok(Flow::Then(0))
        })
        .input_default("message", Any, Value::String("hello".into())),
    );
    r.register(
        NodeDef::pure("util.concat", "Concat", "Utility", |c| {
            let v = format!("{}{}", c.input(0).as_string(), c.input(1).as_string());
            c.set(0, Value::String(v));
            Ok(())
        })
        .input("a", Any)
        .input("b", Any)
        .output("result", Str),
    );
    r.register(
        NodeDef::exec("audio.play", "Play Sound", "Audio", |c| {
            let ev = GraphSound {
                name: c.input(0).as_string(),
                volume: c.input(1).as_f64(),
                entity: c.me,
            };
            c.resources.init::<Events<GraphSound>>().send(ev);
            Ok(Flow::Then(0))
        })
        .input_default("sound", Str, Value::String("click".into()))
        .input_default("volume", Float, Value::Float(1.0))
        .doc("Play a sound by name (GraphSoundBank with the `audio` feature)."),
    );
    r.register(
        NodeDef::pure("time.tick", "Tick Count", "Time", |c| {
            c.set(0, Value::Int(c.tick as i64));
            Ok(())
        })
        .output("tick", Int),
    );
    r.register(
        NodeDef::pure("time.delta", "Fixed Delta", "Time", |c| {
            let dt = c.resources.get::<Time>().map_or(0.0, |t| t.fixed_delta.as_secs_f64());
            c.set(0, Value::Float(dt));
            Ok(())
        })
        .output("seconds", Float),
    );
}
