# orbital

A review pane for the [Rex](https://www.superlogical.com/rex) terminal. It opens beside
your AI agent, shows what the agent has changed, lets you comment on lines of the
diff, and sends those comments back to the agent as a message.

<img width="1608" height="1045" alt="Screenshot 2026-12-06 at 11 48 49 AM" src="https://github.com/user-attachments/assets/fa6b060d-8714-47ff-8a50-2b0c5f4235fc" />

Orbital is an early prototype. It has been used on macOS with Claude Code as the
agent.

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
the agent's directory, and lists every file that differs from the last commit:
staged, unstaged and untracked.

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
| `S` | Send the review |
| `r` | Read the changes again |
| `q` | Go back to the main page, or quit from it |

While you write a comment, `enter` saves it and `esc` cancels.

`S` pastes your comments into the agent's prompt and submits them. Each comment
goes with its file, its line number and the line it is about.

The files and their diffs update on their own as files change. A comment moves
with the line it is about; if that line is rewritten, the comment is shown above
the diff instead.

Comments are kept in memory until you send them, so quitting loses any you haven't
sent.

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
