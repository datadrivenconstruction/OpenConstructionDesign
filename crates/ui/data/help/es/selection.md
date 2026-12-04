# Selección de elementos
@tags seleccionar, selección, selección por ventana, filtro, designar, select, selection, box select, filter, pick
@context edit.select_all mod.select_same_cat mod.select_same_cat_project mod.select_similar_project
@commands edit.select_all mod.select_same_cat mod.select_same_cat_project mod.select_similar_project mod.select_similar mod.select_filter
@see query_bulk modify visibility

La selección es el estado de reposo del editor: toda acción empieza con elementos seleccionados. Un elemento seleccionado muestra de inmediato tiradores y cotas temporales; no hay un modo de edición aparte.

## steps
1. Haz clic en un elemento. Un clic en un espacio vacío borra la selección.
2. `Ctrl`+clic añade un elemento a la selección; `Shift`+clic lo excluye. Arrastrar un recuadro selecciona: de izquierda a derecha toma solo lo que queda completamente dentro (ventana), de derecha a izquierda toma todo lo que toca (captura).
3. `Tab` sobre el cursor recorre los candidatos que hay bajo él.
4. Selecciona todo en la vista con `Ctrl+A` ([[cmd:edit.select_all]]).
5. Amplía la selección: [[cmd:mod.select_same_cat]] (misma categoría en la vista) o [[cmd:mod.select_same_cat_project]] (todo el proyecto).
6. Redúcela con un filtro ([[cmd:mod.select_filter]], `SX`): por categoría, anclados, vínculos.
7. El desglose de la selección se muestra en la barra de estado.

## keys
- `Ctrl` + clic - añadir
- `Ctrl` + recuadro - añadir, `Shift` + clic - excluir
- `Tab` - siguiente candidato
- `Ctrl+A` - seleccionar todo en la vista
- `Ctrl+Shift+A` - seleccionar similares
- `Esc` - borrar la selección

## tips
- Al arrastrar un elemento seleccionado se mueve mediante sus tiradores; la copia se hace con el comando de copiar.
- Para condiciones como "puertas de más de 900" usa una consulta ([[topic:query_bulk]]).
