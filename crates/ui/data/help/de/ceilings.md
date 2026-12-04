# Unterdecken
@tags Unterdecke, abgehängte Decke, Öffnung
@context arch.ceiling arch.ceiling_opening
@commands arch.ceiling arch.ceiling_opening
@see rooms_areas floors openings_shafts

Eine Unterdecke ist ein flaches, geschichtetes Bauteil in einer bestimmten Höhe über einem Geschoss. Sie wird meist aus einer Raumkontur erzeugt.

## steps
1. `CG` ([[cmd:arch.ceiling]]) eingeben.
2. In einen geschlossenen Wandzug klicken (die Kontur wird automatisch erkannt; der Wandzug unter dem Cursor wird hervorgehoben) oder eine Kontur punktweise zeichnen; ein Klick nahe dem ersten Punkt schließt sie.
3. In der Optionsleiste den Deckentyp und die Höhe über dem Geschoss wählen (standardmäßig 2.7 m).
4. Eine von Hand gezeichnete Kontur wird mit `Enter` abgeschlossen (mindestens 3 Punkte).
5. Eine Aussparung in der Decke (Luke, Leuchte, Schacht) - [[cmd:arch.ceiling_opening]]: Kontur zeichnen.
6. Die Decke im Schnitt prüfen: Sie wird in ihrer eigenen Höhe dargestellt.

## keys
- `CG` - Unterdecke
- `Enter` - abschließen; `Esc` - eingegebene Punkte löschen, zweites `Esc` - beenden
- `Backspace` - letzten Punkt entfernen
- `Ctrl+Z` - rückgängig

## tips
- Ein Schacht schneidet die Decken auf seinem Weg automatisch aus ([[topic:openings_shafts]]).
- Die Deckenhöhe in den Eigenschaften ändern - mehrere Decken wählen und den gemeinsamen Wert auf einmal ändern.
