# Elemente auswählen
@tags wählen, Auswahl, Fensterauswahl, Filter, anklicken
@context edit.select_all mod.select_same_cat mod.select_same_cat_project mod.select_similar_project
@commands edit.select_all mod.select_same_cat mod.select_same_cat_project mod.select_similar_project mod.select_similar mod.select_filter
@see query_bulk modify visibility

Die Auswahl ist der Ruhezustand des Editors: Jede Aktion beginnt mit gewählten Elementen. Ein gewähltes Element zeigt sofort Griffe und temporäre Bemaßungen; einen gesonderten Bearbeitungsmodus gibt es nicht.

## steps
1. Auf ein Element klicken. Ein Klick in den freien Raum hebt die Auswahl auf.
2. `Ctrl`+Klick fügt der Auswahl ein Element hinzu; `Shift`+Klick schließt ein Element aus. Ein aufgezogener Rahmen wählt: von links nach rechts nur, was vollständig innen liegt (Fenster), von rechts nach links alles, was er berührt (Kreuzen).
3. `Tab` über dem Cursor schaltet durch die darunterliegenden Kandidaten.
4. Alles in der Ansicht wählen mit `Ctrl+A` ([[cmd:edit.select_all]]).
5. Die Auswahl erweitern: [[cmd:mod.select_same_cat]] (dieselbe Kategorie in der Ansicht) oder [[cmd:mod.select_same_cat_project]] (gesamtes Projekt).
6. Mit einem Filter eingrenzen ([[cmd:mod.select_filter]], `SX`) - nach Kategorie, fixiert, Verknüpfungen.
7. Die Aufschlüsselung der Auswahl steht in der Statusleiste.

## keys
- `Ctrl` + Klick - hinzufügen
- `Ctrl` + Rahmen - hinzufügen, `Shift` + Klick - ausschließen
- `Tab` - nächster Kandidat
- `Ctrl+A` - alles in der Ansicht wählen
- `Ctrl+Shift+A` - Ähnliche wählen
- `Esc` - Auswahl aufheben

## tips
- Das Ziehen eines gewählten Elements verschiebt es an seinen Griffen; kopiert wird mit dem Kopierbefehl.
- Für Bedingungen wie "Türen breiter als 900" eine Abfrage verwenden ([[topic:query_bulk]]).
