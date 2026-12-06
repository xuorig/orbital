# orbital

A review pane for the [Rex](https://www.superlogical.com/rex) terminal. It opens beside
your AI agent, shows what the agent has changed, lets you comment on lines of the
diff, and sends those comments back to the agent as a message.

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

| Key | In the file list | In a diff |
|---|---|---|
| `j` / `k` | Move | Move |
| `gg` / `G` | Top / bottom | Top / bottom |
| `ctrl+d` / `ctrl+u` | Half a page | Half a page |
| `enter` | Open the file's diff | |
| `c` | | Comment on the line, or edit its comment |
| `x` | | Delete the line's comment |
| `S` | Send the review | Send the review |
| `r` | Read the changes again | Read the changes again |
| `q` | Quit | Back to the file list |

While you write a comment, `enter` saves it and `esc` cancels.

`S` pastes your comments into the agent's prompt and submits them. Each comment
goes with its file, its line number and the line it is about.

Comments are kept in memory until you send them, so quitting loses any you haven't
sent. The list of changes updates only when you press `r`.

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
- `src/app.rs` holds the state, and `src/keys.rs` turns key presses into commands.
- `src/agent.rs` is the connection to the agent's pane.
- `crates/rex` is a small blocking client for the Rex server's control API.

```sh
cargo test --workspace
cargo clippy --workspace --all-targets
```
