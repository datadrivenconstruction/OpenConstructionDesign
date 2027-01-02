# Koordinaten und Georeferenzierung
@tags Koordinaten, Georeferenzierung, Ursprung, Nordrichtung
@context mgr.coords
@commands mgr.coords mgr.project_info site.survey_point
@see linked_models topography units

Koordinaten verbinden das Projekt mit der Umgebung: gemeinsamer Ursprung, Drehung zur Nordrichtung, Lage auf dem Grundstück. Sie werden für Verknüpfungen und den Austausch benötigt.

## steps
1. `GC` ([[cmd:mgr.coords]]) öffnen.
2. Den Projektursprung und den Drehwinkel zur Nordrichtung festlegen.
3. Koordinaten und Höhe des Basispunkts eingeben (in Metern oder Projekteinheiten).
4. Bestätigen: Hintergrundmodelle und Unterlagen verschieben sich entsprechend der Einstellung.
5. Für verknüpfte Modelle denselben Ursprung verwenden: [[topic:linked_models]].
6. Projektinformationen (Name, Adresse) - [[cmd:mgr.project_info]].
7. Bekannte Punkte: [[cmd:site.survey_point]]. Einen Modellpunkt wählen, Ostwert, Nordwert und Höhe eingeben, dann den Winkel zur Nordrichtung oder einen zweiten Punkt angeben; das Fenster zeigt den Restfehler. Das Modell bleibt, wo es ist, und IFC überträgt die Punkte.
8. Eine verknüpfte Datei mit anderen Koordinaten meldet, wie weit sie von ihrem Ort entfernt ist; „Nach Koordinaten ausrichten“ setzt sie dorthin.

## keys
- `GC` - Koordinaten
- `Esc` - Fenster schließen
- `Ctrl+Z` - rückgängig

## tips
- Die Georeferenzierung vor Arbeitsbeginn festlegen: Eine spätere Verschiebung betrifft alle Verknüpfungen.
- Einheiten und Genauigkeit: [[topic:units]].
- Koordinaten werden beim IFC-Export berücksichtigt.
