# Öffnungen und Schächte
@tags Öffnung, Schacht, Loch, Ausschnitt, Aussparung
@context arch.shaft arch.opening str.slab_opening
@commands arch.shaft arch.opening str.slab_opening arch.roof_opening arch.ceiling_opening arch.dormer
@see floors roofs ceilings doors_windows

Eine Öffnung schneidet ein Loch in ein Trägerelement; ein Schacht ist eine vertikale Öffnung, die jede Decke, jedes Dach und jede Unterdecke auf ihrem Weg durchschneidet.

## steps
1. Wandöffnung: `OP` ([[cmd:arch.opening]]). Eine Tür oder ein Fenster schneidet seine eigene Öffnung aus ([[topic:doors_windows]]).
2. Deckenöffnung: `SO` ([[cmd:str.slab_opening]]) - die Kontur im Grundriss zeichnen.
3. Schacht: `SH` ([[cmd:arch.shaft]]) - die Konturpunkte anklicken, `Enter` schließt ab.
4. Dach- und Unterdeckenöffnungen: [[cmd:arch.roof_opening]] und [[cmd:arch.ceiling_opening]]; eine Gaube - [[cmd:arch.dormer]].
5. Die Öffnungskontur wird mit Griffen bearbeitet.
6. Das Ergebnis erscheint im Grundriss, im Schnitt und in 3D.

## keys
- `SO` - Deckenöffnung
- `SH` - Schacht
- `Enter` - Kontur abschließen, `Esc` - beenden

## tips
- Ein Schacht schneidet jede Decke, jedes Dach und jede Unterdecke, die er kreuzt - einzelnes Bearbeiten entfällt.
- Um eine Öffnung zu entfernen, ihr Element löschen; das Trägerelement wird vollständig wiederhergestellt.
