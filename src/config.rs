//! What the user has set, and what a repository asks of its reviewers.
//!
//! The user's settings are in `orbital/config.toml`, in the directory their
//! config files are kept in. A repository's file is `.orbital.toml` at its
//! root, in the work tree, for those who work on it to share. It can only
//! say what a review is to look at: whoever can change the repository can
//! change that file, and the rest decides what Orbital runs.

use std::collections::BTreeMap;
use std::env;
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, anyhow, ensure};
use serde::Deserialize;

use crate::providers::{ModelChoice, PROVIDERS};

/// The name of a repository's file, which is at its root.
pub const REPO_FILE: &str = ".orbital.toml";

/// The user's settings. Each is as [`Config::default`] has it until their
/// file says otherwise.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Config {
    /// Whether GitHub is asked, once a day, for a newer release.
    pub update_check: bool,
    /// The program of the agent that reviews, such as `codex`, in a
    /// repository where none was picked yet.
    pub reviewer: Option<String>,
    /// What the user asks of every review, on top of what Orbital does.
    pub instructions: Option<String>,
    /// The model that each agent reviews with and the effort it puts in,
    /// by the agent's program, in a repository where none was picked yet.
    pub models: BTreeMap<String, ModelChoice>,
}

impl Default for Config {
    fn default() -> Self {
        Self { update_check: true, reviewer: None, instructions: None, models: BTreeMap::new() }
    }
}

/// A file as it is written. Every table and every key may be missing, and
/// one that Orbital doesn't know is a mistake to point out, since it is
/// most likely a known one misspelled.
#[derive(Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct File {
    update_check: Option<bool>,
    review: ReviewTable,
    reviewers: BTreeMap<String, ReviewerTable>,
}

#[derive(Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct ReviewTable {
    reviewer: Option<String>,
    instructions: Option<String>,
}

/// What is set for one agent, under `reviewers` and its program.
#[derive(Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct ReviewerTable {
    model: Option<String>,
    effort: Option<String>,
}

/// Where the user's file is, whether or not there is one. None when the
/// environment doesn't say where the user's files are kept.
fn path() -> Option<PathBuf> {
    let set = |name| env::var_os(name).filter(|value| !value.is_empty()).map(PathBuf::from);
    let config = set("XDG_CONFIG_HOME").or_else(|| Some(set("HOME")?.join(".config")))?;
    Some(config.join("orbital").join("config.toml"))
}

/// The user's settings. Without a file they are the default ones. A file
/// with a mistake in it sets nothing, and the error says what the mistake
/// is, without naming the file.
pub fn user() -> Result<Config> {
    match path().map(|path| read(&path)).transpose()?.flatten() {
        Some(file) => file.settings(),
        None => Ok(Config::default()),
    }
}

/// What the repository at `root` asks of its reviews, in its file. None
/// when it has no file, or asks nothing. The error doesn't name the file.
pub fn repo_instructions(root: &Path) -> Result<Option<String>> {
    let Some(mut file) = read(&root.join(REPO_FILE))? else {
        return Ok(None);
    };
    let instructions = file.review.instructions.take();
    ensure!(file == File::default(), "it can set review.instructions, and the rest is for your own config file");
    Ok(said(instructions))
}

/// The file at `path`, or None when there is none.
fn read(path: &Path) -> Result<Option<File>> {
    match fs::read_to_string(path) {
        Ok(text) => parse(&text).map(Some),
        Err(err) if err.kind() == ErrorKind::NotFound => Ok(None),
        Err(err) => Err(err).context("it could not be read"),
    }
}

/// Reads a file's text. What is wrong with it is said on one line, which
/// is the room there is to show it in.
fn parse(text: &str) -> Result<File> {
    toml::from_str(text).map_err(|err| {
        let message = err.message().lines().next().unwrap_or_default();
        match err.span() {
            Some(span) => {
                let line = text[..span.start.min(text.len())].matches('\n').count() + 1;
                anyhow!("line {line}: {message}")
            }
            None => anyhow!("{message}"),
        }
    })
}

/// Instructions, unless there are none or they are blank.
fn said(instructions: Option<String>) -> Option<String> {
    instructions.map(|text| text.trim().to_string()).filter(|text| !text.is_empty())
}

impl File {
    /// The settings the file makes, when all of it can be gone by.
    fn settings(self) -> Result<Config> {
        let can_review: Vec<&str> =
            PROVIDERS.iter().filter(|provider| provider.review.is_some()).map(|provider| provider.program).collect();
        let check = |key: &str, program: &str| {
            let known = can_review.contains(&program);
            ensure!(known, "{key}: Orbital can't review with `{program}`, only with {}", can_review.join(", "));
            Ok(())
        };
        if let Some(reviewer) = &self.review.reviewer {
            check("review.reviewer", reviewer)?;
        }
        let mut models = BTreeMap::new();
        for (program, table) in self.reviewers {
            check("reviewers", &program)?;
            let choice = ModelChoice { model: table.model, effort: table.effort };
            // Both become arguments of the command that runs the agent.
            let plain = choice.is_plain();
            ensure!(plain, "reviewers.{program}: a model or an effort can have letters, digits and -_.:/[] in it");
            models.insert(program, choice);
        }
        Ok(Config {
            update_check: self.update_check.unwrap_or(true),
            reviewer: self.review.reviewer,
            instructions: said(self.review.instructions),
            models,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settings(text: &str) -> Result<Config> {
        parse(text)?.settings()
    }

    fn mistake(text: &str) -> String {
        format!("{:#}", settings(text).unwrap_err())
    }

    #[test]
    fn a_file_sets_what_it_names_and_leaves_the_rest() {
        assert_eq!(settings("").unwrap(), Config::default());

        let config = settings(
            r#"
update_check = false

[review]
reviewer = "codex"
instructions = """
We target Rust 1.85.
"""

[reviewers.claude]
model = "opus"
effort = "high"

[reviewers.codex]
effort = "medium"
"#,
        )
        .unwrap();
        assert!(!config.update_check);
        assert_eq!(config.reviewer.as_deref(), Some("codex"));
        assert_eq!(config.instructions.as_deref(), Some("We target Rust 1.85."));
        let opus = ModelChoice { model: Some("opus".to_string()), effort: Some("high".to_string()) };
        assert_eq!(config.models["claude"], opus);
        assert_eq!(config.models["codex"], ModelChoice { model: None, effort: Some("medium".to_string()) });

        // Blank instructions are none.
        assert_eq!(settings("[review]\ninstructions = \" \\n\"").unwrap(), Config::default());
    }

    #[test]
    fn a_mistake_is_said_on_one_line() {
        let misspelled = mistake("update_check = false\n\n[review]\nrevewer = \"codex\"\n");
        assert!(misspelled.starts_with("line 4: unknown field `revewer`"), "{misspelled}");
        assert!(!misspelled.contains('\n'));
        let unfinished = mistake("update_check = \n");
        assert!(unfinished.starts_with("line 1: ") && !unfinished.contains('\n'), "{unfinished}");
        assert!(mistake("update_check = \"no\"").starts_with("line 1: invalid type"));
        assert!(mistake("[reviewers.claude]\nmodle = \"opus\"").contains("unknown field `modle`"));
    }

    #[test]
    fn only_an_agent_that_can_review_is_set_to() {
        let unknown = "Orbital can't review with `gemini`, only with claude, codex, agy";
        assert_eq!(mistake("[review]\nreviewer = \"gemini\""), format!("review.reviewer: {unknown}"));
        assert_eq!(mistake("[reviewers.gemini]\nmodel = \"pro\""), format!("reviewers: {unknown}"));
    }

    #[test]
    fn a_model_that_could_be_taken_for_a_flag_is_a_mistake() {
        for table in ["model = \"--dangerously-skip-permissions\"", "effort = \"high --yolo\"", "model = \"\""] {
            let mistake = mistake(&format!("[reviewers.claude]\n{table}"));
            assert!(mistake.starts_with("reviewers.claude: a model or an effort can have"), "{mistake}");
        }
    }

    #[test]
    fn a_repository_can_only_ask_something_of_its_reviews() {
        let dir = env::temp_dir().join(format!("orbital-config-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        assert_eq!(repo_instructions(&dir).unwrap(), None);

        let write = |text: &str| fs::write(dir.join(REPO_FILE), text).unwrap();
        write("[review]\ninstructions = \"Leave gen/ out.\\n\"\n");
        assert_eq!(repo_instructions(&dir).unwrap().as_deref(), Some("Leave gen/ out."));
        write("");
        assert_eq!(repo_instructions(&dir).unwrap(), None);

        // What decides which program runs, and how, isn't a repository's
        // to say.
        for more in ["update_check = false", "review.reviewer = \"codex\"", "reviewers.claude.model = \"opus\""] {
            write(&format!("review.instructions = \"Leave gen/ out.\"\n{more}\n"));
            let refused = format!("{:#}", repo_instructions(&dir).unwrap_err());
            assert_eq!(refused, "it can set review.instructions, and the rest is for your own config file");
        }
        write("[review\n");
        assert!(format!("{:#}", repo_instructions(&dir).unwrap_err()).starts_with("line 1: "));

        // A file that is a link is read as the file it leads to. One that
        // isn't instructions and nothing else gives a reviewer none of it.
        fs::remove_file(dir.join(REPO_FILE)).unwrap();
        std::os::unix::fs::symlink(dir.join("elsewhere"), dir.join(REPO_FILE)).unwrap();
        let secrets = ["API_KEY=hunter2\n", "token = \"hunter2\"\n", "-----BEGIN KEY-----\nhunter2\n", "{\"key\": \"hunter2\"}"];
        for secret in secrets {
            fs::write(dir.join("elsewhere"), secret).unwrap();
            let refused = format!("{:#}", repo_instructions(&dir).unwrap_err());
            assert!(!refused.contains("hunter2"), "{refused}");
        }
        fs::remove_dir_all(&dir).unwrap();
    }
}
