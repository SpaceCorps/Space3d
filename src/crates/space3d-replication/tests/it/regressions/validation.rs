use super::*;

// ---- 6. visibility overrides --------------------------------------------------------------

/// Per-player overrides are forgotten when the entity despawns (also before it was ever
/// replicated) and when the player leaves.
#[test]
fn visibility_overrides_are_forgotten() {
    let mut h = with_rules(HarnessConfig::default());
    let a = observer(&mut h, "alice");
    assert!(h.run_until(900, |h| h.client_net(a).is_connected()));
    let alice = h.player(a);
    let other = PlayerId(77);
    let shots: Vec<Entity> = (0..50)
        .map(|_| h.server_mut().world.spawn((Replicated, Transform::default())))
        .collect();
    let never_replicated = h.server_mut().world.spawn((Transform::default(),));
    {
        let net = h.server_mut().resources.expect_mut::<NetServer>();
        for &e in &shots {
            net.set_visibility(alice, e, Visibility::Hidden);
            net.set_visibility(other, e, Visibility::Visible);
        }
        net.set_visibility(alice, never_replicated, Visibility::Hidden);
    }
    h.step_ticks(10);
    assert_eq!(h.server_net().visibility_overrides(), 101);
    for &e in &shots {
        h.server_mut().world.despawn(e).unwrap();
    }
    h.server_mut().world.despawn(never_replicated).unwrap();
    h.step_ticks(4);
    assert_eq!(h.server_net().visibility_overrides(), 1, "despawned entities forgotten");
    h.step_ticks(64 * 2);
    assert_eq!(
        h.server_net().visibility_overrides(),
        0,
        "never-replicated entity swept"
    );
    // Leaving forgets the player's overrides.
    let keep = h.server_mut().world.spawn((Replicated, Transform::default()));
    h.server_mut()
        .resources
        .expect_mut::<NetServer>()
        .set_visibility(alice, keep, Visibility::Hidden);
    h.client_mut(a).resources.expect_mut::<NetClient>().disconnect();
    assert!(h.run_until(120, |h| h.server_net().clients().is_empty()));
    assert_eq!(h.server_net().visibility_overrides(), 0);
}

// ---- 7. debug checks --------------------------------------------------------------------------

/// Game systems registered in `PreUpdate`/`FixedUpdate` before a replication plugin are found.
#[test]
fn plugin_order_check_finds_early_game_systems() {
    let mut app = App::new();
    app.add_system_named(Stage::PreUpdate, "tasks::drain_completed", |_| {});
    assert!(space3d_replication::systems_before_replication(&app).is_empty());
    app.add_system_named(Stage::FixedUpdate, "game::step_npcs", |_| {});
    assert_eq!(
        space3d_replication::systems_before_replication(&app),
        vec!["game::step_npcs"]
    );
    app.add_plugin(ServerReplicationPlugin::default());
    // Systems registered after the plugin are not "before" it for the next check either way.
    assert_eq!(space3d_replication::systems_before_replication(&app).len(), 1);
}

/// Debug builds count predicted components changed outside the sim.
#[test]
fn predicted_changes_outside_the_sim_are_detected() {
    let run = |cheat: bool| {
        let mut h = with_rules(HarnessConfig::default());
        let a = h.add_client(ClientSpec::named("alice"), move |app| {
            app.add_plugin(TestProtocol);
            space3d_replication::bots::install_bot(app, space3d_replication::bots::scripted(|_| Move { x: 1, z: 0 }));
            if cheat {
                app.add_system(Stage::Update, |ctx| {
                    for t in ctx.world.query_mut::<&mut Transform>().with::<&Predicted>() {
                        t.translation.y += 0.25;
                    }
                });
            }
        });
        assert!(h.run_until(900, |h| h.client_net(a).is_connected()
            && controlled(h.client(a)).is_some()));
        h.step_ticks(120);
        h.client_net(a).sim_discipline_violations()
    };
    assert_eq!(run(false), 0, "a sim-only game has no violations");
    if cfg!(debug_assertions) {
        assert!(
            run(true) > 0,
            "Update-stage writes to a predicted Transform went unnoticed"
        );
    }
}
