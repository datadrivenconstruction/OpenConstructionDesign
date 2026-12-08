# Einheiten und Längeneingabe
@tags Einheiten, metrisch, imperial, Fuß, Zoll, Eingabe
@context mgr.units
@commands mgr.units mgr.settings
@see dimensions walls xlsx_sync

Einheiten bestimmen, wie Längen, Flächen und Winkel angezeigt und eingegeben werden. Metrische und imperiale Systeme werden unterstützt; die Eingabe ist unabhängig vom gewählten System in beiden möglich.

## steps
1. `UN` ([[cmd:mgr.units]]) öffnet den Dialog Projekteinheiten: metrisch oder imperial wählen, Beispiel für Länge, Fläche und Volumen ansehen; OK wendet die Wahl als ein Rückgängig-Schritt auf das ganze Projekt an, Abbrechen oder Esc ändert nichts. Die Genauigkeit bleibt in den Einstellungen.
2. Längen ohne Auswahl eines Feldes in die Cursor-Eingabe tippen: `3500`, `3.5m`, `350cm`, `12'6"`.
3. Eingegebene Längen akzeptieren ein Einheitensuffix; ein relativer Versatz vom letzten Punkt ist `@dx;dy`. Ausdrücke wie `3000+150` werden nicht ausgewertet.
4. Eine Zahl ohne Einheit wird in Projekteinheiten gelesen.
5. In Listen und `.xlsx` kann die Einheit in der Spaltenüberschrift angegeben werden ([[topic:xlsx_sync]]).
6. Die Anzeige folgt überall dem gewählten System: Statuszeile, Bemaßungen und Eigenschaftenbereich.

## keys
- Ziffern und `. , ' " @` gehen direkt in die Eingabezeile
- `Enter` - Zahl übernehmen, `Esc` - löschen
- `Backspace` - ein Zeichen löschen

## tips
- Zahlen direkt beim Zeichnen eingeben: `WA`, klicken, `3500`, `Enter`.
- Einheitenbuchstaben (`m`, `cm`, `ft`) werden nur nach einer Zahl akzeptiert.
- Das Ändern der Einheiten ändert nicht das Modell, nur die Anzeige.
