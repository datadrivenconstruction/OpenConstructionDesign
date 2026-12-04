# Consulta y edición masiva
@tags consulta, búsqueda, filtro, edición masiva, query, search, filter, bulk edit
@context data.query mod.select_filter mod.select_similar
@commands data.query mod.select_filter mod.select_similar mod.select_same_cat_project
@see selection parameters xlsx_sync

Una consulta encuentra elementos por categoría y condiciones y puede modificar el resultado en una sola operación. El campo de consulta está en la paleta `Ctrl+K`; el mismo motor está disponible como [[cmd:data.query]] (`QY`).

La ventana [[cmd:data.query]] (`QY`) interpreta la consulta mientras escribes: el recuento y un resumen por categoría, o el error en lenguaje sencillo. Su botón principal selecciona el resultado o, con `->`, lo modifica en una sola operación; una consulta válida se puede guardar como filtro de proyecto, y un clic en un filtro guardado selecciona lo que encuentra.

## steps
1. Pulsa `Ctrl+K` y escribe una consulta: `doors width>900` o `walls type=Masonry 200 level=2`.
2. Combina condiciones con `and`, `or`, `not` y paréntesis: `windows or doors`.
3. El resultado muestra el número de coincidencias; elige una fila para seleccionarlas en la vista.
4. Para una edición masiva añade `->`: `doors width>900 -> width=width+100`.
5. Una edición aplicada es una sola operación: `Ctrl+Z` la revierte entera.
6. Guarda las consultas frecuentes como filtros de proyecto; "seleccionar similares" es `Ctrl+Shift+A` ([[cmd:mod.select_similar]]).

## keys
- `Ctrl+K` - paleta con consulta
- `Enter` - ejecutar, `Esc` - cerrar

## tips
- Operadores: `=`, `<>`, `<`, `>`, `<=`, `>=`, `~` (contiene). Una palabra suelta coincide con el tipo, el nombre y la etiqueta.
- Las palabras clave también funcionan en todos los idiomas de interfaz compatibles.
- Las longitudes sin unidad están en unidades del proyecto; puedes escribir `1.2m`.
