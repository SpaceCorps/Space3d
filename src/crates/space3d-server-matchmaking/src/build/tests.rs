use super::*;

#[test]
fn a_registration_must_match_each_constraint_the_room_specifies() {
    let registration = ServerRegistration {
        token: String::new(),
        server_id: "one".into(),
        region: "eu".into(),
        public_url: String::new(),
        game_id: "arena".into(),
        build: "preview".into(),
        protocol: 1,
        schema_hash: 27,
        capacity: Capacity::default(),
        modes: vec![],
    };
    assert_eq!(Build::of(&registration), Build::new("arena", 27));
    for (game, schema, accepted) in [
        ("", 0, true),
        ("", 27, true),
        ("arena", 0, true),
        ("arena", 27, true),
        ("arena", 28, false),
        ("sprint", 27, false),
    ] {
        assert_eq!(Build::new(game, schema).accepts(&registration), accepted);
    }
}
