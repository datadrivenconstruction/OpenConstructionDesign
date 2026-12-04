# IFC importieren
@tags IFC, IFCZIP, Import, Austausch, BIM
@commands file.open mgr.links data.export_ifc
@see import_rvt export linked_models

IFC ist ein offenes Austauschformat. Der Editor liest IFC2X3, IFC4X1/X2/X3 und IFCZIP-Archive. Jedes Produkt mit Geometrie wird zu einem nativen Element oder einem bearbeitbaren Mesh.

## steps
1. Die Datei mit `Ctrl+O` ([[cmd:file.open]]) oder "Datei > Import..." öffnen und `.ifc` oder `.ifczip` wählen.
2. Die gesamte Datei wird auf einmal als eine Operation importiert (ein `Ctrl+Z` entfernt sie); der Bericht im Fenster "Import" listet auf, was erzeugt wurde.
3. Der Bericht zählt Geschosse, Wände, Öffnungen, Decken, Räume, Raster, Vorhangfassaden und Bauteile; nicht übernommene Arten stehen als "nicht übernommen: Art xN" in der Liste.
4. Hat die Datei keine Geschosse, wird ein Standardgeschoss erstellt. Ein erneuter Import aktualisiert in diesem Build keine Elemente.
5. Den Bericht und das Warnungsfenster prüfen ([[topic:warnings]]).
6. Um eine IFC als schreibgeschützten Hintergrund zu behalten, als verknüpftes Modell hinzufügen: [[topic:linked_models]].

## keys
- `Ctrl+O` - öffnen / importieren

## tips
- IFC-Export: [[topic:export]].
