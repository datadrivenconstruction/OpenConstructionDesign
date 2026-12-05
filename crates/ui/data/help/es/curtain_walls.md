# Muros cortina
@tags muro cortina, montante, panel, acristalamiento, fachada, curtain wall, mullion, glazing, facade
@context arch.curtain_wall sel:curtain mod.curtain_edit
@commands arch.curtain_wall mod.curtain_edit mass.curtain_by_face
@see walls doors_windows masses

Un muro cortina es una fachada acristalada formada por una retícula de segmentos con montantes (perfiles verticales y horizontales) y paneles (vidrio, opaco, puerta).

## steps
1. Escribe `CW` ([[cmd:arch.curtain_wall]]) y elige el inicio y el final, como en un muro normal.
2. La herramienta funciona como la de muros: cadenas de segmentos, `A` alterna un arco. La separación de la retícula (U y V) se define en las propiedades del muro cortina seleccionado.
3. Selecciona el muro cortina y abre [[cmd:mod.curtain_edit]]: edita la retícula por segmentos, añade y quita montantes.
4. Los montantes se pueden anclar para que no se recalculen cuando cambia el muro.
5. Cambia el tipo de panel de la celda seleccionada: vidrio, opaco, puerta.
6. Las uniones en esquina, la inclinación y los muros cortina curvos también están disponibles en el panel de edición.

## keys
- `CW` - muro cortina
- `Tab` - recorrer ajustes, `A` - arco / recto
- `Enter` - terminar, `Esc` - salir
- `Ctrl+Z` - deshacer

## tips
- Un muro cortina sobre una cara de masa: [[cmd:mass.curtain_by_face]] ([[topic:mass_by_face]]).
- Los montantes anclados no se mueven hasta que los liberes.
- Para obtener una puerta en un muro cortina, sustituye un panel por un panel de puerta.
