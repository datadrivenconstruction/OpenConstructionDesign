# Tastenkürzel und Mnemonik
@tags Tastenkürzel, Mnemonik, Tastenbelegung, Hotkeys, Layout
@context mgr.keymap app.repeat
@commands mgr.keymap app.repeat app.where_is
@see command_palette interface

Befehle werden durch zwei nacheinander getippte lateinische Buchstaben (Mnemonik) oder `Ctrl`-Kombinationen aufgerufen. Einzelne Buchstaben starten nie Befehle, daher gibt es keine Konflikte.

## steps
1. Eine Ansicht fokussieren und zwei Buchstaben tippen: `WA` - Wand, `DO` - Tür, `MV` - verschieben. Die Zeitspanne zwischen den Buchstaben beträgt 0,8 s.
2. Bei anderen Tastaturlayouts funktionieren dieselben physischen Tasten.
3. Der erste Buchstabe wird in der Statusleiste angezeigt; innerhalb eines Befehls sind einzelne Tasten Schrittoptionen (`Tab`, `Space`, `C`, `A`).
4. Strg-Kombinationen: `Ctrl+Z` rückgängig, `Ctrl+Y` wiederholen, `Ctrl+K` Palette, `Ctrl+E` Export nach XLSX, `Ctrl+A` alles wählen, `Ctrl+3` 3D, `Ctrl+0` einpassen.
5. Das Fenster der Tastenbelegung `KS` ([[cmd:mgr.keymap]]) listet alle Kürzel auf.
6. Befehl benötigt, Taste vergessen? [[topic:command_palette]].

## keys
- `Ctrl+Z` / `Ctrl+Y` - rückgängig / wiederholen
- `Ctrl+K` - Palette
- `Ctrl+0` - einpassen, `Ctrl+3` - 3D, `Ctrl+PageUp/PageDown` - Geschosse
- `Esc` - einen Schritt zurück

## tips
- Die Mnemonik-Tabelle wird auf Eindeutigkeit und auf Konflikte mit Systemkürzeln getestet.
- Die Mnemonik jedes Befehls wird in der Palette und im Tooltip der Multifunktionsleiste angezeigt.
