# Raster und Bezugsebenen
@tags Raster, Achsen, Bezugsebene, Bezug
@context arch.grid arch.grid_pick str.grid mgr.grid arch.refplane str.refplane
@commands arch.grid str.grid mgr.grid arch.refplane str.refplane str.at_grids
@see columns_beams levels snaps

Raster sind die Grundlage der Koordination: Stützen und Träger gehen an Schnittpunkte, Bemaßungen werden von Rasterlinien abgenommen. Bezugsebenen sind Hilfslinien, an denen die Konstruktion einrasten kann.

## steps
1. [[cmd:arch.grid]] (`GR`) oder [[cmd:mgr.grid]] (`GD`) ausführen - Anfang und Ende einer Rasterlinie wählen.
2. Eine Rasterlinie ist ein Zweipunkt-Werkzeug: Nach dem Endpunkt beginnt die nächste Linie erneut (sofern "Kette" in der Optionsleiste nicht aktiv ist). Zum Festlegen des Endpunkts eine Länge eingeben.
3. Rasterbezeichnungen werden automatisch vergeben: Buchstaben für horizontale, Zahlen für vertikale Linien; eine Bezeichnung wird in den Eigenschaften geändert.
4. Eine Hilfslinie - [[cmd:arch.refplane]] (`RP`): Wände und Bauteile können daran einrasten.
5. Stützen an allen Schnittpunkten - [[cmd:str.at_grids]] ([[topic:columns_beams]]).
6. Ausrichtungs- und Sperrbedingungen werden für eine gewählte Rasterlinie im Bereich "Bedingungen" festgelegt.

## keys
- `GR` / `GD` - Rasterlinie, `RP` - Bezugsebene
- `Esc` - eingegebene Punkte löschen, zweites `Esc` - beenden

## tips
- Ausdehnung und Bezeichnungen von Rasterlinien sind je Ansicht unabhängig: die Endgriffe im gewünschten Grundriss ziehen.
- Raster erscheinen in allen Grundrissen und Schnitten, die ihre Höhe schneiden.
- Winkel- und Radialbemaßungen von Rastern stehen in [[topic:dimensions]].
