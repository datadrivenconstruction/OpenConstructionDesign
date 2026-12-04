# Bemaßung
@tags Bemaßung, Höhenkote, temporäre Bemaßung, messen
@context ann.dim ann.dim_angular ann.dim_radial ann.spot_elev ann.dim_auto mod.measure
@commands ann.dim ann.dim_angular ann.dim_radial ann.spot_elev ann.dim_auto mod.measure
@see tags_text units snaps

Bemaßungen sind dauerhaft (eine Beschriftung der Ansicht) oder temporär (sichtbar beim Platzieren oder Wählen eines Elements); die Zahl einer temporären Bemaßung lässt sich bearbeiten.

## steps
1. Lineare Bemaßung: `DI` ([[cmd:ann.dim]]) - nacheinander Bezugspunkte anklicken (`Tab` schaltet Achse / Fläche um), dann in den freien Raum klicken, um die Maßlinie zu platzieren.
2. Automatische Kette entlang einer Wand: `AD` ([[cmd:ann.dim_auto]]) - eine Wand wählen, um Öffnungen und Pfeiler zu erhalten. Eine Wand erweitert sich auf die kollinearen Wände, die sie berührt; mehrere gewählte Wände ergeben eine Kette je zusammenhängendem kollinearem Abschnitt. Bogenwände werden übersprungen, die Statusleiste zeigt die Anzahl.
3. Winkel zwischen zwei Wänden - `DA` ([[cmd:ann.dim_angular]]), Radius einer Bogenwand - `DR` ([[cmd:ann.dim_radial]]).
4. Höhenkote - `SE` ([[cmd:ann.spot_elev]]).
5. Eine Entfernung messen, ohne etwas zu erzeugen - `MS` ([[cmd:mod.measure]]).
6. Um einen Wert in einer temporären Bemaßung zu ändern, auf die Zahl klicken und eine neue eingeben.

## keys
- `DI` `DA` `DR` - lineare, Winkel-, Radialbemaßung
- `AD` - Wandkette, `SE` - Höhenkote
- `MS` - messen
- `Tab` - Achse / Fläche beim Wählen eines Bezugs umschalten

## tips
- Einheiten und Genauigkeit: [[topic:units]]; eingegeben werden können `3500`, `3.5m`, `12'6"`.
- Bemaßungen erfassen Raster und Wandflächen: Mit `Tab` zwischen ihnen umschalten.
- Temporäre Bemaßungen zeigen beim Platzieren eines Elements die Abstände zu benachbarten Wänden und Rasterlinien.
