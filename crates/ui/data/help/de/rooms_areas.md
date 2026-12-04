# Räume, Trennlinien, Zonen
@tags Raum, Fläche, Zone, Trennlinie, Grundfläche
@context arch.room arch.wall_room arch.room_sep arch.zone sel:room
@commands arch.room arch.wall_room arch.room_sep arch.zone ann.tag_all
@see tags_text schedules ceilings

Ein Raum wird durch einen geschlossenen Wandzug und Trennlinien definiert und enthält Fläche, Umfang, Volumen und Namen. Die Fläche wird bei jeder Wandänderung neu berechnet.

## steps
1. `RM` ([[cmd:arch.room]]) oder `WR` ([[cmd:arch.wall_room]]) eingeben: Beide zeichnen einen Raum als Rechteck aus vier Wänden - zwei gegenüberliegende Ecken anklicken oder die Maße eingeben.
2. Trennlinie für einen offenen Grundriss: `RS` ([[cmd:arch.room_sep]]).
3. Jeder geschlossene Wandzug lässt sich auch mit dem Wandwerkzeug zeichnen: `WA`, `C` schließt die Kontur ([[topic:walls]]).
4. Zone, die Räume für Berechnungen zusammenfasst: `ZN` ([[cmd:arch.zone]]).
5. Alle Räume mit `TA` ([[cmd:ann.tag_all]]) beschriften; Name und Nummer werden in den Eigenschaften festgelegt.
6. Flächen stehen in der Listentabelle ([[topic:schedules]]).

## keys
- `RM` / `WR` - Raum als Wandrechteck
- `TA` - alle beschriften

## tips
- Ein Raum folgt seinen Wänden: Wird eine Wand verschoben, aktualisiert sich die Fläche.
- Beim IFC-Import stammen Räume aus Spaces; nicht geschlossene erhalten Trennlinien.
