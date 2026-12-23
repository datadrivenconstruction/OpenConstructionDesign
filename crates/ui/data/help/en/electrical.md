# Electrical: devices and circuits
@tags electrical, circuit, panel, breaker, cable, voltage drop, load, ampacity
@context mep.circuits
@commands mep.circuits mep.device mep.light mep.tray mep.conduit mep.connect
@see mep mep_equipment mep_systems

Electrical devices and lights are placed like components and have connectors; cable trays and conduits carry the routes. The circuit editor lists the circuits of every panel with their loads, cable sizes and rule checks.

## steps
1. Place devices and lights: [[cmd:mep.device]], [[cmd:mep.light]] ([[topic:mep_equipment]]).
2. Lay cable trays and conduits: [[cmd:mep.tray]], [[cmd:mep.conduit]] ([[topic:mep]]). Attach a route to a device connector with `CN` ([[cmd:mep.connect]]).
3. Create the circuits on a panel, then open [[cmd:mep.circuits]] ("Circuits").
4. For each circuit set the kind (power or lighting), poles, voltage, conductor (copper or aluminium), load type, power factor, laying, ambient temperature, the number of circuits in the group, the breaker, the cable section and the voltage drop limit.
5. "Auto size" picks the cable section. If none fits, it says so: split the circuit.
6. Read the rule check: load current against the breaker (EL-BRK-01), breaker against the derated cable ampacity (EL-BRK-02), a standard breaker rating (EL-BRK-03), the minimum section (EL-CAB-01) and the voltage drop (EL-DRP-01). Then press Apply, or Revert.

## keys
- `CN` - connect a route to a connector
- `Esc` - exit a command

## tips
- Three poles take the 400 V line voltage. The power factor is above 0 and up to 1, the temperature -40..100 C.
- Laid in the ground, a cable is counted in dry soil 0.7 m deep and the temperature is that of the soil.
- A cable tray is counted as a closed tray, which gives the smaller, safer currents.
- A device load can be set per connector; "Family value" returns the value of the family.
- Cable currents come from the program's own thermal model and are rounded down. An electrical engineer must confirm them; they are not a proof to IEC or DIN. Own values can be entered in Country rules, Values of paid standards, and then replace the model. Not covered: pipes in thermal insulation, direct sun and harmonics; there the cable carries less.
- Generated circuits are sized for the circuits that share their tray or conduit, or run close beside them, so their sections can be larger than for a cable laid alone. Each circuit is taken at its breaker rating, its neighbours at their design current with the heat of their own section; grouping factors the project holds count the circuits instead. Only routed cables are seen; for others set "Circuits in the group". An electrical engineer has to confirm the result.
