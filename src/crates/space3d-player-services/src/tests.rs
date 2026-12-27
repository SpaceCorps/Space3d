use crate::api::TicketStatus;
use serde_json::json;
use space3d_replication_protocol::RoomId;

#[test]
fn searching_can_omit_the_estimate() {
    let v = json!({"status":"searching", "waited_s":4});
    assert_eq!(
        serde_json::from_value::<TicketStatus>(v).unwrap(),
        TicketStatus::Searching {
            waited_s: 4,
            eta_s: None
        }
    );
}

#[test]
fn assignment_roundtrips_with_a_hex_room_id() {
    let v = json!({"status":"found", "assignment":{
        "server_url":"wss://gs.example/play",
        "server_id":"eu-3",
        "room_id":"ffc0ffee00000012",
        "join_ticket":"fixture",
        "expires_ms":32_000
    }});
    let status: TicketStatus = serde_json::from_value(v.clone()).unwrap();
    let TicketStatus::Found { assignment } = &status else {
        panic!("expected a room")
    };
    assert_eq!(assignment.room_id, RoomId(0xffc0_ffee_0000_0012));
    assert_eq!(serde_json::to_value(status).unwrap(), v);
}
