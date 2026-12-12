# What's new in 2.0
@tags 2.0, new, release, what's new, start, first project, ERP, AI
@commands help.whats_new help.tutorial ai.ask erp.panel
@see getting_started ai_assistant erp_link

Version 2.0 brings a whole project from one description, an AI that can use every editor command, a two-way ERP link and a new start screen. All earlier projects open as before.

## steps
1. The start screen: recent projects with previews, "Describe the project" for the AI, metric or imperial templates for a new project, and "Open from ERP" for a `.ddclink` link file (the editor asks before it connects).
2. First project in four steps: a room, a door, a window and a 3D view, each one checked as you go and each one skippable. It starts from the start screen; the longer tutorial is [[cmd:help.tutorial]].
3. One description, one project: describe the building to the AI ([[cmd:ai.ask]]) with a room program per storey. Rooms come first, then storeys, stairs with doors to every room, a slab per storey and the roof. Ask for a series of variants: each one is laid out and scored, and the best one (or the one you name) is built. The house checks show on the plan card before Apply; see [[topic:ai_assistant]].
4. Every editor command is reachable by the AI, through the same commands as the tools: groups, phases and phase filters, tags and numbering, find and replace, dormers, leader notes, dimension chains, area boundaries, saved 3D views, value locks and own title blocks. Choose how often the AI asks first: Just do it, Balanced or Ask me, beside the composer.
5. ERP link 2.0: elements selected in the ERP are framed in the model and the status line says how many were found; publish a revision in three presses from [[cmd:erp.panel]] and see whether the ERP accepted or rejected the last one, with its comment; see [[topic:erp_link]].
6. Editor: drag the end grip of a dimension to a new point; sections and elevations get a crop frame and a far clip depth; walls whose top meets the next level follow that level when it moves; the wall tool bar sets the location line, offset and chain; room tags keep their number whole.
7. Documents: area plans per DIN 277 with categories, totals per storey, colour fill and a schedule for sheets; your own title block drawn on sheets, PDF and DXF.
8. IFC: project parameters with a property set group are written into that set and read back on import; CSV and XLSX exports carry the IFC GlobalId of every element.

## keys
- `F1` - help on what is under the cursor

## tips
- The AI loads rarely used tools only when it needs them, and cached input counts at its lower price toward the turn limit, so long requests stop less often.
- Prices and works stay in the ERP; the editor sends quantities, materials and the model.
- The offline generator for a brief stays where it was, for work without the AI.
- The full list of changes of every version: [[cmd:help.whats_new]].
