# Rejillas de ejes y planos de referencia
@tags rejilla, ejes, plano de referencia, referencia, grid, axes, reference plane, datum
@context arch.grid arch.grid_pick str.grid mgr.grid arch.refplane str.refplane
@commands arch.grid str.grid mgr.grid arch.refplane str.refplane str.at_grids
@see columns_beams levels snaps

Las rejillas de ejes son la base de la coordinación: las columnas y vigas van a las intersecciones y las cotas se toman de las líneas de la rejilla. Los planos de referencia son líneas auxiliares a las que puede ajustarse la construcción.

## steps
1. Ejecuta [[cmd:arch.grid]] (`GR`) o [[cmd:mgr.grid]] (`GD`): elige el inicio y el final de una línea de eje.
2. Una línea de eje es una herramienta de dos puntos: tras el punto final empieza de nuevo la siguiente línea (salvo que "Cadena" esté activada en la barra de opciones). Escribe una longitud para fijar el punto final.
3. Las marcas de los ejes se nombran automáticamente: letras para las líneas horizontales, números para las verticales; una marca se cambia en las propiedades.
4. Una línea auxiliar: [[cmd:arch.refplane]] (`RP`): los muros y componentes pueden ajustarse a ella.
5. Columnas en todas las intersecciones: [[cmd:str.at_grids]] ([[topic:columns_beams]]).
6. Las restricciones de alineación y bloqueo se definen en una línea de eje seleccionada, en el panel de restricciones.

## keys
- `GR` / `GD` - línea de eje, `RP` - plano de referencia
- `Esc` - borrar los puntos introducidos, una segunda `Esc` - salir

## tips
- Las extensiones y marcas de las líneas de eje son independientes en cada vista: arrastra los tiradores de los extremos en la planta que necesites.
- Las rejillas de ejes se muestran en todas las plantas y secciones que cortan su altura.
- Las cotas angulares y radiales a partir de rejillas están en [[topic:dimensions]].
