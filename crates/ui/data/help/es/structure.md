# Elementos estructurales
@tags zapata, zapata corrida, losa de cimentación, arriostramiento, armadura, sistema de vigas, estructura, footing, strip footing, raft, brace, rebar, beam system, structure
@context str.footing str.strip_footing str.raft str.brace str.beam_system str.rebar str.analytical
@commands str.footing str.strip_footing str.raft str.brace str.beam_system str.rebar str.analytical str.wall str.slab
@see columns_beams grids floors

La pestaña "Estructura" reúne los elementos portantes: muros y losas, columnas y vigas, cimentaciones, arriostramientos, armaduras y el modelo analítico.

## steps
1. Disponibles ahora: muro portante `SW` ([[cmd:str.wall]]), columna y viga ([[topic:columns_beams]]), rejillas de ejes ([[topic:grids]]), hueco en losa `SO` ([[topic:openings_shafts]]).
2. Zapata de columna `FT` ([[cmd:str.footing]]): haz clic en una columna o en un punto, `Space` gira; zapata corrida `SF` ([[cmd:str.strip_footing]]) a lo largo de un muro o por dos puntos; losa de cimentación `FR` ([[cmd:str.raft]]) por contorno. Bajo todas las columnas a la vez: [[cmd:str.footing_all]].
3. Sistema de vigas `BS` ([[cmd:str.beam_system]]) por contorno, `Space` define la dirección de las vigas; arriostramiento `BR` ([[cmd:str.brace]]) y cercha ([[cmd:str.truss]]) por dos puntos. Una malla diagonal, una cáscara reticulada o una red de cables ([[cmd:str.gridshell]]) toma dos esquinas en planta: una cúpula sobre el círculo inscrito, una bóveda de cañón a lo largo del lado largo, una silla de montar o una malla plana; las opciones definen la flecha, las divisiones, el patrón y las secciones.
4. Armadura `RB` ([[cmd:str.rebar]]): selecciona columnas, vigas, muros, losas o zapatas (en planta o 3D) y elige barras longitudinales (inferior, superior, laterales, esquinas, perímetro; rectas, en L o en U, ganchos 90/135/180°), estribos (cantidad fija, separación máxima, separación, zonas extremas más densas) o una malla de dos capas (separación y dirección por cara); la pestaña Recubrimiento define el recubrimiento por cara. Las barras siguen cada edición del anfitrión y se recortan a él. La tabla de despiece ([[cmd:str.rebar_schedule]]) lista marcas con longitud incluidos los ganchos y peso, exporta CSV y es también una pestaña de tabla de planificación; [[cmd:str.rebar_delete]] elimina los conjuntos de barras seleccionados o todas las barras de los anfitriones seleccionados. [[cmd:str.rebar_host]] (o "Otro anfitrión…" en las propiedades) mueve o copia los conjuntos seleccionados: elige el nuevo anfitrión, `Enter` mueve, `Ctrl+Enter` copia. Las barras toman el recubrimiento del nuevo anfitrión; un anfitrión demasiado pequeño lo rechaza e indica el motivo.
5. El modelo analítico `AN` ([[cmd:str.analytical]]) se deriva de columnas, vigas, arriostramientos, muros y losas estructurales: los nodos a menos de 5 cm se fusionan, los miembros se dividen en los nodos, las zapatas dan apoyos. La ventana lista los problemas (extremos libres, nodos cercanos, miembros cortos, partes sin apoyo), define liberaciones de extremo empotradas/articuladas y desfases de extremo para el elemento seleccionado y exporta JSON ([[cmd:str.analytical_export]]). La exportación IFC escribe las barras y el modelo de análisis estructural.

## keys
- `SW` - muro portante, `SO` - hueco en losa
- `Tab` - ajuste, `Esc` - salir

## tips
- Columnas y vigas: [[topic:columns_beams]]; la rejilla de ejes es la base del ajuste: [[topic:grids]].
- Los elementos portantes participan en la detección de interferencias ([[topic:clash]]).
