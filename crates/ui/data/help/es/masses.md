# Formas (masas)
@tags masa, forma, volumen, extrusión, empujar tirar, revolución, barrido, mass, form, volume, extrude, push pull, revolve, sweep
@context mass.extrude mass.revolve mass.sweep mass.blend mass.swept_blend mass.void mass.push_pull mass.fillet mass.chamfer mass.shell mass.offset mass.split_face mass.push_region mass.draft mass.paint sel:mass
@commands mass.extrude mass.revolve mass.sweep mass.blend mass.swept_blend mass.void mass.push_pull mass.fillet mass.chamfer mass.shell mass.offset mass.split_face mass.push_region mass.draft mass.paint
@see mass_booleans mass_by_face views_3d

La pestaña "Formas" sirve para el diseño conceptual de volúmenes. Una forma es un sólido con caras estables; después se construyen muros, losas, cubiertas y muros cortina sobre sus caras.

## steps
1. Ejecuta [[cmd:mass.extrude]] y haz clic en los puntos del contorno en planta; `Enter` cierra el contorno y luego escribe la altura. Otras vías: [[cmd:mass.revolve]] (centro, radio, altura), [[cmd:mass.sweep]] (trayectoria, tamaño de sección), [[cmd:mass.blend]], [[cmd:mass.swept_blend]].
2. Una forma de vacío [[cmd:mass.void]] corta volumen de los sólidos que interseca.
3. En 3D elige una cara; [[cmd:mass.push_pull]] la arrastra: arrastra con vista previa en vivo o escribe una distancia y pulsa `Enter`.
4. Elige dos caras adyacentes y escribe el radio para [[cmd:mass.fillet]] (redondeo) o el cateto para [[cmd:mass.chamfer]] (chaflán); vacía con [[cmd:mass.shell]] (caras abiertas o `Enter` para una cáscara cerrada, escribe el espesor); desplaza caras con [[cmd:mass.offset]].
5. Divide una cara por la mitad ([[cmd:mass.split_face]]) y píntala con el siguiente material ([[cmd:mass.paint]]).
   Dibuja un contorno directamente sobre una cara plana con [[cmd:mass.push_region]] (la cara es el plano de trabajo; haz clic en la primera esquina o doble clic en la última, escribe la altura) e inclina caras con [[cmd:mass.draft]] (escribe el ángulo; una cara horizontal define el plano neutro).
   Forma libre: [[cmd:mass.freeform]] extiende una superficie suave sobre dos esquinas en planta (escribe la elevación); elígela en 3D y escribe el tamaño de panel para [[cmd:mass.panelize]], el espesor de la cubierta para [[cmd:mass.surface_shell]] o el espesor de la cáscara para [[cmd:mass.thicken]].
6. Después: operaciones booleanas ([[topic:mass_booleans]]) y elementos por cara ([[topic:mass_by_face]]).

## keys
- `Push/Pull` en 3D: arrastra una cara o escribe una distancia
- `Enter` - aplicar, `Esc` - cancelar
- `Ctrl+Z` - deshacer, `Ctrl+3` - 3D

## tips
- Las caras llevan etiquetas estables: los elementos construidos sobre una cara la siguen cuando cambia la forma.
- Si una cara desaparece, el elemento queda "huérfano" con una advertencia en lugar de desaparecer.
- Para estimar volumen y área usa las tablas de planificación ([[topic:schedules]]).
