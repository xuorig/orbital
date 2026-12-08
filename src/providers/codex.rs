//! Codex, OpenAI's agent, whose program is `codex`.
//!
//! Worked out with codex-cli 0.174.0.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::{fs, process};

use anyhow::{Context, Result, bail, ensure};
use serde::Deserialize;
use serde_json::Value;

use super::{Activity, LISTING_TIMEOUT, Model, ModelChoice, Recipe, stdout_within};
use crate::cache;

/// codex has no tool that reads a file or searches: it runs commands for
/// that, such as `sed` and `rg`.
pub const RECIPE: Recipe = Recipe { command, models, runs_commands: true, activity, answer };

/// What codex prints first on standard error when its input is no
/// terminal, which says nothing of how the run went.
const STDIN_NOTICE: &str = "Reading additional input from stdin";

/// The schema's file in Orbital's cache. codex takes the schema from a
/// file, and this one is the same for every review, so no review leaves a
/// file of its own behind.
const SCHEMA_FILE: &str = "codex-schema.json";

fn command(program: &dyn Fn() -> Command, prompt: &str, schema: &str, with: &ModelChoice) -> Result<Command> {
    let servers = mcp_servers(program())?;
    let schema_file = cache::dir().and_then(|dir| kept(&dir.join(SCHEMA_FILE), &strict(schema)));
    Ok(review(program(), prompt, &servers, schema_file.as_deref(), with))
}

/// The models that codex has, which it is asked for.
fn models(program: &dyn Fn() -> Command) -> Vec<Model> {
    let mut codex = program();
    codex.args(["debug", "models"]);
    stdout_within(codex, LISTING_TIMEOUT).map(|listed| listed_models(&listed)).unwrap_or_default()
}

/// What `codex debug models` prints: every model codex knows, with far
/// more about each than is read here.
#[derive(Deserialize)]
struct Catalog {
    models: Vec<Listed>,
}

#[derive(Deserialize)]
struct Listed {
    slug: String,
    display_name: Option<String>,
    /// `list` for a model that codex offers the user, and `hide` for one
    /// it keeps for its own use.
    visibility: Option<String>,
    #[serde(default)]
    supported_reasoning_levels: Vec<Level>,
}

#[derive(Deserialize)]
struct Level {
    effort: String,
}

/// The models in what `codex debug models` printed that codex offers the
/// user, in its order, which starts with the one it would rather be run
/// with. None when that is no catalog.
fn listed_models(listed: &str) -> Vec<Model> {
    let Ok(catalog) = serde_json::from_str::<Catalog>(listed) else {
        return Vec::new();
    };
    let offered = catalog.models.into_iter().filter(|model| model.visibility.as_deref() == Some("list"));
    let models = offered.map(|model| Model {
        name: model.display_name.unwrap_or_else(|| model.slug.clone()),
        id: model.slug,
        efforts: model.supported_reasoning_levels.into_iter().map(|level| level.effort).collect(),
    });
    models.collect()
}

/// `codex`, given what makes it review: answer `prompt`, with none of the
/// MCP `servers` it has, to fit the schema in `schema_file`, and with the
/// model and effort that `with` has.
fn review(
    mut codex: Command,
    prompt: &str,
    servers: &[String],
    schema_file: Option<&Path>,
    with: &ModelChoice,
) -> Command {
    // One event a line as codex works. The last thing it says is the
    // answer.
    codex.args(["exec", "--json"]);
    // Without a file for the schema, the prompt still asks for JSON, and
    // says what goes in it.
    if let Some(schema_file) = schema_file {
        codex.arg("--output-schema").arg(schema_file);
    }
    codex
        // What codex runs can read files and can't write them, and neither
        // can the tool it edits files with.
        .args(["--sandbox", "read-only"])
        // There is nobody to approve anything. What the sandbox stops goes
        // back to the model as a failure.
        .args(["--config", r#"approval_policy="never""#]);
    // Without either, codex runs as the user's settings for it say.
    if let Some(model) = &with.model {
        codex.args(["--model", model]);
    }
    if let Some(effort) = &with.effort {
        codex.args(["--config", &format!(r#"model_reasoning_effort="{effort}""#)]);
    }
    // The tools of an MCP server run outside the sandbox, and one that
    // needs no approval could change a file. A server is turned off by its
    // name: codex has no setting that turns them all off.
    for server in servers {
        codex.args(["--config", &format!("mcp_servers.{server}.enabled=false")]);
    }
    codex
        // Apps and plugins bring tools of their own too.
        .args(["--disable", "apps", "--disable", "plugins"])
        // The rules that the user and the project keep for commands aren't
        // for this run: what a command can do here is for the sandbox
        // alone to say. And the review is no session to come back to.
        .args(["--ignore-rules", "--ephemeral"])
        // After the dashes, the prompt can't be taken for a flag or for a
        // subcommand.
        .args(["--", prompt]);
    codex
}

/// The names of the MCP servers that `codex` has where it is run, which
/// it is asked for. Not knowing them is a failure: the review would run
/// with them.
fn mcp_servers(mut codex: Command) -> Result<Vec<String>> {
    let listed = codex.args(["mcp", "list", "--json"]).output().context("Its program didn't start")?;
    let (stdout, stderr) = (String::from_utf8_lossy(&listed.stdout), String::from_utf8_lossy(&listed.stderr));
    server_names(&stdout).with_context(|| {
        let because = stderr.lines().map(str::trim).find(|line| !line.is_empty());
        let because = because.map(|line| format!(": {line}")).unwrap_or_default();
        format!("Its MCP servers couldn't be listed, to review without them{because}")
    })
}

/// An MCP server, as `codex mcp list --json` lists it.
#[derive(Deserialize)]
struct Server {
    name: String,
}

/// The names in what `codex mcp list --json` printed.
fn server_names(listed: &str) -> Result<Vec<String>> {
    let servers: Vec<Server> = serde_json::from_str(listed)?;
    let names = servers.into_iter().map(|server| {
        // The name becomes part of a setting's, where a dot or a quote
        // would make it the name of another.
        let plain = |letter: char| letter.is_ascii_alphanumeric() || letter == '_' || letter == '-';
        ensure!(!server.name.is_empty() && server.name.chars().all(plain), "the name {:?} isn't a plain one", server.name);
        Ok(server.name)
    });
    names.collect()
}

/// `file`, once it holds `contents`, which it is only written with when
/// it doesn't already. None when it can't be written.
fn kept(file: &Path, contents: &str) -> Option<PathBuf> {
    if fs::read_to_string(file).is_ok_and(|kept| kept == contents) {
        return Some(file.to_path_buf());
    }
    fs::create_dir_all(file.parent()?).ok()?;
    // Written whole under another name and then moved, so that a codex
    // that another Orbital started never reads half of it.
    let whole = file.with_extension(format!("{}.new", process::id()));
    let moved = fs::write(&whole, contents).and_then(|()| fs::rename(&whole, file));
    if moved.is_err() {
        let _ = fs::remove_file(&whole);
    }
    moved.ok().map(|()| file.to_path_buf())
}

/// The schema as OpenAI takes one: every object in it says that it has no
/// properties but the ones it lists. OpenAI refuses a schema that leaves
/// that open.
fn strict(schema: &str) -> String {
    fn close(schema: &mut Value) {
        match schema {
            Value::Object(fields) => {
                if fields.get("type").is_some_and(|kind| kind == "object") {
                    fields.insert("additionalProperties".to_string(), Value::Bool(false));
                }
                fields.values_mut().for_each(close);
            }
            Value::Array(items) => items.iter_mut().for_each(close),
            _ => {}
        }
    }
    let Ok(mut parsed) = serde_json::from_str::<Value>(schema) else {
        return schema.to_string();
    };
    close(&mut parsed);
    parsed.to_string()
}

fn activity(line: &str) -> Option<Activity> {
    let event: Value = serde_json::from_str(line).ok()?;
    let item = &event["item"];
    match (event["type"].as_str()?, item["type"].as_str()) {
        // The prompt is with the model.
        ("turn.started", _) => Some(Activity::Thinking),
        ("item.started", Some("command_execution")) => Some(Activity::Running(script(item["command"].as_str()?))),
        // The command has ended, and the model has what it printed.
        ("item.completed", Some("command_execution")) => Some(Activity::Thinking),
        // What codex says isn't shown as it is written, so the answer is
        // whole by the time there is an event for it.
        _ => None,
    }
}

/// The command as the model wrote it, on one line. What codex prints is
/// the shell it ran with that command for it to run, such as
/// `/bin/zsh -lc "rg -n main src"`.
fn script(command: &str) -> String {
    let words = shlex::split(command);
    let script = match words.as_deref() {
        Some([_shell, flag, script]) if flag == "-lc" || flag == "-c" => script,
        _ => command,
    };
    script.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn answer(stdout: &str, stderr: &str) -> Result<String> {
    let events: Vec<Value> = stdout.lines().filter_map(|line| serde_json::from_str(line).ok()).collect();
    let is = |event: &Value, kind: &str| event["type"] == kind;
    let Some(ended) = events.iter().rfind(|event| is(event, "turn.completed") || is(event, "turn.failed")) else {
        // Without either event there is only what codex said went wrong.
        let said = stderr.lines().map(str::trim).find(|line| !line.is_empty() && !line.starts_with(STDIN_NOTICE));
        let because = said.map(|line| format!(": {line}")).unwrap_or_default();
        bail!("Codex stopped without an answer{because}");
    };
    if is(ended, "turn.failed") {
        bail!("Codex failed: {}", reason(ended["error"]["message"].as_str().unwrap_or_default()));
    }
    // The last thing codex said is the answer. Before it, codex may have
    // said what it was about to do.
    let said = events.iter().rfind(|event| is(event, "item.completed") && event["item"]["type"] == "agent_message");
    match said.and_then(|event| event["item"]["text"].as_str()) {
        Some(text) if !text.trim().is_empty() => Ok(text.to_string()),
        _ => bail!("Codex gave no answer"),
    }
}

/// Why a turn failed, given the message it failed with. An error from
/// OpenAI is passed on as it came: as JSON, with the message inside.
fn reason(message: &str) -> String {
    let from_openai = serde_json::from_str::<Value>(message).ok();
    let inside = from_openai.as_ref().and_then(|error| error["error"]["message"].as_str());
    // It is shown as the start of a sentence, which ends after it.
    inside.unwrap_or(message).trim().trim_end_matches('.').to_string()
}

#[cfg(test)]
mod tests {
    use std::env;
    use std::os::unix::fs::PermissionsExt;

    use serde_json::json;

    use super::*;

    fn started(command: &str) -> String {
        let item = json!({"id": "item_1", "type": "command_execution", "command": command, "status": "in_progress"});
        json!({"type": "item.started", "item": item}).to_string()
    }

    fn said(text: &str) -> String {
        let item = json!({"id": "item_0", "type": "agent_message", "text": text});
        json!({"type": "item.completed", "item": item}).to_string()
    }

    const COMPLETED: &str = r#"{"type":"turn.completed","usage":{"input_tokens":40407,"output_tokens":320}}"#;

    /// An empty directory for one test.
    fn test_dir(name: &str) -> PathBuf {
        let dir = env::temp_dir().join(format!("orbital-codex-test-{}-{name}", process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn args(command: &Command) -> Vec<String> {
        command.get_args().map(|arg| arg.to_string_lossy().into_owned()).collect()
    }

    #[test]
    fn the_reviewer_runs_in_a_sandbox_that_only_reads() {
        let servers = ["notes".to_string(), "issue-tracker".to_string()];
        let schema_file = Path::new("/cache/orbital/codex-schema.json");
        let with = ModelChoice::default();
        let args = args(&review(Command::new("/bin/codex"), "--help me review", &servers, Some(schema_file), &with));
        assert_eq!(&args[..4], ["exec", "--json", "--output-schema", "/cache/orbital/codex-schema.json"]);
        let sandbox = args.iter().position(|arg| arg == "--sandbox").unwrap();
        assert_eq!(args[sandbox + 1], "read-only");
        assert!(args.contains(&r#"approval_policy="never""#.to_string()));
        // Each of its MCP servers is turned off.
        for setting in ["mcp_servers.notes.enabled=false", "mcp_servers.issue-tracker.enabled=false"] {
            let at = args.iter().position(|arg| arg == setting).unwrap();
            assert_eq!(args[at - 1], "--config");
        }
        // The prompt is last, where it is taken for nothing else.
        assert_eq!(&args[args.len() - 2..], ["--", "--help me review"]);

        // With nowhere to keep the schema, codex is run without it.
        let args = self::args(&review(Command::new("/bin/codex"), "Review this.", &[], None, &with));
        assert_eq!(&args[..3], ["exec", "--json", "--sandbox"]);
        assert!(!args.iter().any(|arg| arg.starts_with("mcp_servers.")));
        // The model and the effort are left to codex.
        assert!(!args.iter().any(|arg| arg == "--model" || arg.starts_with("model_reasoning_effort")));
    }

    #[test]
    fn the_reviewer_runs_with_the_model_and_effort_picked() {
        let with = ModelChoice { model: Some("gpt-6-luna".to_string()), effort: Some("high".to_string()) };
        let args = args(&review(Command::new("/bin/codex"), "Review this.", &[], None, &with));
        let model = args.iter().position(|arg| arg == "--model").unwrap();
        assert_eq!(&args[model..model + 4], ["--model", "gpt-6-luna", "--config", r#"model_reasoning_effort="high""#]);
        // The prompt is still last.
        assert_eq!(&args[args.len() - 2..], ["--", "Review this."]);

        // An effort alone is given to the model that codex is set to run.
        let with = ModelChoice { model: None, effort: Some("low".to_string()) };
        let args = self::args(&review(Command::new("/bin/codex"), "Review this.", &[], None, &with));
        assert!(args.contains(&r#"model_reasoning_effort="low""#.to_string()));
        assert!(!args.contains(&"--model".to_string()));
    }

    #[test]
    fn codex_is_asked_for_its_models() {
        let levels = |efforts: &[&str]| {
            efforts.iter().map(|effort| json!({"effort": effort, "description": ""})).collect::<Vec<_>>()
        };
        let (kept_back, offered) = (levels(&["low"]), levels(&["low", "medium", "high"]));
        let listed = json!({"models": [
            {"slug": "gpt-reserve", "display_name": "GPT-Reserve", "visibility": "hide", "supported_reasoning_levels": kept_back},
            {"slug": "gpt-6-luna", "display_name": "GPT-6-Luna", "visibility": "list", "supported_reasoning_levels": offered},
            {"slug": "gpt-5.6-luna", "visibility": "list", "priority": 4},
        ]});
        let efforts = ["low", "medium", "high"].map(str::to_string).to_vec();
        let expected = [
            Model { id: "gpt-6-luna".to_string(), name: "GPT-6-Luna".to_string(), efforts },
            Model { id: "gpt-5.6-luna".to_string(), name: "gpt-5.6-luna".to_string(), efforts: Vec::new() },
        ];
        assert_eq!(listed_models(&listed.to_string()), expected);
        assert_eq!(listed_models("error: unrecognized subcommand 'models'"), []);

        // A program to stand for codex, which lists what `$LISTED` holds.
        let codex = || {
            let mut codex = Command::new("/bin/sh");
            codex.args(["-c", r#"[ "$*" = "debug models" ] && printf '%s' "$LISTED" || exit 2"#, "codex"]);
            codex.env("LISTED", listed.to_string());
            codex
        };
        assert_eq!(models(&codex), expected);
        // One that can't list them has none to offer.
        assert_eq!(models(&|| Command::new("/nonexistent/codex")), []);
    }

    #[test]
    fn codex_is_asked_for_its_mcp_servers() {
        // A program to stand for codex, which lists what `$LISTED` holds.
        let codex = |listed: &str| {
            let mut codex = Command::new("/bin/sh");
            codex.args(["-c", r#"[ "$*" = "mcp list --json" ] && printf '%s' "$LISTED" || exit 2"#, "codex"]);
            codex.env("LISTED", listed);
            codex
        };
        let listed = r#"[
            {"name": "notes", "enabled": true, "transport": {"type": "stdio", "command": "notes-mcp"}},
            {"name": "issue-tracker", "enabled": false, "transport": {"type": "streamable_http", "url": "https://x"}}
        ]"#;
        // One that is off already is turned off like the others.
        assert_eq!(mcp_servers(codex(listed)).unwrap(), ["notes", "issue-tracker"]);
        assert_eq!(mcp_servers(codex("[]")).unwrap(), Vec::<String>::new());

        // The review doesn't go on without knowing them.
        let mut failing = Command::new("/bin/sh");
        failing.args(["-c", "echo 'Error: failed to load configuration' >&2; exit 1"]);
        let error = format!("{:#}", mcp_servers(failing).unwrap_err());
        let cannot = "Its MCP servers couldn't be listed, to review without them";
        assert!(error.starts_with(&format!("{cannot}: Error: failed to load configuration: ")), "{error}");
        let error = format!("{:#}", mcp_servers(codex(r#"[{"name": "a.b"}]"#)).unwrap_err());
        assert_eq!(error, format!(r#"{cannot}: the name "a.b" isn't a plain one"#));
        let error = format!("{:#}", mcp_servers(Command::new("/nonexistent/codex")).unwrap_err());
        assert!(error.starts_with("Its program didn't start"), "{error}");
    }

    #[test]
    fn the_schema_closes_every_object() {
        let schema = r#"{"type":"object","properties":{"findings":{"type":"array","items":{"type":"object"}}}}"#;
        let strict: Value = serde_json::from_str(&strict(schema)).unwrap();
        assert_eq!(strict["additionalProperties"], false);
        assert_eq!(strict["properties"]["findings"]["items"]["additionalProperties"], false);
        assert!(strict["properties"]["findings"].get("additionalProperties").is_none());
        assert_eq!(strict["properties"]["findings"]["type"], "array");
        // What is no schema is left as it is.
        assert_eq!(self::strict("not JSON"), "not JSON");
    }

    #[test]
    fn the_schema_is_kept_in_one_file() {
        let dir = test_dir("kept");
        let file = dir.join("orbital").join("codex-schema.json");
        // The directory is made for it.
        assert_eq!(kept(&file, "{}"), Some(file.clone()));
        assert_eq!(fs::read_to_string(&file).unwrap(), "{}");

        // A file that holds the schema already is left alone.
        let mut readonly = fs::metadata(&file).unwrap().permissions();
        readonly.set_readonly(true);
        fs::set_permissions(&file, readonly).unwrap();
        fs::set_permissions(dir.join("orbital"), fs::Permissions::from_mode(0o555)).unwrap();
        assert_eq!(kept(&file, "{}"), Some(file.clone()));
        // And one that can't be written with another is no file to give.
        assert_eq!(kept(&file, r#"{"type":"object"}"#), None);

        // Another schema takes its place, and nothing else is left there.
        fs::set_permissions(dir.join("orbital"), fs::Permissions::from_mode(0o755)).unwrap();
        assert_eq!(kept(&file, r#"{"type":"object"}"#), Some(file.clone()));
        assert_eq!(fs::read_to_string(&file).unwrap(), r#"{"type":"object"}"#);
        let names: Vec<_> = fs::read_dir(dir.join("orbital")).unwrap().map(|entry| entry.unwrap().file_name()).collect();
        assert_eq!(names, ["codex-schema.json"]);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn events_say_what_the_reviewer_is_doing() {
        assert_eq!(activity(r#"{"type":"turn.started"}"#), Some(Activity::Thinking));
        // The command is shown without the shell that runs it.
        let searching = started(r#"/bin/zsh -lc "rg -n \"median\\(\" .""#);
        assert_eq!(activity(&searching), Some(Activity::Running(r#"rg -n "median\(" ."#.to_string())));
        let reading = started(r#"/bin/zsh -lc "sed -n '1,140p' src/b.rs &&
            sed -n '1,120p' src/a.rs""#);
        let both = "sed -n '1,140p' src/b.rs && sed -n '1,120p' src/a.rs";
        assert_eq!(activity(&reading), Some(Activity::Running(both.to_string())));
        // One that isn't a shell's is shown as it is.
        assert_eq!(activity(&started("git status --short")), Some(Activity::Running("git status --short".to_string())));

        let ended = started("/bin/zsh -lc 'rg --files'").replace("item.started", "item.completed");
        assert_eq!(activity(&ended), Some(Activity::Thinking));
        // Other events say nothing of it, and neither does what is no event.
        assert_eq!(activity(r#"{"type":"thread.started","thread_id":"01a25144"}"#), None);
        assert_eq!(activity(&said("I'll check the callers.")), None);
        let refused = r#"{"type":"item.started","item":{"type":"mcp_tool_call","server":"notes","tool":"save"}}"#;
        assert_eq!(activity(refused), None);
        assert_eq!(activity(COMPLETED), None);
        assert_eq!(activity("Reading additional input from stdin..."), None);
    }

    #[test]
    fn the_answer_is_the_last_thing_codex_said() {
        let first = said("I'll check the callers.");
        let last = said(r#"{"findings":[]}"#);
        let stdout = format!("{{\"type\":\"turn.started\"}}\n{first}\n{}\n{last}\n{COMPLETED}\n", started("rg x"));
        assert_eq!(answer(&stdout, "Reading additional input from stdin...\n").unwrap(), r#"{"findings":[]}"#);
    }

    #[test]
    fn no_answer_says_why() {
        // An error from OpenAI is JSON inside the message.
        let refused = r#"{"type":"error","error":{"message":"Invalid schema for response_format."},"status":400}"#;
        let failed = |message: &str| json!({"type": "turn.failed", "error": {"message": message}}).to_string();
        let error = answer(&failed(refused), "").unwrap_err().to_string();
        assert_eq!(error, "Codex failed: Invalid schema for response_format");
        // What codex said before it failed is no answer.
        let stdout = format!("{}\n{}\n", said("I'll check the callers."), failed("The model is not supported.\n"));
        assert_eq!(answer(&stdout, "").unwrap_err().to_string(), "Codex failed: The model is not supported");

        let stderr = "Reading additional input from stdin...\nFailed to read output schema file /tmp/schema.json\n";
        let error = answer("", stderr).unwrap_err().to_string();
        assert_eq!(error, "Codex stopped without an answer: Failed to read output schema file /tmp/schema.json");
        // Events, and none of them the end of the turn.
        let error = answer(&said("I'll check the callers."), "").unwrap_err().to_string();
        assert_eq!(error, "Codex stopped without an answer");
        assert_eq!(answer(COMPLETED, "").unwrap_err().to_string(), "Codex gave no answer");
    }
}
