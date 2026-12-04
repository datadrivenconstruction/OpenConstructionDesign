# Decken und Platten
@tags Boden, Geschossdecke, Platte, Schichten, Decke
@context arch.floor str.slab sel:floor
@commands arch.floor str.slab ctx.floor.shape mass.slab_by_face
@see shape_edit openings_shafts roofs

Eine Geschossdecke ist ein geschichtetes Element mit Kontur, Dicke und Typ. Eine architektonische Decke wird mit `FL` erzeugt, eine Tragwerksplatte mit `SB`.

## steps
1. `FL` ([[cmd:arch.floor]]) oder `SB` ([[cmd:str.slab]]) eingeben.
2. In einen geschlossenen Wandzug klicken - die Kontur wird automatisch erkannt. `Space` schaltet um: nach Achsen / nach Innenflächen (die Vorschau zeigt die Fläche).
3. Oder die Kontur punktweise zeichnen und dabei Längen eingeben.
4. Im Optionsbereich Typ und Geschoss wählen; der Höhenversatz wird in den Eigenschaften festgelegt.
5. Mit `Enter` abschließen; die Decke erscheint in allen Ansichten und in den Mengen.
6. Bereits vorhandene Decken (aus dem Beispiel, IFC oder einem Formular) werden mit [[topic:shape_edit]] bearbeitet.

## keys
- `FL` - Decke, `SB` - Tragwerksplatte
- `Space` - nach Achsen / nach Flächen
- `Enter` - abschließen, `Esc` - beenden
- `Backspace` - letzten Punkt entfernen

## tips
- Deckenöffnungen stehen in [[topic:openings_shafts]]; Schächte schneiden jede Decke, die sie durchqueren.
- Eine Decke auf einer Baukörperfläche: [[cmd:mass.slab_by_face]] ([[topic:mass_by_face]]).
