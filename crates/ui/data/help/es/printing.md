# Impresión y PDF
@tags imprimir, impresión, PDF, SVG, juego de hojas, trazar, print, sheet set, plot
@context view.print_sheets data.export_pdf
@commands view.print_sheets data.export_pdf view.sheet_set
@see sheets export

Las hojas se generan como archivos PDF vectoriales (y opcionalmente DXF): las líneas siguen siendo líneas, el texto sigue siendo texto y los grosores de línea siguen la configuración. También se pueden escribir archivos SVG. El editor no tiene salida a impresora: imprime el PDF.

## steps
1. Prepara las hojas ([[topic:sheets]]) y, si es necesario, un juego: [[cmd:view.sheet_set]].
2. Abre la ventana "Imprimir hojas": [[cmd:view.print_sheets]] o el botón "Imprimir..." de una hoja; elige el rango: hoja actual, todas, seleccionadas o un juego.
3. `XP` ([[cmd:data.export_pdf]]) abre la misma ventana.
4. Define el papel ("como en la hoja" o un tamaño, vertical / horizontal) y la salida: un PDF con una página por hoja o un PDF por hoja, opcionalmente también un DXF por hoja; define el nombre del archivo.
5. Inicia la salida; la ventana informa del número de hojas escritas.
6. Abre el resultado desde la carpeta y comprueba la primera hoja.

## keys
- `XP` - exportar PDF/SVG

## tips
- Un juego de hojas se puede imprimir cuantas veces haga falta: una emisión completa en una sola acción.
- Se admiten tamaños de papel A0-A4 y ANSI A-E.
- Para entregar el modelo (no los planos) usa [[topic:export]].
- La ventana de impresión muestra una vista previa de cada página a la derecha. Desmarca la casilla PDF para generar solo DXF.
- La impresión se ejecuta en segundo plano con una barra de progreso y un botón de detención. Una hoja que falla no detiene el juego: el informe indica cuál y el motivo. Antes de imprimir en una carpeta, la ventana lista los archivos que se reemplazarán y pide confirmación.
