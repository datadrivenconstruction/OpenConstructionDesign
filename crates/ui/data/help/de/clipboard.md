# Zwischenablage
@tags Zwischenablage, kopieren, einfügen, ausschneiden
@context edit.cut edit.copy edit.paste edit.paste_aligned mod.cut mod.copy_clip mod.paste
@commands edit.cut edit.copy edit.paste edit.paste_aligned mod.cut mod.copy_clip mod.paste
@see modify selection

Elemente lassen sich in die Zwischenablage kopieren und in andere Ansichten, Geschosse und Projekte einfügen. Das Einfügen behält die relativen Positionen bei.

## steps
1. Elemente wählen.
2. Kopieren - `Ctrl+C` ([[cmd:edit.copy]]); ausschneiden - `Ctrl+X` ([[cmd:edit.cut]]).
3. Einfügen - `Ctrl+V` ([[cmd:edit.paste]]): Die Vorschau folgt dem Cursor, auf die gewünschte Stelle klicken.
4. Ausgerichtet einfügen - `Ctrl+Shift+V` ([[cmd:edit.paste_aligned]]): praktisch zum Kopieren in ein anderes Geschoss.
5. Die Befehle der Multifunktionsleiste [[cmd:mod.copy_clip]], [[cmd:mod.cut]], [[cmd:mod.paste]] bewirken dasselbe.
6. Nach dem Einfügen Verbindungen und Geschossbindungen prüfen.

## keys
- `Ctrl+C` `Ctrl+X` `Ctrl+V`
- `Ctrl+Shift+V` - ausgerichtet einfügen
- `Ctrl+Z` - rückgängig

## tips
- Für eine Kopie innerhalb einer Ansicht ist `CO` oder `Ctrl`+Ziehen einfacher ([[topic:modify]]).
- Beim Einfügen in ein anderes Geschoss bleibt die Anordnung erhalten, die Höhen ergeben sich aus dem Geschoss.
- Das Einfügen ist ein Eintrag im Verlauf.
