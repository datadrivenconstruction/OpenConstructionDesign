# Intercambio con hojas de cálculo .xlsx
@tags xlsx, hoja de cálculo, importar, exportar, vista previa, ida y vuelta, spreadsheet, import, export, preview, round-trip
@context data.import_xlsx data.export_xlsx
@commands data.import_xlsx data.export_xlsx view.schedule
@see schedules query_bulk undo_history

El modelo se puede exportar a `.xlsx`, editar en cualquier programa de hojas de cálculo y traer de vuelta. Antes de aplicar se muestra una vista previa de los cambios, y toda la importación se revierte con un solo `Ctrl+Z`.

## steps
1. Exportación: `Ctrl+E` ([[cmd:data.export_xlsx]]), la pestaña "Datos" o el menú "Archivo > Exportar a XLSX...": elige el archivo (se ofrece junto al proyecto, con su nombre); el modelo se escribe por categorías.
2. Edita los valores en el archivo. Las filas nuevas crean elementos, las filas quitadas pueden eliminar, los valores cambiados modifican.
3. Las unidades se pueden indicar en el encabezado de una columna: `m`, `mm`, `cm`, `ft`, `in`, `ft-in`.
4. Importación: "Archivo > Importar desde XLSX..." o suelta un `.xlsx` en la ventana "Importar". Se reconocen direcciones como `Sheet!A1`.
5. Revisa la vista previa: chips con el número de filas añadidas, modificadas y eliminadas, columnas nuevas, errores (un filtro "Solo errores"). Nada cambia hasta que pulses "Aplicar".
6. Pulsa "Aplicar". El resultado es una sola operación: `Ctrl+Z` lo revierte todo. "Archivo > Sincronizar con XLSX" vuelve a leer el libro vinculado y muestra las diferencias.

## keys
- `Ctrl+E` - exportar a XLSX
- `Ctrl+Z` - revertir toda la importación
- Menú "Archivo" (el nombre del proyecto, `Alt+F`) - exportar, importar, sincronizar

## tips
- No cambies la columna de identificadores: las filas se asocian con los elementos mediante ella.
- En tablas muy grandes (decenas de miles de filas) la importación puede tardar segundos: se recalculan las mediciones.
