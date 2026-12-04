# Befehlspalette und Suche
@tags Palette, Suche, finden, Befehl, wo ist
@context app.palette app.where_is app.find
@commands app.palette app.where_is app.find app.repeat
@see shortcuts query_bulk interface

Die Palette `Ctrl+K` findet alles: Befehle, Ansichten, Geschosse, Elemente, Parameter und Abfragen. Sie zeigt für jeden Befehl den Pfad in der Multifunktionsleiste und die Taste.

## steps
1. `Ctrl+K` ([[cmd:app.palette]]) drücken oder auf das Suchfeld in der oberen Leiste klicken und einen Namen eintippen: Ein beliebiges Wort genügt.
2. Ein Ergebnis mit den Pfeiltasten wählen, `Enter` führt es aus. Der Befehl wird mit der aktuellen Auswahl ausgeführt.
3. Eine Abfrage wie `doors width>900` listet Elemente auf, und `->` ändert sie ([[topic:query_bulk]]).
4. `Ctrl+Shift+K` ([[cmd:app.where_is]]) - "Wo ist...": Einen bekannten Begriff in eigenen Worten beschreiben, und der Editor zeigt den passenden Befehl.
5. `Ctrl+F` ([[cmd:app.find]]) öffnet das Suchfenster mit dem Suchfeld; `Ctrl+H` ([[cmd:edit.find_replace]]) blendet die Zeile "Ersetzen" ein. "Alle Treffer wählen" wählt die gefundenen Elemente. Elemente, Ansichten und Parameter lassen sich über diese Palette nach Namen finden.
6. Den letzten Befehl wiederholen - [[cmd:app.repeat]].

## keys
- `Ctrl+K` - Palette
- `Ctrl+Shift+K` - "Wo ist..."
- `Ctrl+F` - Text suchen
- `Ctrl+H` - Text suchen und ersetzen
- `Ctrl+P` - zu Ansicht wechseln

## tips
- Die Palette listet auch Elemente, Ansichten, Geschosse und gespeicherte Projektfilter.
- Zuletzt verwendete Befehle stehen oben.
