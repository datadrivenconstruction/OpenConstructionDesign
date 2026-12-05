# Formen (Baukörper)
@tags Baukörper, Form, Volumen, Extrusion, Push Pull, Rotation, Sweep
@context mass.extrude mass.revolve mass.sweep mass.blend mass.swept_blend mass.void mass.push_pull mass.fillet mass.chamfer mass.shell mass.offset mass.split_face mass.push_region mass.draft mass.paint sel:mass
@commands mass.extrude mass.revolve mass.sweep mass.blend mass.swept_blend mass.void mass.push_pull mass.fillet mass.chamfer mass.shell mass.offset mass.split_face mass.push_region mass.draft mass.paint
@see mass_booleans mass_by_face views_3d

Die Registerkarte "Formen" dient dem konzeptionellen Volumenentwurf. Eine Form ist ein Volumenkörper mit stabilen Flächen; auf ihren Flächen werden später Wände, Decken, Dächer und Vorhangfassaden aufgebaut.

## steps
1. [[cmd:mass.extrude]] ausführen und die Konturpunkte im Grundriss anklicken; `Enter` schließt die Kontur, danach die Höhe eingeben. Weitere Möglichkeiten: [[cmd:mass.revolve]] (Mittelpunkt, Radius, Höhe), [[cmd:mass.sweep]] (Pfad, Querschnittsgröße), [[cmd:mass.blend]], [[cmd:mass.swept_blend]].
2. Eine Leerform [[cmd:mass.void]] schneidet Volumen aus sich überschneidenden Körpern heraus.
3. In 3D eine Fläche wählen; [[cmd:mass.push_pull]] zieht sie: mit Live-Vorschau ziehen oder einen Abstand eingeben und `Enter` drücken.
4. Zwei benachbarte Flächen wählen und den Radius für [[cmd:mass.fillet]] (Rundung) oder den Schenkel für [[cmd:mass.chamfer]] (Fase) eingeben; mit [[cmd:mass.shell]] aushöhlen (offene Flächen oder `Enter` für eine geschlossene Schale, Dicke eingeben); Flächen mit [[cmd:mass.offset]] verschieben.
5. Eine Fläche mittig teilen ([[cmd:mass.split_face]]) und mit dem nächsten Material einfärben ([[cmd:mass.paint]]).
   Eine Kontur direkt auf eine ebene Fläche zeichnen mit [[cmd:mass.push_region]] (die Fläche ist die Arbeitsebene; die erste Ecke anklicken oder auf die letzte doppelklicken, die Höhe eingeben) und Flächen mit [[cmd:mass.draft]] neigen (den Winkel eingeben; eine horizontale Fläche legt die neutrale Ebene fest).
   Freiform: [[cmd:mass.freeform]] spannt eine glatte Fläche über zwei Eckpunkte im Grundriss (die Stichhöhe eingeben); sie in 3D wählen und die Paneelgröße für [[cmd:mass.panelize]], die Dachdicke für [[cmd:mass.surface_shell]] oder die Schalendicke für [[cmd:mass.thicken]] eingeben.
6. Weiter: Boolesche Operationen ([[topic:mass_booleans]]) und Elemente nach Fläche ([[topic:mass_by_face]]).

## keys
- `Push/Pull` in 3D: eine Fläche ziehen oder einen Abstand eingeben
- `Enter` - anwenden, `Esc` - abbrechen
- `Ctrl+Z` - rückgängig, `Ctrl+3` - 3D

## tips
- Flächen tragen stabile Bezeichnungen: Auf einer Fläche aufgebaute Elemente folgen ihr, wenn sich die Form ändert.
- Verschwindet eine Fläche, bleibt das Element als "verwaist" mit einer Warnung bestehen, statt zu verschwinden.
- Volumen und Fläche lassen sich mit Listen ermitteln ([[topic:schedules]]).
