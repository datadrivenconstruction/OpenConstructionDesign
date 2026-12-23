# Measuring in 3D
@tags measure, distance, angle, area, volume, radius, coordinates
@commands mod.measure view.3d
@see dimensions snaps units

The measure tool works on any visible body in 3D. A value can stay in the model as a saved measurement.

## steps
1. Start the tool with `MS` ([[cmd:mod.measure]]) and pick the mode in the small strip at the tool.
2. Distance: click two points. The marker shows the snap, `Tab` goes to the next one.
3. Gap, angle, area and volume: click flat faces or a body.
4. Point coordinates give X, Y and the height above level zero; a round part gives radius and diameter.
5. Click a saved value to select and copy it. The list of saved measurements zooms, deletes and copies as a table.

## keys
- hold `Q` - quick value without saving
- `Tab` - next snap
- `Del` - delete the selected measurement
- `Esc` - cancel

## tips
- A value marked "does not follow elements" stays where it was measured when the model changes.
- Hidden points and hidden or see-through categories are not snapped to.
