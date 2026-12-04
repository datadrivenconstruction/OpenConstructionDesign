# Fänge und Arbeitsebene
@tags Fang, orthogonal, Arbeitsebene, Objektfang
@context mgr.snaps mgr.workplane
@commands mgr.snaps mgr.workplane
@see navigation_2d modify walls

Fänge ziehen den Cursor an charakteristische Punkte: Endpunkte, Mittelpunkte, Schnittpunkte, Raster. Die Arbeitsebene legt fest, wo Punkte in 3D platziert werden.

## steps
1. Fänge sind aktiv, bis sie mit `F3` ([[cmd:view.snap_toggle]]) ausgeschaltet werden: Endpunkt, Mittelpunkt, Schnittpunkt, Lot, Wandachse und -fläche, Rasterachse, Bezugsebene, nächster Punkt auf einer Linie der Unterlage, Winkel in 45-Grad-Schritten vom letzten Punkt, das Raster.
2. Beim Zeichnen erscheinen neben dem Cursor ein Fangsymbol und eine Bezeichnung; Endpunkte und Schnittpunkte haben Vorrang vor dem Raster.
3. `Tab` schaltet durch die Kandidaten (Achse, Innenfläche, Außenfläche einer Wand).
4. `WP` ([[cmd:mgr.workplane]]) zeigt, wohin 3D-Punkte jetzt gelangen, und verschiebt die Arbeitsebene: auf ein Geschoss mit Versatz, auf eine Bezugsebene, auf eine gewählte Fläche oder durch drei Punkte. "Zurück zum aktiven Geschoss" stellt den Standard wieder her.

## keys
- `Tab` - nächster Kandidat
- `F3` - Fänge ein oder aus
- `WP` - Arbeitsebene

## tips
- Das Fangen funktioniert auch auf Linien von Unterlagen.
- Der Zoom beeinflusst den Fangradius: hineinzoomen, um genauer zu wählen.
- Eine eingegebene Zahl hat immer Vorrang vor einem Fang.
