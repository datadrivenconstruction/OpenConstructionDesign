# Schnittbox
@tags Schnittbox, beschneiden, wegschneiden, Innenansicht
@context view.section_box
@commands view.section_box view.3d mod.isolate
@see views_3d big_files navigation_3d

Eine Schnittbox beschneidet die 3D-Ansicht auf ein quaderförmiges Volumen: Sichtbar ist nur, was innen liegt. Sie ist der beste Weg, in ein Gebäude hineinzusehen und eine schwere Szene zu entlasten.

## steps
1. 3D öffnen (`Ctrl+3`).
2. `BX` ([[cmd:view.section_box]]) drücken: Der Befehl ist ein Umschalter; die Box umschließt das Modell mit 0.3 m Rand.
3. Die Flächen (Griffe) der Box ziehen, um die Schnittebenen zu verschieben.
4. Die Kamera umkreisen, um den Schnitt von der gewünschten Seite zu sehen.
5. Ein erneuter Aufruf schaltet die Box aus und bringt das vollständige Modell zurück.
6. Um ein einzelnes Geschoss zu zeigen, die obere und die untere Fläche auf seine Höhe schieben.
7. Box um die gewählten Elemente: [[cmd:view.section_box_fit]]; Schnittfüllung auf den Flächen: [[cmd:view.section_caps]]; 3D-Ansicht eines Geschosses: [[cmd:view.level_3d]].

## keys
- `BX` - Schnittbox ein / aus
- `Ctrl+3` - 3D
- `F` - einpassen

## tips
- Die Box wirkt nur auf die Darstellung; das Modell bleibt unverändert und in Listen vollständig.
- Bei großen Modellen beschleunigt die Begrenzung des Volumens das Zeichnen erheblich ([[topic:big_files]]).
- Die Box lässt sich mit Isolieren kombinieren ([[topic:visibility]]).
