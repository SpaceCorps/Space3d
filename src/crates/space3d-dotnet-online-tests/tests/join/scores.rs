use super::*;

/// A game whose rooms put each player who joins on the board "points", with 10 more than the one before.
struct Scoring(Arc<Protocol>, Arc<AtomicUsize>);

impl GameDefinition for Scoring {
    fn game_id(&self) -> &str {
        "Demo"
    }

    fn modes(&self) -> Vec<String> {
        vec!["play".into()]
    }

    fn protocol(&self, app: &mut App) {
        install(&self.0, app);
        app.insert_resource(host());
    }

    fn build_room(&self, app: &mut App, _spec: &RoomSpec) {
        let (mut joined, count) = (EventReader::default(), self.1.clone());
        app.add_system_named(Stage::Update, "score", move |ctx| {
            let players: Vec<PlayerId> = joined
                .read(ctx.resources.expect::<Events<PlayerJoined>>())
                .map(|joined: &PlayerJoined| joined.identity.player)
                .collect();
            let control = ctx.resources.expect_mut::<RoomControl>();
            for player in players {
                let score = 10 * (count.fetch_add(1, Relaxed) as i64 + 1);
                control.submit_score("points", player, score);
            }
        });
    }

    fn recovery_policy(&self, _spec: &RoomSpec) -> RecoveryPolicy {
        RecoveryPolicy::Abandon
    }
}

fn scores(id: u32, rows: &str) -> (u32, u32, String) {
    (id, wire::DATA_SCORES, rows.into())
}

#[test]
fn the_scores_of_the_rooms_are_read_by_players() {
    let game = Scoring(protocol(false), Arc::default());
    let server = Server::start(game, free_port(), Db::open_in_memory());
    let (url, folder) = (&server.url, tempfile::tempdir().unwrap());
    let join = |name: &str| {
        let mut player = Player::new(protocol(false));
        let folder = folder.path().to_str().unwrap();
        player.command(wire::NET_SIGN_IN, &[url, name, "", folder, "play"]);
        run_until(&mut [&mut player], "in a room", SOON, |g| {
            g[0].status == wire::NET_ONLINE
        });
        player
    };
    // Each with an account of their own, as two copies on one computer have.
    let mut one = join("one");
    let _two = join("two");
    // The scores go by way of the rooms' outbox: in a moment.
    let started = Instant::now();
    for id in 1.. {
        one.leaderboard(url, folder.path(), id, "points", 10);
        let answer = one.answers(1).remove(0);
        if answer == scores(id, "1 two 20, 2 one 10*") {
            break;
        }
        assert!(started.elapsed() < SOON, "{answer:?}");
        run_for(&mut [&mut one], Duration::from_millis(50));
    }
    one.data(wire::NET_MY_SCORE, url, "", folder.path(), 100, &["points"]);
    one.leaderboard(url, folder.path(), 101, "points", 1);
    one.data(wire::NET_MY_SCORE, url, "", folder.path(), 102, &["empty"]);
    one.leaderboard(url, folder.path(), 103, "empty", 10);
    assert_eq!(
        one.answers(4),
        [
            scores(100, "2 one 10*"),
            scores(101, "1 two 20"),
            scores(102, ""),
            scores(103, ""),
        ]
    );

    // Without a room, on another computer: it signs in by itself, and is on no board.
    let elsewhere = tempfile::tempdir().unwrap();
    let mut viewer = Player::new(protocol(false));
    viewer.leaderboard(url, elsewhere.path(), 1, "points", 10);
    viewer.data(wire::NET_MY_SCORE, url, "", elsewhere.path(), 2, &["points"]);
    let ws = "ws://127.0.0.1:1/play";
    viewer.data(wire::NET_MY_SCORE, ws, "", elsewhere.path(), 3, &["points"]);
    assert_eq!(
        viewer.answers(3),
        [
            scores(1, "1 two 20, 2 one 10"),
            scores(2, ""),
            failed(3, "leaderboards need a server with accounts: connect with https://host"),
        ]
    );
}
