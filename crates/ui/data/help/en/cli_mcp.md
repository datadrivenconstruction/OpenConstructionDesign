# Command line and AI agents (MCP)
@tags command line, CLI, ddc, batch, MCP, AI agent, token, terminal
@context ai.mcp_settings
@commands ai.mcp_settings ai.mcp_confirm ai.mcp_revoke
@see ai_assistant export scripts files_projects

The `ddc` program works on model files without a window, and the MCP server lets an AI agent on this computer use the assistant's tools in drafts of your model.

## steps
1. In a terminal, `ddc info <file>` prints the element counts by category, the levels and the import warnings.
2. `ddc open <file> --export xlsx <out>` writes exports (ifc, xlsx, csv, stl, obj, step, 3mf, svg and more). The input is never overwritten, and an existing output is kept unless you add `--force`.
3. `ddc batch jobs.json` runs a list of independent jobs; a failed job does not stop the others. `ddc tool list` shows the tools of the assistant and `ddc tool <name>` runs one on a copy of the project ([[topic:ai_assistant]]).
4. To let an AI agent connect, open [[cmd:ai.mcp_settings]] ("Connect AI agent"), turn on "Let AI agents connect" and pick a port (1024-65535).
5. Copy the token, or "Copy AI agent config", into the agent. The token is shown once.
6. The agent works in drafts: every batch is checked first, it is one undo step, and the model changes only when you press Apply. Only programs on this computer can connect.

## keys
- `--json` - one JSON document on stdout; `--quiet` - no progress lines
- `--force` - replace an existing output file
- Exit codes: 0 everything done, 1 partly done, 2 nothing done or bad arguments

## tips
- "New token" cuts off the connected agents at once; [[cmd:ai.mcp_revoke]] removes the access.
- [[cmd:ai.mcp_confirm]] makes the plans of AI agents wait for your confirmation in the panel. "Apply in drafts without asking" lets a wrong change land before you see it and ends with the session.
- `ddc ai "<request>" --profile <name>` runs the assistant without the window. The key is read from `DDC_AI_KEY` or from the system key store.
- A short tool list costs the agent fewer tokens: the address `/mcp?tools=core` (or `ddc mcp stdio --core`) lists ten tools; `find_tools`, `read_tool` and `use_tool` reach all the others and `docs_lookup` searches the modelling guides.
- When an agent does not connect, press "Check connection" in [[cmd:ai.mcp_settings]] or run `ddc mcp check`: it tests the server, the token, the handshake and a call through the window, and says what to do. An agent that starts programs can use the command `ddc mcp stdio`; it reads the current token itself.
- `ddc render <file>` writes a PNG of the model without a window (`--plan <level>` for a plan). Work in stages: write, check, render, look at the picture, correct.
- The browser editor has no MCP server and no command line ([[topic:web_editor]]).
