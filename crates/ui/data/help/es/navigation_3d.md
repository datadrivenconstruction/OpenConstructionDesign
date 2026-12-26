# Navegación en 3D
@tags 3D, órbita, cámara, girar, desplazar, zoom, orbit, camera, rotate, pan
@commands view.3d view.zoom_fit view.zoom_sel view.section_box view.style
@see views_3d section_box big_files

En la vista 3D la cámara orbita alrededor de un punto de interés. La cámara nunca afecta al modelo; la selección y el resaltado funcionan como en planta.

## steps
1. Abre el 3D: `Ctrl+3` ([[cmd:view.3d]]).
2. Orbitar: mantenga `Shift` y arrastre con el botón central. El botón izquierdo selecciona, traza un marco y mueve elementos. La vista gira alrededor del centro de la selección; sin selección, alrededor del centro del modelo visible. La opción [[cmd:view.orbit_center]] cambia al punto bajo el cursor.
3. Desplazar: arrastre con el botón central. Sin botón central mantenga `Space` y arrastre (`Space` + `Shift` orbita).
4. Zoom: rueda; se acerca hacia el punto bajo el cursor. `Ctrl` con el botón central hace zoom continuo: hacia arriba acerca.
5. Encajar el modelo: pulsa `F` sobre la vista o haz doble clic con el botón central; también [[cmd:view.zoom_fit]]. Con una selección, `F` la muestra entera; el doble clic muestra siempre todo el modelo visible.
6. Zoom a la selección: [[cmd:view.zoom_sel_3d]]; vista inicial: [[cmd:view.home_3d]]; perspectiva u ortogonal: [[cmd:view.projection]]; recorrer y volar: [[cmd:view.walk]] (`WASD`, ratón para mirar, `Esc` para salir).
7. Para mirar el interior, limita el modelo con un [[topic:section_box]] o aísla una parte ([[topic:visibility]]).

## keys
- Botón izquierdo - seleccionar, marco, mover
- Arrastrar con el central - desplazar
- `Shift` + central o `Space` + `Shift` + arrastrar - orbitar
- Rueda - zoom hacia el cursor
- `Ctrl` + arrastrar con el central - zoom
- `F` - encajar zoom
- `Ctrl+3` - vista 3D

## tips
- En los ajustes del ratón hay también un esquema de juego (el botón derecho orbita, `WASD` mueve) y el antiguo (el izquierdo orbita).
- Al hacer clic en un elemento en 3D se selecciona; los tiradores (extremos de muro, altura, niveles) se pueden arrastrar directamente en 3D.
- Para modelos pesados consulta [[topic:big_files]].
