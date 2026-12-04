# Grupos y anclaje
@tags grupo, anclar, fijar, bloquear, group, pin, lock
@context mod.group mod.ungroup mod.pin mod.unpin
@commands mod.group mod.ungroup mod.pin mod.unpin
@see modify selection

Un grupo une elementos para que se muevan y copien juntos. El anclaje protege un elemento frente a movimientos accidentales.

## steps
1. Selecciona elementos y pulsa `Ctrl+G` ([[cmd:mod.group]]) para crear un grupo.
2. Un grupo se mueve y se copia como una unidad (`MV`, `CO`).
3. Desagrupar: `Ctrl+Shift+G` ([[cmd:mod.ungroup]]).
4. Anclar: `PN` ([[cmd:mod.pin]]): el elemento no se puede mover ni eliminar por accidente.
5. Desanclar: `UP` ([[cmd:mod.unpin]]).
6. Los elementos anclados son visibles en el filtro de selección: `SX` ([[topic:selection]]).

## keys
- `Ctrl+G` - agrupar, `Ctrl+Shift+G` - desagrupar
- `PN` - anclar, `UP` - desanclar
- `Ctrl+Z` - deshacer

## tips
- Ancla las rejillas de ejes, los niveles y las referencias subyacentes justo después de configurarlos.
- Un grupo es adecuado para detalles típicos que se repiten en las plantas.
- El anclaje no impide cambiar los parámetros de un elemento.
