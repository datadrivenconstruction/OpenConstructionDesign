# Detección de interferencias
@tags interferencias, colisión, conflicto, informe, clash, interference, collision, report
@context data.clash data.clash_report data.coordination
@commands data.clash data.clash_report data.coordination mod.isolate view.section_box
@see mep structure checks_compare

La detección de interferencias encuentra intersecciones entre dos conjuntos de elementos (p. ej., conductos y vigas) sobre la geometría real y genera un informe.

## steps
1. Ejecuta `CH` ([[cmd:data.clash]]).
2. Define los conjuntos A y B: categorías (conductos, tuberías, bandejas portacables, canalizaciones, muros, losas, columnas, vigas), un nivel o todos los niveles, o solo la selección. Elige el modo, "Duro" o "Holgura", y establece una tolerancia en mm.
3. Pulsa "Comprobar". Los pares encontrados se listan con estado, elementos, nivel, volumen y ubicación; "Mostrar" resalta un par en las vistas.
4. "Mostrar" aísla el par; "Restablecer aislamiento" devuelve la vista a su estado anterior. Un cuadro de sección (`BX`) también ayuda a inspeccionar el lugar.
5. Asigna un estado al par (nuevo, activo, revisado, resuelto, aprobado) y un comentario, o aplica una corrección: desviar por arriba, desviar por abajo, manguito / hueco (un solo `Ctrl+Z` lo deshace). Después "Volver a comprobar".
6. Exporta el resultado: [[cmd:data.clash_report]]: XLSX o HTML.

## keys
- `CH` - interferencias

## tips
- Empieza con pares acotados (tuberías frente a losas), no con todo el modelo: es más rápido y claro.
- Las advertencias de importación y las interferencias son cosas distintas: consulta [[topic:warnings]].
- El informe es práctico para adjuntarlo a las notas de emisión; la línea de resumen muestra los pares nuevos, existentes y resueltos.
