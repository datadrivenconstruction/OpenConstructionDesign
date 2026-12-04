# Export: IFC, glTF, STL, OBJ, PDF, xlsx
@tags Export, IFC, glTF, PDF, xlsx, Austausch
@context data.export_ifc data.export_gltf
@commands data.export_ifc data.export_gltf data.export_pdf data.export_xlsx
@see printing xlsx_sync import_ifc

Das Modell wird in offene Formate exportiert: IFC für den Austausch zwischen BIM-Werkzeugen, glTF für Betrachtung und Visualisierung, PDF/SVG für Planblätter, `.xlsx` für Listen.

## steps
1. IFC: `IF` ([[cmd:data.export_ifc]]) - Version und Umfang wählen (gesamtes Projekt oder Auswahl).
2. glTF: `XG` ([[cmd:data.export_gltf]]) - das gesamte Modell, alle Geschosse, mit Element-IDs und Eigenschaften in den Node-Extras. Was in der 3D-Ansicht ausgeblendet oder geschnitten ist, wird ebenfalls exportiert.
   STL: `XS` ([[cmd:data.export_stl]]) und OBJ: `XO` ([[cmd:data.export_obj]]) - das gesamte Modell oder die Auswahl, in Metern oder Millimetern. OBJ schreibt daneben eine `.mtl`-Datei, eine Gruppe je Element, benannt nach seiner ID.
3. Planblätter als PDF/SVG: `XP` ([[cmd:data.export_pdf]]) - [[topic:printing]].
4. Tabelle: Menü "Datei > Nach XLSX exportieren..." und das Menü der Listentabelle ".xlsx-Export" - [[topic:xlsx_sync]].
5. Im Speichern-Dialog einen Dateinamen wählen; die Statuszeile meldet das Ergebnis.
6. Zur Kontrolle das Ergebnis in einem Fremdprogramm öffnen oder zurückimportieren ([[topic:import_ifc]]).

## keys
- `XP` - PDF/SVG

## tips
- Vor der Übergabe die Warnungsprüfung ausführen: [[topic:warnings]].
- Wände, Öffnungen, Decken, Räume und Vorhangfassaden werden als native IFC-Klassen exportiert.
