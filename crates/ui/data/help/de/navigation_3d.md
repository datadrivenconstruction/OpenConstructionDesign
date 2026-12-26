# Navigation in 3D
@tags 3D, Orbit, Kamera, drehen, Pan, Zoom
@commands view.3d view.zoom_in view.zoom_out view.zoom_fit view.zoom_sel view.section_box view.style
@see views_3d section_box big_files

In der 3D-Ansicht kreist die Kamera um einen Zielpunkt. Die Kamera beeinflusst das Modell nie; Auswahl und Hervorhebung funktionieren wie im Grundriss.

## steps
1. 3D öffnen: `Ctrl+3` ([[cmd:view.3d]]).
2. Orbit: `Shift` halten und mit der mittleren Taste ziehen. Die linke Taste wählt aus, zieht einen Auswahlrahmen und verschiebt Bauteile. Die Ansicht dreht sich um die Mitte der Auswahl; ist nichts gewählt, um die Mitte des sichtbaren Modells. Die Option [[cmd:view.orbit_center]] stellt auf den Punkt unter dem Cursor um.
3. Verschieben: mit der mittleren Taste ziehen. Ohne mittlere Taste `Space` halten und ziehen (`Space` + `Shift` dreht). Die Pfeiltasten über der Ansicht drehen sie, `Shift` + Pfeiltasten verschieben sie.
4. Zoomen: Rad - zoomt zum Punkt unter dem Cursor. `Ctrl` mit der mittleren Taste zoomt stufenlos: nach oben ist näher. Tasten: `+` und `-`, gehalten zoomen sie weiter; dazu die Schaltflächen + und − am Rand der Ansicht. Beim Zeichnen und Eingeben von Zahlen `Alt` + `+` und `Alt` + `-` verwenden.
5. Das Modell einpassen: `F` über der Ansicht drücken oder doppelt auf die mittlere Taste klicken; auch [[cmd:view.zoom_fit]]. Mit einer Auswahl zeigt `F` die ganze Auswahl; der Doppelklick zeigt immer das ganze sichtbare Modell.
6. Auf die Auswahl zoomen: [[cmd:view.zoom_sel_3d]]; Startansicht: [[cmd:view.home_3d]]; Perspektive oder Orthogonal: [[cmd:view.projection]]; Gehen und Fliegen: [[cmd:view.walk]] (`WASD`, Maus zum Umsehen, `Esc` zum Beenden).
7. Um ins Innere zu sehen, das Modell mit einer [[topic:section_box]] begrenzen oder einen Teil isolieren ([[topic:visibility]]).

## keys
- LMT - auswählen, Rahmen, verschieben
- MMT ziehen - Ansicht verschieben
- `Shift` + MMT oder `Space` + `Shift` + ziehen - Orbit
- Rad - zum Cursor zoomen
- `+` / `-` - vergrößern / verkleinern
- Pfeiltasten - drehen, `Shift` + Pfeiltasten - verschieben
- `Ctrl` + MMT ziehen - zoomen
- `F` - einpassen
- `Ctrl+3` - 3D-Ansicht

## tips
- Touchpad am Laptop: in den Einstellungen neben der Maus-Navigation Touchpad einschalten. Zwei Finger verschieben dann die Ansicht, Auf- oder Zuziehen oder `Ctrl` + zwei Finger zoomt, `Alt` + zwei Finger dreht die 3D-Ansicht.
- In den Einstellungen gibt es auch ein Spielschema (rechte Taste dreht, `WASD` bewegt) und das alte (linke Taste dreht).
- Ein Klick auf ein Element in 3D wählt es aus; Griffe (Wandenden, Höhe, Geschosse) lassen sich direkt in 3D ziehen.
- Zu schweren Modellen siehe [[topic:big_files]].
