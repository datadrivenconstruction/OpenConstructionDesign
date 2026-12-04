# Uniones de muros (L, T, X)
@tags uniones, esquinas, unir, intersección, inglete, a tope, joints, corners, join, intersection, miter, butt
@context mod.join
@commands mod.join mod.wall_edit mod.cut_geom
@see walls wall_layers wall_profile

Donde se encuentran los muros, el editor construye la unión por sí mismo: esquina (L), en T y en cruz (X), incluidos nodos de tres o más muros. Las capas continúan según su prioridad, y los huecos y cortes se recalculan.

## steps
1. Dibuja los muros de modo que sus extremos se toquen: la unión se crea automáticamente.
2. Para cambiar la variante de unión, selecciona el muro y ejecuta [[cmd:mod.wall_edit]]: aparece una insignia en cada nodo.
3. Haz clic en la insignia para recorrer las uniones: a tope, inglete, a escuadra. `Shift`+clic permite o prohíbe la unión en ese nodo (la insignia muestra una cruz).
4. El mismo panel edita capas, estructura vertical y huecos: [[topic:wall_layers]].
5. Unir o separar elementos manualmente: `JN` ([[cmd:mod.join]]).
6. La limpieza de capas sigue la prioridad: el muro con la capa "más fuerte" atraviesa a los demás.

## keys
- Clic en la insignia - siguiente variante de unión, `Shift`+clic - permitir / prohibir

## tips
- Cada cambio de variante es un paso de deshacer independiente.
- Un nodo de tres o más muros se construye a partir de los cuerpos reales de las capas, no de los ejes.
