# Muros
@tags muro, muros, espesor, tipo de muro, wall, walls, thickness, wall type
@context arch.wall str.wall sel:wall
@commands arch.wall str.wall arch.wall_room arch.wall_pick mod.wall_edit ctx.wall.profile
@see wall_layers wall_joins wall_profile doors_windows

Un muro es un elemento de varias capas con un eje, una altura y un tipo. Se dibuja como una cadena de segmentos (rectos y en arco); las uniones en esquina, las intersecciones y los huecos se construyen automáticamente.

## steps
1. Escribe `WA` ([[cmd:arch.wall]]); para un muro portante usa `SW` ([[cmd:str.wall]]).
2. En el panel de opciones elige el tipo, el nivel y la altura.
3. Haz clic en puntos o escribe una longitud: `3500`, `3.5m`, `12'6"`; un desplazamiento relativo desde el último punto es `@dx;dy`. El ángulo no se escribe: el puntero se ajusta a múltiplos de 45 grados.
4. `A` alterna entre un segmento recto y un arco. `Tab` recorre los ajustes bajo el cursor.
5. `C` cierra el contorno, `Enter` termina la cadena, `Esc` sale del comando.
6. Selecciona un muro: aparecen de inmediato los tiradores de extremo y de arco y las cotas temporales; las capas y las uniones se editan en [[topic:wall_layers]] y [[topic:wall_joins]].

## keys
- `WA` - muro, `SW` - muro portante, `WR` - muro por contorno de habitación
- `A` - arco / recto, `Tab` - siguiente ajuste
- `C` - cerrar, `Enter` - terminar, `Esc` - salir
- `WL` - muro por línea ([[cmd:arch.wall_pick]]): haz clic en una línea del dibujo; `F` eje / cara sobre la línea, `Tab` la cadena conectada
- `Backspace` - borrar el dígito escrito

## tips
- El tipo, el nivel y la altura del muro se definen en la barra de opciones (`H` es la altura de los muros nuevos).
- Vincula la parte superior y la base a un nivel, una cubierta o una losa: [[cmd:e3d.attach_top]], [[cmd:e3d.attach_base]] ([[topic:wall_profile]]).
- Coloca las puertas y ventanas después de los muros: los huecos se cortan automáticamente ([[topic:doors_windows]]).
