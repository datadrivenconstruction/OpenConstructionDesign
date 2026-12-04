# Elementos por cara de forma
@tags por cara, losas de masa, muro por cara, losa por cara, by face, mass floors, wall by face, slab by face
@context mass.wall_by_face mass.curtain_by_face mass.slab_by_face mass.roof_by_face mass.floors
@commands mass.wall_by_face mass.curtain_by_face mass.slab_by_face mass.roof_by_face mass.floors
@see masses walls floors roofs curtain_walls

A partir de una forma se obtienen elementos de edificio reales: muros y muros cortina en las caras verticales, losas en las horizontales, cubiertas en las superiores. La vinculación es por etiqueta de cara, de modo que los elementos siguen a la forma.

## steps
1. Ejecuta un comando y haz clic en una cara de una forma en 3D.
2. [[cmd:mass.floors]]: "Losas de masa": secciones de la forma en los niveles; las áreas de las losas se calculan al instante.
3. [[cmd:mass.wall_by_face]]: haz clic en una cara vertical; [[cmd:mass.curtain_by_face]] crea un muro cortina.
4. [[cmd:mass.slab_by_face]]: haz clic en una cara horizontal (una losa); [[cmd:mass.roof_by_face]]: haz clic en una cara superior o inclinada (una cubierta).
5. Modifica la forma (`Push/Pull`, desfase): los muros y las losas se reconstruyen.
6. Si una cara desaparece, el elemento permanece con una advertencia: vuélvelo a vincular.

## keys
- `Enter` - aplicar
- `Esc` - salir
- `Ctrl+Z` - deshacer, incluida la cascada de vinculación

## tips
- Cuando se elimina una forma, los elementos vinculados se gestionan en cascada; deshacer lo restaura todo.
- Las capas de muros y losas provienen del tipo elegido: [[topic:wall_layers]].
- Útil para opciones rápidas: cambia la masa sin volver a dibujar el edificio.
