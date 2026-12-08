//! The AI agents Orbital knows, and which of them are installed.
//!
//! To add an agent, add it to [`PROVIDERS`]. For Orbital to review with it,
//! give it a [`Recipe`] too, in a module of its own under `providers`.

mod antigravity;
mod claude;
mod codex;

use std::env;
use std::ffi::{OsStr, OsString};
use std::io::{BufRead, BufReader, Read};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use anyhow::Result;
use serde::{Deserialize, Serialize};

/// An agent Orbital knows.
pub struct Provider {
    /// The agent's name, as its maker writes it.
    pub name: &'static str,
    /// The program that runs it, which is looked for by this name.
    pub program: &'static str,
    /// How to have it review changes. None until someone has worked that
    /// out with the program at hand.
    pub review: Option<Recipe>,
}

/// What a reviewer is doing, as far as its program says while it works.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Activity {
    /// Reading the file at this path.
    Reading(String),
    /// Searching the files for this.
    Searching(String),
    /// Running this command, which is written on one line.
    Running(String),
    /// Working out what to do next.
    Thinking,
    /// Writing its answer.
    Answering,
}

/// A model that an agent can review with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Model {
    /// What the agent's program takes the model by.
    pub id: String,
    /// The model's name, as it is shown.
    pub name: String,
    /// The efforts the model can be run at, the least first. Empty when
    /// there is none to pick, as when the model's effort is part of what
    /// model it is.
    pub efforts: Vec<String>,
}

/// The model an agent reviews with, and the effort it puts in. One that
/// isn't picked is left to the agent, which then takes the one that the
/// user's settings for it say.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ModelChoice {
    /// The model, by what the agent's program takes it by.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub effort: Option<String>,
}

impl ModelChoice {
    /// Whether the model and the effort can each be an argument of a
    /// command, where it is taken for nothing else.
    pub fn is_plain(&self) -> bool {
        [&self.model, &self.effort].into_iter().flatten().all(|word| is_plain(word))
    }

    /// Moves on to the model after this one among `models`, or with
    /// `back` to the one before it. Leaving the model to the agent comes
    /// before the first and after the last. An effort that the new model
    /// can't be run at is left to the agent too.
    pub fn turn_model(&mut self, models: &[Model], back: bool) {
        let ids: Vec<&str> = models.iter().map(|model| model.id.as_str()).collect();
        self.model = turned(&ids, self.model.as_deref(), back);
        let efforts = efforts(models, self.model.as_deref());
        self.effort.take_if(|effort| !efforts.contains(&effort.as_str()));
    }

    /// Moves on to the effort after this one among those the model can be
    /// run at, or with `back` to the one before it. Leaving the effort to
    /// the agent comes before the first and after the last.
    pub fn turn_effort(&mut self, models: &[Model], back: bool) {
        self.effort = turned(&efforts(models, self.model.as_deref()), self.effort.as_deref(), back);
    }
}

/// The efforts that the model with this id can be run at. For a model
/// that isn't among `models`, as when it is left to the agent, they are
/// the efforts that every one of the models can be run at.
fn efforts<'a>(models: &'a [Model], id: Option<&str>) -> Vec<&'a str> {
    let efforts = |model: &'a Model| model.efforts.iter().map(String::as_str);
    if let Some(model) = models.iter().find(|model| Some(model.id.as_str()) == id) {
        return efforts(model).collect();
    }
    let Some((first, rest)) = models.split_first() else {
        return Vec::new();
    };
    efforts(first).filter(|effort| rest.iter().all(|model| efforts(model).any(|other| other == *effort))).collect()
}

/// The option after `current` among `options`, or with `back` the one
/// before it. None is an option too, before the first and after the last,
/// and it is where a `current` that isn't among them counts as being.
fn turned(options: &[&str], current: Option<&str>, back: bool) -> Option<String> {
    // The place of None is 0, and each option's is one more than its own.
    let places = options.len() + 1;
    let place = current.and_then(|current| options.iter().position(|option| *option == current)).map_or(0, |at| at + 1);
    let next = (if back { place + places - 1 } else { place + 1 }) % places;
    next.checked_sub(1).map(|at| options[at].to_string())
}

/// Whether `word` can be an argument of a command, or a value in one,
/// where it is taken for nothing else: not for a flag, and not for the
/// end of a string. The names of models and efforts are such words.
fn is_plain(word: &str) -> bool {
    let plain = |letter: char| letter.is_ascii_alphanumeric() || "-_.:/[]".contains(letter);
    !word.is_empty() && !word.starts_with('-') && word.chars().all(plain)
}

/// How to run a provider's program for one review, follow what it does,
/// and read its answer.
#[derive(Clone, Copy)]
pub struct Recipe {
    /// The command that runs the agent on `prompt` and then exits, without
    /// a terminal to ask anything on. The agent must not be able to change
    /// files. `schema` is the JSON Schema that its answer is to fit. The
    /// agent is run with the model and the effort that `with` has, where
    /// it has one. The command prints what the agent does as it goes, a
    /// line at a time.
    ///
    /// `program` makes a command that runs the agent's program in the work
    /// tree, for the recipe to give its arguments to. A recipe that has
    /// something to ask the program first can run it for that as well.
    pub command:
        fn(program: &dyn Fn() -> Command, prompt: &str, schema: &str, with: &ModelChoice) -> Result<Command>,
    /// The models the agent can review with, in the order they are offered
    /// in. A recipe can ask the program for them, with a command that
    /// `program` makes and [`stdout_within`] runs. None when the program
    /// can't say: the model is then left to the agent.
    pub models: fn(program: &dyn Fn() -> Command) -> Vec<Model>,
    /// Whether the agent reads and searches files by running commands,
    /// for want of tools that do. It is then told that it can run them,
    /// and the command must keep what they run from changing files.
    pub runs_commands: bool,
    /// What a line that the command printed says the agent is doing, if
    /// the line says.
    pub activity: fn(line: &str) -> Option<Activity>,
    /// The agent's answer, given all that the command printed: JSON that
    /// fits the schema, with or without other text around it.
    pub answer: fn(stdout: &str, stderr: &str) -> Result<String>,
}

/// Every agent Orbital knows, in the order they are listed to the user.
pub const PROVIDERS: &[Provider] = &[
    Provider { name: "Claude Code", program: "claude", review: Some(claude::RECIPE) },
    Provider { name: "Codex", program: "codex", review: Some(codex::RECIPE) },
    Provider { name: "Antigravity", program: "agy", review: Some(antigravity::RECIPE) },
    Provider { name: "Gemini CLI", program: "gemini", review: None },
    Provider { name: "OpenCode", program: "opencode", review: None },
];

/// A provider, and where its program is when it is installed.
pub struct Detected {
    pub provider: &'static Provider,
    pub path: Option<PathBuf>,
}

/// An installed agent that Orbital can review with.
#[derive(Clone)]
pub struct Reviewer {
    /// The agent's name, as its maker writes it.
    pub name: &'static str,
    /// The name of its program, which is also what the agent is known by
    /// when it is the one in the agent's pane.
    pub program: &'static str,
    /// Where its program is.
    pub path: PathBuf,
    pub recipe: Recipe,
    /// The directories it finds programs of its own in, such as the `node`
    /// that an agent installed through npm is run by.
    pub dirs: Vec<PathBuf>,
}

impl Reviewer {
    /// A command that runs the agent's program, with nothing to read, and
    /// with the reviewer's directories to find programs in.
    pub fn command(&self) -> Command {
        let mut command = Command::new(&self.path);
        command.stdin(Stdio::null());
        if let Ok(path) = env::join_paths(&self.dirs) {
            command.env("PATH", path);
        }
        command
    }

    /// The models it can review with, as its recipe lists them. This can
    /// run its program, which can ask its maker's servers. Don't call it
    /// from the thread that draws.
    pub fn models(&self) -> Vec<Model> {
        let mut models = (self.recipe.models)(&|| self.command());
        // What a program lists becomes arguments of the command that runs
        // it, so a name that could be taken for something else is left out.
        models.retain(|model| is_plain(&model.id));
        for model in &mut models {
            model.efforts.retain(|effort| is_plain(effort));
        }
        models
    }
}

/// How long an agent's program gets to list its models.
pub const LISTING_TIMEOUT: Duration = Duration::from_secs(15);

/// What `command` prints on standard output, when it ends well within
/// `limit`. One that is still running by then is stopped.
pub fn stdout_within(mut command: Command, limit: Duration) -> Option<String> {
    let mut child = command.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().ok()?;
    // Read on another thread, so that a program that never ends can be
    // given up on.
    let (sender, printed) = mpsc::channel();
    let mut stdout = child.stdout.take()?;
    thread::spawn(move || {
        let mut printed = String::new();
        let read = stdout.read_to_string(&mut printed);
        drop(sender.send(read.ok().map(|_| printed)));
    });
    let printed = printed.recv_timeout(limit).ok().flatten();
    if printed.is_none() {
        let _ = child.kill();
    }
    let ended = child.wait().ok()?;
    printed.filter(|_| ended.success())
}

/// The installed agents that Orbital can review with, in the order of
/// [`PROVIDERS`]. Like [`search_dirs`], this starts a shell.
pub fn reviewers() -> Vec<Reviewer> {
    let dirs = search_dirs();
    let detected = detect_in(&dirs).into_iter();
    let reviewers = detected.filter_map(|found| {
        let Provider { name, program, review } = found.provider;
        Some(Reviewer { name, program, path: found.path?, recipe: (*review)?, dirs: dirs.clone() })
    });
    reviewers.collect()
}

/// What the user's shell is asked to run: print its `PATH` on a line of its
/// own, between two marks, so that it can be told from anything else that
/// starting the shell prints.
const PRINT_PATH: &str = r#"printf '\n<orbital-path>%s</orbital-path>\n' "$PATH""#;
const PATH_START: &[u8] = b"<orbital-path>";
const PATH_END: &[u8] = b"</orbital-path>";

/// How long the user's shell gets to say what its `PATH` is.
const SHELL_TIMEOUT: Duration = Duration::from_secs(5);

/// Looks for every provider's program in the directories of [`search_dirs`].
/// Like it, this starts a shell.
pub fn detect() -> Vec<Detected> {
    detect_in(&search_dirs())
}

/// The directories that programs are looked for in: those on Orbital's own
/// `PATH`, and then those on the `PATH` of the user's shell.
///
/// The two differ in Orbital's pane. Rex starts it from a login shell, which
/// doesn't read the files an interactive one does, such as ~/.zshrc, so a
/// directory that is only put on the `PATH` there is missing from Orbital's.
///
/// This starts a shell, which can take a second. Don't call it from the
/// thread that draws.
pub fn search_dirs() -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = env::var_os("PATH").map(|path| env::split_paths(&path).collect()).unwrap_or_default();
    let shell = env::var_os("SHELL").map(|shell| shell_dirs(&shell, SHELL_TIMEOUT));
    for dir in shell.unwrap_or_default() {
        if !dirs.contains(&dir) {
            dirs.push(dir);
        }
    }
    dirs
}

/// The directories on the `PATH` of an interactive login shell, which is
/// the `PATH` the user has at their prompt. Empty when `shell` can't say:
/// it doesn't start, doesn't take `-ilc`, or doesn't answer in `timeout`.
fn shell_dirs(shell: &OsStr, timeout: Duration) -> Vec<PathBuf> {
    let mut command = Command::new(shell);
    command.args(["-ilc", PRINT_PATH]).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null());
    // An interactive shell that has a terminal takes it over, to run jobs in
    // it. For as long as it did, a key read by Orbital would stop Orbital.
    // A session of its own leaves the shell with no terminal to take.
    //
    // SAFETY: between fork and exec, the closure only calls setsid, which is
    // async-signal-safe. It can't fail in a process that was just forked,
    // which leads no process group.
    unsafe {
        command.pre_exec(|| {
            libc::setsid();
            Ok(())
        });
    }
    let Ok(mut child) = command.spawn() else {
        return Vec::new();
    };

    // Read on another thread, so that a shell that never answers can be
    // given up on. The read stops at the line with the PATH and not at the
    // end of the output: a program that the shell's startup files leave
    // running would hold the output open after the shell is gone.
    let (sender, path) = mpsc::channel();
    if let Some(stdout) = child.stdout.take() {
        thread::spawn(move || {
            let path = BufReader::new(stdout).split(b'\n').map_while(Result::ok).find_map(|line| marked_path(&line));
            drop(sender.send(path));
        });
    }
    let path = path.recv_timeout(timeout).ok().flatten();
    // By now the shell has answered, and has nothing left to do, or it is
    // given up on.
    let _ = child.kill();
    let _ = child.wait();
    path.map(|path| env::split_paths(&path).collect()).unwrap_or_default()
}

/// The `PATH` in `line`, when the line is the one [`PRINT_PATH`] prints.
fn marked_path(line: &[u8]) -> Option<OsString> {
    let path = line.strip_prefix(PATH_START)?.strip_suffix(PATH_END)?;
    Some(OsStr::from_bytes(path).to_os_string())
}

/// Looks for every provider's program in `dirs`, which are searched in order.
pub fn detect_in(dirs: &[PathBuf]) -> Vec<Detected> {
    let detected = PROVIDERS.iter().map(|provider| Detected { provider, path: find_program(provider.program, dirs) });
    detected.collect()
}

/// The first file named `program` in `dirs` that can be run.
fn find_program(program: &str, dirs: &[PathBuf]) -> Option<PathBuf> {
    dirs.iter()
        // A relative entry, or an empty one, is the directory Orbital runs
        // in: the repository under review, whose files shouldn't be run.
        .filter(|dir| dir.is_absolute())
        .map(|dir| dir.join(program))
        .find(|path| is_executable(path))
}

/// Whether `path` is a file that can be run, or a link to one.
fn is_executable(path: &Path) -> bool {
    path.metadata().is_ok_and(|metadata| metadata.is_file() && metadata.permissions().mode() & 0o111 != 0)
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;
    use std::fs;
    use std::time::Instant;

    use super::*;

    /// An empty directory for one test.
    fn test_dir(name: &str) -> PathBuf {
        let dir = env::temp_dir().join(format!("orbital-providers-test-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn write_file(path: &Path, mode: u32) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, "").unwrap();
        fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
    }

    /// A program to stand for the user's shell, which runs `script`. As in
    /// a shell started with `-ilc`, `$2` is the command it was asked to run.
    fn fake_shell(dir: &Path, script: &str) -> OsString {
        let shell = dir.join("shell");
        fs::write(&shell, format!("#!/bin/sh\n{script}\n")).unwrap();
        fs::set_permissions(&shell, fs::Permissions::from_mode(0o755)).unwrap();
        shell.into_os_string()
    }

    #[test]
    fn asks_the_shell_for_its_path() {
        let dir = test_dir("shell");
        // What a startup file prints, before and after, isn't the PATH.
        let script = "echo Welcome; echo '<orbital-path>/not/this'; PATH='/one:/two words:/three'; eval \"$2\"; echo Bye";
        let shell = fake_shell(&dir, script);

        let dirs = shell_dirs(&shell, Duration::from_secs(10));
        assert_eq!(dirs, ["/one", "/two words", "/three"].map(PathBuf::from));
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_shell_that_cannot_say_has_no_path() {
        let dir = test_dir("silent");
        assert_eq!(shell_dirs(&dir.join("missing").into_os_string(), Duration::from_secs(10)), Vec::<PathBuf>::new());

        let shell = fake_shell(&dir, "echo 'unknown option: -ilc' >&2; exit 2");
        assert_eq!(shell_dirs(&shell, Duration::from_secs(10)), Vec::<PathBuf>::new());

        // One that hangs is given up on.
        let shell = fake_shell(&dir, "exec sleep 30");
        let started = Instant::now();
        assert_eq!(shell_dirs(&shell, Duration::from_millis(200)), Vec::<PathBuf>::new());
        assert!(started.elapsed() < Duration::from_secs(10));
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_shell_is_not_waited_for_once_it_has_answered() {
        let dir = test_dir("lingers");
        // A startup file leaves a program running that holds the output open.
        let shell = fake_shell(&dir, "sleep 30 & PATH=/one; eval \"$2\"");

        let started = Instant::now();
        assert_eq!(shell_dirs(&shell, Duration::from_secs(20)), [PathBuf::from("/one")]);
        assert!(started.elapsed() < Duration::from_secs(10));
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn finds_the_first_program_that_can_be_run() {
        let dir = test_dir("first");
        let dirs = ["missing", "plain", "folder", "first", "second"].map(|name| dir.join(name));
        // A file that can't be run, and a directory, both with the name.
        write_file(&dir.join("plain/claude"), 0o644);
        fs::create_dir_all(dir.join("folder/claude")).unwrap();
        write_file(&dir.join("first/claude"), 0o755);
        write_file(&dir.join("second/claude"), 0o755);

        assert_eq!(find_program("claude", &dirs), Some(dir.join("first/claude")));
        assert_eq!(find_program("codex", &dirs), None);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn follows_links_to_programs() {
        let dir = test_dir("link");
        write_file(&dir.join("versions/1.0/claude"), 0o755);
        fs::create_dir_all(dir.join("bin")).unwrap();
        std::os::unix::fs::symlink(dir.join("versions/1.0/claude"), dir.join("bin/claude")).unwrap();
        std::os::unix::fs::symlink(dir.join("versions/gone"), dir.join("bin/codex")).unwrap();

        let dirs = [dir.join("bin")];
        assert_eq!(find_program("claude", &dirs), Some(dir.join("bin/claude")));
        assert_eq!(find_program("codex", &dirs), None);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn lists_every_provider_installed_or_not() {
        let dir = test_dir("every");
        write_file(&dir.join("codex"), 0o755);

        let detected = detect_in(std::slice::from_ref(&dir));
        let programs: Vec<_> = detected.iter().map(|detected| detected.provider.program).collect();
        assert_eq!(programs, PROVIDERS.iter().map(|provider| provider.program).collect::<Vec<_>>());
        for detected in &detected {
            let installed = detected.provider.program == "codex";
            assert_eq!(detected.path, installed.then(|| dir.join("codex")));
        }
        fs::remove_dir_all(&dir).unwrap();
    }

    fn model(id: &str, efforts: &[&str]) -> Model {
        let efforts = efforts.iter().map(|effort| effort.to_string()).collect();
        Model { id: id.to_string(), name: id.to_uppercase(), efforts }
    }

    fn choice(model: Option<&str>, effort: Option<&str>) -> ModelChoice {
        ModelChoice { model: model.map(str::to_string), effort: effort.map(str::to_string) }
    }

    #[test]
    fn a_choice_goes_round_the_models_and_their_efforts() {
        let models = [model("large", &["low", "high", "max"]), model("small", &["low", "high"]), model("fixed", &[])];
        let mut picked = ModelChoice::default();
        // The agent's own model is before the first and after the last.
        let mut seen = Vec::new();
        for _ in 0..4 {
            picked.turn_model(&models, false);
            seen.push(picked.model.clone());
        }
        assert_eq!(seen, [Some("large".to_string()), Some("small".to_string()), Some("fixed".to_string()), None]);
        picked.turn_model(&models, true);
        assert_eq!(picked, choice(Some("fixed"), None));

        // The efforts are those of the model, and none is one of them.
        let mut picked = choice(Some("small"), None);
        picked.turn_effort(&models, true);
        assert_eq!(picked.effort.as_deref(), Some("high"));
        picked.turn_effort(&models, false);
        assert_eq!(picked.effort, None);
        picked.turn_effort(&models, false);
        assert_eq!(picked.effort.as_deref(), Some("low"));
        let mut picked = choice(Some("fixed"), None);
        picked.turn_effort(&models, false);
        assert_eq!(picked.effort, None);

        // An effort is kept for as long as the model can be run at it.
        let mut picked = choice(Some("large"), Some("max"));
        picked.turn_model(&models, true);
        assert_eq!(picked, choice(None, None));
        let mut picked = choice(Some("large"), Some("high"));
        picked.turn_model(&models, false);
        assert_eq!(picked, choice(Some("small"), Some("high")));
        picked.turn_model(&models, false);
        assert_eq!(picked, choice(Some("fixed"), None));
    }

    #[test]
    fn a_model_left_to_the_agent_has_the_efforts_they_all_have() {
        let models = [model("large", &["low", "high", "max"]), model("small", &["low", "high"])];
        assert_eq!(efforts(&models, None), ["low", "high"]);
        // So has one that isn't listed, such as one picked before the
        // agent stopped offering it. From there, the next is the first.
        assert_eq!(efforts(&models, Some("retired")), ["low", "high"]);
        let mut picked = choice(Some("retired"), Some("high"));
        picked.turn_model(&models, false);
        assert_eq!(picked, choice(Some("large"), Some("high")));
        // With no models known, there is nothing to turn to.
        let mut picked = choice(None, None);
        picked.turn_model(&[], false);
        picked.turn_effort(&[], false);
        assert_eq!(picked, choice(None, None));
        assert_eq!(efforts(&[], None), Vec::<&str>::new());
    }

    #[test]
    fn only_plain_names_become_arguments() {
        for plain in ["opus", "gpt-5.6-luna", "claude-opus-5-5[1m]", "us.anthropic.claude-opus-5-5-v1:0", "xhigh"] {
            assert!(is_plain(plain), "{plain}");
        }
        for other in ["", "--dangerously-skip-permissions", "high\" approval_policy=\"", "two words"] {
            assert!(!is_plain(other), "{other}");
        }
        assert!(choice(Some("opus"), Some("high")).is_plain() && choice(None, None).is_plain());
        assert!(!choice(Some("opus"), Some("-x")).is_plain());

        // A reviewer leaves out what its program lists by another name.
        let recipe = Recipe {
            command: |program, _, _, _| Ok(program()),
            models: |_| vec![model("large", &["low", "--high"]), model("--print", &[]), model("small", &[])],
            runs_commands: false,
            activity: |_| None,
            answer: |_, _| Ok(String::new()),
        };
        let path = PathBuf::from("/bin/sh");
        let reviewer = Reviewer { name: "Test", program: "sh", path, recipe, dirs: Vec::new() };
        assert_eq!(reviewer.models(), [model("large", &["low"]), model("small", &[])]);
    }

    #[test]
    fn a_program_is_asked_within_a_time() {
        let shell = |script: &str| {
            let mut command = Command::new("/bin/sh");
            command.args(["-c", script]);
            command
        };
        assert_eq!(stdout_within(shell("echo one; echo two >&2"), Duration::from_secs(10)).as_deref(), Some("one\n"));
        // What a program that failed printed is no answer.
        assert_eq!(stdout_within(shell("echo one; exit 1"), Duration::from_secs(10)), None);
        assert_eq!(stdout_within(Command::new("/nonexistent/agent"), Duration::from_secs(10)), None);
        // One that hangs is given up on.
        let started = Instant::now();
        assert_eq!(stdout_within(shell("echo one; exec sleep 30"), Duration::from_millis(200)), None);
        assert!(started.elapsed() < Duration::from_secs(10));
    }

    #[test]
    fn no_two_providers_share_a_program() {
        let programs: HashSet<_> = PROVIDERS.iter().map(|provider| provider.program).collect();
        assert_eq!(programs.len(), PROVIDERS.len());
    }
}
