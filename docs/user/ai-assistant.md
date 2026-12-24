# AI assistant

The assistant turns a request in plain words into model edits. It never edits your model
directly.

## How it works

1. You describe a change ("add a stair between level 1 and level 2").
2. The assistant plans on a scratch copy of the model using the same editing tools you have:
   one catalog of tools, shared with MCP clients and `ddc tool`.
3. You see a plan card, a preview and a diff of what would change.
4. **Apply** merges the change into your model as a single undo step. **Discard** drops it.

## Choose your provider

The assistant is not tied to one vendor. In the AI settings you enter the endpoint, model name
and key of any provider that offers a compatible HTTP chat interface, or the address of a
server running on your own machine. You pay your provider directly; the project runs no AI
service of its own.

- On Windows and macOS the key is kept in the system key store; on Linux it is kept in memory
  only (the `ddc` CLI also reads it from `DDC_AI_KEY`).
- A network egress policy lists the hosts the editor may call. Without a configured provider
  the editor makes no AI requests.
- What is sent: your request and the model context needed for it (element lists,
  parameters). Use a local server if the model must not leave your machine.

## Tips

- Ask for one change at a time and read the diff before Apply.
- Results depend on the model you choose; larger models handle multi-step requests better.
- An MCP server (local only, `127.0.0.1:47621`, token per client) lets external agents use the
  same tools, with the same preview and Apply gate. `ddc tool list` prints the catalog.
- No window needed: give the agent the command `ddc mcp stdio --compact --project house.ddc` (or
  `--out new.ddc` for an empty project). The same tools work on a copy; changes are saved to
  `--out` or `house-agent.ddc`, never over an existing file.

## Connecting another program

**Check connection** in the AI settings, or `ddc mcp check`, connects the way a client does and
says what is wrong and what to do next. For a client that starts a program, give it
`ddc mcp stdio`; it answers the handshake while the editor is closed.

With the compact tool list (`--compact` or `?tools=compact`) a connected program can send up to 50
independent calls in one request. A connected program can write the sheets
as PDF and an .xlsx file without replacing existing files, and set the display units. Saving the
project is only offered: it happens when you click.
