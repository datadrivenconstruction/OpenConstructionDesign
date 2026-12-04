# Wände
@tags Wand, Wände, Dicke, Wandtyp
@context arch.wall str.wall sel:wall
@commands arch.wall str.wall arch.wall_room arch.wall_pick mod.wall_edit ctx.wall.profile
@see wall_layers wall_joins wall_profile doors_windows

Eine Wand ist ein geschichtetes Element mit Achse, Höhe und Typ. Sie wird als Kette von Segmenten (gerade und Bogen) gezeichnet; Eckverbindungen, Kreuzungen und Öffnungen werden automatisch erzeugt.

## steps
1. `WA` ([[cmd:arch.wall]]) eingeben; für eine tragende Wand `SW` ([[cmd:str.wall]]).
2. Im Optionsbereich Typ, Geschoss und Höhe wählen.
3. Punkte anklicken oder eine Länge eingeben: `3500`, `3.5m`, `12'6"`; ein relativer Versatz vom letzten Punkt ist `@dx;dy`. Ein Winkel wird nicht eingegeben: Der Zeiger rastet auf Vielfache von 45 Grad ein.
4. `A` schaltet zwischen einem geraden Segment und einem Bogen um. `Tab` schaltet die Fänge unter dem Cursor um.
5. `C` schließt die Kontur, `Enter` beendet die Kette, `Esc` verlässt den Befehl.
6. Eine Wand wählen - End- und Bogengriffe sowie temporäre Bemaßungen erscheinen sofort; Schichten und Verbindungen werden in [[topic:wall_layers]] und [[topic:wall_joins]] bearbeitet.

## keys
- `WA` - Wand, `SW` - tragende Wand, `WR` - Wand nach Raumkontur
- `A` - Bogen / gerade, `Tab` - nächster Fang
- `C` - schließen, `Enter` - abschließen, `Esc` - beenden
- `WL` - Wand nach Linie ([[cmd:arch.wall_pick]]): eine Zeichnungslinie anklicken; `F` Achse / Fläche an der Linie, `Tab` die verbundene Kette
- `Backspace` - getippte Ziffer löschen

## tips
- Wandtyp, Geschoss und Höhe werden in der Optionsleiste festgelegt (`H` ist die Höhe neuer Wände).
- Oberkante und Unterkante an ein Geschoss, ein Dach oder eine Decke anbinden: [[cmd:e3d.attach_top]], [[cmd:e3d.attach_base]] ([[topic:wall_profile]]).
- Türen und Fenster nach den Wänden platzieren: Öffnungen werden automatisch geschnitten ([[topic:doors_windows]]).
