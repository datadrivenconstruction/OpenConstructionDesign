# Interfaces y disposiciones de paneles
@tags interfaz, disposición, espacio de trabajo, paneles, interface, layout, workspace, panels
@context ui.layout.settings ui.layout.next ui.layout.prev ui.layout.set.1 ui.layout.set.2 ui.layout.set.3 ui.layout.set.4 ui.layout.set.5 view.ui ui.layout.back
@commands ui.layout.settings ui.layout.next ui.layout.prev ui.layout.set.1 ui.layout.set.2 ui.layout.set.3 ui.layout.set.4 ui.layout.set.5
@see interface shortcuts

Hay cinco interfaces predefinidas: "Cinta clásica", "Contextual", "Planta + 3D", "Enfoque" y "Modelo + tabla". Cambia entre ellas con una sola combinación de teclas según la tarea.

Los paneles se pliegan en bandas con `Ctrl+B` (navegador de proyecto), `Ctrl+Alt+B` (propiedades) y `Ctrl+Alt+I` (comprobaciones); `Ctrl+Shift+F1` oculta todo salvo la vista del modelo. En una ventana estrecha (menos de 1280 px) las propiedades se pliegan en una banda por sí solas y vuelven cuando hay espacio.

## steps
1. Pulsa `Ctrl+Alt+1`...`Ctrl+Alt+5` para elegir una interfaz ([[cmd:ui.layout.set.1]] - [[cmd:ui.layout.set.5]]).
2. Ciclo: `Ctrl+Alt+L` ([[cmd:ui.layout.next]]) hacia delante, `Ctrl+Alt+Shift+L` ([[cmd:ui.layout.prev]]) hacia atrás.
3. "Planta + 3D" es adecuada para dibujar con control del volumen; "Modelo + tabla", para los datos; "Enfoque" elimina todo lo superfluo.
4. Configuración de la interfaz: [[cmd:ui.layout.settings]]: densidad, paneles, cinta.
5. Se pueden abrir varias vistas en pestañas; la selección se comparte entre ellas.

## keys
- `Ctrl+Alt+1`...`5` - interfaces
- `Ctrl+Alt+L` / `Ctrl+Alt+Shift+L` - siguiente / anterior

## tips
- La selección se sincroniza entre las vistas en mosaico: mantén una planta, un 3D y una tabla una junto a otra.
- La interfaz elegida se recuerda entre inicios.
