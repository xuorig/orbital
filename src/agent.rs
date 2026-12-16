//! The AI agent's pane in Rex, reached over one connection to the Rex server.

use std::path::PathBuf;
use std::time::Duration;

use anyhow::Result;
use rex::{Client, ClientInfo};
use serde_json::{Value, json};

/// How long to wait between pasting a message and pressing enter.
const PAUSE_BEFORE_ENTER: Duration = Duration::from_millis(150);

/// The pane the agent runs in.
pub struct Agent {
    block: String,
    /// The program in the pane, such as `claude`, when Rex can tell.
    program: Option<String>,
    /// Held open for as long as it works, and reopened by the next request
    /// after it fails.
    link: Option<Link>,
}

/// A connection to the Rex server, attached to the agent's session.
struct Link {
    client: Client,
    session_id: String,
}

impl Agent {
    /// Connects to the pane with the Rex block ID `block`. A pane that can't
    /// be reached still gives an agent, one that shows as not connected.
    pub fn connect(block: String) -> Self {
        let mut agent = Self {
            block,
            program: None,
            link: None,
        };
        agent.program = agent.find_program().ok().flatten();
        agent
    }

    pub fn block(&self) -> &str {
        &self.block
    }

    pub fn program(&self) -> Option<&str> {
        self.program.as_deref()
    }

    pub fn is_connected(&self) -> bool {
        self.link.is_some()
    }

    /// Reads what the server has sent. Call it regularly: reading is what
    /// answers the server's pings and keeps the connection open.
    pub fn poll(&mut self) {
        let Some(link) = self.link.as_mut() else {
            return;
        };
        match link.client.pump() {
            // Nothing reacts to the session's events yet.
            Ok(()) => drop(link.client.take_events()),
            Err(_) => self.link = None,
        }
    }

    /// Sends `text` to the agent as a message: pastes it into the prompt,
    /// then presses enter to submit it.
    pub fn send(&mut self, text: &str) -> Result<()> {
        // One paste event, so that newlines in the text don't submit the
        // prompt partway through.
        self.input_event("paste", json!({ "text": text }))?;
        // Give the agent a moment to take the paste in. An enter that arrives
        // in the same read as a paste can be taken for part of the paste.
        std::thread::sleep(PAUSE_BEFORE_ENTER);
        for action in ["press", "release"] {
            self.input_event(
                "key",
                json!({
                    "key": "enter",
                    "mods": "",
                    "consumed_mods": "",
                    "text": "",
                    "unshifted_codepoint": 0,
                    "composing": false,
                    "action": action,
                }),
            )?;
        }
        Ok(())
    }

    /// Sends an input event to the pane, as if it came from the keyboard.
    fn input_event(&mut self, kind: &str, payload: Value) -> Result<()> {
        self.request(|link, block| {
            link.client.call(
                "block.event",
                json!({
                    "session_id": link.session_id,
                    "block_id": block,
                    "event": { "type": kind, "payload": payload },
                }),
            )
        })?;
        Ok(())
    }

    /// The directory the pane is working in, when Rex can tell: that of
    /// the program in its foreground, which is the agent. It changes when
    /// the agent goes to work elsewhere, as in a git worktree.
    pub fn dir(&mut self) -> Option<PathBuf> {
        let process = self.process().ok()?;
        process["foreground"]["cwd"].as_str().map(PathBuf::from)
    }

    /// Asks Rex which program is in the foreground of the pane.
    fn find_program(&mut self) -> Result<Option<String>> {
        let process = self.process()?;
        let foreground = &process["foreground"];
        let program = foreground["argv0"].as_str().or(foreground["name"].as_str());
        // A program started by its full path is known by its file name.
        Ok(program.map(|program| program.rsplit('/').next().unwrap_or(program).to_string()))
    }

    /// Asks Rex about the processes of the pane.
    fn process(&mut self) -> Result<Value> {
        self.request(|link, block| {
            link.client.block_call(
                "com.superlogical.terminal.process",
                &link.session_id,
                block,
                Value::Null,
            )
        })
    }

    /// Runs `request` on the connection, opening one first if there is none.
    /// A failure drops the connection, so the next request starts from a
    /// fresh one: the server may have closed it, or the agent's tab may have
    /// moved to another session.
    fn request<T>(
        &mut self,
        request: impl FnOnce(&mut Link, &str) -> Result<T, rex::Error>,
    ) -> Result<T> {
        let mut link = match self.link.take() {
            Some(link) => link,
            None => {
                let mut client =
                    Client::connect(ClientInfo::new("orbital", env!("CARGO_PKG_VERSION")))?;
                let session_id = client.attach_to_block(&self.block)?;
                Link { client, session_id }
            }
        };
        let result = request(&mut link, &self.block)?;
        self.link = Some(link);
        Ok(result)
    }
}
