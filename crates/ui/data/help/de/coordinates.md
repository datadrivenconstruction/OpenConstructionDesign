# Koordinaten und Georeferenzierung
@tags Koordinaten, Georeferenzierung, Ursprung, Nordrichtung
@context mgr.coords
@commands mgr.coords mgr.project_info
@see linked_models topography units

Koordinaten verbinden das Projekt mit der Umgebung: gemeinsamer Ursprung, Drehung zur Nordrichtung, Lage auf dem Grundstück. Sie werden für Verknüpfungen und den Austausch benötigt.

## steps
1. `GC` ([[cmd:mgr.coords]]) öffnen.
2. Den Projektursprung und den Drehwinkel zur Nordrichtung festlegen.
3. Koordinaten und Höhe des Basispunkts eingeben (in Metern oder Projekteinheiten).
4. Bestätigen: Hintergrundmodelle und Unterlagen verschieben sich entsprechend der Einstellung.
5. Für verknüpfte Modelle denselben Ursprung verwenden: [[topic:linked_models]].
6. Projektinformationen (Name, Adresse) - [[cmd:mgr.project_info]].

## keys
- `GC` - Koordinaten
- `Esc` - Fenster schließen
- `Ctrl+Z` - rückgängig

## tips
- Die Georeferenzierung vor Arbeitsbeginn festlegen: Eine spätere Verschiebung betrifft alle Verknüpfungen.
- Einheiten und Genauigkeit: [[topic:units]].
- Koordinaten werden beim IFC-Export berücksichtigt.
