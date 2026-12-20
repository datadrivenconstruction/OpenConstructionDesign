# La interfaz del editor
@tags interfaz, cinta, navegador de proyecto, propiedades, pestañas, paneles, disposición, interface, ribbon, project browser, properties, tabs, panels, layout
@context app.help panel.browser panel.properties view.tabs view.tile view.maximize view.close view.next view.goto view.sync_sel mgr.settings panel.ribbon panel.status field.property
@commands app.help panel.browser panel.properties panel.issues view.goto view.next view.close view.tabs view.tile view.sync_sel view.section_here mgr.settings
@see getting_started workspaces shortcuts command_palette

La ventana del editor tiene una barra de título (el nombre del proyecto abre el menú Archivo, `Alt+F`), una cinta de comandos con un campo de búsqueda (`Ctrl+K`), un navegador de proyecto, un lienzo con vistas (planta, 3D, sección, hoja), un panel de propiedades y una barra de estado. El conjunto de paneles depende de la interfaz elegida ([[topic:workspaces]]); cualquier comando se encuentra mediante la paleta [[cmd:app.palette]].

Las vistas se abren en pestañas sobre el lienzo. [[cmd:view.goto]] lista todas las vistas del proyecto (plantas, 3D, secciones, alzados, vistas de dibujo, hojas): escribe parte de un nombre y `Enter` abre la resaltada. [[cmd:view.next]] recorre las pestañas abiertas y vuelve a la planta, [[cmd:view.close]] cierra la pestaña de sección o alzado abierta. [[cmd:view.tabs]] mantiene arriba la barra de pestañas con las pestañas de planta y 3D incluso cuando no hay ninguna sección abierta. [[cmd:view.tile]] (`WT`) muestra la planta junto al 3D, o junto a la sección abierta; con [[cmd:view.sync_sel]] activado, una selección hecha en una de ellas se muestra en la otra, y una selección hecha en el navegador, en una tabla o en la paleta, en ambas. [[cmd:view.section_here]] crea una sección por el punto de vista actual a través de todo el modelo y la abre: desde el centro de la planta mirando al norte, a lo largo de la cámara 3D o a través de la sección abierta; `Ctrl+Z` la elimina. En la interfaz "Modelo + tabla" la tabla de planificación está junto al modelo y la selección se comparte con la planta.

**Plegar la interfaz:** `Ctrl+B` pliega o muestra el navegador de proyecto, `Ctrl+Alt+B` las propiedades, `Ctrl+Alt+I` el panel de comprobaciones. Un panel plegado deja una banda fina con su nombre: haz clic en ella o deja el puntero encima para abrir de nuevo el panel; un doble clic en el borde de un panel lo pliega. `Ctrl+F1` alterna la cinta entre completa, solo pestañas y oculta; `Ctrl+Alt+O` y `Ctrl+Alt+U` muestran u ocultan la barra de opciones y la barra de estado. `Ctrl+Shift+F1` deja en pantalla solo la vista del modelo; `Esc` o las mismas teclas devuelven la interfaz. `F11` maximiza la ventana. Los mismos comandos están en la pestaña Vista.

## steps
1. El navegador de proyecto muestra el árbol de niveles, secciones, alzados, hojas y tablas de planificación. Un doble clic abre una vista en una pestaña.
   En la fila de una vista o nivel, `Enter` la abre, `F2` la renombra y `Del` la elimina (un paso de deshacer); los mismos comandos están en el menú contextual de la fila y en la paleta.
2. En la cinta elige una pestaña ("Arquitectura", "Estructura", "Formas", "Datos", ...) y una herramienta. Al seleccionar un elemento aparece la pestaña "Modificar | categoría".
3. El panel de propiedades muestra los parámetros y el tipo de la selección.
4. La barra de estado muestra la indicación de la herramienta activa (pasos y teclas); los números escritos aparecen junto al cursor.
5. La barra de estado también muestra el estado del autoguardado y el contador de advertencias.
6. ¿Necesitas otro conjunto de paneles? Cambia la interfaz, consulta [[topic:workspaces]].

## keys
- `F1` - ayuda de la herramienta activa o de la selección
- `Ctrl+K` - paleta de comandos
- `Ctrl+,` - configuración

## tips
- ¿No recuerdas dónde está un comando? Pulsa `Ctrl+K` y escribe cualquier palabra de su nombre.
- Los ajustes de idioma, tema y densidad están en [[cmd:mgr.settings]] (`Ctrl+,`).
- Pasa el cursor o da el foco a una herramienta, panel o campo y pulsa `F1` para abrir su ayuda; el botón `?` del encabezado de un panel hace lo mismo. La densidad de la interfaz (compacta, normal, cómoda, táctil) se elige en los ajustes y el recorrido por la interfaz se inicia desde la ventana de ayuda.
