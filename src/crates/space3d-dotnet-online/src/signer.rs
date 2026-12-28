//! What the way into a room and the saved data sign in with: this device's secrets and the client of the calls.

use crate::device::Kept;
use crate::way::Build;
use crate::{Account, Address, Device, Trouble, sign_in};
use space3d_net::{Http, HttpConfig};
use space3d_tasks::Task;

#[derive(Default)]
pub(crate) struct Signer {
    device: Option<Device>,
    /// The client of the calls, and whether it goes to this machine.
    http: Option<(bool, Http)>,
}

impl Signer {
    /// Sign in at `server` with the account that `folder` keeps for `profile` (empty: the first that no running copy
    /// holds). A `name` that is not empty becomes the account's.
    pub fn sign_in(
        &mut self,
        build: &Build,
        server: &Address,
        folder: &str,
        profile: &str,
        name: &str,
    ) -> Result<Task<Result<Account, Trouble>>, Trouble> {
        let device = self.device(folder);
        let profile = device.profile(&build.game, server, profile)?;
        let secret = device.secret(&build.game, server, &profile);
        let local = server.local();
        // No redirect is followed: the secret goes to the address that the player gave, and nowhere else.
        let http = match &self.http {
            Some((direct, http)) if *direct == local => http.clone(),
            _ => Http::for_secrets(HttpConfig::default(), local),
        };
        self.http = Some((local, http.clone()));
        Ok(sign_in(&http, server, secret, name, &build.game, build.schema_hash))
    }

    /// Where the secret of the account that [`Self::sign_in`] takes is kept.
    pub fn kept(&mut self, build: &Build, server: &Address, folder: &str, profile: &str) -> Result<Kept, Trouble> {
        let device = self.device(folder);
        let profile = device.profile(&build.game, server, profile)?;
        Ok(device.kept(&build.game, server, &profile))
    }

    /// The storage of `folder`.
    fn device(&mut self, folder: &str) -> &mut Device {
        if !self.device.as_ref().is_some_and(|device| device.is_in(folder)) {
            self.device = None;
        }
        self.device.get_or_insert_with(|| Device::open(folder))
    }
}
