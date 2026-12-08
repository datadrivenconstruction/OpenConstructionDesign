# Interfaces and panel layouts
@tags interface, layout, workspace, panels
@context ui.layout.settings ui.layout.next ui.layout.prev ui.layout.set.1 ui.layout.set.2 ui.layout.set.3 ui.layout.set.4 ui.layout.set.5 ui.layout.ai ui.panel.fold.ai_results view.ui ui.layout.back
@commands ui.layout.settings ui.layout.next ui.layout.prev ui.layout.set.1 ui.layout.set.2 ui.layout.set.3 ui.layout.set.4 ui.layout.set.5 ui.layout.ai ui.panel.fold.ai_results
@see interface shortcuts

There are five ready-made interfaces: "Classic ribbon", "Contextual", "Plan + 3D", "Focus" and "Model + table". Switch between them with one key combination to suit the task.

The AI workspace comes first in the title bar: the AI assistant docks wide on the right with its plan card and Apply, the checks sit in a strip under the model, the project browser stays on the left and the ribbon gives way to a column of essential tools: [[cmd:mod.move]], [[cmd:mod.rotate]], [[cmd:mod.delete]], [[cmd:edit.undo]], [[cmd:edit.redo]], [[cmd:view.plan]], [[cmd:view.3d]], [[cmd:view.section]], [[cmd:ann.measure_distance]], [[cmd:view.zoom_fit]], [[cmd:mod.hide]], [[cmd:mod.isolate]]. The model view gets the rest of the window.

Panels fold to rails with `Ctrl+B` (project browser), `Ctrl+Alt+B` (properties) and `Ctrl+Alt+I` (checks); `Ctrl+Shift+F1` hides everything but the model view. In a narrow window (under 1280 px) the properties fold to a rail on their own and come back when there is room.

## steps
1. Press `Ctrl+Alt+1`...`Ctrl+Alt+5` to pick an interface ([[cmd:ui.layout.set.1]] - [[cmd:ui.layout.set.5]]).
2. Cycle: `Ctrl+Alt+L` ([[cmd:ui.layout.next]]) forward, `Ctrl+Alt+Shift+L` ([[cmd:ui.layout.prev]]) back.
3. "Plan + 3D" suits drawing with volume control; "Model + table" suits data; "Focus" strips everything extra.
4. Interface settings - [[cmd:ui.layout.settings]]: density, panels, ribbon.
5. Several views can be open in tabs; selection is shared between them.
6. AI workspace: `Ctrl+Alt+0` or the AI button in the title bar ([[cmd:ui.layout.ai]]). The same key, the button again or the last button of the tool column brings back the layout you had, panels and all. The checks strip folds with [[cmd:ui.panel.fold.ai_results]].

## keys
- `Ctrl+Alt+1`...`5` - interfaces
- `Ctrl+Alt+L` / `Ctrl+Alt+Shift+L` - next / previous
- `Ctrl+Alt+0` - AI workspace and back

## tips
- Selection is synchronised across tiled views: keep a plan, 3D and a table side by side.
- The chosen interface is remembered between launches.
