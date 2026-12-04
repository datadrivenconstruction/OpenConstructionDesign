# Geländekörper
@tags Gelände, Topografie, Oberfläche, Punkte, Baugrube, Höhenlinien, Geländekörper, Grundstück
@context site.toposolid site.edit_points
@commands site.toposolid site.toposolid_import site.boundary site.subregion site.pad site.smooth site.flatten site.edit_points site.contours site.properties
@see coordinates views_3d levels

Ein Geländekörper ist die Grundstücksoberfläche, die aus Punkten mit Höhen aufgebaut wird. Die Befehle stehen auf der Registerkarte "Architektur", Gruppe Grundstück.

## steps
1. Geländekörper aus Punkten: [[cmd:site.toposolid]]: Punkte im Grundriss anklicken, eine Zahl + `Enter` legt die Höhe der nächsten Punkte fest, `Enter` erzeugt ihn.
2. Geländekörper aus einer Vermessungsdatei: [[cmd:site.toposolid_import]]: Punkte aus CSV, TXT, XYZ, PTS, TSV oder DXF und IFC.
3. Begrenzung des Geländekörpers: [[cmd:site.boundary]]; ein Teilbereich mit eigenem Material: [[cmd:site.subregion]].
4. Bauplatz-Planum: [[cmd:site.pad]]: die Kontur zeichnen, eine Zahl + `Enter` legt die Höhe fest; Abtrags- und Auftragsvolumen erscheinen in der Statusleiste.
5. Einen Bereich glätten oder einebnen: [[cmd:site.smooth]], [[cmd:site.flatten]]; einzelne Punkte: [[cmd:site.edit_points]] (in 3D den Griff vertikal ziehen).
6. Höhenlinien werden mit [[cmd:site.contours]] ein- und ausgeblendet; Grundstückseigenschaften: [[cmd:site.properties]].

## keys
- `Enter` - Kontur abschließen oder anwenden
- `Backspace` - letzten Punkt entfernen
- `Esc` - beenden

## tips
- Das Gelände lässt sich bequem aus einer DWG- oder PDF-Unterlage aufbereiten ([[topic:import_cad]]).
- Projektlage relativ zu gemeinsamen Koordinaten: [[topic:coordinates]].
- Bei großen Grundstücken sollten genügend Punkte vorhanden sein, damit die Oberfläche zwischen ihnen nicht durchhängt.
