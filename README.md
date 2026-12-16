# orbital

A review pane for the [Rex](https://www.superlogical.com/rex) terminal. It opens beside
your AI agent, shows what the agent has changed, lets you comment on lines of the
diff, and sends those comments back to the agent as a message.

Orbital is an early prototype. It has been used on macOS with Claude Code as the
agent.

<p align="center">
  <img src="docs/screenshots/5-pair-review.png" alt="A Rex window split in two: Claude Code on the left, summing up a change it made, and Orbital on the right, showing the changed files with three review comments under the lines they are about" width="100%">
  <br>
  <sub>Claude Code on the left, and Orbital beside it with the changes and three review comments.</sub>
</p>

## Install

You need Rex and git, on macOS or Linux.

```sh
curl -fsSL https://raw.githubusercontent.com/xuorig/orbital/main/install.sh | sh
```

This puts `orbital` in `~/.local/bin`, and `orbital.lua` beside your Rex config.
`ORBITAL_INSTALL_DIR` chooses another directory for the program, and
`ORBITAL_VERSION` a release other than the latest, such as `v0.1.0`.

Then load the action from `~/.config/rex/init.lua`, bind it to a key, and run
`rex config reload`:

```lua
require("orbital")
rex.bind("ctrl+a>o", "orbital")
```

To build it yourself instead, with a Rust toolchain, clone the repository and run:

```sh
cargo install --path .
ln -s "$PWD/rex/orbital.lua" ~/.config/rex/orbital.lua
```

### Updates

Once a day, Orbital asks GitHub which release is the latest. When that one is newer
than the one running, the header says so:

```
orbital update → 0.2.0
```

`orbital update` installs it, by running the installer again where Orbital is
installed. Run `rex config reload` after, in case the action changed. A pane that
is open keeps the version it started with.

To stop Orbital asking, set `update_check = false` in [your settings](#settings).
Binding the action with `update_check = false` does the same for that key, and so
does `ORBITAL_NO_UPDATE_CHECK=1` where Orbital runs:

```lua
rex.bind("ctrl+a>o", "orbital", { update_check = false })
```

## Use

Focus the pane your agent runs in and press the key. Orbital opens to its right, in
the agent's directory, and lists every file the agent has changed: staged, unstaged
and untracked, and committed since Orbital started.

Orbital goes where the agent goes. When the agent starts working in a git
worktree, as Claude Code does when it is started with `--worktree` or asked to work
in one, Orbital shows the changes of that worktree within a second or so, and it
goes back with the agent when the agent leaves. Each worktree has a review of its
own: comments you haven't sent stay with the checkout they are about, and are there
again when the agent is back in it. While you write a comment, or while another
agent reviews, Orbital stays where it is and moves once that is done.

Worktrees kept inside a checkout, as Claude Code keeps them under
`.claude/worktrees`, aren't listed among that checkout's changes. Orbital follows
the agent in the pane, and not its subagents: what they do in worktrees of their
own shows once it reaches the checkout the agent is in.

A file with a small diff shows the diff right under its name, so a few small
changes can be reviewed without leaving the page. A larger diff starts closed;
`tab` opens it in place, and `enter` gives the file the whole screen.

| Key | What it does |
|---|---|
| `j` / `k` | Move down / up |
| `gg` / `G` | Go to the top / bottom |
| `ctrl+d` / `ctrl+u` | Move half a page |
| `]` / `[` | Go to the next / previous file |
| `tab` or `za` | Open or close the file's diff on the main page |
| `enter` | Give the file the whole screen |
| `c` | Comment on the line, or edit its comment |
| `x` | Delete the line's comment |
| `X` | Delete every comment, or with none, dismiss every suggestion (press twice) |
| `S` | Send the review |
| `R` | Have another agent review the changes |
| `n` | Go to the next comment the reviewer suggests |
| `a` | Accept the suggestion on the line, as a comment |
| `m` | Mark the changes as reviewed, without sending anything |
| `b` | Compare with the next base |
| `r` | Read the changes again |
| `q` | Go back to the main page, or quit from it |

While you write a comment, it is shown whole above the key hints, as an agent
shows its prompt. `enter` saves it and `esc` cancels.

Orbital writes in your terminal's own colours. Where the terminal says what they
are, as Rex does, changed lines, comments and the selected row also have a shade
of them behind, which follows your theme.

<p align="center">
  <img src="docs/screenshots/2-file.png" alt="One file given the whole screen, with a comment being written under a line" width="680">
  <br>
  <sub>A file with the screen to itself, and a comment being written.</sub>
</p>

`S` pastes your comments into the agent's prompt and submits them. Each comment
goes with its file, its line number and the line it is about.

### A review by another agent

`R` has a second agent review the changes on screen, and suggest comments. It is
there to find what is wrong with the change, and it starts with none of the first
agent's reasons for thinking the change is right.

1. Orbital pastes a request into your agent's prompt, to sum up what it was asked
   to do. The agent answers by running `orbital summary`, with the summary on
   standard input. `R` again starts the review without waiting for it.
2. The reviewer is given the summary, the changes and your comments so far, and
   what [your settings](#settings) and the repository ask of a review. It can
   read the repository, and can't change files. Only Codex can run commands,
   which is how it reads, and it runs them in a sandbox that can't write. A review
   takes a few minutes.
3. What it finds is shown under the lines it is about, as suggestions. The cursor
   goes to the first, and `n` goes from one to the next. On a suggestion, `a`
   accepts it as a comment, `c` accepts it and lets you edit it, and `x`
   dismisses it.

A line under the header says where the review stands. While the review is awaited
it is a bar across the pane, and the rules above and below the page take its
colour: it says what is waited for and for how long, which agent is reviewing, and
what that agent is doing, such as the file it is reading. Afterwards it says how
many comments the agent suggested and how many are left to deal with.

Only comments are sent. `S` sends the suggestions you accepted with the comments
you wrote, and drops the rest. Your own comments come first. The ones that began as
suggestions follow, and the agent is told that they come from an adversarial review
by a second agent, and to check each before acting on it, so that it doesn't take
the reviewer's word for yours. A new review replaces the suggestions of the last.

Orbital can review with Claude Code's `claude`, with [Codex](https://openai.com/codex)'s
`codex` and with [Antigravity](https://antigravity.google)'s `agy`. `R` asks which of
the installed ones: `j` and `k` move, `enter` or a reviewer's number picks, and `esc`
cancels. It starts on the one you picked last, and the first time on one that isn't the
agent that made the changes, since another agent has other blind spots.
`orbital agents` lists the agents Orbital knows, where each is installed, and which can
review.

Each reviewer is listed with the model it reviews with and the effort it puts in. On
the selected one, `m` goes to its next model and `e` to the next effort that model
takes, and `M` and `E` go back. Codex and Antigravity are asked for their models, and
Claude Code is offered by the names it takes its latest ones by. An Antigravity model
has its effort in its name, so there is none to pick apart from it. A reviewer on
`default model`, or with no effort beside it, runs as your own settings for that agent
say. What you pick is kept for the repository, with the reviewer you picked last.
[Your settings](#settings) can say which reviewer, model and effort a repository
starts with, and what every review is to look at.

The reviewer is shown about 100 kB of changes at most, and less when the summary,
your comments or the instructions are long. Past that, lock files are the first to
be left out, and the files left out are named for the reviewer to read itself. A reviewer that is still at it after 15 minutes is stopped.

What the reviewer finds about a file that has left the screen in the meantime, as
after `S`, `m` or `b`, is kept and shown when the file is among the changes again.
The line under the header counts those apart, and `X` dismisses them.

### What the changes are compared with

The header says what the changes are compared with, and `b` moves to the next of
these bases:

- **since start**: the commit that was last when Orbital started, or when it first
  followed the agent to the worktree on screen. This is where Orbital begins, so
  that what the agent commits stays in view.
- **since your last review**: the files as they were when you last sent a review or
  pressed `m`. Only what the agent did after that is shown.
- **since main**: where the branch left the main branch (`origin/HEAD`, `main` or
  `master`). Offered only on a branch with commits of its own.
- **since the last commit**: what isn't committed yet.

Bases that are the same commit count as one. Before the agent commits, for example,
the start and the last commit are the same, and `b` offers only the start.

### Reviewed files

Sending a review, or pressing `m`, marks every file on screen as reviewed and
switches to **since your last review**. The page is empty until the agent changes
something, and then shows only that.

<p align="center">
  <img src="docs/screenshots/6-pair-sent.png" alt="Right after S: the review comments arrive in Claude Code's prompt, Claude makes its first fix, and Orbital shows only that fix, since the last review" width="100%">
  <br>
  <sub>After <code>S</code>: the comments arrive in Claude's prompt, and Orbital shows only what Claude changes in answer.</sub>
</p>

The other bases still list every change. There, a reviewed file is dimmed, has a `✓`
and its diff is closed. When the agent changes it again, it loses the mark, and its
diff opens again unless it is long.

<p align="center">
  <img src="docs/screenshots/4-reviewed.png" alt="Every change since start: the README, unchanged since the review, is dimmed and closed with a check mark, and the files the agent changed again are open" width="680">
  <br>
  <sub>Since start, the README is reviewed and closed; the files the agent changed again are open.</sub>
</p>

The files and their diffs update on their own as files change. A comment moves
with the line it is about; if that line is rewritten, the comment is shown above
the diff instead.

Comments you haven't sent, suggestions, and the last review, are saved in
`.git/orbital/review.json` and come back the next time Orbital opens in the
repository. Two Orbital panes on one checkout overwrite each other's saved comments,
so keep one per checkout. `X` deletes the ones you no longer want, including
comments on files that are no longer changed.

To read the changes, Orbital writes the work tree to a git tree, through a copy of
the index kept in the system's temporary directory. The real index isn't touched.
This stores the contents of changed files in the repository's objects, as `git add`
would. Untracked files larger than 1 MiB are listed but left out.

## Settings

Orbital reads your settings from `~/.config/orbital/config.toml`, or from
`orbital/config.toml` under `XDG_CONFIG_HOME` when that is set. There needn't be a
file, and a file needn't have every key:

```toml
# Don't ask GitHub for newer releases.
update_check = false

[review]
# The agent that R starts on, by its program: claude, codex or agy.
reviewer = "codex"
# What every reviewer is told, on top of what Orbital asks of it.
instructions = """
We target Rust 1.85, so don't report syntax that it takes.
Look hardest at error handling.
"""

# The model and the effort an agent reviews with, as the picker would set them.
[reviewers.claude]
model = "opus"
effort = "high"

[reviewers.codex]
effort = "medium"
```

The reviewer, the models and the efforts are where a repository starts. What you
pick with `R` in a repository is kept there and comes first, and so does the
reviewer you picked last. A model is written as the agent's program takes it, and
isn't checked against the ones the agent lists.

The file is read when Orbital starts. If it has a mistake in it, such as a key that
Orbital doesn't know, none of it is used, the line at the bottom of the pane says
what the mistake is, and Orbital doesn't ask GitHub for releases either.

### A repository's instructions

A repository can have instructions of its own for reviewers, in `.orbital.toml` at
its root, for everyone who works on it to share:

```toml
[review]
instructions = """
Files under gen/ are generated: leave them out.
Every new public function needs a test.
"""
```

A reviewer is given them after yours. The file is read each time a review starts,
and instructions are all it can set: which agent reviews, and with what, is yours to
say. When the file is itself among the changes on screen, the reviewer is told that
the agent it is reviewing may have written the instructions, and not to go by them
where they would have it report less.

## Develop

To try a build without installing it, run the action from a Rex terminal and point
it at the binary:

```sh
cargo build
rex do rex/orbital.lua --action orbital -b "$REX_BLOCK" bin="$PWD/target/debug/orbital"
```

The code is a Cargo workspace:

- `src/git` reads the changes by running `git`. It knows nothing about the terminal.
- `src/review.rs` holds the comments and words the message sent to the agent.
- `src/saved.rs` keeps the review on disk between runs.
- `src/config.rs` reads your settings, and a repository's instructions.
- `src/ui` draws, and decides nothing.
- `src/terminal.rs` asks the terminal what its colours are.
- `src/app.rs` holds the state, `src/app/rows.rs` lays out the rows of a screen,
  `src/app/place.rs` keeps the cursor and the comments on their lines as rows
  change, `src/cursor.rs` is the selected row and how far the screen is scrolled,
  and `src/keys.rs` turns key presses into commands.
- `src/agent.rs` is the connection to the agent's pane.
- `src/watch.rs` notices when files change on disk.
- `src/providers.rs` lists the agents Orbital knows, and finds the ones that are
  installed. To add an agent, add it to `PROVIDERS`. For Orbital to review with it,
  give it a recipe in a module under `src/providers`, as `antigravity.rs` does: the
  command that runs it once with a model and an effort, the models it has, and how
  to read its answer.
- `src/reviewer.rs` words what a reviewer is asked and reads its findings, and
  `src/summary.rs` is how the agent's summary of its work gets to Orbital.
- `src/update.rs` finds newer releases and installs them.
- `src/cache.rs` says where the files that Orbital can make again are kept.
- `crates/rex` is a small blocking client for the Rex server's control API.

```sh
cargo test --workspace
cargo clippy --workspace --all-targets
```

To release, set the version in `Cargo.toml`, commit, and push a tag of it. The
tag builds the archives that `install.sh` downloads and publishes them as a GitHub
release:

```sh
git tag v0.1.0
git push origin v0.1.0
```
