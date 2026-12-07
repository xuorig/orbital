-- Orbital's Rex integration: an action that opens the orbital pane beside
-- the focused pane and tells it which pane that was.
--
-- install.sh puts this file beside your Rex config, and the orbital binary
-- on your PATH. Load it from init.lua:
--
--   require("orbital")
--   rex.bind("ctrl+a>o", "orbital")

local terminal = "com.superlogical.terminal"

-- The program to run. install.sh rewrites this line to say where it put
-- orbital. Rex starts the pane from a login shell, which doesn't read the
-- files an interactive one does, such as ~/.zshrc. A directory that is only
-- put on the PATH there isn't searched.
local program = "orbital"

rex.action{
  name = "orbital",
  title = "Open Orbital Beside Pane",
  description = "Open the orbital review pane to the right of the focused pane.",
  category = "Orbital",
  keywords = "diff review comments agent",
  -- bin overrides the program to run, for trying a development build.
  -- update_check = false stops orbital asking GitHub for newer releases.
  args = { bin = "string?", focus = "boolean?", update_check = "boolean?" },
  run = function(ctx, args)
    local agent = ctx.block_id

    -- Start orbital where the agent is working. The foreground process is
    -- the agent itself, so its directory is the project's.
    local process = rex.block.call(terminal, "process", { block_id = agent })
    local cwd = process and process.foreground and process.foreground.cwd

    local focus = args.focus
    if focus == nil then focus = true end

    local command = { args.bin or program, "--agent-block", agent }
    if args.update_check == false then
      table.insert(command, "--no-update-check")
    end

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
          command = command,
          cwd = cwd,
        },
      },
    }
    if err ~= nil then error(err, 0) end
    return result
  end,
}
