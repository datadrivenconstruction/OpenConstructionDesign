# Schnitte und Ansichten
@tags Schnitt, Ansicht, Fassade
@context arch.section view.section view.elevation view.section_here view:section
@commands arch.section view.section view.elevation view.section_here
@see views_3d sheets levels

Ein Schnitt zeigt einen exakten Schnitt durch das Modell entlang einer Linie im Grundriss, mit sichtbaren Linien hinter der Ebene. Ansichten werden je Himmelsrichtung erzeugt.

## steps
1. Schnitt: `SN` ([[cmd:view.section]]) oder [[cmd:arch.section]] - drei Klicks im Grundriss: Anfang der Linie, ihr Ende, dann Tiefe und Blickrichtung.
2. Die Ansicht öffnet sich in einer Registerkarte und im Projektbrowser.
3. Alle vier Ansichten auf einmal: `EV` ([[cmd:view.elevation]]).
4. Ausblenden und Isolieren funktionieren in Schnitten wie im Grundriss ([[topic:visibility]]).
5. Schnitte auf Planblättern platzieren ([[topic:sheets]]).

## keys
- `SN` - Schnitt, `EV` - Ansichten
- `Ctrl+1` - zurück zum Grundriss

## tips
- Ein Schnitt wird aus exakter Geometrie erzeugt: Wandschichten, Öffnungen und Decken sehen aus wie gebaut.
- Bemaßungen und Höhenkoten im Schnitt sind dieselben `DI`, `SE` ([[topic:dimensions]]).
