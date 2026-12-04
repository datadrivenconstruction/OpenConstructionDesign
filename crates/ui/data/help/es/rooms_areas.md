# Habitaciones, separadores, zonas
@tags habitación, área, zona, separador, superficie, room, area, zone, separator, floor area
@context arch.room arch.wall_room arch.room_sep arch.zone sel:room
@commands arch.room arch.wall_room arch.room_sep arch.zone ann.tag_all
@see tags_text schedules ceilings

Una habitación se define por un bucle cerrado de muros y separadores y contiene área, perímetro, volumen y nombre. El área se recalcula con cada cambio de muro.

## steps
1. Escribe `RM` ([[cmd:arch.room]]) o `WR` ([[cmd:arch.wall_room]]): ambos dibujan una habitación como un rectángulo de cuatro muros: haz clic en dos esquinas opuestas o escribe las dimensiones.
2. Separador para una planta abierta: `RS` ([[cmd:arch.room_sep]]).
3. Cualquier bucle cerrado de muros también se puede dibujar con la herramienta de muros: `WA`, `C` cierra el contorno ([[topic:walls]]).
4. Zona que agrupa habitaciones para cálculos: `ZN` ([[cmd:arch.zone]]).
5. Etiqueta todas las habitaciones con `TA` ([[cmd:ann.tag_all]]); el nombre y el número se definen en las propiedades.
6. Las áreas se listan en la tabla de planificación ([[topic:schedules]]).

## keys
- `RM` / `WR` - habitación como rectángulo de muros
- `TA` - etiquetar todo

## tips
- Una habitación sigue a sus muros: mueve un muro y el área se actualiza.
- Al importar IFC, las habitaciones provienen de los espacios; las no cerradas reciben separadores.
