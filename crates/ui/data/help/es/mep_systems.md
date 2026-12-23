# Sistemas, trazado automático, comprobaciones
@tags sistema, trazado automático, conectividad, comprobación, system, auto-route, connectivity, check
@context mep.system mep.route mep.check_system
@commands mep.system mep.route mep.check_system mep.connect view.services_3d
@see mep mep_equipment clash

Un sistema agrupa equipos y trazados con un mismo fin (ventilación, calefacción, agua). El trazado automático tiende un recorrido entre dos puntos y la comprobación encuentra las interrupciones.

## steps
1. Selecciona equipos y trazados y pulsa `SY` ([[cmd:mep.system]]): se crea un sistema; define su nombre y tipo.
2. Traza una ruta automáticamente: `RU` ([[cmd:mep.route]]): elige los puntos inicial y final o los conectores.
3. Comprueba el resultado en planta y 3D; ajusta con los tiradores si es necesario.
4. `CS` ([[cmd:mep.check_system]]): comprobación de conectividad: encuentra extremos sin conectar y segmentos aislados.
5. Corrige los problemas (`CN`, [[cmd:mep.connect]]) y vuelve a comprobar.
6. Ejecuta la detección de interferencias con la estructura: [[topic:clash]].

## keys
- `SY` - sistema, `RU` - trazado automático, `CS` - comprobar
- `CN` - conectar
- `Esc` - salir

## tips
- [[cmd:view.services_3d]] muestra los sistemas con sus colores y el edificio como una sombra pálida, por plantas si lo prefieres; el mismo botón está en el navegador de sistemas.
- El trazado automático evita los obstáculos, pero revisa la geometría final.
- Los sistemas se pueden usar en tablas de planificación y filtros de visibilidad.
- Los sistemas interrumpidos aparecen en la lista de advertencias ([[topic:warnings]]).
- Un equipo con dos conexiones en línea corta el tramo en el que se coloca y queda dentro de él. Un equipo apoyado sobre patas solo toma en planta un tramo a menos de 0,5 m de la altura de sus conexiones. Bombas, ventiladores y válvulas antirretorno siguen el sentido del flujo si una fuente lo indica; si no, compruébelo.
- Al mover, girar o sustituir un equipo o accesorio, los tramos unidos lo siguen. No se comprueban interferencias al seguir y las copias no quedan conectadas: revise las interferencias y conecte las copias usted mismo.
