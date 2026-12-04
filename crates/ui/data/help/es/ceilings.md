# Techos
@tags techo, falso techo, hueco, ceiling, suspended, opening
@context arch.ceiling arch.ceiling_opening
@commands arch.ceiling arch.ceiling_opening
@see rooms_areas floors openings_shafts

Un techo es un elemento plano de varias capas a una altura determinada sobre un nivel. Normalmente se construye a partir del contorno de una habitación.

## steps
1. Escribe `CG` ([[cmd:arch.ceiling]]).
2. Haz clic dentro de un bucle cerrado de muros (el contorno se detecta automáticamente; el bucle bajo el cursor se resalta) o dibuja un contorno por puntos; al hacer clic cerca del primer punto se cierra.
3. En la barra de opciones elige el tipo de techo y la altura sobre el nivel (2,7 m por defecto).
4. Un contorno dibujado a mano se termina con `Enter` (al menos 3 puntos).
5. Un hueco en un techo (escotilla, luminaria, patinillo): [[cmd:arch.ceiling_opening]]: dibuja el contorno.
6. Comprueba el techo en una sección: se muestra a su propia altura.

## keys
- `CG` - techo
- `Enter` - terminar; `Esc` - borrar los puntos introducidos, una segunda `Esc` - salir
- `Backspace` - quitar el último punto
- `Ctrl+Z` - deshacer

## tips
- Un patinillo corta automáticamente los techos que atraviesa ([[topic:openings_shafts]]).
- Cambia la altura del techo en las propiedades: selecciona varios y modifica el valor común de una vez.
