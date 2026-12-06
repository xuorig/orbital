# orbital

A review pane for the [Rex](https://www.superlogical.com/rex) terminal. It opens beside
your AI agent, shows what the agent has changed, lets you comment on lines of the
diff, and sends those comments back to the agent as a message.

<img width="1608" height="1045" alt="Screenshot 2026-12-06 at 11 48 49 AM" src="https://github.com/user-attachments/assets/fa6b060d-8714-47ff-8a50-2b0c5f4235fc" />

Orbital is an early prototype. It has been used on macOS with Claude Code as the
agent.

<p align="center">
  <img src="docs/screenshots/1-main.png" alt="Orbital's main page: changed files with their diffs nested under them, two review comments under the lines they are about, and the list of comments at the bottom" width="800">
  <br>
  <sub>The main page: each changed file with its diff, comments under their lines, and the review so far at the bottom.</sub>
</p>

## Install

You need Rex, git and a Rust toolchain.

```sh
cargo install --path .
ln -s "$PWD/rex/orbital.lua" ~/.config/rex/orbital.lua
```

Then load the action from `~/.config/rex/init.lua` and bind it to a key:

```lua
require("orbital")
rex.bind("ctrl+a>o", "orbital")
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
  <img src="docs/screenshots/3-since-review.png" alt="Orbital after a review was sent: only the agent's changes made in answer to the three comments are listed" width="680">
  <br>
  <sub>After sending three comments: only what the agent changed in answer.</sub>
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
- `crates/rex` is a small blocking client for the Rex server's control API.

```sh
cargo test --workspace
cargo clippy --workspace --all-targets
```
