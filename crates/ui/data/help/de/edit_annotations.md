# Maße und Beschriftungen von Hand bearbeiten
@tags Maß, Beschriftung, Führungslinie, Höhenmarke, ausrichten, Text verschieben
@commands ann.dim ann.tag ann.spot_elev edit.undo
@see dimensions tags_text snaps

Vom Programm gesetzte Maße, Beschriftungen und Höhenmarken lassen sich im Auswahlmodus von Hand verschieben.

## steps
1. Eine Beschriftung drücken, um sie auszuwählen, und ihren Kopf ziehen; verlässt er das Bauteil, erscheint eine Führungslinie. Mit dem Knickgriff wird sie abgeknickt.
2. `Shift` fügt der Auswahl Beschriftungen hinzu; sie bewegen sich gemeinsam und lassen sich über das Menü ausrichten.
3. Ein mit [[cmd:ann.dim]] erstelltes Maß: Text oder Linie ziehen. Das Menü wechselt die Seite, fügt einen Punkt hinzu oder entfernt ihn und löscht ein Segment.
4. Höhenmarken werden ebenso verschoben und über das Menü an den automatischen Platz zurückgesetzt.
5. Jede Änderung ist ein Schritt: [[cmd:edit.undo]] nimmt sie zurück.

## keys
- Rechtsklick oder `Shift+F10` - Menü
- `Shift` + Klick - zur Auswahl hinzufügen
- `Esc` - abbrechen

## tips
- Ein Projekt mit einem von Hand bearbeiteten Maß braucht 2.1.1 oder neuer.
