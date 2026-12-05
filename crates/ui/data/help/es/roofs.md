# Cubiertas
@tags cubierta, tejado, pendiente, a dos aguas, buhardilla, extrusión, roof, pitch, gable, dormer, extrusion
@context arch.roof arch.roof_extrusion arch.dormer arch.roof_opening
@commands arch.roof arch.roof_extrusion arch.dormer arch.roof_opening mass.roof_by_face
@see wall_profile openings_shafts ceilings

Una cubierta se construye a partir de una huella (faldones con una pendiente dada y hastiales) o extruyendo un perfil a lo largo de un eje. Las buhardillas y los huecos de cubierta cortan la cubierta mediante un croquis.

## steps
1. Cubierta por huella: `RF` ([[cmd:arch.roof]]): haz clic en los puntos del contorno en planta; `Enter` o un clic en el primer punto termina.
2. Cada borde tiene un indicador "define la pendiente": `Space` lo alterna para el último borde (un borde de hastial no tiene pendiente). El ángulo de pendiente está en la barra de opciones.
3. Cubierta por extrusión: selecciona un muro recto y ejecuta `RX` ([[cmd:arch.roof_extrusion]]): se construye un perfil a dos aguas de 30 grados sobre el muro, con la profundidad del muro paralelo más lejano.
4. Buhardilla: [[cmd:arch.dormer]]: el contorno del hueco sobre el faldón.
5. Hueco de cubierta: [[cmd:arch.roof_opening]]: contorno por puntos.
6. Vincula la parte superior de los muros a la cubierta con "Vincular parte superior" ([[topic:wall_profile]]).
7. Forma de la cubierta seleccionada: [[cmd:arch.roof_gable]], [[cmd:arch.roof_hip]], [[cmd:arch.roof_mansard]]; unión: [[cmd:arch.roof_join]]; bordes: alero [[cmd:arch.fascia]], canalón [[cmd:arch.gutter]], lucernario [[cmd:arch.skylight]].

## keys
- `RF` - cubierta por huella, `RX` - por extrusión
- `Enter` - terminar el contorno
- `Space` - alternar "define la pendiente" en el último borde
- `Esc` - salir

## tips
- Una cubierta sobre una cara de masa: [[cmd:mass.roof_by_face]] ([[topic:mass_by_face]]).
- El ángulo de pendiente se define en la barra de opciones antes de terminar la cubierta.
