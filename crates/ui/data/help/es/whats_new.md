# Novedades

## 2.1.6
- Asistente de IA: Elija en cada proyecto qué tipos de elementos pueden cambiar el asistente y los agentes. Un borrado grande lo confirma una persona, y un paso que deja muros superpuestos o un local abierto lo dice.
- Guardar y trabajar en equipo: El texto que aún está en un campo se conserva al guardar y cerrar, los borradores vuelven tras un fallo y, mientras un compañero tiene el archivo abierto, usted trabaja en una copia propia y lleva sus cambios al proyecto con una vista previa.
- Escaleras y rampas: Los peldaños y la altura libre se ven antes del último clic, los tiradores cambian el tamaño en planta y sección, y una escalera que no se puede construir dice por qué y ofrece repararla.
- Muros cortina: Arrastre y bloquee las líneas de la retícula y una paneles en una sola puerta o ventana, que conserva su nombre y apertura, también tras IFC.
- Plantas y cotas: Las cotas automáticas quedan en filas regulares, las etiquetas admiten muebles y la nueva herramienta «Punto topográfico» da a los puntos sus coordenadas y altura reales.
- Vista 3D: Lo dibujado sobre un plano elevado queda a su altura, al mover se ve lo que va junto, y los elementos ocultos y el corte se mantienen al cambiar de nivel.
- Navegador del proyecto y tipos: Busque con varias palabras, arrastre familias y tipos a una vista, guarde favoritos y vea los dos tipos juntos antes de reemplazar uno.
- Planos, IFC, DWG y PDF: Una capa DWG para cada categoría, impresión en color, grises o blanco y negro, y los archivos IFC modificados conservan sus zonas y circuitos.
- Proyectos existentes, cifras: Los perfiles de acero laminado pesan un poco más, y algunas esquinas de muros, nichos, ventanas redondas y acabados de locales dan otras áreas y volúmenes. Los valores de los IFC exportados pueden diferir de los anteriores.
- Proyectos existentes, vistas: En un proyecto orientado al norte geográfico, el sol y las sombras lo siguen, y las puertas y ventanas fuera del corte de una planta se dibujan discontinuas o se omiten. Compare los dibujos con los emitidos.

## 2.1.5
- Cotas, etiquetas y notas: Estilos de cota y tipos de etiqueta con nombre. Las etiquetas pueden mostrar varios parámetros, y «Organizar etiquetas» separa las que se solapan.
- Muros, puertas y ventanas: Profundidad de puertas y ventanas en el muro, un editor de tipos con sección y valor U, y «Cambiar anfitrión» para pasar un elemento a otro muro, forjado, falso techo o cubierta.
- Niveles, vistas y planos: Niveles con sus planos de planta en un solo paso, vistas dependientes, recorte de anotaciones y su propio patrón de numeración de planos.
- Tablas: El filtro, la agrupación o el orden por una columna oculta se mantienen ahora en los planos y en el archivo XLSX, y las opciones de diseño no elegidas quedan fuera. Los totales pueden diferir de los de 2.1.4.
- IFC: Los huecos en muros, forjados, pilares y vigas se escriben en IFC, con cantidades netas.
- Enlace con ERP: Una pestaña propia muestra los cambios antes de enviarlos.
- Recuperación: Un proyecto dañado, vaciado o desaparecido ofrece sus versiones guardadas.
- Cálculos: La torsión de tubos y secciones rectangulares se calcula de nuevo; las paredes gruesas ya no salen demasiado resistentes.
- Normas alemanas: Ya no se incluyen las temperaturas exteriores de cálculo, los caudales de aire exterior ni la altura mínima de puerta. Introduzca sus propios valores.
- Velocidad: Mover muchos muros, importar y abrir o guardar proyectos grandes es más rápido, y las exportaciones y comprobaciones largas se pueden cancelar.
- Navegador e instalación: La versión web abre y guarda archivos en todas las ventanas, y hay un instalador para Windows.

## 2.1.4
- Imagen 3D: La vista 3D se puede guardar como PNG con el ancho, el alto y la resolución fijados en las propiedades de la vista.
- Modelos vinculados: Un clic en 3D elige un elemento de un modelo vinculado, solo para lectura; Ocultar y Aislar actúan sobre él.
- Reglas de separación: Dos elementos seleccionados pueden mantenerse a una separación mínima, exacta o máxima. Las comprobaciones muestran cada regla incumplida.
- Uniones de acero: Comprobación preliminar con las fuerzas del cálculo del pórtico y las resistencias de cálculo que usted introduzca. No es una justificación del diseño.
- Forjados: Los muros y pilares apoyados en un forjado ahora se mueven con él cuando cambia su altura.
- Muros y cubiertas: Los muros bajo cubiertas y losas inclinadas terminan bien en más casos. Las mediciones de proyectos existentes pueden cambiar, sobre todo al editar de nuevo el muro, la cubierta o la losa.
- Guardado: Si otro programa cambió el archivo del proyecto, se copia aparte antes de sobrescribirlo. Guardar una copia ya no sobrescribe un proyecto abierto en otra ventana.
- Cierre: Si falla el guardado al cerrar, la ventana sigue abierta; si hay una tarea larga en curso, se pregunta qué hacer.
- IFC y memoria: Las exportaciones grandes necesitan menos memoria y son mucho más rápidas cuando los muros no se tocan. Al cerrar un proyecto grande se libera su memoria.
- Archivos de energía: Un recinto bajo una cubierta a dos o cuatro aguas, con las esquinas de su contorno a la misma altura bajo la cubierta, se escribe con la cubierta inclinada y los hastiales.
- Avisos: Una sola ventana muestra errores y avisos; los contadores de la barra de estado la abren.
- De derecha a izquierda: La página de inicio, las filas de formularios y la búsqueda de comandos se disponen de derecha a izquierda en árabe, hebreo, persa y urdu.

## 2.1.3
- Cargas: Las cargas introducidas por filtro ya cuentan al dimensionar elementos, cimentaciones y armaduras. Antes se omitían sin avisar. Repita el dimensionado; un ingeniero debe comprobar los tamaños de versiones anteriores.
- Muros largos: Cada forjado unido a un muro largo cuenta ahora su carga en toda la longitud. Repita el dimensionado.
- Mediciones: Los muros que se cruzan se cuentan una vez y las áreas laterales de los muros bajo cubierta terminan en la cubierta. Las cifras de proyectos existentes cambian; casi todas bajan; los muros con pilares unidos ganan volumen.
- Ratón: Mayús con el botón central gira la vista alrededor de la selección, Ctrl con él hace zoom y un doble clic central muestra todo el modelo.
- Ejes: Al mover un eje se mueven también las vigas, arriostramientos, cerchas, losas y zapatas libres de sus cruces.
- Agentes de IA: Un agente puede construir, ver, comprobar y entregar un proyecto sin ninguna ventana abierta.
- Scripts: Ejecutar de nuevo un script actualiza lo que creó en lugar de añadirlo otra vez. Lo cambiado a mano se conserva.
- Familias: Las herramientas de ventana, puerta, componente, luminaria, sanitarios, difusores y equipos muestran una imagen de cada familia adecuada, con búsqueda y tamaños.
- Materiales: La ficha del material admite rigidez, coeficiente de Poisson y límite elástico con su fuente.
- Vista realista: Las imágenes de material rodean columnas, tubos y cúpulas sin costuras. Los proyectos existentes se ven distintos ahí a propósito.
- IFC: Al importar otra vez un archivo cambiado, lo borrado sigue borrado, los vínculos se conservan y deshacer retira toda la importación.
- Versiones anteriores: Un proyecto con ciertos cuerpos girados de scripts no se abre en 2.1.2 ni anteriores. Los demás sí.

## 2.1.2
- Puntas: Los muros rectos bajo una cubierta inclinada ya no la atraviesan con puntas finas en sus extremos y alrededor de las ventanas; sin editar nada.
- Muros bajo cubiertas: Los muros rectos que se unen en una esquina bajo una cubierta inclinada la siguen hasta el borde exterior de la esquina.
- Proyectos existentes: Abrir un archivo no cambia la coronación de ningún muro. Mueva el muro o cambie su cubierta para obtener la nueva; un solo deshacer la revierte.
- Muros gruesos: Un muro recto más grueso que la cubierta inclinada que tiene encima ya no sobresale de ella por su cara baja.
- Muros interiores: El extremo libre de un muro interior recto que sale de debajo de una cubierta inclinada sigue ahora la cubierta. Si una puerta, ventana o hueco de la parte que queda fuera de la cubierta ya no cupiera, esa parte conserva su altura.
- Lado del hastial: La coronación de un muro recto que pasa del alero alineado con un muro hastial baja ahora, en los casos habituales, a la altura del borde de la cubierta. Proyectos existentes: cambie «Desfase desde el nivel» de la cubierta y restablézcalo a mano, no con Deshacer. Si una puerta, ventana o hueco de la parte que queda fuera de la cubierta ya no cupiera, esa parte conserva su altura.
- Muros en el borde de la cubierta: Un muro recto que toca el borde desde fuera se recorta al dibujar o editar el muro o la cubierta, si su casa está bajo esa cubierta. Los muros cortafuegos y los petos se mantienen. Si una puerta, ventana o hueco ya no cupiera, todo el muro conserva su altura.
- Muros movidos: Al mover un muro bajo una cubierta terminada, los muros que lo siguen se vuelven a recortar.
- Petos: Un peto más alto que una cubierta plana conserva su altura cuando la cubierta se dibuja hasta su eje. Proyectos existentes: cambie un poco «Desfase desde el nivel» de la cubierta y restablézcalo a mano, no con Deshacer.
- Albardillas y bajantes: Las albardillas y los bajantes pluviales ya no quedan flotando sobre una cubierta inclinada que recorta sus muros.
- Comprobación del modelo: Nombra un muro recto que sobrepasa la cubierta a la que está unido.
- IFC: Un muro bajo una cubierta inclinada conserva en las esquinas la pendiente de su coronación al exportar el proyecto a IFC y volver a leerlo.
- Muchos muros: Las llamadas del asistente y de los programas de IA conectados son más rápidas en una planta con muchos muros.
- Piezas pequeñas: Sin tarjeta gráfica, la vista de trabajo dibuja con menos líneas las aristas de las piezas repetidas de menos de dos píxeles en pantalla.

## 2.1.1
- Revise lo dimensionado con 2.0.7 a 2.1.0: Los elementos, cimentaciones y armaduras dimensionados con esas versiones podían quedar demasiado pequeños. La actualización no cambia nada en su proyecto: borre las cimentaciones y armaduras antiguas, repita los tres cálculos y haga revisar el resultado por un ingeniero.
- Números escritos: Un 1.200 mm escrito a mano podía guardarse como 1,2 mm; ahora es 1200. Los valores guardados antes no cambian, así que revise las medidas escritas de este modo.
- Primer inicio: Elija cómo quiere trabajar: Con IA, BIM a mano, 3D sencillo o Dibujo 2D. Mi configuración recupera sus propios paneles y el ratón.
- Ratón y paneles: En la navegación estándar el botón izquierdo selecciona, el central desplaza y con Mayús orbita; el esquema antiguo sigue en los ajustes. El navegador de proyecto y las propiedades se acoplan a un lado o abajo, o quedan flotantes.
- Edición a mano: Las cotas, etiquetas, marcas de nivel y pinzamientos se mueven a mano, con teclas y menú. Un proyecto con una cota editada así necesita la versión 2.1.1 o posterior.
- Sección 3D: Coloque un plano de sección sobre cualquier cara y gire la caja de sección. Los cortes se rellenan y rayan según el material, y las vistas guardadas conservan el plano.
- Medición: Cualquier cuerpo visible se mide en 3D: distancia, ángulo, área, volumen, coordenadas y radio. Las mediciones guardadas se listan y se copian.
- Instalaciones: Muestre las instalaciones en 3D por sistema. Tubos, conductos y cables siguen a un aparato que usted mueva o sustituya. Las conexiones no se comprueban contra colisiones.
- Secciones de cable: Los circuitos que comparten recorrido ahora se calculan juntos, así que las secciones de edificios regenerados pueden aumentar. Un ingeniero eléctrico debe confirmarlas.
- Colisiones y vínculos: Se comprueban más tipos de elementos por su forma, y los modelos vinculados los traen todos. El número de colisiones puede cambiar.
- Planos y unidades: Las vistas grandes se dibujan en partes con líneas de empalme, las líneas de sección pueden quebrarse y un proyecto puede usar pies y pulgadas con láminas de EE. UU.
- Familias: Barridos por arcos y hélices con roscas reales, aristas redondeadas y achaflanadas, nombres en cualquier escritura y comprobaciones de todos los tipos que se pueden cancelar.
- Vista realista: Sombras solares más finas, mejor vidrio, relieve real de las texturas integradas y exportación de la vista 3D a .glb para programas de renderizado.
- Conexión de IA: Comprobar conexión dice qué falla y qué hacer. Los programas de IA conectados pueden escribir archivos PDF y XLSX; guardar el proyecto espera su clic.
- Pesos IFC: Los pesos de archivos en gramos o toneladas ahora se leen en kilogramos. Importe de nuevo esos archivos.
- Modelos grandes: Una planta redibuja solo los muros que han cambiado, y los modelos importados grandes se pueden consultar por sus propiedades.
- Generador: Al generar de nuevo un edificio antiguo pueden cambiar de sitio rociadores, tuberías y escaleras. Un modelo guardado queda como está.
- Lejos del origen: Un modelo a más de unos 16 km recibe un aviso. La precisión 3D allí aún no está corregida.

## 2.1.0
- Las corrientes de los cables se calculan: El programa calcula ahora las corrientes de los cables con su propio modelo térmico; los resultados pueden diferir de 2.0.8 y sus cables no cambian. Un ingeniero eléctrico debe confirmar los valores.
- Sistemas de coordenadas: 619 sistemas de coordenadas en la ventana Emplazamiento; las rejillas nacionales de transformación y de alturas se descargan cuando hacen falta y se cita su fuente.
- Importación de IFC: Cada cuerpo de componente distinto se genera una sola vez. El progreso muestra la etapa de geometría, y la importación se puede detener durante ella.
- Instalaciones del edificio: El asistente planifica las instalaciones de un edificio entero en un solo paso, con terminales, equipos centrales, montantes y sistemas dimensionados. El dimensionado es preliminar y debe comprobarlo un ingeniero de instalaciones. Con el paquete de normas de EE. UU. o el idioma en-US está desactivado de forma predeterminada.
- Familias en sección: Las familias cortadas por una planta o sección muestran sus partes rellenas y con el sombreado de su material.
- Tablas en planos: Una fila por elemento, los totales al pie y los números en su orden natural.
- Escaneos bajo la planta: El asistente coloca una imagen adjunta o una página PDF escaneada bajo la planta a una escala conocida.
- Mostrar en el mapa: Escriba una dirección en la ventana Emplazamiento y se cargan las alturas del suelo y los edificios y calles vecinos desde OpenStreetMap y datos abiertos de elevación. Se pueden medir las distancias a los vecinos y las horas de sol. Las fuentes figuran en vistas, hojas y exportaciones.
- Piezas desde archivos: Las piezas STEP, glTF y OBJ se cargan como familia, con progreso y Cancelar, y un tipo de una familia se puede guardar como GLB o STEP.
- Comprobaciones IDS: Los requisitos se editan en la pestaña Revisiones; los resultados se guardan como informe o se convierten en incidencias.
- Marcas y versiones: Las nubes, flechas y notas en hojas, plantas y 3D pertenecen a una incidencia y viajan con BCF. Las versiones pueden llevar un nombre, y una comparación muestra cantidades y costes.
- Análisis modal: Periodos propios y formas modales en movimiento de la estructura. Un ingeniero cualificado debe comprobar el resultado.
- Modelo energético: Se guarda como gbXML o EnergyPlus IDF. Los valores que faltan se enumeran, no se suponen.
- Planos y documentos: Una hoja de conjunto para cualquier elemento con una sola orden, vistas 3D en hojas, documentos en .odt y texto bien compuesto en PDF para las escrituras árabe, hebrea e índicas. Los juegos de planos actualizados de proyectos existentes pueden cambiar.
- Perfiles W de EE. UU.: Se corrigen dimensiones erróneas de varios perfiles y se añaden perfiles pesados. Los pesos en proyectos existentes con estos perfiles pueden cambiar.
- Interfaz: Una densidad táctil con filas e iconos más grandes, ayuda F1 del campo bajo el puntero y un recorrido breve para usuarios nuevos.

## 2.0.8
- Muros curvos: Las puertas y ventanas de los muros curvos quedan en sus huecos, y el volumen del hueco es exactamente el que se corta. Los volúmenes de huecos de muros curvos en proyectos guardados pueden diferir hasta un 5 % aproximadamente.
- Familias: Lo construido se mide y se informa; las transiciones entre contornos distintos y los contornos unidos se cierran; las piezas pueden llevar rotulación. Una familia dentro de una puerta o ventana se dibuja sola en 3D, y las familias hechas solo de cuerpos se pueden editar en su sitio y descomponer.
- Modelos grandes: La primera edición tras abrir un archivo grande es completa de inmediato, las construcciones en segundo plano necesitan menos memoria y la primera planta aparece antes de construir el índice.
- Vista realista: Jambas acabadas en muros curvos y veta de la madera en el sentido correcto.
- Importación de planos: Conserva más sólidos con sus nombres, capas y colores, y sus imágenes. Los planos de referencia pueden mostrarse en hojas y en la impresión, con un interruptor por plano.
- Juegos de planos: Lo que dibuja una vista queda limitado por su hoja, así que un modelo de kilómetros de ancho ya no ralentiza un juego. Las hojas toman el papel que necesita su contenido. Los juegos de planos actualizados de proyectos existentes pueden cambiar.
- Arriostramientos de estructura: Los arriostramientos que pasan junto a una viga se dividen en ella, cada tramo con su cartela.
- Editor del navegador: El trabajo sin guardar se conserva en el navegador y se ofrece tras recargar; los archivos elegidos se liberan después de usarlos.

## 2.0.7
- Planos: Lo que está detrás de un muro queda oculto; las plantas muestran pilares y cubiertas; en los juegos de planos cada planta lleva flecha de norte y las etiquetas y las cotas no se pisan. Los juegos de planos de proyectos existentes cambian al actualizarlos: compárelos con los emitidos.
- Juegos de planos: Juegos de licencia y de ejecución por disciplina, con detalles, composiciones, listados y una revisión de las hojas frente al modelo.
- Documentos del proyecto: La memoria descriptiva y la especificación resumida salen del modelo y se guardan en PDF; lo desconocido se imprime como un hueco marcado.
- IA para estructuras completas: Una petición por paso dimensiona vigas y pilares para las cargas indicadas o las predeterminadas y añade arriostramiento, cimientos, uniones y armado. No considera cargas de viento, sismo ni grúa, y las uniones no se calculan: un ingeniero debe revisar el resultado. Las cargas que no indique se suponen.
- Tablas de tamaños: Las familias leen datos de catálogo por clave desde tablas; un CSV o celdas pegadas se convierten en parámetros y tipos.
- Barandillas: Siguen la rampa, la escalera o el borde de forjado donde están, y el chat también las crea.
- Importación: Sólidos, imágenes, cotas y bloques dinámicos de DWG y DXF; colores, trazos y rellenos de PDF. El informe nombra lo omitido.
- Modelos grandes: Tras editar muros o huecos, la vista 3D reconstruye solo las plantas que cambiaron.
- Número de puertas y ventanas: Una puerta colocada como componente se contaba dos veces. Las exportaciones, los listados y las estadísticas la cuentan ahora una vez, así que las cifras bajan a los valores correctos.
- Trabajo sin guardar en el navegador: Se copia en su navegador cada 20 a 60 segundos mientras trabaja y se ofrece tras recargar. Nada sale de su ordenador.
- Detener la IA: En el programa de escritorio, detener funciona también en medio de un paso largo. Un paso detenido no deja rastro en el modelo.
- Fiabilidad: Guardar IFC continúa cuando abre otro proyecto; el editor del navegador avisa si se ha detenido y recuerda el trabajo sin guardar.

## 2.0.6
- Vista 3D realista: las imágenes fijas promedian muchas muestras para una luz limpia, con cielo de día y nubes, vidrio que refleja el cielo y el modelo, y terreno abierto con la sombra del sol.
- Familias con IA: describa una pieza y obtenga todo en una llamada, con tablas de tamaños, familias anidadas, perfiles huecos, curvas, símbolos de planta y huecos; las familias grandes se simplifican solo en la vista 3D, la exportación sigue exacta.
- La IA construye desde el chat escaleras de caracol con barandillas, rampas, bordes de balcón, muros cortina curvos, cubiertas mansarda, en diente de sierra y de bóveda, y cúpulas; una familia y sus colocaciones llegan en una sola petición.
- Las peticiones de fachada norte o sur siguen el norte verdadero del proyecto, también en edificios girados y muros curvos.
- Plano a modelo con IA: un plano PDF sin escala impresa la toma de sus cotas, y las estancias salen de los espacios cerrados.
- Autorrevisión de la IA: tras un cambio, el modelo puede mirar imágenes de lo que construyó. Los resultados de la IA se probaron con respuestas grabadas, por eso no se promete calidad.
- Foto con IA en la línea de comandos (`ddc ai-photo`): prepara imágenes alineadas de profundidad, normales y bordes; enviar requiere su propia clave de proveedor y --send --yes explícito.
- Listados: superficie neta de muro, peso de barras y totales parciales que avisan si se omitieron celdas vacías. El volumen de una familia antigua cuyo corte queda en parte fuera de su cuerpo cambia (ahora es correcto).
- Los comandos sin efecto dicen por qué; enviar y abrir en el ERP muestran el progreso con Cancelar; guardar IFC necesita mucha menos memoria.

## 2.0.5
- Generación con IA: pide un edificio en el chat, con cubiertas sobre la estructura, vigas bajo los forjados, familias paramétricas a partir de una descripción (parámetros, fórmulas, visibilidad, conectores comprobados), estancias amuebladas según su uso y rociadores, luminarias y difusores en cuadrícula.
- IA en láminas y modelos grandes: coloca y reescala vistas en láminas y acota vistas de dibujo; Aplicar ya no se bloquea en modelos grandes; los rechazos explican qué cambiar.
- Nubes de puntos: abre escaneos E57, LAS, LAZ, PLY, PTS y XYZ; ajusta muros al escaneo, crea niveles desde suelos escaneados y ve la desviación del modelo respecto al escaneo.
- Dibujos: cada vista a su propia escala, encuadrada en el edificio.
- Interferencias: corrígelas en bloque por sistema y tipo, con pasamuros dimensionados y desvíos de cesión de paso.
- La línea de comandos renderiza vistas 3D guardadas por nombre.
- Tras un fallo vuelve el borrador de IA más reciente; los archivos IFC con coordenadas erróneas ya no rompen la importación.

## 2.0.4
- Colisiones: las repetidas se agrupan por sistema y tipo y se corrigen con un clic; los roces son avisos, las penetraciones se miden; las tuberías se desvían entre sí.
- IA: 12 ediciones más con herramientas manuales, borradores que sobreviven al cierre, una región de imagen o PDF a plena resolución, vistas 3D de todo el edificio, un nombre para cada paso.
- Biblioteca y ERP: borradores de recetas de coste desde la base de trabajos, exportación como IfcCostItem, cantidades y coste en vivo en la ficha de familia y el efecto de una revisión en el presupuesto del ERP.
- Alero por borde, cambio de una pieza anidada en una instancia, material de montantes del muro cortina, uso de la sala en tablas; las negativas del generador dan la corrección en números.

## 2.0.3
- Iconos nuevos: insignias para + y x, más y cerrar centrados, un clip para adjuntos de IA; cambia la familia de un componente o una puerta.
- Peso del muro por capas, edición del contorno de la cubierta, cubierta plana con pendiente 0; la ficha de biblioteca muestra nivel de detalle, acabados y familias similares.
- IA: notas clave y zonas, las aberturas replanificadas conservan su tipo, list_types pagina, correcciones de grupos; autor en PDF, aviso IFC para recintos abiertos, signos vocálicos árabes; generador: baño de al menos 1,7 m, marcas de sótano B-D01 y más correcciones.

## 2.0.2
- Nueva cinta: paneles con nombre según el objetivo, botones grandes, barra de acceso rápido con fijados, vistas previas de tipos en los menús de muro, puerta y ventana; reflejada para árabe.
- Tres estilos de iconos: Líneas, Sólido y Clásico, a elegir en la bienvenida y en los ajustes.
- 58 familias nuevas en la biblioteca con recetas y ficha de biblioteca; ajustes predefinidos de proveedores de IA y API 2026-10-21.

## 2.0.1
- Traducciones completas para todos los idiomas de la interfaz.
- Tipos de puertas y ventanas de la biblioteca, también en IFC (IfcDoorType, IfcWindowType); los valores de normas sin verificar se marcan.
- Incidencias con fecha límite, responsable y estado; conjuntos de propiedades IFC más rápidos; correcciones de IA y estabilidad.

## 2.0.0
- IA: una casa completa a partir de una descripción con un programa de espacios por planta: habitaciones, plantas, escaleras, forjados y cubierta; una serie de variantes, planificadas y puntuadas; comprobaciones de la casa en la tarjeta del plan antes de Aplicar.
- IA: todos los comandos del editor están disponibles con los mismos comandos que las herramientas, entre ellos grupos, fases, etiquetas y numeración, buscar y reemplazar, buhardillas, notas con directriz y cadenas de cotas; elija con qué frecuencia pregunta primero la IA (Hazlo ya, Equilibrado, Pregúntame).
- Enlace ERP 2.0: selección en ambos sentidos con el resultado enmarcado y el número encontrado, estado y comentario de la última revisión, publicar en tres pulsaciones.
- Editor: pinzamientos finales de cotas, marco de recorte y recorte lejano en secciones y alzados, muros que siguen al nivel superior, línea de ubicación, desfase y cadena en la barra de la herramienta de muro.
- Documentos: planos de superficies según DIN 277 con totales y relleno de color; su propio cajetín en planos y PDF.
- IFC: los parámetros de proyecto van a sus propios conjuntos de propiedades y vuelven al importar; CSV y XLSX incluyen el GlobalId IFC.
- Una nueva pantalla de inicio con un primer proyecto en cuatro pasos y Abrir desde el ERP.

## 1.7.6
- El asistente revisa la casa que construye: tamaños de las estancias, peldaños y una escalera a cada planta; una casa puede empezar por un programa de estancias.
- 17 ediciones más del modelo funcionan con el asistente, entre ellas copiar una planta a niveles nuevos; panel de IA rediseñado con un botón principal por estado, iconos claros y etiquetas para lectores de pantalla.
- Inicio más silencioso: sin reg.exe, la búsqueda de actualizaciones espera 60 s; cada versión se analiza con ClamAV.
- Nueve ediciones más del modelo con el asistente, entre ellas muros y forjados a partir de una masa; un paso de IA en curso se anuncia a los lectores de pantalla.

## 1.7.5
- En el ERP el editor se abre completo bajo una única barra superior; su chat de IA usa los ajustes de IA del ERP.
- Nuevas herramientas del asistente para vistas, mallas, uniones y contornos; una comprobación de la distribución de estancias, puertas y escaleras.
- La exportación IFC escribe una sola vez las cantidades base estándar y los códigos de clasificación.

## 1.7.4
- En el editor CAD-BIM el asistente edita muros, forjados, cubiertas, escaleras, terreno e instalaciones con los mismos pasos que las herramientas; también crea vistas y planos y lee planos en PDF.
- Un borrador de la IA se aplica o se rechaza en el lienzo; un límite de coste de IA por proyecto está activo por defecto.
- Haga clic en un elemento y cámbielo en su sitio; historial de versiones del archivo del proyecto.
- Los presupuestos llevan códigos de clasificación; las tablas se agrupan por clasificación.
- Comprobación IDS, exportación IFC en otras unidades de longitud, DXF binario.

## 1.7.3
- Los valores por defecto de barandillas, escaleras y rampas siguen el país del proyecto; las nubes de revisión llegan a la tabla de revisiones del plano.
- Imprimir sin planos ofrece planos de planta o un plano nuevo.
- Las exportaciones largas y los planes de IA muestran una tarjeta de tarea con el progreso y Cancelar; un plan cancelado deja el modelo como estaba.
- La copia de un proyecto de un colega se puede fusionar, también con el asistente.
- La exportación IFC comprueba cada nombre que escribe con el esquema IFC 4.3.

## 1.7.2
- Una sola vía de edición para las personas y el asistente: materiales, planos, vistas, ejes, uniones y parámetros de masa están al alcance de ambos.
- Visibilidad y región de recorte por vista; recorridos de instalaciones en plantas y planos; las tablas de planificación son vistas del proyecto.
- Un escritor DWG propio en Archivo > Exportar, en la ventana de planos y en el asistente, también en el navegador.
- COBie recibe una hoja Contact; la georreferencia conserva la escala y los sistemas de coordenadas que solo tienen nombre.
- Cada panel se pliega con un mismo control; la cinta se lee de derecha a izquierda en árabe.
- Los avisos de deshacer y rehacer nombran la acción, y las importaciones son pasos de deshacer.

## 1.7.1
- Tras cada Aplicar se comprueban los elementos tocados y los hallazgos aparecen bajo el recibo; deshacer, rehacer y los pasos recientes funcionan con el asistente.
- Las escaleras abren su hueco en el forjado en un solo paso de deshacer y ajustan contrahuella, huella y anchura al país del proyecto.
- Los planos de planta reciben cotas y etiquetas de una sola herramienta, apartan las cifras de los círculos de ejes y dibujan cada trama de material.
- La exportación IFC escribe cantidades base, tipos, colores y conjuntos de propiedades de cubiertas, techos, escaleras e instalaciones.
- Los pinzamientos de instalaciones estiran los extremos de los recorridos y aceptan un ángulo final escrito; el mobiliario acepta el giro en grados.
- El programa busca una versión más nueva en las publicaciones de GitHub y pregunta una vez antes de conectarse.

## 1.7.0
- El primer inicio pregunta el idioma y las unidades, ajusta su ventana a la pantalla y conserva una pregunta hecha sin un modelo de IA hasta que se conecte el asistente.
- Los menús, las indicaciones y la ayuda nombran las teclas de Mac en un Mac; la tarjeta de inicio conserva sus líneas en todos los idiomas, de derecha a izquierda donde el idioma se lee así.
- Una capa de muro conserva su función (estructura, aislamiento, acabado) al añadir, quitar, reordenar o copiar capas.
- Instalaciones: las montantes atraviesan plantas sin losas, los trazados separan la impulsión de la extracción, una ventana de Valores de diseño ofrece valores de calefacción, ventilación y refrigeración para 17 países, y los proyectos nuevos dimensionan los cables según IEC 60364-5-52.
- Los tiradores cambian secciones de columnas, zapatas aisladas y jambas de puertas y ventanas; dividir, recortar, extender, desfasar y alinear funcionan con vigas, tuberías, conductos, barandillas y más.
- En una sección se puede seleccionar y modificar cada tipo de elemento dibujado; en un modelo grande las advertencias se comprueban en segundo plano.
- El asistente recorta, extiende y alinea líneas, da los ángulos de escalera en grados y responde a un nombre de familia inexacto con los nombres más cercanos.
- El cajetín ISO es el predeterminado en todos los idiomas.
- La versión incluye un paquete para Linux ARM64 (beta).

## 1.6.2
- El asistente puede crear, mover y eliminar todo tipo de elementos, elevar los tipos que tienen altura y cambiar propiedades almacenadas; una propiedad que no se puede cambiar indica el motivo.
- Las longitudes con unidad (500 mm, 6") se leen en todos los campos de longitud; un texto ambiguo como 1,5 se rechaza en lugar de adivinarse.
- Los desagües se reajustan en pendiente desde la salida hacia arriba, o se rechazan indicando el motivo.
- Las letras árabes se enlazan en los paneles, el árbol del proyecto y la barra superior.
- El editor en el navegador exporta IFC, glTF, STL, OBJ, STEP y 3MF como descargas.
- Un dispositivo movido por el asistente arrastra consigo sus tuberías y conductos.
- Los textos de inicio prometen solo lo que el programa tiene, y los ajustes de IA se abren en los interruptores de privacidad.
- Cuando no hay idioma definido, el programa usa inglés. Una sección nueva y un nivel nuevo creado al importar un dibujo reciben un nombre en el idioma de la interfaz.
- Exportación de elementos: el peso de un muro de varias capas es la suma de sus capas; si falta una densidad, se nombra la capa que lo impide.

## 1.6.1
- Trabajo deseado: escribe con tus propias palabras qué debe hacerse con el proyecto, una zona, un grupo, un tipo o un elemento; los elementos lo heredan.
- Los hechos llevan su fuente; los hechos supuestos y extraídos esperan a que una persona los confirme.
- Exportación de elementos: cada cantidad vacía indica por qué está vacía, y los conjuntos de armadura son filas con número de barras, longitud, volumen y peso.
- Asistente de IA: las puertas y ventanas se mueven a lo largo de su muro, las habitaciones se pueden nombrar por tipo, y las negativas dicen qué hacer en su lugar.

## 1.6.0
- El chat de IA parte de palabras libres: una sola entrada, preguntas como respuestas pulsables y un plan escrito en palabras.
- Un plan de IA grande se aplica por partes con progreso y un solo paso de deshacer.
- Crea una familia a partir de la selección y edita una familia en el lugar; las familias tienen parámetros y una tabla de tipos.
- Mover, girar, escalar y reflejar funcionan en la vista 3D; el desplazamiento con dos dedos mueve y el pellizco hace zoom en un panel táctil.
- Un modo gráfico Lite para tarjetas gráficas integradas.
- La herramienta de muros se ajusta a los ejes de la rejilla y a los planos de referencia.

## 2026.11
- Ayuda integrada: `F1` abre el tema de la herramienta activa, del elemento seleccionado o de la vista; búsqueda de temas y enlaces de comandos en los que se puede hacer clic.
- Tutorial interactivo "Primeros pasos" y una casa de ejemplo de dos plantas: ve un modelo terminado de inmediato.
- Formas: una pestaña de 24 comandos: extrusión, revolución, barrido, mezcla, formas de vacío, booleanas, redondeo, chaflán, cáscara.
- Empujar/Tirar en 3D: resaltado de cara, arrastre con vista previa en vivo y escritura de una distancia.
- Muros, losas, cubiertas y muros cortina sobre las caras de las formas con etiquetas de cara estables: los elementos siguen a la forma cuando cambia.
- Edición de muros: variantes de unión (a tope, inglete), prioridades de capas, muros compuestos, perfiles, ranuras y vinculación de la parte superior a una cubierta o losa.
- Edición de muros cortina: segmentos de la retícula, montantes anclados, tipos de panel, uniones en esquina, inclinación y arco.
- Cubiertas por extrusión, buhardillas y huecos de cubierta, además de patinillos que cortan todas las losas, cubiertas y techos que atraviesan.
- Importación de IFC: cualquier producto con geometría se convierte en un elemento nativo o una malla editable; la reimportación actualiza los elementos por GlobalId.
- Consulta en la paleta `Ctrl+K`: `doors width>900 -> width=width+100` modifica el resultado en una sola operación que se puede deshacer.
- Toposolid: a partir de puntos y de un archivo de levantamiento, límite, subregiones, plataforma de edificio con desmonte y relleno, suavizado, curvas de nivel.
- Estructura: zapatas de columna, corridas y de losa, arriostramientos, cerchas, sistemas de vigas.
- Cubiertas: a dos aguas, a cuatro aguas, mansarda y otras formas, uniones de cubierta, alero, canalones, remates de muro y cornisas.
- Vista 3D: estilos visuales, recorrer y volar, vistas 3D guardadas, cuadro de sección a partir de la selección, ocultamiento temporal de categorías.
- Los archivos grandes se abren en segundo plano; la caché de mallas acelera el 3D de las mallas importadas.

## 2026.10
- Intercambio `.xlsx`: exportación e importación de todas las categorías con vista previa de diferencias, unidades en los encabezados y un solo `Ctrl+Z` para revertir.
- Hojas e impresión: tamaños A0-A4 y ANSI, ventanas gráficas, juegos de hojas, hojas por nivel, salida a PDF y SVG.
- Secciones con corte exacto y líneas más allá del plano, alzados por cada orientación cardinal, un cuadro de sección en 3D.
- Sombras solares, sombreado suave de esquinas, siluetas y ordenación correcta del vidrio en 3D.
- Estructura: zapatas, sistemas de vigas, arriostramientos, cerchas, armadura con tabla de despiece, el modelo analítico.
- Instalaciones MEP: conductos, tuberías, bandejas, equipos, sistemas, trazado automático y comprobación de conectividad.
- Detección de interferencias con informe; comprobaciones basadas en reglas y comparación de versiones en 3D.
- Importación de DWG, DXF y PDF como referencias subyacentes; lector de DWG propio.
- Cotas: lineales, angulares, radiales, cadena automática de muro, cotas temporales sobre la selección.
- Cinco interfaces predefinidas (`Ctrl+Alt+1...5`), autoguardado y recuperación tras fallos.
