# Deckenkontur und -form
@tags Kontur, Gefälle, Deckenform, Skizze, Unterelemente
@context ctx.floor.shape ctx.floor.sketch
@commands ctx.floor.shape ctx.floor.sketch arch.floor
@see floors roofs openings_shafts

Eine Decke kennt zwei Arten der Bearbeitung: Kontur (Begrenzungsskizze) und Form (Höhen einzelner Eckpunkte und Kanten - so entstehen Gefälle und Abläufe).

## steps
1. Die Decke wählen.
2. [[cmd:ctx.floor.sketch]] ("Begrenzung bearbeiten") bearbeitet die Begrenzung: Eckpunkte, Bögen, Ellipse und Spline; Löcher sind innere Konturen.
3. [[cmd:ctx.floor.shape]] ("Unterelemente ändern") zeigt Griffe an Eckpunkten und Kanten.
4. Einen Griff ziehen oder eine Höhe eingeben: Sie wird ab der Deckenhöhe gemessen (`+50`, `-20`).
5. Für ein flaches Gefälle zwei Eckpunkte an einer Seite anheben; für einen Ablauf einen inneren Eckpunkt absenken.
6. Mit `Enter` abschließen; `Esc` bricht die aktuelle Bearbeitung ab.

## keys
- `Enter` - anwenden
- `Esc` - unfertige Bearbeitung abbrechen
- `Tab` - nächster Eckpunkt oder nächste Kante
- `Ctrl+Z` - rückgängig

## tips
- Die Form wird an realen Volumenkörpern berechnet: Das Gefälle zeigt sich in Schnitten, Mengen und IFC.
- Schließt sich eine Skizzenseite nicht, hebt der Editor sie rot hervor und erklärt den Grund.
- Skizzenbasierte Öffnungen stehen in [[topic:openings_shafts]].
