# Parametric families

A family is a component whose geometry depends on parameters such as width, height or
material. Families live inside the model.

- Place a component and choose a type, or create a new type by changing parameters.
- Changing a type parameter updates every instance of that type.
- Instance parameters apply to one placed element.
- Parameters appear in schedules and can be edited in bulk.
- A family can hold size tables: catalogue data of any length, read by key in a formula.
  `lookup(Sizes, D, DN)` wants the exact size, `lookup_lower` and `lookup_upper` take the nearest
  row, `lookup_linear` interpolates. A missing size is reported with its nearest neighbours.
  The Tables tab of the family editor takes CSV files and ranges pasted from a spreadsheet,
  makes parameters from the columns and types from the rows; each step can be undone. Types made
  again keep the values the table does not give, such as a material set by hand.
- Sandboxed Lua scripts can generate custom geometry from parameters.
- IFC export writes types and instances with their property sets.

A sweep can follow an arc, a spline or a helix, which gives real screw threads and coils; chosen
edges can be rounded or chamfered, and a loft can follow a guide. Parts and parameters can be named
in any script. Checking a family tries its types and switches, names where a parameter range
breaks, and can be cancelled. Releases before 2.1.1 may not build families that use these shapes.

See the scripting section of [ARCHITECTURE.md](../ARCHITECTURE.md) for the script interface.
