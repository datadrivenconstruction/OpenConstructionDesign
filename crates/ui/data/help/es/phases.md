# Fases y demolición
@tags fases, demoler, reforma, existente, obra nueva, phases, demolish, renovation, existing, new construction
@context mgr.phases mod.demolish
@commands mgr.phases mod.demolish view.filters
@see visibility schedules

Las fases describen la vida de un proyecto: existente, demolido, nuevo. Cada elemento recuerda la fase en la que se creó y cuándo se demolió, y una vista muestra la fase elegida.

## steps
1. Abre [[cmd:mgr.phases]] (`PH`): la ventana "Fases": el orden de las fases (un doble clic las renombra), el botón "Actual" (la fase de los elementos nuevos), añadir una fase.
2. En "Fase y filtro de la vista" define la fase y el filtro de la planta: sin filtro, resultado de la fase, levantamiento (existente), demolición, proyecto, solo nuevo, todas las fases; también hay ajustes preestablecidos de planta "Levantamiento", "Demolición", "Proyecto".
3. Los elementos nuevos reciben la fase actual.
4. Demolición: selecciona elementos y pulsa `DX` ([[cmd:mod.demolish]]): se marcan como demolidos en la fase actual; la ventana los lista con una opción de restaurar.
5. El filtro decide qué se muestra: el levantamiento muestra lo existente, la demolición muestra lo que se retira, el proyecto muestra el resultado.
6. La tabla de planificación se puede limitar por fase ([[topic:schedules]]).

## keys
- `PH` - fases, `DX` - demoler

## tips
- La demolición no elimina un elemento: se puede restaurar y contar en las estimaciones de demolición.
