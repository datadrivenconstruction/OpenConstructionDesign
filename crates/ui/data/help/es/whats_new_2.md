# Novedades de 2.0
@tags 2.0, novedades, versión, inicio, primer proyecto, ERP, IA
@commands help.whats_new help.tutorial ai.ask erp.panel
@see getting_started ai_assistant erp_link

La versión 2.0 trae un proyecto completo a partir de una descripción, una IA que puede usar todos los comandos del editor, un enlace con el ERP en ambos sentidos y una nueva pantalla de inicio. Todos los proyectos anteriores se abren como antes.

## steps
1. La pantalla de inicio: proyectos recientes con vista previa, «Describa el proyecto» para la IA, plantillas métrica o imperial para un proyecto nuevo y «Abrir desde el ERP» para un archivo de enlace `.ddclink` (el editor pregunta antes de conectarse).
2. Primer proyecto en cuatro pasos: una habitación, una puerta, una ventana y la vista 3D; cada paso se comprueba mientras trabaja y se puede omitir. Empieza en la pantalla de inicio; el tutorial más largo es [[cmd:help.tutorial]].
3. Una descripción, un proyecto: describa el edificio a la IA ([[cmd:ai.ask]]) con un programa de espacios por planta. Primero las habitaciones, luego las plantas, las escaleras con puertas a cada habitación, un forjado por planta y la cubierta. Pida una serie de variantes: cada una se planifica y se puntúa, y se construye la mejor (o la que usted indique). Las comprobaciones de la casa aparecen en la tarjeta del plan antes de Aplicar; consulte [[topic:ai_assistant]].
4. Todos los comandos del editor están al alcance de la IA, con los mismos comandos que las herramientas: grupos, fases y filtros de fase, etiquetas y numeración, buscar y reemplazar, buhardillas, notas con directriz, cadenas de cotas, límites de área, vistas 3D guardadas, valores bloqueados y cajetines propios. Elija junto al cuadro de texto con qué frecuencia pregunta primero la IA: Hazlo ya, Equilibrado o Pregúntame.
5. Enlace ERP 2.0: los elementos seleccionados en el ERP se enmarcan en el modelo y la línea de estado indica cuántos se encontraron; publique una revisión en tres pulsaciones desde [[cmd:erp.panel]] y vea si el ERP aceptó o rechazó la última, con su comentario; consulte [[topic:erp_link]].
6. Editor: arrastre el pinzamiento final de una cota a un punto nuevo; las secciones y alzados tienen un marco de recorte y una profundidad de recorte lejano; los muros cuya parte superior llega al nivel siguiente siguen a ese nivel cuando se mueve; la barra de la herramienta de muro fija la línea de ubicación, el desfase y la cadena; las etiquetas de habitación muestran siempre su número completo.
7. Documentos: planos de superficies según DIN 277 con categorías, totales por planta, relleno de color y una tabla para los planos; su propio cajetín en planos, PDF y DXF.
8. IFC: los parámetros de proyecto con un grupo de conjunto de propiedades se escriben en ese conjunto y se leen al importar; las exportaciones CSV y XLSX incluyen el GlobalId IFC de cada elemento.

## keys
- `F1` - ayuda sobre lo que está bajo el cursor

## tips
- La IA carga las herramientas poco usadas solo cuando las necesita, y la entrada en caché cuenta a su precio menor para el límite de cada petición; así las peticiones largas se detienen con menos frecuencia.
- Los precios y los trabajos se quedan en el ERP; el editor envía cantidades, materiales y el modelo.
- El generador sin conexión a partir de un programa sigue donde estaba, para trabajar sin la IA.
- La lista completa de cambios de cada versión: [[cmd:help.whats_new]].
