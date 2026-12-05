# Huecos y patinillos
@tags hueco, patinillo, abertura, corte, vacío, opening, shaft, hole, cut, void
@context arch.shaft arch.opening str.slab_opening
@commands arch.shaft arch.opening str.slab_opening arch.roof_opening arch.ceiling_opening arch.dormer
@see floors roofs ceilings doors_windows

Un hueco corta una abertura en un elemento anfitrión; un patinillo es un hueco vertical que corta todas las losas, cubiertas y techos que atraviesa.

## steps
1. Hueco en muro: `OP` ([[cmd:arch.opening]]). Una puerta o una ventana corta su propio hueco ([[topic:doors_windows]]).
2. Hueco en losa: `SO` ([[cmd:str.slab_opening]]): dibuja el contorno en planta.
3. Patinillo: `SH` ([[cmd:arch.shaft]]): haz clic en los puntos del contorno, `Enter` termina.
4. Huecos en cubierta y en techo: [[cmd:arch.roof_opening]] y [[cmd:arch.ceiling_opening]]; una buhardilla: [[cmd:arch.dormer]].
5. El contorno del hueco se edita con los tiradores.
6. El resultado se muestra en planta, sección y 3D.

## keys
- `SO` - hueco en losa
- `SH` - patinillo
- `Enter` - terminar el contorno, `Esc` - salir

## tips
- Un patinillo corta todas las losas, cubiertas y techos que cruza: no hace falta editar cada uno.
- Para quitar un hueco, elimina su elemento; el anfitrión se restaura completo.
