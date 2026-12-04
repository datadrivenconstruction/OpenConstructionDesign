# Contorno y forma de la losa
@tags contorno, pendiente, forma de la losa, croquis, subelementos, outline, slope, floor shape, sketch, sub-elements
@context ctx.floor.shape ctx.floor.sketch
@commands ctx.floor.shape ctx.floor.sketch arch.floor
@see floors roofs openings_shafts

Una losa admite dos tipos de edición: contorno (croquis del límite) y forma (cotas de vértices y bordes individuales: así se crean pendientes y desagües).

## steps
1. Selecciona la losa.
2. [[cmd:ctx.floor.sketch]] ("Editar límite") edita el límite: vértices, arcos, elipse y spline; los agujeros son bucles interiores.
3. [[cmd:ctx.floor.shape]] ("Modificar subelementos") muestra tiradores en vértices y bordes.
4. Arrastra un tirador o escribe una cota: se mide desde el nivel de la losa (`+50`, `-20`).
5. Para una pendiente plana, eleva dos vértices de un lado; para un desagüe, baja un vértice interior.
6. Termina con `Enter`; `Esc` cancela la edición en curso.

## keys
- `Enter` - aplicar
- `Esc` - cancelar la edición sin terminar
- `Tab` - siguiente vértice o borde
- `Ctrl+Z` - deshacer

## tips
- La forma se calcula sobre sólidos reales: la pendiente se ve en las secciones, las mediciones y el IFC.
- Si un lado del croquis no se cierra, el editor lo resalta en rojo y explica el motivo.
- Los huecos basados en croquis están en [[topic:openings_shafts]].
