-- Orbital's Rex integration: an action that opens the orbital pane beside
-- the focused pane and tells it which pane that was.
--
-- To install, put the orbital binary on your PATH (cargo install --path .),
-- link this file beside your Rex config, and load it from init.lua:
--
--   ln -s /path/to/orbital/rex/orbital.lua ~/.config/rex/orbital.lua
--
--   require("orbital")
--   rex.bind("ctrl+a>o", "orbital")

local terminal = "com.superlogical.terminal"

rex.action{
  name = "orbital",
  title = "Open Orbital Beside Pane",
  description = "Open the orbital review pane to the right of the focused pane.",
  category = "Orbital",
  keywords = "diff review comments agent",
  -- bin overrides the program to run, for trying a development build.
  args = { bin = "string?", focus = "boolean?" },
  run = function(ctx, args)
    local agent = ctx.block_id

    -- Start orbital where the agent is working. The foreground process is
    -- the agent itself, so its directory is the project's.
    local process = rex.block.call(terminal, "process", { block_id = agent })
    local cwd = process and process.foreground and process.foreground.cwd

    local focus = args.focus
    if focus == nil then focus = true end

    local result, err = rex.session.new_split{
      anchor_id = agent,
      direction = "horizontal",
      side = "after",
      ratio = 0.55,
      focus = focus,
      layout = rex.layout.block{
        flavor = terminal .. ".shell",
        label = "orbital",
        options = {
          command = { args.bin or "orbital", "--agent-block", agent },
          cwd = cwd,
        },
      },
    }
    if err ~= nil then error(err, 0) end
    return result
  end,
}
