//! Antigravity, Google's agent, whose program is `agy`.
//!
//! Worked out with agy 1.5.25.

use std::process::Command;

use anyhow::{Result, bail};
use serde::Deserialize;
use serde_json::Value;

use super::{Activity, LISTING_TIMEOUT, Model, ModelChoice, Recipe, stdout_within};

pub const RECIPE: Recipe = Recipe { command, models, runs_commands: false, activity, answer };

/// Settings for the one run, which are never saved. Without a terminal agy
/// edits files in the work tree unasked, and these rules are what stop it:
/// a rule that denies wins over the mode agy is in. Commands are denied
/// too, since a command can write as well as a file tool can.
///
/// Reading a file is then all that agy can do in the work tree: without a
/// terminal it has no tool that searches, other than a command.
const SETTINGS: &str = r#"{"permissions":{"deny":["command(*)","write_file(*)"]}}"#;

/// The models that agy has, which it is asked for, and which it asks
/// Google for.
fn models(program: &dyn Fn() -> Command) -> Vec<Model> {
    let mut agy = program();
    agy.arg("models");
    stdout_within(agy, LISTING_TIMEOUT).map(|listed| listed_models(&listed)).unwrap_or_default()
}

/// The models in what `agy models` printed: one a line, as what agy takes
/// it by, a tab, and its name. How hard a model thinks is part of which
/// model it is, such as `gemini-4-hydrogen-high`, so there is no effort to
/// pick apart from it.
fn listed_models(listed: &str) -> Vec<Model> {
    let models = listed.lines().filter_map(|line| {
        let (id, name) = line.split_once('\t')?;
        Some(Model { id: id.trim().to_string(), name: name.trim().to_string(), efforts: Vec::new() })
    });
    models.collect()
}

fn command(program: &dyn Fn() -> Command, prompt: &str, schema: &str, with: &ModelChoice) -> Result<Command> {
    let mut command = program();
    command
        // The prompt is attached to its flag, so that no other argument can
        // be taken for it. agy doesn't read a prompt from standard input.
        .arg(format!("--print={prompt}"))
        // One event a line as agy works. The last event is the answer.
        .args(["--output-format", "stream-json", "--json-schema", schema])
        // agy is given no time limit of its own: the one Orbital keeps is
        // the same for every reviewer.
        .args(["--settings", SETTINGS]);
    // Without one, agy runs the model that the user's settings for it say.
    if let Some(model) = &with.model {
        command.args(["--model", model]);
    }
    Ok(command)
}

fn activity(line: &str) -> Option<Activity> {
    let event: Value = serde_json::from_str(line).ok()?;
    if event["event"] == "init" {
        // The session has started, and the prompt is with the model.
        return Some(Activity::Thinking);
    }
    let step = &event["step_update"];
    match (step["step_type"].as_str()?, step["state"].as_str()?) {
        ("tool", "ACTIVE") => match step["tool_name"].as_str()? {
            "read_file" => Some(Activity::Reading(step["tool_info"]["parameters"]["Path"].as_str()?.to_string())),
            _ => None,
        },
        // The tool is done or was refused, and the model has what came of
        // it.
        ("tool", _) => Some(Activity::Thinking),
        // Text that agy says is the answer or what leads up to it.
        ("agent_response", _) if step["text_delta"].is_string() => Some(Activity::Answering),
        _ => None,
    }
}

/// The last event agy prints, which is how the run ended.
#[derive(Deserialize)]
struct Ended {
    result: Outcome,
}

#[derive(Deserialize)]
struct Outcome {
    #[serde(default)]
    status: String,
    #[serde(default)]
    response: String,
    /// Why the run failed, when it did, such as a quota that is used up.
    #[serde(default)]
    error: String,
    /// The answer as the schema shapes it, when agy got that far.
    structured_output: Option<Value>,
}

fn answer(stdout: &str, stderr: &str) -> Result<String> {
    // Without an answer there is only what agy said went wrong.
    let because = || match stderr.lines().find(|line| !line.trim().is_empty()) {
        Some(line) => format!(": {}", line.trim()),
        None => String::new(),
    };
    let events = || stdout.lines().filter_map(|line| serde_json::from_str::<Value>(line).ok());
    let ended = events().rfind(|event| event["event"] == "result");
    let Some(Ended { result }) = ended.and_then(|ended| serde_json::from_value(ended).ok()) else {
        bail!("Antigravity stopped without an answer{}", because());
    };
    if let Some(structured) = result.structured_output {
        return Ok(structured.to_string());
    }
    if !result.response.trim().is_empty() {
        return Ok(result.response);
    }
    // It is shown as the start of a sentence, which ends after it.
    let error = result.error.trim().trim_end_matches('.');
    if !error.is_empty() {
        bail!("Antigravity failed: {error}");
    }
    // A tool that isn't allowed can end the run with nothing said.
    let mut refused: Vec<String> = events().filter_map(|event| refused(&event["step_update"])).collect();
    refused.dedup();
    if !refused.is_empty() {
        bail!("Antigravity gave no answer after it was refused the use of {}", refused.join(", "));
    }
    bail!("Antigravity gave no answer (status {}){}", result.status, because());
}

/// The tool that this step used and was refused, if that is how it ended.
fn refused(step: &Value) -> Option<String> {
    let refused = step["state"] == "ERROR" && step["tool_info"]["error"]["message"].as_str()?.contains("ermission");
    refused.then(|| step["tool_name"].as_str().map(str::to_string))?
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The event of a tool at one state of its step.
    fn tool(name: &str, state: &str, info: &str) -> String {
        let step = format!(r#""step_type":"tool","state":"{state}","tool_name":"{name}","tool_info":{{{info}}}"#);
        format!(r#"{{"event":"step_update","step_update":{{{step}}}}}"#)
    }

    fn ended(result: &str) -> String {
        format!(r#"{{"event":"result","result":{result}}}"#)
    }

    #[test]
    fn the_prompt_cannot_be_taken_for_a_flag() {
        let args = |with: &ModelChoice| {
            let command = command(&|| Command::new("/bin/agy"), "--help me review", "{}", with).unwrap();
            command.get_args().map(|arg| arg.to_string_lossy().into_owned()).collect::<Vec<_>>()
        };
        let left_to_agy = args(&ModelChoice::default());
        assert_eq!(left_to_agy[0], "--print=--help me review");
        assert!(left_to_agy.contains(&SETTINGS.to_string()));
        assert!(!left_to_agy.contains(&"--model".to_string()));

        // The model that was picked is the one agy runs.
        let with = ModelChoice { model: Some("gemini-4-hydrogen-low".to_string()), effort: None };
        let picked = args(&with);
        assert_eq!(&picked[picked.len() - 2..], ["--model", "gemini-4-hydrogen-low"]);
    }

    #[test]
    fn agy_is_asked_for_its_models() {
        let listed = "gemini-4-hydrogen-high\tGemini 4 Hydrogen (High)\ngemini-4-hydrogen-low\tGemini 4 Hydrogen (Low)";
        let model = |id: &str, name: &str| Model { id: id.to_string(), name: name.to_string(), efforts: Vec::new() };
        let expected = [
            model("gemini-4-hydrogen-high", "Gemini 4 Hydrogen (High)"),
            model("gemini-4-hydrogen-low", "Gemini 4 Hydrogen (Low)"),
        ];
        assert_eq!(listed_models(listed), expected);
        // A line that names no model isn't one.
        assert_eq!(listed_models("Fetching available models...\n"), []);

        // A program to stand for agy, which lists what `$LISTED` holds.
        let agy = || {
            let mut agy = Command::new("/bin/sh");
            let script = r#"echo 'Fetching available models...' >&2; [ "$*" = models ] && printf '%s' "$LISTED""#;
            agy.args(["-c", script, "agy"]);
            agy.env("LISTED", listed);
            agy
        };
        assert_eq!(models(&agy), expected);
        assert_eq!(models(&|| Command::new("/nonexistent/agy")), []);
    }

    #[test]
    fn events_say_what_the_reviewer_is_doing() {
        assert_eq!(activity(r#"{"event":"init","init":{"cwd":"/repo"}}"#), Some(Activity::Thinking));
        let reading = tool("read_file", "ACTIVE", r#""parameters":{"Path":"/repo/src/a.rs"}"#);
        assert_eq!(activity(&reading), Some(Activity::Reading("/repo/src/a.rs".to_string())));
        let read = tool("read_file", "DONE", r#""parameters":{"Path":"/repo/src/a.rs"},"output":"1 lines""#);
        assert_eq!(activity(&read), Some(Activity::Thinking));
        // A command is refused at once, so it is nothing to show.
        assert_eq!(activity(&tool("run_command", "ACTIVE", r#""parameters":{"CommandLine":"rg x"}"#)), None);

        let step = |step: &str| activity(&format!(r#"{{"event":"step_update","step_update":{{{step}}}}}"#));
        assert_eq!(step(r#""step_type":"agent_response","state":"ACTIVE","text_delta":"I read "#), None);
        assert_eq!(step(r#""step_type":"agent_response","state":"ACTIVE","text_delta":"I read ""#), Some(Activity::Answering));
        assert_eq!(step(r#""step_type":"agent_response","state":"DONE","duration_seconds":8.4"#), None);
        assert_eq!(step(r#""step_type":"user_input","state":"DONE""#), None);
        assert_eq!(activity(&ended(r#"{"status":"SUCCESS"}"#)), None);
        assert_eq!(activity("jetski: starting"), None);
    }

    #[test]
    fn the_answer_is_the_structured_output_of_the_last_event() {
        let result = r#"{"status":"SUCCESS","response":"Here you go.\n","structured_output":{"findings":[]}}"#;
        let stdout = format!("{}\n{}\n", r#"{"event":"init","init":{}}"#, ended(result));
        assert_eq!(answer(&stdout, "").unwrap(), r#"{"findings":[]}"#);
    }

    #[test]
    fn the_answer_is_the_response_without_structured_output() {
        let stdout = ended(r#"{"status":"SUCCESS","response":"{\"findings\":[]}\n"}"#);
        assert_eq!(answer(&stdout, "").unwrap(), "{\"findings\":[]}\n");
    }

    #[test]
    fn no_answer_says_why() {
        let refused = tool("run_command", "ERROR", r#""error":{"type":"TOOL_ERROR","message":"permission check failed"}"#);
        let stdout = format!("{refused}\n{refused}\n{}\n", ended(r#"{"status":"SUCCESS","response":""}"#));
        let error = answer(&stdout, "jetski: no output produced").unwrap_err().to_string();
        assert_eq!(error, "Antigravity gave no answer after it was refused the use of run_command");

        let error = answer("", "\nError: authentication required\nRun agy.").unwrap_err().to_string();
        assert_eq!(error, "Antigravity stopped without an answer: Error: authentication required");

        let error = answer(&ended(r#"{"status":"ERROR","response":""}"#), "").unwrap_err().to_string();
        assert_eq!(error, "Antigravity gave no answer (status ERROR)");

        // The reason agy gives for a failure is the one shown, and not
        // the same again from what it said went wrong.
        let failed = ended(r#"{"status":"ERROR","response":"","error":"Individual quota reached. Resets in 156h48m13s."}"#);
        let error = answer(&failed, "error: Individual quota reached. Resets in 156h48m13s.").unwrap_err().to_string();
        assert_eq!(error, "Antigravity failed: Individual quota reached. Resets in 156h48m13s");
    }
}
