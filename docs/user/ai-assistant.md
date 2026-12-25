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

## Connecting another program

Other programs, such as a coding agent, use the same tools over MCP. `ddc tool list` prints the
catalog.

**With the editor.** Turn on the MCP server in the AI settings. It listens on this machine only
(`127.0.0.1:47621` unless you choose another port) and asks for its access token. Changes show the
same preview and wait for Apply. A client that starts a program is given `ddc mcp stdio`: it reads
the token itself and answers the handshake also while the editor is closed. **Check connection**
in the AI settings, or `ddc mcp check`, connects the way a client does and says what is wrong and
what to do next.

A connected program can write the sheets as PDF and an .xlsx file without replacing existing
files, and set the display units. Saving your open project is only offered: it happens when you
click.

**Without a window.** Give the client `ddc mcp stdio --compact --project house.ddc`, or
`--out new.ddc` for an empty project. The tools work on a copy, and changes are saved by
themselves to `--out` or `house-agent.ddc`; an existing file is not written over, a free name is
taken. There is no Apply click. A mass deletion is not saved this way, because a person confirms
it in the editor.

**Shorter tool list.** `--compact` (or `?tools=compact` on the server address) lists the common
tools and a few that find, describe and call every other one, and runs up to 50 independent calls
in one request. `--core` (or `?tools=core`) lists ten tools.
