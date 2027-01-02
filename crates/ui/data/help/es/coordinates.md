# Coordenadas y georreferenciación
@tags coordenadas, georreferenciación, origen, norte verdadero, coordinates, georeference, origin, true north
@context mgr.coords
@commands mgr.coords mgr.project_info site.survey_point
@see linked_models topography units

Las coordenadas vinculan el proyecto con el mundo exterior: origen compartido, rotación respecto al norte, posición en el emplazamiento. Son necesarias para los vínculos y el intercambio.

## steps
1. Abre `GC` ([[cmd:mgr.coords]]).
2. Define el origen del proyecto y el ángulo de rotación respecto al norte.
3. Introduce las coordenadas y la cota del punto base (en metros o en unidades del proyecto).
4. Confirma: los modelos de fondo y las referencias subyacentes se desplazan según la configuración.
5. Para los modelos vinculados usa el mismo origen: [[topic:linked_models]].
6. Información del proyecto (nombre, dirección): [[cmd:mgr.project_info]].
7. Puntos conocidos: [[cmd:site.survey_point]]. Elija un punto del modelo, escriba su este, norte y altura reales y después el ángulo al norte o un segundo punto; la ventana muestra el error restante. El modelo no se mueve e IFC incluye los puntos.
8. Un archivo vinculado con otras coordenadas indica a qué distancia está de su lugar; «Alinear por coordenadas» lo lleva allí.

## keys
- `GC` - coordenadas
- `Esc` - cerrar la ventana
- `Ctrl+Z` - deshacer

## tips
- Define la georreferenciación antes de empezar a trabajar: un desplazamiento posterior afecta a todos los vínculos.
- Unidades y precisión: [[topic:units]].
- Las coordenadas se tienen en cuenta al exportar a IFC.
