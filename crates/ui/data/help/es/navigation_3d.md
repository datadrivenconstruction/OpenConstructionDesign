# Navegación en 3D
@tags 3D, órbita, cámara, girar, desplazar, zoom, orbit, camera, rotate, pan
@commands view.3d view.zoom_fit view.zoom_sel view.section_box view.style
@see views_3d section_box big_files

En la vista 3D la cámara orbita alrededor de un punto de interés. La cámara nunca afecta al modelo; la selección y el resaltado funcionan como en planta.

## steps
1. Abre el 3D: `Ctrl+3` ([[cmd:view.3d]]).
2. Órbita: arrastra con el botón izquierdo del ratón.
3. Desplazamiento: arrastra con el botón central, o con el botón izquierdo manteniendo `Shift`.
4. Zoom: rueda; se acerca hacia el punto bajo el cursor.
5. Encajar el modelo: pulsa `F` sobre la vista o haz doble clic con el botón central; también [[cmd:view.zoom_fit]].
6. Zoom a la selección: [[cmd:view.zoom_sel_3d]]; vista inicial: [[cmd:view.home_3d]]; perspectiva u ortogonal: [[cmd:view.projection]]; recorrer y volar: [[cmd:view.walk]] (`WASD`, ratón para mirar, `Esc` para salir).
7. Para mirar el interior, limita el modelo con un [[topic:section_box]] o aísla una parte ([[topic:visibility]]).

## keys
- Arrastrar con el botón izquierdo - órbita
- Arrastrar con el botón central o `Shift` + botón izquierdo - desplazar
- Rueda - zoom hacia el cursor
- `F` - encajar zoom
- `Ctrl+3` - vista 3D

## tips
- Al hacer clic en un elemento en 3D se selecciona; los tiradores (extremos de muro, altura, niveles) se pueden arrastrar directamente en 3D.
- Para modelos pesados consulta [[topic:big_files]].
