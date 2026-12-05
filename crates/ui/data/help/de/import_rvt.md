# .rvt und .rfa importieren
@tags rvt, rfa, Import, öffnen, Profi-BIM-Werkzeuge
@commands file.open mgr.links mgr.purge
@see import_ifc linked_models big_files

`.rvt`- (Modell) und `.rfa`-Dateien (Familie) werden im Fenster "Import" mit dem separaten signierten `.rvt`- / `.rfa`-Modul geöffnet. Ist das Modul nicht installiert, weist das Fenster darauf hin, und das Format bleibt nicht verfügbar.

## steps
1. Öffnen wählen (`Ctrl+O`, [[cmd:file.open]]) und eine `.rvt`-Datei auswählen.
2. Das Fenster "Import" zeigt, ob das Modul verfügbar ist (".rvt/.rfa - verfügbar" oder den Grund, warum nicht).
3. Das Laden läuft im Hintergrund: Die Oberfläche bleibt bedienbar, Fortschrittsbalken und die Schaltfläche "Abbrechen" befinden sich im Fenster "Import". Es läuft immer nur ein Import gleichzeitig.
4. Das Ergebnis in 3D prüfen und mit der Quelle vergleichen. Probleme werden im Warnungsfenster gesammelt ([[topic:warnings]]).
5. Das Ergebnis mit `Ctrl+Shift+S` ([[cmd:file.save_as]]) als Projektdatei speichern; Autosave schützt die Arbeit zwischenzeitlich ([[topic:autosave]]).
6. `.rfa`-Familien werden vom selben Modul gelesen und erscheinen in der Bibliothek: [[topic:families]].

## keys
- `Ctrl+O` - öffnen
- "Abbrechen" im Fenster "Import" stoppt das Laden

## tips
- Die Quelle lässt sich auch als verknüpftes Modell einbinden ([[topic:linked_models]]).
- Bei großen Dateien Schnittbox und Isolieren verwenden ([[topic:big_files]]).
- Nicht unterstützte Inhalte gehen nicht stillschweigend verloren: Sie stehen in den Warnungen.
