# Capas de muro y edición de muros
@tags capas, composición de muro, espesor, material, muro compuesto, edición de muro, layers, wall construction, thickness, compound wall, wall edit
@context mod.wall_edit
@commands mod.wall_edit mgr.types mgr.materials mod.change_type
@see walls wall_joins wall_profile families

Un tipo de muro se compone de capas (fábrica, aislamiento, acabado, ...), cada una con su propio espesor y material. [[cmd:mod.wall_edit]] abre el panel de edición del muro seleccionado: capas, uniones, estructura vertical, huecos.

## steps
1. Selecciona un muro y ejecuta [[cmd:mod.wall_edit]].
2. En la pestaña de capas añade, quita o reordena capas; define el espesor y el material.
3. La prioridad de las capas decide cómo se limpian las uniones: una capa de mayor prioridad "atraviesa" a las demás.
4. Para muros compuestos, divide el muro por altura en partes con distinta estructura (estructura vertical); las capas pueden envolver los extremos y los huecos.
5. Aplica los cambios al tipo ([[cmd:mgr.types]], `TY`) para modificar todos los muros de ese tipo; cambia el tipo de la selección con [[cmd:mod.change_type]] (`CY`).
6. Comprueba el resultado en una sección o en 3D: las uniones y los huecos se recalculan automáticamente.

## keys
- `TY` - gestor de tipos
- `CY` - cambiar el tipo de la selección
- `Esc` - cerrar el panel sin aplicar un paso sin terminar
- `Ctrl+Z` - deshacer la edición

## tips
- Una edición de tipo es una sola operación: un `Ctrl+Z` lo devuelve todo.
- Si una capa "desaparece" en una unión, revisa las prioridades de las capas.
