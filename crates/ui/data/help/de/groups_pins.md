# Gruppen und Fixierung
@tags Gruppe, fixieren, sperren
@context mod.group mod.ungroup mod.pin mod.unpin
@commands mod.group mod.ungroup mod.pin mod.unpin
@see modify selection

Eine Gruppe verbindet Elemente, sodass sie gemeinsam verschoben und kopiert werden. Das Fixieren schützt ein Element vor versehentlichem Verschieben.

## steps
1. Elemente wählen und `Ctrl+G` ([[cmd:mod.group]]) drücken, um eine Gruppe zu bilden.
2. Eine Gruppe wird als Einheit verschoben und kopiert (`MV`, `CO`).
3. Gruppierung aufheben - `Ctrl+Shift+G` ([[cmd:mod.ungroup]]).
4. Fixieren - `PN` ([[cmd:mod.pin]]): Das Element kann nicht versehentlich verschoben oder gelöscht werden.
5. Fixierung lösen - `UP` ([[cmd:mod.unpin]]).
6. Fixierte Elemente sind im Auswahlfilter sichtbar: `SX` ([[topic:selection]]).

## keys
- `Ctrl+G` - gruppieren, `Ctrl+Shift+G` - Gruppierung aufheben
- `PN` - fixieren, `UP` - Fixierung lösen
- `Ctrl+Z` - rückgängig

## tips
- Raster, Geschosse und Unterlagen direkt nach der Einrichtung fixieren.
- Eine Gruppe eignet sich für typische, in Geschossen wiederholte Details.
- Das Fixieren hindert nicht daran, Elementparameter zu ändern.
