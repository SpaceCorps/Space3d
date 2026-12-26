use super::*;

/// A dropped client that never comes back is removed when the resume window expires.
#[test]
fn resume_window_expiry_emits_player_left_timeout() {
    let mut config = HarnessConfig {
        seed: 32,
        link: link(10),
        ..Default::default()
    };
    config.server.resume_window = Duration::from_secs(1);
    config.client.reconnect = ReconnectPolicy::default().max_attempts(0);
    let mut h = with_rules(config);
    let a = walker(&mut h, "alice", |_| Move { x: 1, z: 0 });
    connect(&mut h, a);
    let player = h.player(a);
    let mut disc_r = EventReader::default();
    let mut left_r = EventReader::default();
    h.partition(a, Duration::from_millis(200));
    let (mut disconnected, mut left) = (Vec::new(), Vec::new());
    let mut disconnected_at = None;
    for i in 0..150 {
        h.step();
        let d = read::<PlayerDisconnected>(h.server(), &mut disc_r);
        if !d.is_empty() && disconnected_at.is_none() {
            disconnected_at = Some(i);
            // Slot kept, pawn kept, neutral input.
            let info = h.server_net().clients();
            assert!(matches!(info[0].state, SlotState::Disconnected { .. }));
            assert!(pawn(h.server(), player).is_some());
        }
        disconnected.extend(d);
        left.extend(read::<PlayerLeft>(h.server(), &mut left_r));
    }
    assert_eq!(disconnected.len(), 1);
    assert_eq!(left.len(), 1);
    assert_eq!(left[0].player, player);
    assert_eq!(left[0].reason, LeaveReason::Timeout);
    assert!(h.server_net().clients().is_empty());
    assert!(pawn(h.server(), player).is_none());
    assert!(matches!(
        h.client_net(a).state(),
        ConnectionState::Failed(FailReason::Unreachable(_))
    ));
}

/// The same player joining on a second link takes over the slot; the old link is closed with
/// `Superseded` and does not reconnect.
#[test]
fn same_player_on_a_new_link_supersedes_the_old_one() {
    let mut h = with_rules(HarnessConfig {
        seed: 33,
        link: link(10),
        ..Default::default()
    });
    let a = walker(&mut h, "alice", |_| Move { x: 1, z: 0 });
    connect(&mut h, a);
    let server_pawn = pawn(h.server(), h.player(a)).unwrap();
    let mut resumed_r = EventReader::default();
    let mut left_r = EventReader::default();
    let b = walker(&mut h, "alice", |_| Move { x: 0, z: 1 });
    let (mut resumed, mut left) = (0, 0);
    for _ in 0..120 {
        h.step();
        resumed += read::<PlayerResumed>(h.server(), &mut resumed_r).len();
        left += read::<PlayerLeft>(h.server(), &mut left_r).len();
    }
    assert!(h.client_net(b).is_connected() && controlled(h.client(b)).is_some());
    assert_eq!((resumed, left), (1, 0));
    assert_eq!(h.server_net().clients().len(), 1);
    assert!(
        matches!(
            h.client_net(a).state(),
            ConnectionState::Failed(FailReason::Disconnected(DisconnectCode::Superseded, _))
        ),
        "{:?}",
        h.client_net(a).state()
    );
    // The new link controls the same pawn (same NetId), and moves it along z.
    let ce = controlled(h.client(b)).unwrap();
    assert_eq!(h.client_net(b).net_id(ce), h.server_net().net_id(server_pawn));
    assert_eq!(pawn(h.server(), h.player(b)), Some(server_pawn));
    let z0 = h.server().world.get::<&Transform>(server_pawn).unwrap().translation.z;
    h.step_ticks(60);
    let z1 = h.server().world.get::<&Transform>(server_pawn).unwrap().translation.z;
    assert!(z1 > z0 + 1.0, "pawn not driven by the new link: {z0} → {z1}");
    converged(&mut h, b, 60);
}
