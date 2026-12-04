# Portapapeles
@tags portapapeles, copiar, pegar, cortar, clipboard, copy, paste, cut
@context edit.cut edit.copy edit.paste edit.paste_aligned mod.cut mod.copy_clip mod.paste
@commands edit.cut edit.copy edit.paste edit.paste_aligned mod.cut mod.copy_clip mod.paste
@see modify selection

Los elementos se pueden copiar al portapapeles y pegar en otras vistas, niveles y proyectos. Al pegar se conservan las posiciones relativas.

## steps
1. Selecciona elementos.
2. Copia con `Ctrl+C` ([[cmd:edit.copy]]); corta con `Ctrl+X` ([[cmd:edit.cut]]).
3. Pega con `Ctrl+V` ([[cmd:edit.paste]]): la vista previa sigue al cursor; haz clic en el lugar.
4. Pegar alineado con `Ctrl+Shift+V` ([[cmd:edit.paste_aligned]]): práctico para copiar a otro nivel.
5. Los comandos de la cinta [[cmd:mod.copy_clip]], [[cmd:mod.cut]], [[cmd:mod.paste]] hacen lo mismo.
6. Tras pegar, comprueba las uniones y las vinculaciones a niveles.

## keys
- `Ctrl+C` `Ctrl+X` `Ctrl+V`
- `Ctrl+Shift+V` - pegar alineado
- `Ctrl+Z` - deshacer

## tips
- Para una copia dentro de una vista, `CO` o arrastrar con `Ctrl` es más sencillo ([[topic:modify]]).
- Al pegar en otro nivel se conserva la disposición; las alturas provienen del nivel.
- Un pegado es una sola entrada del historial.
