use std::path::PathBuf;

use percent_encoding::percent_decode_str;

use crate::Error;

/// Where a Rex server listens.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Endpoint {
    /// A Unix socket, which is how a local server listens on macOS and Linux.
    Unix(PathBuf),
}

impl Endpoint {
    /// Finds the server this process should talk to: the one `REX_SERVER`
    /// names, which Rex sets in every terminal it starts, or else the local
    /// server's default socket.
    pub fn discover() -> Result<Self, Error> {
        match std::env::var("REX_SERVER") {
            Ok(address) if !address.is_empty() => Self::parse(&address),
            _ => Self::default_local().ok_or(Error::NoEndpoint),
        }
    }

    /// Parses a server address as Rex writes it in `REX_SERVER`, such as
    /// `unix:///Users/me/Library/Application%20Support/rex/server.sock`.
    pub fn parse(address: &str) -> Result<Self, Error> {
        let unsupported = || Error::UnsupportedEndpoint(address.to_string());
        let path = address.strip_prefix("unix://").ok_or_else(unsupported)?;
        let path = percent_decode_str(path)
            .decode_utf8()
            .map_err(|_| unsupported())?;
        if !path.starts_with('/') {
            return Err(unsupported());
        }
        Ok(Self::Unix(PathBuf::from(path.as_ref())))
    }

    /// The socket a personal server listens on by default, if this platform
    /// has one and the directory it lives in can be worked out.
    pub fn default_local() -> Option<Self> {
        let dir = if cfg!(target_os = "macos") {
            PathBuf::from(std::env::var_os("HOME")?).join("Library/Application Support/rex")
        } else {
            PathBuf::from(std::env::var_os("XDG_RUNTIME_DIR")?).join("rex")
        };
        Some(Self::Unix(dir.join("server.sock")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_a_percent_encoded_unix_address() {
        let endpoint =
            Endpoint::parse("unix:///Users/me/Library/Application%20Support/rex/server.sock");
        assert_eq!(
            endpoint.unwrap(),
            Endpoint::Unix("/Users/me/Library/Application Support/rex/server.sock".into())
        );
    }

    #[test]
    fn rejects_addresses_it_cannot_reach() {
        for address in ["https://devbox:8443", "unix://relative/path", "server.sock", ""] {
            assert!(
                matches!(Endpoint::parse(address), Err(Error::UnsupportedEndpoint(_))),
                "{address:?} should be unsupported"
            );
        }
    }
}
