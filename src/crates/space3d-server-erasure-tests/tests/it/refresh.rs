//! The refresh of a session reads the account and its bans before it rotates the token.

use crate::ban::ban;
use crate::harness::{Ps, err, ok};
use space3d_db::Db;
use space3d_net::Method;
use space3d_replication::services::DeviceCredentials;

#[test]
fn a_refused_refresh_does_not_use_up_the_token() {
    let ps = Ps::start(&Db::open_in_memory());
    let client = ps.guest(&DeviceCredentials::generate(), "alice");
    let tokens = client.session().unwrap();
    let ban_id = ban(&ps, tokens.profile.player_id, None);
    assert_eq!(err(client.refresh()).status(), Some(403));

    // The token was not rotated: once the ban is lifted it works, and is not taken for one that was stolen.
    assert_eq!(
        ps.admin(Method::DELETE, &format!("/admin/v1/bans/{ban_id}"), None).0,
        204
    );
    client.set_session(Some(tokens.clone()));
    assert_ne!(ok(client.refresh()).refresh_token, tokens.refresh_token);
}
