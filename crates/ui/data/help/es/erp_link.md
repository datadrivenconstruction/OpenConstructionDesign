# Conexión con el ERP
@tags ERP, revisión, publicar, enviar, comprobación, conexión, paquete, link, publish
@context erp.panel erp.check
@commands erp.panel erp.check
@see export files_projects web_editor

La página ERP del panel derecho muestra qué está listo para el ERP, qué falta, qué cambió desde el último envío y qué se enviaría. Los precios y las obras existen solo en el ERP.

## steps
1. Abra la página: [[cmd:erp.panel]] (`Ctrl+Alt+E`) o la pestaña ERP del panel derecho.
2. Compruebe el modelo: [[cmd:erp.check]] o «Comprobar el modelo». La comprobación trabaja sobre una copia; no se cambia nada y no se envía nada. Un modelo pequeño se comprueba al abrir la página, uno mayor al pulsar el botón.
3. Lea la lista «n de m elementos están listos». Cada elemento indica qué le falta: cantidad, material o clasificación. «Mostrar» selecciona el elemento, «Mostrar los que no están listos» los selecciona todos, «Corregir» arregla un error y un solo deshacer lo revierte.
4. «Cambiado desde el último envío» enumera los elementos añadidos, cambiados y eliminados respecto al último paquete guardado en este equipo.
5. Para conectar, abra el proyecto desde el ERP o abra el archivo `.ddclink` que descargó allí. El editor pregunta primero y guarda la clave de acceso en el almacén de claves del sistema.
6. «Revisar antes de enviar» muestra exactamente qué se envía: la lista de elementos con cantidades y materiales, el archivo del modelo con su geometría 3D y los cambios desde la última revisión con su nota. No se envía nada hasta que pulse Enviar y confirme.
7. Publicar lleva tres clics: el botón ERP del panel derecho, «Revisar antes de enviar» y Enviar. Si el modelo aún no se comprobó, o cambió desde entonces, Revisar lo comprueba primero y abre la lista cuando la comprobación termina sin errores.
8. Bajo el nombre del proyecto la página muestra la última revisión: pendiente de aceptación, aceptada o rechazada, cuándo y quién la envió, cuándo se decidió y el comentario del ERP. «Consultar estado» vuelve a preguntar al ERP; no se envía nada y el bloqueo no cambia. El ERP identifica a quien decide solo por un id de cuenta, así que el editor no muestra su nombre.

## keys
- `Ctrl+Alt+E` - la página ERP

## tips
- Seleccionar elementos en el ERP los selecciona aquí y los encuadra; la línea de estado dice cuántos se encontraron y cuántos no están en este modelo. Seleccionar aquí muestra sus partidas en el ERP; una selección sin elementos del modelo (vistas, notas) se indica.
- Un elemento conserva su identidad en cada revisión, así que el ERP lo reconoce.
- Para enviar, tome el proyecto para editar; si otro usuario lo toma, sus cambios quedan guardados en este equipo.
- Mientras está conectado, el editor avisa al ERP cada 2 minutos de que usted edita. Desconectar o cerrar el programa libera el proyecto.
- La conexión pertenece solo a este proyecto. Abrir otro proyecto la termina, y Guardar como crea una copia sin conexión.
- El envío funciona en el programa de escritorio con conexión al ERP; otras compilaciones solo pueden comprobar. `ddc publish` escribe un paquete de revisión desde la línea de comandos ([[topic:cli_mcp]]).
