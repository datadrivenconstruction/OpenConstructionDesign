# Deshacer e historial
@tags deshacer, rehacer, historial, diario, undo, redo, history, journal
@context edit.undo edit.redo app.history
@commands edit.undo edit.redo app.history
@see autosave modify

Cada acción se escribe en el diario del modelo: un gesto, una entrada. Deshacer y rehacer no tienen límite de pasos, y el trabajo confirmado nunca se pierde.

## steps
1. `Ctrl+Z` ([[cmd:edit.undo]]): deshacer; `Ctrl+Y` o `Ctrl+Shift+Z` ([[cmd:edit.redo]]): rehacer.
2. Dentro de un gesto sin terminar, `Ctrl+Z` descarta todo el borrador (los puntos introducidos) y el diario no se toca; `Backspace` quita solo el dígito escrito.
3. Cuando no queda nada por deshacer, la línea de estado lo indica.
4. Cada operación completada es un paso de deshacer, incluidas las masivas.
5. Una importación de `.xlsx`, un cambio de tipo y una consulta con `->` se deshacen en un solo paso.
6. Guardado y autoguardado: [[topic:autosave]].

## keys
- `Ctrl+Z` - deshacer, `Ctrl+Y` / `Ctrl+Shift+Z` - rehacer
- `Backspace` - borrar el dígito escrito (nunca elimina elementos)

## tips
- Una acción nueva tras deshacer descarta la rama de rehacer.
- Todo lo eliminado se puede recuperar con deshacer; el editor nunca elimina tus archivos por sí mismo.
