# Primeros pasos
@tags inicio, tutorial, ejemplo, principiante, primeros pasos, start, sample, beginner, getting started, onboarding
@context help.tutorial help.sample help.whats_new
@commands help.tutorial help.sample help.whats_new app.help app.palette
@see interface walls doors_windows schedules export

La forma más rápida de empezar es el tutorial interactivo "Primeros pasos" ([[cmd:help.tutorial]]): seis lecciones breves: interfaz, muros, puertas y ventanas, muro por contorno de habitación con deshacer, niveles y una cubierta, cotas y vistas. Para ver primero un modelo terminado, abre la casa de ejemplo de dos plantas ([[cmd:help.sample]]).

La ayuda siempre está a mano: `F1` abre el tema de la herramienta activa, del elemento seleccionado o de la vista actual.

## steps
1. Inicia [[cmd:help.tutorial]] y sigue las indicaciones: los pasos se comprueban automáticamente.
2. Dibuja muros: escribe `WA` ([[cmd:arch.wall]]), haz clic en los puntos, `Enter` termina la cadena, `Esc` sale del comando. Detalles: [[topic:walls]].
3. Coloca una puerta y una ventana: `DO` y `WN`, sitúa el cursor sobre un muro y haz clic ([[topic:doors_windows]]).
4. Añade un nivel, una losa, habitaciones y una cubierta: [[topic:levels]], [[topic:floors]], [[topic:rooms_areas]], [[topic:roofs]].
5. Abre el 3D (`Ctrl+3`) y una sección ([[topic:views_3d]], [[topic:sections_elevations]]).
6. Mira la tabla de planificación en la interfaz "Modelo + tabla" (`Ctrl+Alt+5`): [[topic:schedules]]; intercambio de archivos: [[topic:export]].
7. ¿Te has equivocado? `Ctrl+Z`. Toda acción se puede deshacer, consulta [[topic:undo_history]].

## keys
- `F1` - ayuda contextual
- `Ctrl+K` - paleta: escribe cualquier palabra del nombre de un comando
- `Esc` - retroceder un paso o salir del comando
- `Ctrl+Z` / `Ctrl+Y` - deshacer y rehacer

## tips
- Los comandos se invocan con dos letras latinas escritas seguidas en 0,8 s (`WA`, `DO`); en otras distribuciones de teclado funcionan las mismas teclas físicas.
- La casa de ejemplo es un buen lugar para estudiar la tabla de planificación y las consultas: tiene todas las categorías de elementos.
- Qué ha cambiado en esta versión: [[cmd:help.whats_new]].
