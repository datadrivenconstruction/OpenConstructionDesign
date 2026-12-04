# Wandverbindungen (L, T, X)
@tags Verbindungen, Ecken, verbinden, Schnittpunkt, Gehrung, Stoß
@context mod.join
@commands mod.join mod.wall_edit mod.cut_geom
@see walls wall_layers wall_profile

Wo Wände aufeinandertreffen, erzeugt der Editor die Verbindung selbst: Ecke (L), T-Stoß (T) und Kreuzung (X), auch Knoten aus drei oder mehr Wänden. Schichten laufen nach Priorität weiter, Öffnungen und Schnitte werden neu berechnet.

## steps
1. Wände so zeichnen, dass sich ihre Enden berühren: Die Verbindung entsteht automatisch.
2. Um die Verbindungsvariante zu ändern, die Wand wählen und [[cmd:mod.wall_edit]] ausführen: An jedem Knoten erscheint ein Abzeichen.
3. Auf das Abzeichen klicken, um die Verbindung umzuschalten: Stoß, Gehrung, Bündig. `Shift`+Klick erlaubt oder verbietet das Verbinden an diesem Knoten (das Abzeichen zeigt ein Kreuz).
4. Im selben Bereich werden Schichten, vertikaler Aufbau und Öffnungen bearbeitet: [[topic:wall_layers]].
5. Elemente manuell verbinden oder trennen: `JN` ([[cmd:mod.join]]).
6. Die Schichtbereinigung folgt der Priorität: Die Wand mit der "stärkeren" Schicht läuft durch die anderen hindurch.

## keys
- Klick auf Abzeichen - nächste Verbindungsvariante, `Shift`+Klick - erlauben / verbieten

## tips
- Jeder Variantenwechsel ist ein eigener Rückgängig-Schritt.
- Ein Knoten aus drei oder mehr Wänden wird aus den tatsächlichen Schichtkörpern aufgebaut, nicht aus Achsen.
