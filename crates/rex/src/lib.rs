//! A small blocking client for the Rex server's control API.
//!
//! The server documents the protocol itself: `GET /llms.txt` on its socket
//! is the guide this crate follows, and `GET /api/help` lists every method
//! with JSON Schemas. This crate covers the control connection only: the
//! handshake, method calls, and events. Method arguments and results are
//! plain JSON; there are typed helpers only for what orbital needs.
//!
//! ```no_run
//! use rex::{Client, ClientInfo};
//! use serde_json::Value;
//!
//! let mut client = Client::connect(ClientInfo::new("my-tool", "0.1.0"))?;
//! let version = client.call("server.version", Value::Null)?;
//! println!("{version}");
//! # Ok::<(), rex::Error>(())
//! ```

mod endpoint;
mod error;

use std::collections::VecDeque;
use std::os::unix::net::UnixStream;
use std::time::{Duration, Instant};

use serde::Deserialize;
use serde_json::{Value, json};
use tungstenite::client::IntoClientRequest;
use tungstenite::http::HeaderValue;
use tungstenite::{Message, WebSocket};

pub use endpoint::Endpoint;
pub use error::Error;

/// The control protocol, sent as the WebSocket subprotocol.
const PROTOCOL: &str = "rex.control.v1";

/// The API revision this crate was written against. The server translates
/// its messages to this revision's shapes, or to an older one both sides speak.
const API_REVISION: u32 = 19;

/// How long a call waits for its response unless [`Client::set_timeout`] changes it.
const DEFAULT_TIMEOUT: Duration = Duration::from_secs(10);

/// What the connecting program is, which Rex shows to people in client lists.
#[derive(Debug, Clone)]
pub struct ClientInfo {
    /// What sort of program this is. The server knows `app`, `cli`, `agent`
    /// and `other`. Only a program that shows sessions the way Rex.app does
    /// should say `app`: an empty client query selects the only app.
    pub kind: String,
    pub name: String,
    pub version: String,
}

impl ClientInfo {
    /// Describes a program of kind `other`.
    pub fn new(name: impl Into<String>, version: impl Into<String>) -> Self {
        Self {
            kind: "other".into(),
            name: name.into(),
            version: version.into(),
        }
    }
}

/// Something the server reported without being asked.
#[derive(Debug, Clone, PartialEq)]
pub struct Event {
    /// The event's place among the events sent on this connection, from 1.
    pub seq: u64,
    /// The event's name, such as `session_created` or `session_event`.
    pub name: String,
    /// The event's fields.
    pub payload: Value,
}

impl Event {
    /// For an event that happened in a session, the session's ID with the
    /// inner event's name and fields. Other events give `None`.
    pub fn in_session(&self) -> Option<(&str, &str, &Value)> {
        if self.name != "session_event" {
            return None;
        }
        let session_id = self.payload.get("session_id")?.as_str()?;
        let inner = self.payload.get("event")?;
        let name = inner.get("type")?.as_str()?;
        Some((session_id, name, inner.get("payload").unwrap_or(&Value::Null)))
    }
}

/// One control connection to a Rex server.
///
/// Calls block until the server answers. Events that arrive in the meantime
/// are kept in order and handed out by [`Client::next_event`] and
/// [`Client::take_events`]. The server pings every two minutes and gives up
/// after three unanswered pings, and pings are answered only while this
/// client is reading, so a connection held open for long must keep calling
/// [`Client::pump`] or [`Client::next_event`].
pub struct Client {
    socket: WebSocket<UnixStream>,
    next_id: u64,
    events: VecDeque<Event>,
    timeout: Duration,
    api_revision: u32,
    client_id: Option<String>,
}

impl Client {
    /// Connects to the server [`Endpoint::discover`] finds.
    pub fn connect(info: ClientInfo) -> Result<Self, Error> {
        Self::connect_to(&Endpoint::discover()?, info)
    }

    /// Connects to the server at `endpoint` and exchanges the hello and welcome.
    pub fn connect_to(endpoint: &Endpoint, info: ClientInfo) -> Result<Self, Error> {
        let Endpoint::Unix(path) = endpoint;
        let stream = UnixStream::connect(path).map_err(|source| Error::Connect {
            path: path.clone(),
            source,
        })?;
        stream.set_read_timeout(Some(DEFAULT_TIMEOUT))?;
        stream.set_write_timeout(Some(DEFAULT_TIMEOUT))?;

        // Over a Unix socket any host name works in the URL.
        let mut request = "ws://localhost/api/control"
            .into_client_request()
            .map_err(|err| Error::Handshake(err.to_string()))?;
        request
            .headers_mut()
            .insert("Sec-WebSocket-Protocol", HeaderValue::from_static(PROTOCOL));
        let (socket, _response) = tungstenite::client(request, stream)
            .map_err(|err| Error::Handshake(err.to_string()))?;

        let mut client = Self {
            socket,
            next_id: 1,
            events: VecDeque::new(),
            timeout: DEFAULT_TIMEOUT,
            api_revision: 0,
            client_id: None,
        };
        client.send(&json!({
            "type": "hello",
            "api_revision": API_REVISION,
            "client": { "kind": info.kind, "name": info.name, "version": info.version },
        }))?;

        // The welcome is always the server's first message.
        match client.read()? {
            ServerMessage::Welcome(welcome) if welcome.protocol == PROTOCOL => {
                client.api_revision = welcome.api_revision;
                client.client_id = welcome.client.map(|c| c.id);
                Ok(client)
            }
            ServerMessage::Welcome(welcome) => Err(Error::Protocol(format!(
                "the server speaks {:?}, not {PROTOCOL:?}",
                welcome.protocol
            ))),
            _ => Err(Error::Protocol("the first message was not a welcome".into())),
        }
    }

    /// The API revision the server chose for this connection.
    pub fn api_revision(&self) -> u32 {
        self.api_revision
    }

    /// This connection's client ID, as other clients see it.
    pub fn client_id(&self) -> Option<&str> {
        self.client_id.as_deref()
    }

    /// Sets how long a call waits for its response.
    pub fn set_timeout(&mut self, timeout: Duration) {
        self.timeout = timeout;
    }

    /// Calls `method` with `payload` as its arguments and returns its result.
    /// Pass [`Value::Null`] for a method that takes no arguments.
    pub fn call(&mut self, method: &str, payload: Value) -> Result<Value, Error> {
        let id = self.next_id.to_string();
        self.next_id += 1;

        let mut request = json!({ "type": "request", "id": id, "method": method });
        if !payload.is_null() {
            request["payload"] = payload;
        }
        self.set_read_timeout(Some(self.timeout))?;
        self.send(&request)?;

        loop {
            match self.read()? {
                ServerMessage::Response(response) if response.id == id => {
                    return match response.error {
                        Some(error) => Err(Error::Api {
                            method: method.to_string(),
                            code: error.code,
                            message: error.message,
                            status: error.status,
                        }),
                        None => Ok(response.payload.unwrap_or(Value::Null)),
                    };
                }
                ServerMessage::Event(event) => self.events.push_back(event.into()),
                // A response to a call that already timed out, or a message
                // type a newer server added.
                _ => {}
            }
        }
    }

    /// Attaches the connection to a session, so that it can use the session
    /// and receives its events. Returns the session's current view.
    pub fn attach(&mut self, session_id: &str) -> Result<Value, Error> {
        self.call("session.attach", json!({ "session_id": session_id }))
    }

    /// Finds the session that holds the block with this full ID.
    pub fn session_of_block(&mut self, block_id: &str) -> Result<String, Error> {
        // A full block ID, looked up as a session, names the session that holds it.
        let reply = self.call(
            "target.resolve",
            json!({ "kinds": ["session"], "queries": [block_id] }),
        )?;
        let result = &reply["results"][0];
        match result["target"]["session_id"].as_str() {
            Some(session_id) if result["status"] == "resolved" => Ok(session_id.to_string()),
            _ => Err(Error::Unresolved {
                kind: "block",
                query: block_id.to_string(),
                status: result["status"].as_str().unwrap_or("not_found").to_string(),
            }),
        }
    }

    /// Attaches to the session that holds a block, and returns the session's ID.
    pub fn attach_to_block(&mut self, block_id: &str) -> Result<String, Error> {
        let session_id = self.session_of_block(block_id)?;
        self.attach(&session_id)?;
        Ok(session_id)
    }

    /// Calls a method that a block provides, by its full name, such as
    /// `com.superlogical.terminal.process`. The connection must be attached
    /// to the block's session.
    pub fn block_call(
        &mut self,
        method: &str,
        session_id: &str,
        block_id: &str,
        args: Value,
    ) -> Result<Value, Error> {
        let mut payload = json!({ "session_id": session_id, "block_id": block_id });
        if !args.is_null() {
            payload["args"] = args;
        }
        self.call(method, payload)
    }

    /// Returns the next event, waiting up to `timeout` for one to arrive.
    /// `None` means none came in that time.
    pub fn next_event(&mut self, timeout: Duration) -> Result<Option<Event>, Error> {
        let deadline = Instant::now() + timeout;
        loop {
            if let Some(event) = self.events.pop_front() {
                return Ok(Some(event));
            }
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return Ok(None);
            }
            self.set_read_timeout(Some(remaining))?;
            match self.read() {
                Ok(ServerMessage::Event(event)) => self.events.push_back(event.into()),
                Ok(_) => {}
                Err(Error::Timeout) => return Ok(None),
                Err(err) => return Err(err),
            }
        }
    }

    /// Reads everything the server has already sent, without waiting for
    /// more, and keeps the events for [`Client::take_events`] and
    /// [`Client::next_event`]. Call it regularly on a connection that is
    /// held open, because reading is what answers the server's pings.
    pub fn pump(&mut self) -> Result<(), Error> {
        self.socket.get_ref().set_nonblocking(true)?;
        let result = loop {
            match self.read() {
                Ok(ServerMessage::Event(event)) => self.events.push_back(event.into()),
                Ok(_) => {}
                // A read that would block: the server has sent nothing more.
                Err(Error::Timeout) => break Ok(()),
                Err(err) => break Err(err),
            }
        };
        self.socket.get_ref().set_nonblocking(false)?;
        result
    }

    /// Takes the events received so far, oldest first.
    pub fn take_events(&mut self) -> Vec<Event> {
        self.events.drain(..).collect()
    }

    fn set_read_timeout(&mut self, timeout: Option<Duration>) -> Result<(), Error> {
        Ok(self.socket.get_ref().set_read_timeout(timeout)?)
    }

    fn send(&mut self, message: &Value) -> Result<(), Error> {
        Ok(self.socket.send(Message::text(message.to_string()))?)
    }

    /// Reads until the server sends a message this client understands.
    /// Reading is also what answers the server's pings.
    fn read(&mut self) -> Result<ServerMessage, Error> {
        loop {
            match self.socket.read()? {
                Message::Text(text) => return decode(text.as_str()),
                Message::Close(frame) => {
                    return Err(Error::Closed {
                        reason: frame
                            .map(|frame| frame.reason.to_string())
                            .filter(|reason| !reason.is_empty()),
                    });
                }
                // Pings are answered by the WebSocket itself, and the server
                // sends nothing in binary on the control connection.
                _ => {}
            }
        }
    }
}

impl Drop for Client {
    /// Says goodbye with a close frame. Without one the server takes the
    /// connection for lost, and keeps the client attached to its sessions
    /// for a minute in case it reconnects.
    fn drop(&mut self) {
        // The connection may already be gone, and then there is no one to tell.
        let _ = self.socket.get_ref().set_nonblocking(false);
        let _ = self.socket.close(None);
        let _ = self.socket.flush();
    }
}

/// Decodes one message from the server. Every message is a JSON object
/// named by its `type`; a type a newer server added decodes as `Unknown`.
fn decode(text: &str) -> Result<ServerMessage, Error> {
    serde_json::from_str(text).map_err(|err| Error::Protocol(err.to_string()))
}

#[derive(Debug, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum ServerMessage {
    Welcome(Welcome),
    Response(Response),
    Event(EventMessage),
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Deserialize)]
struct Welcome {
    protocol: String,
    #[serde(default)]
    api_revision: u32,
    #[serde(default)]
    client: Option<WelcomeClient>,
}

#[derive(Debug, Deserialize)]
struct WelcomeClient {
    id: String,
}

#[derive(Debug, Deserialize)]
struct Response {
    id: String,
    #[serde(default)]
    payload: Option<Value>,
    #[serde(default)]
    error: Option<ApiError>,
}

#[derive(Debug, Deserialize)]
struct ApiError {
    code: String,
    message: String,
    #[serde(default)]
    status: u16,
}

#[derive(Debug, Deserialize)]
struct EventMessage {
    seq: u64,
    payload: EventBody,
}

/// The event inside an event message: its name in `type`, its fields in `payload`.
#[derive(Debug, Deserialize)]
struct EventBody {
    #[serde(rename = "type")]
    name: String,
    #[serde(default)]
    payload: Value,
}

impl From<EventMessage> for Event {
    fn from(message: EventMessage) -> Self {
        Self {
            seq: message.seq,
            name: message.payload.name,
            payload: message.payload.payload,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_a_welcome() {
        let message = decode(
            r#"{"type":"welcome","protocol":"rex.control.v1","limits":{"max_message_bytes":1048576},
                "client":{"id":"client:abc","reconnect_token":"t"},"api_revision":19}"#,
        )
        .unwrap();
        let ServerMessage::Welcome(welcome) = message else {
            panic!("not a welcome: {message:?}");
        };
        assert_eq!(welcome.protocol, "rex.control.v1");
        assert_eq!(welcome.api_revision, 19);
        assert_eq!(welcome.client.unwrap().id, "client:abc");
    }

    #[test]
    fn decodes_a_failed_response() {
        let message = decode(
            r#"{"type":"response","id":"2","seq":0,
                "error":{"code":"not_found","message":"block not found","status":404}}"#,
        )
        .unwrap();
        let ServerMessage::Response(response) = message else {
            panic!("not a response: {message:?}");
        };
        assert_eq!(response.id, "2");
        assert!(response.payload.is_none());
        let error = response.error.unwrap();
        assert_eq!((error.code.as_str(), error.status), ("not_found", 404));
    }

    #[test]
    fn unwraps_an_event_from_a_session() {
        let message = decode(
            r#"{"type":"event","seq":2,"payload":{"type":"session_event","payload":{
                "session_id":"session:s","event":{"type":"block_created","payload":{"block_id":"block:b"}}}}}"#,
        )
        .unwrap();
        let ServerMessage::Event(message) = message else {
            panic!("not an event: {message:?}");
        };
        let event = Event::from(message);
        assert_eq!((event.seq, event.name.as_str()), (2, "session_event"));
        let (session_id, name, fields) = event.in_session().unwrap();
        assert_eq!((session_id, name), ("session:s", "block_created"));
        assert_eq!(fields["block_id"], "block:b");
    }

    #[test]
    fn skips_a_message_type_it_does_not_know() {
        let message = decode(r#"{"type":"something_new","payload":{}}"#).unwrap();
        assert!(matches!(message, ServerMessage::Unknown));
    }

    #[test]
    fn rejects_a_message_without_a_type() {
        assert!(matches!(decode(r#"{"id":"1"}"#), Err(Error::Protocol(_))));
    }
}
