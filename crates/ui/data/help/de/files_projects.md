# Dateien und Projekte
@tags Datei, Projekt, neu, öffnen, bereinigen
@context file.new file.open file.save file.save_as mgr.project_info mgr.purge
@commands file.new file.open file.save file.save_as mgr.project_info mgr.purge
@see autosave import_ifc export

Ein Projekt ist eine einzelne Datenbankdatei. Hier stehen die wichtigsten Dateioperationen und Befehle zur Projektpflege.

## steps
1. Der Startbildschirm bietet "Neues Modell" (Beginn mit einer Wand), "Öffnen..." und "Import" sowie eine Liste der zuletzt verwendeten Dateien. `Ctrl+O` ([[cmd:file.open]]) und das Menü "Datei > Import..." öffnen das Fenster "Import": `.ifc` / `.ifczip`, `.dxf` / `.dwg`, `.pdf`, `.xlsx`, `.rvt` / `.rfa`.
2. Speichern mit `Ctrl+S` ([[cmd:file.save]]); `Ctrl+Shift+S` ([[cmd:file.save_as]]) speichert unter anderem Namen. Autosave-Snapshots schützen die Arbeit zwischen dem Speichern: [[topic:autosave]].
3. Projektinformationen (Name, Adresse, Auftraggeber, Organisation, Unterschriften, Phase) - [[cmd:mgr.project_info]].
4. Bereinigung: [[cmd:mgr.purge]] (`PU`) entfernt nicht verwendete Typen und Familien; ein Rückgängig stellt sie wieder her.
5. Für den Austausch mit anderen Programmen - [[topic:export]]; für Fremddateien - [[topic:import_ifc]], [[topic:import_rvt]].

## keys
- `Ctrl+O` - öffnen / importieren
- `Ctrl+Z` - rückgängig

## tips
- Ein Projekt ist eine Datenbankdatei; Kopien getrennt aufbewahren.
- Das Beispielhaus: [[cmd:help.sample]].
