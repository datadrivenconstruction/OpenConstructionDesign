# Cuadro de sección
@tags cuadro de sección, recorte, cortar, interior, section box, clip, cut away, inside
@context view.section_box
@commands view.section_box view.section_plane view.section_face view.section_flip view.3d mod.isolate
@see views_3d big_files navigation_3d

Un cuadro de sección recorta la vista 3D a un volumen rectangular: solo es visible lo que queda dentro. Es la mejor manera de mirar dentro de un edificio y de aligerar una escena pesada.

## steps
1. Abre el 3D (`Ctrl+3`).
2. Pulsa `BX` ([[cmd:view.section_box]]): el comando es un interruptor; el cuadro envuelve el modelo con un margen de 0,3 m.
3. Arrastra las caras del cuadro (tiradores) para mover los planos de recorte.
4. Orbita la cámara para ver el corte desde el lado que necesites.
5. Al invocarlo de nuevo se desactiva el cuadro y vuelve el modelo completo.
6. Para mostrar una sola planta, mueve las caras superior e inferior a su nivel.
7. Cuadro alrededor de los elementos seleccionados: [[cmd:view.section_box_fit]]; relleno de corte en las caras: [[cmd:view.section_caps]]; vista 3D de un nivel: [[cmd:view.level_3d]].
8. Un solo plano de corte en lugar de la caja: [[cmd:view.section_plane]] para un plano según un eje, [[cmd:view.section_face]] y un clic para un plano sobre una cara (Esc cancela). Arrastre la flecha para moverlo, gire el plano de cara con el tirador, [[cmd:view.section_flip]] muestra el otro lado. Se quita en su panel; una vista guardada lo conserva.

## keys
- `BX` - cuadro de sección activado / desactivado
- `Ctrl+3` - 3D
- `F` - encajar

## tips
- El cuadro solo afecta a la visualización; el modelo no cambia y sigue completo en las tablas de planificación.
- En modelos grandes, limitar el volumen acelera mucho el dibujo ([[topic:big_files]]).
- El cuadro se puede combinar con el aislamiento ([[topic:visibility]]).
