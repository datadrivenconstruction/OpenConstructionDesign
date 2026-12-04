# Plumbing: pipes and fixtures
@tags plumbing, water, sanitary, drain, pipe, fixture, fall
@commands mep.fixture mep.pipe mep.fitting mep.connect mep.system mep.route mep.check_system
@see mep mep_equipment mep_systems clash

Water supply, sanitary and drain lines are built from fixtures, pipes and fittings, then grouped into systems and checked for breaks.

## steps
1. Place the fixtures (floor drains, water heaters and the other fixtures of the library) with [[cmd:mep.fixture]]: pick a type, then click a point ([[topic:mep_equipment]]).
2. Lay the pipes with `PI` ([[cmd:mep.pipe]]): pick the size, the elevation and the system in the options bar, then click the points. A fall for drains comes from the elevations of the points.
3. Finish bends and changes of size with [[cmd:mep.fitting]], and attach a pipe to a fixture connector with `CN` ([[cmd:mep.connect]]).
4. Group the pipes and fixtures into a system with `SY` ([[cmd:mep.system]]), or lay a route automatically with `RU` ([[cmd:mep.route]]).
5. Run the connectivity check `CS` ([[cmd:mep.check_system]]): it finds unconnected ends and isolated segments. Fix them and check again.
6. Check the pipes against structure: [[topic:clash]].

## keys
- `PI` - pipe, `CN` - connect
- `SY` - system, `RU` - auto-route, `CS` - check
- `Enter` - finish a run, `Esc` - exit

## tips
- A run is one record: select it to change the size in the properties.
- Water and sanitary systems have their own groups in the project browser; use them in schedules and visibility filters ([[topic:mep_systems]]).
- Auto-route avoids obstacles, but review the final geometry in plan and in 3D.
- Broken systems appear in the warnings list ([[topic:warnings]]).
