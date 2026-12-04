# Paleta de comandos y búsqueda
@tags paleta, búsqueda, buscar, comando, dónde está, palette, search, find, command, where is
@context app.palette app.where_is app.find
@commands app.palette app.where_is app.find app.repeat
@see shortcuts query_bulk interface

La paleta `Ctrl+K` lo encuentra todo: comandos, vistas, niveles, elementos, parámetros y consultas. Muestra la ruta de la cinta y la tecla de cada comando.

## steps
1. Pulsa `Ctrl+K` ([[cmd:app.palette]]) o haz clic en el campo de búsqueda de la barra superior y empieza a escribir un nombre: basta con cualquier palabra.
2. Elige un resultado con las flechas; `Enter` lo ejecuta. El comando se ejecuta con la selección actual.
3. Una consulta como `doors width>900` lista elementos, y `->` los modifica ([[topic:query_bulk]]).
4. `Ctrl+Shift+K` ([[cmd:app.where_is]]): "¿Dónde está...?": describe un concepto conocido con tus propias palabras y el editor muestra nuestro comando.
5. `Ctrl+F` ([[cmd:app.find]]) abre la ventana de búsqueda en el campo de búsqueda; `Ctrl+H` ([[cmd:edit.find_replace]]) añade la fila de reemplazo. "Seleccionar todas las coincidencias" selecciona los elementos encontrados. Para buscar elementos, vistas y parámetros por nombre usa esta paleta.
6. Repetir el último comando: [[cmd:app.repeat]].

## keys
- `Ctrl+K` - paleta
- `Ctrl+Shift+K` - "¿Dónde está...?"
- `Ctrl+F` - buscar texto
- `Ctrl+H` - buscar y reemplazar texto
- `Ctrl+P` - ir a la vista

## tips
- La paleta también lista elementos, vistas, niveles y filtros de proyecto guardados.
- Los comandos usados recientemente aparecen primero.
