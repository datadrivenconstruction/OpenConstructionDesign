# Austausch mit .xlsx-Tabellen
@tags xlsx, Tabelle, Import, Export, Vorschau, Roundtrip
@context data.import_xlsx data.export_xlsx
@commands data.import_xlsx data.export_xlsx view.schedule
@see schedules query_bulk undo_history

Das Modell lässt sich nach `.xlsx` exportieren, in einem beliebigen Tabellenprogramm bearbeiten und zurückbringen. Vor dem Anwenden wird eine Vorschau der Änderungen gezeigt, und der gesamte Import wird mit einem einzigen `Ctrl+Z` zurückgenommen.

## steps
1. Export: `Ctrl+E` ([[cmd:data.export_xlsx]]), die Registerkarte "Daten" oder das Menü "Datei > Nach XLSX exportieren..." - die Datei wählen (sie wird neben dem Projekt unter dessen Namen angeboten); das Modell wird nach Kategorien geschrieben.
2. Werte in der Datei bearbeiten. Neue Zeilen erzeugen Elemente, entfernte Zeilen können löschen, geänderte Werte bearbeiten.
3. Einheiten können in einer Spaltenüberschrift angegeben werden: `m`, `mm`, `cm`, `ft`, `in`, `ft-in`.
4. Import: "Datei > Aus XLSX importieren..." oder eine `.xlsx` in das Fenster "Import" ziehen. Adressen wie `Sheet!A1` werden erkannt.
5. Die Vorschau prüfen: Chips mit der Anzahl hinzugefügter, geänderter und gelöschter Zeilen, neuen Spalten und Fehlern (ein Filter "Nur Fehler"). Nichts ändert sich, bis "Anwenden" gedrückt wird.
6. "Anwenden" drücken. Das Ergebnis ist eine Operation: `Ctrl+Z` macht alles rückgängig. "Datei > Mit XLSX synchronisieren" liest die verknüpfte Arbeitsmappe erneut und zeigt die Unterschiede.

## keys
- `Ctrl+E` - Export nach XLSX
- `Ctrl+Z` - den gesamten Import rückgängig machen
- Menü "Datei" (der Projektname, `Alt+F`) - Export, Import, Synchronisierung

## tips
- Die Kennungsspalte nicht ändern: Zeilen werden darüber den Elementen zugeordnet.
- Bei sehr großen Tabellen (zehntausende Zeilen) kann der Import Sekunden dauern: Mengen werden neu berechnet.
