# Systems, auto-route, checks
@tags system, auto-route, connectivity, check
@context mep.system mep.route mep.check_system
@commands mep.system mep.route mep.check_system mep.connect view.services_3d
@see mep mep_equipment clash

A system groups equipment and routes of one purpose (ventilation, heating, water). Auto-route lays a route between two points, and the check finds breaks.

## steps
1. Select equipment and routes and press `SY` ([[cmd:mep.system]]) - a system is created; set its name and type.
2. Lay a route automatically: `RU` ([[cmd:mep.route]]) - pick start and end points or connectors.
3. Check the result in plan and 3D; adjust with grips if needed.
4. `CS` ([[cmd:mep.check_system]]) - connectivity check: finds unconnected ends and isolated segments.
5. Fix the issues (`CN`, [[cmd:mep.connect]]) and recheck.
6. Run clash detection against structure: [[topic:clash]].

## keys
- `SY` - system, `RU` - auto-route, `CS` - check
- `CN` - connect
- `Esc` - exit

## tips
- [[cmd:view.services_3d]] shows the systems solid in their colors, the building around them as a pale ghost, one storey at a time if you like; the same button is in the system browser.
- Auto-route avoids obstacles, but review the final geometry.
- Systems can be used in schedules and visibility filters.
- Broken systems appear in the warnings list ([[topic:warnings]]).
- A unit with two connectors in one line cuts the run it is put on and sits in it. A unit that stands on feet takes a run in plan only within 0.5 m of its connectors' height. A pump, fan or check valve turns with the flow when a source tells it; otherwise you are asked to check.
- Moving, turning or replacing a device or fitting takes the joined runs along. Following does not check for clashes, and copies are not connected: run clash detection and connect the copies yourself.
