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
//! `agent` is the connection to the agent's pane in Rex.

mod agent;
mod app;
mod cursor;
mod git;
mod keys;
mod review;
mod ui;

use std::time::Duration;

use anyhow::Result;
use clap::Parser;
use ratatui::DefaultTerminal;
use ratatui::crossterm::event::{self, Event, KeyEventKind};

use agent::Agent;
use app::App;
use keys::Keymap;

/// How long the main loop waits for a key before it reads from the Rex
/// connection again. Reading is what answers the server's pings.
const TICK: Duration = Duration::from_millis(250);

#[derive(Parser)]
#[command(version, about = "A review pane that sits beside your AI agent in Rex")]
struct Cli {
    /// The Rex block (pane) the agent runs in.
    #[arg(long, env = "ORBITAL_AGENT_BLOCK")]
    agent_block: Option<String>,
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    let agent = cli.agent_block.map(Agent::connect);
    let mut app = App::new(std::env::current_dir()?, agent);

    let mut terminal = ratatui::init();
    let result = run(&mut terminal, &mut app);
    ratatui::restore();
    result
}

fn run(terminal: &mut DefaultTerminal, app: &mut App) -> Result<()> {
    let mut keymap = Keymap::default();
    while !app.should_quit {
        app.tick();
        terminal.draw(|frame| ui::draw(frame, app))?;

        if !event::poll(TICK)? {
            continue;
        }
        let Event::Key(key) = event::read()? else {
            continue;
        };
        if key.kind != KeyEventKind::Press {
            continue;
        }
        // While a comment is being written, keys are text for it.
        if app.is_editing() {
            if let Some(edit) = keys::edit(key) {
                app.edit(edit);
            }
        } else if let Some(command) = keymap.command(key) {
            app.handle(command);
        }
    }
    Ok(())
}
