# Parámetros
@tags parámetros, propiedades, parámetros de proyecto, campos, parameters, properties, project parameters, fields
@context mgr.params mgr.project_params
@commands mgr.params mgr.project_params mgr.types
@see families query_bulk schedules

Los parámetros contienen los datos de los elementos: dimensiones, materiales, marcas. Los parámetros de familia pertenecen al tipo; los parámetros de proyecto añaden campos compartidos a muchas categorías a la vez.

## steps
1. Selecciona un elemento: el panel de propiedades muestra sus parámetros divididos en instancia y tipo.
2. Los parámetros de tipo se editan en la ventana [[cmd:mgr.params]] (`PA`): el cambio se aplica a todos los elementos del tipo.
3. Un parámetro compartido para categorías (p. ej., "Resistencia al fuego"): [[cmd:mgr.project_params]] (`PJ`): nombre, tipo de dato, categorías.
4. Un parámetro nuevo está disponible de inmediato en tablas de planificación, filtros y consultas.
5. Rellena los valores en las propiedades, en una tabla de planificación o de forma masiva mediante `.xlsx` ([[topic:xlsx_sync]]).
6. Para condiciones y ediciones masivas usa [[topic:query_bulk]].

## keys
- `PA` - parámetros de familia, `PJ` - parámetros de proyecto
- `Ctrl+Z` - deshacer

## tips
- Elige el tipo de dato (número, longitud, texto, sí/no) desde el principio: cambiarlo después es más difícil.
- Una edición de tipo es una sola operación de deshacer.
