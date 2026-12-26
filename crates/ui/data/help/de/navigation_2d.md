# Navigation im Grundriss
@tags Grundriss, Pan, Zoom, Navigation, Einpassen
@context view.plan view.zoom_fit view.zoom_sel view.plan_here view:plan
@commands view.plan view.zoom_in view.zoom_out view.zoom_fit view.zoom_sel view.plan_here view.level_up view.level_down
@see navigation_3d levels snaps

Der Grundriss ist die wichtigste Zeichenansicht. Er zeigt das aktive Geschoss; Verschieben und Zoomen ändern das Modell nie und gelangen nicht in den Verlauf.

## steps
1. Zoomen: das Mausrad drehen - die Ansicht zoomt um den Cursor, nicht um die Mitte. `Ctrl` + Ziehen mit der mittleren Taste zoomt stufenlos; ein Doppelklick darauf zeigt alles. Tasten: `+` und `-` (gehalten zoomen sie weiter). Beim Zeichnen und Eingeben von Zahlen `Alt` + `+` und `Alt` + `-` verwenden.
2. Verschieben: die mittlere Maustaste halten und ziehen.
3. Das gesamte Modell einpassen mit [[cmd:view.zoom_fit]] (`Ctrl+0` oder `ZF`).
4. Ein neuer Grundriss für ein Geschoss: [[cmd:view.plan]] (`PL`); aus 3D oder einem Schnitt mit `Ctrl+1` ([[cmd:view.plan_here]]) zum Grundriss zurückspringen.
5. Das Geschoss mit `Ctrl+PageUp` / `Ctrl+PageDown` wechseln ([[topic:levels]]).

## keys
- Rad - zum Cursor zoomen, mittlere Taste - verschieben
- `+` / `-` - vergrößern / verkleinern
- `Ctrl` + mittlere Taste - zoomen
- `Ctrl+0` - einpassen
- `Ctrl+1` - Grundriss hier
- `Ctrl+PageUp` / `Ctrl+PageDown` - Geschoss nach oben / unten

## tips
- Touchpad am Laptop: in den Einstellungen neben der Maus-Navigation Touchpad einschalten. Zwei Finger verschieben dann die Ansicht, Auf- oder Zuziehen oder `Ctrl` + zwei Finger zoomt, `Alt` + zwei Finger dreht die 3D-Ansicht.
- Die Rasterschrittweite des Fangs passt sich dem Zoom an: Hineinzoomen für genaueres Zeichnen.
- Zoomen und Verschieben sind während eines laufenden Befehls möglich - er wird nicht unterbrochen.
- Das darunterliegende Geschoss als Unterlage einblenden ([[cmd:view.underlay]], `UL`), um Wände auszurichten.
