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

To stop Orbital asking, bind the action with `update_check = false`, or set
`ORBITAL_NO_UPDATE_CHECK=1` where Orbital runs:

```lua
rex.bind("ctrl+a>o", "orbital", { update_check = false })
```

## Use

Focus the pane your agent runs in and press the key. Orbital opens to its right, in
the agent's directory, and lists every file the agent has changed: staged, unstaged
and untracked, and committed since Orbital started.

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
| `X` | Delete every comment (press twice) |
| `S` | Send the review |
| `m` | Mark the changes as reviewed, without sending anything |
| `b` | Compare with the next base |
| `r` | Read the changes again |
| `q` | Go back to the main page, or quit from it |

While you write a comment, `enter` saves it and `esc` cancels.

<p align="center">
  <img src="docs/screenshots/2-file.png" alt="One file given the whole screen, with a comment being written under a line" width="680">
  <br>
  <sub>A file with the screen to itself, and a comment being written.</sub>
</p>

`S` pastes your comments into the agent's prompt and submits them. Each comment
goes with its file, its line number and the line it is about.

### What the changes are compared with

The header says what the changes are compared with, and `b` moves to the next of
these bases:

- **since start**: the commit that was last when Orbital started. This is where
  Orbital begins, so that what the agent commits stays in view.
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

Comments you haven't sent, and the last review, are saved in
`.git/orbital/review.json` and come back the next time Orbital opens in the
repository. Two Orbital panes on one checkout overwrite each other's saved comments,
so keep one per checkout. `X` deletes the ones you no longer want, including
comments on files that are no longer changed.

To read the changes, Orbital writes the work tree to a git tree, through a copy of
the index kept in the system's temporary directory. The real index isn't touched.
This stores the contents of changed files in the repository's objects, as `git add`
would. Untracked files larger than 1 MiB are listed but left out.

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
- `src/ui` draws, and decides nothing.
- `src/app.rs` holds the state, `src/app/rows.rs` lays out the rows of a screen,
  `src/app/place.rs` keeps the cursor and the comments on their lines as rows
  change, and `src/keys.rs` turns key presses into commands.
- `src/agent.rs` is the connection to the agent's pane.
- `src/watch.rs` notices when files change on disk.
- `src/update.rs` finds newer releases and installs them.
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
