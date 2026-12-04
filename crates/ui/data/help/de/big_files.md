# Große Modelle
@tags große Dateien, Leistung, langsam, LOD, Detaillierungsgrad
@commands view.section_box mod.isolate view.hide_cat view.detail_level mgr.purge
@see section_box visibility views_3d import_rvt

Große Modelle werden im Hintergrund geladen und bleiben bedienbar, wenn die dargestellte Menge begrenzt wird. Die wichtigsten Werkzeuge sind Isolieren, Schnittbox, Ausblenden von Kategorien und Detaillierungsgrad.

## steps
1. Eine `.rvt`- oder `.ifc`-Datei wird im Fenster "Import" geladen ([[topic:import_rvt]], [[topic:import_ifc]]); das Laden einer `.rvt` läuft im Hintergrund mit Fortschrittsbalken und der Schaltfläche "Abbrechen" in diesem Fenster.
2. In 3D die Szene mit einer Schnittbox um ein Geschoss oder eine Zone begrenzen: `BX` ([[cmd:view.section_box]]).
3. Benötigte Bauteile isolieren - `HI` ([[cmd:mod.isolate]]); eine ganze Kategorie ausblenden - [[cmd:view.hide_cat]].
4. Den Detaillierungsgrad der Ansicht senken: [[cmd:view.detail_level]].
5. Nicht verwendete Typen und Familien entfernen: [[cmd:mgr.purge]].

6. Eine große Modelldatei lässt sich im Hintergrund öffnen: [[cmd:mgr.open_big]]; der Mesh-Cache ([[cmd:mgr.mesh_cache]]) beschleunigt 3D bei importierten Meshes. In 3D kann eine Kategorie vorübergehend ausgeblendet werden: [[cmd:view.hide_cat_3d]].

## keys
- `BX` - Schnittbox, `HI` - isolieren, `HC` - Kategorie ausblenden
- `HR` - alles einblenden

## tips
- Im Grundriss des benötigten Geschosses arbeiten und 3D nur zur Kontrolle nutzen.
- Eine große `.rvt` oder `.ifc` in Teilen importieren: zuerst die benötigten Geschosse ([[topic:import_rvt]]).
- Mit Schnittbox wird die Szene nur innerhalb der Box gezeichnet: Je kleiner die Box, desto schneller das Bild.
