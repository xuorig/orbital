//! Claude Code, Anthropic's agent, whose program is `claude`.
//!
//! Worked out with Claude Code 2.1.337.

use std::process::Command;

use anyhow::{Result, bail};
use serde::Deserialize;
use serde_json::Value;

use super::{Activity, Model, ModelChoice, Recipe};

pub const RECIPE: Recipe = Recipe { command, models, runs_commands: false, activity, answer };

/// The only tools the reviewer has. None of them changes a file or runs a
/// command, so there is nothing for it to be refused.
const TOOLS: &str = "Read,Grep,Glob";

/// The names that claude takes its latest models by, the most able first.
/// claude has no command that lists its models, and these names outlast
/// the models they stand for.
const MODELS: [(&str, &str); 4] = [("fable", "Fable"), ("opus", "Opus"), ("sonnet", "Sonnet"), ("haiku", "Haiku")];

/// The efforts that claude takes, whichever the model.
const EFFORTS: [&str; 5] = ["low", "medium", "high", "xhigh", "max"];

fn models(_program: &dyn Fn() -> Command) -> Vec<Model> {
    let efforts = EFFORTS.map(str::to_string).to_vec();
    let model = |(id, name): &(&str, &str)| Model { id: id.to_string(), name: name.to_string(), efforts: efforts.clone() };
    MODELS.iter().map(model).collect()
}

fn command(program: &dyn Fn() -> Command, prompt: &str, schema: &str, with: &ModelChoice) -> Result<Command> {
    let mut command = program();
    command
        // The prompt comes first, where no flag that takes several values
        // can take it for one of them. It doesn't start with a dash, which
        // would make it a flag itself.
        .args(["--print", prompt])
        // One event a line as claude works, which it only prints when it
        // is verbose too. The last event is the answer.
        .args(["--output-format", "stream-json", "--verbose", "--json-schema", schema])
        .args(["--tools", TOOLS])
        // The user's MCP servers have tools of their own, which could do
        // anything. And the review is no session to come back to.
        .args(["--strict-mcp-config", "--no-session-persistence"]);
    // Without either, claude runs as the user's settings for it say.
    if let Some(model) = &with.model {
        command.args(["--model", model]);
    }
    if let Some(effort) = &with.effort {
        command.args(["--effort", effort]);
    }
    Ok(command)
}

fn activity(line: &str) -> Option<Activity> {
    let event: Value = serde_json::from_str(line).ok()?;
    match event["type"].as_str()? {
        // The session has started, and the prompt is with the model.
        "system" if event["subtype"] == "init" => Some(Activity::Thinking),
        // What a tool found went back to the model.
        "user" => Some(Activity::Thinking),
        "assistant" => event["message"]["content"].as_array()?.iter().rev().find_map(|said| {
            let input = &said["input"];
            match said["name"].as_str()? {
                "Read" => Some(Activity::Reading(input["file_path"].as_str()?.to_string())),
                "Grep" | "Glob" => Some(Activity::Searching(input["pattern"].as_str()?.to_string())),
                // The tool that claude gives an answer that fits a schema
                // with.
                "StructuredOutput" => Some(Activity::Answering),
                _ => None,
            }
        }),
        _ => None,
    }
}

/// The last event claude prints, which is how the run ended.
#[derive(Deserialize)]
struct Ended {
    #[serde(rename = "type")]
    event: String,
    #[serde(default)]
    is_error: bool,
    /// The last thing claude said, which is the error when there was one.
    #[serde(default)]
    result: String,
    /// The answer as the schema shapes it.
    structured_output: Option<Value>,
}

fn answer(stdout: &str, stderr: &str) -> Result<String> {
    let events = stdout.lines().rev().filter_map(|line| serde_json::from_str::<Ended>(line).ok());
    let Some(ended) = events.into_iter().find(|ended| ended.event == "result") else {
        // Without that event there is only what claude said went wrong.
        let because = stderr.lines().find(|line| !line.trim().is_empty());
        let because = because.map(|line| format!(": {}", line.trim())).unwrap_or_default();
        bail!("Claude Code stopped without an answer{because}");
    };
    if ended.is_error {
        bail!("Claude Code failed: {}", ended.result.trim());
    }
    if let Some(structured) = ended.structured_output {
        return Ok(structured.to_string());
    }
    if ended.result.trim().is_empty() {
        bail!("Claude Code gave no answer");
    }
    Ok(ended.result)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_reviewer_gets_only_tools_that_read() {
        let args = |with: &ModelChoice| {
            let command = command(&|| Command::new("/bin/claude"), "Review this.", "{}", with).unwrap();
            command.get_args().map(|arg| arg.to_string_lossy().into_owned()).collect::<Vec<_>>()
        };
        let args = args(&ModelChoice::default());
        assert_eq!(&args[..2], ["--print", "Review this."]);
        let tools = args.iter().position(|arg| arg == "--tools").unwrap();
        assert_eq!(args[tools + 1], "Read,Grep,Glob");
        // A flag follows the tools, so that nothing else is taken for one.
        assert!(args[tools + 2].starts_with("--"));
        assert!(args.contains(&"--strict-mcp-config".to_string()));
        // The model and the effort are left to claude.
        assert!(!args.iter().any(|arg| arg == "--model" || arg == "--effort"));
    }

    #[test]
    fn the_reviewer_runs_with_the_model_and_effort_picked() {
        let with = ModelChoice { model: Some("opus".to_string()), effort: Some("xhigh".to_string()) };
        let command = command(&|| Command::new("/bin/claude"), "Review this.", "{}", &with).unwrap();
        let args: Vec<_> = command.get_args().map(|arg| arg.to_string_lossy().into_owned()).collect();
        assert_eq!(&args[args.len() - 4..], ["--model", "opus", "--effort", "xhigh"]);

        // Each model is offered with every effort.
        let models = models(&|| Command::new("/bin/claude"));
        let ids: Vec<&str> = models.iter().map(|model| model.id.as_str()).collect();
        assert_eq!(ids, ["fable", "opus", "sonnet", "haiku"]);
        assert!(models.iter().all(|model| model.efforts == EFFORTS));
    }

    #[test]
    fn events_say_what_the_reviewer_is_doing() {
        let used = |name: &str, input: &str| {
            let said = format!(r#"{{"type":"text","text":"Next."}},{{"type":"tool_use","name":"{name}","input":{input}}}"#);
            activity(&format!(r#"{{"type":"assistant","message":{{"content":[{said}]}}}}"#))
        };
        assert_eq!(used("Read", r#"{"file_path":"/repo/src/a.rs"}"#), Some(Activity::Reading("/repo/src/a.rs".to_string())));
        assert_eq!(used("Grep", r#"{"pattern":"fn main","path":"/repo"}"#), Some(Activity::Searching("fn main".to_string())));
        assert_eq!(used("Glob", r#"{"pattern":"**/*.rs"}"#), Some(Activity::Searching("**/*.rs".to_string())));
        assert_eq!(used("StructuredOutput", r#"{"findings":[]}"#), Some(Activity::Answering));
        assert_eq!(used("Other", "{}"), None);

        assert_eq!(activity(r#"{"type":"system","subtype":"init","cwd":"/repo"}"#), Some(Activity::Thinking));
        let result = r#"{"type":"user","message":{"content":[{"type":"tool_result","content":"1\tfn main() {}"}]}}"#;
        assert_eq!(activity(result), Some(Activity::Thinking));
        // Other events say nothing of it, and neither does what is no event.
        assert_eq!(activity(r#"{"type":"system","subtype":"hook_started"}"#), None);
        assert_eq!(activity(r#"{"type":"assistant","message":{"content":[{"type":"text","text":"Hm."}]}}"#), None);
        assert_eq!(activity(r#"{"type":"result","result":"{}"}"#), None);
        assert_eq!(activity("Warning: something"), None);
    }

    #[test]
    fn the_answer_is_the_structured_output_of_the_last_event() {
        let started = r#"{"type":"system","subtype":"init"}"#;
        let ended = r#"{"type":"result","is_error":false,"result":"{\"findings\":[]}","structured_output":{"findings":[]}}"#;
        assert_eq!(answer(&format!("{started}\n{ended}\n"), "").unwrap(), r#"{"findings":[]}"#);
        let ended = r#"{"type":"result","is_error":false,"result":"{\"findings\":[]}"}"#;
        assert_eq!(answer(&format!("{started}\n{ended}\n"), "").unwrap(), r#"{"findings":[]}"#);
    }

    #[test]
    fn no_answer_says_why() {
        let stdout = r#"{"type":"result","is_error":true,"result":"Credit balance is too low\n"}"#;
        assert_eq!(answer(stdout, "").unwrap_err().to_string(), "Claude Code failed: Credit balance is too low");
        let error = answer("", "\nnot logged in\n").unwrap_err().to_string();
        assert_eq!(error, "Claude Code stopped without an answer: not logged in");
        // Events, and none of them the last one.
        let error = answer(r#"{"type":"system","subtype":"init"}"#, "").unwrap_err().to_string();
        assert_eq!(error, "Claude Code stopped without an answer");
        assert_eq!(answer(r#"{"type":"result","result":""}"#, "").unwrap_err().to_string(), "Claude Code gave no answer");
    }
}
