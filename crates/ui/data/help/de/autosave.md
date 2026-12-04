# Autosave und Wiederherstellung
@tags Autosave, Wiederherstellung, speichern, Absturz, Sicherung
@context mgr.autosave
@commands mgr.autosave file.save file.save_as app.history
@see undo_history files_projects

Das Projekt wird in einer SQLite-Datenbank gespeichert, jede Operation wird im Journal protokolliert. Autosave sichert den Stand regelmäßig; nach einem Absturz bietet der Editor an, die Arbeit wiederherzustellen.

## steps
1. `AU` ([[cmd:mgr.autosave]]) öffnen: Das Fenster enthält Autosave ein/aus, das Intervall, "Nach N Änderungen" (0 - nur zeitgesteuert), die Anzahl der aufzubewahrenden Snapshots, den Ordner, "Ans Speichern erinnern" und "Snapshot jetzt".
2. `Ctrl+S` ([[cmd:file.save]]) speichert die Projektdatei, `Ctrl+Shift+S` ([[cmd:file.save_as]]) speichert sie unter anderem Namen. Vor einem riskanten Schritt kann zusätzlich im Autosave-Fenster "Snapshot jetzt" gewählt werden.
3. Die Statusleiste zeigt den Autosave-Status: "Gespeichert 12:04", "Autosave läuft...", "Keine Änderungen", "Autosave aus" oder eine Warnung bei Schreibfehlern; ein Klick öffnet die Einstellungen.
4. Nach einem abnormalen Beenden zeigt der nächste Start den Dialog "Wiederherstellung" mit dem neuesten Snapshot: Datei, Zeitpunkt, Größe.
5. "Wiederherstellen", "Original öffnen" oder "Vergleichen" wählen (hinzugefügte, entfernte und geänderte Zeilen je Tabelle). Ein beschädigter Snapshot wird übersprungen.

## keys
- `AU` - Autosave-Einstellungen

## tips
- Snapshots werden im Hintergrund geschrieben und blockieren den Editor nicht.
- Vor einer riskanten Massenänderung "Snapshot jetzt" wählen.
