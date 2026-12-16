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
//! when files change on disk, `saved` keeps the review between runs,
//! `config` reads what the user has set and what a repository asks of its
//! reviews, `update` finds and installs newer releases, and `providers`
//! lists the agents Orbital knows and finds the installed ones. `reviewer`
//! has one of them review the changes, and `summary` is how the agent that
//! made the changes tells the reviewer what they are for.

mod agent;
mod app;
mod cache;
mod config;
mod cursor;
mod git;
mod keys;
mod providers;
mod review;
mod reviewer;
mod saved;
mod summary;
mod terminal;
mod ui;
mod update;
mod watch;

use std::path::PathBuf;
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
use config::Config;
use git::Repo;
use keys::Keymap;
use watch::Watch;

/// How long the main loop waits for something to happen before it reads
/// from the Rex connection again. Reading is what answers the server's pings.
const TICK: Duration = Duration::from_secs(1);

/// How long it waits instead while a review is awaited, which is how often
/// the mark that shows the waiting moves on.
const WAITING_TICK: Duration = Duration::from_millis(120);

#[derive(Parser)]
#[command(version, about = "A review pane that sits beside your AI agent in Rex")]
struct Cli {
    /// The Rex block (pane) the agent runs in.
    #[arg(long, env = "ORBITAL_AGENT_BLOCK")]
    agent_block: Option<String>,

    /// Don't ask GitHub, once a day, whether there is a newer release,
    /// whatever the config file says.
    #[arg(long, env = "ORBITAL_NO_UPDATE_CHECK", value_parser = FalseyValueParser::new())]
    no_update_check: bool,

    #[command(subcommand)]
    command: Option<CliCommand>,
}

#[derive(Subcommand)]
enum CliCommand {
    /// Install the latest release over this one.
    Update,
    /// List the agents Orbital knows, and where each one is installed.
    Agents,
    /// Give Orbital the summary of the work, on standard input, that it
    /// asked the agent for. A reviewer is told it.
    Summary,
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
    /// The reviewer went on to do this.
    ReviewerDoing(providers::Activity),
    /// The installed agents that can review were found.
    Reviewers(Vec<providers::Reviewer>),
    /// The reviewer with this program said which models it can review
    /// with, or couldn't.
    Models(&'static str, Vec<providers::Model>),
    /// A review by another agent finished, or failed.
    Reviewed(Result<reviewer::Outcome>),
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    match cli.command {
        Some(CliCommand::Update) => return update::install(),
        Some(CliCommand::Agents) => {
            print_agents();
            return Ok(());
        }
        Some(CliCommand::Summary) => return summary::give(&std::env::current_dir()?),
        None => {}
    }
    let agent = cli.agent_block.map(Agent::connect);
    let (config, mistake) = match config::user() {
        Ok(config) => (config, None),
        Err(mistake) => (Config::default(), Some(mistake)),
    };
    // A file that can't be gone by may have said not to ask.
    let check_for_update = !cli.no_update_check && config.update_check && mistake.is_none();
    let mut app = App::new(std::env::current_dir()?, agent, config);
    if let Some(mistake) = mistake {
        // The mistake comes early, since a narrow pane cuts the line short.
        app.error(format!("config.toml isn't used: {mistake:#}."));
    }

    ratatui::run(|terminal| run(terminal, &mut app, check_for_update))
}

/// Prints each agent Orbital knows on a line: its name, its program, where
/// the program is installed, and whether Orbital can review with it.
fn print_agents() {
    let detected = providers::detect();
    let width = |text: fn(&providers::Provider) -> &str| {
        detected.iter().map(|detected| text(detected.provider).len()).max().unwrap_or(0)
    };
    let (name_width, program_width) = (width(|provider| provider.name), width(|provider| provider.program));
    for detected in &detected {
        let provider = detected.provider;
        let place = match &detected.path {
            Some(path) => path.display().to_string(),
            None => "not installed".to_string(),
        };
        let reviews = if provider.review.is_some() { "  (can review)" } else { "" };
        println!("{:name_width$}  {:program_width$}  {place}{reviews}", provider.name, provider.program);
    }
}

fn run(terminal: &mut DefaultTerminal, app: &mut App, check_for_update: bool) -> Result<()> {
    // The terminal answers where keys are read, so it is asked for its
    // colors before anything reads them.
    let tints = terminal::colors().map(ui::Tints::new);
    let (sender, messages) = mpsc::channel();
    read_keys(sender.clone());
    if check_for_update {
        look_for_update(sender.clone());
    }
    find_reviewers(sender.clone());

    // The watch on the work tree, with the work tree's root, or why it
    // couldn't start, once tried.
    let mut watch: Option<(PathBuf, Result<Watch>)> = None;
    let mut keymap = Keymap::default();
    while !app.should_quit {
        app.tick();

        // The work tree may only be found later, when r is pressed in a
        // directory that has since become a repository, and it gives way
        // to another when the agent goes to work in that one.
        if let Some(repo) = &app.repo
            && watch.as_ref().is_none_or(|(root, _)| root != repo.root())
        {
            let started = watch_work_tree(repo, &sender);
            let root = repo.root().to_path_buf();
            if let Err(err) = &started {
                app.error(format!("{err:#}. Press r to read the changes again."));
            }
            watch = Some((root, started));
        }
        terminal.draw(|frame| ui::draw(frame, app, tints.as_ref()))?;

        // Wait for the next message, for at most one tick, and take with
        // it the ones that have queued up behind it. However many times the
        // files changed, they are read once.
        let tick = if app.reviewing.is_some() { WAITING_TICK } else { TICK };
        let next = messages.recv_timeout(tick).ok();
        let mut files_changed = false;
        for message in next.into_iter().chain(messages.try_iter()) {
            match message {
                Message::Key(key) => {
                    // While a comment is being written, keys are text for it.
                    if app.is_editing() {
                        if let Some(edit) = keys::edit(key) {
                            app.edit(edit);
                        }
                    } else if app.is_picking() {
                        // While a reviewer is picked, keys are for that.
                        if let Some(pick) = keys::pick(key) {
                            app.pick(pick);
                        }
                    } else if let Some(command) = keymap.command(key) {
                        app.handle(command);
                    }
                }
                Message::FilesChanged => files_changed = true,
                Message::UpdateAvailable(version) => app.update = Some(version),
                Message::Reviewers(reviewers) => app.set_reviewers(reviewers),
                Message::Models(program, models) => app.set_models(program, models),
                Message::ReviewerDoing(activity) => app.reviewer_doing(activity),
                Message::Reviewed(outcome) => app.reviewed(outcome),
                // Drawing again is all that a new size calls for.
                Message::Resized => {}
            }
        }
        if files_changed {
            app.reload();
        }
        if let Some(request) = app.take_review_request() {
            start_review(request, sender.clone());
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

/// Sends the installed agents that can review, from a thread, since finding
/// them starts a shell. The models of each follow, from a thread of its
/// own: an agent may ask its maker's servers for them, and the others
/// aren't kept waiting for that.
fn find_reviewers(sender: Sender<Message>) {
    thread::spawn(move || {
        let reviewers = providers::reviewers();
        let _ = sender.send(Message::Reviewers(reviewers.clone()));
        for reviewer in reviewers {
            let sender = sender.clone();
            thread::spawn(move || drop(sender.send(Message::Models(reviewer.program, reviewer.models()))));
        }
    });
}

/// Has another agent review the changes, on a thread that can take as long
/// as the agent does, and sends what the agent does and what comes of it.
fn start_review(request: reviewer::Request, sender: Sender<Message>) {
    thread::spawn(move || {
        let doing = sender.clone();
        let doing = move |activity| drop(doing.send(Message::ReviewerDoing(activity)));
        let _ = sender.send(Message::Reviewed(reviewer::review(&request, doing)));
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

/// Starts watching the work tree of `repo`. Each change there sends a
/// message.
fn watch_work_tree(repo: &Repo, sender: &Sender<Message>) -> Result<Watch> {
    let sender = sender.clone();
    watch::watch(repo.root(), repo.git_dir(), repo.common_dir(), move || drop(sender.send(Message::FilesChanged)))
}
