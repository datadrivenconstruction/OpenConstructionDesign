# Editing dimensions and tags by hand
@tags dimension, tag, leader, level mark, align, move text
@commands ann.dim ann.tag ann.spot_elev edit.undo
@see dimensions tags_text snaps

Dimensions, tags and level marks placed by the program can be moved by hand in Select mode.

## steps
1. Press a tag to select it and drag its head; a leader appears when the head leaves the element. Drag the elbow grip to bend the leader.
2. `Shift` adds tags to the selection; the selected tags move together and can be aligned from the menu.
3. A dimension made with [[cmd:ann.dim]]: drag its text or line. The menu flips the side, adds or removes a point and deletes a segment.
4. Level marks can be moved in the same way and returned from the menu to the automatic place.
5. Every change is one step: [[cmd:edit.undo]] takes it back.

## keys
- right click or `Shift+F10` - menu
- `Shift` + click - add to the selection
- `Esc` - cancel

## tips
- A project with a dimension edited by hand needs 2.1.1 or newer.
