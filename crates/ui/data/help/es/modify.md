# Modificar: mover, copiar, girar y más
@tags modificar, mover, copiar, girar, simetría, matriz, alinear, desfase, recortar, modify, move, copy, rotate, mirror, array, align, offset, trim
@context mod.move mod.copy mod.rotate mod.scale mod.mirror mod.mirror_draw mod.array mod.offset mod.trim mod.split mod.align mod.extend mod.match mod.delete mod.cut_geom
@commands mod.move mod.copy mod.rotate mod.scale mod.mirror mod.mirror_draw mod.array mod.offset mod.trim mod.split mod.align mod.extend mod.match mod.delete
@see selection snaps undo_history clipboard

Los comandos de modificación actúan sobre la selección actual: selecciona primero los elementos y luego ejecuta el comando. Las uniones, los huecos y las cotas se recalculan automáticamente, y el resultado es una sola entrada del historial.

## steps
1. Ejecuta un comando; él mismo pide la selección ("selecciona elementos, `Enter` - hecho"), o usa los elementos seleccionados de antemano ([[topic:selection]]).
2. Comandos: [[cmd:mod.move]] (`MV`), [[cmd:mod.copy]] (`CO`), [[cmd:mod.rotate]] (`RO`), [[cmd:mod.mirror]] (`MM`), [[cmd:mod.array]] (`AR`).
3. Elige el punto base y el segundo punto, o escribe un número: distancia (mover), ángulo (girar), cantidad (matriz). La barra de opciones tiene "Copiar", "Restringir", "Múltiple", "Cantidad", "Hasta el último", "Radial".
4. Muros: [[cmd:mod.align]] (`AL`, elige la línea de referencia y luego el muro), [[cmd:mod.offset]] (`OF`, haz clic en el lado, escribe una distancia), [[cmd:mod.trim]] (`TR`, recortar a la esquina), [[cmd:mod.extend]] (`EX`, elige el límite y luego los muros), [[cmd:mod.split]] (`SL`, haz clic en un punto o escribe la distancia desde el extremo).
5. Confirma con `Enter` o con un clic. Simetría por un eje dibujado: [[cmd:mod.mirror_draw]] (`DM`); el original se conserva con la opción "Copiar".
6. Eliminar la selección: [[cmd:mod.delete]] (`DE`, `Del`).

## keys
- `MV` `CO` `RO` `MM` `DM` - mover, copiar, girar, simetría (elegir eje / dibujar eje)
- `AR` - matriz, `OF` - desfase, `AL` - alinear
- `TR` / `EX` / `SL` - recortar, extender, dividir
- `Space` - al girar: elegir un nuevo centro
- `Del` - eliminar

## tips
- Los elementos seleccionados también se pueden mover con sus tiradores sin ningún comando.
- Los ajustes (`Tab`) funcionan en todos los comandos de modificación: [[topic:snaps]].
