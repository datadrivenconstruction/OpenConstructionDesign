# DWG und DXF importieren
@tags DWG, DXF, Zeichnung, Unterlage, CAD, Import
@context mgr.import_cad
@commands mgr.import_cad mgr.import_pdf mod.measure
@see import_pdf units levels

Eine `.dwg`- oder `.dxf`-Zeichnung wird als Unterlage auf einem Geschoss platziert: Wände und Raster lassen sich darüber nachzeichnen. Blöcke (INSERT) werden aufgelöst; DXF ab R2000 wird gelesen.

## steps
1. `IC` ([[cmd:mgr.import_cad]]) oder `Ctrl+O` ausführen - das Fenster "Import"; die Datei wählen (mehrere Dateien lassen sich gleichzeitig platzieren, jede auf einem eigenen oder einem neuen Geschoss).
2. Im Fenster "Zeichnung importieren" die Einheiten festlegen (automatisch aus der Datei, mm, cm, m, Zoll, Fuß): Eine Abweichung macht alles hundertfach größer oder kleiner.
3. Den Ursprung wählen: wie in der Datei, untere linke Ecke auf (0, 0) oder an der ersten Zeichnung ausgerichtet; bei Bedarf einen X- / Y-Versatz in Metern ergänzen, dann "Platzieren".
4. Ein bekanntes Maß mit dem Messbefehl `MS` ([[cmd:mod.measure]]) an der Unterlage prüfen, um den Maßstab zu kontrollieren.
5. Wände (`WA`) und Raster (`GR`) über der Unterlage nachzeichnen; die Fänge arbeiten auf ihren Linien. Der Bereich "Layer..." hat außerdem einen Nachzeichnen-Modus: auf eine Linie klicken, um eine Wand des aktuellen Typs zu erhalten.
6. Im Bereich "Layer..." lassen sich die Zeichnung und ihre Layer ein- und ausschalten, halbtransparent darstellen, verschieben / drehen / kopieren und entfernen.

## keys
- `IC` - DWG/DXF importieren
- `IC` - DWG/DXF importieren (erneut)
- `Tab` - Fänge umschalten, auch Linien der Unterlage

## tips
- Bei der Einheit "automatisch" wird der Maßstab aus dem Dateikopf gelesen; durch Messen eines bekannten Maßes prüfen.
- Das Fenster "Zeichnung -> BIM..." erkennt Wände und andere Elemente aus der Zeichnung, mit Vorschau und Blockregeln.
- Eine Raster- oder Vektorseite einer `.pdf` wird gesondert platziert: [[topic:import_pdf]].
