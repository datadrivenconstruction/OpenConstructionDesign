# Visibilidad y gráficos de vista
@tags visibilidad, ocultar, aislar, filtros, plantilla de vista, gráficos, visibility, hide, isolate, filters, view template, graphics
@context mod.hide mod.isolate mod.reveal mod.apply_hide view.hide_cat view.filters view.template view.detail_level view.thin_lines
@commands mod.hide mod.isolate mod.reveal mod.apply_hide view.hide_cat view.filters view.template view.detail_level view.thin_lines
@see big_files section_box selection

La visibilidad es propia de cada vista: puedes ocultar o aislar elementos temporalmente, ocultar una categoría, configurar filtros y aplicar una plantilla de vista. El modelo no se toca: solo cambia lo que ves.

## steps
1. Selecciona elementos y pulsa `HH` ([[cmd:mod.hide]]) para ocultarlos, o `HI` ([[cmd:mod.isolate]]) para conservar solo ellos.
2. Oculta una categoría completa: `HC` ([[cmd:view.hide_cat]]).
3. Restaura todo con [[cmd:mod.reveal]] (`HR`). Mientras se oculta o aísla, la vista recibe un marco y una insignia; la cruz de la insignia también restablece.
4. Para que el ocultamiento sea permanente en la vista, aplícalo: [[cmd:mod.apply_hide]] (`HA`).
5. Gráficos basados en reglas ([[cmd:view.filters]]), plantillas de vista ([[cmd:view.template]]), el nivel de detalle ([[cmd:view.detail_level]]) y líneas finas ([[cmd:view.thin_lines]]).

## keys
- `HH` - ocultar, `HI` - aislar, `HR` - mostrar
- `HA` - aplicar a la vista

## tips
- Ocultar y aislar funcionan en planta, sección, alzado y 3D; una puerta o ventana es visible solo junto con su anfitrión.
- El aislamiento es la herramienta principal para modelos grandes: [[topic:big_files]].
- Los elementos ocultos siguen apareciendo en las tablas de planificación y en las exportaciones: no se eliminan.
