# Secciones y alzados
@tags sección, alzado, corte, fachada, section, elevation, cut, facade
@context arch.section view.section view.elevation view.section_here view:section
@commands arch.section view.section view.elevation view.section_here
@see views_3d sheets levels

Una sección muestra un corte exacto del modelo a lo largo de una línea en planta, con las líneas visibles más allá del plano. Los alzados se generan por cada orientación cardinal.

## steps
1. Sección: `SN` ([[cmd:view.section]]) o [[cmd:arch.section]]: tres clics en planta: el inicio de la línea, su final y luego la profundidad y el lado de visión.
2. La vista se abre en una pestaña y en el navegador de proyecto.
3. Los cuatro alzados a la vez: `EV` ([[cmd:view.elevation]]).
4. Ocultar y aislar funcionan en las secciones como en planta ([[topic:visibility]]).
5. Coloca las secciones en hojas ([[topic:sheets]]).

## keys
- `SN` - sección, `EV` - alzados
- `Ctrl+1` - volver a la planta

## tips
- Una sección se construye con geometría exacta: las capas de muros, los huecos y las losas se ven tal como se han construido.
- Las cotas y elevaciones en una sección son las mismas `DI`, `SE` ([[topic:dimensions]]).
