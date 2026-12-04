# Operaciones booleanas con formas
@tags unión, restar, intersección, booleana, unir, cortar, union, subtract, intersect, boolean, join, cut
@context mass.union mass.subtract mass.intersect mass.join mass.unjoin mass.cut
@commands mass.union mass.subtract mass.intersect mass.join mass.unjoin mass.cut
@see masses mass_by_face

Las operaciones booleanas suman, restan e intersecan sólidos. El resultado sigue siendo editable: las formas de origen no desaparecen.

## steps
1. Ejecuta el comando y haz clic en las formas en 3D, una a una.
2. Unión: [[cmd:mass.union]]; resta: [[cmd:mass.subtract]] (primero la forma de la que se corta, luego la que se resta); intersección: [[cmd:mass.intersect]].
3. Para una unión de geometría persistente de dos elementos: [[cmd:mass.join]]; para deshacerla: [[cmd:mass.unjoin]].
4. Corta un elemento con otro sin fusionarlos: [[cmd:mass.cut]] (primero el elemento cortante, luego el que se corta).
5. Comprueba el resultado en 3D: las caras tras la operación reciben etiquetas.
6. Cada operación se deshace con un solo `Ctrl+Z`.

## keys
- `Ctrl+Z` - deshacer
- `Esc` - salir del comando

## tips
- Las formas de vacío (`mass.void`) son la misma resta, pero reversible y paramétrica: [[topic:masses]].
- Los resultados booleanos se validan: un sólido no válido no se crea y se muestra el motivo.
- Los elementos construidos sobre caras pasan a las nuevas caras tras la operación.
