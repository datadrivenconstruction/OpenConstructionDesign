# Stützen und Träger
@tags Stütze, Träger, Tragwerk, Bauteil
@context arch.column str.column str.beam struct.beam_pick str.at_grids
@commands arch.column str.column str.beam str.at_grids str.beam_system
@see grids structure

Stützen und Träger sind architektonisch (`CL`) oder statisch (`SC`, `BM`). Profile sind Standard- oder benutzerdefinierte Querschnitte aus der Bibliothek.

## steps
1. Stütze: `SC` ([[cmd:str.column]]) oder `CL` ([[cmd:arch.column]]) eingeben; einen Typ wählen und einen Punkt anklicken. Stützen an Rasterschnittpunkten: [[cmd:str.at_grids]].
2. `Space` dreht die Stütze vor dem Platzieren um 90 Grad; die temporären Maße zu benachbarten Rasterlinien und Wänden lassen sich durch Eingabe einer Länge ändern.
3. Träger: `BM` ([[cmd:str.beam]]) - Start- und Endpunkt; Querschnittstyp und Höhenlage stehen in der Optionsleiste; das Werkzeug verkettet Träger (das Ende des einen ist der Start des nächsten). `Space` vertauscht Start und Ende.
4. Trägerenden und Höhenlage werden mit Griffen gezogen; Profildrehung und Höhe werden in den Eigenschaften bearbeitet.
5. Rasterfang: `Tab` schaltet die Fänge um, die Stütze setzt exakt auf den Rasterschnittpunkt.
6. Eine Trägerreihe mit festem Abstand entsteht mit [[cmd:str.beam_system]] ([[topic:structure]]).

## keys
- `CL` / `SC` - Stütze, `BM` - Träger
- `Space` - um 90 Grad drehen (Stütze), Enden vertauschen (Träger)
- `Tab` - Fang
- `Enter` / `Esc` - abschließen / beenden

## tips
- In der Optionsleiste hat eine Stütze einen Fußversatz und eine Oberkante (das darüberliegende Geschoss oder eine Höhe).
- Profile lassen sich aus der Bibliothek laden: [[topic:families]].
- Träger und Stützen werden mit ihren Querschnitten nach IFC exportiert.
