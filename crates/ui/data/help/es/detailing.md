# Detalle 2D
@tags detalle, sombreado, región rellena, nube de revisión, leyenda, línea de detalle, detail, hatch, filled region, revision cloud, legend, detail line
@context ann.detail ann.region ann.detail_line ann.cloud ann.legend
@commands ann.detail ann.region ann.detail_line ann.cloud ann.legend
@see tags_text dimensions sheets

Los elementos 2D existen en una sola vista y no forman parte del modelo: detalles, líneas, regiones rellenas, nubes de revisión y leyendas.

## steps
1. Línea de detalle: `DL` ([[cmd:ann.detail_line]]): segmentos sobre la vista.
2. Sombreado y relleno: `FG` ([[cmd:ann.region]]): dibuja un contorno cerrado y elige un patrón.
3. Detalle de la biblioteca: `DC` ([[cmd:ann.detail]]): inserta un detalle ya preparado.
4. Nube de revisión: `RC` ([[cmd:ann.cloud]]): rodea la zona modificada.
5. Leyenda: `LG` ([[cmd:ann.legend]]): una clave de símbolos para una hoja.
6. Coloca la vista en una hoja ([[topic:sheets]]): los elementos 2D van a la impresión.

## keys
- `DL` `FG` `DC` `RC` `LG`
- `Enter` - terminar el contorno
- `C` - cerrar la línea
- `Backspace` - quitar el último punto
- `Esc` - salir

## tips
- Los elementos 2D pertenecen a la vista, no al modelo: no aparecen en otras plantas.
- Coloca las nubes justo antes de emitir las hojas con cambios.
- Las líneas y regiones se eliminan con la selección normal y `Del`.
