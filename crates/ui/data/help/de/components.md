# Bauteile: Möbel und Ausstattung
@tags Bauteil, Möbel, Ausstattung, Familie, Sanitärobjekt
@context arch.component sel:comp
@commands arch.component mod.change_type mgr.library
@see families doors_windows

Ein Bauteil ist ein platzierbares Bibliothekselement: Möbel, Sanitärobjekte, Ausstattung. Es kann auf einem Boden oder an einer Wand stehen (auch gespiegelt).

## steps
1. `CM` ([[cmd:arch.component]]) eingeben.
2. Im Optionsbereich Familie und Typ wählen ([[topic:families]]).
3. Mit dem Cursor über die Zielstelle fahren: Die Vorschau zeigt die endgültige Geometrie.
4. `Space` dreht das Bauteil um 90 Grad; `Tab` schaltet die Fänge um (Wand, Boden, Raster).
5. Zum Platzieren klicken; der Befehl bleibt aktiv - weiter platzieren, `Esc` beendet. Ein Bauteil benötigt eine Familie in der Bibliothek, sonst meldet das Werkzeug dies.
6. Ein gewähltes Bauteil hat Griffe zum Drehen und Verschieben; den Typ mit `CY` ändern ([[cmd:mod.change_type]]).

## keys
- `CM` - Bauteil
- `Space` - um 90 Grad drehen
- `Tab` - Fang, `Esc` - beenden
- `CY` - Typ ändern

## tips
- Bauteile gehören zur Kategorie "Bauteile" der Abfragen und der Listentabelle.
- Das Gesuchte nicht gefunden? Eine Familie in die Bibliothek laden ([[cmd:mgr.library]]).
