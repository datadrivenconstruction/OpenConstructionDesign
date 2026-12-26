# Tablas de planificación
@tags tabla de planificación, tabla, mediciones, cuantificación, presupuesto, schedule, table, quantities, takeoff, bill
@context view.schedule data.table
@commands view.schedule data.table data.export_xlsx data.query
@see xlsx_sync query_bulk sheets

Una tabla de planificación es una vista de datos en vivo del modelo: las filas son elementos de la categoría elegida, las columnas son parámetros. Se actualiza con cada cambio del modelo y se sincroniza con la selección en planta y en 3D.

## steps
1. Abre la interfaz "Modelo + tabla" (`Ctrl+Alt+5`, [[topic:workspaces]]): la tabla de planificación está junto al modelo.
2. Elige las columnas (menú "Columnas"), filtra las filas ("Filtro": el texto es una subcadena; números `>5`, `<=3000`, `=2,5`, `<>0`; `!` niega), agrupa y obtén subtotales ("Grupos"). Los totales se calculan automáticamente.
3. Columnas calculadas: el menú "Fórmulas": una columna es una expresión como `[Length] * [Height]`, `round(x; 2)`, `if(a > b, 1, 0)`.
4. Haz clic en una fila: el elemento se resalta en las vistas; la selección también funciona a la inversa.
5. Para ediciones masivas exporta la tabla mediante el menú de la tabla ".xlsx export" y vuelve con una vista previa: [[topic:xlsx_sync]].
6. Las filas también se pueden limitar por fase (filtro "Fase": todas, construido en una fase, tabla de demolición): [[topic:phases]].

## keys
- `Ctrl+Alt+5` - interfaz "Modelo + tabla"

## tips
- Cada tabla indica su alcance: todo el edificio (por defecto), un nivel o varios. «Alcance» sobre la tabla lo elige; una tabla seleccionada en un plano ofrece la misma opción, y los archivos XLSX, CSV y PDF lo indican. Una tabla colocada antes conserva los niveles que mostraba.
- Las mediciones provienen de la geometría real: se tienen en cuenta capas, huecos y cortes.
- Las columnas de muros incluyen longitud, altura, espesor, área en planta y área lateral.
- ¿Necesitas condiciones ("puertas de más de 900")? Usa una consulta: [[topic:query_bulk]].
