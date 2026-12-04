# Hojas y ventanas gráficas
@tags hoja, ventana gráfica, cajetín, papel, A1, sheet, viewport, titleblock, paper
@context view.sheet view.place view.sheet_set view.sheets_for_levels view:sheet
@commands view.sheet view.place view.sheet_set view.sheets_for_levels
@see printing sections_elevations schedules

Una hoja es una página de dibujo de tamaño estándar (A0-A4, ANSI A-E) en la que se colocan vistas: plantas de nivel, secciones, alzados y tablas de planificación. Cada colocación es una ventana gráfica con su propia escala.

## steps
1. Crea una hoja: `SS` ([[cmd:view.sheet]]): la ventana "Nueva hoja": número, nombre, papel y orientación, cajetín (ISO 7200 o GOST R 21.101).
2. Coloca una vista: `PV` ([[cmd:view.place]]) o el botón "Colocar vista": elige una planta de nivel, una sección, un alzado o una tabla de planificación y haz clic en la posición sobre la hoja.
3. Selecciona la ventana gráfica: define su escala ("Ajustar" elige una), arrástrala, define el título de la vista, restablece el recorte.
4. Hojas para todos los niveles a la vez: [[cmd:view.sheets_for_levels]]; agrupa hojas para una emisión: [[cmd:view.sheet_set]].
5. Rellena los campos del cajetín y las revisiones en "Propiedades de la hoja".
6. Imprimir o exportar: [[topic:printing]].

## keys
- `SS` - nueva hoja, `PV` - colocar vista
- `Del` - quitar una ventana gráfica de la hoja (la vista permanece en el proyecto)

## tips
- Una vista colocada en una hoja permanece en el navegador de proyecto: las ediciones del modelo se ven de inmediato en la hoja.
- La escala de la vista controla los grosores de línea y la altura del texto: en la hoja conservan su tamaño real sobre el papel.
- Las tablas de planificación también se colocan con `PV`.
- "Colocar lista de hojas" añade una tabla de las hojas del proyecto que se actualiza sola. La ventana de colocación también ofrece leyendas de materiales, de tipos de muro y de líneas.
- Una tabla de planificación larga se divide en columnas con un encabezado repetido; la barra sobre la tabla seleccionada define la altura de columna y el espacio entre ellas.
- Haz doble clic en una celda del cajetín para definir su valor en esta hoja. Los valores comunes a todas las hojas provienen de [[cmd:mgr.project_info]].
- El texto largo de una tabla de planificación se ajusta dentro de su columna. Una tabla de planificación se divide en columnas dentro del marco. Si aun así las filas no caben, la hoja indica cuántas no se muestran, y la barra de herramientas y el informe de impresión lo advierten.
- Las marcas de sección en las plantas muestran el número de vista y el número de hoja y se actualizan al renumerar las hojas.
