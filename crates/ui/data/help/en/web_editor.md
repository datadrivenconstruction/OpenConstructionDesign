# Editor in the browser
@tags browser, web, WebAssembly, WebGL, view only, ERP
@see erp_link files_projects cli_mcp

The editor also runs in a browser tab. It is the same program as on the desktop, so the model, the change journal, the checks, the generators and IFC import and export work the same way.

## steps
1. Open the editor from the Design section of the ERP ([[topic:erp_link]]), or from the page that hosts it. Nothing has to be installed.
2. Work as on the desktop. The `.ddc` project is the same file, kept in the memory of the page.
3. Copy and paste work inside the editor; the system clipboard is not used.
4. On touch devices and on small screens the editor opens view only. Add `?edit` or `?view` to the address to force editing or view only.
5. Long operations run in one go, because a page has no threads: wait until they end.

## keys
- `?empty` - start without the sample house
- `?webgpu` - draw with WebGPU where the browser has it (otherwise WebGL2)
- `?view` and `?edit` - force view only or editing

## tips
- Not in the browser: Lua scripts, the system file dialogs and file associations, the autosave folder and crash recovery, the update check, the converters for closed formats and the local AI keys.
- AI requests go through the host page, so keys never reach the browser. There is no MCP server and no command line here ([[topic:cli_mcp]]).
- In view only mode the database itself refuses every write.
