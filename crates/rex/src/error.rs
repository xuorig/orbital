use std::io;
use std::path::PathBuf;

/// What can go wrong when talking to a Rex server.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("no Rex server to connect to: REX_SERVER is not set and there is no default socket")]
    NoEndpoint,

    #[error("unsupported Rex server address {0:?}: only unix:// sockets are supported")]
    UnsupportedEndpoint(String),

    #[error("connecting to the Rex server at {}: {source}", path.display())]
    Connect { path: PathBuf, source: io::Error },

    #[error("the WebSocket handshake with the Rex server failed: {0}")]
    Handshake(String),

    /// The server answered a request with an error. Branch on `code`, such
    /// as `not_found` or `conflict`; `message` is for people and may change.
    #[error("{method}: {message} ({code})")]
    Api {
        method: String,
        code: String,
        message: String,
        status: u16,
    },

    #[error("the Rex server closed the connection{}", .reason.as_ref().map(|r| format!(": {r}")).unwrap_or_default())]
    Closed { reason: Option<String> },

    #[error("timed out waiting for the Rex server")]
    Timeout,

    #[error("unexpected message from the Rex server: {0}")]
    Protocol(String),

    #[error("{query:?} doesn't name one open {kind}: {status}")]
    Unresolved {
        kind: &'static str,
        query: String,
        status: String,
    },

    #[error(transparent)]
    Io(#[from] io::Error),

    #[error(transparent)]
    Json(#[from] serde_json::Error),

    #[error(transparent)]
    WebSocket(Box<tungstenite::Error>),
}

impl From<tungstenite::Error> for Error {
    fn from(err: tungstenite::Error) -> Self {
        use tungstenite::Error as Ws;
        match err {
            Ws::ConnectionClosed | Ws::AlreadyClosed => Self::Closed { reason: None },
            // A read or write that hit the socket's timeout.
            Ws::Io(err)
                if matches!(
                    err.kind(),
                    io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
                ) =>
            {
                Self::Timeout
            }
            // The server drops a connection it won't serve without a close frame.
            Ws::Io(err)
                if matches!(
                    err.kind(),
                    io::ErrorKind::UnexpectedEof
                        | io::ErrorKind::ConnectionReset
                        | io::ErrorKind::BrokenPipe
                ) =>
            {
                Self::Closed { reason: None }
            }
            Ws::Io(err) => Self::Io(err),
            other => Self::WebSocket(Box::new(other)),
        }
    }
}
