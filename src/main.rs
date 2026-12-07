//! Orbital: a pane that sits beside an AI agent in Rex and shows what the
//! agent has changed.
//!
//! The modules keep three concerns apart:
//!
//! - `git` reads the changes and knows nothing about the terminal.
//! - `ui` draws, and decides nothing.
//! - `review` holds the comments and words the message that sends them.
//! - `app` holds the state between them, and `keys` turns key presses into
//!   the commands that change it.
//!
//! `agent` is the connection to the agent's pane in Rex, `watch` notices
//! when files change on disk, `saved` keeps the review between runs, and
//! `update` finds and installs newer releases.

mod agent;
mod app;
mod cursor;
mod git;
mod keys;
mod review;
mod saved;
mod ui;
mod update;
mod watch;

use std::path::Path;
use std::sync::mpsc::{self, Sender};
use std::thread;
use std::time::Duration;

use anyhow::Result;
use clap::builder::FalseyValueParser;
use clap::{Parser, Subcommand};
use ratatui::DefaultTerminal;
use ratatui::crossterm::event::{self, Event, KeyEvent, KeyEventKind};

use agent::Agent;
use app::App;
use keys::Keymap;
use watch::Watch;

/// How long the main loop waits for something to happen before it reads
/// from the Rex connection again. Reading is what answers the server's pings.
const TICK: Duration = Duration::from_secs(1);

#[derive(Parser)]
#[command(version, about = "A review pane that sits beside your AI agent in Rex")]
struct Cli {
    /// The Rex block (pane) the agent runs in.
    #[arg(long, env = "ORBITAL_AGENT_BLOCK")]
    agent_block: Option<String>,

    /// Don't ask GitHub, once a day, whether there is a newer release.
    #[arg(long, env = "ORBITAL_NO_UPDATE_CHECK", value_parser = FalseyValueParser::new())]
    no_update_check: bool,

    #[command(subcommand)]
    command: Option<CliCommand>,
}

#[derive(Subcommand)]
enum CliCommand {
    /// Install the latest release over this one.
    Update,
}

/// Something the main loop reacts to. Each kind comes from a thread of its
/// own, and all of them arrive on one channel.
enum Message {
    Key(KeyEvent),
    /// The terminal changed size.
    Resized,
    /// Files in the work tree changed.
    FilesChanged,
    /// There is a release newer than this build.
    UpdateAvailable(String),
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    if let Some(CliCommand::Update) = cli.command {
        return update::install();
    }
    let agent = cli.agent_block.map(Agent::connect);
    let mut app = App::new(std::env::current_dir()?, agent);

    ratatui::run(|terminal| run(terminal, &mut app, !cli.no_update_check))
}

fn run(terminal: &mut DefaultTerminal, app: &mut App, check_for_update: bool) -> Result<()> {
    let (sender, messages) = mpsc::channel();
    read_keys(sender.clone());
    if check_for_update {
        look_for_update(sender.clone());
    }

    // The watch on the work tree, or why it couldn't start, once tried.
    let mut watch: Option<Result<Watch>> = None;
    let mut keymap = Keymap::default();
    while !app.should_quit {
        // The work tree may only be found later, when r is pressed in a
        // directory that has since become a repository.
        if watch.is_none()
            && let Some(repo) = &app.repo
        {
            let started = watch_work_tree(repo.root(), repo.git_dir(), &sender);
            if let Err(err) = &started {
                app.error(format!("{err:#}. Press r to read the changes again."));
            }
            watch = Some(started);
        }

        app.tick();
        terminal.draw(|frame| ui::draw(frame, app))?;

        // Wait for the next message, for at most one tick, and take with
        // it the ones that have queued up behind it. However many times the
        // files changed, they are read once.
        let next = messages.recv_timeout(TICK).ok();
        let mut files_changed = false;
        for message in next.into_iter().chain(messages.try_iter()) {
            match message {
                Message::Key(key) => {
                    // While a comment is being written, keys are text for it.
                    if app.is_editing() {
                        if let Some(edit) = keys::edit(key) {
                            app.edit(edit);
                        }
                    } else if let Some(command) = keymap.command(key) {
                        app.handle(command);
                    }
                }
                Message::FilesChanged => files_changed = true,
                Message::UpdateAvailable(version) => app.update = Some(version),
                // Drawing again is all that a new size calls for.
                Message::Resized => {}
            }
        }
        if files_changed {
            app.reload();
        }
        app.persist();
    }
    app.persist();
    Ok(())
}

/// Sends key presses and size changes from a thread that reads the terminal.
fn read_keys(sender: Sender<Message>) {
    thread::spawn(move || {
        loop {
            let message = match event::read() {
                Ok(Event::Key(key)) if key.kind == KeyEventKind::Press => Message::Key(key),
                Ok(Event::Resize(..)) => Message::Resized,
                Ok(_) => continue,
                Err(_) => return,
            };
            if sender.send(message).is_err() {
                return;
            }
        }
    });
}

/// Sends the latest release, if it is newer than this build, from a thread
/// that can take as long as GitHub does to answer.
fn look_for_update(sender: Sender<Message>) {
    thread::spawn(move || {
        if let Some(version) = update::available() {
            let _ = sender.send(Message::UpdateAvailable(version));
        }
    });
}

/// Starts watching the work tree at `root`, whose repository is `git_dir`.
/// Each change there sends a message.
fn watch_work_tree(root: &Path, git_dir: &Path, sender: &Sender<Message>) -> Result<Watch> {
    let sender = sender.clone();
    watch::watch(root, git_dir, move || drop(sender.send(Message::FilesChanged)))
}
