# Perfil del muro y vinculación de la parte superior
@tags perfil, parte superior del muro, vincular a cubierta, hastial, base del muro, profile, wall top, attach to roof, gable, wall base
@context ctx.wall.profile ctx.wall.attach ctx.wall.detach
@commands ctx.wall.profile ctx.wall.attach ctx.wall.detach mod.wall_edit
@see walls roofs floors levels

Un muro no tiene por qué ser rectangular: su parte superior se puede vincular a una cubierta, una losa o un nivel, y su contorno en alzado se puede editar a mano (hastiales, recortes, ranuras).

## steps
1. Selecciona un muro (o varios).
2. Para vincular la parte superior o la base, ejecuta [[cmd:ctx.wall.attach]] ("Vincular parte superior/base") y elige una cubierta, una losa o un nivel.
3. La parte superior ahora sigue la superficie elegida: cuando cambia la cubierta, el muro se reconstruye.
4. Desvincula con [[cmd:ctx.wall.detach]] ("Desvincular parte superior").
5. Un contorno libre: selecciona un muro y ejecuta [[cmd:ctx.wall.profile]] ("Editar perfil"). Parte de un rectángulo, un hastial o una pendiente, arrastra los puntos en la vista previa o escríbelos, añade o quita puntos y luego "Aplicar": un paso de deshacer. "Quitar perfil" devuelve el rectángulo.

## keys
- `Ctrl+Z` - deshacer

## tips
- La base de un muro se puede vincular a una losa y la parte superior, a la losa superior o a una cubierta.
- Los muros hastiales se obtienen al vincular la parte superior a una cubierta inclinada ([[topic:roofs]]).
