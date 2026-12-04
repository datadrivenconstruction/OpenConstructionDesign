# Atajos y mnemónicos
@tags atajos, mnemónicos, teclas, teclas rápidas, distribución, shortcuts, mnemonics, keymap, hotkeys, layout
@context mgr.keymap app.repeat
@commands mgr.keymap app.repeat app.where_is
@see command_palette interface

Los comandos se invocan con dos letras latinas escritas seguidas (mnemónico) o con combinaciones de `Ctrl`. Las letras sueltas nunca lanzan comandos, así que no hay conflictos.

## steps
1. Da el foco a una vista y escribe dos letras: `WA` - muro, `DO` - puerta, `MV` - mover. El tiempo de espera entre letras es de 0,8 s.
2. En otras distribuciones de teclado funcionan las mismas teclas físicas.
3. La primera letra se muestra en la barra de estado; dentro de un comando, las teclas sueltas son opciones del paso (`Tab`, `Space`, `C`, `A`).
4. Combinaciones con Ctrl: `Ctrl+Z` deshacer, `Ctrl+Y` rehacer, `Ctrl+K` paleta, `Ctrl+E` exportar a XLSX, `Ctrl+A` seleccionar todo, `Ctrl+3` 3D, `Ctrl+0` encajar.
5. La ventana del mapa de teclas `KS` ([[cmd:mgr.keymap]]) lista todos los atajos.
6. ¿Necesitas un comando pero olvidaste la tecla? [[topic:command_palette]].

## keys
- `Ctrl+Z` / `Ctrl+Y` - deshacer / rehacer
- `Ctrl+K` - paleta
- `Ctrl+0` - encajar, `Ctrl+3` - 3D, `Ctrl+PageUp/PageDown` - niveles
- `Esc` - retroceder un paso

## tips
- La tabla de mnemónicos se prueba para comprobar su unicidad y la ausencia de conflictos con los atajos del sistema.
- El mnemónico de cada comando se muestra en la paleta y en la información emergente de la cinta.
