# Scripts y grabación de acciones
@tags script, automatización, macro, nodos, grabar, automation, nodes, record
@context mgr.scripts mgr.record
@commands mgr.scripts mgr.record data.query
@see query_bulk command_palette

Un script es un archivo de edición: un sobre JSON en el lenguaje de edición que usan las herramientas, la importación de XLSX y el asistente. Tiene un título y grupos de operaciones (crear, modificar, eliminar). Los scripts residen en la carpeta de scripts del directorio de configuración; la ventana muestra la ruta de la carpeta.

## steps
1. Pulsa `SR` ([[cmd:mgr.scripts]]): los scripts de la carpeta se listan por nombre.
2. Para añadir uno, pulsa "Añadir script" y elige un archivo `.json`: se comprueba y se copia a la carpeta (un script existente nunca se sobrescribe).
3. Elige un script: se muestran su título y sus grupos con el número de operaciones; un archivo que no se puede leer indica el motivo.
4. "Vista previa" es una ejecución de prueba sobre una copia del modelo: cuántos elementos crearía, modificaría y eliminaría el script. El modelo no se toca.
5. "Ejecutar" aplica el script; si se rechaza alguna operación, nada cambia y se muestra el motivo.
6. Las ediciones masivas por condición son más sencillas con una consulta: [[topic:query_bulk]].

## keys
- `SR` - scripts
- `Ctrl+Z` - deshacer la última ejecución de script
- `Ctrl+K` - paleta

## tips
- Una ejecución de script es una entrada del historial; `Ctrl+Z` la revierte entera.
- El historial de cambios nombra el script como autor de sus cambios.
- Los campos desconocidos y los sobres de una versión más reciente se rechazan, de modo que un error tipográfico nunca ejecuta medio script.
