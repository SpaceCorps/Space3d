//! Where a server with accounts is, and which rooms it may send a player to.

/// A server that has accounts: `https://host[:port]`, or `http://` for this machine.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Address {
    /// Scheme, host and port, without a port that is the scheme's own.
    origin: String,
    secure: bool,
    /// The host is one of the loopback names.
    local: bool,
}

impl Address {
    /// Read the address of a server. An error says what to write instead.
    pub fn parse(url: &str) -> Result<Self, String> {
        let shape = |detail: &str| {
            format!("{url} is not the address of a server: {detail}. Write https://host or https://host:port")
        };
        let parsed = url::Url::parse(url).map_err(|_| shape("it is not a URL"))?;
        let secure = match parsed.scheme() {
            "https" => true,
            "http" => false,
            _ => return Err(shape("it starts with neither https:// nor http://")),
        };
        let host = parsed.host_str().unwrap_or_default();
        if host.is_empty() {
            return Err(shape("it has no host"));
        }
        if !parsed.username().is_empty() || parsed.password().is_some() {
            return Err(shape("it has a user in it"));
        }
        if parsed.path() != "/" {
            return Err(shape("it has a path"));
        }
        if parsed.query().is_some() || parsed.fragment().is_some() {
            return Err(shape("it has a ? or # part"));
        }
        // What goes to a server over http can be read on the way: only the loopback names.
        let local = matches!(host, "localhost" | "127.0.0.1" | "[::1]");
        if !secure && !local {
            return Err(shape(
                "http:// is only for this machine (localhost, 127.0.0.1 or [::1])",
            ));
        }
        Ok(Self {
            origin: parsed.origin().ascii_serialization(),
            secure,
            local,
        })
    }

    /// Scheme, host and port: `https://example.com`, `http://127.0.0.1:7777`.
    pub fn origin(&self) -> &str {
        &self.origin
    }

    /// Whether the server is on this machine: it is reached directly, not through a proxy.
    pub fn local(&self) -> bool {
        self.local
    }

    /// Whether a player may go to the room at `url`, which this server gave. A server reached over https gives
    /// only `wss://` rooms: its ticket must not go over an open link.
    pub fn room(&self, url: &str) -> Result<(), String> {
        match url::Url::parse(url).as_ref().map(url::Url::scheme) {
            Ok("wss") => Ok(()),
            Ok("ws") if !self.secure => Ok(()),
            Ok("ws") => Err("the server's public address is not set (`SPACE3D__GAME__PUBLIC_URL`)".into()),
            _ => Err(format!("the server gave no address of a room: {url}")),
        }
    }
}
