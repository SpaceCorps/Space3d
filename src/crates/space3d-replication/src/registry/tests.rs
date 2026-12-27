use super::*;
use crate::mapping::{EntityMap, NetIdMap};
use serde::Deserialize;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Health(u16);
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Ammo(u8);
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
struct Move {
    x: i8,
}
impl NetInput for Move {}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Chat(String);
impl NetMessage for Chat {}
#[derive(Clone, Copy, Debug, PartialEq)]
struct Target(Entity);

fn build(order: bool) -> ReplicationRegistry {
    let mut r = ReplicationRegistry::default();
    if order {
        r.register_component::<Health>("t.health", ComponentRule::serde());
        r.register_component::<Ammo>("t.ammo", ComponentRule::serde().audience(Audience::Owner));
    } else {
        r.register_component::<Ammo>("t.ammo", ComponentRule::serde().audience(Audience::Owner));
        r.register_component::<Health>("t.health", ComponentRule::serde());
    }
    r.register_input::<Move>("t.move");
    r.register_message::<Chat>("t.chat", MessageConfig::reliable(Direction::Both));
    r.freeze();
    r
}

#[test]
fn schema_hash_is_order_independent() {
    let a = build(true);
    let b = build(false);
    assert_eq!(a.schema_hash(), b.schema_hash());
    // Wire compatibility of the protocol v2 fixture across crate boundaries.
    assert_eq!(a.schema_hash(), 0x0cf6_bd2d_211b_8a50);
    assert_eq!(a.kind_by_name("t.ammo"), Some(ComponentKind(0)));
    assert_eq!(a.kind_of::<Health>(), Some(ComponentKind(1)));
    assert_eq!(b.kind_of::<Health>(), Some(ComponentKind(1)));
    assert_eq!(a.message_kind::<Chat>().map(|m| m.0), Some(0));
    assert!(a.manifest().iter().any(|l| l.starts_with("schema_hash|")));
}

#[test]
fn schema_hash_changes_with_the_schema() {
    let a = build(true);
    let mut c = ReplicationRegistry::default();
    c.register_component::<Health>("t.health", ComponentRule::serde());
    c.register_component::<Ammo>("t.ammo", ComponentRule::serde()); // audience differs
    c.register_input::<Move>("t.move");
    c.register_message::<Chat>("t.chat", MessageConfig::reliable(Direction::Both));
    c.freeze();
    assert_ne!(a.schema_hash(), c.schema_hash());
}

#[test]
#[should_panic(expected = "registered twice")]
fn duplicate_name_panics() {
    let mut r = ReplicationRegistry::default();
    r.register_component::<Health>("x", ComponentRule::serde());
    r.register_component::<Ammo>("x", ComponentRule::serde());
}

#[test]
#[should_panic(expected = "registered twice")]
fn duplicate_type_panics() {
    let mut r = ReplicationRegistry::default();
    r.register_component::<Health>("x", ComponentRule::serde());
    r.register_component::<Health>("y", ComponentRule::serde());
}

#[test]
#[should_panic(expected = "after the registry froze")]
fn late_registration_panics() {
    let mut r = build(true);
    r.register_component::<Target>("late", ComponentRule::mapped(|_, _| 0u32, |_, _| None));
}

#[test]
fn erased_component_ops() {
    let r = build(true);
    let mut world = World::new();
    let e = world.spawn((Health(7),));
    let ids = NetIdMap::default();
    let h = r.component(r.kind_of::<Health>().unwrap().0).unwrap();
    let mut w = Writer::new();
    assert!(h.ops.encode(&world, e, &mut w, &EncodeCtx::new(&ids)));
    let bytes = w.into_vec();
    let other = world.spawn(());
    let map = EntityMap::default();
    h.ops
        .apply(&mut world, other, &bytes, &mut DecodeCtx::new(&map))
        .unwrap();
    assert_eq!(*world.get::<&Health>(other).unwrap(), Health(7));
    assert!(h.ops.contains(&world, other));
    h.ops.remove(&mut world, other);
    assert!(!h.ops.contains(&world, other));
    assert!(h.ops.differs(&bytes, &[8], &mut DecodeCtx::empty()));
    // Input ops.
    assert!(r.input_is::<Move>() && !r.input_is::<Health>());
    let input = r.input().unwrap();
    let (v, ok) = input.ops.decode(&postcard::to_stdvec(&Move { x: 3 }).unwrap()).unwrap();
    assert!(ok);
    input.ops.write(&mut world, e, &v);
    assert_eq!(world.get::<&crate::PlayerInput<Move>>(e).unwrap().0, Move { x: 3 });
    assert!(input.ops.decode(&[0x01, 0x02, 0x03]).is_err());
}

#[test]
fn mapped_codec_resolves_through_maps() {
    let mut r = ReplicationRegistry::default();
    r.register_component::<Target>(
        "t.target",
        ComponentRule::mapped(
            |t: &Target, ctx: &EncodeCtx<'_>| ctx.net_id(t.0).map(|n| n.0),
            |id: Option<u32>, ctx: &mut DecodeCtx<'_>| ctx.entity(crate::NetId(id?)).map(Target),
        ),
    );
    r.freeze();
    let mut world = World::new();
    let target = world.spawn(());
    let holder = world.spawn((Target(target),));
    let mut ids = NetIdMap::default();
    let nid = ids.allocate(target);
    let c = r.component(0).unwrap();
    let mut w = Writer::new();
    c.ops.encode(&world, holder, &mut w, &EncodeCtx::new(&ids));
    let bytes = w.into_vec();
    // Client that does not know the target yet: unresolved.
    let mut cw = World::new();
    let ch = cw.spawn(());
    let mut map = EntityMap::default();
    assert_eq!(
        c.ops.apply(&mut cw, ch, &bytes, &mut DecodeCtx::new(&map)),
        Err(DecodeError::Unresolved)
    );
    let ct = cw.spawn(());
    map.insert(nid, ct);
    c.ops.apply(&mut cw, ch, &bytes, &mut DecodeCtx::new(&map)).unwrap();
    assert_eq!(cw.get::<&Target>(ch).unwrap().0, ct);
}
