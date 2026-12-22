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
- Laid in the ground, a cable is counted as in IEC 60364-5-52 method D2 and the temperature is that of the soil. For three phases in the ground there are no checked values: choose another laying or split the circuit.
- A cable tray is counted as a solid tray (method C), which gives the smaller, safer currents.
- A device load can be set per connector; "Family value" returns the value of the family.
- The current tables and derating factors of IEC 60364-5-52 are not shipped, because the standard is sold. Enter them once from your own copy in Country rules, Values of paid standards, or load an office file; until then the check names the missing table.
