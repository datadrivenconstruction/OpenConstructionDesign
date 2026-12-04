# Materiales y estilos de objeto
@tags material, estilos de objeto, color, sombreado, object styles, hatch
@context mgr.materials mgr.object_styles
@commands mgr.materials mgr.object_styles view.filters
@see wall_layers visibility

Un material define el color y el patrón de una capa; un estilo de objeto define las líneas y el relleno de una categoría en las vistas.

## steps
1. La lista de materiales del proyecto: [[cmd:mgr.materials]]. Los materiales se asignan mediante las capas de un tipo ([[topic:wall_layers]]).
2. Asigna un material a una capa de un tipo ([[topic:wall_layers]]).
3. Grosores de línea y colores por categoría: [[cmd:mgr.object_styles]].
4. Filtros de visibilidad: [[cmd:view.filters]].
5. Las caras de las formas reciben materiales con "Pintar" ([[cmd:mass.paint]]).
6. Comprueba el resultado en planta, sección y 3D: los sombreados dependen de la escala.

## keys
- `Ctrl+Z` - deshacer

## tips
- Un material, muchas capas: cámbialo en un solo lugar.
