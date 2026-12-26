# Navegación en la planta
@tags planta, desplazar, zoom, navegación, encajar, plan, pan, navigation, fit
@context view.plan view.zoom_fit view.zoom_sel view.plan_here view:plan
@commands view.plan view.zoom_in view.zoom_out view.zoom_fit view.zoom_sel view.plan_here view.level_up view.level_down
@see navigation_3d levels snaps

La planta es la vista de dibujo principal. Muestra el nivel activo; desplazar y hacer zoom nunca modifica el modelo ni entra en el historial.

## steps
1. Zoom: gira la rueda; la vista se acerca respecto al cursor, no al centro. `Ctrl` + arrastrar con el botón central hace zoom continuo; un doble clic con él lo muestra todo. Teclas: `+` y `-` (si las mantienes pulsadas siguen). Mientras dibujas y escribes números, usa `Alt` + `+` y `Alt` + `-`.
2. Desplazamiento: mantén pulsado el botón central del ratón y arrastra.
3. Encaja todo el modelo con [[cmd:view.zoom_fit]] (`Ctrl+0` o `ZF`).
4. Una planta nueva para un nivel: [[cmd:view.plan]] (`PL`); vuelve a la planta desde el 3D o una sección con `Ctrl+1` ([[cmd:view.plan_here]]).
5. Cambia de nivel con `Ctrl+PageUp` / `Ctrl+PageDown` ([[topic:levels]]).

## keys
- Rueda - zoom hacia el cursor, botón central - desplazar
- `+` / `-` - acercar / alejar
- `Ctrl` + botón central - zoom
- `Ctrl+0` - encajar zoom
- `Ctrl+1` - planta aquí
- `Ctrl+PageUp` / `Ctrl+PageDown` - nivel superior / inferior

## tips
- Panel táctil del portátil: activa Panel táctil en los ajustes, junto a la navegación con el ratón. Dos dedos desplazan entonces la vista, el pellizco o `Ctrl` + dos dedos hace zoom, `Alt` + dos dedos gira la vista 3D.
- El paso de la rejilla de ajuste se adapta al zoom: acércate para dibujar con más precisión.
- Puedes hacer zoom y desplazarte mientras se ejecuta un comando: no se interrumpe.
- Muestra el nivel inferior como referencia subyacente ([[cmd:view.underlay]], `UL`) para alinear muros.
