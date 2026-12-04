# Navigation in 3D
@tags 3D, Orbit, Kamera, drehen, Pan, Zoom
@commands view.3d view.zoom_fit view.zoom_sel view.section_box view.style
@see views_3d section_box big_files

In der 3D-Ansicht kreist die Kamera um einen Zielpunkt. Die Kamera beeinflusst das Modell nie; Auswahl und Hervorhebung funktionieren wie im Grundriss.

## steps
1. 3D öffnen: `Ctrl+3` ([[cmd:view.3d]]).
2. Orbit: mit der linken Maustaste ziehen.
3. Verschieben: mit der mittleren Taste ziehen oder mit der linken Taste bei gehaltener `Shift`.
4. Zoomen: Rad - zoomt zum Punkt unter dem Cursor.
5. Das Modell einpassen: `F` über der Ansicht drücken oder doppelt auf die mittlere Taste klicken; auch [[cmd:view.zoom_fit]].
6. Auf die Auswahl zoomen: [[cmd:view.zoom_sel_3d]]; Startansicht: [[cmd:view.home_3d]]; Perspektive oder Orthogonal: [[cmd:view.projection]]; Gehen und Fliegen: [[cmd:view.walk]] (`WASD`, Maus zum Umsehen, `Esc` zum Beenden).
7. Um ins Innere zu sehen, das Modell mit einer [[topic:section_box]] begrenzen oder einen Teil isolieren ([[topic:visibility]]).

## keys
- LMT ziehen - Orbit
- MMT ziehen oder `Shift` + LMT - verschieben
- Rad - zum Cursor zoomen
- `F` - einpassen
- `Ctrl+3` - 3D-Ansicht

## tips
- Ein Klick auf ein Element in 3D wählt es aus; Griffe (Wandenden, Höhe, Geschosse) lassen sich direkt in 3D ziehen.
- Zu schweren Modellen siehe [[topic:big_files]].
