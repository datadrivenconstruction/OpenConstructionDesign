# Modelos vinculados
@tags vínculo, referencia externa, modelo externo, modelo vinculado, link, xref, external model, linked model
@context mgr.links
@commands mgr.links view.diff
@see import_rvt import_ifc checks_compare

Un vínculo adjunta un modelo externo (`.rvt`, `.ifc`, `.dwg`) como fondo de solo lectura: lo ves, te ajustas a él y ejecutas detecciones de interferencias, pero no lo editas.

## steps
1. Abre `LK` ([[cmd:mgr.links]]) y añade un archivo.
2. Define la posición: coordenadas compartidas, origen o un punto.
3. Activa la visibilidad del vínculo en las vistas que necesites.
4. Ajústate a sus líneas y caras al construir tus propios elementos.
5. Cuando cambie el archivo original, recarga el vínculo y compara versiones: [[cmd:view.diff]].
6. Elimina el vínculo cuando ya no sea necesario: el modelo del proyecto no cambia.

## keys
- `LK` - modelos vinculados
- `Tab` - ajustar a elementos del vínculo
- `Esc` - salir

## tips
- Los vínculos no forman parte de tus tablas de planificación, pero participan en la detección de interferencias ([[topic:clash]]).
- Para un origen compartido usa la georreferenciación: [[topic:coordinates]].
- Un vínculo pesado ralentiza una vista: desactívalo donde no sea necesario.
